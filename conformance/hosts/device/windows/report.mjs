// Windows 同机离屏诊断。只消费内存中的原始记录，不执行清单脚本，不代替移动真机验收。
import { createHash } from 'node:crypto';
import { isDeepStrictEqual } from 'node:util';
import { count, fail, positive, summary } from '../harness.mjs';
import { checkRun as checkBook } from '../../reader/device.mjs';
import { checkRun as checkSurface } from '../../corpus/device.mjs';
import { makeManifest } from './scenarios.mjs';

/** @typedef {'flutter'|'webview2'} Backend */
/** @typedef {{theme:string, mode:string, width:number, height:number, dpr:number, units:number, html:string}} Input */
/** @typedef {Input & {item:string, count:number, script:string, paper:number[], ink:number[],
 *   steps:Array<{stage:string,index:number,op:string,value:number}>}} Config */
/** @typedef {{current:number, peak:number}} Memory */
/** @typedef {Input & {backend:Backend, item?:string, font:string, stage:string, index:number, value:number,
 *   us:number, phases:Record<string,number>,
 *   check:{rgba:string, ink:number, paper:number}, host:Memory, content?:Memory, browser?:Memory,
 *   contentPid?:number, browserPid?:number, webRuntime?:string}} Row */

const manifest = makeManifest();
const common = ['backend', 'theme', 'mode', 'width', 'height', 'dpr', 'html', 'font',
  'stage', 'index', 'value', 'units', 'us', 'host', 'phases', 'check'];
const webFields = ['contentPid', 'content', 'browserPid', 'browser', 'webRuntime'];
const memoryFields = ['current', 'peak'];
const flutterFields = ['transport', 'decoded', 'paint', 'ready', 'bytes', 'requests', 'backgroundBytes'];
const views = ['viewDocument', 'viewRevision', 'sourceView', 'offeredDocument', 'offeredLatest', 'offeredEarlier'];
const readerStages = ['cold', 'warm', 'reflow', 'scroll', 'paginate', 'turn', 'forward', 'return'];
const surfaceStages = ['cold', 'warm', 'action', 'scroll', 'turn'];

/** @param {Config} config @returns {string} */
function inputDigest(config) {
  const expected = manifest.cases.find(c => c.item === config?.item && c.mode === config.mode && c.theme === config.theme);
  if (!expected || !isDeepStrictEqual(expected, config)) fail('场景正文、脚本、视口或操作与固定清单不符');
  return createHash('sha256').update(config.html, 'utf8').digest('hex');
}

/** @param {object} record @param {string[]} fields @returns {boolean} */
function exactFields(record, fields) {
  return record !== null && typeof record === 'object' && !Array.isArray(record) &&
    Object.keys(record).length === fields.length && fields.every(key => Object.hasOwn(record, key));
}

/** @param {boolean} reader @param {Backend} backend @returns {(row:Row)=>void} */
function rowSchema(reader, backend) {
  const fields = [...common];
  if (!reader) fields.push('item');
  if (backend === 'webview2') fields.push(...webFields);
  // Windows 普通文档从首版开始就有预取回执，不能把丢字段的样本当作旧版数据。
  const required = reader ? flutterFields : [...flutterFields, 'previewResponses', 'previewTransportUs'];
  const allowed = new Set([...required, ...views, ...(reader ? [] : ['previewX', 'previewY'])]);
  return row => {
    if (!exactFields(row, fields) || !exactFields(row.host, memoryFields) ||
        !exactFields(row.check, ['rgba', 'ink', 'paper'])) fail('采样字段与内容类型或平台不符');
    const p = row.phases;
    if (backend === 'webview2') {
      if (!exactFields(p, ['ready']) || !exactFields(row.browser, memoryFields) ||
          !exactFields(row.content, memoryFields)) fail('WebView2 分段计时或进程字段不符');
    } else if (!p || !required.every(key => Object.hasOwn(p, key)) ||
        Object.keys(p).some(key => !allowed.has(key) || !Number.isSafeInteger(p[key]))) {
      fail('Flutter 传输记录缺失或含无效字段');
    }
  };
}

