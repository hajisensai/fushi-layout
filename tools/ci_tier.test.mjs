import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  buildCorpusCellIndex,
  parseCriticalManifest,
  planCiTier,
  TIER_PLAN_SCHEMA,
} from './ci_tier.mjs';

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');

test('buildCorpusCellIndex 与 conformance/ratchet.json 的全量 170 格分母精确对齐（×3 核心矩阵）', () => {
  const ratchet = JSON.parse(readFileSync(resolve(REPO_ROOT, 'conformance/ratchet.json'), 'utf8'));
  const { cellToCases } = buildCorpusCellIndex(REPO_ROOT);

  for (const [cell, entry] of Object.entries(ratchet.cells)) {
    const cases = cellToCases.get(cell) ?? [];
    assert.equal(
      cases.length * 3,
      entry.total,
      `格子 ${cell} 的语料闭合数（${cases.length} × 3 = ${cases.length * 3}）应与 ratchet.json 分母 ${entry.total} 一致`,
    );
  }
});

test('共享路径、未知路径、删除用例、空列表与 --all 一律失败关闭回退 full', () => {
  assert.equal(planCiTier(null, REPO_ROOT).tier, 'full');
  assert.equal(planCiTier([], REPO_ROOT).tier, 'full');

  for (const shared of [
    'crates/fl_engine/src/layout.rs',
    'crates/fl_conformance/src/critical.rs',
    'third_party/tiny-skia/src/lib.rs',
    'Cargo.toml',
    'Cargo.lock',
    'conformance/matrix.toml',
    'conformance/ratchet.json',
    'conformance/critical_regressions.toml',
    'conformance/fonts/fonts.json',
    'conformance/reference/extract.mjs',
    'conformance/corpus/wpt/wpt.toml',
    '.github/workflows/ci.yml',
    'tools/ci_tier.mjs',
    'tools/preverify.mjs',
    'unknown/top-level/file.txt',
    'conformance/corpus/smoke/japanese/deleted-case.html',
  ]) {
    const plan = planCiTier([shared], REPO_ROOT);
    assert.equal(plan.tier, 'full', `${shared} 必须回退 full，实际：${plan.reason}`);
  }
});

test('受限语料改动走 scoped：精准包含受影响格子、闭合全格子语料与全部 G7 关键回归', () => {
  const plan = planCiTier(['conformance/corpus/features/japanese/ruby.html'], REPO_ROOT);
  assert.equal(plan.schema, TIER_PLAN_SCHEMA);
  assert.equal(plan.tier, 'scoped');
  assert.ok(plan.affected_cells.includes('japanese/ruby'));
  assert.ok(plan.required_cells.includes('japanese/ruby'));
  assert.ok(plan.corpus_cases.includes('features/japanese/ruby.html'));

  // 全部 G7 关键回归用例必须无一遗漏地包含在计划中
  const critical = parseCriticalManifest(
    readFileSync(resolve(REPO_ROOT, 'conformance/critical_regressions.toml'), 'utf8'),
  );
  assert.equal(plan.critical_entry_count, critical.length);
  for (const e of critical) {
    if (e.level === 'L3') {
      assert.ok(plan.wpt_cases.includes(e.case_id), `scoped 计划漏掉关键 L3 用例：${e.case_id}`);
    } else if (e.group === 'regression') {
      assert.ok(plan.regression_cases.includes(e.case_id), `scoped 计划漏掉关键 L2 回归：${e.case_id}`);
    } else {
      assert.ok(plan.corpus_cases.includes(e.case_id), `scoped 计划漏掉关键 L2 语料：${e.case_id}`);
    }
  }
});

test('纯文档与 WPT 单页改动走 scoped 且仍覆盖全部 G7 关键回归', () => {
  const docsPlan = planCiTier(['docs/conformance.md', 'README.md'], REPO_ROOT);
  assert.equal(docsPlan.tier, 'scoped');
  assert.deepEqual(docsPlan.affected_cells, []);
  assert.ok(docsPlan.required_cells.length > 0, '即使纯文档改动，关键语料对应格子仍纳入必测');
  assert.ok(docsPlan.corpus_cases.length > 0);
  assert.ok(docsPlan.regression_cases.length > 0);
  assert.ok(docsPlan.wpt_cases.length > 0);

  const wptPlan = planCiTier(['conformance/corpus/wpt/css-fonts/font-kerning-01.html'], REPO_ROOT);
  assert.equal(wptPlan.tier, 'scoped');
  assert.ok(wptPlan.wpt_cases.includes('wpt/css-fonts/font-kerning-01'));
});

test('同时改文档与引擎代码时，共享路径优先生效并回退 full', () => {
  const mixed = planCiTier(['README.md', 'crates/fl_engine/src/style.rs'], REPO_ROOT);
  assert.equal(mixed.tier, 'full');
});
