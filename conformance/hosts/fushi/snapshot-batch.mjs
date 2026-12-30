// 把输入、原页、定格 HTML 和运行时状态绑定到同一轮快照。摘要仅在本机复核，不能写入脱敏报告。
import { createHash } from 'node:crypto';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

/** @typedef {{id: string, hostKey: string, format: string}} HostJob */
export const SNAPSHOT_FILE = 'snapshot-batch.local.json';
export const ENGINE_FILE = 'engine-provenance.local.json';

/** @param {string | Uint8Array} bytes @returns {string} */
export const digest = (bytes) => createHash('sha256').update(bytes).digest('hex');
/** @param {string} work @param {...string} path @returns {string} */
const hashFile = (work, ...path) => digest(readFileSync(join(work, ...path)));
/** @param {HostJob} job */
const key = (job) => job.hostKey + '/' + job.id;

/** @param {{host: string, articleWritingMode?: string}} result @returns {boolean} */
export function measuredDirection({ host, articleWritingMode }) {
  if (host === 'popup') return true;
  if (host === 'article-h') return articleWritingMode === 'horizontal-tb';
  return host === 'article-v' && (articleWritingMode === 'vertical-rl' || articleWritingMode === 'vertical-lr');
}

/**
 * 重录前先让下游结果失效。中间失败、被打断或只写完部分页面时，单独执行的下一步也不会沿用旧结论。
 * @param {string} work
 * @param {'snapshot' | 'engine'} step
 */
export function invalidate(work, step) {
  writeFileSync(join(work, ENGINE_FILE), '{"complete":false}');
  if (step === 'snapshot') writeFileSync(join(work, SNAPSHOT_FILE), '{"complete":false}');
}

/**
 * 只用从导出清单核实过的匿名编号拼路径，不信任落盘证据提供的文件名。
 * @param {string} work
 * @param {HostJob[]} jobs
 */
export function snapshotInputs(work, jobs) {
  const common = [hashFile(work, 'export', 'dictionaries.local.json'), hashFile(work, 'export', 'styles.json')];
  if (existsSync(join(work, 'provenance.local.json'))) common.push(hashFile(work, 'provenance.local.json'));
  const templates = new Map();
  const entries = new Map();
  return Object.fromEntries(jobs.map((job) => {
    const host = job.hostKey === 'popup' ? 'popup-host.html' : 'article-host.html';
    if (!templates.has(host)) templates.set(host, hashFile(work, 'host', host));
    if (!entries.has(job.id)) entries.set(job.id, hashFile(work, 'export', 'cases', job.id + '.json'));
    return [key(job), digest(JSON.stringify([...common, key(job), job.format, templates.get(host), entries.get(job.id)]))];
  }));
}

/** @param {string} work @param {HostJob} job */
function outputDigest(work, job) {
  const { hostKey, id } = job;
  return digest([
    hashFile(work, 'snapshots', hostKey, id + '.html'),
    hashFile(work, 'live', hostKey, id + '.json'),
    hashFile(work, 'features', hostKey, id + '.json'),
  ].join(''));
}

/**
 * @param {string} work
 * @param {HostJob[]} jobs
 * @param {Record<string, string>} inputs
 * @param {boolean} offline
 */
export function completeSnapshots(work, jobs, inputs, offline) {
  const current = snapshotInputs(work, jobs);
  if (jobs.some((job) => inputs[key(job)] !== current[key(job)])) throw new Error('导出或宿主在生成快照期间发生变化');
  const outputs = Object.fromEntries(jobs.map((job) => [key(job), outputDigest(work, job)]));
  writeFileSync(join(work, SNAPSHOT_FILE), JSON.stringify({ complete: true, offline, inputs, outputs }));
}

/**
 * 支持从完整快照中指定子集调试，但不得从部分重录中借用上轮文件补齐整批。
 * @param {string} work
 * @param {HostJob[]} jobs
 * @param {boolean} offline
 * @param {boolean} [pixels]
 * @returns {string}
 */
export function verifySnapshots(work, jobs, offline, pixels = false) {
  const file = join(work, SNAPSHOT_FILE);
  if (!existsSync(file)) throw new Error('缺少本轮快照凭据，请重跑 snapshot');
  const source = readFileSync(file, 'utf8');
  const batch = JSON.parse(source);
  if (batch?.complete !== true || batch.offline !== offline) throw new Error('快照未完成或离线模式不符，请重跑 snapshot');
  const current = snapshotInputs(work, jobs);
  for (const job of jobs) {
    const id = key(job);
    if (batch.inputs?.[id] !== current[id] || batch.outputs?.[id] !== outputDigest(work, job)) {
      throw new Error('快照、原页、运行时状态与当前输入不匹配，请重跑 snapshot');
    }
    if (pixels) {
      const { stable } = JSON.parse(readFileSync(join(work, 'features', job.hostKey, job.id + '.json'), 'utf8'));
      if (stable.editedInput || stable.formStateLost || stable.frameStateLost) continue;
      if (!stable.liveImage?.browser || stable.liveImage.sha256 !== hashFile(work, 'live', job.hostKey, job.id + '.png')) {
        throw new Error('缺少匹配的活页截图，请重跑 snapshot --pixels');
      }
    }
  }
  return digest(source);
}

