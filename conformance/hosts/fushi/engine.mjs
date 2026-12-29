// Fushi 宿主对照 · 参考端与引擎：
// 1. 对每个宿主的快照目录跑参考端 extract.mjs（同一视口 / DPR / 字号 / 行高矩阵），得参考 L1；
// 2. 快照保真：参考 L1（快照渲染）与 snapshot 步骤记下的原宿主页面 L1 逐项比对，必须 0 差异；
// 3. 引擎基线：fl-engine 渲染快照（--matrix-injection layer，与 main 提取器一致；断字数据取参考端
//    Chromium 自带的 hyphen-data），fl-conformance diff 比对参考 L1。
// 结果写 <work>/results.local.json（本机文件，含 case 编号；对外报告由 report.mjs 脱敏汇总）。

import { painterFeatures } from '../../../crates/fl_engine/scripts/painter.mjs';
import { resolveGlyphMetrics } from '../../../crates/fl_engine/scripts/glyph_metrics.mjs';
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { availableParallelism } from 'node:os';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { Cdp, closeBrowser, launch, resolveCaseId } from '../../reference/extract.mjs';
import { contentDiff, contentRoots, findCause } from './classify.mjs';
import { resolveExecutable } from '../../reference/proc.mjs';
import { validateGroups } from './offline.mjs';
import { HOSTS, MATRIX, isOfflineSnapshot, loadJobs, variantOf } from './snapshot.mjs';
import { ENGINE_FILE, digest, invalidate, measuredDirection, validateResults, verifySnapshots } from './snapshot-batch.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, '..', '..', '..');

/**
 * @typedef {{ kind: string, path?: string, index?: number, node_index?: number, field?: string }} SlimMismatch
 * @typedef {{
 *   id: string, host: string, format: string,
 *   snapshot: boolean, reference: boolean, referenceError?: string, referenceFallbackFonts?: string[],
 *   fidelity: 'exact' | 'table-rowgroup' | 'mismatch' | null, fidelityKinds: Record<string, number>,
 *   nestedAnchorSplit?: boolean,
 *   snapshotFailedPixels?: number,
 *   articleWritingMode?: string,
 *   engineExit: number | null, engineError?: string,
 *   pixels?: { painter: string, pass: boolean, failedPixels: number | null },
 *   pass: boolean | null, mismatchCount: number, mismatches: SlimMismatch[],
 *   cause?: import('./classify.mjs').Cause | null, content?: import('./classify.mjs').ContentDiff
 * }} CaseResult
 */

/**
 * 只保留结构字段（kind / path / 下标），丢掉两端取值（文本、矩形）。
 * @param {any} m
 * @returns {SlimMismatch}
 */
export function slimMismatch(m) {
  /** @type {SlimMismatch} */
  const out = { kind: String(m.kind) };
  if (typeof m.path === 'string') out.path = m.path;
  if (typeof m.index === 'number') out.index = m.index;
  if (typeof m.node_index === 'number') out.node_index = m.node_index;
  if (m.kind === 'meta' && typeof m.field === 'string') out.field = m.field;
  return out;
}

/**
 * 静态 HTML 无法重建顶层状态。几何相同也可能丢失伪类样式、背景遮罩和堆叠。
 * @param {Pick<CaseResult, 'fidelity' | 'fidelityKinds'>} result
 * @param {{modalDialog?: boolean, openPopover?: boolean}} stable
 */
export function accountForTopLayer(result, stable) {
  if (!stable.modalDialog && !stable.openPopover) return;
  result.fidelity = 'mismatch';
  if (stable.modalDialog) result.fidelityKinds.modal_dialog = 1;
  if (stable.openPopover) result.fidelityKinds.open_popover = 1;
}

/**
 * 异步跑一个命令，带超时。
 * @param {string} cmd
 * @param {string[]} args
 * @param {number} timeoutMs
 * @returns {Promise<{ code: number | null, stdout: string, stderr: string, timedOut: boolean }>}
 */
function run(cmd, args, timeoutMs) {
  return new Promise((ok, reject) => {
    const p = spawn(cmd, args, { stdio: ['ignore', 'pipe', 'pipe'] });
    let stdout = '';
    let stderr = '';
    let timedOut = false;
    p.once('error', reject);
    p.stdout.setEncoding('utf8');
    p.stderr.setEncoding('utf8');
    p.stdout.on('data', (d) => (stdout += d));
    p.stderr.on('data', (d) => (stderr += d));
    const t = setTimeout(() => {
      timedOut = true;
      p.kill();
    }, timeoutMs);
    p.on('close', (code) => {
      clearTimeout(t);
      ok({ code, stdout, stderr, timedOut });
    });
  });
}

