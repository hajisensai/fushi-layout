// 按文档汇总静态快照。真实正文、文件名和属性名只在本机使用。
// 复用与 hosts/reader、hosts/fushi 相同的 fl-tree/2 与 Rust 比对器。
import { isEntryPoint } from '../../../tools/entry_point.mjs';
import { spawnSync } from 'node:child_process';
import { readFileSync, readdirSync, realpathSync, statSync } from 'node:fs';
import { dirname, isAbsolute, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { isValidLineHeight, THEMES, WRITING_MODES } from '../../reference/matrix_inject.mjs';

const repo = fileURLToPath(new URL('../../../', import.meta.url));
const categories = ['popup', 'reader', 'srs', 'lyrics', 'manga', 'tools'];
const stages = ['q0Text', 'q1Geometry', 'q1', 'q2'];
function requireValid(ok) {
  if (!ok) throw new Error('输入或证据无效');
}

// 空白不能充当证据标识。仅用 trim 判空，匹配仍保留文件名中的空格。
/** @param {unknown} value @returns {boolean} */
export function validCaseId(value) {
  return typeof value === 'string' && value.trim().length > 0;
}

// 替换字符会让损坏的清单、断点编号或正文碰巧相等。不能静默修补输入。
const utf8 = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });
function read(path) {
  return JSON.parse(utf8.decode(readFileSync(path)));
}

// 不跨节点拼接或去重。只比较有矩形的字素，重复片段和节点内次序均保留。
// fl-tree/2 不含最终遮挡或颜色，文本完整仍须 Q3 复核。
// 默认保留原有节点文本接口。Q0 逐簇比较，拼接会掩盖组合字符、CRLF 等的拆分。
export function visibleRuns(root, { preserveClusters = false } = {}) {
  const runs = [];
  function visit(box) {
    for (const run of box.texts ?? []) {
      const texts = [];
      for (const c of run.clusters) {
        if (c.rects.length === 0) continue;
        requireValid(typeof c.text === 'string' && c.text.length > 0);
        texts.push(c.text);
      }
      if (texts.length) runs.push([box.path, run.node_index, preserveClusters ? texts : texts.join('')]);
    }
    for (const child of box.children ?? []) visit(child);
  }
  visit(root);
  return runs;
}

function inside(root, path) {
  const local = relative(root, path);
  return local !== '' && !isAbsolute(local) && local.split(sep)[0] !== '..';
}

function file(root, name) {
  requireValid(typeof name === 'string' && name.endsWith('.json') &&
    !isAbsolute(name) && !name.includes(':') && !name.split(/[\\/]/).includes('..'));
  // 逐层从目录条目中选取确实存在的普通文件，不把调用者提供的字符串拼入读取路径。
  // 排除符号链接和 Windows 目录联接，不能通过目录别名离开授权根。
  const parts = name.split(/[\\/]/);
  let path = root;
  for (const [i, part] of parts.entries()) {
    const last = i === parts.length - 1;
    const entry = readdirSync(path, { withFileTypes: true }).find(item =>
      item.name === part && (last ? item.isFile() : item.isDirectory()));
    requireValid(entry);
    path = realpathSync(resolve(path, entry.name));
    requireValid(inside(root, path));
  }
  requireValid(path.endsWith('.json') && statSync(path).isFile());
  return path;
}

// 根目录由操作者事先指定，不能把清单参数的父目录直接当作授权范围。
export function manifestPath(name, configured = process.env.FL_CORPUS_ROOT) {
  const dir = configured ?? resolve(repo, 'conformance/local-dict');
  requireValid(isAbsolute(dir) && typeof name === 'string' && name.endsWith('.local.json'));
  // macOS 等系统的临时目录可能经由 /var → /private/var。只接受宿主指定的
  // 根及其规范路径，不跟随清单参数里的任意别名，也不接受嵌套目录或文件链接。
  const configuredRoot = resolve(dir);
  const root = realpathSync(configuredRoot);
  const resolved = resolve(name);
  const parent = dirname(resolved);
  requireValid(parent === configuredRoot || parent === root);
  const entry = readdirSync(root, { withFileTypes: true }).find(item =>
    item.isFile() && item.name.endsWith('.local.json') && resolve(parent, item.name) === resolved);
  requireValid(entry);
  const path = resolve(root, entry.name);
  requireValid(inside(root, path) && realpathSync(path) === path);
  return path;
}

