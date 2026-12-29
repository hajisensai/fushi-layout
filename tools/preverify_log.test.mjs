import assert from 'node:assert/strict';
import { once } from 'node:events';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { PassThrough, Readable, Writable } from 'node:stream';
import { test } from 'node:test';
import { forwardToLog, pipeResult, withStepLog } from './preverify_log.mjs';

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

test('八个子进程的双路输出共用慢日志，监听器不随来源增加，数据完整且积压有界', async () => {
  const sources = 16;
  const blocks = 32;
  const received = Array.from({ length: sources }, () => []);
  let peak = 0;
  const log = new Writable({
    highWaterMark: 1,
    write(chunk, _encoding, done) {
      received[chunk[0]].push(chunk[1]);
      setImmediate(() => {
        peak = Math.max(peak, log.writableLength);
        done();
      });
    },
  });
  const limit = log.getMaxListeners();
  // 同时监测接入时的监听器和慢写期间临时挂上的 drain 监听器。
  const listeners = new Set();
  log.on('newListener', (event) => listeners.add(event));
  // 每路用来源编号和递增序号标记数据。一次写入尚未完成时就有其他来源排队。
  const inputs = received.map((_, id) =>
    Readable.from(Array.from({ length: blocks }, (_, i) => Buffer.from([id, i]))));
  const closed = inputs.map((input) => once(input, 'close'));
  const forwarded = inputs.map((input) => forwardToLog(input, log));
  await Promise.all(closed);
  await Promise.all(forwarded);
  assert.equal(log.writableEnded, false);
  assert.deepEqual([...listeners], []);
  const finished = once(log, 'finish');
  log.end();
  await finished;
  assert.equal(log.getMaxListeners(), limit);
  assert.ok(peak <= sources * 2, `慢写时积压了 ${peak} 字节`);
  for (const input of inputs) assert.equal(input.listenerCount('data'), 0);
  for (const stream of received) assert.deepEqual(stream, Array.from({ length: blocks }, (_, i) => i));
});

test('读取单个子进程输出失败时保留错误，其他子进程仍能正常写日志', async () => {
  const log = new PassThrough();
  const broken = new PassThrough();
  const failed = forwardToLog(broken, log);
  const rest = forwardToLog(Readable.from(['完整输出']), log);
  broken.destroy(new Error('读取失败 EIO'));
  await assert.rejects(failed, /读取失败 EIO/);
  await rest;
  assert.equal(broken.listenerCount('data'), 0);
  assert.equal(log.read().toString(), '完整输出');
  assert.equal(log.writableEnded, false);
  log.end();
});
