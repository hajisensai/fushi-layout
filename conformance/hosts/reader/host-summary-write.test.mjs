import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { writeSummary } from './host.mjs';

test('writeSummary：空报告、批次边界、尾批与多字节文本均保持原 JSON 逐字节一致', () => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-reader-summary-'));
  try {
    const file = join(dir, 'summary.json');
    for (const n of [0, 1, 255, 256, 257, 512, 513]) {
      const rows = Array.from({ length: n }, (_, i) => ({
        chapter: 'c' + i, note: '漢字 🌊 " \\ \n  ]\n}', missing: undefined, kinds: [i, null, { pass: true }],
      }));
      const result = { books: [], byProfile: {}, byGroup: {}, rows };
      writeSummary(file, result);
      assert.equal(readFileSync(file, 'utf8'), JSON.stringify(result, null, 2) + '\n');
    }
    assert.deepEqual(readdirSync(dir), ['summary.json']);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('writeSummary：后续批次失败不发布部分报告，不覆盖旧结果且清除临时文件', () => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-reader-summary-fail-'));
  try {
    const file = join(dir, 'summary.json');
    const rows = Array.from({ length: 300 }, (_, i) => ({ id: i }));
    const result = { rows };
    for (const existing of [false, true]) {
      if (existing) writeFileSync(file, '{"previous":true}\n');
      const broken = { rows: [...rows, { toJSON() { throw new Error('模拟第二批失败'); } }] };
      assert.throws(() => writeSummary(file, broken), /模拟第二批失败/);
      assert.deepEqual(readdirSync(dir), existing ? ['summary.json'] : []);
      if (existing) assert.equal(readFileSync(file, 'utf8'), '{"previous":true}\n');
    }
    const blocked = join(dir, 'blocked');
    mkdirSync(blocked);
    assert.throws(() => writeSummary(blocked, result));
    assert.deepEqual(new Set(readdirSync(dir)), new Set(['blocked', 'summary.json']));
    writeSummary(file, result);
    assert.equal(readFileSync(file, 'utf8'), JSON.stringify(result, null, 2) + '\n');
    assert.deepEqual(new Set(readdirSync(dir)), new Set(['blocked', 'summary.json']));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
