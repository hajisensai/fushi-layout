// CSS Fonts 4 §2.1.1、§5.1。先按 CSS Syntax 读取名称，通用族与全局关键字只认裸写的
// ASCII 关键字。具体名称保留字面值，匹配时才单独执行 Unicode 默认完整折叠。
/** @typedef {{css:string, name:string, quoted:boolean, named:boolean, wide:boolean}} Family */

/**
 * 从当前记号起跳过整段注释、转义或字符串。字符串内转义的引号不结束字符串。
 * @param {string} css @param {number} start @param {string} kind @returns {number}
 */
function cssTokenEnd(css, start, kind) {
  if (kind === '/*') {
    const end = css.indexOf('*/', start + 2);
    return end < 0 ? css.length : end + 2;
  }
  if (kind === '\\') return Math.min(start + 2, css.length);
  let i = start + 1;
  if (kind !== '"' && kind !== "'") return i;
  while (i < css.length) {
    const ch = css[i++];
    if (ch === kind || ch === '\n' || ch === '\r' || ch === '\f') break;
    if (ch === '\\' && i < css.length) i += css.startsWith('\r\n', i) ? 2 : 1;
  }
  return i;
}

/**
 * 只返回最外层的逗号、注释、转义、字符串和函数参数区间。括号用深度计数，
 * 不递归处理嵌套函数，也不让长字符串或多兆字节 data URL 消耗调用栈。
 * @param {string} css @returns {Generator<{kind:string,start:number,end:number}>}
 */
function* cssParts(css) {
  const symbols = /\/\*|["'\\(),]/g;
  let depth = 0;
  let args = 0;
  let m;
  while ((m = symbols.exec(css))) {
    const kind = m[0];
    symbols.lastIndex = cssTokenEnd(css, m.index, kind);
    if (kind === '(') {
      if (!depth) args = symbols.lastIndex;
      depth++;
    } else if (kind === ')' && depth) {
      depth--;
      if (!depth) yield { kind: '(', start: args, end: m.index };
    } else if (!depth && kind !== ')') {
      yield { kind, start: m.index, end: symbols.lastIndex };
    }
  }
  if (depth) yield { kind: '(', start: args, end: css.length };
}

/**
 * CSS Syntax §4.3.6–7。URL 保留原始空格，裸写族名中的普通空白合为一个空格。
 * @param {string} text
 * @param {boolean} [foldSpaces]
 * @returns {string}
 */
export function decodeCssText(text, foldSpaces = false) {
  return text.replace(/\\(?:([\da-f]{1,6})(?:\r\n|[ \t\r\n\f])?|\r\n|.)|[ \t\r\n\f]+/gisu, (part, hex) => {
    if (hex) {
      const cp = Number.parseInt(hex, 16);
      return cp === 0 || cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff) ? '\ufffd' : String.fromCodePoint(cp);
    }
    if (part.startsWith('\\')) return /[\r\n\f]/.test(part[1]) ? '' : part.slice(1);
    return foldSpaces ? ' ' : part;
  });
}

/**
 * 等长屏蔽字符串、转义和函数内的标点，保留最外层括号，让声明、URL 及导入共用原文索引。
 * @param {string} css
 * @returns {string}
 */
export function maskCssValues(css) {
  let last = 0;
  let out = '';
  for (const { kind, start, end } of cssParts(css)) {
    if (kind === ',') continue;
    const fill = kind === '/*' ? ' ' : '_';
    out += css.slice(last, start) + fill.repeat(end - start);
    last = end;
  }
  return out + css.slice(last);
}

// 只裁掉记号外的 CSS 空白。反斜杠转义的尾空格及 NBSP 等非 ASCII 字符属于名称。
/** @param {string} raw @returns {string} */
export function trimCssEnd(raw) {
  let end = raw.length;
  while (end && /[ \t\r\n\f]/.test(raw[end - 1])) end--;
  if (end === raw.length) return raw;
  let i = end;
  while (i && raw[i - 1] === '\\') i--;
  return raw.slice(0, end + (end - i) % 2);
}

const generics = new Set([
  'serif', 'sans-serif', 'monospace', 'cursive', 'fantasy', 'system-ui', 'math',
  'emoji', 'fangsong', 'ui-serif', 'ui-sans-serif', 'ui-monospace', 'ui-rounded', '-webkit-body',
]);
const wideKeywords = new Set(['inherit', 'initial', 'unset', 'revert', 'revert-layer']);

/** @param {string} css @returns {boolean} */
function quotedToken(css) {
  return css.length >= 2 && (css.startsWith('"') || css.startsWith("'")) &&
    css.at(-1) === css[0] && cssTokenEnd(css, 0, css[0]) === css.length;
}

/** 保留引号内和转义后的空格，去掉 url() 参数外的 CSS 空白。@param {string} raw @returns {string} */
export function urlText(raw) {
  const css = trimCssEnd(raw.replace(/^[ \t\r\n\f]+/, ''));
  if (!css.startsWith('"') && !css.startsWith("'")) return decodeCssText(css);
  return quotedToken(css) ? decodeCssText(css.slice(1, -1)) : '';
}

/** @param {string} raw @returns {Family} */
function familyToken(raw) {
  const css = trimCssEnd(raw.replace(/^[ \t\r\n\f]+/, ''));
  const quoted = quotedToken(css);
  const name = quoted ? decodeCssText(css.slice(1, -1)) : decodeCssText(css, true);
  const keyword = !quoted && /^[A-Za-z-]+$/.test(name) ? name.toLowerCase() : '';
  const generic = generics.has(keyword) || /^generic\(/i.test(css);
  const wide = wideKeywords.has(keyword);
  const named = name !== '' && !generic && !wide && keyword !== 'default';
  return { css, name, quoted, named, wide };
}

/**
 * 逗号仅在最外层分隔。注释作为词间空白。调用方只需要主字体时可在首项停止。
 * @param {string} list @returns {Generator<Family>}
 */
export function* familyTokens(list) {
  let current = '';
  let last = 0;
  for (const { kind, start, end } of cssParts(list)) {
    if (kind !== ',' && kind !== '/*') continue;
    current += list.slice(last, start);
    if (kind === ',') {
      yield familyToken(current);
      current = '';
    } else {
      current += ' ';
    }
    last = end;
  }
  yield familyToken(current + list.slice(last));
}

/**
 * WebKit 的 FontFace.family 返回 CSS 序列化结果。Chromium 的 CSS 字面已经解码，
 * 包括可能真实存在的首尾引号、空格和反斜杠，不能对它调用此函数。
 * @param {string} family @returns {string}
 */
export function serializedFaceName(family) {
  // 简单族名本身不需要解码。保留调用者传入的字面空白，不能借用同名锁定字体的覆盖。
  const encoded = family.startsWith('"') || family.startsWith("'") || family.includes('\\');
  return encoded ? familyToken(family).name : family;
}

// 页面内核验复用相同的无依赖词法函数，不在文档中插入样式或注册临时字体。
export const FAMILY_SYNTAX_JS = `(() => {
  const generics = new Set(${JSON.stringify([...generics])});
  const wideKeywords = new Set(${JSON.stringify([...wideKeywords])});
  ${cssTokenEnd}
  ${cssParts}
  ${decodeCssText}
  ${trimCssEnd}
  ${quotedToken}
  ${familyToken}
  ${familyTokens}
  ${serializedFaceName}
  return { familyTokens, serializedFaceName };
})()`;
