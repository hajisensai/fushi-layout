import test from 'node:test';
import assert from 'node:assert/strict';
import { aggregate } from '../conformance/hosts/corpus/report.mjs';
import { table, update } from './scoreboard.mjs';

const report = aggregate({ category: 'popup', groups: [
  { minimum: 2, variants: ['v'], documents: [{ id: 'private', samples: { v: 1 } }] },
] }, () => ({ q0Text: true, q1Geometry: true, q1: null, q2: false }));

test('区分缺少证据、失败和样本不足，忽略不在白名单里的字段', () => {
  const out = table([{ ...report, title: 'private' }]);
  assert.ok(out.includes('1 组样本不足'));
  assert.ok(out.includes('1 份 Q1 未验证'));
  assert.ok(!out.includes('private'));
  assert.equal(out.match(/未验证 \|/g).length, 6);
});
test('拒绝重复类别、组和总计不符、数值注入', () => {
  assert.throws(() => table([report, report]));
  assert.throws(() => table([{ ...report, category: 'other' }]));
  assert.throws(() => table([{ ...report, errors: '|abc|' }]));
  assert.throws(() => table([{ ...report, groups: [...report.groups, ...report.groups] }]));
});
test('生成表格幂等且保留区块外的换行', () => {
  const text = 'a\r\n<!-- fl-corpus:start -->\r\n<!-- fl-corpus:end -->\r\nb';
  const next = update(text, [report]);
  assert.equal(update(next, [report]), next);
  assert.ok(next.startsWith('a\r\n') && next.endsWith('\r\nb'));
  assert.throws(() => update(text + text, [report]));
});

test('文档数相符时仍逐阶段核对分组的通过、失败和未验证总计', () => {
  const samples = [
    { q0Text: true, q1Geometry: true, q1: true, q2: true },
    { q0Text: true, q1Geometry: true, q1: false, q2: false },
    { q0Text: false, q1Geometry: false, q1: false, q2: false },
  ];
  const groups = samples.map((v, i) => ({
    minimum: 1, variants: ['v'], documents: [{ id: String(i), samples: { v } }],
  }));
  const data = aggregate({ category: 'reader', groups }, v => v);
  assert.doesNotThrow(() => table([data]));

  // 只在总表的同一阶段转移一份结果，每行计数之和仍等于文档数。
  for (const stage of ['q0Text', 'q1Geometry', 'q1', 'q2']) {
    for (const [from, to] of [['pass', 'fail'], ['pass', 'unverified'], ['fail', 'unverified']]) {
      const counts = { ...data[stage] };
      counts[from]--;
      counts[to]++;
      assert.throws(() => table([{ ...data, [stage]: counts }]), /汇总数据或表格标记无效/,
        `${stage} 的 ${from} → ${to}`);
    }
  }
});
