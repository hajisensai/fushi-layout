import assert from 'node:assert/strict';
import { once } from 'node:events';
import { Readable, Writable } from 'node:stream';
import { test } from 'node:test';
import { forwardToLog } from './preverify_log.mjs';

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
  for (const input of inputs) forwardToLog(input, log);
  await Promise.all(closed);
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
