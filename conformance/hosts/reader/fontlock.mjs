// 字体锁定变换：让参考端与引擎用同一批确定的字体文件排版。
//
// 阅读器真实环境里正文字体链是平台字体（Windows 的 Yu Mincho / Android 的 Noto Serif CJK 等）
// 加上通用族（serif / sans-serif），书里的样式表也常写平台字体名。这些在不同机器上解析成
// 不同文件，引擎也拿不到——L1 对照没有意义。所以在宿主还原之后、渲染之前，对**所有**
// `font-family` / `font` 声明（书的样式表、章节内 <style> 与 style 属性、Fushi 注入的
// <style id="fushi-reader-style">）做同一个改写：
//   - 书自带的 @font-face 字体（src 指向书内文件）原样保留；
//   - 其余族名（平台字体、通用族、Fushi 指向 fushi.local 的竖排标点子集、local() 别名）全部去掉；
//   - 末尾补上按书语言选的锁定字体栈（conformance/fonts 的 Noto 系列）。
// 锁定字体的 @font-face 追加在 Fushi 注入的 <style id="fushi-reader-style"> 末尾，不新增元素，
// 元素路径与真实阅读器逐一相同。这是唯一偏离真实阅读器的地方，报告里单列。
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, isAbsolute, join, relative, resolve, sep } from 'node:path';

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

/** 锁定字体在解包目录里的子目录名。 */
export const LOCK_DIR = '__fl_fonts';

/**
 * 按书的 dc:language 选锁定字体栈（CJK 字体在前，拉丁后备在后；西文书反之）。
 * @param {string | null | undefined} language
 * @returns {string[]}
 */
export function lockStack(language) {
  const tag = (language ?? '').toLowerCase();
  if (tag.startsWith('ar')) return ['FL Noto Naskh Arabic', 'FL Noto Serif'];
  if (tag.startsWith('th')) return ['FL Noto Sans Thai', 'FL Noto Serif'];
  if (tag.startsWith('ja')) return ['FL Noto Sans JP', 'FL Noto Serif'];
  if (tag.startsWith('ko')) return ['FL Noto Sans KR', 'FL Noto Sans JP', 'FL Noto Serif'];
  if (/^zh(-(hant|tw|hk|mo))/.test(tag)) return ['FL Noto Sans HK', 'FL Noto Serif'];
  if (tag.startsWith('zh')) return ['FL Noto Sans SC', 'FL Noto Serif'];
  return ['FL Noto Serif', 'FL Noto Sans JP'];
}

/**
 * 把锁定字体复制进解包目录，返回相对 [fromDir] 的 @font-face 规则文本。
 * @param {string} fontsDir conformance/fonts/files
 * @param {string} extractDir
 * @param {string} fromDir 引用这些规则的文档所在目录
 * @returns {string}
 */
export function lockedFontFaces(fontsDir, extractDir, fromDir) {
  const dest = join(extractDir, LOCK_DIR);
  mkdirSync(dest, { recursive: true });
  return rules.join('\n').replace(/url\("files\/([^"]+)"\)/g, (_, file) => {
    if (!registry.some((f) => f.file === file)) throw new Error('锁定字体登记不完整');
    const target = join(dest, file);
    if (!existsSync(target)) copyFileSync(join(fontsDir, file), target);
    return 'url("' + relative(fromDir, target).split(sep).join('/') + '")';
  });
}

/**
 * 按逗号切分 font-family 列表（尊重引号）。
 * @param {string} list
 * @returns {string[]}
 */
function splitFamilies(list) {
  /** @type {string[]} */
  const out = [];
  let cur = '';
  /** @type {string | null} */
  let quote = null;
  for (const ch of list) {
    if (quote) {
      cur += ch;
      if (ch === quote) quote = null;
    } else if (ch === '"' || ch === "'") {
      quote = ch;
      cur += ch;
    } else if (ch === ',') {
      out.push(cur.trim());
      cur = '';
    } else {
      cur += ch;
    }
  }
  if (cur.trim()) out.push(cur.trim());
  return out;
}

