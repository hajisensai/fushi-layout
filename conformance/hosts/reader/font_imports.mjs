// 读取浏览器已启用的本地样式表，不在 Node 重新求值媒体条件或加载远程资源。
import { existsSync, readFileSync } from 'node:fs';
import { dirname, relative, sep } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { decodeAttribute, decodeCssText, isBookFile, maskCssValues, stripEngineUnloadableFontFaces } from './fontlock.mjs';

export const ACTIVE_IMPORTS_JS = String.raw`(() => {
  const visited = new Set();
  const edges = new Map();
  const inline = new Map(Array.from(document.querySelectorAll('style'), (node, i) => [node, 'inline:' + i]));
  const local = (href, base = document.baseURI) => {
    if (!href) return null;
    const url = new URL(href, base);
    if (url.protocol !== 'file:' || url.host) return null;
    url.search = url.hash = '';
    return url.href;
  };
  const enabled = (sheet) => sheet && !sheet.disabled &&
    (!sheet.media.mediaText || matchMedia(sheet.media.mediaText).matches);
  // 共享地址不代表共享启用状态。相同 href 的屏幕版和打印版链接需分别判定。
  document.querySelectorAll('link').forEach((link, index) => {
    if (!enabled(link.sheet)) edges.set('disabled-link:' + index, new Set());
  });
  const visit = (sheet, source, depth) => {
    if (!enabled(sheet) || depth >= 16 || visited.has(sheet) || visited.size >= 256) return;
    visited.add(sheet);
    let rules;
    try { rules = sheet.cssRules; } catch { return; }
    for (const rule of rules) {
      if (!(rule instanceof CSSImportRule)) continue;
      if (rule.media.mediaText && !matchMedia(rule.media.mediaText).matches) continue;
      if (rule.supportsText && !CSS.supports(rule.supportsText)) continue;
      const child = rule.styleSheet;
      if (child && !enabled(child)) continue;
      const target = local(child?.href ?? rule.href, sheet.href ?? document.baseURI);
      if (!target) continue;
      if (!edges.has(source)) edges.set(source, new Set());
      edges.get(source).add(target);
      visit(child, target, depth + 1);
    }
  };
  for (const sheet of document.styleSheets) {
    const key = sheet.href ? local(sheet.href) : inline.get(sheet.ownerNode);
    if (!key || !enabled(sheet)) continue;
    // 即便没有 @import，也要区分当前视口启用的入口与仅用于打印的表。
    if (!edges.has(key)) edges.set(key, new Set());
    visit(sheet, key, 0);
  }
  return JSON.stringify([...edges].map(([source, targets]) => [source, [...targets]]));
})()`;

/**
 * CSSOM 的 URL 按文件路径合并，避免百分号编码的拼写差异改变匹配结果。
 * @param {string} json
 * @returns {Map<string, Set<string>>}
 */
export function parseActiveImports(json) {
  /** @type {Map<string, Set<string>>} */
  const imports = new Map();
  /** @param {string} href @returns {string | null} */
  const file = (href) => {
    try { return fileURLToPath(href); } catch { return null; }
  };
  for (const [source, targets] of JSON.parse(json)) {
    const key = /^(?:inline|disabled-link):\d+$/.test(source) ? source : file(source);
    if (!key) continue;
    if (!imports.has(key)) imports.set(key, new Set());
    const active = imports.get(key);
    for (const target of targets) {
      const path = file(target);
      if (path) active.add(path);
    }
  }
  return imports;
}

/**
 * 抽取样式表开头的 @import。注释、引号及函数内部的分隔符不参与切分。
 * @param {string} css
 * @returns {Generator<{start:number,end:number,href:string,conditional:boolean}>}
 */
function* imports(css) {
  const masked = maskCssValues(css);
  const skip = /(?:\s+|@(?:charset|layer)\s+[^{};]*;)/iy;
  const rule = /@import\s*(url\([^)]*\)|_+)([^;{}]*);/iy;
  let pos = 0;
  while (pos < masked.length) {
    skip.lastIndex = rule.lastIndex = pos;
    if (skip.test(masked)) { pos = skip.lastIndex; continue; }
    const m = rule.exec(masked);
    if (!m) break;
    pos = rule.lastIndex;
    const func = m[1].includes('(');
    const offset = pos - m[2].length - m[1].length - 1;
    const raw = css.slice(offset, offset + m[1].length);
    const body = func ? raw.slice(4, -1).trim() : raw;
    const quote = body[0] === '"' || body[0] === "'";
    if (!quote && !func) continue;
    const href = quote ? body.slice(1, -1) : body;
    if (!href) continue;
    const start = offset + raw.indexOf(body, func ? 4 : 0) + (quote ? 1 : 0);
    yield { start, end: start + href.length, href: decodeCssText(href), conditional: !!m[2].trim() };
  }
}

/**
 * 以章节或导入样式表的 URL 为准，只允许书内相对链接。路径只解码一次。
 * @param {string} href @param {string} source @param {string} bookRoot
 * @returns {string | null}
 */
function localSheet(href, source, bookRoot) {
  if (/^(?:[a-z][a-z0-9+.-]*:|[\\/])/i.test(href)) return null;
  try {
    const url = new URL(href, pathToFileURL(source));
    if (url.protocol !== 'file:' || url.host) return null;
    const file = fileURLToPath(url);
    return /\.css$/i.test(file) && isBookFile(file, bookRoot) ? file : null;
  } catch { return null; }
}

/**
 * URL 只替换路径，保留原有查询和片段，避免裸写 url() 中的括号截断路径。
 * @param {string} source @param {string} copy @param {string} href
 * @returns {string}
 */
