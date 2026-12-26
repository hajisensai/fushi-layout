import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { aggregate, visibleRuns, breaks, manifestPath, publicSummary } from './report.mjs';

const ok = { q0Text: true, q1Geometry: true, q1: true, q2: true };
const group = { minimum: 1, variants: ['one', 'two'],
  documents: [{ id: 'private-id', samples: { one: ok, two: { ...ok, q1: null, q2: false } } }] };
const plan = { category: 'reader', groups: [group] };

test('每个文档只计一次，缺少断点不能通过，报告不含样本标识', () => {
  const result = aggregate(plan, sample => sample);
  assert.equal(result.documents, 1);
  assert.equal(result.q1Geometry.pass, 1);
  assert.equal(result.q1.unverified, 1);
  assert.equal(result.q2.fail, 1);
  assert.ok(!JSON.stringify(result).includes('private-id'));
});

test('缺组合、缺组样本、工具异常和重复文档不能静默通过', () => {
  const result = aggregate({ ...plan, groups: [{ ...group, variants: ['one','missing'] },
    { ...group, documents: [] }] }, () => { throw new Error('private'); });
  assert.equal(result.errors, 2);
  assert.equal(result.q0Text.unverified, 1);
  assert.equal(result.groups[1].insufficient, true);
  assert.ok(!JSON.stringify(result).includes('private'));
  assert.throws(() => aggregate({ ...plan, groups: [group, group] }, sample => sample));
  assert.throws(() => aggregate({ ...plan, groups: [] }, sample => sample));
});

test('正文保留重复和顺序，不计没有矩形的隐藏文字', () => {
  assert.deepEqual(visibleRuns({ path: '' }), []);
  const box = { path: '1', texts: [{ node_index: 2, clusters: [
    { text: 'あ', rects: [{}] }, { text: '隠', rects: [] },
    { text: 'あ', rects: [{}] }, { text: 'い', rects: [{}] },
  ] }], children: [] };
  assert.deepEqual(visibleRuns(box), [['1', 2, 'ああい']]);
  const original = visibleRuns(box);
  box.texts[0].clusters.reverse();
  assert.notDeepEqual(visibleRuns(box), original);
  box.texts[0].clusters.pop();
  assert.notDeepEqual(visibleRuns(box), original);
});

test('段数相同但断行位置不同，缺失、重复及隐藏锚点均不能放行', () => {
  const tree = { root: { path: '1', texts: [{ node_index: 0, clusters:
    [0, 1, 2, 3].map(offset => ({ offset, rects: offset === 3 ? [] : [{}] })) }] } };
  const starts = offsets => breaks(offsets.map(offset => ['1', 0, offset]), tree);
  assert.notDeepEqual(starts([0, 1]), starts([0, 2]));
  for (const bad of [[], [0, 0], [0, 3], [0, 4]]) assert.throws(() => starts(bad));
});

test('清单必须在指定根内，拒绝越界、目录和非本机清单', t => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-corpus-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const root = join(dir, 'inputs');
  mkdirSync(root);
  const good = join(root, 'ok.local.json');
  writeFileSync(good, '{}');
  assert.ok(manifestPath(good, root).endsWith('ok.local.json'));
  const subdir = join(root, 'child');
  mkdirSync(subdir);
  const nested = join(subdir, 'nested.local.json');
  writeFileSync(nested, '{}');
  assert.throws(() => manifestPath(nested, root));
  assert.ok(manifestPath(nested, subdir).endsWith('nested.local.json'));
  const other = join(dir, 'other.local.json');
  writeFileSync(other, '{}');
  const folder = join(root, 'folder.local.json');
  mkdirSync(folder);
  assert.throws(() => manifestPath(other, root));
  assert.throws(() => manifestPath(folder, root));
  assert.throws(() => manifestPath(good, '.'));
  assert.throws(() => manifestPath(join(root, 'ok.json'), root));
  const cli = fileURLToPath(new URL('report.mjs', import.meta.url));
  for (const input of [other, good]) {
    const child = spawnSync(process.execPath, [cli, input, process.execPath], {
      env: { ...process.env, FL_CORPUS_ROOT: root }, encoding: 'utf8', windowsHide: true,
    });
    assert.equal(child.status, 2);
    assert.equal(child.stdout, '');
    assert.ok(!child.stderr.includes(dir));
  }
});

test('报告只允许已知类别和整数，不输出正文、错误消息及额外字段', () => {
  const data = aggregate(plan, sample => sample);
  data.secret = 'private-body';
  data.groups[0].label = 'private-label';
  data.q1.secret = 'private-note';
  assert.ok(!JSON.stringify(publicSummary(data)).includes('private'));
  assert.throws(() => publicSummary({ ...data, category: 'private-label' }));
  assert.throws(() => publicSummary({ ...data, errors: 'private-error' }));
  assert.throws(() => publicSummary({ ...data, documents: -1 }));
});

test('达到抽样下限时缺组合或读取异常仍保留文档分母，不把 19/20 报成 19/19', () => {
  const complete = Array.from({ length: 19 }, (_, i) => ({
    id: String(i), samples: { one: ok, two: ok },
  }));
  for (const samples of [{ one: ok }, { one: null, two: ok }]) {
    const documents = [...complete, { id: 'partial', samples }];
    const data = { ...plan, groups: [{ ...group, minimum: 20, documents }] };
    const result = publicSummary(aggregate(data, sample => {
      if (sample === null) throw new Error('读取异常');
      return sample;
    }));
    assert.equal(result.errors, 1);
    assert.equal(result.groups[0].insufficient, false);
    for (const row of [result, result.groups[0]]) {
      assert.equal(row.documents, 20);
      for (const stage of ['q0Text', 'q1Geometry', 'q1', 'q2']) {
        assert.deepEqual(row[stage], { pass: 19, fail: 0, unverified: 1 });
      }
    }
  }
});

test('抽样不足按组判定，缺测按变体计错，已知失败优先于未验证', () => {
  const groups = [
    { ...group, minimum: 2, documents: [{ id: 'a', samples: { one: ok, two: ok } }] },
    { ...group, minimum: 2, documents: [
      { id: 'b', samples: {} },
      { id: 'c', samples: { two: { ...ok, q1: false } } },
    ] },
  ];
  const result = publicSummary(aggregate({ ...plan, groups }, sample => sample));
  const [short, partial] = result.groups;
  assert.equal(short.insufficient, true);
  assert.equal(short.q1.pass, 1);
  assert.equal(partial.insufficient, false);
  assert.equal(result.errors, 3);
  assert.deepEqual(partial.q1, { pass: 0, fail: 1, unverified: 1 });
  assert.deepEqual(result.q1, { pass: 1, fail: 1, unverified: 1 });
  assert.deepEqual(result.q1Geometry, { pass: 1, fail: 0, unverified: 2 });
});
