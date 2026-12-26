import { readFileSync } from 'node:fs';

const NETWORK_ERROR = /(tls|ssl|handshake|timed? ?out|connection (reset|refused|closed)|could not resolve|network|ECONNRESET|ETIMEDOUT|EAI_AGAIN|failed to download|spurious)/i;

/**
 * 各轮共用一份追加日志。只匹配本轮末尾 80 行；允许重试时返回下一轮的起始字节。
 * @param {string} logFile @param {number} start @returns {number | null}
 */
export function nextRetryOffset(logFile, start) {
  let bytes;
  try { bytes = readFileSync(logFile); } catch { return null; }
  const recent = bytes.subarray(start).toString('utf8').split(/\r?\n/).slice(-80).join('\n');
  return NETWORK_ERROR.test(recent) ? bytes.length : null;
}