/** @param {string} f @returns {string} */
function unquote(f) {
  const t = f.trim();
  if ((t.startsWith('"') && t.endsWith('"')) || (t.startsWith("'") && t.endsWith("'"))) {
    return t.slice(1, -1);
  }
  return t.replace(/\s+/g, ' ');
}

/**
 * 从 CSS 文本收集「书自带字体」族名：@font-face 的 src 含指向本地文件的 url()（非 http(s)）。
 * @param {string} css
 * @returns {Set<string>} 小写族名
 */
export function embeddedFamilies(css) {
  const out = new Set();
  for (const m of css.matchAll(/@font-face\s*{([^}]*)}/gi)) {
    const body = m[1];
    const fam = body.match(/font-family\s*:\s*([^;]+)/i);
    const src = body.match(/src\s*:\s*([^;]+)/i);
    if (!fam || !src) continue;
    const urls = [...src[1].matchAll(/url\(\s*(['"]?)([^'")]+)\1\s*\)/gi)].map((u) => u[2]);
    if (urls.some((u) => !/^(https?:|\/\/)/i.test(u))) out.add(unquote(fam[1]).toLowerCase());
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
  if (/^(inherit|initial|unset|revert|revert-layer|var\()/i.test(bare)) return value;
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
  // @font-face 块原样保留（不改它们的 font-family 描述符），只改写块与块之间的文本。
  let out = '';
  let last = 0;
  for (const m of css.matchAll(/@font-face\s*{[^}]*}/gi)) {
    out += lockDeclarations(css.slice(last, m.index), embedded, stack, quote) + m[0];
    last = m.index + m[0].length;
  }
  return out + lockDeclarations(css.slice(last), embedded, stack, quote);
}

/**
 * 在已屏蔽注释、引号和函数参数的 font 简写中，定位字号和可选行高之后的族名。
 * 正数若不带单位表示字重，只有零可以作无单位字号。斜体角度也不是字号。
 * @param {string} value
 * @returns {number}
 */
function shorthandFamilyStart(value) {
  const tokens = [...value.matchAll(/[^\s/]+|\//g)];
  let size = -1;
  for (const [i, m] of tokens.entries()) {
    const token = m[0];
    if (token === '/') break;
    if (/^(?:calc|min|max|clamp|var)\(/i.test(token)) {
      // 函数也可能提供字重。若后面还有明确字号，优先采用后者。
      size = i;
      continue;
    }
    if (/^(?:normal|italic|oblique|small-caps|bold(?:er)?|lighter)$/i.test(token)) continue;
    if (/^(?:(?:ultra|extra|semi)-)?(?:condensed|expanded)$/i.test(token)) continue;
    if (/^[+-]?[\d.]+(?:deg|grad|rad|turn)$/i.test(token)) continue;
    const number = /^([+-]?(?:\d*\.)?\d+(?:e[+-]?\d+)?)([a-z]+|%)?$/i.exec(token);
    if (number) {
      const amount = Number(number[1]);
      if (!number[2] && amount > 0) continue;
      if (amount >= 0) size = i;
    } else if (/^(?:x{1,2}-small|small|medium|(?:x{1,3}-)?large|smaller|larger|math)$/i.test(token)) {
      size = i;
    }
    break;
  }
  if (size < 0) return -1;
  const family = size + (tokens[size + 1]?.[0] === '/' ? 3 : 1);
  return tokens[family]?.index ?? -1;
}

/**
 * 等长屏蔽字符串、转义与函数参数，防止分号、空格和斜杠干扰声明切分。
 * 注释在词法上可以分隔记号，替换为空格，保留原串索引。
 * @param {string} css
 * @returns {string}
 */
function maskCssValues(css) {
  let depth = 0;
  const pieces = /\/\*[\s\S]*?\*\/|"(?:\\[\s\S]|[^"\\])*"|'(?:\\[\s\S]|[^'\\])*'|\\[\s\S]|[()]|[^/"'\\()]+|\//g;
  return css.replace(pieces, part => {
    if (part === '(') depth++;
    if (part === ')' && depth) depth--;
    if (!depth && part.startsWith('/*')) return ' '.repeat(part.length);
    if ((depth && part !== '(') || /^["'\\]/.test(part)) return '_'.repeat(part.length);
    return part;
  });
}

/**
 * 改写一段不含 @font-face 的 CSS 文本里的 font-family 与 font 简写。
 * @param {string} css
 * @param {Set<string>} embedded
 * @param {readonly string[]} stack
 * @param {string} quote
 * @returns {string}
 */
function lockDeclarations(css, embedded, stack, quote) {
  // 原文只替换族名区间，保留前置属性、注释和末尾优先级。
  const masked = maskCssValues(css);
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
 * 改写 HTML 文本里的 <style> 块与 style 属性；在 Fushi 的 reader style 末尾追加锁定 @font-face。
 * @param {string} html
 * @param {Set<string>} embedded
 * @param {readonly string[]} stack
 * @param {string} faces 锁定字体 @font-face 文本
 * @returns {string}
 */
export function lockHtml(html, embedded, stack, faces) {
  let out = html.replace(
    /(<style\b[^>]*>)([\s\S]*?)(<\/style>)/gi,
    (_m, open, body, close) => `${open}${lockCss(body, embedded, stack)}${close}`,
  );
  out = out.replace(/(\sstyle\s*=\s*)(["'])([\s\S]*?)\2/gi, (_m, head, q, body) => {
    return `${head}${q}${lockCss(body, embedded, stack, q === '"' ? "'" : '"')}${q}`;
  });
  // 阅读器下发章节时 HTTP 头声明 UTF-8（原生 sanitize 输出恒为 UTF-8），优先于文档内声明；
  // file:// 没有响应头，把文档内的编码声明改成 utf-8 等效还原（只动 <head> 里不可见的属性）。
  out = out
    .replace(/(<\?xml[^>]*?encoding\s*=\s*)(["'])[^"']*\2/i, '$1$2UTF-8$2')
    .replace(/(<meta\b[^>]*?\bcharset\s*=\s*)(["']?)[^"'\s/>;]+/gi, '$1$2utf-8');
  const marker = /(<style id="fushi-reader-style">[\s\S]*?)(<\/style>)/;
  if (!marker.test(out)) throw new Error('served 章节里找不到 <style id="fushi-reader-style">');
  return out.replace(marker, (_m, body, close) => `${body}\n${faces}\n${close}`);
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
    for (const m of html.matchAll(/<style\b[^>]*>([\s\S]*?)<\/style>/gi)) {
      for (const n of embeddedFamilies(m[1])) out.add(n);
    }
  }
  return out;
}

/** @param {string} p @returns {string} */
export function dirOf(p) {
  return dirname(resolve(p));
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
  for (const m of block.matchAll(/url\(\s*(['"]?)([^'")]+)\1\s*\)/gi)) {
    const href = m[2].trim();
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
    const rel = relative(bookRoot, file);
    if (!rel || isAbsolute(rel) || rel === '..' || rel.startsWith('..' + sep) || !existsSync(file)) {
      error = 'missing';
      continue;
    }
    const head = readFileSync(file).subarray(0, 4).toString('hex');
    if (['00010000', '4f54544f', '74727565', '74746366', '774f4646', '774f4632'].includes(head)) return null;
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
  const out = css.replace(/@font-face\s*{[^}]*}/gi, (block) => {
    const p = engineFontFaceProblem(block, cssDir, bookRoot);
    if (!p) return block;
    problems[p] = (problems[p] ?? 0) + 1;
    return '';
  });
  return { css: out, problems };
}
