// fontlock.mjs 的单元测试：node --test conformance/hosts/reader/fontlock.test.mjs
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, readdirSync, writeFileSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import {
  completeLockStack,
  decodeCssText,
  embeddedFamilies,
  languageRules,
  stageReaderFonts,
  lockCss,
  lockHtml,
  prepareLockedFontFaces,
  supplementalFamilies,
  lockStack,
  maskCssValues,
  stripEngineUnloadableFontFaces,
} from './fontlock.mjs';

const JA = lockStack('ja');

test('阅读器在导出前拒绝缺失的字体和同名但内容不符的字体', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-reader-source-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const staged = mkdtempSync(join(dir, 'stage-'));
  assert.throws(() => stageReaderFonts(dir, staged), /锁定字体文件不存在.*fetch_fonts\.mjs/);
  const files = JSON.parse(readFileSync(new URL('../../fonts/fonts.json', import.meta.url), 'utf8')).files;
  for (const f of files) writeFileSync(join(dir, f.file), Buffer.from([0, 1, 0, 0]));
  assert.throws(() => stageReaderFonts(dir, staged), /锁定字体哈希不符.*fetch_fonts\.mjs/);
});

test('锁定栈按语言选择', () => {
  assert.deepEqual(lockStack('ja-JP'), ['FL Noto Sans JP', 'FL Noto Serif']);
  assert.deepEqual(lockStack('zh-Hant'), ['FL Noto Sans HK', 'FL Noto Serif']);
  assert.deepEqual(lockStack('zh'), ['FL Noto Sans SC', 'FL Noto Serif']);
  assert.deepEqual(lockStack('en'), ['FL Noto Serif', 'FL Noto Sans JP']);
  assert.deepEqual(lockStack(null), ['FL Noto Serif', 'FL Noto Sans JP']);
});

test('只把指向书内文件的 @font-face 算作书自带字体', () => {
  const css = `
    @font-face { font-family: "Book Mincho"; src: url(../fonts/a.otf); }
    @font-face { font-family: 'Remote'; src: url("https://fushi.local/f.woff2") format("woff2"); }
    @font-face { font-family: serif-ja; src: local("Noto Serif CJK JP"); }`;
  assert.deepEqual([...embeddedFamilies(css)], ['book mincho']);
});

test('font-family：保留书自带字体，去掉平台字体与通用族，补锁定栈，保留 !important', () => {
  const embedded = new Set(['book mincho']);
  const out = lockCss('p{font-family:"Book Mincho", "Yu Mincho", serif !important;color:red}', embedded, JA);
  assert.equal(out, 'p{font-family:"Book Mincho", "FL Noto Sans JP", "FL Noto Serif" !important;color:red}');
});

test('前置字体中的转义引号与注释不能吞掉后续书内字体，保留回退次序', () => {
  const families = embeddedFamilies(
    '@font-face{font-family:"Book, Wide";src:url(a.ttf)}' +
    '@font-face{font-family:"Book Family";src:url(b.ttf)}',
  );
  for (const missing of [String.raw`"Unknown \"Face"`, String.raw`'Unknown \'Face'`, '"Missing, One"']) {
    const input = `p{font-family:${missing}, /* 源, 字体 */ "Book, Wide", Platform, Book Family, serif !important}`;
    assert.equal(lockCss(input, families, JA),
      'p{font-family:"Book, Wide", Book Family, "FL Noto Sans JP", "FL Noto Serif" !important}');
  }
});

test('书内字体按 CSS 转义后的名称匹配，输出保留作者写法与引号内的字面内容', () => {
  const families = embeddedFamilies(String.raw`@font-face{font-family:"Book\2c  Wide";src:url(a.ttf)}
    @font-face{font-family:/* 书内, 字体 */ Book Family;src:url(b.ttf)}
    @font-face{font-family:'Ink "Mark, One';src:url(c.ttf)}
    @font-face{font-family:'A/*,*/B';src:url(d.ttf)}`);
  assert.deepEqual([...families], ['book, wide', 'book family', 'ink "mark, one', 'a/*,*/b']);
  for (const family of [
    '"Book, Wide"', String.raw`Book\, Wide`, String.raw`Book\20 Family`, 'Book   Family',
    String.raw`"Ink \"Mark, One"`, String.raw`"Book\000020Family"`, '"A/*,*/B"',
  ]) {
    assert.equal(lockCss(`font-family:${family}, Platform`, families, JA),
      `font-family:${family}, "FL Noto Sans JP", "FL Noto Serif"`);
  }
  const mixed = String.raw`font-family:Book\, Wide, "Absent", Book Family, serif`;
  assert.equal(lockCss(mixed, families, JA),
    String.raw`font-family:Book\, Wide, Book Family, "FL Noto Sans JP", "FL Noto Serif"`);
  // 引号内的重复空格有意义，不应将不同的族名合并。
  assert.equal(lockCss('font-family:"Book  Family", serif', families, JA),
    'font-family:"FL Noto Sans JP", "FL Noto Serif"');
});

