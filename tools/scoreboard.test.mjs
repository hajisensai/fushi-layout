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
  assert.ok(out.includes('1 份 Q1 缺断点证据'));
  assert.ok(!out.includes('private'));
  assert.equal(out.match(/无诊断样本 \|/g).length, 5);
});
test('诊断全过或报告自称验收通过时，切换验收仍为未验证', () => {
  const pass = aggregate({ category: 'popup', groups: [
    { minimum: 1, variants: ['v'], documents: [{ id: 'private', samples: { v: 1 } }] },
  ] }, () => ({ q0Text: true, q1Geometry: true, q1: true, q2: true }));
  const claimed = { ...pass, v1: 'pass', v4: { pass: 1 }, device: true, accepted: true };
  assert.equal(table([claimed]), table([pass]));
  const rows = table([claimed]).split('\n').slice(3, -1);
  assert.equal(rows.length, 6);
  for (const row of rows) assert.match(row, /^\| [^|]+ \| 未验证 \| 未验证 \| /);
  assert.ok(rows[0].endsWith('| 1 | 1/1 | 1/1 | 1/1 | 1/1 | 仅诊断，不计入切换 |'));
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
    [first, { ...second, insufficient: false }], [{ ...first, insufficient: true }, second],
  ]) {
    assert.throws(() => table([{ ...data, groups: invalid }]), /汇总数据或表格标记无效/);
  }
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
  assert.match(table([data]), /1 份 Q1 缺断点证据/);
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

test('文档数相符时仍逐阶段核对分组的通过、失败和未验证总计', () => {
  const samples = [
    { q0Text: true, q1Geometry: true, q1: true, q2: true },
    { q0Text: true, q1Geometry: true, q1: false, q2: false },
    { q0Text: false, q1Geometry: false, q1: false, q2: false },
  ];
  // 为相邻阶段的通过数和未验证数留出差额。每个负例只破坏总表与分组的一致性。
  const strictFailure = samples[1];
  const geometryFailure = { ...strictFailure, q1Geometry: false };
  const groups = [...samples, geometryFailure].map((v, i) => ({
    minimum: 1, variants: ['v'], documents: [{ id: String(i), samples: { v } }],
  }));
  groups.push(
    { minimum: 1, variants: ['v', 'w', 'x'], documents: [
      { id: 'partial-geometry', samples: { v: geometryFailure } },
    ] },
    { minimum: 1, variants: ['v', 'w'], documents: [
      { id: 'partial-strict', samples: { v: strictFailure } },
    ] },
  );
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
