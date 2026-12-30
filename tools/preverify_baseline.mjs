import { readFileSync, rmSync } from 'node:fs';

/**
 * 比对工具即使遇到导入错误、未捕获异常，也可能以 1 退出。清单必须由本次比对生成。
 * @param {() => Promise<number>} compare @param {boolean} strictBaseline @param {string} where
 * @param {string} differing @param {string[]} notes
 * @returns {Promise<{ code: number, note: string }>}
 */
export async function compareBaseline(compare, strictBaseline, where, differing, notes) {
  rmSync(differing, { force: true });
  return baselineResult(await compare(), strictBaseline, where, differing, notes);
}

/**
 * 平台间的摘要不一致必须失败。仍运行全量比对帮助定位，单独标明工具异常或结论矛盾。
 * @param {() => Promise<number>} compare @param {() => Promise<number>} full
 * @param {string} where @param {string} differing
 * @returns {Promise<{ code: number, note: string }>}
 */
export async function crossPlatformResult(compare, full, where, differing) {
  const summary = await compareBaseline(compare, true, where, differing, []);
  if (summary.code === 0) return summary;
  const code = await full();
  if (summary.code !== 1 || code === 1) return summary;
  if (code === 0) return { code: 2, note: '跨平台摘要比对与全量产物的结论不一致' };
  return { code, note: `跨平台产物比对工具失败（退出码 ${code}）` };
}

/**
 * compare-manifests 在摘要一致时写空清单，有差异时写逐行文件名，其他退出码都是工具错误。
 * @param {number} code @param {boolean} strictBaseline @param {string} where
 * @param {string} differing @param {string[]} notes
 * @returns {{ code: number, note: string }}
 */
export function baselineResult(code, strictBaseline, where, differing, notes) {
  if (code !== 0 && code !== 1) return { code, note: `与 ${where} 比对摘要失败（工具退出码 ${code}）` };
  let list;
  try {
    list = readFileSync(differing, 'utf8');
  } catch {
    return { code: 2, note: `与 ${where} 比对摘要失败（缺少本轮清单或不可读，工具退出码 ${code}）` };
  }
  if (code === 0 ? list !== '' : !list.trim() || !list.endsWith('\n')) {
    return { code: 2, note: `与 ${where} 比对摘要失败（清单与工具退出码 ${code} 不符）` };
  }
  if (code === 0) return { code: 0, note: `与 ${where} 逐文件一致` };
  const msg = `与 ${where} 有输出不同（清单 ${differing}）`;
  if (strictBaseline) return { code: 1, note: msg };
  notes.push(`确定性：本改动改变了引擎输出——${msg}。若是有意为之可以忽略；--strict-baseline 会把它判红。`);
  return { code: 0, note: '有差异（提示，见汇总）' };
}
