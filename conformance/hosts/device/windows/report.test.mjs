import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { test } from 'node:test';
import { exerciseHistory } from '../history_checks.mjs';
import { makeManifest } from './scenarios.mjs';
import { checkWindowsRun, compareWindowsRuns } from './report.mjs';

const { cases, font } = makeManifest();
const book = cases.find(c => c.item === 'reader');
const popup = cases.find(c => c.item === 'popup' && c.mode === 'horizontal-tb');

/** @param {string} s @returns {string} */
const digest = s => createHash('sha256').update(s).digest('hex');

/** @param {string} stage @param {number} value @param {boolean} overlay @returns {string} */
function state(stage, value, overlay) {
  if (stage === 'scroll') return 'scroll' + value;
  if (stage === 'turn' && value) return 'page' + value;
  if (stage === 'reflow' && value === 20) return 'large';
  if (stage === 'action' && (value || overlay)) return 'action' + value;
  return 'first';
}

/** 只构造内存记录，验证统计和拒绝条件。 @param {any} config @param {string} backend @param {number} [round] @returns {any[]} */
function sample(config, backend, round = 1) {
  const { item, mode, theme, width, height, dpr, units } = config;
  const html = digest(config.html);
  const reader = item === 'reader';
  const overlay = item === 'lyrics' || item === 'manga';
  const interactive = item === 'popup' || item === 'srs';
  return config.steps.map(({ stage, index, value }, i) => {
    const check = { paper: 700000, ink: 20000, rgba: digest(backend + state(stage, value, overlay)) };
    const row = { backend, mode, theme, width, height, dpr, units, font, html, stage, index, value,
      check, ...(reader ? {} : { item }) };
    if (backend === 'webview2') {
      // 三个进程各自最高点错开，同时采样的最高和为 120。
      const scrolling = stage === 'scroll';
      return { ...row, us: scrolling ? 90 : 120, phases: { ready: scrolling ? 85 : 70 },
        webRuntime: '160.0.1234.56', browserPid: 100 + round, contentPid: 200 + round,
        host: { current: i ? 10 : 50, peak: 55 }, browser: { current: i ? 10 : 60, peak: 80 },
        content: { current: i ? 70 : 10, peak: 90 } };
    }
    const action = stage === 'action';
    return { ...row, us: 100, host: { current: 30 + round, peak: 60 }, phases: {
      transport: 10 + round, decoded: 30, paint: 55, ready: 80, backgroundBytes: 0,
      requests: action && interactive ? 2 : 1, bytes: action && overlay ? 0 : 100,
      ...(reader ? {} : { previewResponses: 0, previewTransportUs: 0 }),
    } };
  });
}

test('六类内容、三种主题与两种方向逐轮对照，图像就绪和 RGBA 读回分别计分', () => {
  assert.equal(cases.length, 36);
  const inputs = new Set();
  for (const config of cases) {
    const runs = backend => [sample(config, backend), sample(config, backend, 2)];
    const group = compareWindowsRuns(runs('flutter'), runs('webview2'), config);
    const reader = config.item === 'reader';
    inputs.add(group.input);
    assert.equal(group.input, digest(config.html));
    assert.equal(group.item, config.item);
    assert.equal(group.frames, reader ? 488 : 484);
    assert.equal(group.webRuntime, '160.0.1234.56');
    assert.equal(group.memoryBasis, 'working-set');
    assert.deepEqual(group.webview2.metrics.scroll.rgbaUs, { n: 60, p50: 90, p95: 90, max: 90 });
    assert.deepEqual(group.flutter.metrics.cold.readyUs, { n: 2, p50: 80, p95: 80, max: 80 });
    assert.deepEqual(group.slower, ['scroll.p50', 'scroll.p95']);
    assert.ok(group.slowerReady.includes('cold.p95'));
    assert.ok(!group.slowerReady.includes('scroll.p95'));
    assert.deepEqual(JSON.parse(JSON.stringify(group)), group);
    for (const secret of ['html', 'script', 'contentPid', 'browserPid', 'webkit', 'rgba']) {
      assert.ok(!JSON.stringify(group).includes('"' + secret + '"'));
    }
    if (reader) {
      assert.equal(group.webview2.metrics.forward.rgbaUs.n, 4);
      assert.equal(group.webview2.metrics.return.rgbaUs.n, 56);
      assert.equal(group.flutter.metrics.paginate.rgbaUs.n, 2);
    }
  }
  assert.equal(inputs.size, cases.length);
});

