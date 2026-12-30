// 在 fetch_fonts.mjs 后运行，设置 CHROME 时同时验证 Chromium 的实际字体使用。
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';

import { HOST_LOCK_CSS } from '../hosts/fushi/snapshot.mjs';
import { buildPrimaryFontErrorsJs } from './common.mjs';
import { Cdp, closeBrowser, createPageTarget, evaluateString, launchReference, navigateAndWaitLoad } from './extract.mjs';
import { findFontProblems, loadLockedCoverage } from './font_coverage.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const fonts = resolve(here, '../fonts');
const sample = '😀 👍🏾 ☀️ ❤️ 👨‍👩‍👧 👩🏽‍💻 🇯🇵 ☑️ ❄️ ⚠️ 🔊 📖 ⛳ 🔍 𝔸 ∠ ⋂ ⧉ ⠁ ♃ ☊ ⚢ 🜀 𠀀 𪛟 𫜴 𫠞 𬺭 𮯠 𮹝';

test('锁定字体覆盖词典常见标记、emoji 和扩展 B 全段及 C–F/I', () => {
  const coverage = loadLockedCoverage(join(fonts, 'fonts.css'));
  const required = new Map([
    ['fl noto emoji', '😀👍🏾'],
    ['fl noto color emoji', '☀️❤️☑️❄️⚠️'],
    ['fl noto sans math', '𝐀⧉'],
    ['fl noto sans symbols 2', '⠁'],
    ['fl noto sans symbols', '♃☊⚢🜀'],
    ['fl plangothic p1', '𠀀𪛟𫜴𫠞𬺭𮯠𮹝'],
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
  const [extension] = coverage.get('fl plangothic p1');
  const ranges = [[0x20000, 0x2a6df], [0x2a700, 0x2b73f], [0x2b740, 0x2b81e],
    [0x2b820, 0x2cead], [0x2ceb0, 0x2ebe0], [0x2ebf0, 0x2ee5d]];
  assert.deepEqual(extension.ranges, ranges);
  for (const [lo, hi] of ranges) {
    for (let cp = lo; cp <= hi; ++cp) assert.ok(extension.cmap.has(cp), '缺字 U+' + cp.toString(16));
  }
});

test('Chromium：已加载的字面族名与计算样式分别解码，裸泛型和首尾空格不冒充主字体', { skip: !process.env.CHROME }, async () => {
  const font = readFileSync(resolve(here, '../../crates/fl_engine/tests/corpus/assets/ahem.woff')).toString('base64');
  const families = ['"A, B"', '"\\22 Book\\22 "', '"Line\\a Break"', '"serif"', '"Of\\27 fice"', '"Base"'];
  const css = families.map((family, i) => '@font-face{font-family:' + family + ';src:url(data:font/woff;base64,' +
    font + ')} #f' + i + '{font-family:' + family + '}').join('\n');
  const html = '<!doctype html><meta charset="utf-8"><style>' + css + '</style>' +
    families.map((_, i) => '<p id="f' + i + '">A</p>').join('') +
    '<div style="font-family:Book, Base">A</div><div style="font-family:serif">A</div>' +
    '<div style="font-family:&quot; Base &quot;, Base">A</div><div style="font-family:BASE">A</div>';
  const browser = await launchReference(process.env.CHROME, 30000);
  let cdp;
  try {
    cdp = await Cdp.connect(browser.transport, 30000);
    const targetId = await createPageTarget(cdp);
    const { sessionId: sid } = await cdp.send('Target.attachToTarget', { targetId, flatten: true });
    await cdp.send('Page.enable', {}, sid);
    await navigateAndWaitLoad(cdp, sid, 'data:text/html;charset=utf-8,' + encodeURIComponent(html));
    const result = await evaluateString(cdp, sid, 'document.fonts.ready.then(() => JSON.stringify(' +
      buildPrimaryFontErrorsJs(new Map()) + '))', { awaitPromise: true });
    assert.deepEqual(JSON.parse(result), ['div（ Base ）', 'div（Book）', 'div（serif）']);
  } finally {
    await closeBrowser(cdp, browser);
  }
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

test('Chromium：行盒主字体不是锁定字体时判失败（没有文字的行、主族是系统字体的行）', { skip: !process.env.CHROME }, (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-primary-font-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const link = '<link rel="stylesheet" href="' + pathToFileURL(join(fonts, 'fonts.css')).href + '">';
  const block = '<span style="display:inline-block;width:6px;height:10px;vertical-align:top"></span>';
  const cases = [
    // 只有行内块的行：没有字形，支柱仍取自主字体（这里是浏览器默认的系统字体）。
    ['atomic-only', '<div>' + block + '</div>', /行盒主字体不是锁定字体 \[div（/],
    // 主族是系统字体、字形落到锁定后备族：字形检查看不出来，行高却取自系统字体。
    ['system-first', link + '<div style="font-family: Arial, \'FL Noto Serif\'">x</div>', /行盒主字体不是锁定字体 \[div（Arial）\]/],
    ['locked', link + '<div style="font-family: var(--fl-font-latin)">' + block + 'x</div>', null],
  ];
  for (const [name, body, expected] of cases) {
    const path = join(dir, name + '.html');
    writeFileSync(path, '<!DOCTYPE html><meta charset="utf-8"><style>body{margin:0;font-family:var(--fl-font-latin)}</style>' + body);
    const result = spawnSync(process.execPath, [
      join(here, 'extract.mjs'), '--chrome', process.env.CHROME, '--out', join(dir, 'out'), path,
    ], { encoding: 'utf8', timeout: 60000 });
    assert.ifError(result.error);
    if (expected) {
      assert.equal(result.status, 1, name);
      assert.match(result.stderr + result.stdout, expected, name);
    } else {
      assert.equal(result.status, 0, result.stderr + result.stdout);
    }
  }
});

/** @param {string} children @returns {string} */
function svgBlock(children) {
  return '<svg display="block" width="160" height="60">' + children + '</svg>';
}

test('Chromium：检查 SVG、穿过无盒容器的行内内容、生成内容及宿主的行盒主字体', { skip: !process.env.CHROME }, (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-generated-font-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const link = '<link rel="stylesheet" href="' + pathToFileURL(join(fonts, 'fonts.css')).href + '">';
  /** @param {string} rules @returns {string} */
  const generated = (rules) => link + '<style>li{list-style-position:inside}' + rules + '</style><div>A</div><p>A</p><li>A</li>';
  /** @param {string} rules @returns {string} */
  const onlyGenerated = (rules) => link + '<style>li{list-style-position:inside}' + rules +
    '</style><aside>A</aside><div></div><p></p><li></li><section></section><article></article>';
  const contents = link + '<style>div{font:80px serif}span{display:contents;font:24px var(--fl-font-latin)}</style>';
  const shape = '<g><path d="M0 0L16 0L4 12Z"/></g>';
  const drawing = '<svg width="20" height="20">' + shape + '</svg>';
  /** @type {Array<[string, string, RegExp | null]>} */
  const cases = [
    // SVG 图形不是 HTML 行内盒。行内根仍受外层支柱约束，真实文字和嵌入的 HTML 也须检查。
    ['svg-graphics', svgBlock('<title>说明</title><a>' + shape + '</a>'), null],
    ['svg-inline', contents + '<div><span>' + drawing + '</span></div>', /行盒主字体不是锁定字体 \[div（serif）\]/],
    ['svg-text-locked', link + svgBlock('<text y="20">A<tspan>B</tspan></text>'), null],
    ['svg-text-system', svgBlock('<text y="20" font-family="serif">A</text>'), /回退到系统字体 \[[^\]]+\]/],
    ['svg-tspan', link + svgBlock('<text y="20">A<tspan style="font-family:Missing,var(--fl-font-latin)">B</tspan></text>'),
      /行盒主字体不是锁定字体 \[tspan（Missing）\]/],
    ['svg-text-link', link + svgBlock('<text y="20">A<a style="font-family:Missing,var(--fl-font-latin)">B</a></text>'),
      /行盒主字体不是锁定字体 \[a（Missing）\]/],
    ['svg-html', contents + svgBlock('<foreignObject width="160" height="60"><div><span>A</span></div></foreignObject>'),
      /行盒主字体不是锁定字体 \[div（serif）\]/],
    // 文字和行内块穿过无盒容器，外层 div 仍提供行盒支柱。
    ['contents-text', contents + '<div><span>x</span></div>', /行盒主字体不是锁定字体 \[div（serif）\]/],
    ['contents-nested', contents + '<div><span><span><i style="display:inline-block"></i></span></span></div>',
      /行盒主字体不是锁定字体 \[div（serif）\]/],
    ['contents-nbsp', contents + '<div><span>&nbsp;</span></div>', /行盒主字体不是锁定字体 \[div（serif）\]/],
    ['contents-pre', contents + '<div><span style="white-space:pre"> </span></div>',
      /行盒主字体不是锁定字体 \[div（serif）\]/],
    // 空白、隐藏内容和独立块盒不构成外层行盒。无盒容器自身的系统字体也不提供支柱。
    ['contents-controls', contents + '<div><span> <i hidden>x</i><b style="display:block">x</b></span></div>' +
      '<p><span style="font-family:serif"><b style="font-family:var(--fl-font-latin)">x</b></span></p>', null],
    // 深处伪元素单独成行。空伪元素与外侧文字共行时才检查其主字体。
    ['contents-generated', contents + '<style>#end::before{content:counter(item)}p span::after{content:"";font:80px serif}' +
      'section span::before{content:"";font:80px serif}</style><div>' + '<span>'.repeat(128) +
      '<span id="end"></span>' + '</span>'.repeat(128) + '</div><p><span></span>x</p><section><span></span></section>',
      /行盒主字体不是锁定字体 \[div（serif）, span::after（serif）\]/],
    // 正文始终用已加载的锁定字体。没有字形的空字符串仍然生成行内盒。
    ['empty-pseudo', generated('div::before,p::after,li::marker{content:"";font:80px serif}'),
      /行盒主字体不是锁定字体 \[div::before（serif）, li::marker（serif）, p::after（serif）\]/],
    ['loaded-pseudo', generated('div::before,p::after,li::marker{content:"B";font:40px "FL Ahem"}'), null],
    // 浏览器自动生成的默认控件文案也必须只用本页所锁定的拉丁字体。
    ['default-labels', link + '<style>input,input::file-selector-button{font-family:var(--fl-font-latin)}</style>' +
      '<details>Text</details><input type="submit"><input type="reset"><input type="date"><input type="file">', null],
    ['unloaded-pseudo', generated('@font-face{font-family:OnlyZ;src:url(data:font/ttf;base64,AAAA);unicode-range:U+5A}' +
      'div::before{content:"B";font-family:OnlyZ,"FL Ahem"}'), /行盒主字体不是锁定字体 \[div::before（OnlyZ）\]/],
    ['block-pseudo', onlyGenerated('@font-face{font-family:OnlyZ;src:url(data:font/ttf;base64,AAAA);unicode-range:U+5A}' +
      'div::before{display:block;content:"B";font-family:OnlyZ,"FL Ahem"}'), /行盒主字体不是锁定字体 \[div::before（OnlyZ）\]/],
    ['system-pseudo', generated('p::after{content:"B";font-family:serif}'), /回退到系统字体 \[[^\]]+\]/],
    ['broken-pseudo', generated('@font-face{font-family:Broken;src:url(data:font/ttf;base64,AAAA)}' +
      'li::marker{content:"B";font-family:Broken,"FL Ahem"}'), /加载失败 \[Broken\]/],
    ['inactive-pseudo', generated('div::before{content:none;font-family:serif}p::after{content:"";display:none;font-family:serif}li::marker{content:"A"}'), null],
    // 伪元素覆盖自身字体时仍受宿主支柱影响；继承未锁定字体则两处都应报告。
    ['host-primary', onlyGenerated('div,p,li,section,article{font:80px serif}' +
      'div::before,p::after,li::marker{content:"B";font:24px "FL Ahem"}' +
      'section::before{content:"B";font-size:24px}article::after{content:" ";white-space:pre;font:24px "FL Ahem"}'),
      /行盒主字体不是锁定字体 \[article（serif）, div（serif）, li（serif）, p（serif）, section::before（serif）, section（serif）\]/],
    ['host-locked', onlyGenerated('div::before,p::after{content:"B"}li::marker{content:"B";font:24px "FL Ahem"}'), null],
    ['no-host-line', onlyGenerated('div,p,li,section,article{font:80px serif}' +
      'div::before,li::marker{content:""}p::after{content:" "}' +
      'section::after{content:"B";position:absolute;font:24px "FL Ahem"}' +
      'article::before{content:"B";display:block;font:24px "FL Ahem"}'), null],
    // 计算后的 content 仍是函数或关键字。仅实际产生行内文字的宿主应被报告。
    ['generated-functions', onlyGenerated('div,p,li,section,article{font:80px serif;counter-reset:item 2}' +
      'div::before,p::after,li::marker,section::after,article::before{font:24px "FL Ahem"}' +
      'div::before{content:counter(item)}p::after{content:counters(item,".")}' +
      'li{list-style-type:decimal}section::after{quotes:"A" "B";content:open-quote}' +
      'article::before{content:counter(item,none) "B"}'),
      /行盒主字体不是锁定字体 \[article（serif）, div（serif）, li（serif）, p（serif）, section（serif）\]/],
    ['silent-functions', onlyGenerated('div,p,li,section,article{font:80px serif;counter-reset:item 2}' +
      'div::before{content:counter(item,none)}p::after{content:counters(item,".",none)}' +
      'li{list-style-type:none}section::after{quotes:none;content:open-quote}' +
      'article::before{content:"" / "B"}'), null],
  ];
  // 同一浏览器、独立页面，按 case_id 逐条断言，避免每个场景都启动进程。
  const paths = cases.map(([name, body]) => {
    const path = join(dir, name + '.html');
    writeFileSync(path, '<!DOCTYPE html><meta charset="utf-8"><style>body{margin:0;font-family:var(--fl-font-latin)}</style>' + body);
    return path;
  });
  const result = spawnSync(process.execPath, [
    join(here, 'extract.mjs'), '--chrome', process.env.CHROME, '--case-root', dir,
    '--concurrency', '1', '--out', join(dir, 'out'), ...paths,
  ], { encoding: 'utf8', timeout: 60000 });
  assert.ifError(result.error);
  const output = result.stdout + result.stderr;
  assert.equal(result.status, 1, output);
  for (const [name, , expected] of cases) {
    const prefix = expected ? '✗ ' + name + '.html：' : '✓ ' + name + '.html → ';
    const line = output.split(/\r?\n/).find((s) => s.startsWith(prefix));
    assert.ok(line, name + '\n' + output);
    if (expected) assert.match(line, expected, name);
  }
});