function executable(requested) {
  const target = resolve(process.env.CARGO_TARGET_DIR || resolve(repo, 'target'));
  const name = process.platform === 'win32' ? 'fl-conformance.exe' : 'fl-conformance';
  const allowed = ['release', 'debug'].map(profile => resolve(target, profile, name));
  const selected = requested == null ? allowed[0] : resolve(requested);
  const tool = allowed.find(path => path === selected);
  requireValid(tool && inside(realpathSync(target), realpathSync(tool)) && statSync(tool).isFile());
  return tool;
}

// 独立证据以每行/栏起始字素的三元组表示。未取到时不能把几何候选算成通过。
export function breaks(value, tree) {
  requireValid(Array.isArray(value) && value.length > 0);
  const result = value.map(row => {
    requireValid(Array.isArray(row) && row.length === 3 && typeof row[0] === 'string' &&
      Number.isSafeInteger(row[1]) && row[1] >= 0 && Number.isSafeInteger(row[2]) && row[2] >= 0);
    return JSON.stringify(row);
  });
  const counts = new Map(result.map(key => [key, 0]));
  requireValid(counts.size === result.length);
  // 矩形判据筛出候选，身份统计只保留断点证据引用的键。
  function visit(box) {
    for (const run of box.texts ?? []) {
      for (const c of run.clusters) {
        // 折叠空白也可能有零面积矩形。与阅读器锚点一致，至少一段须同时有正宽和正高。
        if (!c.rects.some(rect => Number.isFinite(rect.width) && rect.width > 0 &&
          Number.isFinite(rect.height) && rect.height > 0)) continue;
        const key = JSON.stringify([box.path, run.node_index, c.offset]);
        const count = counts.get(key);
        if (count !== undefined) counts.set(key, count + 1);
      }
    }
    for (const child of box.children ?? []) visit(child);
  }
  visit(tree.root);
  requireValid(result.every(key => counts.get(key) === 1));
  return result;
}

// 两端即使都写错了同一栏首也不能通过。按本端阅读顺序核对，不能用坐标推断断点。
/**
 * @param {{lines: unknown[], columns: unknown[]}} side
 * @param {{root: object}} tree
 * @returns {{lines: string[], columns: string[]}}
 */
export function documentBreaks(side, tree) {
  const lines = breaks(side.lines, tree);
  requireValid(Array.isArray(side.columns) && side.columns.length > 0);
  const columns = side.columns.map(row => JSON.stringify(row));
  // 每栏首个可见字素必为该栏第一行的起点。子序列校验同时继承了行首的唯一性与可见性检查。
  requireValid(columns[0] === lines[0]);
  let column = 0;
  for (const line of lines) {
    if (line === columns[column]) column++;
  }
  requireValid(column === columns.length);
  return { lines, columns };
}

// 参照 conformance_report.mjs 识别完整矩阵编号，兼容小数字号、百分比行高和交互步。
// 宿主自定义编号仍按原值匹配，不从局部前缀推断视口。
const numeric = String.raw`\d+(?:\.\d+)?(?:e[+-]\d+)?`;
const matrixVariant = new RegExp(
  `^w([0-9]+)-h([0-9]+)-dpr(${numeric})-f${numeric}-lh([a-z0-9.%]+)` +
  `-([a-z]+)-([a-z]+)-s${numeric}(?:-step[1-9][0-9]*)?$`);

