// 原创宿主替身走生产快照路径，覆盖跨子文档的运行时状态，不读取用户数据。
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { openSnapshotTestPage } from './snapshot-test-page.mjs';
import { hasScrollOffset, runSnapshots } from './snapshot.mjs';
import { compareSnapshots } from './engine.mjs';
import { writeReport } from './report.mjs';

const chrome = process.env.CHROME ?? '';
const engine = process.env.FL_ENGINE ?? '';
const differ = join(dirname(engine), process.platform === 'win32' ? 'fl-conformance.exe' : 'fl-conformance');
const browser = { skip: !existsSync(chrome) && '需要 CHROME' };

test('输入框只报告实时值是否可还原，默认范围、颜色和非法数值不误报', browser, async (t) => {
  const { ev, mount, freeze } = await openSnapshotTestPage(t, chrome);
  await mount('<!doctype html><input type="range" min="30" max="60" step="7"><input type="color">' +
    '<input type="number" value="abc"><input type="text" value="value"><input type="password"><input type="file">');
  const edited = () => ev('String(window.__flFreezeStats.editedInput)');
  const original = await freeze();
  assert.equal(await edited(), 'false');
  for (const [type, value] of [['range', '30'], ['color', '#fbadef'], ['number', '99'], ['text', 'edited-text'], ['password', 'volatile']]) {
    await mount(original);
    await ev('document.querySelector("input[type=' + type + ']").value=' + JSON.stringify(value) + '; "ok"');
    assert.equal(await freeze(), original);
    assert.equal(await edited(), 'true', type);
  }
});

test('表单同名控件不掩盖滚动，另一文档创建的控件按当前文档回放', browser, async (t) => {
  const { ev, mount, freeze } = await openSnapshotTestPage(t, chrome);
  await mount('<!doctype html><form style="height:40px;overflow:auto"><input name="scrollTop">' +
    '<input name="shadowRoot"><div style="height:500px"></div></form>');
  const scroll = () => ev('String((' + hasScrollOffset.toString() + ')())');
  assert.equal(await scroll(), 'false');
  await ev('document.querySelector("form").scrollTo(0,20); "ok"');
  assert.equal(await scroll(), 'true');
  await ev('const frame = document.createElement("iframe"); document.body.append(frame);' +
    'const box = frame.contentDocument.createElement("input"); box.type = "checkbox"; box.checked = true;' +
    'document.body.append(box); frame.remove(); "ok"');
  await mount(await freeze());
  assert.equal(await ev('String(document.querySelector("input[type=checkbox]").checked)'), 'true');
});

