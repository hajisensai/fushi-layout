// Windows 离屏对照的批次与复算。计划只来自仓库，读取报告时不执行采样目录内的程序。
import { createHash } from 'node:crypto';
import { closeSync, constants, fstatSync, lstatSync, openSync, readSync, realpathSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { count, digest, fail, positive } from '../harness.mjs';
import { makeManifest } from './scenarios.mjs';
import { compareWindowsRuns } from './report.mjs';

const manifest = makeManifest();
export const samples = manifest.cases;
/** @param {string|Buffer} bytes @returns {string} */
export const sha = bytes => createHash('sha256').update(bytes).digest('hex');
export const fingerprint = sha(JSON.stringify(manifest));
export const images = {
  flutter:['flutter', 'fl_bench.exe'], engine:['flutter', 'flutter_windows.dll'],
  app:['flutter', 'data', 'app.so'], native:['flutter', 'fl_dart.dll'],
  webview2:['webview2', 'FlWebBench.exe'], webHostDll:['webview2', 'FlWebBench.dll'],
  webLoader:['webview2', 'WebView2Loader.dll'], webSdk:['webview2', 'Microsoft.Web.WebView2.Core.dll'],
};

/** @param {string} id @returns {string} */
export function batchName(id) {
  if (typeof id !== 'string' || !/^(?:0[1-9]|[1-9]\d{1,3})$/.test(id)) fail('无效的 Windows 采样编号');
  return 'windows-host-' + id;
}

/**
 * 逐组交替，第二轮交换端点顺序。每项均是独立进程，文件名完全由计划推导。
 * @param {number} rounds @returns {Array<{file:string,round:number,index:number,backend:'flutter'|'webview2'}>}
 */
export function plan(rounds) {
  if (!positive(rounds) || rounds > 20) fail('采样轮数必须在 1 至 20 之间');
  const jobs = [];
  for (let round = 1; round <= rounds; round++) {
    const order = round % 2 ? ['flutter', 'webview2'] : ['webview2', 'flutter'];
    for (const [index, { item, mode, theme }] of samples.entries()) {
      for (const backend of order) {
        const file = [round, item, backend, theme, mode].join('-') + '.jsonl';
        jobs.push({ file, round, index, backend });
      }
    }
  }
  return jobs;
}

/** @param {string} dir @returns {string} */
export function directory(dir) {
  if (!lstatSync(dir).isDirectory() || realpathSync(dir) !== dir) fail('采样目录不得经由链接');
  return dir;
}

/** @param {string} dir @param {string} file @param {number} [limit] @returns {Buffer} */
export function readFile(dir, file, limit = 1024 * 1024) {
  const path = join(directory(dir), file);
  const before = lstatSync(path);
  if (!before.isFile() || before.nlink !== 1 || !positive(before.size) || before.size > limit) fail('无效的采样文件');
  const fd = openSync(path, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0));
  try {
    const after = fstatSync(fd);
    if (!after.isFile() || after.nlink !== 1 || after.ino !== before.ino ||
        after.dev !== before.dev || after.size !== before.size) fail('采样文件已被替换');
    const data = Buffer.alloc(after.size + 1);
    let len = 0;
    while (len < data.length) {
      const n = readSync(fd, data, len, data.length - len, null);
      if (!n) break;
      len += n;
    }
    if (len !== after.size) fail('采样文件大小变动');
    return data.subarray(0, len);
  } finally {
    closeSync(fd);
  }
}

/** @param {string} dir @param {string} file @param {unknown} data @returns {void} */
export function writeNew(dir, file, data) {
  writeFileSync(join(directory(dir), file), JSON.stringify(data, null, 2) + '\n', { flag:'wx', mode:0o600 });
}

/** @param {Buffer} data @returns {string} */
const decode = data => new TextDecoder('utf-8', { fatal:true }).decode(data);
/** @param {Buffer} data @returns {object[]} */
export function rowsFrom(data) {
  const lines = decode(data).split(/\r?\n/);
  if (lines.pop() !== '' || !lines.length) fail('记录缺少完整的末行');
  return lines.map(line => JSON.parse(line));
}