/**
 * @typedef {{variant: string, viewport: {width: number, height: number}, device_pixel_ratio: number}} VariantMeta
 */
/**
 * @param {VariantMeta} meta
 * @param {string} expectedVariant
 * @param {VariantMeta} [reference]
 * @returns {void}
 */
export function validateVariant(meta, expectedVariant, reference) {
  requireValid(validCaseId(expectedVariant) && meta.variant === expectedVariant);
  const dimensions = [meta.viewport.width, meta.viewport.height, meta.device_pixel_ratio];
  requireValid(dimensions.every(n => Number.isFinite(n) && n > 0));
  if (reference) {
    requireValid(meta.viewport.width === reference.viewport.width &&
      meta.viewport.height === reference.viewport.height &&
      meta.device_pixel_ratio === reference.device_pixel_ratio);
  }
  const match = matrixVariant.exec(expectedVariant);
  if (!match) return;
  const [, width, height, dpr, lineHeight, mode, theme] = match;
  if (!isValidLineHeight(lineHeight) || !Object.values(WRITING_MODES).includes(mode) ||
      !Object.hasOwn(THEMES, theme)) return;
  requireValid(meta.viewport.width === Number(width) && meta.viewport.height === Number(height) &&
    meta.device_pixel_ratio === Number(dpr));
}

export function measure(binary, root, sample, expectedVariant) {
  const ref = file(root, sample.reference);
  const actual = file(root, sample.actual);
  requireValid(ref !== actual);
  const r = read(ref), a = read(actual);
  validateVariant(r.meta, expectedVariant);
  validateVariant(a.meta, expectedVariant, r.meta);
  requireValid(r.meta.case_id === a.meta.case_id && r.meta.engine.startsWith('chromium/') &&
    a.meta.engine.startsWith('fushi-layout/'));
  requireValid(validCaseId(r.meta.case_id));
  const child = spawnSync(binary, ['diff', ref, actual, '--quality'], {
    encoding: 'utf8', timeout: 60000, windowsHide: true,
  });
  requireValid(!child.error && [0, 1].includes(child.status));
  const quality = JSON.parse(child.stdout);
  requireValid(typeof quality.q1_geometry === 'boolean' && quality.q2 === (child.status === 0));
  const options = { preserveClusters: true };
  const expected = visibleRuns(r.root, options);
  requireValid(expected.length > 0);
  const q0Text = JSON.stringify(expected) === JSON.stringify(visibleRuns(a.root, options));
  const q1Geometry = quality.q1_geometry;
  let q1 = q1Geometry ? null : false;
  if (sample.breaks != null) {
    const b = read(file(root, sample.breaks));
    requireValid(b.case_id === r.meta.case_id && b.variant === expectedVariant);
    const reference = documentBreaks(b.reference, r);
    const actualBreaks = documentBreaks(b.actual, a);
    q1 = q1Geometry && JSON.stringify(reference) === JSON.stringify(actualBreaks);
  }
  return { q0Text, q1Geometry, q1, q2: quality.q2 };
}

function tally(rows) {
  const counts = { documents: rows.length };
  for (const stage of stages) {
    const pass = rows.filter(row => row[stage] === true).length;
    const fail = rows.filter(row => row[stage] === false).length;
    counts[stage] = { pass, fail, unverified: rows.length - pass - fail };
  }
  return counts;
}

// 生产入口提供授权根，用设备号和文件号识别硬链接。文件号不可用或只在内存中汇总时按路径去重。
/** @param {string | undefined} root @param {string} name @returns {string} */
function evidenceKey(root, name) {
  if (root !== undefined) {
    const { dev, ino } = statSync(file(root, name), { bigint: true });
    if (ino !== 0n) return `${dev}:${ino}`;
  }
  return name.replaceAll('\\', '/');
}

