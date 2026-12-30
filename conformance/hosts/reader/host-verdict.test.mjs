// 检查 summary 和 verify 都会拒绝不一致的落盘成功判定。
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { readerTestBatch } from './host-test-batch.mjs';
import { classifyBaselineDiff, writeBatchJson } from './host.mjs';

test('汇总和验收校验落盘成功判定，保留有效的简化旧记录', (t) => {
  const out = mkdtempSync(join(tmpdir(), 'fl-reader-verdict-'));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const run = 'run-Ab123C';
  const { profiles, source, manifest } = readerTestBatch(out, run);
  const version = 'legacy-render-version';
  const strict = { pass: true, mismatches: 0, mechanisms: [], kinds: {} };
  const render = { ok: true, reference: 'ok' };
  /** @param {string} path @param {unknown} value @returns {void} */
  function write(path, value) {
    writeFileSync(path, JSON.stringify(value));
  }

  /** @param {string} profile @param {Record<string, unknown>} info @param {Record<string, unknown>} base @returns {void} */
  function record(profile, info, base) {
    const caseId = 'b01/ch0000/' + profile;
    const dir = join(out, run, 'cases', 'b01', 'ch0000', profile);
    mkdirSync(dir, { recursive: true });
    write(join(dir, 'render.json'), { caseId, version, ...source(profile), ...info });
    write(join(dir, 'baseline.json'), { caseId, version, ...base });
  }
  for (const { id } of profiles) record(id, render, { strict });
  const first = profiles[0].id;
  /** @param {string} command @param {number} code @param {RegExp} [message] @returns {void} */
  function check(command, code, message) {
    const result = spawnSync(process.execPath, [join(import.meta.dirname, 'host.mjs'), command, '--out', out], {
      encoding: 'utf8', windowsHide: true,
    });
    assert.ifError(result.error);
    assert.equal(result.status, code, result.stderr);
    if (message) assert.match(result.stderr, message);
  }
  check('summary', 0);
  check('verify', 0);

  for (const info of [{ ...render, ok: 'false' }, { ...render, referenceProblems: ['font-load-error'] }]) {
    record(first, info, { strict });
    check('summary', 2, /参考渲染判定无效/);
    check('verify', 2, /参考渲染判定无效/);
  }
  for (const result of [{ ...strict, pass: 'false' }, { ...strict, mismatches: 1 }]) {
    record(first, render, { strict: result });
    check('summary', 2, /严格比对判定无效/);
    check('verify', 2, /严格比对判定无效/);
  }

  record(first, render, { strict: { pass: false, primary: 'engine-error:panic' } });
  check('summary', 0);
  check('verify', 1);
  record(first, { ok: false, errorKind: 'timeout' }, { skipped: 'render-failed' });
  check('summary', 0);
  check('verify', 1);
  record(first, render, { skipped: 'render-failed', strict });
  check('verify', 2, /跳过状态矛盾/);
  record(first, render, { strict: { ...strict, diffHash: 'another-case' } });
  check('summary', 2, /差异摘要不符/);
  check('classify', 2, /差异摘要不符/);
  const comparison = { id: 'current', glyphMetrics: 'exact' };
  write(join(out, 'manifest.json'), { ...manifest, comparison });
  for (const { id } of profiles) record(id, render, { strict, comparison });
  check('verify', 0);
  for (const stale of [{ ...comparison, id: 'previous' }, { ...comparison, glyphMetrics: 'directwrite' }, undefined]) {
    record(first, render, { strict, comparison: stale });
    check('verify', 2, /本轮次或字形度量后端不符/);
  }
});

