// 字体锁定变换：让参考端与引擎用同一批确定的字体文件排版。
//
// 阅读器真实环境里正文字体链是平台字体（Windows 的 Yu Mincho / Android 的 Noto Serif CJK 等）
// 加上通用族（serif / sans-serif），书里的样式表也常写平台字体名。这些在不同机器上解析成
// 不同文件，引擎也拿不到——L1 对照没有意义。所以在宿主还原之后、渲染之前，对**所有**
// `font-family` / `font` 声明（书的样式表、章节内 <style> 与 style 属性、Fushi 注入的
// <style id="fushi-reader-style">）做同一个改写：
//   - 书自带的 @font-face 字体（src 指向书内文件）原样保留；
//   - 其余族名（平台字体、通用族、Fushi 指向 fushi.local 的竖排标点子集、local() 别名）全部去掉；
//   - 末尾补上按章节和段内语种选的锁定字体栈（conformance/fonts 的 Noto 系列）。
// 锁定字体的 @font-face 追加在 Fushi 注入的 <style id="fushi-reader-style"> 末尾，不新增元素，
// 不改变正文元素路径。参考与引擎使用同一份锁定后的输入。
import { createHash } from 'node:crypto';
import { closeSync, copyFileSync, mkdirSync, openSync, readFileSync, readSync, realpathSync, statSync, writeFileSync } from 'node:fs';
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from 'node:path';
import { assertLockedFontHash, parseLockedFaces } from '../../reference/font_coverage.mjs';

// 字体与字重只登记在公共字体清单及其样式表。Ahem 仅用于 WPT。
const registry = JSON.parse(readFileSync(new URL('../../fonts/fonts.json', import.meta.url), 'utf8')).files;
/** @type {Record<string, string>} */
const sheets = Object.fromEntries(
  ['fonts.css', 'supplemental.css'].map((file) => [file, readFileSync(new URL('../../fonts/' + file, import.meta.url), 'utf8')]),
);
/**
 * 宿主附加字体栈：以 supplemental.css 的 `--fl-font-supplemental` 为准（含 @font-face 写在 fonts.css 里的 emoji 族），
 * 不按 fonts.json 的 stylesheet 字段筛，次序即回退次序。
 * @type {string[]}
 */
export const supplementalFamilies = (() => {
  const m = sheets['supplemental.css'].match(/--fl-font-supplemental\s*:\s*([^;}]+)/);
  if (!m) throw new Error('supplemental.css 缺 --fl-font-supplemental');
  return [...m[1].matchAll(/"([^"]+)"|'([^']+)'/g)].map((q) => q[1] ?? q[2]);
})();
// 两份样式表的 @font-face 都要读到：emoji 族在 fonts.css，数学 / 符号 / 遍黑体在 supplemental.css。
const rules = Object.values(sheets).flatMap((css) =>
  [...css.matchAll(/@font-face\s*\{[^}]+\}/gi)].map((m) => m[0]).filter((rule) => !rule.includes('FL Ahem')),
);

/** 锁定字体在解包目录里的首选子目录名。 */
export const LOCK_DIR = '__fl_fonts';

// 前缀和优先级取公共样式表。未被主字体覆盖的码点也必须走登记字体，不能落到系统字体。
const stacks = new Map([...sheets['fonts.css'].matchAll(/--fl-font-([a-z-]+)\s*:\s*([^;}]+)/g)]
  .filter(([, key]) => key !== 'ahem')
  .map(([, key, value]) => [key, splitFamilies(value).map(unquote)]));
const otherFamilies = [...stacks.values()].flat();
const scripts = new Map(Object.entries({
  Arab: 'arabic', Armn: 'armenian', Beng: 'bengali', Deva: 'devanagari', Ethi: 'ethiopic',
  Geor: 'georgian', Gujr: 'gujarati', Hans: 'han-simplified', Hant: 'han-traditional',
  Hang: 'hangul', Hebr: 'hebrew', Jpan: 'japanese', Kana: 'japanese', Hira: 'japanese',
  Khmr: 'khmer', Kore: 'hangul', Laoo: 'lao', Mong: 'mongolian', Mymr: 'myanmar',
  Sinh: 'sinhala', Taml: 'tamil', Telu: 'telugu', Thai: 'thai', Tibt: 'tibetan',
}));

