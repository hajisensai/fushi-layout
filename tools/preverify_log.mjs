/**
 * 多个子进程共用一步日志。逐块写完再续读，避免每路 pipe 都在日志上挂一组监听器。
 * 日志由预检步骤统一关闭，任一来源结束时其他来源仍可写入。
 * @param {import('node:stream').Readable | null} input
 * @param {import('node:stream').Writable} log
 * @returns {void}
 */
export function forwardToLog(input, log) {
  if (!input) return;
  /** @param {Buffer} chunk @returns {void} */
  const write = (chunk) => {
    input.pause();
    log.write(chunk, () => input.resume());
  };
  input.on('data', write);
  input.once('close', () => input.off('data', write));
}
