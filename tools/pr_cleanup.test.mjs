import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { FULL_CI_BRANCH_PREFIX, SELF_WORKFLOW_PATH, cleanup, leftoverCaches, leftoverRuns, listAll } from './pr_cleanup.mjs';

const REPO = 'o/r';

/** @param {Partial<import('./pr_cleanup.mjs').Run>} over */
const run = (over) => ({ id: 1, event: 'pull_request', path: '.github/workflows/ci.yml', name: 'ci', headRepo: REPO, headBranch: 'a', ...over });

test('只选不属于打开中 PR 的 pull_request 运行', () => {
  const open = [{ number: 7, headRepo: REPO, headBranch: 'open' }];
  const runs = [
    run({ id: 1, headBranch: 'closed' }),
    run({ id: 2, headBranch: 'open' }),
    // 别的 fork 上的同名分支不是同一个 PR。
    run({ id: 3, headRepo: 'fork/r', headBranch: 'open' }),
    run({ id: 4, event: 'push', headBranch: 'main' }),
    run({ id: 5, path: SELF_WORKFLOW_PATH, headBranch: 'closed' }),
    run({ id: 6, headRepo: null, headBranch: 'closed' }),
    // 维护者专门发起的完整验收，合并后仍要看结果。
    run({ id: 8, headBranch: 'codex/full-ci-301' }),
  ];
  assert.deepEqual(leftoverRuns(runs, open).map((r) => r.id), [1, 3]);
});

test('只选已关闭 PR 的缓存，分支缓存与打开中的 PR 不动', () => {
  const open = [{ number: 7, headRepo: REPO, headBranch: 'open' }];
  const caches = ['refs/pull/7/merge', 'refs/pull/8/merge', 'refs/heads/main', 'refs/heads/refs/pull/8/merge', 'refs/pull/77/merge', 'refs/pull/9/head']
    .map((ref, id) => ({ id, ref, key: 'k', size: 1 }));
  assert.deepEqual(leftoverCaches(caches, open).map((c) => c.ref), ['refs/pull/8/merge', 'refs/pull/77/merge', 'refs/pull/9/head']);
});

test('仍在运行的完整验收所暂存的全量产物不删，已结束运行的照删', () => {
  const caches = ['determinism-full-30-linux-x86_64-ab', 'determinism-full-31-linux-x86_64-ab', 'v0-rust-rust-30-x']
    .map((key, id) => ({ id, ref: 'refs/pull/8/merge', key, size: 1 }));
  assert.deepEqual(leftoverCaches(caches, [], new Set([30])).map((c) => c.id), [1, 2]);
});

test('完整验收分支的前缀与 ci.yml 一致', () => {
  const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
  assert.ok(ci.includes(`startsWith(github.head_ref, '${FULL_CI_BRANCH_PREFIX}')`));
});

test('列表跨页读全，任何一页失败都抛错', async () => {
  const pages = [Array.from({ length: 100 }, (_, i) => i), [100]];
  const all = await listAll(async (_, path) => ({ status: 200, data: pages[Number(/[?&]page=(\d+)/.exec(path)?.[1]) - 1] }), '/x', (d) => d);
  assert.equal(all.length, 101);
  await assert.rejects(listAll(async () => ({ status: 502, data: null }), '/x', (d) => d), /HTTP 502/);
  await assert.rejects(listAll(async () => ({ status: 200, data: {} }), '/x', (d) => d.missing), /失败/);
});

/**
 * 模拟 GitHub：一个打开中的 PR #7，一个已关闭 PR #8 的运行与缓存。
 * @param {{ stuck?: boolean, pullsStatus?: number }} [opts]
 */
function fakeGitHub({ stuck = false, pullsStatus = 200 } = {}) {
  /** @type {string[]} */
  const calls = [];
  /** @type {import('./pr_cleanup.mjs').Api} */
  const api = async (method, path) => {
    calls.push(`${method} ${path.replace(/[?&](?:per_page|page|state)=\w+/g, '')}`);
    if (path.includes('/pulls')) {
      return { status: pullsStatus, data: pullsStatus === 200 ? [{ number: 7, head: { ref: 'open', repo: { full_name: REPO } } }] : { message: '坏了' } };
    }
    if (method === 'GET' && path.includes('/actions/runs?')) {
      const raw = (/** @type {number} */ id, /** @type {string} */ branch) => ({
        id, event: 'pull_request', path: '.github/workflows/ci.yml', name: 'ci', head_branch: branch, head_repository: { full_name: REPO },
      });
      return { status: 200, data: { workflow_runs: path.includes('status=queued') ? [raw(10, 'closed'), raw(11, 'open')] : [] } };
    }
    if (method === 'GET' && path.includes('/actions/runs/')) return { status: 200, data: { status: stuck ? 'in_progress' : 'completed' } };
    if (method === 'GET' && path.includes('/actions/caches')) {
      return {
        status: 200,
        data: {
          actions_caches: [
            { id: 20, ref: 'refs/pull/8/merge', key: 'old', size_in_bytes: 5 },
            { id: 21, ref: 'refs/pull/7/merge', key: 'live', size_in_bytes: 5 },
            { id: 22, ref: 'refs/heads/main', key: 'main', size_in_bytes: 5 },
          ],
        },
      };
    }
    return { status: 202, data: null };
  };
  return { api, calls, writes: () => calls.filter((c) => !c.startsWith('GET ')) };
}

const quiet = { repo: REPO, log: () => {}, wait: async () => {} };

test('取消遗留运行后再列缓存，且每次都先列对象、后列打开中的 PR', async () => {
  const gh = fakeGitHub();
  assert.deepEqual(await cleanup({ api: gh.api, ...quiet }), { cancelled: 1, deleted: 1, freedBytes: 5 });
  assert.deepEqual(gh.writes(), [`POST /repos/${REPO}/actions/runs/10/cancel`, `DELETE /repos/${REPO}/actions/caches/20`]);
  const at = (/** @type {string} */ part) => gh.calls.findIndex((c) => c.includes(part));
  const pulls = gh.calls.flatMap((c, i) => (c.includes('/pulls') ? [i] : []));
  assert.equal(pulls.length, 2);
  assert.ok(at('status=in_progress') < pulls[0] && pulls[0] < at('/cancel'));
  assert.ok(at('/cancel') < at('/actions/caches') && at('/actions/caches') < pulls[1] && pulls[1] < at('DELETE'));
});

test('普通取消停不下来时强制取消', async () => {
  const gh = fakeGitHub({ stuck: true });
  await cleanup({ api: gh.api, ...quiet, forceAfterMs: 20_000 });
  assert.ok(gh.writes().includes(`POST /repos/${REPO}/actions/runs/10/force-cancel`));
});

test('演练不写任何东西；读不到打开中的 PR 时不清理', async () => {
  const dry = fakeGitHub();
  await cleanup({ api: dry.api, ...quiet, dryRun: true });
  assert.deepEqual(dry.writes(), []);
  const broken = fakeGitHub({ pullsStatus: 500 });
  await assert.rejects(cleanup({ api: broken.api, ...quiet }), /HTTP 500/);
  assert.deepEqual(broken.writes(), []);
});
