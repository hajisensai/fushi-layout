import assert from 'node:assert/strict';
import { resolve } from 'node:path';
import { test } from 'node:test';
import { parseArgs } from './conformance.mjs';

test('全量参考提取可分片，浏览器和引擎并发数分别保留', () => {
  const options = parseArgs([
    '--full', '--chrome', 'bin/chrome', '--extract-only', '--shard', '1/3',
    '--extractor', 'bin/extract.mjs', '--hyphen-data', 'files', '--matrix-injection', 'layer',
    '--concurrency', '4', '--jobs', '2', '--glyph-metrics', 'freetype', '--output-dir', 'run',
  ]);
  assert.equal(options.full, true);
  assert.equal(options.extractOnly, true);
  assert.deepEqual(options.shard, { index: 1, count: 3 });
  assert.equal(options.chrome, resolve('bin/chrome'));
  assert.equal(options.extractor, resolve('bin/extract.mjs'));
  assert.equal(options.hyphenData, resolve('files'));
  assert.equal(options.concurrency, '4');
  assert.equal(options.jobs, 2);
  assert.equal(options.glyphMetrics, 'freetype');
  assert.equal(options.reference, resolve('run/reference'));
  assert.equal(options.results, resolve('run/engine-results.json'));
  assert.equal(options.report, resolve('run/engine-batch-report.json'));
});

test('复用参考与整轮几何检查保留显式路径，不能把分片用作完整对照', () => {
  const base = ['--skip-extract', '--glyph-metrics', 'directwrite'];
  const options = parseArgs([...base, '--geometry-only', '--reference', 'ref', '--results', 'custom/result.json']);
  assert.equal(options.geometryOnly, true);
  assert.equal(options.skipExtract, true);
  assert.equal(options.reference, resolve('ref'));
  assert.equal(options.results, resolve('custom/result.json'));
  assert.equal(options.report, resolve('custom/engine-batch-report.json'));
  for (const [args, error] of [
    [['--extract-only'], /不能同时使用/], [['--shard', '0/2'], /--shard/],
    [['--matrix-injection', 'legacy'], /必须使用 layer/], [['--concurrency', '0'], /--concurrency/],
    [['--jobs', '9007199254740992'], /--jobs/], [['--jobs', '02'], /--jobs/],
    [['--chrome'], /--chrome 缺参数/], [['--unknown'], /未知参数/],
  ]) assert.throws(() => parseArgs([...base, ...args]), error);
});
