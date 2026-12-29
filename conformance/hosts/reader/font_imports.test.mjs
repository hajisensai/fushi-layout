import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { buildDiag } from './host.mjs';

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
