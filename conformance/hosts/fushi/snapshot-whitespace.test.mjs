import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { Cdp, EXTRACT_JS, createPageTarget, evaluateString, launch } from '../../reference/extract.mjs';
import { freezeDocument } from './snapshot.mjs';

const chrome = process.env.CHROME ?? '';
const engine = process.env.FL_ENGINE ?? '';

/** @param {import('node:test').TestContext} t */
async function browserPage(t) {
  const { transport, proc, profile } = await launch(chrome, 30000);
  const cdp = await Cdp.connect(transport, 30000);
  t.after(async () => {
    cdp.ws.close();
    proc.kill();
    if (proc.exitCode === null && proc.signalCode === null) await new Promise((ok) => proc.once('exit', ok));
    try { rmSync(profile, { recursive: true, force: true }); } catch { /* Windows 子进程可能尚未释放目录。 */ }
  });
  const targetId = await createPageTarget(cdp);
  const { sessionId: sid } = await cdp.send('Target.attachToTarget', { targetId, flatten: true });
  const ev = (/** @type {string} */ js) => evaluateString(cdp, sid, js);
  const mount = (/** @type {string} */ html) => ev('document.open(); document.write(' + JSON.stringify(html) + '); document.close(); "ok"');
  const freeze = () => ev('(' + freezeDocument.toString() + ')({}, "", [], false, "data-fl-matrix-layer-order")');
  return { ev, mount, freeze };
}

test('快照保留 pre、listing 和 textarea 的首换行，不向嵌套元素或注释前补行', {
  skip: !existsSync(chrome) && '需要 CHROME',
}, async (t) => {
  const { ev, mount, freeze } = await browserPage(t);
  const tags = ['pre', 'listing', 'textarea'];
  const sources = ['A', '\nA', '\n\nA', '\r\n\r\n\r\nA', 'A&#13;B', '&#13;&#10;C', '&amp;#13;'];
  const samples = tags.map((tag) => sources
    .map((text) => '<' + tag + '>' + text + '</' + tag + '>').join('')).join('');
  await mount('<!doctype html><body>' + samples +
    '<pre><span>\nB</span></pre><listing><!--c-->\nC</listing><div style="white-space:pre">\nD</div><pre></pre>');
  await ev('document.body.lastChild.textContent = "\\nE"; "ok"');
  const texts = async () => JSON.parse(await ev('JSON.stringify([...document.body.children].map(e => e.textContent))'));
  const parsed = tags.flatMap(() => ['A', 'A', '\nA', '\n\nA', 'A\rB', '\r\nC', '&#13;']);
  const expected = [...parsed, '\nB', '\nC', '\nD', '\nE'];
  assert.deepEqual(await texts(), expected);
  const live = await ev(EXTRACT_JS);
  const html = await freeze();
  assert.equal(await ev(EXTRACT_JS), live);
  await mount(html);
  assert.deepEqual(await texts(), expected);
  assert.equal(await ev(EXTRACT_JS), live);
  assert.equal(await freeze(), html);

  await t.test('引擎从快照读到原始换行和实体文本', { skip: !existsSync(engine) && '需要 FL_ENGINE' }, () => {
    const dir = mkdtempSync(join(tmpdir(), 'fl-newline-'));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    const path = join(dir, 'snapshot.html');
    writeFileSync(path, html);
    const result = spawnSync(engine, [path], { encoding: 'utf8' });
    assert.equal(result.status, 0, result.stderr);
    const elements = JSON.parse(result.stdout).root.children[1].children;
    // 仅检查前三种标签的纯文本样本，避免依赖控件的默认高度。
    for (const [i, text] of parsed.entries()) {
      let actual = '';
      for (const cluster of elements[i].texts[0].clusters) actual += cluster.text;
      assert.equal(actual, text);
    }
  });

  // 过滤矩阵层序标记后，换行才变成首个字符。
  await mount('<!doctype html><pre><span data-fl-matrix-layer-order></span>\nF</pre><svg><textarea>\nG</textarea></svg>');
  await ev('document.querySelector("pre").prepend(""); "ok"');
  assert.deepEqual(await texts(), ['\nF', '\nG']);
  await mount(await freeze());
  assert.deepEqual(await texts(), ['\nF', '\nG']);

  // 先按片段规则解析 template 内容，再由完整快照重新加载。
  await mount('<!doctype html><body><template></template>');
  const fragment = '<pre>\n\nT</pre><listing>&#10;&#10;U</listing><textarea>V&#13;W</textarea>';
  await ev('document.querySelector("template").innerHTML = ' + JSON.stringify(fragment) + '; "ok"');
  const fragmentTexts = () => ev('JSON.stringify([...document.querySelector("template").content.children].map(el => el.textContent))');
  const expectedFragment = JSON.stringify(['\nT', '\nU', 'V\rW']);
  assert.equal(await fragmentTexts(), expectedFragment);
  await mount(await freeze());
  assert.equal(await fragmentTexts(), expectedFragment);
});

test('快照保留动态正文和属性中的回车，原始文本不引入字符引用', {
  skip: !existsSync(chrome) && '需要 CHROME',
}, async (t) => {
  const { ev, mount, freeze } = await browserPage(t);
  await mount('<!doctype html><style>/* &#13; */ div{white-space:pre}</style><body>' +
    '<div title="A&#13;B &amp;#13;"></div><xmp>&#13;</xmp>');
  await ev('document.querySelector("div").textContent = "A\\rB\\r\\nC"; "ok"');
  const live = await ev(EXTRACT_JS);
  const html = await freeze();
  await mount(html);
  assert.equal(await ev('document.querySelector("div").textContent'), 'A\rB\r\nC');
  assert.equal(await ev('document.querySelector("div").title'), 'A\rB &#13;');
  assert.equal(await ev('document.querySelector("xmp").textContent'), '&#13;');
  assert.equal(await ev('document.querySelector("style").textContent'), '/* &#13; */ div{white-space:pre}');
  assert.equal(await ev(EXTRACT_JS), live);
  assert.equal(await freeze(), html);

  // RAWTEXT 不解码字符引用，不能在其中用 &#13; 替代动态写入的 CR。
  await mount('<!doctype html><style></style><body><xmp></xmp><script type="text/plain">omit-me</script>');
  await ev('document.querySelector("xmp").textContent = "X\\rY";' +
    'document.querySelector("style").textContent = "/* A\\rB */"; "ok"');
  const raw = await freeze();
  assert.doesNotMatch(raw, /omit-me/);
  assert.ok(raw.includes('<xmp>X\rY</xmp>'));
  assert.ok(raw.includes('<style>/* A\rB */</style>'));
});
