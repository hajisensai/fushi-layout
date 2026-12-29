import test from 'node:test';
import assert from 'node:assert/strict';
import { copyFileSync, linkSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { aggregate, validCaseId, validateVariant } from './report.mjs';

const ok = { q0Text: true, q1Geometry: true, q1: true, q2: true };
const plan = { category: 'reader' };

test('转储和断点的 case_id 必须是非空白字符串', () => {
  for (const id of [undefined, null, 0, '', ' ', '\t\r\n', '\u3000', '\u00a0\ufeff']) {
    assert.equal(validCaseId(id), false);
  }
  for (const id of ['0', 'external/sample-01234567.html', ' 章节 甲 /正文.html ']) {
    assert.equal(validCaseId(id), true);
  }
});

test('清单不接受纯空白文档编号或组合编号', () => {
  for (const [id, variant] of [[' ', 'v'], ['d', '\u3000'], ['d', '\n']]) {
    const documents = [{ id, samples: { [variant]: ok } }];
    const groups = [{ minimum: 1, variants: [variant], documents }];
    assert.throws(() => aggregate({ ...plan, groups }, v => v), /输入或证据无效/);
  }
});

test('自定义组合的视口和设备像素比也必须为正且两端相同', () => {
  const variant = 'reader/mobile';
  const viewport = { width: 412, height: 915 };
  const reference = { variant, viewport, device_pixel_ratio: 2.625 };
  assert.doesNotThrow(() => validateVariant({ ...reference }, variant, reference));
  for (const n of [0, -1, Infinity, NaN, '2']) {
    for (const change of [{ device_pixel_ratio: n }, { viewport: { ...viewport, width: n } },
      { viewport: { ...viewport, height: n } }]) {
      assert.throws(() => validateVariant({ ...reference, ...change }, variant), /输入或证据无效/);
    }
  }
  for (const change of [{ device_pixel_ratio: 2 }, { viewport: { ...viewport, width: 411 } },
    { viewport: { ...viewport, height: 914 } }]) {
    assert.throws(() => validateVariant({ ...reference, ...change }, variant, reference), /输入或证据无效/);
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

test('两份独立参考文件不能共用同一被测文件或其硬链接', t => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'fl-corpus-')));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  for (const name of ['a.json', 'b.json', 'actual.json']) writeFileSync(join(root, name), '{}');
  linkSync(join(root, 'actual.json'), join(root, 'alias.json'));
  for (const actual of ['actual.json', 'alias.json']) {
    const documents = [
      { id: 'a', samples: { v: { reference: 'a.json', actual: 'actual.json' } } },
      { id: 'b', samples: { v: { reference: 'b.json', actual } } },
    ];
    const groups = [{ minimum: 2, variants: ['v'], documents }];
    assert.throws(() => aggregate({ ...plan, groups }, () => ok, root), /输入或证据无效/);
  }
});

test('不同参考转储可分别计数，重复读取失败仍逐变体记错', () => {
  const documents = ['a', 'b'].map(id => ({ id, samples: {
    one: { reference: 'ref/' + id + '.json' }, two: { reference: 'missing.json' },
  } }));
  const data = { ...plan, groups: [{ minimum: 2, variants: ['one', 'two'], documents }] };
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
