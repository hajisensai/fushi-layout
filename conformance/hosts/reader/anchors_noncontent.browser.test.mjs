// 原创章节在工具栏和正文复用同一首码点。用阅读器接口替身分别返回正确和错误的 DOM 节点。
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { once } from 'node:events';
import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { pathToFileURL } from 'node:url';
import { Cdp, createPageTarget, evaluateString, launch, navigateAndWaitLoad, unlockedFonts } from '../../reference/extract.mjs';
import { anchorExpression, compareStudy } from './anchors.mjs';

const { CHROME, FL_ENGINE, FL_VIEW_HOST } = process.env;
const skip = CHROME && FL_ENGINE && FL_VIEW_HOST ? false : '需设置 CHROME、FL_ENGINE 和 FL_VIEW_HOST';
const view = { width: 360, height: 72, font_size: 16, dpr: 1, theme: 'light', writing_mode: 'horizontal-tb' };

/** @param {string} html @param {number} total @param {string} dir @param {string} middle */
function nativePoints(html, total, dir, middle) {
  const version = { document: 1, revision: 0 };
  const chapter = 'test/1';
  const requests = [
    { op: 'load_chapter', html, units: total, chapter, view },
    { op: 'chapter_points', version, offsets: [0, 1] },
    { op: 'hit', version, x: 8, y: 65 },
    { op: 'restore_anchor', version, anchor: { chapter, unit: total - 1, cp: 65 } },
  ];
  const input = requests.map(request => JSON.stringify({ protocol: 1, request }) + '\n').join('');
  const [page, points, hit, restored] = execFileSync(FL_VIEW_HOST, [dir], { input, encoding: 'utf8' })
    .trim().split('\n').map(line => JSON.parse(line));
  assert.equal(page.units, total);
  assert.equal(points.points[1].path, total === 2 ? '1/2' : middle);
  assert.equal(hit.path, middle);
  assert.equal(hit.anchor?.unit, total === 2 ? undefined : 1);
  assert.equal(restored.point.path, '1/2');
  assert.equal(restored.point.unit, total - 1);
  assert.ok(restored.scroll[1] > 0);
}

/** @param {number[]} order */
function expression(order) {
  return `(async () => {
    await document.fonts.ready;
    const nodes = [...document.body.children].map(el => (el.firstElementChild ?? el).firstChild);
    const hits = ${JSON.stringify(order)}.map(i => nodes[i]);
    window.__flCalls = [];
    window.fushiReader = {
      buildNodeOffsets() {}, _textIndex: () => ({total: hits.length}),
      nodeStartOffsets: new Map(hits.map((node, i) => [node, i])),
      textNodeAtCharOffset: i => hits[i] ? {node: hits[i], remaining: 0} : null,
      charOffsetInRange: i => i >= 0 && i < hits.length,
      restoreToCharOffset: i => hits[i].parentElement.scrollIntoView(),
    };
    window.fushiStudyUnits = {unitStartOffset: () => 0};
    return JSON.stringify(await ${anchorExpression(order.map((_, i) => i))});
  })()`;
}

test('可绘制的工具栏与正文同字时，锚点仍须与原生章节索引一致', { skip }, async t => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-noncontent-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  copyFileSync(new URL('../../../crates/fl_engine/tests/corpus/assets/ahem.woff', import.meta.url), join(dir, 'ahem.woff'));
  const { proc, transport, profile } = await launch(CHROME, 15000);
  let cdp;
  t.after(async () => {
    if (proc.exitCode === null && proc.signalCode === null) {
      const ended = once(proc, 'exit');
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
  await cdp.send('Emulation.setDeviceMetricsOverride', {
    width: view.width, height: view.height, deviceScaleFactor: 1, mobile: false,
  }, sessionId);

  for (const [name, element, total, middle] of [
    ['标记祖先', '<aside data-fushi-chrome><span>A</span></aside>', 2, '1/1/0'],
    ['标记按存在性判断', '<aside data-fushi-chrome="false">A</aside>', 2, '1/1'],
    ['可见备选项', '<datalist><span>A</span></datalist>', 2, '1/1/0'],
    ['可见框架后备内容', '<noframes>A</noframes>', 2, '1/1'],
    ['相似属性仍是正文', '<aside data-fushi-chromed><span>A</span></aside>', 3, '1/1/0'],
  ]) await t.test(name, async () => {
    const file = join(dir, 'chapter.html');
    const dump = join(dir, 'tree.json');
    const html = `<!doctype html><html data-fl-flow="neutral"><meta charset="utf-8">
<style>@font-face{font-family:A;src:url(ahem.woff)}body{font:20px/28px A;margin:0}
body>*{margin:0;display:block;height:56px}p:last-child{margin-top:80px}</style>
<body><p>A</p>${element}<p>A</p></body></html>`;
    writeFileSync(file, html);
    nativePoints(html, total, dir, middle);
    execFileSync(FL_ENGINE, [file, '--out', dump, '--resource-root', dir, '--glyph-metrics', 'exact',
      '--viewport', '360x72', '--dpr', '1', '--matrix-injection', 'none']);
    const { root } = JSON.parse(readFileSync(dump, 'utf8'));
    await navigateAndWaitLoad(cdp, sessionId, pathToFileURL(file).href);
    const order = total === 2 ? [0, 2] : [0, 1, 2];
    const study = { total, anchors: order.map((_, i) => [i, 65]) };
    const live = JSON.parse(await evaluateString(cdp, sessionId, expression(order), { awaitPromise: true }));
    assert.deepEqual(await unlockedFonts(cdp, sessionId), []);
    assert.equal(compareStudy(study, live, root).pass, true);
    if (total === 2) {
      const wrong = JSON.parse(await evaluateString(cdp, sessionId, expression([0, 1]), { awaitPromise: true }));
      assert.equal(compareStudy(study, wrong, root).pass, false);
      assert.equal(wrong.points[1], null);
    }
  });
});
