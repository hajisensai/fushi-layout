// 阅读器归因用当前页面的真实计算样式，不用字符串前缀猜测是否为锁定族。
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { readerTestBatch } from './host-test-batch.mjs';
import { writeBatchJson } from './host.mjs';

const chrome = process.env.CHROME ?? '';
const skip = !chrome || !existsSync(chrome) ? '未设置无头 Chromium 路径 CHROME' : false;

test('阅读器按完整具体族名识别书内字体，保留字面标点和通用关键字的区别', { skip }, t => {
  const out = mkdtempSync(join(tmpdir(), 'fl-reader-families-'));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const run = 'run-font01';
  const { manifest, profiles } = readerTestBatch(out, run);
  // 由此次 render 登记实际浏览器版本。
  delete manifest.chromium;
  writeBatchJson(join(out, 'manifest.json'), manifest);
  const id = profiles[0].id;
  const file = manifest.books[0].chapters[0].served[id].file;
  const families = [
    ['"fl noto ſans jp"', false], ['"FL Plangothic P1"', false], ['"FL Noto Sans JP, Book"', true],
    ['" FL Noto Sans JP "', true], ['"\\22 FL Noto Sans JP\\22 "', true], ['serif', false], ['"serif"', true],
  ];
  // 空段落不请求平台字形，只检查样式采集产生的机制标记。
  const rules = families.map(([f], i) => '#f' + i + '{font-family:' + f + ', serif}').join('\n');
  const body = families.map((_, i) => '<p id="f' + i + '"></p>').join('');
  writeFileSync(file, '<!doctype html><meta charset="utf-8"><style>' + rules + '</style><body>' + body);
  const result = spawnSync(process.execPath, [join(import.meta.dirname, 'host.mjs'), 'render', '--out', out,
    '--chrome', chrome, '--only', id], { encoding: 'utf8', timeout: 60000, windowsHide: true });
  assert.ifError(result.error);
  assert.equal(result.status, 0, result.stderr + result.stdout);
  const dir = join(out, run, 'cases', 'b01', 'ch0000', id);
  const features = JSON.parse(readFileSync(join(dir, 'features.json'), 'utf8'));
  for (const [i, [name, expected]] of families.entries()) {
    assert.equal(features['1/' + i].includes('book-font'), expected, name);
  }
});
