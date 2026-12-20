import { test } from 'node:test';
import assert from 'node:assert/strict';
import { join } from 'node:path';
import {
  applyTierPlan,
  buildBatchArgs,
  formatTimingMarkdown,
  TIER_PLAN_SCHEMA,
  validateTierPlan,
} from './conformance_tier.mjs';

test('validateTierPlan 校验版本、tier 与空 scoped 失败关闭', () => {
  assert.throws(() => validateTierPlan({ schema: 'bad/1', tier: 'full' }), /版本/);
  assert.throws(() => validateTierPlan({ schema: TIER_PLAN_SCHEMA, tier: 'other' }), /tier/);
  assert.throws(
    () =>
      validateTierPlan({
        schema: TIER_PLAN_SCHEMA,
        tier: 'scoped',
        corpus_cases: [],
        regression_cases: [],
        wpt_cases: [],
      }),
    /不得为空/,
  );

  const ok = validateTierPlan({
    schema: TIER_PLAN_SCHEMA,
    tier: 'scoped',
    reason: '单语料',
    affected_cells: ['japanese/ruby'],
    required_cells: ['japanese/ruby'],
    corpus_cases: ['features/japanese/ruby.html'],
    regression_cases: ['breakable-ruby-column-ja.html'],
    wpt_cases: ['wpt/css-ruby/ruby-align-001'],
  });
  assert.equal(ok.tier, 'scoped');
});

test('applyTierPlan 精确过滤用例并在缺失计划用例时失败关闭', () => {
  const groups = [
    {
      name: 'corpus',
      root: '/repo/conformance/corpus',
      inputs: ['/repo/conformance/corpus/smoke'],
      cases: ['smoke/latin/basic.html', 'features/japanese/ruby.html'],
      reference: '/ref',
      out: '/out/engine',
    },
    {
      name: 'regression',
      root: '/repo/crates/fl_engine/tests/corpus',
      inputs: ['/repo/crates/fl_engine/tests/corpus'],
      cases: ['breakable-ruby-column-ja.html', 'other.html'],
      reference: '/ref/reg',
      out: '/out/reg',
    },
  ];
  const wpt = [
    { id: 'wpt/css-ruby/ruby-align-001', test: 'a.html', reference: 'a-ref.html', match_type: 'match' },
    { id: 'wpt/css-fonts/font-kerning-01', test: 'b.html', reference: 'b-ref.html', match_type: 'match' },
  ];

  const scopedPlan = validateTierPlan({
    schema: TIER_PLAN_SCHEMA,
    tier: 'scoped',
    affected_cells: ['japanese/ruby'],
    required_cells: ['japanese/ruby'],
    corpus_cases: ['features/japanese/ruby.html'],
    regression_cases: ['breakable-ruby-column-ja.html'],
    wpt_cases: ['wpt/css-ruby/ruby-align-001'],
  });

  const filtered = applyTierPlan({ groups, wpt, plan: scopedPlan });
  assert.equal(filtered.scoped, true);
  assert.deepEqual(filtered.groups[0].cases, ['features/japanese/ruby.html']);
  assert.deepEqual(filtered.groups[0].inputs, [join('/repo/conformance/corpus', 'features/japanese/ruby.html')]);
  assert.deepEqual(filtered.groups[1].cases, ['breakable-ruby-column-ja.html']);
  assert.deepEqual(filtered.wpt.map((c) => c.id), ['wpt/css-ruby/ruby-align-001']);

  const missingPlan = validateTierPlan({
    schema: TIER_PLAN_SCHEMA,
    tier: 'scoped',
    corpus_cases: ['smoke/latin/not-found.html'],
    regression_cases: [],
    wpt_cases: [],
  });
  assert.throws(() => applyTierPlan({ groups, wpt, plan: missingPlan }), /不存在/);
});

test('buildBatchArgs：full 带 --baseline 扫全套件，scoped 按用例 --scope 不带 --baseline', () => {
  const fullArgs = buildBatchArgs({
    corpusDir: '/c',
    referenceDir: '/r',
    actualDir: '/a',
    variants: [{ id: 'v1' }],
    suites: ['smoke', 'features', 'dict'],
    baselinePath: '/ratchet.json',
    ratchetOut: '/res.json',
    reportOut: '/rep.json',
    plan: null,
  });
  assert.ok(fullArgs.includes('--baseline'));
  assert.ok(fullArgs.includes(join('/c', 'smoke')));

  const scopedPlan = validateTierPlan({
    schema: TIER_PLAN_SCHEMA,
    tier: 'scoped',
    corpus_cases: ['features/japanese/ruby.html'],
    regression_cases: [],
    wpt_cases: [],
  });
  const scopedArgs = buildBatchArgs({
    corpusDir: '/c',
    referenceDir: '/r',
    actualDir: '/a',
    variants: [{ id: 'v1' }],
    suites: ['smoke', 'features', 'dict'],
    baselinePath: '/ratchet.json',
    ratchetOut: '/res.json',
    reportOut: '/rep.json',
    plan: scopedPlan,
  });
  assert.ok(!scopedArgs.includes('--baseline'));
  assert.ok(scopedArgs.includes(join('/c', 'features/japanese/ruby.html')));
});

test('formatTimingMarkdown 输出分层模式、阶段用时与逐组合耗时', () => {
  const md = formatTimingMarkdown({
    tier: 'scoped',
    tier_reason: '仅改单语料',
    matrix: 'core',
    stages: { extract_ms: 1200, render_compare_ms: 3400, batch_ms: 250, total_ms: 4850 },
    variants: [{ id: 'w360-h640-dpr2-f16-lhnormal-hor-light-s1', duration_ms: 1100, checks: 90 }],
  });
  assert.match(md, /执行分层与时长记录（G6）/);
  assert.match(md, /`scoped`/);
  assert.match(md, /4\.85 s/);
  assert.match(md, /1\.10 s/);
});
