import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, symlinkSync, unlinkSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const repo = fileURLToPath(new URL('../', import.meta.url));

test('经过目录联接或符号链接启动也必须执行检查，不能悄悄成功', t => {
  const root = mkdtempSync(join(tmpdir(), 'fl-cli-'));
  const alias = join(root, '含空格 的工作树');
  symlinkSync(repo, alias, process.platform === 'win32' ? 'junction' : 'dir');
  t.after(() => {
    unlinkSync(alias);
    rmSync(root, { recursive: true, force: true });
  });
  // 只传无效参数，在没有语料和报告的目录运行。每个入口都必须报错且不产生副作用。
  for (const file of [
    'crates/fl_engine/scripts/check_imports.mjs',
    'conformance/hosts/corpus/report.mjs',
    'conformance/hosts/srs/run.mjs',
    'third_party/check_vendor.mjs',
    'tools/scoreboard.mjs',
    'tools/typography_workbench.mjs',
    'tools/verify_typography_run.mjs',
    'tools/verify_linux_cells.mjs',
  ]) {
    const run = base => spawnSync(process.execPath, [join(base, file), '--invalid', 'a', 'b'], {
      cwd: root, encoding: 'utf8', windowsHide: true, timeout: 20000,
    });
    const direct = run(repo);
    const indirect = run(alias);
    for (const result of [direct, indirect]) {
      assert.ifError(result.error);
      assert.ok(result.status === 1 || result.status === 2, file);
      assert.doesNotMatch(result.stderr, /ERR_MODULE_NOT_FOUND|SyntaxError|ReferenceError/, file);
    }
    assert.equal(indirect.status, direct.status, file);
  }
});

test('从标准输入导入校验工具不触发主程序', () => {
  const result = spawnSync(process.execPath, ['--input-type=module', '-'], {
    cwd: repo, encoding: 'utf8', windowsHide: true,
    input: "import './tools/verify_typography_run.mjs';\nimport './conformance/hosts/corpus/report.mjs';",
  });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, '');
});

test('命令行参数不是现存路径时，导入模块不触发主程序也不报错', () => {
  for (const arg of ['no-such-arg', 'tools/entry_point.mjs/x']) {
    const result = spawnSync(process.execPath, ['--input-type=module', '-e',
      "await import('./tools/verify_paragraph_boxes.mjs'); console.log('ok');", arg], {
      cwd: repo, encoding: 'utf8', windowsHide: true,
    });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout.trim(), 'ok');
  }
});
