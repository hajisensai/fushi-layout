// node --test conformance/hosts/fushi/snapshot.test.mjs；设置 CHROME 时包含真实浏览器回放。
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { Cdp, EXTRACT_JS, createPageTarget, evaluateString, launch } from '../../reference/extract.mjs';
import { dictionaryPaths } from './run.mjs';
import { restoreExpression, validateGroups } from './offline.mjs';
import { buildHostHtml, freezeDocument, isOfflineSnapshot, loadJobs, parserNormalize } from './snapshot.mjs';

test('正式版与测试版数据库、词典目录必须成对识别，禁止跨目录混搭', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'fl-data-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const paths = (/** @type {string} */ prefix) => ({
    database: join(root, prefix + 'support', 'fushi.db'),
    resourceRoot: join(root, prefix + 'documents', 'dictionaryResources'),
  });
  mkdirSync(join(root, 'support'));
  writeFileSync(paths('').database, '');
  mkdirSync(paths('app-').resourceRoot, { recursive: true });
  assert.throws(() => dictionaryPaths(root));
  mkdirSync(paths('').resourceRoot, { recursive: true });
  assert.deepEqual(dictionaryPaths(root), paths(''));
  mkdirSync(join(root, 'app-support'));
  writeFileSync(paths('app-').database, '');
  assert.throws(() => dictionaryPaths(root));
});

test('抽样清单隔离上次留下的文件，拒绝空跑和错误编号', (t) => {
  const work = mkdtempSync(join(tmpdir(), 'fl-export-'));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  mkdirSync(join(work, 'export', 'cases'), { recursive: true });
  writeFileSync(join(work, 'export', 'cases', 'q002.json'), '{}');
  const setIds = (/** @type {string[]} */ caseIds) => writeFileSync(join(work, 'export', 'dictionaries.local.json'),
    JSON.stringify({ dictionaries: [], caseIds }));
  setIds(['q001']);
  assert.deepEqual(loadJobs({ work, only: [] }).jobs.map((j) => j.id), ['q001']);
  setIds(['../q001']);
  assert.throws(() => loadJobs({ work, only: [] }));
  setIds([]);
  assert.throws(() => loadJobs({ work, only: [] }));
});

test('离线行组清单只允许唯一的数字路径，不接受表达式、选择器和头部节点', () => {
  for (const invalid of ['', '0/0/0', '1/0', 'body > tbody', '1/0/0,1/0/0', '1/0/01',
    '1/0/-1', '1/0/0);throw 1;', '1/0/0' + '/0'.repeat(126)]) {
    assert.throws(() => restoreExpression(invalid));
  }
  assert.deepEqual(validateGroups('1/0/0,1/0/2'), ['1/0/0', '1/0/2']);
});

const chrome = process.env.CHROME ?? '';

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
  const lost = () => ev('String(window.__flFreezeStats.formStateLost)');
  return { ev, mount, freeze, lost };
}