/** @param {any} record @param {string[]} keys @returns {boolean} */
function only(record, keys) {
  return record && Object.keys(record).length === keys.length && keys.every(k => Object.hasOwn(record, k));
}

/** @param {unknown} text @returns {boolean} */
const field = text => typeof text === 'string' && /^[a-zA-Z0-9()_\-.+@, ]{1,150}$/.test(text) && text.trim().length > 0;

/** @param {any} build @returns {void} */
export function checkBuild(build) {
  const tools = ['rust', 'flutter', 'dart', 'dotnet'];
  if (!only(build, ['source', 'dirty', ...tools]) || !tools.every(key => field(build[key])) ||
      typeof build.dirty !== 'boolean' || typeof build.source !== 'string' || !/^[0-9a-f]{40}$/.test(build.source)) {
    fail('构建版本无效');
  }
}

/** @param {any} device @returns {void} */
function checkDevice(device) {
  const binaries = Object.keys(images);
  if (!only(device, ['schema','windows','arch','cpu','node','build','rounds','manifest','font','binaries']) ||
      device.schema !== 1 || device.arch !== 'x64' || ![device.cpu, device.windows, device.node].every(field) ||
      device.manifest !== fingerprint || device.font !== manifest.font ||
      !only(device.binaries, binaries) || !binaries.every(key => digest(device.binaries[key]))) {
    fail('设备、二进制、字体或清单与当前测试不一致');
  }
  checkBuild(device.build);
}

/** @param {any} record @param {string} name @param {Buffer} bytes @param {Set<string>} seen @returns {void} */
export function checkReceipt(record, name, bytes, seen) {
  if (!only(record, ['file','pid','sha256']) || record.file !== name || !positive(record.pid) ||
      record.sha256 !== sha(bytes) || seen.has(record.sha256)) fail('进程与原始记录不匹配或重复');
  seen.add(record.sha256);
}

/** @param {string} dir @returns {object} */
export function recompute(dir) {
  if (lstatSync(join(directory(dir), 'failed.json'), { throwIfNoEntry:false })) fail('中断批次不能汇总');
  const device = JSON.parse(decode(readFile(dir, 'device.json')));
  checkDevice(device);
  const jobs = plan(device.rounds);
  const ledger = JSON.parse(decode(readFile(dir, 'completed.json')));
  if (!only(ledger, ['device','jobs']) || ledger.device !== sha(JSON.stringify(device)) ||
      !Array.isArray(ledger.jobs) || ledger.jobs.length !== jobs.length) fail('批次或进程记录不完整');
  const seen = new Set();
  const runs = samples.map(() => ({ flutter:[], webview2:[] }));
  for (const [i, job] of jobs.entries()) {
    const data = readFile(dir, job.file);
    checkReceipt(ledger.jobs[i], job.file, data, seen);
    runs[job.index][job.backend].push(rowsFrom(data));
  }
  const groups = runs.map((pair, i) => compareWindowsRuns(pair.flutter, pair.webview2, samples[i]));
  if (new Set(groups.map(g => g.input)).size !== samples.length ||
      new Set(groups.map(g => g.webRuntime)).size !== 1) fail('重复使用页面或浏览器运行时发生变化');
  const frames = groups.reduce((n, g) => n + g.frames, 0);
  if (!count(frames) || frames !== jobs.reduce((n, j) => n + samples[j.index].steps.length, 0)) fail('实测帧数不符');
  return { device, processes:jobs.length, frames, failures:0, production:null, groups };
}

/** @param {string} dir @returns {void} */
export function verify(dir) {
  const summary = recompute(dir);
  const entry = 'report.json';
  if (lstatSync(join(dir, entry), { throwIfNoEntry:false })) {
    const original = decode(readFile(dir, entry, 4 * 1024 * 1024));
    if (original !== JSON.stringify(summary, null, 2) + '\n') fail('复算结果与报告不一致');
  } else {
    writeNew(dir, entry, summary);
  }
}