function copiedHref(source, copy, href) {
  const path = relative(dirname(source), copy).split(sep).map(encodeURIComponent).join('/')
    .replaceAll("'", '%27').replaceAll('(', '%28').replaceAll(')', '%29');
  return path + (href.match(/[?#].*$/s)?.[0] ?? '');
}

/**
 * 同目录副本保留相对资源的解析基准，不覆盖书内同名资源或其他章节的既有证据。
 * @param {string} preferred @param {Set<string>} [reserved] @returns {string}
 */
export function unusedCopyPath(preferred, reserved = new Set()) {
  const extension = preferred.match(/\.(?:css|html)$/i)?.[0] ?? '';
  const base = preferred.slice(0, preferred.length - extension.length);
  for (let n = 0; ; n++) {
    const candidate = n ? base + '-' + n + extension : preferred;
    if (reserved.has(candidate) || existsSync(candidate)) continue;
    reserved.add(candidate);
    return candidate;
  }
}

/**
 * 整页入口共用导入图。广度优先保证同一个文件总是按最浅深度处理。
 * 只有实际删了字体声明的文件及其祖先需要副本，环和多入口共享一份诊断结果。
 * @param {string} html
 * @param {string} page
 * @param {string} bookRoot
 * @param {string} tag
 * @param {Map<string, Set<string>> | undefined} active
 * @param {(file:string,text:string)=>void} write
 * @returns {{html:string, problems:Record<string,number>} | null}
 */
export function diagnoseStyles(html, page, bookRoot, tag, active, write) {
  /** @typedef {{start:number,end:number,href:string,key:string}} Ref */
  /** @typedef {{source:string,text:string,depth:number,refs:Ref[],parents:Set<string>,copy?:string}} Sheet */
  /** @type {Map<string,Sheet>} */
  const graph = new Map();
  /** @type {Ref[]} */
  const entries = [];
  /** @type {Record<string,number>} */
  const problems = {};
  const dirty = new Set();
  const reserved = new Set();
  /** @param {string} key @param {number} depth @param {string} [inline] @returns {void} */
  function add(key, depth, inline) {
    if (graph.has(key)) return;
    const source = inline === undefined ? key : page;
    const css = inline ?? readFileSync(source, 'utf8');
    const result = stripEngineUnloadableFontFaces(css, dirname(source), bookRoot);
    for (const [k, n] of Object.entries(result.problems)) problems[k] = (problems[k] ?? 0) + n;
    if (result.css !== css) dirty.add(key);
    graph.set(key, { source, text: result.css, depth, refs: [], parents: new Set() });
  }

  let styleIndex = 0;
  let linkIndex = 0;
  const tags = /<!--[\s\S]*?-->|(<style\b[^>]*>)([\s\S]*?)<\/style\s*>|<link\b[^>]*>/gi;
  for (const m of html.matchAll(tags)) {
    if (m[1]) {
      const key = 'inline:' + styleIndex++;
      if (active && !active.has(key)) continue;
      const start = m.index + m[1].length;
      entries.push({ start, end: start + m[2].length, key, href: '' });
      add(key, 0, m[2]);
      continue;
    }
    const link = m[0];
    if (link.startsWith('<!--')) continue;
    const linkKey = 'disabled-link:' + linkIndex++;
    if (active?.has(linkKey) || !/\srel\s*=\s*["']?stylesheet\b/i.test(link)) continue;
    const h = /\shref\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))/i.exec(link);
    if (!h) continue;
    const raw = h[1] ?? h[2] ?? h[3];
    const href = raw.trim();
    const key = localSheet(decodeAttribute(href), page, bookRoot);
    if (!key || (active && !active.has(key))) continue;
    const end = m.index + h.index + h[0].length - (h[3] === undefined ? 1 : 0);
    entries.push({ start: end - raw.length, end, href, key });
    add(key, 0);
  }

  // Map 顺序包含遍历期间新增的子表。上限处仍核对本表，但不再展开下一层。
  let budget = 256;
  for (const [key, sheet] of graph) {
    if (sheet.depth >= 16 || budget <= 0) continue;
    for (const { href, start, end, conditional } of imports(sheet.text)) {
      if (!active && conditional) continue;
      const target = localSheet(href, sheet.source, bookRoot);
      if (!target || (active && !active.get(key)?.has(target))) continue;
      add(target, sheet.depth + 1);
      sheet.refs.push({ start, end, href, key: target });
      graph.get(target).parents.add(key);
      if (--budget === 0) break;
    }
  }
  if (!dirty.size) return null;
  for (const key of dirty) {
    const sheet = graph.get(key);
    for (const parent of sheet.parents) dirty.add(parent);
    if (!key.startsWith('inline:')) sheet.copy = unusedCopyPath(key.replace(/\.css$/i, '.fl-diag.' + tag + '.css'), reserved);
  }

  /** @param {string} text @param {string} source @param {Ref[]} refs @returns {string} */
  function rewrite(text, source, refs) {
    let out = '';
    let last = 0;
    for (const { start, end, href, key } of refs) {
      if (!dirty.has(key)) continue;
      const sheet = graph.get(key);
      out += text.slice(last, start) + (sheet.copy ? copiedHref(source, sheet.copy, href) : sheet.text);
      last = end;
    }
    return out + text.slice(last);
  }
  for (const key of dirty) {
    const sheet = graph.get(key);
    sheet.text = rewrite(sheet.text, sheet.source, sheet.refs);
    if (sheet.copy) write(sheet.copy, sheet.text);
  }
  return { html: rewrite(html, page, entries), problems };
}
