import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { accountForRuntime, failedPixels, geometryDifferences } from './engine.mjs';
import { writeReport } from './report.mjs';
import {
  completeSnapshots, digest, ENGINE_FILE, invalidate, measuredDirection, snapshotInputs, validateResults, verifySnapshots,
} from './snapshot-batch.mjs';
import { buildInjectJs, loadJobs } from './snapshot.mjs';

test('错误的查词 JSON 不能被当成可用的空结果', () => {
  const options = { kanjiResults: [], styles: {}, width: 480, height: 480, article: null };
  assert.throws(() => buildInjectJs({ ...options, popupJson: 'not-json' }), /不是合法 JSON/);
  assert.throws(() => buildInjectJs({ ...options, popupJson: '{}' }), /不是条目列表/);
  assert.ok(buildInjectJs({ ...options, popupJson: '[]' }).includes('window.renderPopup()'));
});

test('整条阅读按实际容器排向计分，声明竖排后退回横排不算竖排实测', () => {
  assert.equal(measuredDirection({ host: 'popup' }), true);
  assert.equal(measuredDirection({ host: 'article-v' }), false);
  for (const articleWritingMode of ['horizontal-tb', 'vertical-rl', 'vertical-lr']) {
    assert.equal(measuredDirection({ host: 'article-h', articleWritingMode }), articleWritingMode === 'horizontal-tb');
    assert.equal(measuredDirection({ host: 'article-v', articleWritingMode }), articleWritingMode !== 'horizontal-tb');
  }
});

test('几何与像素计分拒绝超时、元数据错配和空结果冒充通过', () => {
  const ok = { code: 0, timedOut: false, stdout: '[]' };
  const mismatch = { ...ok, code: 1, stdout: '[{"kind":"box_rect","path":"1"}]' };
  assert.deepEqual(geometryDifferences(ok), []);
  assert.equal(geometryDifferences(mismatch)[0].kind, 'box_rect');
  for (const invalid of [
    { ...ok, code: 1 }, { ...ok, timedOut: true }, { ...mismatch, code: 0 }, { ...mismatch, code: 2 },
    { ...ok, stdout: '{"length":0}' }, { ...mismatch, stdout: '[{"kind":"meta"}]' }, { ...ok, stdout: '' },
  ]) assert.throws(() => geometryDifferences(invalid));
  const l2 = { mode: 'l2-edge-mask', width: 3, height: 2, total_pixels: 6, failed_pixels: 0, passed: true };
  const failed = { ...l2, passed: false, failed_pixels: 1 };
  assert.equal(failedPixels({ ...ok, stdout: JSON.stringify(l2) }), 0);
  assert.equal(failedPixels({ ...mismatch, stdout: JSON.stringify(failed) }), 1);
  assert.throws(() => failedPixels({ ...ok, timedOut: true, stdout: JSON.stringify(l2) }));
  for (const delta of [{ failed_pixels: null }, { passed: false }, { total_pixels: 9 }, { mode: 'l3-exact' }, failed]) {
    assert.throws(() => failedPixels({ ...ok, stdout: JSON.stringify({ ...l2, ...delta }) }));
  }
});

test('同时记录几何之外的全部原因，不因表格行组差异漏掉任意一项', () => {
  const result = { fidelity: /** @type {const} */ ('table-rowgroup'), fidelityKinds: { box_rect: 2 } };
  const state = {
    formStateLost: true, editedInput: true, scrolled: true, canvasContextObserved: true,
    modalDialog: true, openPopover: true, frameStateLost: true, adoptedStyles: true,
    timedOut: true, errors: 1, blocked: 2,
  };
  accountForRuntime(result, state);
  accountForRuntime(result, state);
  assert.equal(result.fidelity, 'mismatch');
  assert.deepEqual(result.fidelityKinds, {
    box_rect: 2, form_state: 1, scroll_offset: 1, canvas_context: 1, missing_frame: 1, adopted_styles: 1,
    host_script: 1, host_unstable: 1, blocked_request: 1, modal_dialog: 1, open_popover: 1,
  });
});

