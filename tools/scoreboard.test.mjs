import test from 'node:test';
import assert from 'node:assert/strict';
import { aggregate, publicSummary } from '../conformance/hosts/corpus/report.mjs';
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
  const [first] = report.groups;
  assert.throws(() => table([{ ...report, groups: [first, { ...first, index: 1 }] }]));
});
test('总计一致时仍拒绝分组重复、跳号、乱序、索引缺失或类型错误', () => {
  const groups = [1, 2].map((minimum, i) => ({
    minimum, variants: ['v'], documents: [{ id: String(i), samples: { v: 1 } }],
  }));
  const data = publicSummary(aggregate({ category: 'reader', groups }, () => ({
    q0Text: true, q1Geometry: true, q1: true, q2: true,
  })));
  assert.match(table([data]), /1 组样本不足/);
  const [first, second] = data.groups;
  const missing = { ...second };
  delete missing.index;
  for (const invalid of [
    [first, { ...first }], [second, first], [first, missing],
    [first, { ...second, index: 2 }], [first, { ...second, index: '1' }],
  ]) {
    assert.throws(() => table([{ ...data, groups: invalid }]), /汇总数据或表格标记无效/);
  }
});
test('生成表格幂等且保留区块外的换行', () => {
  const text = 'a\r\n<!-- fl-corpus:start -->\r\n<!-- fl-corpus:end -->\r\nb';
  const next = update(text, [report]);
  assert.equal(update(next, [report]), next);
  assert.ok(next.startsWith('a\r\n') && next.endsWith('\r\nb'));
  assert.throws(() => update(text + text, [report]));
});
