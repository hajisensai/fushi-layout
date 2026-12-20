#!/usr/bin/env node
// G6 CI 分层规划器：根据改动路径决定本次对照走全矩阵（full）还是分层模式（scoped）。
//
// 原则（失败关闭，见 docs/roadmap.md G6 / docs/roadmap-governance.md）：
// - 非 PR 事件、传 --all、拿不到变更列表、变更列表为空、触及任何共享路径、删除用例或出现未知路径时，
//   一律回退全矩阵（tier = "full"）。
// - 仅当全部改动都落在已知受限范围（具体语料 HTML、引擎回归 HTML、WPT HTML 或纯文档/元信息）时，
//   进入分层模式（tier = "scoped"）：
//   1) 计算所有受影响 Q2 格子（affected_cells）；
//   2) 强制并入 conformance/critical_regressions.toml 登记的全部关键 L2 / L3 用例（一个不漏）；
//   3) 对每个必测格子（受影响格子 ∪ 关键语料命中的格子）闭合其全部语料用例，保证 Q2 逐格 ratchet
//      子集校验与全量口径一致、不稀释分母。
//
// 用法：
//   git diff --name-only -z base...head | node tools/ci_tier.mjs [--plan-out <plan.json>]
//   node tools/ci_tier.mjs --all [--plan-out <plan.json>]
//   node tools/ci_tier.mjs --git-base <ref> [--plan-out <plan.json>]
//
// 输出：若设置 GITHUB_OUTPUT，追加 tier=<full|scoped> 与 tier_reason=<单行原因>；
// 若给出 --plan-out，写出结构化 JSON 计划（schema: fl-ci-tier/1）。

