#!/usr/bin/env node
// PR 收尾清理：取消已关闭 / 已合并 PR 还在排队或运行的 CI，再删掉只属于它们的 Actions 缓存。
// 对应 Fushi 的 tool/cleanup_pr_ci.sh（cache-cleanup.yml + merged-pr-cleanup.yml）。
//
// 为什么需要：
// - 合并或关闭 PR 不会取消它的 CI（并发组只在同一 PR 有新提交时取消旧运行），结果没人再看，却继续占托管名额；
// - 缓存按 ref 分桶，refs/pull/<N>/merge 下的缓存在 PR 关闭后再也读不到，GitHub 要等 7 天无访问才回收。
//   全仓配额 10 GB，超额时按 LRU 淘汰，main 上供所有 PR 共用的那一份会先被挤掉。
//
// 与 Fushi 的差别：不按「这次 push 合并了哪些 PR」逐个找，而是对账——凡是不属于任何打开中 PR 的运行和缓存都清掉。
// 本仓库常一次合并几十个 PR（集成 PR 带着其他 PR 的提交进 main），逐提交反查会漏；对账还能覆盖
// 未合并就关闭的 fork PR（它自己的 pull_request 令牌只读，清不了）。
//
// 例外：`codex/full-ci-*` 是维护者专门发起的跨平台验收（ci.yml 的 changes job），合并后仍会被引用（如 #503），
// 不取消；它还要取用的 determinism-full 暂存也留着，跑完后由下一次对账删掉。
//
// 顺序不能反：先列运行 / 缓存，再列打开中的 PR。运行产生时 PR 必已打开，所以后取的名单里没有它，就说明 PR 已关闭；
// 反过来会把两次查询之间新开的 PR 误当成已关闭。
//
// 用法：node tools/pr_cleanup.mjs [--dry-run]
// 环境变量：GITHUB_REPOSITORY（默认 hajisensai/fushi-layout）、GH_TOKEN 或 GITHUB_TOKEN（需要 actions: write、pull-requests: read）。

import { appendFileSync } from 'node:fs';
import { setTimeout as sleep } from 'node:timers/promises';
import { isEntryPoint } from './entry_point.mjs';
import { DEFAULT_REPO, githubApi, resolveGitHubToken, validateRepo } from './unit_status.mjs';

/** 还没结束的运行状态。 */
export const ACTIVE_RUN_STATUSES = Object.freeze(['requested', 'pending', 'waiting', 'queued', 'in_progress']);

/** 清理工作流自身，不取消。 */
export const SELF_WORKFLOW_PATH = '.github/workflows/pr-cleanup.yml';

/** 维护者专门发起的完整验收分支（与 ci.yml changes job 的判据相同），PR 关闭后仍跑完。 */
export const FULL_CI_BRANCH_PREFIX = 'codex/full-ci-';

/** 普通取消对 `if: always()` 的步骤无效，超过这个时间仍没停就强制取消。 */
const FORCE_CANCEL_AFTER_MS = 90_000;
const CANCEL_POLL_MS = 10_000;
const CACHE_QUOTA_MB = 10_240;
const MB = 1024 * 1024;

/**
 * @typedef {{ id: number, event: string, path: string, name: string, headRepo: string | null, headBranch: string | null }} Run
 * @typedef {{ id: number, ref: string, key: string, size: number }} Cache
 * @typedef {{ number: number, headRepo: string | null, headBranch: string }} OpenPull
 * @typedef {(method: string, path: string) => Promise<{ status: number, data: any }>} Api
 */

/**
 * 选出不属于任何打开中 PR 的 PR 运行。push / schedule 等其他事件触发的运行一律不碰；
 * head 仓库已删除（认不出归属）的也不碰。分支名不唯一，必须连同 head 仓库一起比。
 * @param {readonly Run[]} runs
 * @param {readonly OpenPull[]} openPulls
 * @returns {Run[]}
 */
export function leftoverRuns(runs, openPulls) {
  const open = new Set(openPulls.map((p) => `${p.headRepo}\n${p.headBranch}`));
  return runs.filter((r) =>
    r.event === 'pull_request' &&
    r.path !== SELF_WORKFLOW_PATH &&
    r.headRepo !== null &&
    r.headBranch !== null &&
    !r.headBranch.startsWith(FULL_CI_BRANCH_PREFIX) &&
    !open.has(`${r.headRepo}\n${r.headBranch}`));
}