test('书内具体族名做默认完整折叠，保留引号、空格、组合字符与作者回退顺序', () => {
  const names = ['Straße', 'ΣΟΣ', 'İ', 'e\u0301', ' Brand ', "'Quoted'", 'A,B', 'A\\22 B', 'x\\1 y'];
  const embedded = embeddedFamilies(names.map(name => '@font-face{font-family:"' + name + '";src:url(a.ttf)}').join(''));
  const kept = ['STRASSE', 'σοσ', 'i\u0307', 'e\u0301', '" Brand "', '"\'Quoted\'"', 'A\\,B', '"A\\"B"', 'x\\1 y'];
  const absent = ['StraßeX', 'i', 'ı', 'é', 'Brand', 'Quoted', 'A', 'B', 'xy'];
  const list = [...absent, ...kept].join(', ');
  const tail = [...kept, '"Locked"'].join(', ');
  for (const prefix of ['font-family:', 'font:italic 16px/2 ']) {
    assert.equal(lockCss(prefix + list, embedded, ['Locked']), prefix + tail);
  }
});

test('裸标识符中的不换行空格与转义尾空格保留到声明末尾', () => {
  const embedded = embeddedFamilies('@font-face{font-family:\u00a0Book\u00a0;src:url(a.ttf)}' +
    '@font-face{font-family:"Tail ";src:url(f.woff)}');
  assert.deepEqual([...embedded], ['\u00a0book\u00a0', 'tail ']);
  for (const name of ['\u00a0Book\u00a0', 'Tail\\ ']) {
    for (const prefix of ['font-family:', 'font:16px ']) {
      assert.equal(lockCss(prefix + name + ' !important', embedded, ['Locked']),
        prefix + name + ', "Locked" !important');
    }
  }
  assert.equal(lockCss('font-family:Book, Tail', embedded, ['Locked']), 'font-family:"Locked"');
});

test('书内字体即使与裸通用族折叠后同名，也不能保留系统通用族', () => {
  const css = '@font-face{font-family:"ſerif";src:url(a.ttf)}' +
    '@font-face{font-family:"inherit";src:url(b.ttf)}' +
    '@font-face{font-family:s\\61 ns-serif;src:url(c.ttf)}';
  const embedded = embeddedFamilies(css);
  assert.deepEqual([...embedded], ['serif', 'inherit']);
  assert.equal(lockCss('font-family:serif, SeRiF, s\\65 rif, ſerif, "SERIF", "inherit"', embedded, ['Locked']),
    'font-family:ſerif, "SERIF", "inherit", "Locked"');
  assert.equal(lockCss('font-family:in\\68 erit', embedded, ['Locked']), 'font-family:in\\68 erit');
  assert.equal(lockCss('font-family:"ſerif", serif', embedded, ['Serif', 'Other']), 'font-family:"ſerif", "Other"');
});

test('font 简写只改族名部分；@font-face 描述符不动；inherit 不动', () => {
  const css = '@font-face{font-family:"X";src:url(a.ttf)} h1{font: bold 1.2em/1.5 sans-serif} b{font-family: inherit}';
  const out = lockCss(css, new Set(['x']), JA);
  assert.equal(
    out,
    '@font-face{font-family:"X";src:url(a.ttf)} h1{font: bold 1.2em/1.5 "FL Noto Sans JP", "FL Noto Serif"} b{font-family: inherit}',
  );
});

