// G6 分层计划解析、用例过滤与时长报告辅助函数（供 conformance.mjs 使用并独立单测）。
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

export const TIER_PLAN_SCHEMA = 'fl-ci-tier/1';
export const TIMING_SCHEMA = 'fl-conformance-timing/1';

/**
 * 读取并校验 `tools/ci_tier.mjs` 生成的 `fl-ci-tier/1` 分层计划；未传路径时返回 null。
 * @param {string | null | undefined} path
 * @returns {{
 *   schema: string,
 *   tier: 'full' | 'scoped',
 *   reason: string,
 *   affected_cells: string[],
 *   required_cells: string[],
 *   corpus_cases: string[],
 *   regression_cases: string[],
 *   wpt_cases: string[],
 * } | null}
 */
export function loadTierPlan(path) {
  if (!path) return null;
  const raw = JSON.parse(readFileSync(path, 'utf8'));
  return validateTierPlan(raw);
}

/**
 * 校验内存中的分层计划结构（失败关闭）。
 * @param {unknown} raw
 */
export function validateTierPlan(raw) {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    throw new Error('分层计划须为 JSON 对象');
  }
  const p = /** @type {any} */ (raw);
  if (p.schema !== TIER_PLAN_SCHEMA) {
    throw new Error(`不支持的分层计划版本：${String(p.schema)}（期望 ${TIER_PLAN_SCHEMA}）`);
  }
  if (p.tier !== 'full' && p.tier !== 'scoped') {
    throw new Error(`非法的 tier 取值：${String(p.tier)}（仅支持 full / scoped）`);
  }
  const strList = (val, name) => {
    if (!Array.isArray(val) || !val.every((x) => typeof x === 'string' && x.length > 0)) {
      throw new Error(`分层计划字段 ${name} 须为非空字符串数组`);
    }
    return val;
  };
  const plan = {
    schema: p.schema,
    tier: /** @type {'full'|'scoped'} */ (p.tier),
    reason: typeof p.reason === 'string' ? p.reason : '',
    affected_cells: strList(p.affected_cells ?? [], 'affected_cells'),
    required_cells: strList(p.required_cells ?? [], 'required_cells'),
    corpus_cases: strList(p.corpus_cases ?? [], 'corpus_cases'),
    regression_cases: strList(p.regression_cases ?? [], 'regression_cases'),
    wpt_cases: strList(p.wpt_cases ?? [], 'wpt_cases'),
  };
  if (plan.tier === 'scoped') {
    if (!plan.corpus_cases.length && !plan.regression_cases.length && !plan.wpt_cases.length) {
      throw new Error('scoped 分层计划不得为空，必须包含受影响格子或 G7 关键回归用例');
    }
  }
  return plan;
}

/**
 * 按分层计划过滤 `groups`（corpus / regression）与 WPT 用例列表；任何计划用例缺失时直接抛错。
 * @param {{
 *   groups: Array<{ name: string, root: string, inputs: string[], cases: string[], reference: string, out: string }>,
 *   wpt: Array<{ id: string, test: string, reference: string, match_type: string }>,
 *   plan: ReturnType<typeof validateTierPlan> | null,
 * }} params
 */
export function applyTierPlan({ groups, wpt, plan }) {
  if (!plan || plan.tier === 'full') {
    return { groups, wpt, scoped: false };
  }
  const nextGroups = [];
  for (const g of groups) {
    const wanted = g.name === 'corpus' ? plan.corpus_cases : plan.regression_cases;
    const discovered = new Set(g.cases);
    const missing = wanted.filter((id) => !discovered.has(id));
    if (missing.length) {
      throw new Error(`分层计划引用的 ${g.name} 用例不存在：${missing.slice(0, 5).join('、')}`);
    }
    if (!wanted.length) continue;
    nextGroups.push({
      ...g,
      cases: [...wanted],
      inputs: wanted.map((id) => join(g.root, id)),
    });
  }
  const wptById = new Map(wpt.map((c) => [c.id, c]));
  const missingWpt = plan.wpt_cases.filter((id) => !wptById.has(id));
  if (missingWpt.length) {
    throw new Error(`分层计划引用的 WPT 用例不存在：${missingWpt.slice(0, 5).join('、')}`);
  }
  const nextWpt = plan.wpt_cases.map((id) => wptById.get(id));
  return { groups: nextGroups, wpt: nextWpt, scoped: true };
}

/**
 * 构造 `fl-conformance batch` 的参数列表：
 * - full 模式：覆盖全部 SUITES 并传 `--baseline`（保留全量 170 格基线初始化）；
 * - scoped 模式：仅传入计划的语料文件作为 `--scope`，不传 `--baseline`（仅汇总实测格子，供 `ratchet check --subset` 核对）。
 * @param {{
 *   corpusDir: string,
 *   referenceDir: string,
 *   actualDir: string,
 *   variants: Array<{ id: string }>,
 *   suites: string[],
 *   baselinePath: string,
 *   ratchetOut: string,
 *   reportOut: string,
 *   plan: ReturnType<typeof validateTierPlan> | null,
 * }} params
 * @returns {string[]}
 */
export function buildBatchArgs({
  corpusDir,
  referenceDir,
  actualDir,
  variants,
  suites,
  baselinePath,
  ratchetOut,
  reportOut,
  plan,
}) {
  const args = ['batch', corpusDir, referenceDir, actualDir];
  for (const v of variants) args.push('--variant', v.id);
  if (plan && plan.tier === 'scoped') {
    for (const id of plan.corpus_cases) args.push('--scope', join(corpusDir, id));
  } else {
    for (const s of suites) args.push('--scope', join(corpusDir, s));
    args.push('--baseline', baselinePath);
  }
  args.push('--ratchet-out', ratchetOut, '--report-out', reportOut);
  return args;
}

/**
 * 渲染时序统计 Markdown 小节，追加到 `engine-summary.md` 便于 CI 追踪时长。
 * @param {{
 *   tier: string,
 *   tier_reason?: string,
 *   matrix: string,
 *   stages: { extract_ms: number, render_compare_ms: number, batch_ms: number, total_ms: number },
 *   variants: Array<{ id: string, duration_ms: number, checks: number }>,
 * }} timing
 * @returns {string}
 */
export function formatTimingMarkdown(timing) {
  const fmt = (ms) => `${(ms / 1000).toFixed(2)} s`;
  const lines = [
    '',
    '## 执行分层与时长记录（G6）',
    '',
    `- 分层模式：\`${timing.tier}\`（矩阵：\`${timing.matrix}\`）${timing.tier_reason ? ` — ${timing.tier_reason}` : ''}`,
    `- 阶段用时：总计 **${fmt(timing.stages.total_ms)}**（参考提取 ${fmt(timing.stages.extract_ms)}，引擎渲染与比对 ${fmt(timing.stages.render_compare_ms)}，L1 批量汇总 ${fmt(timing.stages.batch_ms)}）`,
    '',
    '| 矩阵组合 | 检查项数 | 用时 |',
    '|---|---:|---:|',
  ];
  for (const v of timing.variants) {
    lines.push(`| \`${v.id}\` | ${v.checks} | ${fmt(v.duration_ms)} |`);
  }
  return lines.join('\n') + '\n';
}
