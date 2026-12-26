// 读取浏览器已启用的本地样式表，不在 Node 重新求值媒体条件或加载远程资源。
import { readFileSync } from 'node:fs';
import { dirname, relative, sep } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { isBookFile, stripEngineUnloadableFontFaces } from './fontlock.mjs';

export const ACTIVE_SHEETS_JS = String.raw`(() => {
  const active = new Set();
  const visit = (sheet, depth) => {
    if (!sheet || sheet.disabled || depth > 16 || active.size >= 256) return;
    if (sheet.media.mediaText && !matchMedia(sheet.media.mediaText).matches) return;
    if (sheet.href) {
      const url = new URL(sheet.href);
      if (url.protocol !== 'file:' || url.host) return;
      url.search = url.hash = '';
      if (active.has(url.href)) return;
      active.add(url.href);
    }
    let rules;
    try { rules = sheet.cssRules; } catch { return; }
    for (const rule of rules) {
      if (!(rule instanceof CSSImportRule)) continue;
      if (rule.media.mediaText && !matchMedia(rule.media.mediaText).matches) continue;
      if (rule.supportsText && !CSS.supports(rule.supportsText)) continue;
      visit(rule.styleSheet, depth + 1);
    }
  };
  for (const sheet of document.styleSheets) visit(sheet, 0);
  return JSON.stringify([...active]);
})()`;

/**
 * 只扫描样式表开头。保留注释、媒体条件和层声明原文，不在普通声明或字符串中查找导入。
 * 无法可靠识别的写法原样保留。
 * @param {string} css
 * @returns {Generator<{start:number,end:number,href:string,conditional:boolean}>}
 */
function* imports(css) {
  const skip = /(?:\s+|\/\*[\s\S]*?\*\/|@(?:charset|layer)\s+[^{};]*;)/iy;
  const rule = /@import\s*(?:"([^"\\]+)"|'([^'\\]+)'|url\(\s*(?:"([^"\\]+)"|'([^'\\]+)'|([^\s"'()\\]+))\s*\))([^;{}]*);/iy;
  let pos = 0;
  while (pos < css.length) {
    skip.lastIndex = rule.lastIndex = pos;
    if (skip.test(css)) { pos = skip.lastIndex; continue; }
    const m = rule.exec(css);
    if (!m) break;
    const href = m[1] ?? m[2] ?? m[3] ?? m[4] ?? m[5];
    const start = pos + m[0].indexOf(href, 7);
    yield { start, end: start + href.length, href, conditional: !!m[6].trim() };
    pos = rule.lastIndex;
  }
}

/**
 * 同一入口按解析后的文件路径记录导入图。先标记有问题的文件，再沿反向边标记所有祖先，
 * 最后写出发生变化的副本，保证环上的回边仍指向诊断图，重复引用不重复统计。
 * @param {string} css
 * @param {string} source
 * @param {string} bookRoot
 * @param {string} tag
 * @param {Set<string>|undefined} active
 * @param {(file:string,text:string)=>void} write
 * @returns {{css:string,problems:Record<string,number>}}
 */
export function diagnoseSheet(css, source, bookRoot, tag, active, write) {
  /** @typedef {{text:string, dirty:boolean, refs:Array<{start:number,end:number,target:string,tail:string}>}} Sheet */
  /** @type {Map<string,Sheet>} */
  const graph = new Map();
  /** @type {Record<string,number>} */
  const problems = {};
  // 每个入口最多 16 层、256 条导入，避免环和重复边造成无界展开。
  let budget = 256;
  /** @param {string} file @param {string} text @param {number} depth @returns {void} */
  function visit(file, text, depth) {
    const dir = dirname(file);
    const result = stripEngineUnloadableFontFaces(text, dir, bookRoot);
    for (const [k, n] of Object.entries(result.problems)) problems[k] = (problems[k] ?? 0) + n;
    /** @type {Sheet} */
    const sheet = { text: result.css, dirty: result.css !== text, refs: [] };
    graph.set(file, sheet);
    if (depth >= 16) return;
    for (const { href, start, end, conditional } of imports(sheet.text)) {
      if (--budget < 0) break;
      if (/^(?:[a-z][a-z0-9+.-]*:|[\\/])/i.test(href) || (!active && conditional)) continue;
      let target;
      try {
        const url = new URL(href, pathToFileURL(file));
        url.search = url.hash = '';
        if (url.protocol !== 'file:' || url.host || (active && !active.has(url.href))) continue;
        target = fileURLToPath(url);
      } catch { continue; }
      if (!/\.css$/i.test(target) || !isBookFile(target, bookRoot)) continue;
      if (!graph.has(target)) visit(target, readFileSync(target, 'utf8'), depth + 1);
      sheet.refs.push({ start, end, target, tail: href.match(/[?#].*$/s)?.[0] ?? '' });
    }
  }
  visit(source, css, 0);
  /** @param {string} key @returns {boolean} */
  const dirty = (key) => graph.get(key)?.dirty ?? false;
  let changed;
  do {
    changed = false;
    for (const sheet of graph.values()) {
      if (sheet.dirty || !sheet.refs.some((r) => dirty(r.target))) continue;
      sheet.dirty = true;
      changed = true;
    }
  } while (changed);
  /** @param {string} file @returns {string} */
  const copy = (file) => file.replace(/\.css$/i, `.fl-diag.${tag}.css`);
  let output = css;
  for (const [file, sheet] of graph) {
    if (!sheet.dirty) continue;
    let text = sheet.text;
    for (const { start, end, target, tail } of sheet.refs.reverse()) {
      if (!dirty(target)) continue;
      const path = relative(dirname(file), copy(target)).split(sep).map(encodeURIComponent).join('/')
        .replaceAll("'", '%27').replaceAll('(', '%28').replaceAll(')', '%29');
      text = text.slice(0, start) + path + tail + text.slice(end);
    }
    if (file === source) output = text;
    else write(copy(file), text);
  }
  return { css: output, problems };
}