import { spawnSync } from 'node:child_process';
import { appendFileSync, existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { resolveExecutable } from '../conformance/reference/proc.mjs';

export const TIER_PLAN_SCHEMA = 'fl-ci-tier/1';
const DEFAULT_REPO = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const SUITES = Object.freeze(['smoke', 'features', 'dict']);

/** 纯文档与非渲染元信息路径：不增加受影响格子，但仍须执行全部 G7 关键回归。 */
export const DOC_ONLY_PATTERNS = Object.freeze([
  /^(README|CONTRIBUTING|GOVERNANCE|CLAUDE|AGENTS|CODE_OF_CONDUCT|LICENSE|THIRD_PARTY_NOTICES)(\.md)?$/,
  /^docs\//,
  /^\.github\/(CODEOWNERS|ISSUE_TEMPLATE\/|PULL_REQUEST_TEMPLATE\.md|dependabot\.yml)$/,
  /^conformance\/hosts\/.+\.md$/,
  /^bindings\/flutter\/.+\.md$/,
  /^crates\/[^/]+\/README\.md$/,
]);

/** 共享 / 全局影响路径：一旦命中必须回退全矩阵。 */
export const SHARED_PATH_PATTERNS = Object.freeze([
  /^crates\/(?!fl_engine\/tests\/corpus\/[^/]+\.html$)/,
  /^third_party\//,
  /^Cargo\.(toml|lock)$/,
  /^clippy\.toml$/,
  /^rust-toolchain(\.toml)?$/,
  /^\.cargo\//,
  /^\.gitattributes$/,
  /^conformance\/(fonts|reference)\//,
  /^conformance\/(matrix\.toml|scripts\.toml|dictionaries\.toml|ratchet\.json|critical_regressions\.toml|divergences\.toml|ui_locales\.txt|dict_formats\.txt)$/,
  /^conformance\/corpus\/wpt\/(wpt\.toml|.+\.mjs)$/,
  /^\.github\/(workflows|actions)\//,
  /^tools\/(ci_tier|preverify|local_gate|unit_status|auto_gate|gate_policy)/,
]);

const CORPUS_CASE_RE = /^conformance\/corpus\/(smoke|features|dict)\/(.+\.html)$/;
const WPT_HTML_RE = /^conformance\/corpus\/wpt\/(.+\.html)$/;
const REGRESSION_HTML_RE = /^crates\/fl_engine\/tests\/corpus\/([^/]+\.html)$/;

/** 按 UTF-16 码元排序，避免区域设置差异。 @param {string} a @param {string} b @returns {number} */
function byCodeUnit(a, b) {
  if (a === b) return 0;
  return a < b ? -1 : 1;
}

/** @param {Iterable<string>} items @returns {string[]} */
function sortedUnique(items) {
  return [...new Set(items)].sort(byCodeUnit);
}

/**
 * 解析 `conformance/scripts.toml` 已登记的全部文字 id（与 Rust runner.rs 一致）。
 * @param {string} tomlText
 * @returns {Set<string>}
 */
export function parseRegisteredScripts(tomlText) {
  /** @type {Set<string>} */
  const scripts = new Set();
  for (const rawLine of tomlText.split(/\r?\n/)) {
    const line = rawLine.trim();
    const m = /^\[scripts\.([A-Za-z0-9_-]+)\]$/.exec(line);
    if (m) scripts.add(m[1]);
  }
  return scripts;
}

/**
 * 解析 `conformance/critical_regressions.toml` 中登记的全部关键 L2 / L3 条目。
 * @param {string} tomlText
 * @returns {Array<{ id: string, category: string, level: 'L2'|'L3', group: string, case_id: string, variants: string[], status: string }>}
 */
export function parseCriticalManifest(tomlText) {
  /** @type {Array<any>} */
  const entries = [];
  /** @type {any} */
  let current = null;
  let inVariants = false;

  const stripComment = (line) => {
    let inStr = false;
    let esc = false;
    for (let i = 0; i < line.length; i++) {
      const ch = line[i];
      if (esc) {
        esc = false;
        continue;
      }
      if (ch === '\\' && inStr) {
        esc = true;
        continue;
      }
      if (ch === '"') {
        inStr = !inStr;
        continue;
      }
      if (ch === '#' && !inStr) return line.slice(0, i);
    }
    return line;
  };

  for (const rawLine of tomlText.split(/\r?\n/)) {
    const line = stripComment(rawLine).trim();
    if (!line) continue;
    if (line === '[[entries]]') {
      if (current) entries.push(current);
      current = { id: '', category: '', level: '', group: '', case_id: '', variants: [], status: '' };
      inVariants = false;
      continue;
    }
    if (line.startsWith('[')) {
      if (current) {
        entries.push(current);
        current = null;
      }
      inVariants = false;
      continue;
    }
    if (!current) continue;

    if (inVariants) {
      for (const m of line.matchAll(/"([^"]+)"/g)) current.variants.push(m[1]);
      if (line.includes(']')) inVariants = false;
      continue;
    }

    const eq = line.indexOf('=');
    if (eq < 0) continue;
    const key = line.slice(0, eq).trim();
    const val = line.slice(eq + 1).trim();
    if (key === 'variants') {
      for (const m of val.matchAll(/"([^"]+)"/g)) current.variants.push(m[1]);
      if (!val.includes(']')) inVariants = true;
    } else if (['id', 'category', 'level', 'group', 'case_id', 'status'].includes(key)) {
      const strMatch = /^"((?:\\.|[^"\\])*)"$/.exec(val);
      if (strMatch) current[key] = JSON.parse(`"${strMatch[1]}"`);
    }
  }
  if (current) entries.push(current);
  return entries;
}

/**
 * 解析 `conformance/corpus/wpt/wpt.toml`，返回每个 WPT 用例的 id、test、reference 路径。
 * @param {string} tomlText
 * @returns {Array<{ id: string, test: string, reference: string }>}
 */