test('只合计同一采样点的工作集，分开报告独立峰值，按每轮峰值取最近秩', () => {
  const a = [sample(book, 'flutter'), sample(book, 'flutter', 2)];
  a[1].at(-1).host = { current: 180, peak: 200 };
  const b = [sample(book, 'webview2'), sample(book, 'webview2', 2)];
  b[1][0].browser.current = 70;
  const result = compareWindowsRuns(a, b, book);
  const peaks = result.webview2.footprints;
  assert.equal(peaks.hostBytes.max, 55);
  assert.equal(peaks.browserBytes.max, 80);
  assert.equal(peaks.contentBytes.max, 90);
  assert.deepEqual(peaks.sampledBytes, { n: 2, p50: 120, p95: 130, max: 130 });
  assert.equal(result.flutter.footprints.hostBytes.max, 200);
  assert.equal(result.flutter.footprints.sampledBytes.max, 180);
  assert.ok(result.slower.includes('sampledBytes.max'));
});

test('绑定生成器的网页、脚本、颜色和计划，双端一致的错误正文也不能通过', () => {
  const rows = sample(book, 'flutter');
  for (const change of [
    c => c.item = 'popup', c => c.theme = 'dark', c => c.mode = 'vertical-rl', c => c.html += 'x',
    c => c.script = 'async (_, v) => v', c => c.paper[2]--, c => c.ink[0]++,
    c => c.steps[1].op = 'action', c => c.steps.pop(), c => c.width = 441, c => c.count = 29,
  ]) {
    const bad = structuredClone(book);
    change(bad);
    assert.throws(() => checkWindowsRun(rows, bad, 'flutter'), /固定清单/);
  }
  const web = sample(book, 'webview2');
  for (const r of [...rows, ...web]) r.html = digest('其他正文');
  assert.throws(() => compareWindowsRuns([rows], [web], book), /正文/);
  assert.throws(() => checkWindowsRun(web, book, 'webkit'), /后端/);
});

/**
 * @param {any} config @param {'flutter'|'webview2'} backend
 * @param {Array<(rows:any[])=>unknown>} mutations @returns {void}
 */
function rejectEach(config, backend, mutations) {
  const good = sample(config, backend);
  for (const change of mutations) {
    const rows = structuredClone(good);
    change(rows);
    assert.throws(() => checkWindowsRun(rows, config, backend), String(change));
  }
}

test('单帧身份、操作、像素和计时不能缺失、错位、混入另一平台或跨类替用', () => {
  for (const backend of ['flutter', 'webview2']) {
    rejectEach(book, backend, [
      a => a.pop(), a => a[3] = a[4], a => a[1].font = digest('旧字体'), a => a[3].item = 'reader',
      a => a[5].value = 1, a => a[1].mode = 'vertical-rl', a => a[1].backend = 'webkit',
      a => a[3].dpr = 1, a => a[0].width = 441, a => a[2].units = 60, a => a[1].host.current = 0,
      a => a[0].host.peak = 900, a => a[1].check.paper = 500, a => a[1].check.ink = 200,
      a => a[1].check.ink++, a => a[1].check.rgba = [a[1].check.rgba], a => a[2].us = 1,
      a => a[3].phases.ready = 0, a => a[4].us += 0.5, a => a[2].check.private = 'x',
      a => a[62].check = a[61].check, a => a[63].check = a[61].check, a => a.at(-1).check.rgba = digest('漂移'),
    ]);
    rejectEach(popup, backend, [a => delete a[0].item, a => a[1].item = 'tools', a => a[0].units = 1488]);
  }
});

test('WebView2 逐帧检查版本和三个进程，渲染进程只能在重载点更换', () => {
  rejectEach(book, 'webview2', [
    a => delete a[0].browser, a => a[1].browserPid = a[1].contentPid, a => a[3].contentPid = 0,
    a => a[0].browserPid++, a => a[0].contentPid = 2 ** 32, a => a[50].contentPid++,
    a => a[1].browser.current = 81, a => a[0].content.peak = 400, a => a[1].browser.peak = 15,
    a => a[0].webRuntime = '161.0.0.0', a => a.forEach(r => r.webRuntime = '160'),
    a => a[1].phases.bytes = 0, a => a[0].content = { current: Number.MAX_SAFE_INTEGER, peak: Number.MAX_SAFE_INTEGER },
  ]);
  const web = sample(book, 'webview2');
  web[0].contentPid = 555;
  web[0].content.peak = 800;
  assert.doesNotThrow(() => checkWindowsRun(web, book, 'webview2'));
  rejectEach(book, 'flutter', [a => a[1].browserPid = 5, a => a[1].contentPid = 7, a => a[3].webRuntime = '160.0.0.0']);
});

