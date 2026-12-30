/**
 * 工厂和数据一并注入浏览器，函数体不读取模块作用域。首行是唯一的 ASCII 连续映射。
 * @param {[number, number, number, number | string][]} rows
 * @returns {(value:string) => string}
 */
export function createFoldFamily(rows) {
  const [start, end, , ascii] = rows[0];
  const shift = Number(ascii) - start;
  /** @param {string} ch @returns {string} */
  function foldChar(ch) {
    const cp = ch.codePointAt(0);
    if (cp < 128) return cp >= start && cp <= end ? String.fromCodePoint(cp + shift) : ch;
    let lo = 1;
    let hi = rows.length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (rows[mid][1] < cp) lo = mid + 1;
      else hi = mid;
    }
    if (lo === rows.length) return ch;
    const [first, , step, target] = rows[lo];
    const offset = cp - first;
    if (offset < 0 || offset % step !== 0) return ch;
    return typeof target === 'string' ? target : String.fromCodePoint(target + offset);
  }
  /** @param {string} value @returns {string} */
  return function fold(value) {
    let result = '';
    for (const ch of value) result += foldChar(ch);
    return result;
  };
}