/**
 * 同一进程的生存期峰值只能递增。重载时浏览器可切换渲染进程，历史按实际 PID 分开追踪。
 * @param {Row[]} rows @returns {void}
 */
function checkWorkingSets(rows) {
  const peaks = new Map();
  /** @param {string | number} id @param {Memory} measurement @returns {void} */
  function record(id, measurement) {
    if (measurement.peak < (peaks.get(id) ?? 0)) fail('进程历史峰值倒退');
    peaks.set(id, measurement.peak);
  }
  const first = rows[0];
  let renderer = first.contentPid;
  for (const row of rows) {
    record('host', row.host);
    if (row.backend !== 'webview2') continue;
    if (typeof row.webRuntime !== 'string' || !/^[1-9]\d{0,9}(?:\.\d{1,10}){3}$/.test(row.webRuntime) ||
        row.webRuntime !== first.webRuntime || row.browserPid !== first.browserPid ||
        row.contentPid > 0xffffffff || row.browserPid > 0xffffffff) fail('WebView2 运行时或进程身份不符');
    if (row.contentPid !== renderer && row.stage !== 'warm') fail('非重载操作切换了内容进程');
    renderer = row.contentPid;
    record('browser', row.browser);
    record(renderer, row.content);
    if (!positive(row.host.current + row.browser.current + row.content.current)) fail('工作集采样和越界');
  }
}

/**
 * 共享守卫已核对状态复现和相邻画面的变化。再拒绝用几幅循环画面冒充不同的滚动位置。
 * @param {Row[]} rows @returns {void}
 */
function checkPixels(rows) {
  const counts = new Map();
  const positions = new Map();
  for (const { check, stage, value } of rows) {
    const prior = counts.get(check.rgba);
    if (prior && (prior.ink !== check.ink || prior.paper !== check.paper)) fail('同一像素摘要的纸色或墨色计数不同');
    counts.set(check.rgba, check);
    if (stage !== 'scroll' && stage !== 'turn') continue;
    const key = stage + '-' + check.rgba;
    if (positions.has(key) && positions.get(key) !== value) fail('不同滚动位置或页码复用了同一画面');
    positions.set(key, value);
  }
}

/**
 * 阅读器的补片与相邻页预取共用串行会话。上一步的后台回复最迟在本步前台请求完成前返回。
 * 一次读数可能包含上一步和本步的两份回复，只有无法对应任何在途请求的增量才报错。
 * @param {Row[]} rows @returns {void}
 */
function checkBookBackground(rows) {
  let pending = false;
  let total = 0;
  for (const { phases } of rows) {
    const sent = phases.requests === 2;
    const received = phases.backgroundBytes > total;
    if (received && !sent && !pending) fail('阅读器后台字节增加但没有对应的预取请求');
    pending = sent && (pending || !received);
    total = phases.backgroundBytes;
  }
}

/**
 * 校验一个新进程的完整采样。两端均沿用对应内容的逐帧、操作和状态约束。
 * @param {Row[]} rows @param {Config} config @param {Backend} backend @returns {void}
 */
export function checkWindowsRun(rows, config, backend) {
  if (backend !== 'flutter' && backend !== 'webview2') fail('未知 Windows 采样后端');
  const input = inputDigest(config);
  if (!Array.isArray(rows) || rows.length !== config.steps.length) fail('Windows 采样不完整');
  const reader = config.item === 'reader';
  const validate = rowSchema(reader, backend);
  for (const row of rows) {
    validate(row);
    if (row.html !== input || row.font !== manifest.font) fail('正文或字体不属于当前场景');
  }
  const check = reader ? checkBook : checkSurface;
  check(rows, { backend, item: config.item, mode: config.mode, theme: config.theme });
  if (reader && backend === 'flutter') checkBookBackground(rows);
  checkWorkingSets(rows);
  checkPixels(rows);
}