/**
 * 并发池。
 * @template T
 * @param {T[]} items
 * @param {number} n
 * @param {(item: T) => Promise<void>} fn
 * @returns {Promise<void>}
 */
async function pool(items, n, fn) {
  let next = 0;
  await Promise.all(
    Array.from({ length: Math.min(n, items.length) }, async () => {
      while (next < items.length) await fn(items[next++]);
    }),
  );
}

/**
 * 找某个快照的参考答案：按快照当前内容算出 extract.mjs 会给的 case_id（external/<名>-<内容哈希>.html），
 * 只认这一份。快照重新生成后旧哈希目录里的答案不会被误用。
 * @param {string} refDir
 * @param {string} snap 快照文件
 * @param {string} variant
 * @returns {string | null}
 */
function findReference(refDir, snap, variant) {
  const caseId = resolveCaseId(snap);
  const f = join(refDir, caseId.replace(/\.html$/, ''), `${variant}.json`);
  return existsSync(f) ? f : null;
}

/** 「只差无 tbody 表格行组」允许的最大几何差（px）：折叠边框下行组边界差半个到一个边框宽。 */
export const ROWGROUP_MAX_DELTA = 1;

/** @typedef {{tag: string, children?: AnchorNode[]}} AnchorNode */

/** 以元素前序编号对齐两棵树。SVG / MathML 内的 a 不作 HTML 链接判断。
 * @param {AnchorNode} root
 */
function anchorRows(root) {
  /** @type {Array<{tag: string, parent: number, previous: number, outer: number}>} */
  const rows = [];
  function visit(/** @type {AnchorNode} */ node, parent = -1, previous = -1, outer = -1, foreign = false) {
    const index = rows.length;
    const { tag } = node;
    const skip = foreign || tag === 'svg' || tag === 'math';
    const anchor = !skip && tag === 'a';
    rows.push({ tag, parent, previous, outer: anchor ? outer : -1 });
    let prev = -1;
    for (const child of node.children ?? []) {
      prev = visit(child, index, prev, anchor ? index : outer, skip);
    }
    return index;
  }
  visit(root);
  return rows;
}

/**
 * 仅识别元素顺序和标签不变、且所有父节点变化都是内层链接移到外层链接之后的情形。
 * 只作诊断，不推断几何差异的原因，也不放宽快照保真判定。
 * @param {AnchorNode} live
 * @param {AnchorNode} snapshot
 */
export function hasNestedAnchorSplit(live, snapshot) {
  const before = anchorRows(live);
  const after = anchorRows(snapshot);
  if (before.length !== after.length) return false;
  let found = false;
  for (const [i, { tag, parent, outer }] of before.entries()) {
    const next = after[i];
    if (tag !== next.tag) return false;
    if (parent === next.parent) continue;
    if (outer < 0 || next.previous !== outer || next.parent !== before[outer].parent) return false;
    found = true;
  }
  return found;
}

/**
 * L1 不含滚动位置。仅伪元素等绘制内容滚动时，两份布局树可能完全相同。
 * @param {Pick<CaseResult, 'fidelity' | 'fidelityKinds'>} result
 * @param {boolean} [scrolled]
 */
export function accountForScroll(result, scrolled) {
  if (!scrolled) return;
  result.fidelity = 'mismatch';
  result.fidelityKinds.scroll_offset = 1;
}

/**
 * 保真差异是否全部是「脚本造出的无 tbody 行组 → 快照显式 tbody」带来的边框级几何差：
 * 只允许 box_rect / fragment_rect / cluster_rect；只落在补出的 tbody 那一层，即原来在补出的 tbody 里、摘掉 tbody
 * 后上提到表格下的行及其后代（hoisted，见 unwrapPaths），表格自身、同表里原有的 thead / tbody / 行
 * 与表格外都不算；且每个坐标与尺寸的差都不超过 maxDelta。结构差异或幅度更大的一律算失真。
 * @param {Array<{ kind: string, path?: string, reference?: any, actual?: any }>} mismatches 比对树（已摘 tbody）上的差异
 * @param {string[]} hoisted 被上提的行在比对树里的路径
 * @param {number} [maxDelta]
 * @returns {boolean}
 */