test('快照保留选项实际状态和文本区首行，不保存实时输入', {
  skip: !existsSync(chrome) && '需要 CHROME',
}, async (t) => {
  const { ev, mount, freeze, lost } = await browserPage(t);
  const state = () => ev('JSON.stringify([...document.querySelectorAll("select")].map(s => ' +
    '[...s.selectedOptions].map(o => o.index)))');
  const implicit = '<select><optgroup disabled=""><option>A</option></optgroup><option>B</option></select>';
  await mount('<!doctype html><style>div{width:11px} select:has(.pick:checked)+div{width:83px}</style>' +
    '<select><optgroup label="G"><option selected>A</option><option class="pick">B</option></optgroup></select><div></div>' +
    '<select multiple><option selected>A</option><option>B</option><option>C</option></select>' +
    '<select size="3"><option selected>A</option><option>B</option></select>' + implicit +
    '<textarea>\n\nA &amp; B</textarea>');
  await ev('(() => { const [single, multi, list] = document.querySelectorAll("select");' +
    'single.selectedIndex = 1; multi.options[0].selected = false; multi.options[1].selected = true;' +
    'multi.options[2].selected = true; list.selectedIndex = -1; return "ok" })()');
  const expected = '[[1],[1,2],[],[1]]';
  assert.equal(await state(), expected);
  const before = await ev(EXTRACT_JS);
  const html = await freeze();
  assert.equal(await lost(), 'false');
  assert.equal(await state(), expected);
  assert.equal(await ev(EXTRACT_JS), before);
  await mount(html);
  assert.equal(await state(), expected);
  assert.ok(html.includes(implicit));
  assert.equal(await ev('document.querySelector("textarea").defaultValue'), '\nA & B');
  assert.equal(await ev(EXTRACT_JS), before);
  await freeze();
  assert.equal(await lost(), 'false');

  // 两种情况都能维持原有几何，但静态 HTML 不能同时表达原 DOM 和当前状态。
  await mount('<!doctype html><select><option>A</option></select>');
  await ev('document.querySelector("select").selectedIndex = -1; "ok"');
  await freeze();
  assert.equal(await lost(), 'true');
  await mount('<!doctype html><textarea>base</textarea><input type="password">');
  await ev('document.querySelector("textarea").value = "sample-edit";' +
    'document.querySelector("input").value = "sample-pass"; "ok"');
  const dirty = await freeze();
  assert.equal(await lost(), 'true');
  assert.doesNotMatch(dirty, /sample-edit|sample-pass/);
  assert.ok(dirty.includes('<textarea>base</textarea>'));
});

test('快照保留复选框与各表单内的单选互斥，半选标记为失真', {
  skip: !existsSync(chrome) && '需要 CHROME',
}, async (t) => {
  const { ev, mount, freeze, lost } = await browserPage(t);
  const states = () => ev('JSON.stringify([...document.querySelectorAll("input[type=checkbox],input[type=radio]")].map(el => el.checked))');
  await mount('<!doctype html><style>i{display:block;width:11px}input:checked+i{width:83px}</style>' +
    '<input type="checkbox"><i></i><input type="checkbox" checked><i></i>' +
    '<form><input type="radio" name="pair" checked><i></i><input type="radio" name="pair"><i></i></form>' +
    '<form><input type="radio" name="pair" checked><i></i></form>' +
    '<input type="text"><input type="password">');
  await ev('(() => { const inputs = document.querySelectorAll("input");' +
    'inputs[0].checked = true; inputs[1].checked = false; inputs[3].checked = true;' +
    'inputs[5].value = "sample-edit"; inputs[6].value = "sample-pass"; return "ok" })()');
  const expected = '[true,false,false,true,true]';
  assert.equal(await states(), expected);
  const before = await ev(EXTRACT_JS);
  const html = await freeze();
  assert.equal(await lost(), 'false');
  assert.doesNotMatch(html, /sample-edit|sample-pass/);
  assert.equal(await states(), expected);
  await mount(html);
  assert.equal(await states(), expected);
  assert.equal(await ev(EXTRACT_JS), before);

  await ev('document.querySelector("input").indeterminate = true; "ok"');
  await freeze();
  assert.equal(await lost(), 'true');
});