/** @typedef {import('./engine.mjs').CaseResult} CaseResult */

/** @param {CaseResult} r */
function validateUnscored(r) {
  if (!r.referenceError || r.referenceError === 'missing' || r.fidelity !== null || r.pass !== null ||
      r.pixels || r.snapshotFailedPixels !== undefined) {
    throw new Error('缺少参考答案时不能计分');
  }
}

/** @param {CaseResult} r */
function validateFidelity(r) {
  const kinds = Object.entries(r.fidelityKinds ?? {});
  if (!['exact', 'table-rowgroup', 'mismatch'].includes(r.fidelity ?? '') ||
      (r.fidelity === 'exact') !== (kinds.length === 0) ||
      kinds.some(([, count]) => !Number.isSafeInteger(count) || Number(count) <= 0) ||
      (r.fidelity === 'table-rowgroup' && kinds.some(([kind]) => !['box_rect', 'fragment_rect', 'cluster_rect'].includes(kind)))) {
    throw new Error('宿主页保真结论与失真种类不符');
  }
}

/** @param {CaseResult} r */
function validateGeometry(r) {
  const rendered = r.engineExit === 0;
  if (r.referenceError || (r.engineExit !== null && !Number.isSafeInteger(r.engineExit)) ||
      typeof r.pass !== 'boolean' || !Number.isSafeInteger(r.mismatchCount) || r.mismatchCount < 0 ||
      !Array.isArray(r.mismatches) || r.mismatches.length !== Math.min(400, r.mismatchCount) ||
      Boolean(r.engineError) !== !rendered || (!rendered && r.mismatchCount !== 0) ||
      r.pass !== (rendered && r.mismatchCount === 0)) {
    throw new Error('宿主对照结果与 L1 差异不符');
  }
}

/** @param {CaseResult} r @param {boolean} pixels */
function validateLivePixels(r, pixels) {
  const live = r.snapshotFailedPixels;
  if (live === undefined) {
    if (r.fidelityKinds?.live_pixels || (pixels && r.fidelity !== 'mismatch')) {
      throw new Error('宿主 L2 缺少快照像素保真记录');
    }
    return;
  }
  if (!pixels || !Number.isSafeInteger(live) || live < 0 || (live > 0) !== (r.fidelity === 'mismatch') ||
      (live > 0) !== (r.fidelityKinds?.live_pixels === 1)) {
    throw new Error('宿主对照结果与快照像素保真不符');
  }
}

/** @param {CaseResult} r @param {boolean} pixels */
function validateEnginePixels(r, pixels) {
  const measured = r.pixels;
  const expected = pixels && r.fidelity === 'exact' && measuredDirection(r);
  if (Boolean(measured) !== expected ||
      (measured && (!['tiny-skia', 'windows-skia'].includes(measured.painter) ||
       (measured.failedPixels !== null && (!Number.isSafeInteger(measured.failedPixels) || measured.failedPixels < 0)) ||
       measured.pass !== (measured.failedPixels === 0) || (r.engineExit !== 0 && measured.failedPixels !== null)))) {
    throw new Error('宿主对照结果与 L2 记录不符');
  }
}

/**
 * @param {HostJob[]} jobs
 * @param {any[]} results
 * @param {boolean} pixels
 */
export function validateResults(jobs, results, pixels) {
  const expected = new Map(jobs.map((job) => [key(job), job.format]));
  if (!Array.isArray(results) || results.length !== jobs.length || !results.length) throw new Error('宿主对照清单不完整');
  for (const r of results) {
    const id = r.host + '/' + r.id;
    if (expected.get(id) !== r.format || !expected.delete(id) || r.snapshot !== true || typeof r.reference !== 'boolean') {
      throw new Error('宿主对照用例重复、缺失或与清单不符');
    }
    if (!r.reference) {
      validateUnscored(r);
      continue;
    }
    validateFidelity(r);
    validateGeometry(r);
    validateLivePixels(r, pixels);
    validateEnginePixels(r, pixels);
  }
}