export function parseWptManifest(tomlText) {
  /** @type {Array<{ id: string, test: string, reference: string }>} */
  const cases = [];
  /** @type {{ id: string, test: string, reference: string } | null} */
  let current = null;
  for (const rawLine of tomlText.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith('#')) continue;
    if (line === '[[cases]]') {
      if (current) cases.push(current);
      current = { id: '', test: '', reference: '' };
      continue;
    }
    if (line.startsWith('[')) {
      if (current) {
        cases.push(current);
        current = null;
      }
      continue;
    }
    if (!current) continue;
    const m = /^(id|test|reference)\s*=\s*"((?:\\.|[^"\\])*)"/.exec(line);
    if (m) current[m[1]] = JSON.parse(`"${m[2]}"`);
  }
  if (current) cases.push(current);
  return cases;
}

/**
 * 提取 HTML 中 `<meta name="fl-features" content="...">` 声明的特性名（与 crates/fl_conformance/src/runner.rs 一致）。
 * @param {string} html
 * @returns {string[]}
 */
export function parseDeclaredFeatures(html) {
  const cleaned = html
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/<script\b[^>]*>[\s\S]*?<\/script>/gi, '')
    .replace(/<style\b[^>]*>[\s\S]*?<\/style>/gi, '');

  /** @type {string[]} */
  const out = [];
  /** @type {Set<string>} */
  const seen = new Set();

  for (const m of cleaned.matchAll(/<meta\b([^>]*?)>/gi)) {
    const body = m[1];
    /** @type {Array<[string, string]>} */
    const attrs = [];
    for (const am of body.matchAll(/([A-Za-z0-9_-]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))/g)) {
      attrs.push([am[1].toLowerCase(), am[2] ?? am[3] ?? am[4] ?? '']);
    }
    const isFl = attrs.some(([k, v]) => k === 'name' && v.trim().toLowerCase() === 'fl-features');
    if (!isFl) continue;
    for (const [k, v] of attrs) {
      if (k !== 'content') continue;
      for (const item of v.split(',')) {
        const feat = item.trim();
        if (feat && !seen.has(feat)) {
          seen.add(feat);
          out.push(feat);
        }
      }
    }
  }
  return out;
}

/**
 * 按与 `crates/fl_conformance/src/runner.rs::case_cells` 相同的规则，把 `(caseId, features)` 映射为格子键列表。
 * @param {string} caseId 相对 `conformance/corpus` 的 POSIX 路径
 * @param {string[]} features
 * @param {Set<string>} scripts
 * @returns {string[]}
 */
export function caseCells(caseId, features, scripts) {
  const parts = caseId.split('/');
  const suite = parts[0];
  const sub = parts[1];
  if (!suite || !sub) throw new Error(`用例路径不在已知套件目录下：${caseId}`);

  let prefix;
  let allowScripts = false;
  if (suite === 'smoke' || suite === 'features' || suite === 'fuzz') {
    prefix = sub;
  } else if (suite === 'dict') {
    prefix = `dict-${sub}`;
    allowScripts = true;
  } else {
    throw new Error(`用例套件不支持格子映射：${caseId}`);
  }

  /** @type {string[]} */
  const out = [];
  /** @type {Set<string>} */
  const seen = new Set();
  for (const raw of features) {
    const f = raw.trim();
    if (!f) continue;
    let key;
    const slash = f.indexOf('/');
    if (slash >= 0) {
      const explicitPrefix = f.slice(0, slash);
      if (explicitPrefix !== prefix && !(allowScripts && scripts.has(explicitPrefix))) {
        throw new Error(`用例 ${caseId} 的特性 ${f} 指向不允许的前缀`);
      }
      key = f;
    } else {
      key = `${prefix}/${f}`;
    }
    if (!seen.has(key)) {
      seen.add(key);
      out.push(key);
    }
  }
  if (!out.length) throw new Error(`用例 ${caseId} 缺少 fl-features 声明`);
  return out;
}

/**
 * 扫描 `conformance/corpus/{smoke,features,dict}`，建立 `caseId <-> cell` 双向索引。
 * @param {string} repoRoot
 * @returns {{ caseToCells: Map<string, string[]>, cellToCases: Map<string, string[]> }}
 */
