import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { generateTables } from './family_fold.mjs';

const mappings = new Map([
  [0x41, [0x61]], [0x42, [0x62]],
  [0xdf, [0x73, 0x73]],
  [0x100, [0x101]], [0x102, [0x103]], [0x104, [0x105]],
]);

/** @param {import('node:test').TestContext} t @returns {{rust:string, js:string}} */
function paths(t) {
  const dir = mkdtempSync(join(tmpdir(), 'fl-family-fold-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return { rust: join(dir, 'table.rs'), js: join(dir, 'family_fold.mjs') };
}

test('首次生成两端的连续、展开和隔位映射，重复检查和重建逐字节一致', (t) => {
  const { rust, js } = paths(t);
  assert.equal(generateTables(mappings, rust, js, true), 3);
  const original = [readFileSync(rust), readFileSync(js)];
  assert.match(original[0].toString(), /Range\(0x0100, 0x0101, 2\)/);
  assert.match(original[1].toString(), /\[0x0100, 0x0104, 2, 0x0101\]/);
  assert.equal(generateTables(mappings, rust, js, false), 3);
  generateTables(mappings, rust, js, true);
  assert.deepEqual([readFileSync(rust), readFileSync(js)], original);
  writeFileSync(js, original[1].toString().replace('"ss"', '"s"'));
  assert.throws(() => generateTables(mappings, rust, js, false), /已过期/);
});

test('缺失、重复或颠倒的生成标记会阻止写入任一端', (t) => {
  const { rust, js } = paths(t);
  generateTables(mappings, rust, js, true);
  const next = new Map(mappings).set(0x106, [0x107]);
  for (const file of [js, rust]) {
    const text = readFileSync(file, 'utf8');
    const first = text.split('\n')[0];
    const last = text.trimEnd().split('\n').at(-1);
    for (const bad of [text.slice(first.length), text.replace(last, ''), first + '\n' + text,
      text + last + '\n', last + '\n' + first + '\n']) {
      writeFileSync(file, bad);
      const original = [readFileSync(rust), readFileSync(js)];
      assert.throws(() => generateTables(next, rust, js, true), /标记损坏/);
      assert.deepEqual([readFileSync(rust), readFileSync(js)], original);
    }
    writeFileSync(file, text);
  }
});
