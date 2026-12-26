import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { EXTRACT_JS } from '../../reference/extract.mjs';
import { accountForScroll } from './engine.mjs';
import { writeReport } from './report.mjs';
import { openSnapshotTestPage } from './snapshot-test-page.mjs';
import { hasScrollOffset } from './snapshot.mjs';

const chrome = process.env.CHROME ?? '';

test('识别嵌套与单轴滚动，伪元素滚动时即使 L1 完全相同也有偏移', {
  skip: !existsSync(chrome) && '需要 CHROME',
}, async (t) => {
  const { ev, mount, freeze } = await openSnapshotTestPage(t, chrome);
  const scrolled = () => ev('String((' + hasScrollOffset.toString() + ')())');
  await mount('<!doctype html><style>div{width:100px;height:60px;overflow:auto}' +
    'section{width:240px;height:170px}#inner::before,#inner::after{display:block;content:"";width:240px}' +
    '#inner::before{height:30px;background:red}#inner::after{height:200px;background:blue}</style>' +
    '<div id="outer"><section><div id="inner"></div></section></div>');
  assert.equal(await scrolled(), 'false');
  const origin = await ev(EXTRACT_JS);
  for (const [x, y] of [[60, 0], [0, 40], [60, 40]]) {
    await ev('document.getElementById("inner").scrollTo(' + x + ',' + y + '); "ok"');
    assert.equal(await scrolled(), 'true');
    assert.equal(await ev(EXTRACT_JS), origin);
  }
  await ev('document.getElementById("outer").scrollTop = 20; "ok"');
  const offsets = () => ev('JSON.stringify([...document.querySelectorAll("div")].map(e => [e.scrollLeft,e.scrollTop]))');
  assert.equal(await offsets(), '[[0,20],[60,40]]');
  assert.equal(await scrolled(), 'true');
  const html = await freeze();
  assert.equal(await offsets(), '[[0,20],[60,40]]');
  await mount(html);
  assert.equal(await offsets(), '[[0,0],[0,0]]');
  assert.equal(await scrolled(), 'false');
  assert.equal(await ev(EXTRACT_JS), origin);
});

test('分别识别开放影子树和文档视口的滚动，不改变原偏移', {
  skip: !existsSync(chrome) && '需要 CHROME',
}, async (t) => {
  const { ev, mount } = await openSnapshotTestPage(t, chrome);
  const scrolled = () => ev('String((' + hasScrollOffset.toString() + ')())');
  await mount('<!doctype html><div id="host"></div><div style="height:2500px"></div>');
  await ev('const shadow = document.getElementById("host").attachShadow({ mode: "open" });' +
    'shadow.innerHTML = "<div style=\\"height:60px;overflow:auto\\"><p style=\\"height:200px\\">A</p></div>"; "ok"');
  assert.equal(await scrolled(), 'false');
  const box = 'document.getElementById("host").shadowRoot.firstElementChild';
  await ev(box + '.scrollTop = 40; "ok"');
  assert.equal(await scrolled(), 'true');
  assert.equal(await ev('String(' + box + '.scrollTop)'), '40');
  await ev(box + '.scrollTop = 0; window.scrollTo(0,100); "ok"');
  assert.equal(await scrolled(), 'true');
  assert.equal(await ev('String(window.scrollY)'), '100');
  await ev('window.scrollTo(0,0); "ok"');
  assert.equal(await scrolled(), 'false');
});

test('非零滚动不能被相同 L1 或表格行组豁免放行，报告保留原失真种类', (t) => {
  const work = mkdtempSync(join(tmpdir(), 'fl-scroll-'));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  mkdirSync(join(work, 'export'));
  writeFileSync(join(work, 'export', 'dictionaries.local.json'), JSON.stringify({ dictionaries: [] }));
  /** @type {Array<'exact' | 'table-rowgroup' | 'mismatch'>} */
  const states = ['exact', 'exact', 'exact', 'table-rowgroup', 'mismatch'];
  const rows = states.map((fidelity, i) => {
    const row = {
      id: 'q00' + i, host: 'popup', format: 'lookup', snapshot: true, reference: true, pass: true,
      fidelity, fidelityKinds: /** @type {Record<string, number>} */ (i === 4 ? { box_rect: 1 } : {}),
    };
    accountForScroll(row, i === 0 ? undefined : i >= 2);
    return row;
  });
  assert.deepEqual(rows.map((r) => r.fidelity), ['exact', 'exact', 'mismatch', 'mismatch', 'mismatch']);
  assert.deepEqual(rows[4].fidelityKinds, { box_rect: 1, scroll_offset: 1 });
  writeFileSync(join(work, 'results.local.json'), JSON.stringify(rows));
  const reportOut = join(work, 'report.md');
  writeReport({ work, reportOut });
  const report = readFileSync(reportOut, 'utf8');
  assert.match(report, /3 个活页存在非零滚动偏移/);
  assert.ok(report.includes('参考端可判且保真 2；引擎通过 2/2'));
  assert.doesNotMatch(report, /q00[0-4]/);
});
