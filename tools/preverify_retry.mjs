import { readFileSync } from 'node:fs';

const CONNECTION_ERROR = /tls|ssl|handshake|timed? ?out|connection (?:reset|refused|closed)|could not resolve|network|ECONNRESET|ETIMEDOUT|EAI_AGAIN/i;
const DOWNLOAD_ERROR = /failed to download|spurious|HTTP\s+50[234]\b/i;

/**
 * 各轮共用一份追加日志。只匹配本轮末尾 80 行；允许重试时返回下一轮的起始字节。
 * @param {string} logFile @param {number} start @returns {number | null}
 */
export function nextRetryOffset(logFile, start) {
  let bytes;
  try { bytes = readFileSync(logFile); } catch { return null; }
  const recent = bytes.subarray(start).toString('utf8').split(/\r?\n/).slice(-80);
  // 预检自己写入的命令行可能带有包含 network、ssl 等字样的路径。
  const retry = recent.some((line) => !line.startsWith('$ ') && (CONNECTION_ERROR.test(line) || DOWNLOAD_ERROR.test(line)));
  return retry ? bytes.length : null;
}