export function isRowGroupOnly(mismatches, hoisted, maxDelta = ROWGROUP_MAX_DELTA) {
  if (mismatches.length === 0 || hoisted.length === 0) return false;
  const inRowGroup = (/** @type {string} */ p) => hoisted.some((h) => p === h || p.startsWith(`${h}/`));
  const rectOk = (/** @type {any} */ r, /** @type {any} */ a) =>
    r && a && ['x', 'y', 'width', 'height'].every((k) => Math.abs(Number(r[k]) - Number(a[k])) <= maxDelta);
  return mismatches.every((m) => {
    if (typeof m.path !== 'string' || !inRowGroup(m.path)) return false;
    if (m.kind === 'box_rect' || m.kind === 'fragment_rect') return rectOk(m.reference, m.actual);
    if (m.kind === 'cluster_rect') {
      const r = /** @type {any[]} */ (m.reference ?? []);
      const a = /** @type {any[]} */ (m.actual ?? []);
      return r.length === a.length && r.length > 0 && r.every((x, i) => rectOk(x, a[i]));
    }
    return false;
  });
}

/**
 * L1 不记录控件实时状态。控件失真时，即使几何相同或仅有行组差异也必须排除。
 * @param {Parameters<typeof isRowGroupOnly>[0] | undefined} mismatches 仅 diff 成功且完全相同时为 undefined
 * @param {string[]} hoisted
 * @param {boolean} [formStateLost]
 * @returns {'exact' | 'table-rowgroup' | 'mismatch'}
 */
export function snapshotFidelity(mismatches, hoisted, formStateLost = false) {
  if (formStateLost) return 'mismatch';
  if (mismatches === undefined) return 'exact';
  return isRowGroupOnly(mismatches, hoisted) ? 'table-rowgroup' : 'mismatch';
}

/**
 * 所有运行期失真都要先于 L1、L2 计分处理。每种原因在同一用例最多记一次。
 * @param {Pick<CaseResult, 'fidelity' | 'fidelityKinds'>} result
 * @param {Record<string, any>} stable
 */
export function accountForRuntime(result, stable) {
  accountForScroll(result, stable.scrolled);
  accountForTopLayer(result, stable);
  accountForCanvas(result, stable.canvasContextObserved);
  const losses = {
    form_state: stable.formStateLost || stable.editedInput,
    adopted_styles: stable.adoptedStyles,
    missing_frame: stable.frameStateLost,
    host_script: stable.errors > 0 || stable.reportedError,
    host_unstable: stable.timedOut || stable.rendered === 0,
    blocked_request: stable.blocked > 0,
  };
  for (const [kind, lost] of Object.entries(losses)) {
    if (lost) {
      result.fidelity = 'mismatch';
      result.fidelityKinds[kind] = 1;
    }
  }
}

/** @typedef {{code: number | null, stdout: string, timedOut: boolean}} Comparison */

/**
 * 工具约定 0 对应空数组，1 对应至少一条差异。元数据错配不能用于判定。
 * @param {Comparison} result
 * @returns {any[]}
 */
export function geometryDifferences(result) {
  if (result.timedOut || (result.code !== 0 && result.code !== 1)) throw new Error('宿主 L1 比对工具出错');
  const rows = JSON.parse(result.stdout);
  if (!Array.isArray(rows) || (result.code === 0) !== (rows.length === 0) ||
      rows.some((row) => typeof row?.kind !== 'string' || !row.kind || row.kind === 'meta')) {
    throw new Error('宿主 L1 比对结果与退出码或输入不符');
  }
  return rows;
}

/**
 * @param {Comparison} result
 * @param {'l2-edge-mask' | 'l3-exact'} [mode]
 * @returns {number}
 */
export function failedPixels(result, mode = 'l2-edge-mask') {
  if (result.timedOut || (result.code !== 0 && result.code !== 1)) throw new Error('宿主 L2 比对工具出错');
  const r = JSON.parse(result.stdout);
  if (r?.mode !== mode || ![r.width, r.height, r.total_pixels].every((n) => Number.isSafeInteger(n) && n > 0) ||
      r.total_pixels !== r.width * r.height || !Number.isSafeInteger(r.failed_pixels) ||
      r.failed_pixels < 0 || r.failed_pixels > r.total_pixels ||
      r.passed !== (r.failed_pixels === 0) || r.passed !== (result.code === 0)) {
    throw new Error('宿主 L2 比对结果与退出码或像素数不符');
  }
  return r.failed_pixels;
}

/**
 * engine 步骤：用本仓库的 fl_engine / fl_conformance。
 * @param {{ work: string, only: string[], chrome: string, concurrency: number, pixels?: boolean, painter?: string, offline?: boolean, glyphMetrics?: string | null }} opt
 * @returns {Promise<number>} 工具级失败数（参考端进程崩溃、diff 出错）；引擎渲染失败属于基线结果，不计入
 */
