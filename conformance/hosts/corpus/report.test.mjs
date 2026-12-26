import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, linkSync, mkdtempSync, mkdirSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { aggregate, visibleRuns, breaks, manifestPath, publicSummary, sameCaseId } from './report.mjs';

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

test('转储和断点的 case_id 必须是非空白字符串，按原值匹配', () => {
  for (const id of [undefined, null, 0, '', ' ', '\t\r\n', '\u3000', '\u00a0\ufeff']) {
    assert.equal(sameCaseId(id, id), false);
  }
  for (const id of ['0', 'external/sample-01234567.html', ' 章节 甲 /正文.html ']) {
    assert.equal(sameCaseId(id, id), true);
    assert.equal(sameCaseId(id, id + ' '), false);
    assert.equal(sameCaseId(' ' + id, id), false);
  }
});

test('不同文档不能重复使用同一参考转储凑足组内或跨组样本数', () => {
  const first = { id: 'a', samples: { v: { reference: 'ref/a.json', actual: 'out/a.json' } } };
  const second = { ...first, id: 'b' };
  const one = { minimum: 1, variants: ['v'], documents: [first] };
  const alias = { id: 'c', samples: { v: { reference: 'ref\\a.json', actual: 'out/c.json' } } };
  for (const groups of [
    [{ ...one, minimum: 2, documents: [first, second] }],
    [one, { ...one, documents: [alias] }],
  ]) {
    assert.throws(() => aggregate({ ...plan, groups }, () => ok), /输入或证据无效/);
  }
});

test('同一参考文件的硬链接不能重复计数，独立文件不按内容合并', t => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'fl-corpus-')));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const original = join(root, 'a.json');
  writeFileSync(original, '{}');
  linkSync(original, join(root, 'link.json'));
  copyFileSync(original, join(root, 'copy.json'));
  const documents = ['a.json', 'copy.json'].map((reference, i) => ({
    id: String(i), samples: { v: { reference } },
  }));
  const data = { ...plan, groups: [{ minimum: 2, variants: ['v'], documents }] };
  const report = aggregate(data, () => ok, root);
  assert.equal(report.q1.pass, 2);
  assert.ok(!JSON.stringify(report).includes(root));
  documents[1].samples.v.reference = 'link.json';
  assert.throws(() => aggregate(data, () => ok, root), /输入或证据无效/);
});

test('不同参考转储可分别计数，重复读取失败仍逐变体记错', () => {
  const documents = ['a', 'b'].map(id => ({ id, samples: {
    one: { reference: 'ref/' + id + '.json' }, two: { reference: 'missing.json' },
  } }));
  const data = { ...plan, groups: [{ ...group, documents, minimum: 2 }] };
  const result = aggregate(data, (sample, variant) => {
    if (variant === 'two') throw new Error('missing');
    return ok;
  });
  assert.equal(result.documents, 2);
  assert.equal(result.errors, 2);
  assert.equal(result.q1.unverified, 2);
  assert.equal(result.groups[0].insufficient, false);
  assert.ok(!JSON.stringify(result).includes('ref/'));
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