/** @param {import('node:test').TestContext} t */
function sample(t) {
  const work = mkdtempSync(join(tmpdir(), 'fl-host-batch-'));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  for (const dir of ['export/cases', 'host', 'snapshots/popup', 'live/popup', 'features/popup']) {
    mkdirSync(join(work, dir), { recursive: true });
  }
  const caseIds = ['q001', 'q002'];
  writeFileSync(join(work, 'export', 'dictionaries.local.json'), JSON.stringify({ dictionaries: [], caseIds }));
  writeFileSync(join(work, 'export', 'styles.json'), '{}');
  writeFileSync(join(work, 'host', 'popup-host.html'), '<p>host</p>');
  for (const id of caseIds) {
    writeFileSync(join(work, 'export', 'cases', id + '.json'), JSON.stringify({ id }));
    writeFileSync(join(work, 'snapshots', 'popup', id + '.html'), '<p>' + id + '</p>');
    writeFileSync(join(work, 'live', 'popup', id + '.json'), JSON.stringify({ id }));
    writeFileSync(join(work, 'features', 'popup', id + '.json'), JSON.stringify({ stable: { scrolled: false } }));
  }
  const { jobs } = loadJobs({ work, only: [] });
  const inputs = snapshotInputs(work, jobs);
  const rows = jobs.map(({ id, hostKey: host, format }) => ({
    id, host, format, snapshot: true, reference: true, pass: true, engineExit: 0, fidelity: 'exact',
    fidelityKinds: {}, mismatchCount: 0, mismatches: [],
  }));
  return { work, jobs, inputs, rows };
}

test('重录中断、部分更新与混批不能复用同名快照，只有当前清单内的子集可单独复核', (t) => {
  const { work, jobs, inputs } = sample(t);
  const first = [jobs[0]];
  assert.throws(() => loadJobs({ work, only: ['q001', 'q003'] }));
  assert.throws(() => loadJobs({ work, only: ['q001', 'q001'] }));
  assert.throws(() => verifySnapshots(work, jobs, false));
  completeSnapshots(work, jobs, inputs, false);
  assert.equal(verifySnapshots(work, jobs, false), verifySnapshots(work, first, false));
  assert.throws(() => verifySnapshots(work, first, true));
  assert.throws(() => verifySnapshots(work, first, false, true), /snapshot --pixels/);
  for (const file of ['export/styles.json', 'export/cases/q001.json', 'host/popup-host.html',
    'features/popup/q001.json', 'snapshots/popup/q001.html', 'live/popup/q001.json']) {
    const path = join(work, file);
    const bytes = readFileSync(path);
    writeFileSync(path, 'changed');
    assert.throws(() => verifySnapshots(work, jobs, false), /不匹配/);
    writeFileSync(path, bytes);
  }
  invalidate(work, 'snapshot');
  assert.throws(() => verifySnapshots(work, jobs, false), /未完成/);
  completeSnapshots(work, first, snapshotInputs(work, first), false);
  assert.ok(verifySnapshots(work, first, false));
  assert.throws(() => verifySnapshots(work, jobs, false), /不匹配/);
  writeFileSync(join(work, 'export/cases/q002.json'), 'changed');
  assert.throws(() => completeSnapshots(work, jobs, inputs, false), /发生变化/);
});