/**
 * 先采用显式文字子标签，再按地区推断；未标注或未知的书保留西文与日文回退。
 * @param {string | null | undefined} language
 * @returns {string[]}
 */
export function lockStack(language) {
  if (language) {
    try {
      const locale = new Intl.Locale(language);
      const script = locale.maximize().script;
      const key = script === 'Arab' && ['fa', 'ur'].includes(locale.language)
        ? 'persian-urdu' : scripts.get(script ?? '');
      const stack = key && stacks.get(key);
      if (stack) return stack.slice();
    } catch (e) {
      if (!(e instanceof RangeError)) throw e;
    }
  }
  return ['FL Noto Serif', 'FL Noto Sans JP'];
}

/** @param {string | null | undefined} language @returns {string[]} */
export function completeLockStack(language) {
  return [...new Set([...lockStack(language), ...supplementalFamilies, ...otherFamilies])];
}

/**
 * 只从净化后真正带 lang 的元素收集语言。相同回退链共用规则，保留作者直接指定的书内字体。
 * @param {readonly string[]} tags
 * @returns {string}
 */
export function languageRules(tags) {
  /** @type {Map<string, string[]>} */
  const groups = new Map();
  for (const tag of new Set(tags)) {
    if (!/^[a-z0-9]+(?:-[a-z0-9]+)*$/i.test(tag)) continue;
    const value = completeLockStack(tag).map(family => '"' + family + '"').join(', ');
    const selectors = groups.get(value) ?? [];
    selectors.push('[lang="' + tag + '"]');
    groups.set(value, selectors);
  }
  return [...groups].map(([value, selectors]) =>
    ':where(' + selectors.join(', ') + ') { font-family: ' + value + '; }').join('\n');
}

/**
 * 每本书独占一个新目录。已有同名目录或文件属于原书，不能覆盖或拿来充当锁定字体。
 * @param {string} extractDir
 * @returns {string}
 */
function reserveFontDir(extractDir) {
  mkdirSync(extractDir, { recursive: true });
  for (let i = 0; ; i++) {
    const dest = join(extractDir, i ? `${LOCK_DIR}-${i}` : LOCK_DIR);
    try {
      mkdirSync(dest);
      return dest;
    } catch (e) {
      if (e.code !== 'EEXIST') throw e;
    }
  }
}

/**
 * 每本书复制一次锁定字体，返回按章节所在目录生成相对 @font-face 引用的函数。
 * @param {string} fontsDir conformance/fonts/files
 * @param {string} extractDir
 * @returns {(fromDir: string) => string}
 */
export function prepareLockedFontFaces(fontsDir, extractDir) {
  const dest = reserveFontDir(extractDir);
  const css = rules.join('\n');
  const url = /url\("files\/([^"]+)"\)/g;
  for (const [, file] of css.matchAll(url)) {
    if (!registry.some((f) => f.file === file)) throw new Error('锁定字体登记不完整');
    copyFileSync(join(fontsDir, file), join(dest, file));
  }
  return (fromDir) => css.replace(url, (_, file) => {
    const path = relative(fromDir, join(dest, file)).split(sep).join('/');
    return `url("${path}")`;
  });
}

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
 * 只在最外层按逗号切分 font-family 列表，注释作为词间空白。
 * @param {string} list
 * @returns {string[]}
 */