/**
 * 选出只属于已关闭 PR 的缓存（ref 为 refs/pull/<N>/merge 或 /head）；分支与标签上的缓存一律不碰。
 * @param {readonly Cache[]} caches
 * @param {readonly OpenPull[]} openPulls
 * @param {ReadonlySet<number>} [activeRunIds] 仍在运行、没有取消的运行：它们暂存的 determinism-full-<运行编号>-* 不删
 * @returns {Cache[]}
 */
export function leftoverCaches(caches, openPulls, activeRunIds = new Set()) {
  const open = new Set(openPulls.map((p) => p.number));
  return caches.filter((c) => {
    const stash = /^determinism-full-(\d+)-/.exec(c.key);
    if (stash && activeRunIds.has(Number(stash[1]))) return false;
    const m = /^refs\/pull\/([1-9]\d*)\/(?:merge|head)$/.exec(c.ref);
    return m !== null && !open.has(Number(m[1]));
  });
}

/**
 * 分页读取列表接口的全部条目；任何一页失败都抛错，不拿残缺名单去清理。
 * @param {Api} api
 * @param {string} path 不含 per_page / page
 * @param {(data: any) => unknown} pick
 * @returns {Promise<any[]>}
 */
export async function listAll(api, path, pick) {
  const all = [];
  const sep = path.includes('?') ? '&' : '?';
  for (let page = 1; ; page++) {
    const r = await api('GET', `${path}${sep}per_page=100&page=${page}`);
    const batch = r.status < 300 ? pick(r.data) : null;
    if (!Array.isArray(batch)) throw new Error(`读取 ${path} 第 ${page} 页失败：HTTP ${r.status} ${r.data?.message ?? ''}`);
    all.push(...batch);
    if (batch.length < 100) return all;
  }
}

/** @param {Api} api @param {string} repo @returns {Promise<Run[]>} */
async function fetchActiveRuns(api, repo) {
  const lists = await Promise.all(ACTIVE_RUN_STATUSES.map((status) =>
    listAll(api, `/repos/${repo}/actions/runs?status=${status}`, (d) => d?.workflow_runs)));
  // 查询期间状态会变，同一运行可能出现在两份名单里。
  const byId = new Map(lists.flat().map((r) => [r.id, r]));
  return [...byId.values()].map((r) => ({
    id: r.id,
    event: r.event,
    path: r.path,
    name: r.name,
    headRepo: r.head_repository?.full_name ?? null,
    headBranch: r.head_branch ?? null,
  }));
}

/** @param {Api} api @param {string} repo @returns {Promise<Cache[]>} */
async function fetchCaches(api, repo) {
  const list = await listAll(api, `/repos/${repo}/actions/caches`, (d) => d?.actions_caches);
  return list.map((c) => ({ id: c.id, ref: c.ref, key: c.key, size: c.size_in_bytes }));
}

/** @param {Api} api @param {string} repo @returns {Promise<OpenPull[]>} */
async function fetchOpenPulls(api, repo) {
  const list = await listAll(api, `/repos/${repo}/pulls?state=open`, (d) => d);
  return list.map((p) => ({ number: p.number, headRepo: p.head?.repo?.full_name ?? null, headBranch: p.head?.ref }));
}

/**
 * 取消运行并等它们停下，超时的强制取消。取消失败多半是刚好跑完，不算错。
 * @param {Api} api @param {string} repo @param {readonly Run[]} runs
 * @param {{ log: (line: string) => void, wait: (ms: number) => Promise<unknown>, forceAfterMs: number }} opts
 * @returns {Promise<number>} 已请求取消的个数
 */
async function cancelRuns(api, repo, runs, { log, wait, forceAfterMs }) {
  let pending = [];
  for (const run of runs) {
    const r = await api('POST', `/repos/${repo}/actions/runs/${run.id}/cancel`);
    if (r.status < 300) {
      log(`已取消运行 ${run.id}（${run.name}，${run.headRepo}:${run.headBranch}）`);
      pending.push(run.id);
    } else {
      log(`运行 ${run.id} 无法取消（多半已结束）：HTTP ${r.status}`);
    }
  }
  const cancelled = pending.length;
  for (let waited = 0; pending.length > 0 && waited < forceAfterMs; waited += CANCEL_POLL_MS) {
    await wait(CANCEL_POLL_MS);
    const done = await Promise.all(pending.map(async (id) =>
      (await api('GET', `/repos/${repo}/actions/runs/${id}`)).data?.status === 'completed'));
    pending = pending.filter((_, i) => !done[i]);
  }
  for (const id of pending) {
    const r = await api('POST', `/repos/${repo}/actions/runs/${id}/force-cancel`);
    log(r.status < 300 ? `已强制取消运行 ${id}` : `::warning title=强制取消失败::运行 ${id}：HTTP ${r.status}`);
  }
  return cancelled;
}