/** @param {import('node:test').TestContext} t */
function syntheticPopup(t) {
  const work = mkdtempSync(join(tmpdir(), 'fl-host-state-'));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const popup = join(work, 'fushi', 'assets', 'popup');
  mkdirSync(popup, { recursive: true });
  const dir = join(work, 'export');
  mkdirSync(join(dir, 'cases'), { recursive: true });
  const caseIds = ['q001', 'q002', 'q003', 'q004'];
  writeFileSync(join(dir, 'dictionaries.local.json'), JSON.stringify({ dictionaries: [], caseIds }));
  writeFileSync(join(dir, 'styles.json'), '{}');
  for (const id of caseIds) {
    writeFileSync(join(dir, 'cases', id + '.json'), JSON.stringify({
      dictionaries: [], popupJson: JSON.stringify([{ useFrame: id === 'q002', focus: id === 'q003', text: id === 'q004' }]), media: {}, assets: {},
    }));
  }
  writeFileSync(join(popup, 'popup.css'), '#focus{height:24px;width:24px;background:blue;outline:none}#focus:focus{background:red}');
  writeFileSync(join(popup, 'dict-media.js'),
    'function rewriteDictionaryMediaPath(){} function rewriteDictLinksInTree(){} function rewriteDictLinks(){}');
  writeFileSync(join(popup, 'selection.js'), '');
  writeFileSync(join(popup, 'popup.js'), 'window.renderPopup = function() {' +
    '  if (lookupEntries[0].text) {' +
    '    window._renderInProgress = true; flutter_inappwebview.callHandler("popupRendered", null, 1);' +
    '    setTimeout(() => {' +
    '      window._renderInProgress = false; flutter_inappwebview.callHandler("popupRendered", null, 0);' +
    '    }, 75);' +
    '    setTimeout(() => {' +
    '      document.getElementById("entries-container").textContent="日";' +
    '      flutter_inappwebview.callHandler("popupRendered", null, 1);' +
    '    }, 650);' +
    '    return;' +
    '  }' +
    '  if (lookupEntries[0].useFrame) {' +
    '    const outer = document.createElement("iframe"); document.body.append(outer);' +
    '    const frame = outer.contentDocument.createElement("iframe"); outer.contentDocument.body.append(frame);' +
    '    const doc = frame.contentDocument;' +
    '    doc.body.innerHTML = "<input type=password><textarea>text</textarea><canvas></canvas>" +' +
    '      "<div style=\u0027height:30px;overflow:auto\u0027><p style=\u0027height:100px\u0027></p></div><dialog></dialog><div popover=manual></div>";' +
    '    doc.querySelector("input").value = "volatile-edit"; doc.querySelector("textarea").value = "volatile-area";' +
    '    doc.querySelector("canvas").getContext("2d").fillRect(0, 0, 1, 1);' +
    '    doc.querySelector("div").scrollTop = 15; doc.querySelector("dialog").showModal();' +
    '    doc.querySelector("[popover]").showPopover();' +
    '    doc.adoptedStyleSheets = [new frame.contentWindow.CSSStyleSheet()];' +
    '  }' +
    '  if (lookupEntries[0].focus) {' +
    '    const box = document.createElement("div"); box.id = "focus"; box.tabIndex = 0;' +
    '    document.body.append(box); box.focus();' +
    '  }' +
    '  flutter_inappwebview.callHandler("popupRendered", null, 1);' +
    '};');
  return { work, only: [], chrome, fushiRepo: work, articleRepo: '', concurrency: 2, pixels: true };
}

test('两层 iframe 的控件、画布、样式、滚动与顶层状态汇总到各自的宿主', browser, async (t) => {
  const opt = syntheticPopup(t);
  assert.equal(await runSnapshots(opt), 0);
  for (const id of ['q001', 'q002', 'q003', 'q004']) {
    const { stable } = JSON.parse(readFileSync(join(opt.work, 'features', 'popup', id + '.json'), 'utf8'));
    const html = readFileSync(join(opt.work, 'snapshots', 'popup', id + '.html'), 'utf8');
    assert.doesNotMatch(html, /volatile-edit|volatile-area/);
    assert.equal(existsSync(join(opt.work, 'live', 'popup', id + '.png')), id !== 'q002');
    assert.equal(stable.frames, id === 'q002' ? 2 : 0);
    assert.equal(stable.frameStateLost, false);
    assert.equal(stable.rendered, 1);
    if (id === 'q004') assert.match(html, />日<\/div>/);
    for (const key of ['formStateLost', 'editedInput', 'scrolled', 'modalDialog', 'openPopover', 'canvasContextObserved', 'adoptedStyles']) {
      assert.equal(stable[key], id === 'q002', key);
    }
    if (id === 'q002') assert.match(html, /<textarea>text<\/textarea>/);
  }
  await t.test('从相同原页取证到引擎与报告，只有可还原页面计入 L2', {
    skip: !existsSync(engine) && '需要 FL_ENGINE',
  }, async () => {
    assert.equal(await compareSnapshots(opt, engine, differ), 0);
    const path = join(opt.work, 'results.local.json');
    const [simple, nested, focused, text] = JSON.parse(readFileSync(path, 'utf8'));
    assert.equal(simple.fidelity, 'exact');
    assert.equal(simple.engineExit, 0);
    assert.equal(simple.pass, true);
    assert.equal(simple.mismatchCount, 0);
    assert.equal(simple.snapshotFailedPixels, 0);
    assert.equal(simple.pixels.pass, true);
    assert.equal(simple.pixels.failedPixels, 0);
    assert.equal(nested.fidelity, 'mismatch');
    assert.equal(nested.pixels, undefined);
    for (const reason of ['form_state', 'scroll_offset', 'modal_dialog', 'open_popover', 'canvas_context', 'adopted_styles']) {
      assert.equal(nested.fidelityKinds[reason], 1, reason);
    }
    // 同一段 HTML 和 L1 仍会丢掉仅由焦点引发的颜色变化。
    assert.equal(focused.fidelity, 'mismatch');
    assert.equal(focused.snapshotFailedPixels, 24 * 24);
    assert.deepEqual(focused.fidelityKinds, { live_pixels: 1 });
    assert.equal(focused.pixels, undefined);
    // Windows 系统临时目录与仓库不一定同盘。诊断模式下也必须真正加载到锁定字体。
    assert.equal(text.fidelity, 'exact');
    const dump = JSON.parse(readFileSync(join(opt.work, 'engine', 'popup', text.id + '.json'), 'utf8'));
    const cluster = dump.root.children[1].children[0].texts[0].clusters[0];
    assert.equal(cluster.text, '日');
    assert.ok(cluster.rects.some((rect) => rect.width > 0 && rect.height > 0));
    assert.equal(typeof text.pixels.failedPixels, 'number');
    const reportOut = join(opt.work, 'report.md');
    const report = () => writeReport({ work: opt.work, reportOut });
    report();
    const saved = readFileSync(reportOut, 'utf8');
    assert.doesNotMatch(saved, /q001|q002|q003|q004|volatile-edit|volatile-area/);
    assert.match(saved, /截图逐像素一致 2\/3/);
    assert.match(saved, /1 个用例无法静态还原表单状态/);
    const shot = join(opt.work, 'live', 'popup', 'q001.png');
    const image = readFileSync(shot);
    writeFileSync(shot, 'not an image');
    assert.throws(report, /活页截图/);
    writeFileSync(shot, image);
    writeFileSync(path, JSON.stringify([simple]));
    assert.throws(report, /不完整/);
    assert.equal(readFileSync(reportOut, 'utf8'), saved);
  });
});

