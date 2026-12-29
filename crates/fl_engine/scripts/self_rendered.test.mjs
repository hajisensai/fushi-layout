import assert from 'node:assert/strict';
import test from 'node:test';
import { parseArgs, verifySelfRows } from './conformance.mjs';

test('自绘单跑与主对照隔离，禁止把缺少浏览器证据的结果写成主报告', () => {
  const args = parseArgs(['--wpt-only', '--full', '--jobs', '2']);
  assert.equal(args.full, true);
  assert.equal(args.jobs, 2);
  assert.equal(args.glyphMetrics, 'exact');
  assert.throws(() => parseArgs(['--full']), /chrome/);
  for (const flags of [
    ['--skip-extract'], ['--geometry-only'], ['--extract-only'], ['--chrome', 'somewhere'],
    ['--results', 'existing.json'], ['--reference', 'existing'], ['--output-dir', 'existing'],
    ['--glyph-metrics', 'directwrite'],
  ]) assert.throws(() => parseArgs(['--wpt-only', ...flags]), /--wpt-only/);
});

test('自绘按页对、组合和像素数计分，完整差异保留，漏项、移花接木或判定矛盾失败', () => {
  const cases = [{ id: 'one' }, { id: 'two' }];
  const good = { id: 'one', variant: 'test', group: 'wpt', level: 'L3', pass: true, failedPixels: 0 };
  const diff = { ...good, id: 'two', pass: false, failedPixels: 1 };
  const verify = rows => verifySelfRows(rows, cases, 'test');
  verify([good, diff]);
  for (const invalid of [
    [], [good], [good, good], [diff, good], [good, { ...diff, variant: 'wrong' }],
    [good, { ...diff, pass: true }], [good, { ...diff, group: 'dict' }],
    [good, { ...diff, failedPixels: null }], [good, { ...diff, failedPixels: -1 }],
  ]) assert.throws(() => verify(invalid), /自绘结果/);
});
