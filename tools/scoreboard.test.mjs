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
  assert.throws(() => table([{ ...report, groups: [...report.groups, ...report.groups] }]));
});
test('各项与总计均相符时仍拒绝跨阶段矛盾和不可能的错误数', () => {
  const pass = { pass: 1, fail: 0, unverified: 0 };
  const fail = { pass: 0, fail: 1, unverified: 0 };
  const unknown = { pass: 0, fail: 0, unverified: 1 };
  for (const [q0Text, q1Geometry, q1, q2, errors] of [
    [fail, pass, pass, pass, 0],
    [pass, unknown, unknown, unknown, 0],
    [pass, fail, unknown, fail, 0],
    [unknown, unknown, pass, unknown, 1],
    [pass, fail, fail, pass, 0],
    [unknown, fail, fail, unknown, 1],
    [pass, pass, pass, pass, 1],
    [unknown, unknown, unknown, unknown, 0],
  ]) {
    const counts = { q0Text, q1Geometry, q1, q2 };
    const groups = [{ ...report.groups[0], ...counts }];
    assert.throws(() => table([{ ...report, errors, ...counts, groups }]),
      /汇总数据或表格标记无效/, JSON.stringify({ errors, ...counts }));
  }
});
test('Q2 通过不保证断点一致，分组内的几何失败不能当作缺断点', () => {
  const exact = { q0Text: true, q1Geometry: true, q2: true };
  const failed = { q0Text: true, q1Geometry: false, q1: false, q2: false };
  const groups = [failed, { ...exact, q1: null }, { ...exact, q1: false }].map((v, i) => ({
    minimum: 1, variants: ['v'], documents: [{ id: String(i), samples: { v } }],
  }));
  const data = publicSummary(aggregate({ category: 'reader', groups }, v => v));
  assert.match(table([data]), /1 份 Q1 未验证/);
  // 只交换两组的 Q1 结果，总计不变。
  const [a, b] = data.groups;
  [a.q1, b.q1] = [b.q1, a.q1];
  assert.throws(() => table([data]), /汇总数据或表格标记无效/);
});
test('多变体中失败优先于异常，异常次数可以多于未验证文档数', () => {
  const groups = [{ minimum: 1, variants: ['v', 'w', 'x'], documents: [
    { id: 'a', samples: { v: { q0Text: true, q1Geometry: true, q1: false, q2: false } } },
    { id: 'b', samples: { v: { q0Text: false, q1Geometry: false, q1: false, q2: false } } },
  ] }];
  const data = publicSummary(aggregate({ category: 'reader', groups }, v => v));
  assert.equal(data.errors, 4);
  assert.equal(data.q0Text.unverified, 1);
  assert.equal(data.q1.fail, 2);
  assert.match(table([data]), /4 次输入或工具错误/);
});
test('生成表格幂等且保留区块外的换行', () => {
  const text = 'a\r\n<!-- fl-corpus:start -->\r\n<!-- fl-corpus:end -->\r\nb';
  const next = update(text, [report]);
  assert.equal(update(next, [report]), next);
  assert.ok(next.startsWith('a\r\n') && next.endsWith('\r\nb'));
  assert.throws(() => update(text + text, [report]));
});
