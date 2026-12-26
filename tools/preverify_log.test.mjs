import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { PassThrough, Readable, Writable } from 'node:stream';
import { test } from 'node:test';
import { pipeResult, withStepLog } from './preverify_log.mjs';

/** @param {import('node:test').TestContext} t @returns {string} */
function logDir(t) {
  const dir = mkdtempSync(join(tmpdir(), 'preverify-log-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

test('目标路径是目录时，不启动步骤主体', async (t) => {
  let started = false;
  await assert.rejects(withStepLog(logDir(t), false, async () => { started = true; }), /EISDIR|EPERM|EACCES/);
  assert.equal(started, false);
});

test('步骤已返回成功也要等待日志写入和关闭结果', async (t) => {
  const dir = logDir(t);
  await assert.rejects(withStepLog(join(dir, 'write'), false, async (log) => {
    log._write = (_chunk, _encoding, done) => setImmediate(() => done(new Error('ENOSPC')));
    log.write('输出');
    return 0;
  }), /ENOSPC/);
  await assert.rejects(withStepLog(join(dir, 'close'), false, async (log) => {
    log.once('finish', () => log.destroy(new Error('close EIO')));
    return 0;
  }), /close EIO/);
});

test('日志提前结束或被销毁时及时失败，不等阻塞的写入方', { timeout: 5000 }, async (t) => {
  const dir = logDir(t);
  const blocked = new Promise(() => {});
  await assert.rejects(withStepLog(join(dir, 'end'), false, async (log) => {
    log.end();
    return blocked;
  }), /提前|步骤完成前/);
  await assert.rejects(withStepLog(join(dir, 'destroy'), false, async (log) => {
    log.destroy();
    return blocked;
  }), { code: 'ERR_STREAM_PREMATURE_CLOSE' });
});

test('并发输出完整写入，保持步骤返回值和追加模式', async (t) => {
  const file = join(logDir(t), 'step.log');
  const size = 128 * 1024 + 1;
  const result = await withStepLog(file, false, async (log, output) => {
    log.write('首行\n');
    const inputs = Array.from({ length: 10 }, () => new PassThrough());
    for (const input of inputs) input.pipe(output, { end: false });
    for (const name of ['error', 'finish', 'close', 'unpipe']) assert.ok(output.listenerCount(name) <= 10);
    await Promise.all(inputs.map((input, i) => new Promise((resolve) => {
      input.once('end', resolve);
      input.end(Buffer.alloc(size, 65 + i));
    })));
    return 17;
  });
  assert.equal(result, 17);
  await withStepLog(file, true, async (log) => { log.write('末行\n'); });
  const text = readFileSync(file, 'utf8');
  assert.ok(text.startsWith('首行\n') && text.endsWith('末行\n'));
  for (const marker of 'ABCDEFGHIJ') assert.equal(text.split(marker).length - 1, size);
});

test('管道按上游、下游的顺序保留真实的非零退出码', async () => {
  for (const [a, b, expected] of [[0, 0, 0], [9, 0, 9], [0, 12, 12], [9, 12, 9]]) {
    const log = new PassThrough();
    const sink = new PassThrough();
    const code = await pipeResult(Readable.from(['内容']), sink, Promise.resolve(a), Promise.resolve(b), log);
    assert.equal(code, expected);
    assert.equal(sink.read().toString(), '内容');
    if (expected) assert.match(log.read().toString(), new RegExp(`上游 ${a}，下游 ${b}`));
    else assert.equal(log.read(), null);
  }
});

test('下游断管时排空上游，双方都返回零也必须报告传输失败', { timeout: 5000 }, async () => {
  for (const [a, b, expected] of [[0, 0, 1], [0, 12, 12], [9, 12, 9]]) {
    const log = new PassThrough();
    const source = Readable.from([Buffer.alloc(131072), Buffer.alloc(131072)]);
    const sink = new Writable({ write(_chunk, _encoding, done) { done(new Error('write EPIPE')); } });
    const code = await pipeResult(source, sink, Promise.resolve(a), Promise.resolve(b), log);
    assert.equal(code, expected);
    assert.equal(source.readableEnded, true);
    assert.match(log.read().toString(), /下游输入失败：write EPIPE/);
  }
});

test('下游在上游完成前结束，即便未发出 error 也不能通过', { timeout: 5000 }, async () => {
  const log = new PassThrough();
  const source = new PassThrough();
  const sink = new PassThrough();
  const status = pipeResult(source, sink, Promise.resolve(0), Promise.resolve(0), log);
  sink.end();
  setImmediate(() => source.end(Buffer.alloc(131072)));
  assert.equal(await status, 1);
  assert.equal(source.readableEnded, true);
  assert.match(log.read().toString(), /下游输入失败/);
});

test('上游读取失败关闭下游并保留最先发生的错误', { timeout: 5000 }, async () => {
  const log = new PassThrough();
  const source = new PassThrough();
  const sink = new PassThrough();
  const status = pipeResult(source, sink, Promise.resolve(0), Promise.resolve(0), log);
  source.destroy(new Error('read EIO'));
  assert.equal(await status, 1);
  assert.equal(sink.destroyed, true);
  assert.match(log.read().toString(), /上游输出失败：read EIO/);
});