test('font 数字字重不能吃掉字号、行高或其他前置属性', () => {
  for (const lead of [
    '24px', 'normal 24px', '700 24px', '700 24px/36px', 'italic 650.5 1.2em / 1.6',
    '500 small-caps 120%/normal', 'oblique 12deg 600 large / 150%',
    '700 0/0', '700 +0/0', '700 -0/0', '700 -0px/0', '700 -0%/0',
    'var(--weight) 24px/36px', '700 var(--size)/1.5', '700 calc(1em + 2px)/calc(1.5em + 1px)',
  ]) {
    const input = `p{font:${lead} "Book, Serif", serif !important;color:red}`;
    assert.equal(lockCss(input, new Set(['book, serif']), JA),
      `p{font:${lead} "Book, Serif", "FL Noto Sans JP", "FL Noto Serif" !important;color:red}`);
  }
});

test('font 简写跳过注释与引号中的假声明，保留字号和行高之间的注释', () => {
  const prefix = '/* font:700 9px serif; */ p{content:" font:500 10px serif;";';
  const lead = 'font:700/**/24px /* 1px; */ / /* 2px */ 36px /* 字体 */ ';
  const input = prefix + lead + '"Body; Text", serif}';
  assert.equal(lockCss(input, new Set(['body; text']), JA),
    prefix + lead + '"Body; Text", "FL Noto Sans JP", "FL Noto Serif"}');
  assert.equal(lockCss('p{font:700 /* 保留 */ 24px/36px serif}b{color:red}', new Set(), JA),
    'p{font:700 /* 保留 */ 24px/36px "FL Noto Sans JP", "FL Noto Serif"}b{color:red}');
  const suffix = ' /* 保留 */ !/**/important /* 3px; */';
  assert.equal(lockCss('p{font:700 24px serif' + suffix + '}', new Set(), JA),
    'p{font:700 24px "FL Noto Sans JP", "FL Noto Serif"' + suffix + '}');
  const unresolved = 'p{font:inherit}b{font:caption}i{font:var(--body)}';
  assert.equal(lockCss(unresolved, new Set(), JA), unresolved);
});

test('阅读器 style 块与行内 font 简写保留数字字重、字号和行高', () => {
  const html = '<style id="fushi-reader-style">p{font:700 24px/36px serif}</style>' +
    '<p style="font:italic 500 16px/1.5 serif">文</p>';
  const out = lockHtml(html, new Set(), JA, '');
  assert.ok(out.includes('p{font:700 24px/36px "FL Noto Sans JP", "FL Noto Serif"}'));
  assert.ok(out.includes(`style="font:italic 500 16px/1.5 'FL Noto Sans JP', 'FL Noto Serif'"`));
});

test('HTML：改 <style> 与 style 属性，锁定 @font-face 追加进 fushi-reader-style，编码声明改 utf-8', () => {
  const html =
    '<?xml version="1.0" encoding="Shift_JIS"?><html><head><meta charset="shift_jis"/>' +
    '<style id="fushi-reader-style">body{font-family:serif}</style></head>' +
    '<body><p style="font-family: monospace">x</p></body></html>';
  const out = lockHtml(html, new Set(), JA, '@font-face{font-family:"FL Noto Serif"}');
  assert.match(out, /encoding="UTF-8"/);
  assert.match(out, /<meta charset="utf-8"\/>/);
  assert.match(out, /body\{font-family:"FL Noto Sans JP", "FL Noto Serif"\}\n@font-face\{font-family:"FL Noto Serif"\}\n<\/style>/);
  assert.match(out, /<p style="font-family: 'FL Noto Sans JP', 'FL Noto Serif'">/);
});

test('引擎可加载性：远程 / 缺文件 / 非 字体容器判问题，WOFF2 保留，只有 local() 的跳过', () => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-lock-'));
  writeFileSync(join(dir, 'a.ttf'), Buffer.from([0, 1, 0, 0, 0, 0]));
  writeFileSync(join(dir, 'b.woff2'), Buffer.from('wOF2xxxx'));
  writeFileSync(join(dir, 'bad.ttf'), Buffer.from('????'));
  const css = [
    '@font-face{font-family:A;src:url(a.ttf)}',
    '@font-face{font-family:B;src:url(b.woff2) format("woff2")}',
    '@font-face{font-family:Invalid;src:url(bad.ttf)}',
    '@font-face{font-family:C;src:url("https://fushi.local/x.woff2")}',
    '@font-face{font-family:D;src:url(missing.otf)}',
    '@font-face{font-family:E;src:local("Noto Serif CJK JP")}',
  ].join('\n');
  const r = stripEngineUnloadableFontFaces(css, dir);
  assert.deepEqual(r.problems, { format: 1, remote: 1, missing: 1 });
  assert.equal(r.css, '@font-face{font-family:A;src:url(a.ttf)}\n@font-face{font-family:B;src:url(b.woff2) format("woff2")}\n\n\n\n@font-face{font-family:E;src:local("Noto Serif CJK JP")}');
});

