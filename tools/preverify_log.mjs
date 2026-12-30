import { once } from 'node:events';
import { createWriteStream } from 'node:fs';
import { PassThrough } from 'node:stream';
import { finished } from 'node:stream/promises';

/**
 * 两端都正常退出也可能丢失管道数据。下游提前关输入时排空上游，避免发送方阻塞或被人为制造的断管覆盖退出码。
 * @param {import('node:stream').Readable} source @param {import('node:stream').Writable} sink
 * @param {Promise<number>} upstream @param {Promise<number>} downstream @param {import('node:stream').Writable} log
 * @returns {Promise<number>}
 */
export async function pipeResult(source, sink, upstream, downstream, log) {
  let failure = '';
  const read = finished(source, { writable: false, cleanup: true }).catch((error) => {
    failure ||= `上游输出失败：${error.message}`;
    sink.destroy();
  });
  /** @param {string} reason @returns {void} */
  const drain = (reason) => {
    failure ||= `下游输入失败：${reason}`;
    source.unpipe(sink);
    source.resume();
  };
  const write = finished(sink, { readable: false, cleanup: true }).then(() => {
    if (!source.readableEnded) drain('上游输出完成前输入已结束');
  }, (error) => drain(error.message));
  source.pipe(sink);
  const [a, b] = await Promise.all([upstream, downstream, read, write]);
  if (failure || a || b) log.write(`\n管道失败（上游 ${a}，下游 ${b}）${failure}\n`);
  return a || b || (failure ? 1 : 0);
}

/**
 * 开始执行前确认日志可写，结束时等待文件关闭。运行中若日志失败，不等待可能已经阻塞的写入方。
 * @template T
 * @param {string} logFile @param {boolean} append
 * @param {(log: import('node:fs').WriteStream, output: import('node:stream').Writable) => Promise<T>} body
 * @returns {Promise<T>}
 */
export async function withStepLog(logFile, append, body) {
  const log = createWriteStream(logFile, { flags: append ? 'a' : 'w' });
  // 文件完成事件与并发子进程的 pipe 监听分开，子进程输出仍由文件写入速度限流。
  const output = new PassThrough();
  let ending = false;
  const closed = finished(log, { cleanup: true }).then(() => {
    if (!ending) throw new Error('步骤完成前日志已关闭');
  });
  /** @returns {Promise<T>} */
  const run = async () => {
    await once(log, 'open');
    output.pipe(log);
    try {
      return await body(log, output);
    } finally {
      if (!log.destroyed && !log.writableEnded) {
        ending = true;
        output.end();
      }
    }
  };
  try {
    const [result] = await Promise.all([run(), closed]);
    return result;
  } finally {
    output.destroy();
    log.destroy();
  }
}

/**
 * 多个子进程共用一步日志。逐块写完再续读，避免每路 pipe 都在日志上挂一组监听器。
 * 日志由预检步骤统一关闭，任一来源结束时其他来源仍可写入。
 * @param {import('node:stream').Readable | null} input
 * @param {import('node:stream').Writable} log
 * @returns {Promise<void>}
 */
export async function forwardToLog(input, log) {
  if (!input) return;
  /** @param {Buffer} chunk @returns {void} */
  const write = (chunk) => {
    if (log.destroyed || log.writableEnded) return;
    input.pause();
    log.write(chunk, () => input.resume());
  };
  input.on('data', write);
  try {
    // 子进程本身可能正常退出，但 stdout / stderr 的读取仍可能失败。
    await finished(input, { writable: false, cleanup: true });
  } finally {
    input.off('data', write);
  }
}