export async function runEngine(opt) {
  if (!opt.chrome || !existsSync(opt.chrome)) throw new Error('engine 需要 --chrome（参考端）');
  invalidate(opt.work, 'engine');
  const exe = process.platform === 'win32' ? '.exe' : '';
  const b = spawnSync(resolveExecutable('cargo'), ['build', '--locked', '--release', '-q', '-p', 'fl_engine', '-p', 'fl_conformance', ...painterFeatures(opt.painter)], {
    cwd: repo,
    stdio: 'inherit',
  });
  if (b.status !== 0) throw new Error('cargo build 失败');
  const target = resolve(repo, process.env.CARGO_TARGET_DIR || 'target');
  const engine = join(target, 'release', `fl-engine${exe}`);
  const differ = join(target, 'release', `fl-conformance${exe}`);
  return compareSnapshots(opt, engine, differ);
}

/**
 * @typedef {Parameters<typeof runEngine>[0]} EngineOptions
 * @typedef {ReturnType<typeof loadJobs>['jobs'][number]} HostJob
 * @typedef {{
 *   opt: EngineOptions, hostKey: keyof typeof HOSTS, viewport: string, variant: string, refDir: string,
 *   engine: string, differ: string, glyphMetrics: string, hyphenData: string
 * }} HostContext
 * @typedef {{error: string, fallback: string[]}} ReferenceFailure
 * @typedef {HostJob & {snap: string, live: string, featuresFile: string, rowGroups?: string}} Snapshot
 * @typedef {Snapshot & {ref: string, meta: {case_id: string, engine: string}, stable: Record<string, any>}} Replay
 */

/**
 * 离线模式逐页核实行组路径，参考端和引擎使用同一份清单。
 * @param {string} featuresFile
 * @returns {string | undefined}
 */
function readRowGroups(featuresFile) {
  const { stable } = JSON.parse(readFileSync(featuresFile, 'utf8'));
  const paths = stable?.parserFixes;
  if (paths == null || (Array.isArray(paths) && !paths.length)) return undefined;
  if (!stable.offline || !Array.isArray(paths) || paths.some((p) => typeof p !== 'string' || p.includes(','))) {
    throw new Error('宿主行组清单格式无效');
  }
  return validateGroups(paths.join(',')).join(',');
}

/**
 * @param {EngineOptions} opt
 * @param {HostJob} job
 * @returns {Snapshot}
 */
function prepareSnapshot(opt, job) {
  const { hostKey, id } = job;
  const snap = join(opt.work, 'snapshots', hostKey, id + '.html');
  if (!existsSync(snap)) throw new Error('缺少对应快照，请先完成 snapshot');
  if (opt.offline && !isOfflineSnapshot(readFileSync(snap, 'utf8'))) {
    throw new Error('离线对照拒绝不含严格离线策略的快照，请用 --offline 重新执行 snapshot');
  }
  const live = join(opt.work, 'live', hostKey, id + '.json');
  const featuresFile = join(opt.work, 'features', hostKey, id + '.json');
  const rowGroups = opt.offline ? readRowGroups(featuresFile) : undefined;
  return { ...job, snap, live, featuresFile, rowGroups };
}

/**
 * 带行组的快照必须单独提取，其余快照受命令行长度限制，每批最多 100 个。
 * @param {Snapshot[]} pages
 * @returns {Generator<{files: string[], groups?: string}>}
 */
function* referenceBatches(pages) {
  let files = [];
  for (const { snap, rowGroups } of pages) {
    if (files.length === 100 || (files.length && rowGroups)) {
      yield { files };
      files = [];
    }
    if (rowGroups) yield { files: [snap], groups: rowGroups };
    else files.push(snap);
  }
  if (files.length) yield { files };
}

/**
 * @param {string} stderr
 * @param {Map<string, ReferenceFailure>} failures
 */
function recordReferenceFailures(stderr, failures) {
  for (const line of stderr.split('\n')) {
    const match = /^✗ external\/(.+?)-[0-9a-f]{8}\.html：(.*)$/.exec(line.trim());
    if (match) failures.set(match[1], { error: classifyReferenceError(match[2]), fallback: fallbackFontsOf(match[2]) });
  }
}

/**
 * @param {HostContext} context
 * @param {Snapshot[]} pages
 * @returns {{failures: Map<string, ReferenceFailure>, crashes: number}}
 */