/** @param {Row[][]} runs @param {Config} config @param {Backend} backend @returns {void} */
function checkRepetitions(runs, config, backend) {
  const previous = [];
  for (const rows of runs) {
    checkWindowsRun(rows, config, backend);
    if (rows[0].webRuntime !== runs[0][0].webRuntime) fail('跨轮 WebView2 运行时版本不一致');
    if (rows.some((row, i) => !isDeepStrictEqual(row.check, runs[0][i].check))) fail('同一端跨轮像素不稳定');
    // 同状态的像素必须相同，但完整计时、进程和内存记录原样复制不能算另一轮。
    if (previous.some(other => isDeepStrictEqual(rows, other))) fail('重复计入同一轮采样');
    previous.push(rows);
  }
}

/** @param {Row[][]} runs @param {string[]} stages @param {boolean} reader @returns {ReturnType<typeof summary>} */
function flutterSummary(runs, stages, reader) {
  const result = summary(runs, stages);
  if (!reader) {
    result.previewTransportUs = runs.reduce((sum, rows) => sum + rows.at(-1).phases.previewTransportUs, 0);
    if (!count(result.previewTransportUs)) fail('预取耗时统计越界');
    // 这两段额外发出的请求都是预取。翻面或展开时的内容核验仍单独计数。
    for (const stage of ['scroll', 'turn']) {
      const transfer = result.metrics[stage].transfer;
      transfer.backgroundRequests = transfer.verificationRequests;
      transfer.verificationRequests = 0;
    }
  }
  if (!count(result.backgroundBytes) || stages.some(stage => !count(result.metrics[stage].transfer.foregroundBytes))) {
    fail('传输字节统计越界');
  }
  return result;
}

/**
 * 图像就绪与含读回的耗时分别对照，保留两个方向相反的情况。
 * @param {ReturnType<typeof summary>} flutter @param {ReturnType<typeof summary>} web
 * @param {'readyUs'|'rgbaUs'} clock @returns {string[]}
 */
function slowerStages(flutter, web, clock) {
  const slower = [];
  for (const [stage, values] of Object.entries(flutter.metrics)) {
    for (const q of ['p50', 'p95']) {
      if (values[clock][q] > web.metrics[stage][clock][q]) slower.push(stage + '.' + q);
    }
  }
  return slower;
}

/**
 * 同一台 Windows 机器的一组交替采样。跨端只核对输入，不要求两端排版和像素相同。
 * 工作集按每次读回附近的宿主、浏览器、渲染器当前值相加，再按轮取峰值。
 * 各进程独立历史峰值另列，绝不相加。共享页可能重复计数，未计入独立 GPU 等进程。
 * @param {Row[][]} flutterRuns @param {Row[][]} webRuns @param {Config} config
 * @returns {Record<string, unknown>}
 */
export function compareWindowsRuns(flutterRuns, webRuns, config) {
  if (!Array.isArray(flutterRuns) || !Array.isArray(webRuns) || !flutterRuns.length ||
      flutterRuns.length !== webRuns.length) fail('两端轮数不同或没有样本');
  checkRepetitions(flutterRuns, config, 'flutter');
  checkRepetitions(webRuns, config, 'webview2');
  const { item, theme, mode } = config;
  const reader = item === 'reader';
  const stages = reader ? readerStages : surfaceStages;
  const flutter = flutterSummary(flutterRuns, stages, reader);
  const webview2 = summary(webRuns, stages);
  const slower = slowerStages(flutter, webview2, 'rgbaUs');
  if (flutter.footprints.sampledBytes.max > webview2.footprints.sampledBytes.max) slower.push('sampledBytes.max');
  return {
    item, theme, mode, input: flutterRuns[0][0].html, font: manifest.font,
    rounds: flutterRuns.length, frames: 2 * flutterRuns.length * config.steps.length,
    webRuntime: webRuns[0][0].webRuntime, memoryBasis: 'working-set',
    flutter, webview2, slower, slowerReady: slowerStages(flutter, webview2, 'readyUs'),
  };
}