/**
 * 对账并清理。先取消运行再列缓存，被取消的运行不会在清理之后又写入新缓存。
 * @param {{
 *   api: Api,
 *   repo: string,
 *   dryRun?: boolean,
 *   log?: (line: string) => void,
 *   wait?: (ms: number) => Promise<unknown>,
 *   forceAfterMs?: number,
 * }} opts
 * @returns {Promise<{ cancelled: number, deleted: number, freedBytes: number }>}
 */
export async function cleanup({ api, repo, dryRun = false, log = console.log, wait = sleep, forceAfterMs = FORCE_CANCEL_AFTER_MS }) {
  const runs = await fetchActiveRuns(api, repo);
  const staleRuns = leftoverRuns(runs, await fetchOpenPulls(api, repo));
  let cancelled = 0;
  if (dryRun) for (const r of staleRuns) log(`[演练] 将取消运行 ${r.id}（${r.name}，${r.headRepo}:${r.headBranch}）`);
  else cancelled = await cancelRuns(api, repo, staleRuns, { log, wait, forceAfterMs });

  const caches = await fetchCaches(api, repo);
  const staleIds = new Set(staleRuns.map((r) => r.id));
  const activeRunIds = new Set(runs.map((r) => r.id).filter((id) => !staleIds.has(id)));
  const staleCaches = leftoverCaches(caches, await fetchOpenPulls(api, repo), activeRunIds);
  let deleted = 0;
  let freedBytes = 0;
  for (const c of staleCaches) {
    const label = `${c.ref} ${c.key}（${Math.round(c.size / MB)} MB）`;
    if (dryRun) {
      log(`[演练] 将删除缓存 ${label}`);
      continue;
    }
    const r = await api('DELETE', `/repos/${repo}/actions/caches/${c.id}`);
    // 404：列出之后已被 GitHub 淘汰。
    if (r.status >= 300 && r.status !== 404) {
      log(`::warning title=删除缓存失败::${label}：HTTP ${r.status}`);
      continue;
    }
    log(`已删除缓存 ${label}`);
    deleted += 1;
    freedBytes += c.size;
  }

  const usedMb = Math.round((caches.reduce((n, c) => n + c.size, 0) - freedBytes) / MB);
  if (usedMb > CACHE_QUOTA_MB) log(`::warning title=Actions 缓存超额::${usedMb} MB > ${CACHE_QUOTA_MB} MB，GitHub 正在按 LRU 淘汰`);
  const summary = dryRun
    ? `演练：${staleRuns.length} 个遗留运行、${staleCaches.length} 份遗留缓存（${Math.round(staleCaches.reduce((n, c) => n + c.size, 0) / MB)} MB）；当前缓存 ${usedMb} MB`
    : `取消 ${cancelled} 个遗留运行，删除 ${deleted} 份遗留缓存（${Math.round(freedBytes / MB)} MB）；剩余缓存 ${usedMb} MB / ${CACHE_QUOTA_MB} MB`;
  log(summary);
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${summary}\n`);
  return { cancelled, deleted, freedBytes };
}

/** @param {string[]} argv @returns {Promise<number>} */
async function main(argv) {
  const unknown = argv.filter((a) => a !== '--dry-run');
  if (unknown.length > 0) {
    console.error(`未知参数：${unknown.join(' ')}（只支持 --dry-run）`);
    return 64;
  }
  const repo = validateRepo(process.env.GITHUB_REPOSITORY || DEFAULT_REPO);
  const token = resolveGitHubToken();
  if (!token) {
    console.error('缺少 GitHub 令牌（GH_TOKEN / GITHUB_TOKEN 或 gh auth login）');
    return 2;
  }
  await cleanup({ api: (method, path) => githubApi(token, method, path), repo, dryRun: argv.includes('--dry-run') });
  return 0;
}

if (isEntryPoint(import.meta.url)) {
  main(process.argv.slice(2)).then(
    (code) => { process.exitCode = code; },
    (e) => { console.error(e); process.exitCode = 1; },
  );
}