function extractReferences({ opt, hostKey, viewport, refDir }, pages) {
  // 每轮清空参考答案目录：快照内容变了 case_id（内容哈希）也变，旧答案留着只会混淆。
  rmSync(refDir, { recursive: true, force: true });
  const failures = new Map();
  let crashes = 0;
  let done = 0;
  for (const { files, groups } of referenceBatches(pages)) {
    const r = spawnSync(
      process.execPath,
      [
        join(repo, 'conformance', 'reference', 'extract.mjs'),
        '--chrome', opt.chrome, '--out', refDir, '--viewport', viewport, '--dpr', String(MATRIX.dpr),
        '--font-size', String(MATRIX.fontSize), '--line-height', MATRIX.lineHeight,
        '--writing-mode', MATRIX.writingMode, '--theme', MATRIX.theme, '--ui-scale', String(MATRIX.uiScale),
        '--concurrency', String(opt.concurrency), '--timeout', '60000',
        ...(groups ? ['--host-row-groups', groups] : []),
        ...files,
      ],
      { encoding: 'utf8', maxBuffer: 64 << 20 },
    );
    // 退出码 1 是「有用例失败」；其他非零退出码是参考端本身出错。
    if (r.status !== 0 && r.status !== 1) {
      crashes++;
      console.error(`[engine] ${hostKey} 参考端异常退出（${r.status}）：${(r.error?.message ?? r.stderr ?? '').slice(-400)}`);
    }
    recordReferenceFailures(r.stderr ?? '', failures);
    done += files.length;
    console.log(`[engine] ${hostKey} 参考端 ${done}/${pages.length}`);
  }
  return { failures, crashes };
}

/**
 * 对已在参考端重放的行组不做二次修正。其它快照只在活页比对副本中摘掉解析器补出的 tbody。
 * @param {string} work
 * @param {Replay} page
 * @returns {{path: string, hoisted: string[]}}
 */
function fidelityReference(work, { ref, rowGroups, stable, hostKey, id }) {
  const fixes = stable.parserFixes ?? [];
  if (rowGroups || !fixes.length) return { path: ref, hoisted: [] };
  /** @type {string[]} */
  const hoisted = [];
  const dump = JSON.parse(readFileSync(ref, 'utf8'));
  dump.root = unwrapPaths(dump.root, new Set(fixes), hoisted);
  const path = join(work, 'ref-unwrapped', hostKey, id + '.json');
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, JSON.stringify(dump));
  return { path, hoisted };
}

/**
 * 同一 Chromium 对原页、静态页的严格保真复核，独立于引擎与 Chromium 的 L2 诊断。
 * @param {string} differ
 * @param {Replay} page
 * @param {CaseResult} result
 * @returns {Promise<void>}
 */
async function compareLivePixels(differ, { meta, stable, live, ref }, result) {
  if (meta.engine !== 'chromium/' + stable.liveImage?.browser?.split('/')[1]) throw new Error('活页与快照的浏览器版本不同');
  const check = await run(differ, ['pixel-diff', live.replace(/\.json$/, '.png'), ref.replace(/\.json$/, '.png'), '--exact'], 180000);
  result.snapshotFailedPixels = failedPixels(check, 'l3-exact');
  if (result.snapshotFailedPixels > 0) {
    result.fidelity = 'mismatch';
    result.fidelityKinds.live_pixels = 1;
  }
}

/**
 * @param {HostContext} context
 * @param {Replay} page
 * @param {CaseResult} result
 * @returns {Promise<void>}
 */
async function compareLivePage({ opt, differ }, page, result) {
  const { live, stable } = page;
  const { path, hoisted } = fidelityReference(opt.work, page);
  const differences = geometryDifferences(await run(differ, ['diff', path, live], 120000));
  result.fidelity = snapshotFidelity(differences.length ? differences : undefined, hoisted);
  accountForRuntime(result, stable);
  for (const { kind } of differences) result.fidelityKinds[kind] = (result.fidelityKinds[kind] ?? 0) + 1;
  if (differences.length && result.fidelity === 'mismatch' && stable.nestedAnchors > 0) {
    result.nestedAnchorSplit = hasNestedAnchorSplit(
      JSON.parse(readFileSync(live, 'utf8')).root,
      JSON.parse(readFileSync(path, 'utf8')).root,
    );
  }
  if (opt.pixels && result.fidelity !== 'mismatch') await compareLivePixels(differ, page, result);
}

/**
 * @param {HostContext} context
 * @param {Replay} page
 * @returns {string[]}
 */