test('诊断不应删除首项失败但后备字体存在的规则', () => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-reader-face-'));
  try {
    writeFileSync(join(dir, 'local face.woff2'), Buffer.from('wOF2xxxx'));
    const css = '@font-face{font-family:Book;src:url(https://example.invalid/face),url("local%20face.woff2?rev=1")}';
    assert.deepEqual(stripEngineUnloadableFontFaces(css, dir), { css, problems: {} });
    const data = '@font-face{font-family:Inline;src:url(data:font/woff2;base64,d09GMg==)}';
    assert.deepEqual(stripEngineUnloadableFontFaces(data, dir), { css: data, problems: {} });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('字体 URL 引号内的括号属于文件名，锁定和诊断均保留可用的书内后备', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-reader (书) '));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  for (const [quote, file] of [
    ['"', '正文 (修订).woff2'],
    ["'", '正文 (修订).woff2'],
    ['"', "O'Brien (修订).woff2"],
    ["'", '甲&amp;乙 (修订).woff2'],
  ]) {
    writeFileSync(join(dir, file), Buffer.from('wOF2xxxx'));
    const local = `url( ${quote}${file}?v=1#face${quote} ) format("woff2")`;
    const css = `@font-face{font-family:Book;src:url(https://example.invalid/a),${local}}`;
    const embedded = embeddedFamilies(css);
    assert.deepEqual([...embedded], ['book']);
    assert.match(lockCss('p{font-family:Book,serif}', embedded, JA), /font-family:Book,/);
    assert.deepEqual(stripEngineUnloadableFontFaces(css, dir), { css, problems: {} });
  }
  const remote = '@font-face{font-family:Remote;src:url("https://example.invalid/a(b).woff2")}';
  const missing = '@font-face{font-family:Absent;src:url("缺失 (1).woff2")}';
  assert.deepEqual([...embeddedFamilies(remote)], []);
  assert.deepEqual(stripEngineUnloadableFontFaces(remote + missing, dir), {
    css: '', problems: { remote: 1, missing: 1 },
  });
});

/** @param {string} dir @returns {void} */
function writeTestFonts(dir) {
  const fonts = JSON.parse(readFileSync(new URL('../../fonts/fonts.json', import.meta.url), 'utf8')).files;
  for (const f of fonts) writeFileSync(join(dir, f.file), 'locked');
}

