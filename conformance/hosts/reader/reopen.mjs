// 只核对同一渲染批次内的冷启动。位置和正文都必须匹配，不按标题或相同短语另找落点。
import { SCHEMA } from '../../reference/common.mjs';

import { excludedTags } from './anchors.mjs';

/** @typedef {{path:string, node:number, offset:number, cp:number, extent?:number}} Point */

/** 在正文中按原 DOM 坐标索引文本，排除注音等非正文子树。几何会随滚动发生变化。
 * @param {any} root @param {Point} point @returns {Map<string,string>|null} */
function sourceNodes(root, point) {
  const bodies = root?.children?.filter(el => el.tag === 'body');
  if (bodies?.length !== 1) return null;
  const nodes = new Map();
  let hits = 0;
  /** @param {any} el @returns {boolean} */
  function visit(el) {
    if (excludedTags.includes(el.tag)) return true;
    for (const run of el.texts ?? []) {
      const key = el.path + ':' + run.node_index;
      if (nodes.has(key)) return false;
      const target = el.path === point.path && run.node_index === point.node;
      let text = '';
      for (const cluster of run.clusters) {
        if (cluster.offset !== text.length || typeof cluster.text !== 'string' || !cluster.text) return false;
        if (target && cluster.offset === point.offset && cluster.text.codePointAt(0) === point.cp &&
            (point.extent === undefined || cluster.text.length === point.extent) &&
            cluster.rects.some(r => r.width > 0 && r.height > 0)) hits++;
        text += cluster.text;
      }
      nodes.set(key, text);
    }
    return (el.children ?? []).every(visit);
  }
  return visit(bodies[0]) && hits === 1 ? nodes : null;
}

/** 冷启动用例仅限两章原创书。每个原始正文节点都须原位保留，不要求运行时附加的界面节点进入静态参考。
 * 不返回文本或错误片段，避免把章节内容带进重放报告。
 * @param {any} reference @param {any} liveRoot @param {Point} point
 * @param {string} caseId @param {string} variant @param {string} engine @returns {boolean} */
export function matchesReopenSource(reference, liveRoot, point, caseId, variant, engine) {
  if (reference?.schema !== SCHEMA || reference.meta?.case_id !== caseId ||
      reference.meta.variant !== variant || reference.meta.engine !== engine) return false;
  const expected = sourceNodes(reference.root, point);
  const actual = sourceNodes(liveRoot, point);
  if (!expected || !actual) return false;
  for (const [key, text] of expected) if (actual.get(key) !== text) return false;
  return true;
}