function splitFamilies(list) {
  /** @type {string[]} */
  const out = [];
  let cur = '';
  let last = 0;
  for (const { kind, start, end } of cssParts(list)) {
    if (kind !== ',' && kind !== '/*') continue;
    cur += list.slice(last, start);
    if (kind === ',') {
      out.push(cur.trim());
      cur = '';
    } else {
      cur += ' ';
    }
    last = end;
  }
  const tail = (cur + list.slice(last)).trim();
  if (tail) out.push(tail);
  return out;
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

/** @param {string} f @returns {string} */
function unquote(f) {
  const t = f.trim();
  const quoted = (t.startsWith('"') && t.endsWith('"')) || (t.startsWith("'") && t.endsWith("'"));
  return quoted ? decodeCssText(t.slice(1, -1)) : decodeCssText(t, true);
}

/**
 * 只有独立的 url() 候选才读路径。仅有 local() 的声明清空前一个 src 的 URL，
 * 完全没有候选的无效声明则忽略。
 * @param {string} value @param {string} masked
 * @returns {string[] | null}
 */
function sourceUrls(value, masked) {
  /** @type {string[] | null} */
  let urls = null;
  for (const src of masked.matchAll(/(?:^|,)\s*(url|local)\(([^)]*)\)/gi)) {
    urls ??= [];
    if (src[1].toLowerCase() !== 'url') continue;
    const end = src.index + src[0].length - 1;
    const raw = value.slice(end - src[2].length, end).trim();
    const href = /^["']/.test(raw) ? unquote(raw) : decodeCssText(raw);
    if (href) urls.push(href);
  }
  return urls;
}

/**
 * 解析 @font-face 的族名和 src 时，使用同一套声明边界。
 * @param {string} block
 * @returns {{family:string, urls:string[]}}
 */
function fontDescriptors(block) {
  let family = '';
  /** @type {string[]} */
  let urls = [];
  const masked = maskCssValues(block);
  for (const m of masked.matchAll(/(?:^|[;{])\s*(font-family|src)\s*:\s*([^;{}]+)/gi)) {
    const start = m.index + m[0].length - m[2].length;
    const value = block.slice(start, start + m[2].length);
    if (m[1].toLowerCase() === 'font-family') {
      const names = splitFamilies(value);
      if (names.length === 1) family = unquote(names[0]);
    } else {
      urls = sourceUrls(value, m[2]) ?? urls;
    }
  }
  return { family, urls };
}

/** 族名收集、锁定以及诊断必须找到同一组规则。 */
const facePattern = /@font-face\s*{[^{}]*}/gi;

/**
 * 只将书内相对 URL 和 data URL 视作书自带字体来源。
 * @param {string} css
 * @returns {Set<string>} 小写族名
 */
export function embeddedFamilies(css) {
  const out = new Set();
  for (const m of maskCssValues(css).matchAll(facePattern)) {
    const { family, urls } = fontDescriptors(css.slice(m.index, m.index + m[0].length));
    if (family && urls.some(u => /^data:/i.test(u) || !/^(?:[a-z][a-z0-9+.-]*:|[\\/])/i.test(u.trim()))) {
      out.add(family.toLowerCase());
    }
  }
  return out;
}

/**
 * 改写一个 family 列表：保留书自带字体，其余去掉，末尾补锁定栈。
 * @param {string} value 族名区间，不含末尾的 !important 和注释
 * @param {Set<string>} embedded
 * @param {readonly string[]} stack
 * @param {string} quote 给锁定族名加的引号（style 属性里要避开属性自己的引号）
 * @returns {string}
 */
function rewriteFamilyList(value, embedded, stack, quote) {
  const bare = value.trim();
  if (/^(?:inherit|initial|unset|revert|revert-layer)$|^var\(/i.test(bare)) return value;
  const kept = splitFamilies(bare).filter((f) => embedded.has(unquote(f).toLowerCase()));
  const lockedNames = stack.map((s) => `${quote}${s}${quote}`);
  const merged = [...kept, ...lockedNames.filter((n) => !kept.includes(n))];
  return merged.join(', ');
}

/**
 * 改写一段 CSS 文本里的所有 font-family 与 font 简写（@font-face 块内部不动）。
 * @param {string} css
 * @param {Set<string>} embedded
 * @param {readonly string[]} stack
 * @param {string} [quote]
 * @returns {string}
 */
export function lockCss(css, embedded, stack, quote = '"') {
  // 屏蔽整条字体规则，保留所有描述符的原始写法。
  const masked = maskCssValues(css).replace(facePattern, block => ' '.repeat(block.length));
  return lockDeclarations(css, masked, embedded, stack, quote);
}

/**
 * 正数若不带单位表示字重，只有零可以作无单位字号。斜体角度也不是字号。
 * @param {string} token
 * @returns {'prefix' | 'function' | 'size' | 'other'}
 */
function fontTokenKind(token) {
  if (/^(?:calc|min|max|clamp|var)\(/i.test(token)) return 'function';
  if (/^(?:normal|italic|oblique|small-caps|bold(?:er)?|lighter)$/i.test(token)) return 'prefix';
  if (/^(?:(?:ultra|extra|semi)-)?(?:condensed|expanded)$/i.test(token)) return 'prefix';
  if (/^[+-]?[\d.]+(?:deg|grad|rad|turn)$/i.test(token)) return 'prefix';
  const number = /^([+-]?(?:\d*\.)?\d+(?:e[+-]?\d+)?)([a-z]+|%)?$/i.exec(token);
  if (number) {
    const amount = Number(number[1]);
    if (!number[2] && amount > 0) return 'prefix';
    return amount >= 0 ? 'size' : 'other';
  }
  return /^(?:x{1,2}-small|small|medium|(?:x{1,3}-)?large|smaller|larger|math)$/i.test(token) ? 'size' : 'other';
}

/**
 * 在已屏蔽注释、引号和函数参数的 font 简写中，定位字号和可选行高之后的族名。
 * @param {string} value
 * @returns {number}
 */
function shorthandFamilyStart(value) {
  const tokens = [...value.matchAll(/[^\s/]+|\//g)];
  let size = -1;
  for (const [i, m] of tokens.entries()) {
    const kind = fontTokenKind(m[0]);
    if (kind === 'prefix') continue;
    if (kind === 'other') break;
    // 函数也可能提供字重。若后面还有明确字号，优先采用后者。
    size = i;
    if (kind === 'size') break;
  }
  if (size < 0) return -1;
  const family = size + (tokens[size + 1]?.[0] === '/' ? 3 : 1);
  return tokens[family]?.index ?? -1;
}

/**
 * 改写已屏蔽 @font-face 的 CSS 文本里的 font-family 与 font 简写。
 * @param {string} css
 * @param {string} masked
 * @param {Set<string>} embedded
 * @param {readonly string[]} stack
 * @param {string} quote
 * @returns {string}
 */
function lockDeclarations(css, masked, embedded, stack, quote) {
  // 原文只替换族名区间，保留前置属性、注释和末尾优先级。
  let out = '';
  let last = 0;
  for (const m of masked.matchAll(/(?:^|[;{])\s*(font(?:-family)?)\s*:\s*([^;{}]+)/gi)) {
    const value = m[2].trimEnd().replace(/!\s*important$/i, '').trimEnd();
    const offset = m[1].toLowerCase() === 'font' ? shorthandFamilyStart(value) : 0;
    if (offset < 0 || !value) continue;
    const valueStart = m.index + m[0].length - m[2].length;
    const start = valueStart + offset;
    const end = valueStart + value.length;
    out += css.slice(last, start) + rewriteFamilyList(css.slice(start, end), embedded, stack, quote);
    last = end;
  }
  return out + css.slice(last);
}

/**
 * EPUB 净化后序列化到属性里的字符引用先还原一次。style 块是原始 CSS，不做此转换。
 * @param {string} text @returns {string}
 */
export function decodeAttribute(text) {
  const named = { quot: '"', apos: "'", amp: '&', lt: '<', gt: '>', nbsp: '\u00a0' };
  return text.replace(/&(quot|apos|amp|lt|gt|nbsp|#\d+|#x[\da-f]+);/gi, (ref, name) => {
    if (!name.startsWith('#')) return named[name.toLowerCase()];
    const cp = Number(name.slice(1).replace(/^x/i, '0x'));
    return cp === 0 || cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff) ? '\ufffd' : String.fromCodePoint(cp);
  });
}

const htmlStyles = /<!--[\s\S]*?-->|(<style\b[^>]*>)([\s\S]*?)(<\/style\s*>)|<[a-z][^>]*>/gi;

/**
 * 改写 HTML 文本里的 <style> 块与 style 属性；在 Fushi 的 reader style 末尾追加锁定 @font-face。
 * @param {string} html
 * @param {Set<string>} embedded
 * @param {readonly string[]} stack
 * @param {string} faces 锁定字体 @font-face 文本
 * @returns {string}
 */
export function lockHtml(html, embedded, stack, faces) {
  let found = false;
  const out = html.replace(htmlStyles, (tag, open, css, close) => {
    if (tag.startsWith('<!--')) return tag;
    if (open) {
      const insert = !found && open === '<style id="fushi-reader-style">';
      if (insert) found = true;
      return open + lockCss(css, embedded, stack) + (insert ? '\n' + faces + '\n' : '') + close;
    }
    return tag.replace(/(\s([^\s"'=<>]+)\s*=\s*)(["'])([\s\S]*?)\3/gi, (attr, head, name, q, value) => {
      if (name.toLowerCase() !== 'style') return attr;
      const decoded = decodeAttribute(value);
      const locked = lockCss(decoded, embedded, stack, q === '"' ? "'" : '"');
      if (locked === decoded) return attr;
      const encoded = locked.replaceAll('&', '&amp;').replaceAll(q, q === '"' ? '&quot;' : '&#39;');
      return head + q + encoded + q;
    });
  });
  if (!found) throw new Error('served 章节里找不到 <style id="fushi-reader-style">');
  // 阅读器下发章节时 HTTP 头声明 UTF-8（原生 sanitize 输出恒为 UTF-8），优先于文档内声明；
  // file:// 没有响应头，把文档内的编码声明改成 utf-8 等效还原（只动 <head> 里不可见的属性）。
  return out
    .replace(/(<\?xml[^>]*?encoding\s*=\s*)(["'])[^"']*\2/i, '$1$2UTF-8$2')
    .replace(/(<meta\b[^>]*?\bcharset\s*=\s*)(["']?)[^"'\s/>;]+/gi, '$1$2utf-8');
}

/**
 * 对整个解包目录的 .css 做锁定改写（就地），返回全书书自带字体族名集合。
 * @param {string[]} cssFiles
 * @param {readonly string[]} stack
 * @param {Set<string>} embedded
 * @returns {void}
 */
export function lockCssFiles(cssFiles, stack, embedded) {
  for (const f of cssFiles) {
    writeFileSync(f, lockCss(readFileSync(f, 'utf8'), embedded, stack));
  }
}

/**
 * 收集全书（样式表 + 章节 <style>）的书自带字体族名。
 * @param {string[]} cssFiles
 * @param {string[]} htmlFiles
 * @returns {Set<string>}
 */
export function collectEmbedded(cssFiles, htmlFiles) {
  const out = new Set();
  for (const f of cssFiles) for (const n of embeddedFamilies(readFileSync(f, 'utf8'))) out.add(n);
  for (const f of htmlFiles) {
    const html = readFileSync(f, 'utf8');
    for (const m of html.matchAll(htmlStyles)) {
      if (m[2]) for (const n of embeddedFamilies(m[2])) out.add(n);
    }
  }
  return out;
}

/** @param {string} p @returns {string} */
export function dirOf(p) {
  return dirname(resolve(p));
}

/** 书内样式表和字体均须是解包目录内的普通文件，目录链接不能指向书外。
 * @param {string} file @param {string} root @returns {boolean}
 */
export function isBookFile(file, root) {
  /** @param {string} rel @returns {boolean} */
  const inside = (rel) => !!rel && !isAbsolute(rel) && rel !== '..' && !rel.startsWith('..' + sep);
  if (!inside(relative(root, file))) return false;
  try {
    return inside(relative(realpathSync(root), realpathSync(file))) && statSync(file).isFile();
  } catch { return false; }
}

/**
 * 诊断用预检。只在全部候选都明确不可用时去掉声明。
 * 这里不解码字体，实际成败仍看引擎与参考端的原样渲染。
 * @param {string} block
 * @param {string} cssDir
 * @param {string} [bookRoot]
 * @returns {null | 'remote' | 'missing' | 'format'}
 */
export function engineFontFaceProblem(block, cssDir, bookRoot = cssDir) {
  let error = null;
  for (const url of fontDescriptors(block).urls) {
    const href = url.trim();
    if (/^data:/i.test(href)) return null;
    if (/^(?:[a-z][a-z0-9+.-]*:|\/\/)/i.test(href)) {
      error = 'remote';
      continue;
    }
    let file;
    try {
      file = resolve(cssDir, decodeURIComponent(href.split(/[?#]/)[0]));
    } catch {
      error = 'format';
      continue;
    }
    if (!isBookFile(file, bookRoot)) {
      error = 'missing';
      continue;
    }
    // 诊断只看容器头。每章都可能引用全部锁定字体，不能为四个字节整份读入。
    const fd = openSync(file, 'r');
    try {
      const head = Buffer.alloc(4);
      if (readSync(fd, head) === 4 &&
        ['00010000', '4f54544f', '74727565', '74746366', '774f4646', '774f4632'].includes(head.toString('hex'))) return null;
    } finally {
      closeSync(fd);
    }
    error = 'format';
  }
  return error;
}

/**
 * 去掉 fl-engine 加载不了的 @font-face 块（诊断用：浏览器对加载失败的字体只是回退，
 * 这些规则在字体锁定后也不再被任何元素引用）。返回改写后的文本与各原因计数。
 * @param {string} css
 * @param {string} cssDir
 * @returns {{ css: string, problems: Record<string, number> }}
 */
export function stripEngineUnloadableFontFaces(css, cssDir, bookRoot = cssDir) {
  /** @type {Record<string, number>} */
  const problems = {};
  let last = 0;
  let out = '';
  for (const m of maskCssValues(css).matchAll(facePattern)) {
    const end = m.index + m[0].length;
    const p = engineFontFaceProblem(css.slice(m.index, end), cssDir, bookRoot);
    if (!p) continue;
    problems[p] = (problems[p] ?? 0) + 1;
    out += css.slice(last, m.index);
    last = end;
  }
  return { css: out + css.slice(last), problems };
}

/**
 * 导出前将阅读器引用的字体复制到本批独立目录，校验副本本身。导出后只从该目录取用。
 * @param {string} fontsDir
 * @param {string} staged
 * @returns {void}
 */
export function stageReaderFonts(fontsDir, staged) {
  const buffer = Buffer.allocUnsafe(256 * 1024);
  // 样式表中的 files/ 是公共目录前缀，清单键只取文件名。
  const faces = parseLockedFaces(rules.join('\n'), fontsDir);
  const files = new Set(faces.map(({ file }) => basename(file)));
  for (const file of files) {
    const entry = registry.find((f) => f.file === file);
    if (!entry) throw new Error('锁定字体登记不完整');
    const path = join(staged, file);
    try {
      copyFileSync(join(fontsDir, file), path);
    } catch (e) {
      if (e.code !== 'ENOENT') throw e;
      throw new Error(`锁定字体文件不存在：${file}（先跑 node conformance/fonts/fetch_fonts.mjs）`);
    }
    const hash = createHash('sha256');
    const fd = openSync(path, 'r');
    try {
      for (let n; (n = readSync(fd, buffer)) > 0;) hash.update(buffer.subarray(0, n));
    } finally {
      closeSync(fd);
    }
    assertLockedFontHash(file, hash.digest('hex'), entry.sha256);
  }
}