test('引用公共锁定字体，保留扩展 B–F/I 的码位限定，路径相对当前文档', () => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-reader-stack-'));
  try {
    writeTestFonts(dir);
    const book = join(dir, 'book');
    const facesFor = prepareLockedFontFaces(dir, book);
    const css = facesFor(join(book, 'EPUB'));
    assert.match(css, /url\("\.\.\/__fl_fonts\/NotoSerif\.ttf"\)/);
    assert.doesNotMatch(css, /url\("files\/|FL Ahem/);
    assert.match(css, /unicode-range:\s*U\+20000-2A6DF, U\+2A700-2B73F, U\+2B740-2B81E, U\+2B820-2CEAD, U\+2CEB0-2EBE0, U\+2EBF0-2EE5D;/);
    for (const family of supplementalFamilies) assert.ok(css.includes('"' + family + '"'));
    assert.equal(lockStack('th-TH')[0], 'FL Noto Sans Thai');
    assert.equal(lockStack('ar')[0], 'FL Noto Naskh Arabic');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('按文字、地区及章节 lang 锁定混排回退，非语言字符串不得拼入选择器', () => {
  assert.equal(lockStack('zh-MO')[0], 'FL Noto Sans HK');
  assert.equal(lockStack('zh-Hans-HK')[0], 'FL Noto Sans SC');
  assert.equal(lockStack('zh-Hant-CN')[0], 'FL Noto Sans HK');
  assert.equal(lockStack('lo')[0], 'FL Noto Sans Lao');
  assert.equal(lockStack('ur-PK')[0], 'FL Noto Nastaliq Urdu');
  assert.equal(lockStack('pa-Guru')[0], 'FL Noto Serif');
  assert.equal(lockStack('ja-Latn')[0], 'FL Noto Serif');
  const stack = completeLockStack('ja');
  assert.deepEqual(stack.slice(0, 2), JA);
  assert.equal(stack.length, new Set(stack).size);
  for (const name of [...supplementalFamilies, 'FL Noto Sans SC', 'FL Noto Sans KR']) assert.ok(stack.includes(name));
  assert.ok(!stack.includes('FL Ahem'));
  const css = languageRules(['ko', 'ko', 'ko-KR', 'zh-TW', 'ja"] { color:red } /*']);
  assert.match(css, /:where\(\[lang="ko"\], \[lang="ko-KR"\]\) \{ font-family: "FL Noto Sans KR"/);
  assert.match(css, /\[lang="zh-TW"\]\) \{ font-family: "FL Noto Sans HK"/);
  assert.doesNotMatch(css, /color:red/);
});

test('锁定字体避开书内同名资源，跨章节复用同一份副本', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-reader-collision-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  writeTestFonts(dir);
  const book = join(dir, 'book');
  const occupied = join(book, '__fl_fonts');
  mkdirSync(occupied, { recursive: true });
  writeFileSync(join(occupied, 'NotoSerif.ttf'), 'author');
  writeFileSync(join(book, '__fl_fonts-1'), 'other');

  const facesFor = prepareLockedFontFaces(dir, book);
  const nested = join(book, 'EPUB', 'text');
  /** @param {string} fromDir @returns {string} */
  const lockedPath = (fromDir) => {
    const match = facesFor(fromDir).match(/url\("([^"]*\/NotoSerif\.ttf)"\)/);
    assert.ok(match);
    return resolve(fromDir, match[1]);
  };
  const target = lockedPath(nested);
  assert.equal(readFileSync(target, 'utf8'), 'locked');
  assert.equal(lockedPath(book), target);
  assert.deepEqual(readdirSync(occupied), ['NotoSerif.ttf']);
  assert.equal(readFileSync(join(occupied, 'NotoSerif.ttf'), 'utf8'), 'author');
  assert.equal(readFileSync(join(book, '__fl_fonts-1'), 'utf8'), 'other');
});

test('锁定、诊断与族名收集按同一组真实的 @font-face 规则处理', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-reader-lex-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  writeFileSync(join(dir, "O'Brien; (本).woff2"), 'wOF2xxxx');
  const decoys = '/* @font-face{font-family:C;src:url(absent.ttf)} */' +
    'p:after{content:"@font-face{font-family:T;src:url(absent.ttf)}"}' +
    '@font-face{font-family:Local;src:local("url(no.ttf)")}';
  const faces = String.raw`@font-face/**/{font-family:"Book; } Serif";src:url("https://example.invalid/x"),url('O\'Brien; (本).woff2')}
    @font-face{font-family:Embedded;src:url(data:font/woff2;base64,d09GMg==)}
    @font-face{font-family:Fallback;src:url(no.woff2),url(O\27 Brien;\ \(本\).woff2)}`;
  const css = decoys + faces;
  const embedded = embeddedFamilies(css);
  assert.deepEqual([...embedded], ['book; } serif', 'embedded', 'fallback']);
  assert.deepEqual(stripEngineUnloadableFontFaces(css, dir), { css, problems: {} });
  assert.equal(lockCss(css + 'p{font:700 14px/18px "Book; } Serif", Embedded, Fallback, serif}', embedded, JA),
    css + 'p{font:700 14px/18px "Book; } Serif", Embedded, Fallback, "FL Noto Sans JP", "FL Noto Serif"}');
  const absent = '@font-face{font-family:Absent;src:url(no.ttf) /* url(data:x) */}';
  assert.deepEqual(stripEngineUnloadableFontFaces(css + absent, dir), { css, problems: { missing: 1 } });
});

test('族名以 CSS 全局关键词开头时也要改写后备，真正的全局声明保持原样', () => {
  const css = 'p{font-family:InitialBook, serif}q{font-family:inherit}r{font-family:revert-layer}';
  assert.equal(lockCss(css, new Set(['initialbook']), ['Locked']),
    'p{font-family:InitialBook, "Locked"}q{font-family:inherit}r{font-family:revert-layer}');
});

test('行内样式先还原字符引用再锁定，正文、其他属性和样式文本保持独立', () => {
  const before = '<!-- <style id="fushi-reader-style"></style> -->' +
    '<style id="fushi-reader-style">p:after{content:\' style="font-family:serif"\'}</style>' +
    '<p title=\' style="font-family:serif"\' style="font:700 16px &quot;Book, Serif&quot;, Ink&amp;Pen, serif !important;color:red">' +
    ' style="font-family:serif"</p><b style=\'font-family:&#34;Book, Serif&#34;, serif\'>文</b>';
  const expected = before.replace('}</style>', '}\n/* faces */\n</style>')
    .replace('Ink&amp;Pen, serif', "Ink&amp;Pen, 'Locked'")
    .replace('&#34;Book, Serif&#34;, serif', '"Book, Serif", "Locked"');
  assert.equal(lockHtml(before, new Set(['book, serif', 'ink&pen']), ['Locked'], '/* faces */'), expected);
});

test('多兆字节的带引号 data 字体不会耗尽调用栈或破坏后续声明', () => {
  const data = '@font-face{font-family:Wide;src:url("data:font/woff2;base64,' + 'A'.repeat(8 * 1024 * 1024) + '")}';
  assert.deepEqual([...embeddedFamilies(data)], ['wide']);
  const tail = lockCss(data + 'p{font:600 15px Wide, serif}', new Set(['wide']), ['Locked']).slice(data.length);
  assert.equal(tail, 'p{font:600 15px Wide, "Locked"}');
});

test('CSS 转义按码点解码，十六进制后的空白、转义换行和字面空格各自处理', () => {
  assert.equal(decodeCssText('A\\00002c\r\n B\\\r\nC\\\nD\\\fE\\𠀀'), 'A, BCDE𠀀');
  assert.equal(decodeCssText('A\\20   B\t \n C', true), 'A  B C');
  assert.equal(decodeCssText('\\0 \\D800 \\110000 '), '\ufffd\ufffd\ufffd');
});

test('嵌套函数与转义标点不影响等长屏蔽，未闭合参数一直屏蔽到末尾', () => {
  const value = 'fn('.repeat(32768) + '")};",/* ) */\\),𠀀' + ')'.repeat(32768);
  const before = 'p{--a:';
  const after = ';font-family:Book,serif}';
  const css = before + value + after;
  assert.equal(maskCssValues(css), before + 'fn(' + '_'.repeat(value.length - 4) + ')' + after);
  assert.equal(lockCss(css, new Set(['book']), ['Locked']), before + value + ';font-family:Book, "Locked"}');
  const open = 'fn(\\);font-family:Platform;/* ) */"("';
  assert.equal(maskCssValues(open), 'fn(' + '_'.repeat(open.length - 3));
});

test('真实嵌套规则保留最后有效的 src，无候选与只有 local() 的声明分开处理', (t) => {
  const book = mkdtempSync(join(tmpdir(), 'fl-reader-nested-face-'));
  t.after(() => rmSync(book, { recursive: true, force: true }));
  const local = '@font-face{font-family:Local;src:url(missing.ttf);src:local("url(fake.ttf)")}';
  const absent = '@font-face{font-family:Absent;src:url(missing.ttf);src:bad("url(fake.ttf)")}';
  const face = '@font-face{font-family:Book;src:url(missing.ttf);src:url(data:font/woff2;base64,AA==)}';
  const prefix = '@media screen{@supports (display:grid){@layer fonts{';
  const tail = 'p{font:var(--weight) clamp(1em, calc(4vw + 1px), 2em)/1.5 Book, serif}}}}';
  const css = prefix + local + absent + face + tail;
  const embedded = embeddedFamilies(css);
  assert.deepEqual([...embedded], ['absent', 'book']);
  assert.equal(lockCss(css, embedded, ['Locked']), css.replace('Book, serif', 'Book, "Locked"'));
  assert.deepEqual(stripEngineUnloadableFontFaces(css, book), {
    css: prefix + local + face + tail, problems: { missing: 1 },
  });
});