test('基线和汇总区分渲染失败与参考不可判定，混用跳过原因时拒绝验收', t => {
  const out = mkdtempSync(join(tmpdir(), 'fl-reader-skip-'));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const run = 'run-skip01';
  const { profiles, source } = readerTestBatch(out, run);
  const cases = join(out, run, 'cases', 'b01', 'ch0000');
  const failed = profiles[0].id;
  for (const { id } of profiles) {
    const dir = join(cases, id);
    mkdirSync(dir, { recursive: true });
    writeBatchJson(join(dir, 'render.json'), {
      caseId: 'b01/ch0000/' + id, version: 'v1', ...source(id), ok: id !== failed,
      reference: 'undetermined', referenceProblems: ['unlocked-font'],
    });
  }
  /** @param {number} status @param {string} command @param {string[]} args @returns {string} */
  function check(status, command, ...args) {
    const result = spawnSync(process.execPath, [join(import.meta.dirname, 'host.mjs'), command, '--out', out, ...args],
      { encoding: 'utf8', windowsHide: true, timeout: 15000 });
    assert.ifError(result.error);
    assert.equal(result.status, status, result.stderr);
    return result.stderr;
  }
  check(0, 'baseline', '--engine', 'unused', '--differ', 'unused', '--glyph-metrics', 'exact');
  check(0, 'summary');
  check(1, 'verify');
  const { byProfile } = JSON.parse(readFileSync(join(out, 'summary.json'), 'utf8'));
  for (const { id } of profiles) {
    const base = JSON.parse(readFileSync(join(cases, id, 'baseline.json'), 'utf8'));
    assert.equal(base.skipped, id === failed ? 'render-failed' : 'reference-undetermined');
    assert.equal(base.strict, undefined);
    assert.equal(byProfile[id].referenceUndetermined, id === failed ? 0 : 1);
    assert.equal(byProfile[id].strictPass, 0);
  }
  const file = join(cases, failed, 'baseline.json');
  writeBatchJson(file, { ...JSON.parse(readFileSync(file, 'utf8')), skipped: 'reference-undetermined' });
  assert.match(check(2, 'verify'), /跳过状态矛盾/);
});

test('重新归类先验证整批，后续用例不一致时不改前面已验过的记录', t => {
  const out = mkdtempSync(join(tmpdir(), 'fl-reader-reclassify-'));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const run = 'run-verify';
  const { profiles, source } = readerTestBatch(out, run);
  const cases = join(out, run, 'cases', 'b01', 'ch0000');
  const root = { tag: 'html', path: '', children: [{ tag: 'p', path: '1' }] };
  const diff = [{ kind: 'box_rect', path: '1' }];
  for (const { id } of profiles) {
    const dir = join(cases, id);
    mkdirSync(dir, { recursive: true });
    const owner = { caseId: 'b01/ch0000/' + id, version: 'v1' };
    const strict = classifyBaselineDiff({ ...owner, refName: 'frozen' }, diff, {}, root);
    writeBatchJson(join(dir, 'render.json'), { ...owner, ok: true, reference: 'ok', ...source(id) });
    writeBatchJson(join(dir, 'baseline.json'), { ...owner, strict });
    writeBatchJson(join(dir, 'engine.frozen.diff.json'), diff);
    writeBatchJson(join(dir, 'frozen.json'), { root });
    writeBatchJson(join(dir, 'features.json'), { 1: ['ruby'] });
  }
  const first = join(cases, profiles[0].id, 'baseline.json');
  const last = join(cases, profiles.at(-1).id, 'engine.frozen.diff.json');
  const before = readFileSync(first, 'utf8');
  assert.equal(JSON.parse(before).strict.primary, 'block');
  const classify = () => spawnSync(process.execPath, [join(import.meta.dirname, 'host.mjs'), 'classify', '--out', out],
    { encoding: 'utf8', windowsHide: true, timeout: 15000 });
  writeBatchJson(last, [{ ...diff[0], path: '2' }]);
  const stale = classify();
  assert.ifError(stale.error);
  assert.equal(stale.status, 2, stale.stderr);
  assert.match(stale.stderr, /差异与当前对照结果不符/);
  assert.equal(readFileSync(first, 'utf8'), before);
  writeBatchJson(last, diff);
  const fresh = classify();
  assert.ifError(fresh.error);
  assert.equal(fresh.status, 0, fresh.stderr);
  const { strict } = JSON.parse(readFileSync(first, 'utf8'));
  assert.equal(strict.primary, 'ruby');
  assert.equal(strict.pass, false);
  assert.equal(strict.mismatches, 1);
});