function engineArguments({ viewport, glyphMetrics, hyphenData }, { snap, meta, rowGroups, stable }) {
  // 快照的词典样式与媒体已内联，外链仅指向仓库锁定字体。显式限定这个根，
  // 避免 Windows 跨盘时被默认的文档卷根挡下，也不开放用户目录中的其它文件。
  const args = [
    snap, '--case-id', meta.case_id, '--viewport', viewport, '--dpr', String(MATRIX.dpr),
    '--resource-root', join(repo, 'conformance', 'fonts'),
    '--font-size', String(MATRIX.fontSize), '--line-height', MATRIX.lineHeight,
    '--matrix-injection', 'layer', '--glyph-metrics', glyphMetrics,
  ];
  if (rowGroups) args.push('--host-row-groups', rowGroups);
  if (stable.restoredAnchors) args.push('--restore-nested-anchors', String(stable.restoredAnchors));
  if (existsSync(hyphenData)) args.push('--hyphen-data', hyphenData);
  return args;
}

/**
 * 绘制失败不能抹掉可用的 L1 结果。独立渲染到同一份 L1 输入旁的副本。
 * @param {HostContext} context
 * @param {string} ref
 * @param {string[]} args
 * @param {NonNullable<CaseResult['pixels']>} pixels
 * @returns {Promise<void>}
 */
async function compareEnginePixels({ opt, hostKey, refDir, engine, differ }, ref, args, pixels) {
  // 像素守卫按目录和文件名校验用例 + 变体；使用同一参考文件的相对路径。
  const frame = join(opt.work, 'frames', hostKey, relative(refDir, ref).replace(/\.json$/, '.png'));
  const paint = await run(engine, [...args, '--out', frame + '.json', '--painter', pixels.painter, '--png-out', frame], 180000);
  if (paint.timedOut || paint.code !== 0) return;
  const check = await run(differ, ['pixel-diff', ref.replace(/\.json$/, '.png'), frame, '--layout', ref], 180000);
  pixels.pass = check.code === 0;
  pixels.failedPixels = failedPixels(check);
}

/**
 * @param {string} differ
 * @param {Replay} page
 * @param {string} act
 * @param {CaseResult} result
 * @returns {Promise<void>}
 */
async function compareEngineGeometry(differ, { ref, featuresFile }, act, result) {
  const d = await run(differ, ['diff', ref, act], 180000);
  if (d.timedOut || (d.code !== 0 && d.code !== 1)) {
    result.engineError = 'diff-failed';
    result.pass = false;
    return;
  }
  const mismatches = geometryDifferences(d);
  result.pass = mismatches.length === 0;
  result.mismatchCount = mismatches.length;
  result.mismatches = mismatches.slice(0, 400).map(slimMismatch);
  result.cause = findCause(mismatches);
  if (result.pass || !existsSync(featuresFile)) return;
  const roots = contentRoots(JSON.parse(readFileSync(featuresFile, 'utf8')).features);
  if (roots.length > 0) {
    result.content = contentDiff(JSON.parse(readFileSync(ref, 'utf8')).root, JSON.parse(readFileSync(act, 'utf8')).root, roots);
  }
}

/**
 * @param {HostContext} context
 * @param {Replay} page
 * @param {CaseResult} result
 * @returns {Promise<void>}
 */
async function compareEnginePage(context, page, result) {
  const { opt, engine, differ } = context;
  const act = join(opt.work, 'engine', page.hostKey, page.id + '.json');
  mkdirSync(dirname(act), { recursive: true });
  const args = engineArguments(context, page);
  if (opt.pixels && result.fidelity === 'exact' && measuredDirection(result)) {
    result.pixels = { painter: opt.painter ?? 'tiny-skia', pass: false, failedPixels: null };
  }
  const e = await run(engine, [...args, '--out', act], 180000);
  result.engineExit = e.timedOut ? -1 : e.code;
  if (e.timedOut || e.code !== 0) {
    if (e.timedOut) result.engineError = 'timeout';
    else if (e.code === 2) result.engineError = classifyEngineError(e.stderr);
    else result.engineError = e.code === 101 ? 'panic' : 'crash';
    result.pass = false;
    return;
  }
  if (result.pixels) await compareEnginePixels(context, page.ref, args, result.pixels);
  await compareEngineGeometry(differ, page, act, result);
}

/**
 * @param {HostContext} context
 * @param {Snapshot} page
 * @param {CaseResult} result
 * @param {ReferenceFailure | undefined} failure
 * @returns {Promise<void>}
 */
