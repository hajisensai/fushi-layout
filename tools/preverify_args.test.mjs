import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = fileURLToPath(new URL('./preverify.mjs', import.meta.url));

/**
 * 末尾保留 --help，即使缺值检查退化也会在解析阶段退出，避免单测启动完整预检。
 * @param {string[]} args @returns {string}
 */
function parseError(args) {
  const result = spawnSync(process.execPath, [script, ...args, '--help'], { encoding: 'utf8', windowsHide: true });
  if (result.error) throw result.error;
  assert.equal(result.status, 2, result.stderr);
  assert.equal(result.stdout, '');
  return result.stderr;
}

test('预检带值选项不能吞掉后续开关、其他选项或帮助参数', () => {
  for (const [flag, next] of [
    ['--reference', '--pixel'], ['--base', '--strict-baseline'], ['--chrome', '--reference'],
    ['--wsl-distro', '--wsl'], ['--determinism', '--help'], ['--wsl', '-h'], ['--jobs', '--jobs'],
    ['--chrome', ''],
  ]) {
    assert.ok(parseError([flag, next]).includes(`${flag} 缺参数`), `${flag} ${next}`);
  }
});

test('路径或名称可含空格、连字符或开关字样，合法取值后继续解析', () => {
  const error = parseError([
    '--base', 'origin/topic--pixel', '--wsl-distro', '--custom-linux',
    '--chrome', '目录 有空格/chrome', '--reference', './--pixel',
    '--jobs', '2', '--strict-baseline', '--determinism', 'auto', '--wsl', 'never', '--unknown',
  ]);
  assert.match(error, /未知参数 --unknown/);
});

test('对象的原型属性不能充当预检开关', () => {
  for (const name of ['toString', 'constructor', '__proto__']) {
    assert.ok(parseError([name]).includes(`未知参数 ${name}`));
  }
});
