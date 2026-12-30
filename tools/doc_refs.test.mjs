// docs/ 里 `文件.rs::符号` 形式的位置引用必须指向真实定义，函数搬家后文档随之更新。
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

/** @param {string} dir @param {string} ext @returns {string[]} 仓库相对路径，统一用 `/` */
function listFiles(dir, ext) {
  return readdirSync(path.join(ROOT, dir), { recursive: true })
    .map((name) => `${dir}/${String(name).replaceAll('\\', '/')}`)
    .filter((name) => name.endsWith(ext));
}

/** @param {string} markdown @returns {{ line: number, file: string, symbol: string }[]} */
function sourceRefs(markdown) {
  return markdown.split('\n').flatMap((text, index) =>
    [...text.matchAll(/`([\w/]+\.rs)::([\w:]+)`/g)].map((match) => ({
      line: index + 1,
      file: match[1],
      symbol: match[2].split('::').at(-1),
    })),
  );
}

/** @param {string} source @param {string} symbol @returns {boolean} */
function defines(source, symbol) {
  return new RegExp(`\\b(?:fn|struct|enum|trait|type|const|static|mod)\\s+${symbol}\\b`).test(source);
}

test('文档中的 Rust 源码位置引用都指向真实定义', () => {
  const sources = listFiles('crates', '.rs');
  const stale = [];
  let count = 0;
  for (const doc of listFiles('docs', '.md')) {
    for (const ref of sourceRefs(readFileSync(path.join(ROOT, doc), 'utf8'))) {
      count += 1;
      const found = sources.some(
        (name) =>
          `/${name}`.endsWith(`/${ref.file}`) &&
          defines(readFileSync(path.join(ROOT, name), 'utf8'), ref.symbol),
      );
      if (!found) stale.push(`${doc}:${ref.line} ${ref.file}::${ref.symbol}`);
    }
  }
  assert.ok(count > 0, '没有解析到任何位置引用');
  assert.deepEqual(stale, []);
});
