// 出版排版验收。历史浏览器几何和截图差异单独报告，所有输入和自绘结果须完整。
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {join, resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {isDeepStrictEqual} from 'node:util';
import {loadCases} from '../conformance/corpus/wpt/wpt_manifest.mjs';
import {isEntryPoint} from './entry_point.mjs';
import {caseIds, SUITES, verifyRunPlan} from '../crates/fl_engine/scripts/conformance_report.mjs';

const repo = fileURLToPath(new URL('../', import.meta.url));
const utf8 = new TextDecoder('utf-8', {fatal: true, ignoreBOM: true});

/**
 * 逐行反查只能发现报告里已有的错项。旧清单可能少登某项，或换成同组另一个通过项，
 * 仍给出完全自洽的计数。由同一 Rust 判定器按当前清单重算，包含分组和单列追踪状态。
 * @param {number} status @param {object} report
 * @param {{status: number|null, stdout: Uint8Array, error?: Error, signal?: string|null}} replay
 * @returns {void}
 */
export function verifyCriticalReplay(status, report, replay) {
  assert.ok(status === 0 || status === 1, '关键清单检查工具失败');
  assert.ifError(replay.error);
  assert.ok(!replay.signal && replay.status === status, '关键清单重算失败或退出码不符');
  const current = JSON.parse(utf8.decode(replay.stdout));
  assert.ok(isDeepStrictEqual(current, report), '关键报告与当前清单和本轮检查的重算结果不符');
}

/**
 * 独立重放时也要核对每一份初始态失败。L1 差异摘要随后另查 .diff 明细；
 * 这里只依赖四份 JSON，避免要求离线复核人保留完整的逐页转储。
 * @param {object} checks @param {object} batch @returns {void}
 */
export function verifyBatchRows(checks, batch) {
  const initial = new Set(SUITES);
  const key = (id, variant) => JSON.stringify([id, variant]);
  const failures = new Set();
  const summary = {};
  let total = 0;
  for (const row of checks.results) {
    const counts = summary[row.level + '/' + row.group] ??= {pass: 0, total: 0};
    counts.total++;
    if (row.pass) counts.pass++;
    if (row.level !== 'L1' || !initial.has(row.group)) continue;
    total++;
    if (!row.pass) failures.add(key(row.id, row.variant));
  }
  assert.ok(isDeepStrictEqual(checks.summary, summary), '分组汇总与逐项检查不一致');
  assert.deepEqual(batch.case_errors, []);
  assert.ok(Array.isArray(batch.failures) && batch.total_runs === total &&
    batch.failed_runs === failures.size && batch.passed_runs === total - failures.size &&
    batch.failures.length === failures.size, '批量报告与初始态检查数量不符');
  for (const row of batch.failures) {
    assert.ok(row.passed === false && row.error == null &&
      failures.delete(key(row.case_id, row.variant)), '批量报告与初始态检查的失败项不符');
  }
}

/**
 * 关键项按层级、分组、用例和组合逐条消耗。通过项和单列追踪项也必须来自本轮。
 * @param {object} report @param {object[]} results @param {Set<string>} variants @returns {void}
 */
function verifyReportedRows(report, results, variants) {
  const key = (level, group, id, variant) => JSON.stringify([level, group, id, variant]);
  const remaining = new Map();
  for (const row of results) {
    if (row.level === 'L1') continue;
    assert.ok(row.level === 'L2' || row.level === 'L3', '未知检查层级');
    const k = key(row.level, row.group, row.id, row.variant);
    assert.ok(!remaining.has(k), '重复的关键检查 ' + row.id);
    assert.ok(Number.isSafeInteger(row.failedPixels) && row.failedPixels >= 0);
    assert.equal(row.pass, row.failedPixels === 0);
    remaining.set(k, row.failedPixels);
  }
  const consume = (row, variant, pixels, label) => {
    const k = key(row.level, row.group, row.case_id, variant);
    assert.ok(variants.has(variant) && remaining.has(k) && remaining.get(k) === pixels,
      label + '与本次检查不一致 ' + row.case_id + '@' + variant);
    remaining.delete(k);
  };
  assert.ok(Array.isArray(report.passed_checks), '通过项缺少明细，请重新运行 critical check');
  assert.equal(report.passed_checks.length, report.blocking_passed, '通过项数量不符');
  for (const row of report.passed_checks) {
    consume(row, row.variant, 0, '关键通过项');
  }
  for (const row of report.regressions) {
    assert.ok(row.failed_pixels > 0);
    consume(row, row.variant, row.failed_pixels, 'L2 差异');
  }
  let total = 0, passed = 0;
  for (const entry of report.unpassed_entries) {
    const pixels = Object.entries(entry.pixels_by_variant);
    assert.ok(pixels.length > 0 && !Array.isArray(entry.pixels_by_variant));
    for (const [variant, count] of pixels) consume(entry, variant, count, '单列追踪项');
    const zero = pixels.filter(([, count]) => count === 0).length;
    assert.equal(entry.total_variants, pixels.length);
    assert.equal(entry.passed_variants, zero);
    assert.equal(entry.failed_variants, pixels.length - zero);
    assert.equal(entry.missing_variants, 0);
    assert.equal(entry.promotion_ready, zero === pixels.length);
    total += pixels.length;
    passed += zero;
  }
  assert.equal(report.unpassed_total, total);
  assert.equal(report.unpassed_now_passing, passed);
  assert.equal(report.unpassed_still_failing, total - passed);
}

/**
 * @param {number} status @param {object} report @param {object} checks @param {object} baseline
 * @param {object} actual @param {{id:string}[]} cases @returns {number}
 */
export function verifyRun(status, report, checks, baseline, actual, cases) {
  assert.ok(status === 0 || status === 1, '关键清单检查工具失败');
  assert.equal(report.ok, status === 0);
  assert.deepEqual(report.fatal_errors, []);
  assert.deepEqual(report.missing, []);
  assert.ok(Number.isSafeInteger(report.blocking_total) && report.blocking_total > 0);
  assert.equal(report.blocking_passed + report.regressions.length, report.blocking_total);
  assert.equal(report.ok, report.regressions.length === 0);
  for (const row of report.regressions) {
    assert.equal(row.level, 'L2', '关键自绘回归 ' + JSON.stringify(row));
  }
  assert.equal(checks.complete, true);
  assert.deepEqual(checks.failures, []);
  assert.equal(checks.scope.glyphMetrics, 'exact');
  assert.equal(checks.scope.matrix, 'core');
  assert.ok(Array.isArray(checks.scope.variants) &&
    checks.scope.variants.every((v) => typeof v === 'string' && v.trim().length > 0));
  const variants = new Set(checks.scope.variants);
  assert.equal(variants.size, checks.scope.variants.length, '核心组合重复');
  assert.ok(variants.size > 0 && cases.length > 0);
  const id = (row, variant) => JSON.stringify([row.id, variant]);
  const expected = new Set(cases.flatMap(c => [...variants].map(v => id(c, v))));
  assert.equal(expected.size, cases.length * variants.size, '自绘清单重复');
  for (const row of checks.results.filter(r => r.level === 'L3')) {
    assert.ok(row.group === 'wpt' && expected.delete(id(row, row.variant)), '重复或未知自绘用例 ' + row.id);
  }
  assert.equal(expected.size, 0, '漏跑自绘用例 ' + [...expected].join(', '));
  verifyReportedRows(report, checks.results, variants);
  assert.ok(Object.keys(baseline.cells).length, '基线格子为空');
  for (const [key, cell] of Object.entries(baseline.cells)) {
    assert.ok(actual.cells[key]?.total >= cell.total, '缺少对照样本 ' + key);
  }
  for (const cell of Object.values(actual.cells)) {
    assert.ok(Number.isSafeInteger(cell.pass) && Number.isSafeInteger(cell.total) && cell.pass >= 0 && cell.pass <= cell.total);
  }
  return report.regressions.length;
}

if (isEntryPoint(import.meta.url)) {
  const read = file => JSON.parse(utf8.decode(readFileSync(file)));
  const out = resolve('conformance/out');
  const input = join(out, 'engine-checks.json');
  const checks = read(input);
  const actual = read(join(out, 'engine-results.json'));
  const batch = read(join(out, 'engine-batch-report.json'));
  const report = read(join(out, 'engine-critical.json'));
  assert.deepEqual(actual, batch.ratchet, '对照格子与本次批量报告不一致');
  const status = Number(process.argv[2]);
  const count = verifyRun(status, report, checks, read(join(repo, 'conformance/ratchet.json')), actual, loadCases());
  verifyRunPlan(checks, caseIds(), true);
  verifyBatchRows(checks, batch);
  const tool = resolve(repo, process.env.CARGO_TARGET_DIR || 'target', 'release',
    process.platform === 'win32' ? 'fl-conformance.exe' : 'fl-conformance');
  const manifest = join(repo, 'conformance/critical_regressions.toml');
  const replay = spawnSync(tool, ['critical', 'check', manifest, input],
    {cwd: repo, windowsHide: true, timeout: 60000, maxBuffer: 32 * 1024 * 1024});
  verifyCriticalReplay(status, report, replay);
  assert.ok(isDeepStrictEqual(checks, read(input)), '重算期间本轮检查文件已被替换');
  console.log('关键自绘检查通过，历史 Chrome L2 差异 ' + count + ' 项，详见 engine-critical.json');
}