export function aggregate(plan, run, root = undefined) {
  requireValid(categories.includes(plan.category) && Array.isArray(plan.groups) && plan.groups.length);
  const all = [], seen = new Set(), evidence = new Set();
  let errors = 0;
  const groups = plan.groups.map((group, index) => {
    const { variants, minimum, documents } = group;
    requireValid(Number.isSafeInteger(minimum) && minimum > 0 && Array.isArray(documents) &&
      Array.isArray(variants) && variants.length && variants.every(validCaseId) &&
      new Set(variants).size === variants.length);
    const rows = documents.map(doc => {
      requireValid(validCaseId(doc.id) && !seen.has(doc.id));
      seen.add(doc.id);
      const results = variants.map(variant => {
        let sample, result;
        try {
          requireValid(Object.hasOwn(doc.samples, variant));
          sample = doc.samples[variant];
          result = run(sample, variant);
          // 无断点证据时只有几何候选的 Q1 可为空。错误或矛盾的结果不能混入分组计数。
          const { q0Text, q1Geometry, q1, q2 } = result;
          requireValid([q0Text, q1Geometry, q2].every(v => typeof v === 'boolean'));
          requireValid(!q2 || q1Geometry);
          requireValid(q1Geometry ? q0Text && (q1 === null || typeof q1 === 'boolean') : q1 === false);
        } catch {
          errors++;
          return {};
        }
        // 清单可另取文档 ID，但任一端的同一转储只能计一次。
        // 在测量后检查，保留缺文件等逐变体错误；重复证据则使整份清单无效。
        for (const name of [sample?.reference, sample?.actual]) {
          if (typeof name !== 'string') continue;
          const key = evidenceKey(root, name);
          requireValid(!evidence.has(key));
          evidence.add(key);
        }
        return result;
      });
      const row = {};
      for (const key of stages) {
        row[key] = results.some(r => r[key] === false) ? false :
          results.every(r => r[key] === true) ? true : null;
      }
      return row;
    });
    for (const row of rows) all.push(row);
    return { index, minimum, insufficient: rows.length < minimum, ...tally(rows) };
  });
  return { category: plan.category, errors, ...tally(all), groups,
    q0Runtime: null, q3: null, interaction: null, performance: null };
}

// 输出边界重新构造固定字段，只允许枚举值、计数及布尔状态，不序列化输入对象。
export function publicSummary(report) {
  function number(n) {
    requireValid(Number.isSafeInteger(n) && n >= 0);
    return Number(n);
  }
  function scores(row) {
    const clean = { documents: number(row.documents) };
    for (const key of stages) {
      const { pass, fail, unverified } = row[key];
      clean[key] = { pass: number(pass), fail: number(fail), unverified: number(unverified) };
      requireValid(pass + fail + unverified === clean.documents);
    }
    return clean;
  }
  const category = categories.find(name => name === report.category);
  requireValid(category && Array.isArray(report.groups) && report.groups.length);
  const groups = report.groups.map((row, index) => {
    const minimum = number(row.minimum);
    const insufficient = row.documents < minimum;
    requireValid(row.index === index && minimum > 0 && row.insufficient === insufficient);
    return { index, minimum, insufficient, ...scores(row) };
  });
  return { category, errors: number(report.errors), ...scores(report), groups,
    q0Runtime: null, q3: null, interaction: null, performance: null };
}

if (isEntryPoint(import.meta.url)) {
  try {
    const manifest = manifestPath(process.argv[2]);
    const tool = executable(process.argv[3]);
    const root = dirname(manifest);
    const report = publicSummary(aggregate(read(manifest), (sample, variant) =>
      measure(tool, root, sample, variant), root));
    process.stdout.write(JSON.stringify(report, null, 2) + '\n');
    if (report.errors || report.groups.some(g => g.insufficient)) process.exitCode = 2;
    else if (stages.some(k => report[k].fail || report[k].unverified)) process.exitCode = 1;
  } catch {
    console.error('语料清单错误，未生成可用报告。');
    process.exitCode = 2;
  }
}