async function compareSnapshot(context, page, result, failure) {
  const { snap, live, featuresFile, hostKey } = page;
  const ref = findReference(context.refDir, snap, context.variant);
  if (!ref) {
    result.referenceError = failure?.error ?? 'missing';
    if (failure?.fallback.length) result.referenceFallbackFonts = failure.fallback;
    return;
  }
  result.reference = true;
  const stable = existsSync(featuresFile) ? JSON.parse(readFileSync(featuresFile, 'utf8')).stable : null;
  if (!existsSync(live) || !stable) throw new Error('缺少活页对照或快照特征，请重跑 snapshot');
  if (HOSTS[hostKey].article) result.articleWritingMode = stable.articleWritingMode;
  const meta = JSON.parse(readFileSync(ref, 'utf8')).meta;
  const replay = { ...page, ref, stable, meta };
  await compareLivePage(context, replay, result);
  await compareEnginePage(context, replay, result);
}

/**
 * 完整重放本轮快照。CI 使用同一套已构建的引擎与比对工具，CLI 由 runEngine 负责构建。
 * @param {EngineOptions} opt
 * @param {string} engine
 * @param {string} differ
 * @returns {Promise<number>}
 */
export async function compareSnapshots(opt, engine, differ) {
  invalidate(opt.work, 'engine');
  const { jobs } = loadJobs(opt);
  const offline = Boolean(opt.offline);
  const snapshotDigest = verifySnapshots(opt.work, jobs, offline, opt.pixels);
  const hyphenData = join(dirname(opt.chrome), 'hyphen-data');
  // 参考端由本机 Chrome 在本步骤内提取，引擎按本机平台的字体后端对齐（见 glyph_metrics.mjs）。
  const glyphMetrics = resolveGlyphMetrics({ explicit: opt.glyphMetrics, env: process.env.FL_GLYPH_METRICS, referencePlatform: process.platform });
  const concurrency = Math.min(opt.concurrency, Math.max(1, availableParallelism() - 1));
  /** @type {CaseResult[]} */
  const results = [];
  let refCrashes = 0;

  for (const hostKey of /** @type {(keyof typeof HOSTS)[]} */ (Object.keys(HOSTS))) {
    const pages = jobs.filter((j) => j.hostKey === hostKey).map((job) => prepareSnapshot(opt, job));
    if (!pages.length) continue;
    const viewport = HOSTS[hostKey].viewport;
    const refDir = join(opt.work, 'ref', hostKey);
    const context = { opt, hostKey, viewport, variant: variantOf(viewport), refDir, engine, differ, glyphMetrics, hyphenData };
    const { failures, crashes } = extractReferences(context, pages);
    refCrashes += crashes;
    await pool(pages, concurrency, async (page) => {
      /** @type {CaseResult} */
      const result = {
        id: page.id, host: hostKey, format: page.format, snapshot: true, reference: false,
        fidelity: null, fidelityKinds: {}, engineExit: null, pass: null, mismatchCount: 0, mismatches: [],
      };
      results.push(result);
      await compareSnapshot(context, page, result, failures.get(page.id));
    });
    console.log(`[engine] ${hostKey} 完成 ${pages.length} 个`);
  }
  assertReferencesFound(results);
  const toolFailures = results.filter((r) => r.engineError === 'diff-failed').length + refCrashes;
  if (toolFailures) return toolFailures;
  const pixels = Boolean(opt.pixels);
  validateResults(jobs, results, pixels);
  const engineCommit = spawnSync(resolveExecutable('git'), ['-C', repo, 'rev-parse', 'HEAD'], { encoding: 'utf8' }).stdout.trim();
  const browser = await browserVersion(opt.chrome);
  if (verifySnapshots(opt.work, jobs, offline, pixels) !== snapshotDigest) throw new Error('比对期间快照批次已变化');
  const source = JSON.stringify(results);
  writeFileSync(join(opt.work, 'results.local.json'), source);
  writeFileSync(join(opt.work, ENGINE_FILE), JSON.stringify({
    engineCommit, browser, complete: true, only: opt.only, offline, pixels, snapshotDigest, resultsDigest: digest(source),
  }));
  const judged = results.filter((r) => measuredDirection(r) && (r.fidelity === 'exact' || r.fidelity === 'table-rowgroup') && r.pass !== null);
  console.log(`[engine] 引擎 L1 通过 ${judged.filter((r) => r.pass).length}/${judged.length}`);
  if (opt.pixels) {
    const measured = results.filter((r) => r.pixels);
    console.log('[engine] CPU L2 通过 ' + measured.filter((r) => r.pixels?.pass).length + '/' + measured.length);
  }
  return 0;
}