export function buildCorpusCellIndex(repoRoot = DEFAULT_REPO) {
  const confDir = join(repoRoot, 'conformance');
  const corpusDir = join(confDir, 'corpus');
  const scripts = parseRegisteredScripts(readFileSync(join(confDir, 'scripts.toml'), 'utf8'));

  /** @type {Map<string, string[]>} */
  const caseToCells = new Map();
  /** @type {Map<string, string[]>} */
  const cellToCases = new Map();

  const walk = (dir) => {
    if (!existsSync(dir)) return;
    for (const name of readdirSync(dir).sort(byCodeUnit)) {
      const full = join(dir, name);
      if (statSync(full).isDirectory()) {
        walk(full);
      } else if (name.endsWith('.html')) {
        const caseId = relative(corpusDir, full).split(sep).join('/');
        const html = readFileSync(full, 'utf8');
        const cells = caseCells(caseId, parseDeclaredFeatures(html), scripts);
        caseToCells.set(caseId, cells);
        for (const cell of cells) {
          let list = cellToCases.get(cell);
          if (!list) {
            list = [];
            cellToCases.set(cell, list);
          }
          list.push(caseId);
        }
      }
    }
  };
  for (const suite of SUITES) walk(join(corpusDir, suite));
  return { caseToCells, cellToCases };
}

/**
 * 计算分层执行计划（失败关闭）。
 * @param {string[] | null} changedFiles 变更路径列表（POSIX 相对仓库根）；null 表示 --all / 无法获取差异
 * @param {string} [repoRoot]
 * @returns {{
 *   schema: string,
 *   tier: 'full' | 'scoped',
 *   reason: string,
 *   changed_files: string[],
 *   affected_cells: string[],
 *   required_cells: string[],
 *   corpus_cases: string[],
 *   regression_cases: string[],
 *   wpt_cases: string[],
 *   critical_entry_count: number,
 * }}
 */
