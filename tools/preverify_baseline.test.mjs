import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { baselineResult, compareBaseline, crossPlatformResult } from './preverify_baseline.mjs';

const script = fileURLToPath(new URL('../crates/fl_engine/scripts/determinism_dump.mjs', import.meta.url));
const manifest = JSON.stringify({ 'case.json': 'a'.repeat(64) });

/** @param {import('node:test').TestContext} t @param {string} base */
function compare(t, base) {
  const dir = mkdtempSync(join(tmpdir(), 'preverify-baseline-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const differing = join(dir, 'differing.txt');
  writeFileSync(join(dir, 'base.json'), base);
  writeFileSync(join(dir, 'local.json'), manifest);
  const result = spawnSync(process.execPath, [script, 'compare-manifests', 'base.json', 'local.json'], {
    cwd: dir, env: { ...process.env, FL_DIFFERING: differing }, encoding: 'utf8', windowsHide: true,
  });
  if (result.error) throw result.error;
  assert.ok(result.status !== null, result.stderr);
  return { code: result.status, differing };
}

test('基线与本地摘要一致时，两种模式均通过', (t) => {
  const { code, differing } = compare(t, manifest);
  assert.equal(code, 0);
  for (const strict of [false, true]) {
    const notes = [];
    assert.equal(baselineResult(code, strict, 'main', differing, notes).code, 0);
    assert.deepEqual(notes, []);
  }
});

test('实际摘要差异默认提示，严格模式失败，两者均指向差异清单', (t) => {
  const { code, differing } = compare(t, JSON.stringify({ 'case.json': 'b'.repeat(64) }));
  assert.equal(code, 1);
  assert.equal(readFileSync(differing, 'utf8'), 'case.json\n');
  const notes = [];
  assert.equal(baselineResult(code, false, 'main', differing, notes).code, 0);
  assert.equal(notes.length, 1);
  assert.ok(notes[0].includes(differing));
  const strict = baselineResult(code, true, 'main', differing, notes);
  assert.equal(strict.code, 1);
  assert.ok(strict.note.includes(differing));
  assert.equal(notes.length, 1);
});

test('损坏的基线 JSON 和其他工具错误始终失败，不报告输出差异', (t) => {
  const { code, differing } = compare(t, '{');
  assert.equal(code, 2);
  for (const error of [code, 7]) {
    for (const strict of [false, true]) {
      const notes = [];
      const result = baselineResult(error, strict, 'main', differing, notes);
      assert.equal(result.code, error);
      assert.match(result.note, /比对摘要失败/);
      assert.ok(!result.note.includes(differing));
      assert.deepEqual(notes, []);
    }
  }
});

test('比对进程意外退出时，旧清单既不能证明通过，也不能证明只是差异', async (t) => {
  const { differing } = compare(t, manifest);
  const notes = [];
  for (const code of [0, 1]) {
    for (const strict of [true, false]) {
      writeFileSync(differing, code ? 'old.json\n' : '');
      const result = await compareBaseline(async () => code, strict, 'main', differing, notes);
      assert.equal(result.code, 2);
      assert.match(result.note, /缺少本轮清单/);
      assert.deepEqual(notes, []);
    }
  }
});

test('拒绝不完整或与退出码相悖的差异清单', async (t) => {
  const { differing } = compare(t, manifest);
  const notes = [];
  for (const [code, list] of [[0, 'extra.json\n'], [1, ''], [1, 'partial.json'], [1, '\n']]) {
    const result = await compareBaseline(async () => {
      writeFileSync(differing, list);
      return code;
    }, false, 'main', differing, notes);
    assert.equal(result.code, 2);
    assert.match(result.note, /清单与工具退出码/);
    assert.deepEqual(notes, []);
  }
});

test('平台间摘要非零时仍检查全量产物，不让第二次检查覆盖摘要工具错误或相反结论', async (t) => {
  const { differing } = compare(t, manifest);
  for (const [summary, full, expected, message] of [
    [0, 0, 0, /逐文件一致/],
    [1, 1, 1, /有输出不同/],
    [1, 0, 2, /结论不一致/],
    [1, 7, 7, /产物比对工具失败/],
    [2, 0, 2, /比对摘要失败/],
    [2, 1, 2, /比对摘要失败/],
  ]) {
    let calls = 0;
    const result = await crossPlatformResult(async () => {
      if (summary !== 2) writeFileSync(differing, summary === 1 ? 'case.json\n' : '');
      return summary;
    }, async () => { calls++; return full; }, 'Linux', differing);
    assert.equal(calls, summary === 0 ? 0 : 1);
    assert.equal(result.code, expected);
    assert.match(result.note, message);
  }
});