test('离线比对逐页恢复脚本生成的表格行，不把相邻页的行组路径用于其它快照', {
  skip: (!existsSync(chrome) || !existsSync(engine)) && '需要 CHROME 与 FL_ENGINE',
}, async (t) => {
  const opt = { ...syntheticPopup(t), offline: true };
  const counts = { q001: 0, q002: 1, q003: 2, q004: 0 };
  for (const [id, tables] of Object.entries(counts)) {
    writeFileSync(join(opt.work, 'export', 'cases', id + '.json'), JSON.stringify({
      dictionaries: [], popupJson: JSON.stringify([{ tables }]), media: {}, assets: {},
    }));
  }
  const popup = join(opt.work, 'fushi', 'assets', 'popup');
  writeFileSync(join(popup, 'popup.css'), 'table > tr > td { width:20px; height:16px; background:blue; padding:0 }');
  writeFileSync(join(popup, 'popup.js'), `
    window.renderPopup = function () {
      for (let i = 0; i < lookupEntries[0].tables; i++) {
        const table = document.createElement('table');
        const row = document.createElement('tr');
        row.append(document.createElement('td'));
        table.append(row);
        document.getElementById('entries-container').append(table);
      }
      flutter_inappwebview.callHandler('popupRendered', null, 1);
    };`);
  assert.equal(await runSnapshots(opt), 0);
  assert.equal(await compareSnapshots(opt, engine, differ), 0);
  const results = JSON.parse(readFileSync(join(opt.work, 'results.local.json'), 'utf8'));
  assert.deepEqual(results.map((row) => row.id), Object.keys(counts));
  for (const row of results) {
    const { stable } = JSON.parse(readFileSync(join(opt.work, 'features', 'popup', row.id + '.json'), 'utf8'));
    assert.equal(stable.parserFixes.length, counts[row.id]);
    assert.equal(row.fidelity, 'exact');
    assert.equal(row.snapshotFailedPixels, 0);
    assert.equal(row.engineExit, 0);
    assert.equal(row.pass, true);
    assert.equal(row.pixels.failedPixels, 0);
    const dump = JSON.parse(readFileSync(join(opt.work, 'engine', 'popup', row.id + '.json'), 'utf8'));
    const tables = dump.root.children[1].children[0].children ?? [];
    assert.equal(tables.length, counts[row.id]);
    for (const table of tables) assert.equal(table.children[0].tag, 'tr');
  }
});