test('三层动态锚点回放保持原路径、样式与字素几何，不重放宿主脚本', {
  skip: !existsSync(chrome) && '需要 CHROME',
}, async (t) => {
  const { ev, mount } = await browserPage(t);
  await mount('<!doctype html><head><style>a a {display:inline-block; padding:4px} a a a {font-size:28px}</style>' +
    '<script data-fl-host-shim>window.__ran = true</script></head><body><a href="#outer">L<span>text</span>R</a></body>');
  await ev('const span = document.querySelector("span"); const inner = document.createElement("a");' +
    'inner.href="#inner"; inner.textContent="中"; const leaf = document.createElement("a");' +
    'leaf.textContent="A"; leaf.setAttribute("title","x&y"); inner.append(leaf); span.append(inner); "ok"');
  const initial = await ev(EXTRACT_JS);
  const html = await ev('(' + freezeDocument.toString() + ')({}, "", [], false, "data-fl-matrix-layer-order")');
  assert.doesNotMatch(html, /window.__ran/);
  assert.equal((html.match(/<fl-frozen-anchor[ >]/g) ?? []).length, 2);
  await mount(html);
  assert.equal(await ev('document.querySelector("a a a").title'), 'x&y');
  assert.deepEqual(JSON.parse(await ev(EXTRACT_JS)), JSON.parse(initial));
  // 离线模式只认宿主静态脚本的哈希，词典后来插入的脚本不执行。
  const popup = mkdtempSync(join(tmpdir(), 'fl-popup-'));
  t.after(() => rmSync(popup, { recursive: true, force: true }));
  for (const name of ['popup.css', 'selection.js', 'dict-media.js']) writeFileSync(join(popup, name), '');
  writeFileSync(join(popup, 'popup.js'), 'window.__trusted = true;');
  const host = buildHostHtml(popup, true);
  await mount(host.replace('</body>', '<script>window.__untrusted = true;</script></body>'));
  assert.equal(await ev('String(window.__trusted && !window.__untrusted)'), 'true');
  const frozen = await ev('(' + freezeDocument.toString() + ')({}, "", [], false, "data-fl-matrix-layer-order")');
  assert.ok(isOfflineSnapshot(frozen));
  assert.ok(!isOfflineSnapshot(host));
  assert.ok(!isOfflineSnapshot(frozen.replace('<head>', '<head><script></script>')));
  assert.ok(!isOfflineSnapshot(frozen.replace("connect-src 'none'", 'connect-src *')));

  // 表格原来是网格容器，动态插入的行直接参与 CSS 选择器匹配。采集时不能改变活页 DOM。
  await ev('document.body.innerHTML = "<table></table>";' +
    'document.querySelector("table").appendChild(document.createElement("tr")).appendChild(document.createElement("td"));' +
    'const rules = document.createElement("style"); rules.textContent = "table{display:grid} table > tr > td{width:70px;height:12px}";' +
    'document.head.append(rules); "ok"');
  const before = await ev(EXTRACT_JS);
  const paths = await ev('(' + parserNormalize.toString() + ')("data-fl-matrix-layer-order", true).join(",")');
  assert.equal(paths, '1/0/0');
  assert.equal(await ev(EXTRACT_JS), before);
  const saved = await ev('(' + freezeDocument.toString() + ')({}, "", [], false, "data-fl-matrix-layer-order")');
  await mount(saved);
  assert.notEqual(await ev(EXTRACT_JS), before);
  await assert.rejects(ev('String(' + restoreExpression('1/0/0/0') + ')'));
  await ev('document.querySelector("tbody").id = "authored"; "ok"');
  await assert.rejects(ev('String(' + restoreExpression(paths) + ')'));
  await ev('document.querySelector("tbody").removeAttribute("id"); "ok"');
  assert.equal(await ev('String(' + restoreExpression(paths) + ')'), '1');
  assert.equal(await ev(EXTRACT_JS), before);


});

const engine = process.env.FL_ENGINE ?? '';
test('锚点恢复仅在显式启用后生效，数量不符时拒绝输出', {
  skip: !existsSync(engine) && '需要 FL_ENGINE',
}, (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-anchor-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const path = join(dir, 'test.html');
  writeFileSync(path, '<!doctype html><style>a, span {display:block} a a { width: 37px; height: 9px; }</style>' +
    '<body><a><span><fl-frozen-anchor></fl-frozen-anchor></span></a></body>');
  const run = (/** @type {string[]} */ args) => spawnSync(engine, [path, ...args], { encoding: 'utf8' });
  const get = (/** @type {string[]} */ args) => {
    const r = run(args);
    assert.equal(r.status, 0, r.stderr);
    return JSON.parse(r.stdout).root.children[1].children[0].children[0].children[0];
  };
  assert.equal(get([]).tag, 'fl-frozen-anchor');
  const restored = get(['--restore-nested-anchors', '1']);
  assert.equal(restored.tag, 'a');
  assert.equal(restored.path, '1/0/0/0');
  assert.equal(restored.rect.width, 37);
  assert.equal(run(['--restore-nested-anchors', '2']).status, 2);
});
