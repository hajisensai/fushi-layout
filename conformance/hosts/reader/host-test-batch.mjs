// 生成可完整核验的一本书、一个抽样章。命令行测试只改动本次要验证的证据。
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { chapterSources, writeBatchJson } from './host.mjs';
import { expandProfiles } from './profiles.mjs';

/** @param {string} out @param {string} run @param {number} [index] */
export function readerTestBatch(out, run, index = 0) {
  const root = join(out, run, 'books', 'b01');
  mkdirSync(root, { recursive: true });
  const profiles = expandProfiles([]).filter((p) => p.group === 'primary');
  const served = Object.fromEntries(profiles.map(({ id, writingMode }) => {
    const file = join(root, `page.fl-${index}-${id}.html`);
    writeFileSync(file, `<!doctype html><p>${id}</p>`);
    return [id, { file, writingMode }];
  }));
  const chapter = { index, path: join(root, 'page.xhtml'), served };
  const books = [{ id: 'b01', chapterCount: 2 * index + 1, chapters: [chapter] }];
  const manifest = { run, profiles, books, samples: 1, chromium: 'chromium/test' };
  writeBatchJson(join(out, 'manifest.json'), manifest);
  writeBatchJson(join(out, 'job.json'), { samples: 1, books: [{ id: 'b01' }], profiles, out: join(out, run, 'host') });
  const sources = chapterSources(manifest, out);
  /** @param {string} id */
  function source(id) {
    return sources.start('b01', served[id].file).finish(id);
  }
  return { profiles, source, manifest };
}
