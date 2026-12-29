import assert from 'node:assert/strict';
import { test } from 'node:test';
import { verifyRunPlan } from './conformance_report.mjs';

test('按每个组合的独立步数核对 L1 与 L2，不能用其他组合或同名回归页补齐', () => {
  const id = 'dict/demo.html';
  const expected = [id, 'regression/' + id];
  const scope = { variants: ['a', 'b'], stepCounts: { a: { [id]: 0 }, b: { [id]: 1 } } };
  const frames = [
    ['dict', 'a'], ['regression', 'a'], ['dict', 'b'], ['regression', 'b'], ['interaction', 'b-step1'],
  ];
  const results = frames.flatMap(([group, variant]) => ['L1', 'L2'].map(level => ({
    group, variant, level, id, pass: false,
  })));
  const verify = (rows) => verifyRunPlan({ scope, results: rows }, expected, true);
  verify(results);
  const less = results.slice(0, -1);
  verifyRunPlan({ scope, results: less }, expected, false);
  assert.throws(() => verify(less), /漏跑.*L2.*b-step1/);
  for (const change of [{ variant: 'a-step1' }, { group: 'regression' }, { pass: 0 }]) {
    assert.throws(() => verify([...less, { ...results.at(-1), ...change }]), /意外、重复或无效/);
  }
});

test('组合、词典计划或步数非法时拒绝生成任务', () => {
  const id = 'dict/demo.html';
  const results = [{ level: 'L1', group: 'dict', id, variant: 'a', pass: true }];
  const verify = (stepCounts) => verifyRunPlan({ scope: { variants: ['a'], stepCounts }, results }, [id], false);
  verify({ a: { [id]: 0 } });
  for (const counts of [{}, { b: {} }, { a: [] }, { a: { [id]: 0, old: 1 } }]) {
    assert.throws(() => verify(counts), /交互计划/);
  }
  for (const count of [null, -1, 0.5, '0', 2]) {
    assert.throws(() => verify({ a: { [id]: count } }), /步数无效或超出结果范围/);
  }
});
