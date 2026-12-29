import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { formatVariantId, MATRIX_DEFAULTS } from '../../reference/matrix_inject.mjs';
import { stepVariantId } from '../../reference/steps.mjs';
import { aggregate, visibleRuns, breaks, manifestPath, publicSummary, validateVariant } from './report.mjs';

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

test('可见文本拼接相同也要区分字素拆分、合并和边界漂移', () => {
  const box = (texts) => ({ path: '1', texts: [{ node_index: 2,
    clusters: texts.map(text => ({ text, rects: [{ width: 0 }] })),
  }] });
  for (const [left, right] of [
    [['e\u0301'], ['e', '\u0301']],
    [['\r\n'], ['\r', '\n']],
    [['👩‍💻'], ['👩', '\u200d', '💻']],
    [['甲', '乙丙'], ['甲乙', '丙']],
  ]) {
    assert.deepEqual(visibleRuns(box(left)), visibleRuns(box(right)));
    assert.notDeepEqual(visibleRuns(box(left), { preserveClusters: true }),
      visibleRuns(box(right), { preserveClusters: true }));
  }
});

test('可见字素按有无矩形取舍，保留零宽换行和空白，多矩形只计一次', () => {
  const box = { path: '1', texts: [{ node_index: 2, clusters: [
    { text: ' ', rects: [{}] }, { text: '隐', rects: [] }, { text: ' ', rects: [] },
    { text: '\n', rects: [{ width: 0 }] }, { text: '\u00ad', rects: [{}, {}] },
  ] }] };
  const collect = () => visibleRuns(box, { preserveClusters: true });
  assert.deepEqual(collect(), [['1', 2, [' ', '\n', '\u00ad']]]);
  box.texts[0].clusters[3].rects = [];
  assert.deepEqual(collect(), [['1', 2, [' ', '\u00ad']]]);
  box.texts[0].clusters = [{ text: '隐', rects: [] }];
  assert.deepEqual(collect(), []);
  box.texts[0].clusters = [{ text: '', rects: [{}] }];
  assert.throws(collect, /输入或证据无效/);
});

test('段数相同但断行位置不同，缺失、重复及隐藏锚点均不能放行', () => {
  const tree = { root: { path: '1', texts: [{ node_index: 0, clusters:
    [0, 1, 2, 3].map(offset => ({ offset, rects: offset === 3 ? [] : [{ width: 8, height: 16 }] })) }] } };
  const starts = offsets => breaks(offsets.map(offset => ['1', 0, offset]), tree);
  assert.notDeepEqual(starts([0, 1]), starts([0, 2]));
  for (const bad of [[], [0, 0], [0, 3], [0, 4]]) assert.throws(() => starts(bad));
});

test('标准组合和交互步要求转储视口与像素比符合组合编号', () => {
  const base = { ...MATRIX_DEFAULTS, vw: 380, vh: 640 };
  const vertical = { ...base, dpr: 1.5, writingMode: 'vertical-rl', theme: 'dark',
    fontSize: 17.5, lineHeight: '125%', uiScale: 1.25 };
  for (const [variant, dpr] of [
    [formatVariantId(base), base.dpr],
    [stepVariantId(formatVariantId(vertical), 3), vertical.dpr],
  ]) {
    const viewport = { width: base.vw, height: base.vh };
    const meta = { variant, viewport, device_pixel_ratio: dpr };
    assert.doesNotThrow(() => validateVariant(meta, variant));
    for (const change of [
      { viewport: { ...viewport, width: 360 } },
      { viewport: { ...viewport, height: 641 } },
      { device_pixel_ratio: 1 },
    ]) {
      assert.throws(() => validateVariant({ ...meta, ...change }, variant), /输入或证据无效/);
    }
  }
});

test('宿主自定义组合只比对完整名称，不把类似矩阵的前缀当作视口', () => {
  for (const variant of ['reader/mobile', 'w380-h640-dpr2-preview']) {
    const meta = { variant, viewport: { width: 360, height: 640 }, device_pixel_ratio: 1 };
    assert.doesNotThrow(() => validateVariant(meta, variant));
    assert.throws(() => validateVariant(meta, variant + '-other'), /输入或证据无效/);
  }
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
  for (const invalid of [{ index: 2 }, { minimum: 0 }, { insufficient: true }]) {
    assert.throws(() => publicSummary({ ...data, groups: [{ ...data.groups[0], ...invalid }] }));
  }
});

test('单项结果缺少判定或与其余阶段冲突时按错误计，不让其他文档抵消', () => {
  for (const change of [
    { q0Text: false }, { q1: undefined }, { q1Geometry: false }, { q2: 'true' },
    { q1Geometry: false, q1: null, q2: false }, { q1Geometry: false, q1: false, q2: true },
  ]) {
    const result = aggregate(plan, (_, variant) => variant === 'one' ? { ...ok, ...change } : ok);
    assert.equal(result.errors, 1);
    for (const key of ['q0Text', 'q1Geometry', 'q1', 'q2']) {
      assert.deepEqual(result[key], { pass: 0, fail: 0, unverified: 1 });
    }
  }
});

test('只接受配置的目录写法及其真实目录，不扩大到其他别名或链接条目', t => {
  const temp = mkdtempSync(join(tmpdir(), 'fl-corpus-alias-'));
  t.after(() => rmSync(temp, { recursive: true, force: true }));
  const target = join(temp, 'inputs');
  const alias = join(temp, 'configured');
  const other = join(temp, 'unrelated');
  mkdirSync(target);
  const type = process.platform === 'win32' ? 'junction' : 'dir';
  symlinkSync(target, alias, type);
  symlinkSync(target, other, type);
  const filename = 'proof.local.json';
  const good = join(target, filename);
  writeFileSync(good, '{}');
  const canonical = realpathSync(good);
  assert.equal(manifestPath(join(alias, filename), alias), canonical);
  assert.equal(manifestPath(canonical, alias), canonical);
  assert.throws(() => manifestPath(join(other, filename), alias));
  assert.throws(() => manifestPath(join(alias, filename), realpathSync(target)));
  const external = join(temp, 'external.local.json');
  writeFileSync(external, '{}');
  assert.throws(() => manifestPath(join(alias, '..', 'external.local.json'), alias));
  symlinkSync(temp, join(target, 'escape'), type);
  assert.throws(() => manifestPath(join(alias, 'escape', 'external.local.json'), alias));
  if (process.platform !== 'win32') {
    symlinkSync(external, join(target, 'outside.local.json'));
    symlinkSync(good, join(target, 'inside.local.json'));
    assert.throws(() => manifestPath(join(alias, 'outside.local.json'), alias));
    assert.throws(() => manifestPath(join(alias, 'inside.local.json'), alias));
  }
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
