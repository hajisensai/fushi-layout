// Windows 只在本机运行这两个专用程序，独立的 WebView2 用户目录不会接触用户日常浏览器。
import { spawnSync } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import { cpus, release } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { isDeepStrictEqual } from 'node:util';
import { execute, fail, lock, positive } from '../harness.mjs';
import { batchName, checkBuild, directory, fingerprint, images, plan, readFile, rowsFrom, samples, sha, verify, writeNew } from './batch.mjs';
import { checkWindowsRun } from './report.mjs';

const root = fileURLToPath(new URL('../../../../', import.meta.url));

/** @param {NodeJS.ProcessEnv} [options] @returns {Record<string,string>} */
export function runtimeEnvironment(options = process.env) {
  // 不传递 WebView2 覆盖、开发调试、网络代理、构建凭据和 PATH 中的自定义程序。
  const env = {};
  for (const key of ['SystemRoot', 'WINDIR', 'ProgramFiles', 'ProgramFiles(x86)', 'ProgramW6432',
    'ProgramData', 'LOCALAPPDATA', 'APPDATA', 'USERPROFILE', 'TEMP', 'TMP']) {
    if (options[key]) env[key] = options[key];
  }
  if (!env.SystemRoot) fail('未找到 Windows 目录');
  env.PATH = join(env.SystemRoot, 'System32') + ';' + env.SystemRoot;
  return env;
}

/** @param {string} build @returns {Record<string,string>} */
function imageHashes(build) {
  const hashes = {};
  for (const [key, location] of Object.entries(images)) {
    const parents = location.slice(0, -1);
    let dir = build;
    for (const part of parents) dir = directory(join(dir, part));
    hashes[key] = sha(readFile(dir, location.at(-1), 128 * 1024 * 1024));
  }
  return hashes;
}

/** @param {string} build @param {number} rounds @returns {object} */
function describe(build, rounds) {
  for (const backend of ['flutter', 'webview2']) {
    const dir = directory(join(build, backend));
    if (sha(readFile(dir, 'scenarios.json')) !== fingerprint ||
        sha(readFile(dir, 'font.ttf', 32 * 1024 * 1024)) !== lock.sha256) fail('两端必须携带同批清单和锁定字体');
  }
  const versions = JSON.parse(readFile(build, 'build.json').toString('utf8'));
  checkBuild(versions);
  return {
    schema:1, windows:release(), cpu:cpus()[0].model, arch:process.arch, node:process.version, rounds,
    build:versions, manifest:fingerprint, font:lock.sha256, binaries:imageHashes(build),
  };
}

// 子进程可能已经写完最后一帧，但在释放原生会话或浏览器进程时失败。
// 只在本地失败记录里保存有界的标准错误，避免把原始异常、路径或进程号发到控制台。
class MeasurementExit extends Error {
  /** @param {import('node:child_process').SpawnSyncReturns<Buffer>} run */
  constructor(run) {
    super('测量程序未正常退出');
    const code = run.error && 'code' in run.error ? run.error.code : null;
    this.details = {
      pid:run.pid ?? null, status:run.status ?? null, signal:run.signal ?? null,
      code:typeof code === 'string' ? code : null, stderr:run.stderr?.subarray(-16384).toString('utf8') ?? '',
    };
  }
}

/** @param {import('node:child_process').SpawnSyncReturns<Buffer>} run @returns {void} */
export function assertCompleted(run) {
  if (run.error || run.status !== 0 || run.signal || !positive(run.pid)) throw new MeasurementExit(run);
}

/** @param {unknown} error @param {number} completed @param {string|undefined} file @returns {object} */
export function failureRecord(error, completed, file) {
  return {
    failed:true, completed, file:file ?? null,
    message:error instanceof Error ? error.message.slice(0, 2048) : '未知采样错误',
    ...(error instanceof MeasurementExit && { process:error.details }),
  };
}

/**
 * @param {string} build @param {string} dir @param {ReturnType<typeof plan>[number]} job
 * @param {Record<string,string>} env @returns {{file:string,pid:number,sha256:string}}
 */
function measure(build, dir, job, env) {
  const { file, index, backend } = job;
  const config = samples[index];
  const cwd = directory(join(build, backend));
  const argv = [config.item, config.theme, config.mode, join(directory(dir), file)];
  if (backend === 'webview2') {
    const profile = join(build, 'profile-' + job.round + '-' + index);
    mkdirSync(profile, { mode:0o700 });
    argv.push(directory(profile));
  }
  const exe = join(build, ...images[backend]);
  const run = spawnSync(exe, argv, { cwd, env, shell:false, windowsHide:true, stdio:'pipe',
    timeout:210_000, maxBuffer:1024 * 1024 });
  assertCompleted(run);
  const bytes = readFile(dir, file);
  checkWindowsRun(rowsFrom(bytes), config, backend);
  return { file, pid:run.pid, sha256:sha(bytes) };
}

/** @param {string} name @param {number} rounds @returns {void} */
function runBatch(name, rounds) {
  const jobs = plan(rounds);
  if (process.platform !== 'win32' || process.arch !== 'x64') fail('仅支持 Windows x64');
  const build = directory(join(directory(join(root, 'target')), name));
  const device = describe(build, rounds);
  const env = runtimeEnvironment();
  const base = join(root, 'conformance', 'out');
  mkdirSync(base, { recursive:true, mode:0o700 });
  const dir = join(directory(base), name);
  mkdirSync(dir, { mode:0o700 });
  writeNew(dir, 'device.json', device);
  const records = [];
  try {
    for (const job of jobs) {
      console.error('采样', records.length + 1, '/', jobs.length, job.file);
      records.push(measure(build, dir, job, env));
    }
    if (!isDeepStrictEqual(device, describe(build, rounds))) fail('采样期间设备或程序发生了变化');
    writeNew(dir, 'completed.json', { device:sha(JSON.stringify(device)), jobs:records });
    verify(dir);
  } catch (error) {
    writeNew(dir, 'failed.json', failureRecord(error, records.length, jobs[records.length]?.file));
    console.error('中止批次的本地诊断已写入 failed.json，不生成有效报告。');
    throw error;
  }
}

/** @param {string[]} args @returns {void} */
export function main(args) {
  const [command, id, rounds] = args;
  const name = batchName(id);
  if (command === 'report' && args.length === 2) {
    verify(directory(join(directory(join(root, 'conformance', 'out')), name)));
  } else if (command === 'run' && args.length === 3 && /^[1-9]\d?$/.test(rounds)) {
    runBatch(name, Number(rounds));
  } else {
    fail('用法：run <编号> <轮数> 或 report <编号>');
  }
}

if (import.meta.main) execute(main);
