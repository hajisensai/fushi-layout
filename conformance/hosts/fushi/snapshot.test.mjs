// node --test conformance/hosts/fushi/snapshot.test.mjs；设置 CHROME 时包含真实浏览器回放。
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { EXTRACT_JS } from '../../reference/extract.mjs';
import { dictionaryPaths } from './run.mjs';
import { restoreExpression, validateGroups } from './offline.mjs';
import { buildHostHtml, isOfflineSnapshot, loadJobs, parserNormalize } from './snapshot.mjs';
import { openSnapshotTestPage } from './snapshot-test-page.mjs';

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
const engine = process.env.FL_ENGINE ?? '';

/** @param {import('node:test').TestContext} t @param {string} html */
function engineSnapshot(t, html) {
  const dir = mkdtempSync(join(tmpdir(), 'fl-anchor-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const path = join(dir, 'test.html');
  writeFileSync(path, html);
  const run = (/** @type {number | undefined} */ count) => {
    const args = count === undefined ? [] : ['--restore-nested-anchors', String(count)];
    return spawnSync(engine, [path, ...args], { encoding: 'utf8', timeout: 30000 });
  };
  return {
    /** @param {number} [count] */
    read(count) {
      const r = run(count);
      assert.equal(r.status, 0, r.error?.message || r.stderr);
      return JSON.parse(r.stdout).root;
    },
    /** @param {number} count */
    rejectMismatch(count) {
      const r = run(count);
      assert.equal(r.status, 2, r.error?.message || r.stderr);
      assert.equal(r.stdout, '');
      assert.match(r.stderr, /嵌套链接恢复数量不符/);
    },
  };
}

/** @typedef {{tag: string, path: string, children?: Box[]}} Box */
/** @param {Box} node @returns {string[]} */
function anchorPaths(node) {
  const here = node.tag === 'a' || node.tag === 'fl-frozen-anchor' ? [node.tag + ':' + node.path] : [];
  return here.concat((node.children ?? []).flatMap(anchorPaths));
}

test('内联样式表按当前启用状态、媒体条件和 CSSOM 规则顺序回放，静态原文保持不变', {
  skip: !existsSync(chrome) && '需要 CHROME',
}, async (t) => {
  const { ev, mount, freeze } = await openSnapshotTestPage(t, chrome);
  const last = '<style media="  ScReEn  ">/* 保留原文 */ #box{ margin-top:11px }</style>';
  await mount('<!doctype html><head>' +
    '<style>#box { width:12px; height:13px }</style>' +
    '<style id="off">#box { width:78px }</style>' +
    '<style id="hide" media="screen">#box { height:79px }</style>' +
    '<style id="show" media="print">#box { padding-left:7px }</style>' +
    '<style id="drop">#box { padding-bottom:21px }</style>' +
    '<style id="nested">@media screen { @media (min-width:1px) { #box { padding-right:6px } } }</style>' +
    '<style id="add"></style>' + last + '</head><body><div id="box" style="margin-left: 3px"></div></body>');
  await ev(`(() => {
    const sheet = id => document.getElementById(id).sheet;
    sheet('off').disabled = true;
    sheet('hide').media.mediaText = 'not all';
    sheet('show').media.mediaText = 'all';
    sheet('drop').deleteRule(0);
    sheet('nested').cssRules[0].cssRules[0].insertRule('#box { padding-right:23px }', 1);
    sheet('add').insertRule('#box { margin-top:17px; margin-right:5px }');
    return 'ok';
  })()`);
  const values = async () => JSON.parse(await ev(`(() => {
    const s = getComputedStyle(document.getElementById('box'));
    return JSON.stringify([s.width, s.height, s.paddingLeft, s.paddingBottom, s.paddingRight,
      s.marginRight, s.marginTop, s.marginLeft]);
  })()`));
  const live = await values();
  assert.deepEqual(live, ['12px', '13px', '7px', '0px', '23px', '5px', '11px', '3px']);
  const before = await ev(EXTRACT_JS);
  const html = await freeze();
  assert.equal(await ev('String(window.__flFreezeStats.cssom)'), '3');
  assert.ok(html.includes(last));
  assert.equal(await ev(EXTRACT_JS), before);
  await mount(html);
  assert.deepEqual(await values(), live);
  assert.equal(await ev(EXTRACT_JS), before);
});

test('三层动态锚点回放保持原路径、样式与字素几何，不重放宿主脚本', {
  skip: !existsSync(chrome) && '需要 CHROME',
}, async (t) => {
  const { ev, mount, freeze } = await openSnapshotTestPage(t, chrome);
  await mount('<!doctype html><head><style>a a {display:inline-block; padding:4px} a a a {font-size:28px}</style>' +
    '<script data-fl-host-shim>window.__ran = true</script></head><body><a href="#outer">L<span>text</span>R</a></body>');
  await ev('const span = document.querySelector("span"); const inner = document.createElement("a");' +
    'inner.href="#inner"; inner.textContent="中"; const leaf = document.createElement("a");' +
    'leaf.textContent="A"; leaf.setAttribute("title","x&y"); inner.append(leaf); span.append(inner); "ok"');
  const initial = await ev(EXTRACT_JS);
  const html = await freeze();
  assert.doesNotMatch(html, /window.__ran/);
  assert.equal((html.match(/<fl-frozen-anchor[ >]/g) ?? []).length, 2);
  const { restoredAnchors } = JSON.parse(await ev('JSON.stringify(window.__flFreezeStats)'));
  assert.equal(restoredAnchors, 2);
  await mount(html);
  assert.equal(await ev('document.querySelector("a a a").title'), 'x&y');
  const replay = JSON.parse(await ev(EXTRACT_JS));
  assert.deepEqual(replay, JSON.parse(initial));
  const replayedLinks = anchorPaths(replay);
  assert.deepEqual(replayedLinks, ['a:1/0', 'a:1/0/0/0', 'a:1/0/0/0/0']);

  await t.test('引擎按冻结计数恢复三层链接，少报或多报时拒绝输出', {
    skip: !existsSync(engine) && '需要 FL_ENGINE',
  }, (t) => {
    const snapshot = engineSnapshot(t, html);
    assert.deepEqual(anchorPaths(snapshot.read()), [
      'a:1/0', 'fl-frozen-anchor:1/0/0/0', 'fl-frozen-anchor:1/0/0/0/0',
    ]);
    assert.deepEqual(anchorPaths(snapshot.read(restoredAnchors)), replayedLinks);
    snapshot.rejectMismatch(restoredAnchors - 1);
    snapshot.rejectMismatch(restoredAnchors + 1);
  });

  // 离线模式只认宿主静态脚本的哈希，词典后来插入的脚本不执行。
  const popup = mkdtempSync(join(tmpdir(), 'fl-popup-'));
  t.after(() => rmSync(popup, { recursive: true, force: true }));
  for (const name of ['popup.css', 'selection.js', 'dict-media.js']) writeFileSync(join(popup, name), '');
  writeFileSync(join(popup, 'popup.js'), 'window.__trusted = true;');
  const host = buildHostHtml(popup, true);
  await mount(host.replace('</body>', '<script>window.__untrusted = true;</script></body>'));
  assert.equal(await ev('String(window.__trusted && !window.__untrusted)'), 'true');
  const frozen = await freeze();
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
  const saved = await freeze();
  await mount(saved);
  assert.notEqual(await ev(EXTRACT_JS), before);
  await assert.rejects(ev('String(' + restoreExpression('1/0/0/0') + ')'));
  await ev('document.querySelector("tbody").id = "authored"; "ok"');
  await assert.rejects(ev('String(' + restoreExpression(paths) + ')'));
  await ev('document.querySelector("tbody").removeAttribute("id"); "ok"');
  assert.equal(await ev('String(' + restoreExpression(paths) + ')'), '1');
  assert.equal(await ev(EXTRACT_JS), before);
});

test('锚点恢复仅在显式启用后生效，数量不符时拒绝输出', {
  skip: !existsSync(engine) && '需要 FL_ENGINE',
}, (t) => {
  const snapshot = engineSnapshot(t, '<!doctype html><style>a, span {display:block} a a { width: 37px; height: 9px; }</style>' +
    '<body><a><span><fl-frozen-anchor></fl-frozen-anchor></span></a></body>');
  /** @param {number} [count] */
  function inner(count) {
    return snapshot.read(count).children[1].children[0].children[0].children[0];
  }
  assert.equal(inner().tag, 'fl-frozen-anchor');
  const restored = inner(1);
  assert.equal(restored.tag, 'a');
  assert.equal(restored.path, '1/0/0/0');
  assert.equal(restored.rect.width, 37);
  snapshot.rejectMismatch(2);
});