/**
 * L1 不含画布位图。成功取得绘图上下文或移交离屏可以确认绘图接口已启用，无法证明仍有笔迹。
 * @param {Pick<CaseResult, 'fidelity' | 'fidelityKinds'>} result
 * @param {boolean} [canvasContextObserved]
 */
export function accountForCanvas(result, canvasContextObserved) {
  if (!canvasContextObserved) return;
  result.fidelity = 'mismatch';
  result.fidelityKinds.canvas_context = 1;
}

/**
 * 实际使用的参考端浏览器版本（CDP Browser.getVersion 的 product，如 HeadlessChrome/148.0.7778.0）。
 * @param {string} chrome
 * @returns {Promise<string>}
 */
export async function browserVersion(chrome) {
  const browser = await launch(chrome, 30000);
  /** @type {Cdp | undefined} */
  let cdp;
  try {
    cdp = await Cdp.connect(browser.transport, 30000);
    const v = await cdp.send('Browser.getVersion');
    return String(v.product ?? '?');
  } finally {
    await closeBrowser(cdp, browser);
  }
}

/**
 * 守卫：有快照却既没参考答案、参考端也没报错（referenceError === 'missing'）的用例必须为 0。
 * 这通常是 variant id 或 case_id 口径和参考端对不上，静默记成 missing 会让整轮基线失真。
 * @param {Array<{ snapshot: boolean, reference: boolean, referenceError?: string }>} results
 * @returns {void}
 */
export function assertReferencesFound(results) {
  const withSnap = results.filter((r) => r.snapshot);
  const missing = withSnap.filter((r) => !r.reference && r.referenceError === 'missing').length;
  if (missing > 0) {
    throw new Error(
      `${missing}/${withSnap.length} 个快照找不到参考答案且参考端没有报错：多半是 variant / case_id 口径不一致，基线不可信`,
    );
  }
}

/**
 * 从 L1 树里摘掉给定路径的元素（子元素上提到原位置），并按 BoxNode.path 规则重编全部路径。
 * @param {any} root
 * @param {Set<string>} paths 原树里的元素路径
 * @param {string[]} [hoisted] 若给出，追加「被上提的元素」在新树里的路径（即原来补出的 tbody 里的行）
 * @returns {any}
 */
export function unwrapPaths(root, paths, hoisted) {
  /** @param {any} node @param {boolean} lifted @returns {Array<{ node: any, lifted: boolean }>} */
  const flatten = (node, lifted) =>
    paths.has(node.path) ? (node.children ?? []).flatMap((/** @type {any} */ c) => flatten(c, true)) : [{ node, lifted }];
  /** @param {any} node @param {string} path @returns {any} */
  const renumber = (node, path) => {
    const kids = (node.children ?? []).flatMap((/** @type {any} */ c) => flatten(c, false));
    const out = { ...node, path };
    delete out.children;
    if (kids.length > 0) {
      out.children = kids.map((k, i) => {
        const p = path === '' ? String(i) : `${path}/${i}`;
        if (k.lifted) hoisted?.push(p);
        return renumber(k.node, p);
      });
    }
    return out;
  };
  return renumber(root, root.path);
}

/**
 * 参考端失败原因归类（不保留原文：原文可能含字体族名以外的 URL / 路径）。
 * @param {string} msg
 * @returns {string}
 */
export function classifyReferenceError(msg) {
  if (msg.includes('字体不确定')) return 'font-fallback';
  if (msg.includes('禁止外网请求')) return 'external-request';
  if (msg.includes('超时')) return 'timeout';
  return 'other';
}

/**
 * 字体回退报错里的系统字体名（只是字体族名，用来推断缺的字符区块；不含条目内容）。
 * @param {string} msg
 * @returns {string[]}
 */
export function fallbackFontsOf(msg) {
  const m = /回退到系统字体 \[([^\]]*)\]/.exec(msg);
  return m ? m[1].split(',').map((x) => x.trim()).filter(Boolean) : [];
}

/**
 * 引擎失败原因归类（同上，不保留原文）。
 * @param {string} stderr
 * @returns {string}
 */
export function classifyEngineError(stderr) {
  if (/panicked/.test(stderr)) return 'panic';
  if (/读不到样式表 \S*data:/.test(stderr)) return 'stylesheet-data-url';
  if (/读不到样式表/.test(stderr)) return 'stylesheet-unreadable';
  if (/读不到字体文件 \S*data:/.test(stderr)) return 'font-data-url';
  if (/读不到字体文件/.test(stderr)) return 'font-file-missing';
  if (/不是合法 TrueType/.test(stderr)) return 'font-format';
  if (/stack overflow/i.test(stderr)) return 'stack-overflow';
  return 'error';
}
