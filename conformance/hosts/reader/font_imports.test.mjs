import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { diagnoseStyles } from './font_imports.mjs';
import { buildDiag } from './host.mjs';

test('缺少顶层分号的长 @layer、@charset 和 @import 不能吞掉后续样式块', (t) => {
  const book = mkdtempSync(join(tmpdir(), 'fl-reader-long-import-'));
  t.after(() => rmSync(book, { recursive: true, force: true }));
  const page = join(book, 'chapter.html');
  const spaces = ' '.repeat(1024 * 1024);
  const name = 'x'.repeat(1024 * 1024);
  const bad = '@font-face{font-family:M;src:url(absent.ttf)}';
  const tail = '<style>' + bad + 'p{color:red}</style>';
  for (const rule of [
    '@layer' + spaces + 'base',
    '@charset' + spaces + '"utf-8"',
    '@import "' + name + '.css"',
    '@import url(' + name + '.css',
  ]) {
    const head = '<style>' + rule + '</style>';
    const result = diagnoseStyles(head + tail, page, book, 'long', undefined, () => assert.fail('不应生成外部副本'));
    assert.deepEqual(result, { html: head + '<style>p{color:red}</style>', problems: { missing: 1 } });
  }
});

test('带条件的导入保留长查询、片段、注释和嵌套函数，块规则后的导入不生效', (t) => {
  const book = mkdtempSync(join(tmpdir(), 'fl-reader-long-query-'));
  t.after(() => rmSync(book, { recursive: true, force: true }));
  const page = join(book, 'chapter.html');
  const leaf = join(book, 'leaf (a).css');
  const late = join(book, 'late.css');
  const bad = '@font-face{font-family:M;src:url(absent.ttf)}';
  writeFileSync(leaf, bad + 'p{color:green}');
  writeFileSync(late, bad);
  const prefix = '<style>@charset "utf-8";@layer/**/base, main;@IMPORT/* ; */URL( "';
  const suffix = '?q=' + '?#;{}'.repeat(65536) + '" ) layer(base) supports(selector(:is([title=";)"], p)));' +
    '@layer main {p{color:red}} @import "late.css";</style>';
  const html = prefix + 'leaf (a).css' + suffix;
  const active = new Map([['inline:0', new Set([leaf, late])]]);
  const copies = new Map();
  const result = diagnoseStyles(html, page, book, 'long', active, (file, text) => copies.set(file, text));
  assert.deepEqual(result, {
    html: prefix + 'leaf%20%28a%29.fl-diag.long.css' + suffix, problems: { missing: 1 },
  });
  assert.deepEqual(copies, new Map([[join(book, 'leaf (a).fl-diag.long.css'), 'p{color:green}']]));
});

test('导入改写保留查询与片段中的转义引号、括号和转义分隔符', (t) => {
  const book = mkdtempSync(join(tmpdir(), 'fl-reader-escaped-suffix-'));
  t.after(() => rmSync(book, { recursive: true, force: true }));
  const page = join(book, 'page.html');
  const rules = String.raw`@import 'a.css?x=\'#one';@import url(a.css\3f x=\)two);@import "a.css\#a\"b";`;
  writeFileSync(join(book, 'a.css'), '@font-face{font-family:M;src:url(absent.ttf)}');
  writeFileSync(page, '<style>' + rules + '</style>');
  const result = buildDiag(page, 'phone', book);
  assert.deepEqual(result?.problems, { missing: 1 });
  assert.equal(readFileSync(result.file, 'utf8'),
    '<style>' + rules.replaceAll('a.css', 'a.fl-diag.phone.css') + '</style>');
});

test('同一页的多个入口复用诊断图，避开书内同名资源并处理 CSS 转义', (t) => {
  const book = mkdtempSync(join(tmpdir(), 'fl-reader-multi-entry-'));
  t.after(() => rmSync(book, { recursive: true, force: true }));
  const page = join(book, 'chapter.html');
  const bad = '@font-face{font-family:M;src:url(absent.ttf)}';
  writeFileSync(join(book, 'leaf (a).css'), bad + 'p{color:blue}');
  const collision = join(book, 'leaf (a).fl-diag.phone.css');
  writeFileSync(collision, 'p{color:green}');
  writeFileSync(join(book, 'outer.css'), String.raw`@import/**/url(leaf\ \(a\).css);`);
  writeFileSync(page, '<link rel="stylesheet" href="outer.css">' +
    '<style>@import "leaf%20(a).css";</style><link rel="stylesheet" href="leaf%20(a).css?v=1#font">');
  const result = buildDiag(page, 'phone', book);
  assert.ok(result);
  assert.deepEqual(result.problems, { missing: 1 });
  assert.equal(readFileSync(collision, 'utf8'), 'p{color:green}');
  const html = readFileSync(result.file, 'utf8');
  assert.ok(html.includes('outer.fl-diag.phone.css'));
  const copy = readFileSync(join(book, 'outer.fl-diag.phone.css'), 'utf8');
  const ref = copy.match(/@import\/\*\*\/url\(([^)]*)\);/)?.[1];
  assert.ok(ref);
  assert.ok(html.includes('@import "' + ref + '";') && html.includes('href="' + ref + '?v=1#font"'));
  assert.equal(readFileSync(join(book, decodeURIComponent(ref)), 'utf8'), 'p{color:blue}');
  writeFileSync(join(book, 'leaf (a).css'), bad + 'p{color:red}');
  const next = buildDiag(page, 'phone', book);
  assert.ok(next);
  assert.notEqual(next.file, result.file);
  assert.equal(readFileSync(result.file, 'utf8'), html);
  assert.equal(readFileSync(join(book, decodeURIComponent(ref)), 'utf8'), 'p{color:blue}');
});
