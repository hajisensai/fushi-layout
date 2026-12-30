import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { test } from 'node:test';
import { loadPrepared, writeBatchJson } from './host.mjs';
import { readerTestBatch } from './host-test-batch.mjs';

/** @param {import('node:test').TestContext} t @returns {string} */
function scratch(t) {
  const root = resolve(tmpdir());
  const dir = mkdtempSync(join(root, 'fl-reader-manifest-'));
  t.after(() => {
    assert.equal(dirname(resolve(dir)), root);
    rmSync(dir, { recursive: true, force: true });
  });
  return dir;
}

test('批次文件完整替换，prepare 中断时拒绝混用，重新导出与 render 可恢复', (t) => {
  const dir = scratch(t);
  const job = join(dir, 'job.json');
  const manifest = join(dir, 'manifest.json');
  const start = (run) => writeBatchJson(job, { out: join(dir, run, 'host') });
  start('run-aaaaaa');
  writeBatchJson(manifest, { run: 'run-aaaaaa' });
  // 同目录新建后改名会替换文件标识，直接截断写入则不变。
  const oldJob = statSync(job, { bigint: true }).ino;
  start('run-bbbbbb');
  assert.notEqual(statSync(job, { bigint: true }).ino, oldJob);
  const cli = join(import.meta.dirname, 'host.mjs');
  const result = spawnSync(process.execPath, [cli, 'summary', '--out', dir], {
    encoding: 'utf8', windowsHide: true, timeout: 15000,
  });
  assert.ifError(result.error);
  assert.equal(result.status, 2, result.stderr);
  assert.match(result.stderr, /当前批次导出不完整/);
  start('run-cccccc');
  const prepared = { run: 'run-cccccc', books: [{ id: 'b01' }] };
  writeBatchJson(manifest, prepared);
  const oldManifest = statSync(manifest, { bigint: true }).ino;
  const rendered = { ...prepared, chromium: 'chromium/1' };
  writeBatchJson(manifest, rendered);
  assert.notEqual(statSync(manifest, { bigint: true }).ino, oldManifest);
  assert.equal(readFileSync(manifest, 'utf8'), JSON.stringify(rendered, null, 2) + '\n');
  assert.deepEqual(JSON.parse(readFileSync(manifest, 'utf8')), rendered);
  assert.deepEqual(new Set(readdirSync(dir)), new Set(['job.json', 'manifest.json']));
});

test('批次清单序列化或改名失败时保留原目标并清除临时文件', (t) => {
  const dir = scratch(t);
  const manifest = join(dir, 'manifest.json');
  writeBatchJson(manifest, { run: 'run-aaaaaa' });
  const before = readFileSync(manifest);
  assert.throws(() => writeBatchJson(manifest, { toJSON() { throw new Error('模拟序列化中断'); } }), /模拟序列化中断/);
  assert.deepEqual(readFileSync(manifest), before);
  const blocked = join(dir, 'job.json');
  mkdirSync(blocked);
  const marker = join(blocked, 'old');
  writeFileSync(marker, '旧目录');
  assert.throws(() => writeBatchJson(blocked, {}));
  assert.equal(readFileSync(marker, 'utf8'), '旧目录');
  assert.deepEqual(new Set(readdirSync(dir)), new Set(['job.json', 'manifest.json']));
});

test('即便两份清单同时错配也不能冒充标准视口，各阶段都核对选定组合和章节分母', t => {
  const out = scratch(t);
  const { manifest } = readerTestBatch(out, 'run-matrix');
  const file = join(out, 'manifest.json');
  const jobFile = join(out, 'job.json');
  const job = JSON.parse(readFileSync(jobFile, 'utf8'));
  for (const phase of ['render', 'baseline', 'read']) {
    assert.doesNotThrow(() => loadPrepared(out, phase));
    const changed = structuredClone(manifest);
    const other = structuredClone(job);
    changed.profiles[0].width = other.profiles[0].width = 640;
    writeBatchJson(file, changed);
    writeBatchJson(jobFile, other);
    assert.throws(() => loadPrepared(out, phase), /清单组合/);
    writeBatchJson(jobFile, job);
    const partial = structuredClone(manifest);
    delete partial.books[0].chapters[0].served[partial.profiles[0].id];
    writeBatchJson(file, partial);
    assert.throws(() => loadPrepared(out, phase), /章节缺少已选组合/);
    writeBatchJson(file, { ...manifest, books: [] });
    assert.throws(() => loadPrepared(out, phase), /批次书目/);
    writeBatchJson(file, manifest);
  }
});