test('独立报告复核每个宿主、计分与本轮状态，拒绝旧引擎记录和错页', (t) => {
  const { work, jobs, inputs, rows } = sample(t);
  completeSnapshots(work, jobs, inputs, false);
  const reportOut = join(work, 'report.md');
  const report = () => writeReport({ work, reportOut });
  const save = (/** @type {unknown[]} */ results) => {
    const source = JSON.stringify(results);
    writeFileSync(join(work, 'results.local.json'), source);
    writeFileSync(join(work, ENGINE_FILE), JSON.stringify({
      complete: true, only: [], offline: false, pixels: false,
      snapshotDigest: verifySnapshots(work, jobs, false), resultsDigest: digest(source),
    }));
  };
  save(rows);
  report();
  const original = readFileSync(reportOut, 'utf8');
  assert.match(original, /参考端可判且保真 2；引擎通过 2\/2/);
  invalidate(work, 'engine');
  assert.throws(report, /重跑 engine/);
  for (const altered of [
    rows[0], { ...rows[1], pass: false }, { ...rows[1], reference: false }, { ...rows[1], engineExit: 2 },
    { ...rows[1], mismatchCount: 1 }, { ...rows[1], host: 'article-v' }, { ...rows[1], pixels: { pass: true } },
    { ...rows[1], fidelityKinds: { scroll_offset: 1 } }, { ...rows[1], fidelity: 'table-rowgroup' },
    { ...rows[1], snapshotFailedPixels: 0 }, { ...rows[1], engineExit: undefined },
  ]) {
    save([rows[0], altered]);
    assert.throws(report);
  }
  assert.throws(() => validateResults(jobs, rows, true), /L2/);
  const verified = rows.map((row) => ({
    ...row, snapshotFailedPixels: 0, pixels: { painter: 'tiny-skia', pass: true, failedPixels: 0 },
  }));
  validateResults(jobs, verified, true);
  assert.throws(() => validateResults(jobs, [{ ...verified[0], snapshotFailedPixels: 1 }, verified[1]], true));
  assert.throws(() => validateResults(jobs, [{ ...verified[0], pixels: { ...verified[0].pixels, failedPixels: 2 } }, verified[1]], true));
  writeFileSync(join(work, 'features/popup/q002.json'), JSON.stringify({ stable: { scrolled: true } }));
  completeSnapshots(work, jobs, inputs, false);
  save(rows);
  assert.throws(report, /运行时失真/);
  assert.equal(readFileSync(reportOut, 'utf8'), original);
});

test('逐页区分参考端失败、行组偏差和引擎失败，只有实际渲染后才允许报告像素数', (t) => {
  const { jobs, rows } = sample(t);
  const unscored = { ...rows[0], reference: false, referenceError: 'font-fallback', fidelity: null, pass: null, engineExit: null };
  const group = { ...rows[1], fidelity: 'table-rowgroup', fidelityKinds: { box_rect: 1 }, snapshotFailedPixels: 0 };
  const failed = {
    ...rows[1], engineExit: 101, engineError: 'panic', pass: false, snapshotFailedPixels: 0,
    pixels: { painter: 'tiny-skia', pass: false, failedPixels: null },
  };
  validateResults(jobs, [unscored, group], true);
  validateResults(jobs, [unscored, failed], true);
  for (const delta of [{ referenceError: 'missing' }, { pass: false }, { snapshotFailedPixels: 0 }, { pixels: failed.pixels }]) {
    assert.throws(() => validateResults(jobs, [{ ...unscored, ...delta }, group], true), /缺少参考答案/);
  }
  for (const fidelityKinds of [{ scroll_offset: 1 }, { box_rect: 0 }, { fragment_rect: 1.5 }]) {
    assert.throws(() => validateResults(jobs, [unscored, { ...group, fidelityKinds }], true), /失真种类/);
  }
  const scored = { ...failed.pixels, failedPixels: 2 };
  assert.throws(() => validateResults(jobs, [unscored, { ...group, pixels: scored }], true), /L2/);
  assert.throws(() => validateResults(jobs, [unscored, { ...failed, pixels: scored }], true), /L2/);
  assert.throws(() => validateResults(jobs, [unscored, { ...failed, engineError: undefined }], true), /L1/);
});

test('L1 保留完整差异总数和前 400 条摘要，拒绝短缺或越界', (t) => {
  const { jobs, rows } = sample(t);
  const mismatches = Array.from({ length: 401 }, (_, index) => ({ kind: 'cluster_rect', index }));
  const row = { ...rows[1], mismatchCount: mismatches.length, pass: false };
  validateResults(jobs, [rows[0], { ...row, mismatches: mismatches.slice(0, 400) }], false);
  for (const length of [399, 401]) {
    assert.throws(() => validateResults(jobs, [rows[0], { ...row, mismatches: mismatches.slice(0, length) }], false), /L1/);
  }
});
