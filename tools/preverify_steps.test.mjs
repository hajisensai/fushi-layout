import assert from 'node:assert/strict';
import { test } from 'node:test';
import { checkSyntax, stepResult } from './preverify_steps.mjs';

test('语法错误先返回，另一道随后中止，保留首错并排除被终止的检查', async () => {
  let aborted = false;
  const started = [];
  const slow = Promise.withResolvers();
  const files = ['slow.mjs', 'bad.mjs', 'aborted.mjs', 'queued.mjs'];
  const result = await checkSyntax(files, 2, async (cmd, args) => {
    assert.equal(cmd, process.execPath);
    assert.equal(args[0], '--check');
    const file = args[1];
    started.push(file);
    if (file === 'slow.mjs') return slow.promise;
    if (file === 'bad.mjs') return 1;
    // 第三个任务被派发时，第二个任务的非零结果已由工作进程处理。
    aborted = true;
    slow.resolve(1);
    return 1;
  }, () => aborted);
  assert.deepEqual(started, ['slow.mjs', 'bad.mjs', 'aborted.mjs']);
  assert.equal(stepResult(result, aborted), 'FAIL');
  assert.equal(result.note, '已确认 1 个文件检查失败，首个 bad.mjs');
});

test('另一道先中止，不把连带终止的语法检查计为失败', async () => {
  let aborted = false;
  const result = await checkSyntax(['被终止'], 1, async () => {
    aborted = true;
    return 1;
  }, () => aborted);
  assert.equal(stepResult(result, aborted), 'aborted');
  assert.equal(result.note, undefined);
});

test('未中止时仍检查整批文件，保留多条错误及日志收尾前的失败', async () => {
  const started = [];
  const files = ['a.mjs', 'b.mjs', 'c.mjs'];
  const result = await checkSyntax(files, 1, async (_cmd, [, file]) => {
    started.push(file);
    return file === 'b.mjs' ? 0 : 1;
  }, () => false);
  assert.deepEqual(started, files);
  assert.equal(result.note, '已确认 2 个文件检查失败，首个 a.mjs');
  assert.equal(stepResult(result, false), 'FAIL');
  assert.equal(stepResult(result, true), 'FAIL');
});

test('通过的语法检查及其他步骤沿用原有判定', async () => {
  const ok = await checkSyntax(['ok.mjs'], 2, async () => 0, () => false);
  assert.equal(stepResult(ok, false), 'ok');
  assert.equal(stepResult({ code: 0 }, true), 'ok');
  assert.equal(stepResult({ code: 1 }, false), 'FAIL');
  assert.equal(stepResult({ code: 1 }, true), 'aborted');
});

test('中止时最后一个在跑的检查成功，仍有未启动文件才标中止', async () => {
  for (const files of [['ok.mjs'], ['ok.mjs', 'queued.mjs']]) {
    let aborted = false;
    const result = await checkSyntax(files, 1, async () => {
      aborted = true;
      return 0;
    }, () => aborted);
    assert.equal(stepResult(result, aborted), files.length === 1 ? 'ok' : 'aborted');
  }
});

test('启动异常停止派发新任务，等待已启动的检查收尾并保留两种失败', async () => {
  const started = [];
  const result = await checkSyntax(['slow.mjs', 'cannot-start.mjs', 'unused.mjs'], 2, async (_cmd, [, file]) => {
    started.push(file);
    if (file === 'cannot-start.mjs') throw new Error('EMFILE');
    await new Promise((resolve) => setImmediate(resolve));
    return 1;
  }, () => false);
  assert.deepEqual(started, ['slow.mjs', 'cannot-start.mjs']);
  assert.equal(result.code, 2);
  assert.equal(stepResult(result, true), 'FAIL');
  assert.match(result.note, /已确认 1 个文件检查失败，首个 slow.mjs/);
  assert.match(result.note, /cannot-start.mjs 失败：EMFILE/);
});
