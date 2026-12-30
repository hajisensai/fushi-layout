import { realpathSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

/**
 * 模块是否作为入口脚本运行（被测试 import 时只导出函数、不跑 main）。
 * 两边都取 realpath，Windows 上再忽略大小写，避免盘符 / 符号链接差异导致 main 被静默跳过。
 * @param {string} metaUrl 调用方的 import.meta.url
 * @returns {boolean}
 */
export function isEntryPoint(metaUrl) {
  if (!process.argv[1] || process.argv[1] === '-') return false;
  /** @param {string} p @returns {string} */
  const norm = (p) => {
    const real = realpathSync(p);
    return process.platform === 'win32' ? real.toLowerCase() : real;
  };
  const self = norm(fileURLToPath(metaUrl));
  try {
    return norm(resolve(process.argv[1])) === self;
  } catch (error) {
    // node -e 带位置参数时 argv[1] 是用户参数而不是脚本；不存在的路径不可能是入口。
    if (error.code === 'ENOENT' || error.code === 'ENOTDIR') return false;
    throw error;
  }
}