export function planCiTier(changedFiles, repoRoot = DEFAULT_REPO) {
  const confDir = join(repoRoot, 'conformance');
  const criticalEntries = parseCriticalManifest(readFileSync(join(confDir, 'critical_regressions.toml'), 'utf8'));
  const wptCases = parseWptManifest(readFileSync(join(confDir, 'corpus/wpt/wpt.toml'), 'utf8'));

  const makeFull = (reason, files) => ({
    schema: TIER_PLAN_SCHEMA,
    tier: /** @type {const} */ ('full'),
    reason,
    changed_files: files,
    affected_cells: [],
    required_cells: [],
    corpus_cases: [],
    regression_cases: [],
    wpt_cases: [],
    critical_entry_count: criticalEntries.length,
  });

  if (changedFiles === null) {
    return makeFull('非 PR 事件、显式 --all 或无法读取差异，执行全矩阵', []);
  }

  const normalized = sortedUnique(changedFiles.map((f) => String(f).replace(/\\/g, '/').replace(/^\.\//, '')).filter(Boolean));
  if (normalized.length === 0) {
    return makeFull('变更文件列表为空（影响未知），回退全矩阵', []);
  }

  /** @type {string[]} */
  const changedCorpusIds = [];
  /** @type {string[]} */
  const changedWptPaths = [];
  /** @type {string[]} */
  const changedRegressionIds = [];

  for (const file of normalized) {
    if (SHARED_PATH_PATTERNS.some((re) => re.test(file))) {
      return makeFull(`触及共享路径 ${file}，回退全矩阵`, normalized);
    }

    const corpusMatch = CORPUS_CASE_RE.exec(file);
    if (corpusMatch) {
      if (!existsSync(join(repoRoot, file))) {
        return makeFull(`语料用例已删除或移动（${file}），回退全矩阵`, normalized);
      }
      changedCorpusIds.push(`${corpusMatch[1]}/${corpusMatch[2]}`);
      continue;
    }

    const wptMatch = WPT_HTML_RE.exec(file);
    if (wptMatch) {
      if (!existsSync(join(repoRoot, file))) {
        return makeFull(`WPT 用例已删除或移动（${file}），回退全矩阵`, normalized);
      }
      changedWptPaths.push(wptMatch[1]);
      continue;
    }

    const regMatch = REGRESSION_HTML_RE.exec(file);
    if (regMatch) {
      if (!existsSync(join(repoRoot, file))) {
        return makeFull(`引擎回归用例已删除或移动（${file}），回退全矩阵`, normalized);
      }
      changedRegressionIds.push(regMatch[1]);
      continue;
    }

    if (DOC_ONLY_PATTERNS.some((re) => re.test(file))) {
      continue;
    }

    return makeFull(`触及影响范围未知的路径 ${file}，回退全矩阵`, normalized);
  }

  const { caseToCells, cellToCases } = buildCorpusCellIndex(repoRoot);

  /** @type {Set<string>} */
  const affectedCells = new Set();
  for (const cid of changedCorpusIds) {
    const cells = caseToCells.get(cid);
    if (!cells || !cells.length) {
      return makeFull(`语料用例 ${cid} 无法映射守卫格子，回退全矩阵`, normalized);
    }
    for (const c of cells) affectedCells.add(c);
  }

  /** @type {Set<string>} */
  const affectedWptIds = new Set();
  for (const relPath of changedWptPaths) {
    const hits = wptCases.filter((c) => c.test === relPath || c.reference === relPath);
    if (!hits.length) {
      return makeFull(`WPT 页面 ${relPath} 未在 wpt.toml 中登记，回退全矩阵`, normalized);
    }
    for (const h of hits) affectedWptIds.add(h.id);
  }

  // 并入全部 G7 关键回归用例（L2 + L3，含 pass 与 unpassed 单列项，一个不漏）
  /** @type {Set<string>} */
  const criticalCorpusCases = new Set();
  /** @type {Set<string>} */
  const regressionCases = new Set(changedRegressionIds);
  /** @type {Set<string>} */
  const selectedWptIds = new Set(affectedWptIds);

  for (const entry of criticalEntries) {
    if (entry.level === 'L3' && entry.group === 'wpt') {
      selectedWptIds.add(entry.case_id);
    } else if (entry.level === 'L2' && entry.group === 'regression') {
      regressionCases.add(entry.case_id);
    } else if (entry.level === 'L2' && SUITES.includes(entry.group)) {
      criticalCorpusCases.add(entry.case_id);
    } else {
      return makeFull(`关键清单条目 ${entry.id} 类型无法映射分层，回退全矩阵`, normalized);
    }
  }

  // 必测格子 = 受影响格子 ∪ 关键语料命中的格子；对每个必测格子闭合其全部语料，保证 Q2 ratchet 分母与全量一致。
  /** @type {Set<string>} */
  const requiredCells = new Set(affectedCells);
  for (const cid of criticalCorpusCases) {
    const cells = caseToCells.get(cid);
    if (!cells || !cells.length) {
      return makeFull(`关键语料 ${cid} 无法映射守卫格子，回退全矩阵`, normalized);
    }
    for (const c of cells) requiredCells.add(c);
  }

  /** @type {Set<string>} */
  const corpusCases = new Set([...changedCorpusIds, ...criticalCorpusCases]);
  for (const cell of requiredCells) {
    for (const cid of cellToCases.get(cell) ?? []) corpusCases.add(cid);
  }

  const sortedAffected = sortedUnique(affectedCells);
  const sortedRequired = sortedUnique(requiredCells);
  const sortedCorpus = sortedUnique(corpusCases);
  const sortedReg = sortedUnique(regressionCases);
  const sortedWpt = sortedUnique(selectedWptIds);

  const reason = `受限改动（${normalized.length} 文件）：受影响格子 ${sortedAffected.length} 个、闭合必测格子 ${sortedRequired.length} 个，运行 ${sortedCorpus.length} 语料 + ${sortedReg.length} 回归 + ${sortedWpt.length} WPT（含全部 ${criticalEntries.length} 条 G7 关键回归）`;

  return {
    schema: TIER_PLAN_SCHEMA,
    tier: 'scoped',
    reason,
    changed_files: normalized,
    affected_cells: sortedAffected,
    required_cells: sortedRequired,
    corpus_cases: sortedCorpus,
    regression_cases: sortedReg,
    wpt_cases: sortedWpt,
    critical_entry_count: criticalEntries.length,
  };
}

/**
 * 读取相对指定 git ref 的改动与未跟踪文件（供 preverify.mjs 本机分层预检使用）。
 * @param {string} baseRef
 * @param {string} [repoRoot]
 * @returns {string[] | null}
 */
export function gitChangedFilesSince(baseRef, repoRoot = DEFAULT_REPO) {
  const git = resolveExecutable('git');
  const mb = spawnSync(git, ['merge-base', baseRef, 'HEAD'], { cwd: repoRoot, encoding: 'utf8' });
  if (mb.status !== 0) return null;
  const baseSha = mb.stdout.trim();
  if (!baseSha) return null;
  const diff = spawnSync(git, ['diff', '--name-only', '-z', baseSha], { cwd: repoRoot, encoding: 'utf8' });
  if (diff.status !== 0) return null;
  const untracked = spawnSync(git, ['ls-files', '-o', '--exclude-standard', '-z'], { cwd: repoRoot, encoding: 'utf8' });
  if (untracked.status !== 0) return null;
  const files = [...diff.stdout.split('\0'), ...untracked.stdout.split('\0')].filter(Boolean);
  return sortedUnique(files);
}

/** @param {string[]} argv */
function parseArgs(argv) {
  /** @type {{ all: boolean, gitBase: string | null, planOut: string | null, repoRoot: string }} */
  const opt = { all: false, gitBase: null, planOut: null, repoRoot: DEFAULT_REPO };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--all') opt.all = true;
    else if (a === '--git-base') opt.gitBase = argv[++i] ?? (() => { throw new Error('--git-base 缺参数'); })();
    else if (a === '--plan-out') opt.planOut = resolve(argv[++i] ?? (() => { throw new Error('--plan-out 缺参数'); })());
    else if (a === '--repo') opt.repoRoot = resolve(argv[++i] ?? (() => { throw new Error('--repo 缺参数'); })());
    else throw new Error(`未知参数：${a}`);
  }
  return opt;
}

function main() {
  const opt = parseArgs(process.argv.slice(2));
  /** @type {string[] | null} */
  let files = null;
  if (opt.all) {
    files = null;
  } else if (opt.gitBase) {
    files = gitChangedFilesSince(opt.gitBase, opt.repoRoot);
  } else {
    try {
      files = readFileSync(0, 'utf8').split('\0').filter(Boolean);
    } catch (e) {
      console.error(`读不出变更文件列表：${e.message}`);
      files = null;
    }
  }

  const plan = planCiTier(files, opt.repoRoot);
  if (opt.planOut) {
    mkdirSync(dirname(opt.planOut), { recursive: true });
    writeFileSync(opt.planOut, JSON.stringify(plan, null, 2) + '\n', 'utf8');
  }

  console.log(`[ci-tier] tier=${plan.tier} — ${plan.reason}`);
  const outLines = `tier=${plan.tier}\ntier_reason=${plan.reason.replace(/\r?\n/g, ' ')}\n`;
  if (process.env.GITHUB_OUTPUT) {
    appendFileSync(process.env.GITHUB_OUTPUT, outLines, 'utf8');
  } else if (!opt.planOut) {
    process.stdout.write(JSON.stringify(plan, null, 2) + '\n');
  }
}

if (resolve(process.argv[1] ?? '') === fileURLToPath(import.meta.url)) {
  try {
    main();
  } catch (e) {
    console.error(e instanceof Error ? e.message : String(e));
    process.exit(2);
  }
}
