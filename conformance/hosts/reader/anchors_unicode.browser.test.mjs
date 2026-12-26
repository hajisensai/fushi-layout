// 原创正文、锁定字体和真实 DOM。学习单位起点由测试给定，不依赖私有阅读器脚本。
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { pathToFileURL } from 'node:url';
import { Cdp, createPageTarget, evaluateString, launch, navigateAndWaitLoad, unlockedFonts } from '../../reference/extract.mjs';
import { anchorExpression } from './anchors.mjs';

const chrome = process.env.CHROME ?? '';
const css = new URL('../../fonts/fonts.css', import.meta.url);
const html = `<!doctype html><html><meta charset="utf-8"><link rel="stylesheet" href="${css}">
<style>p{font:20px/36px var(--fl-font-latin);width:24px;margin:0}
[lang=ar]{font-family:var(--fl-font-arabic)}[lang=hi]{font-family:var(--fl-font-devanagari)}
[lang=bn]{font-family:var(--fl-font-bengali)}p:last-child{width:200px}</style>
<body><p>a\u0301 m\u0308</p><p dir="rtl" lang="ar">ش\u0651\u064e ق\u0651\u0650</p><p lang="hi">क्ष त्र</p><p lang="bn">ক্ষ ন্দ</p><p>o\u031b\u0301<span>o\u031b\u0301</span>o\u031b\u0301</p></body></html>`;

// 分别记录实际 Range 边界和纵坐标。纵坐标只用于确认发生了换行。
const setup = `(async () => {
  await document.fonts.ready;
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  const nodes = [];
  while (walker.nextNode()) nodes.push(walker.currentNode);
  const starts = [[0,3], [0,4], [0,4], [0,4], [0], [0], [0]];
  const hits = [], nodeStartOffsets = new Map();
  nodes.forEach((node, i) => {
    nodeStartOffsets.set(node, hits.length);
    starts[i].forEach((_, remaining) => hits.push({node, remaining}));
  });
  window.__flCalls = [];
  window.fushiReader = {
    buildNodeOffsets() {}, nodeStartOffsets, _textIndex: () => ({total: hits.length}),
    textNodeAtCharOffset: i => hits[i] ?? null, charOffsetInRange: i => i >= 0 && i < hits.length,
  };
  window.fushiStudyUnits = {unitStartOffset: (s, i) => starts[nodes.findIndex(n => n.data === s)][i]};
  const rects = Range.prototype.getClientRects;
  const ranges = [];
  Range.prototype.getClientRects = function() {
    const rs = rects.call(this);
    ranges.push([nodes.indexOf(this.startContainer), this.startOffset, this.endOffset, rs[0]?.y]);
    return rs;
  };
  const live = await ${anchorExpression(Array.from({ length: 11 }, (_, i) => i), false, true)};
  return JSON.stringify({live, ranges});
})()`;

test('换行后附标与连字仍完整，内联节点的 UTF-16 起点独立', { skip: !chrome && '需要 CHROME' }, async t => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-reader-unicode-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const file = join(dir, 'chapter.html');
  writeFileSync(file, html);
  const { proc, transport, profile } = await launch(chrome, 15000);
  let cdp;
  t.after(async () => {
    if (proc.exitCode === null && proc.signalCode === null) {
      const ended = once(proc, 'exit');
      // Windows 上直接杀主进程会让渲染进程继续占用临时配置目录。
      const timer = setTimeout(() => proc.kill(), 5000);
      try {
        if (cdp) await cdp.send('Browser.close', {}, undefined, 2000).catch(() => transport.close());
        else proc.kill();
        await ended;
      } finally {
        clearTimeout(timer);
      }
    }
    rmSync(profile, { recursive: true, force: true, maxRetries: 5 });
  });
  cdp = await Cdp.connect(transport, 15000);
  const targetId = await createPageTarget(cdp);
  const { sessionId } = await cdp.send('Target.attachToTarget', { targetId, flatten: true });
  for (const domain of ['Page', 'DOM', 'CSS', 'Network']) await cdp.send(domain + '.enable', {}, sessionId);
  await cdp.send('Network.emulateNetworkConditions', {
    offline: true, latency: 0, downloadThroughput: 0, uploadThroughput: 0,
  }, sessionId);
  await navigateAndWaitLoad(cdp, sessionId, pathToFileURL(file).href);
  const { live, ranges } = JSON.parse(await evaluateString(cdp, sessionId, setup, { awaitPromise: true }));
  assert.deepEqual(await unlockedFonts(cdp, sessionId), []);
  assert.ok(live.points.every(p => p?.drawn));
  assert.notEqual(ranges[0][3], ranges[1][3]);
  assert.deepEqual(ranges.map(r => r.slice(0, 3)), [
    [0,0,2], [0,3,5], [1,0,3], [1,4,7], [2,0,3], [2,4,7], [3,0,3], [3,4,7],
    [4,0,3], [5,0,3], [6,0,3],
  ]);
  assert.deepEqual(live.points.slice(-3).map(p => [p.path, p.node, p.offset]), [
    ['1/4', 0, 0], ['1/4/0', 0, 0], ['1/4', 2, 0],
  ]);
});