test('跨轮复测要求完整独立样本、运行时和回读像素可复现', () => {
  const a = [sample(book, 'flutter'), sample(book, 'flutter', 2)];
  const b = [sample(book, 'webview2'), sample(book, 'webview2', 2)];
  assert.throws(() => compareWindowsRuns([], [], book), /轮数/);
  assert.throws(() => compareWindowsRuns(a, [b[0]], book), /轮数/);
  assert.throws(() => compareWindowsRuns([a[0], structuredClone(a[0])], b, book), /重复/);
  for (const rows of [a[1], b[1]]) {
    const before = rows[61].check.rgba;
    rows[61].check.rgba = digest('其他帧');
    assert.throws(() => compareWindowsRuns(a, b, book), /跨轮像素/);
    rows[61].check.rgba = before;
  }
  for (const row of b[1]) row.webRuntime = '161.0.12.34';
  assert.throws(() => compareWindowsRuns(a, b, book), /跨轮.*版本/);
});

test('原生端的图片交付历史、内容核验、预取回执和耗时不能互相代替', () => {
  for (const config of [book, popup]) {
    exerciseHistory(sample(config, 'flutter'), rows => checkWindowsRun(rows, config, 'flutter'));
  }
  rejectEach(popup, 'flutter', [
    a => a[1].phases.bytes = 0, a => a[31].phases.requests = 1, a => a[32].phases.paint = 0,
    a => a[0].phases.transport = 40, a => a[1].phases.decoded = 56, a => delete a[0].phases.previewResponses,
    a => a[61].phases.previewTransportUs = 1, a => a[61].phases.backgroundBytes++, a => a[61].phases.previewX = 1,
  ]);
  rejectEach(cases.find(c => c.item === 'lyrics'), 'flutter', [a => a[31].phases.bytes = 10]);
  const rows = sample(popup, 'flutter');
  Object.assign(rows[61].phases, { requests: 2, previewX: 0, previewY: 224 });
  for (const row of rows.slice(62)) {
    Object.assign(row.phases, { previewResponses: 1, previewTransportUs: 7, backgroundBytes: 90 });
  }
  const stats = compareWindowsRuns([rows], [sample(popup, 'webview2')], popup).flutter;
  assert.equal(stats.previewTransportUs, 7);
  assert.equal(stats.backgroundBytes, 90);
  assert.equal(stats.metrics.scroll.transfer.backgroundRequests, 1);
  assert.equal(stats.metrics.scroll.transfer.verificationRequests, 0);
  assert.equal(stats.metrics.action.transfer.verificationRequests, 30);
});

test('阅读器预取允许跨帧返回，一次请求不能解释两次分开的后台增量', () => {
  const rows = sample(book, 'flutter');
  const pos = rows.findIndex(row => row.stage === 'paginate');
  rows[pos].phases.requests = 2;
  for (const row of rows.slice(pos + 1)) row.phases.backgroundBytes = 110;
  assert.doesNotThrow(() => checkWindowsRun(rows, book, 'flutter'));
  rows[pos].phases.backgroundBytes = 60;
  assert.throws(() => checkWindowsRun(rows, book, 'flutter'), /没有对应的预取请求/);
  rows[pos].phases.backgroundBytes = 0;
  rows[pos + 1].phases.requests = 2;
  for (const row of rows.slice(pos + 2)) row.phases.backgroundBytes += 100;
  assert.doesNotThrow(() => checkWindowsRun(rows, book, 'flutter'));
  rows[pos].phases.requests = 1;
  assert.throws(() => checkWindowsRun(rows, book, 'flutter'), /没有对应的预取请求/);
});

test('单项为安全整数也不得让跨帧、跨轮传输总量丢失精度', () => {
  const a = [sample(popup, 'flutter'), sample(popup, 'flutter', 2)];
  const b = [sample(popup, 'webview2'), sample(popup, 'webview2', 2)];
  a[0][1].phases.bytes = Number.MAX_SAFE_INTEGER;
  assert.throws(() => compareWindowsRuns(a, b, popup), /传输字节统计越界/);
  a[0][1].phases.bytes = 100;
  for (const rows of a) {
    Object.assign(rows[61].phases, { requests: 2, previewX: 0, previewY: 224 });
    for (const row of rows.slice(62)) {
      Object.assign(row.phases, { previewResponses: 1, previewTransportUs: Number.MAX_SAFE_INTEGER, backgroundBytes: 80 });
    }
  }
  assert.throws(() => compareWindowsRuns(a, b, popup), /预取耗时统计越界/);
});
