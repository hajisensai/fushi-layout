// 在 fetch_fonts.mjs 后运行，设置 CHROME 时同时验证 Chromium 的实际字体使用。
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';

import { HOST_LOCK_CSS } from '../hosts/fushi/snapshot.mjs';
import { findFontProblems, loadLockedCoverage } from './font_coverage.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const fonts = resolve(here, '../fonts');
const sample = '😀 👍🏾 ☀️ ❤️ 👨‍👩‍👧 👩🏽‍💻 🇯🇵 ☑️ ❄️ ⚠️ 🔊 📖 ⛳ 🔍 𝔸 ∠ ⋂ ⧉ ⠁ 𠀀 𪛟';

test('锁定字体覆盖词典常见标记、emoji 和扩展 B 全段', () => {
  const coverage = loadLockedCoverage(join(fonts, 'fonts.css'));
  const required = new Map([
    ['fl noto emoji', '😀👍🏾'],
    ['fl noto color emoji', '☀️❤️☑️❄️⚠️'],
    ['fl noto sans math', '𝐀⧉'],
    ['fl noto sans symbols 2', '⠁'],
    ['fl plangothic p1', '𠀀𪛟'],
  ]);
  for (const [family, text] of required) {
    const report = {
      usages: [{ families: family, text, where: 'li' }],
      faces: [{ family, status: 'loaded' }],
      unknown: [],
    };
    assert.deepEqual(findFontProblems(report, coverage), []);
    assert.ok(findFontProblems({ ...report, faces: [] }, coverage).length);
  }
  const heart = {
    usages: [{ families: 'FL Noto Emoji', text: '❤️', where: 'li' }],
    faces: [{ family: 'FL Noto Emoji', status: 'loaded' }],
    unknown: [],
  };
  assert.match(findFontProblems(heart, coverage).join(), /不在任何锁定字体里/);
  const [extB] = coverage.get('fl plangothic p1');
  assert.deepEqual(extB.ranges, [[0x20000, 0x2a6df]]);
  for (let cp = 0x20000; cp <= 0x2a6df; ++cp) assert.ok(extB.cmap.has(cp), '缺字 U+' + cp.toString(16));
});

test('Chromium 的宿主字体栈可显示词典标记与整簇表情，不借用系统字体', { skip: !process.env.CHROME }, (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-host-fonts-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const links = ['fonts.css', 'supplemental.css'].map((name) =>
    '<link rel="stylesheet" href="' + pathToFileURL(join(fonts, name)).href + '">',
  ).join('');
  const html = '<meta charset="utf-8">' + links + '<style>' + HOST_LOCK_CSS +
    ' ul {list-style-type:"⧉"}</style><ul><li>' + sample + '</li></ul>';
  const path = join(dir, 'sample.html');
  writeFileSync(path, html);
  const result = spawnSync(process.execPath, [
    join(here, 'extract.mjs'), '--chrome', process.env.CHROME, '--out', join(dir, 'out'), path,
  ], { encoding: 'utf8', timeout: 60000 });
  assert.ifError(result.error);
  assert.equal(result.status, 0, result.stderr + result.stdout);
});
