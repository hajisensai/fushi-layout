// common.mjs 的单测（node --test，只用内置模块，不需要浏览器）。
import assert from 'node:assert/strict';
import { resolve } from 'node:path';
import { test } from 'node:test';
import { runInNewContext } from 'node:vm';

import {
  PRIMARY_FONT_ERRORS_JS,
  buildDump,
  buildPrimaryFontErrorsJs,
  matrixCliDefaults,
  matrixSetters,
  matrixVariant,
  outputBase,
  parseCli,
  validateMatrixCli,
} from './common.mjs';

test('行盒主字体：多层无盒容器只遍历一次，文字和生成内容都归属外层行盒', () => {
  const depth = 256;
  let reads = 0;
  const leaf = { nodeType: 3, data: ' ' };
  const element = (level) => ({
    nodeType: 1, tagName: level ? 'SPAN' : 'DIV',
    get childNodes() {
      ++reads;
      return [level === depth ? leaf : element(level + 1)];
    },
  });
  const context = {
    document: { documentElement: element(0), fonts: [{ family: 'Locked', status: 'loaded' }] },
    getComputedStyle: (el, pseudo) => pseudo ? { display: 'inline', fontFamily: 'Locked' } :
      { display: el.tagName === 'DIV' ? 'block' : 'contents', fontFamily: 'serif' },
  };
  const check = (script, expected) => {
    reads = 0;
    assert.deepEqual([...runInNewContext(script, context)], expected);
    assert.equal(reads, depth + 1);
  };
  check(PRIMARY_FONT_ERRORS_JS, []);
  check(buildPrimaryFontErrorsJs(new Map([['/0'.repeat(depth + 1), [['::before', true]]]])), ['div（serif）']);
  leaf.data = 'A';
  check(PRIMARY_FONT_ERRORS_JS, ['div（serif）']);
  for (const text of ['\u00a0', '\u3000']) {
    leaf.data = text;
    check(PRIMARY_FONT_ERRORS_JS, ['div（serif）']);
  }
});

test('两端主字体守卫区分 SVG 绘图、文字和外层 CSS 行盒，按命名空间判断', () => {
  const svg = 'http://www.w3.org/2000/svg';
  const html = 'http://www.w3.org/1999/xhtml';
  const text = { nodeType: 3, data: 'A' };
  const node = (tagName, child, display = 'inline', namespaceURI = svg) => ({
    tagName, nodeType: 1, childNodes: child ? [child] : [], namespaceURI, display, fontFamily: 'serif',
  });
  const graphics = node('g', node('path'));
  const block = (child) => node('svg', child, 'block');
  for (const script of [PRIMARY_FONT_ERRORS_JS, buildPrimaryFontErrorsJs(new Map())]) {
    const errors = (child) => [...runInNewContext(script, {
      document: { documentElement: node('DIV', child, 'block', html), fonts: [] },
      getComputedStyle: (el) => el,
    })];
    assert.deepEqual(errors(block(graphics)), []);
    assert.deepEqual(errors(node('svg', graphics)), ['div（serif）']);
    assert.deepEqual(errors(block(node('text', node('textPath', text), 'block'))), ['textpath（serif）', 'text（serif）']);
    assert.deepEqual(errors(block(node('foreignObject', node('P', text, 'block', html)))), ['p（serif）']);
    assert.deepEqual(errors(node('g', node('SPAN', text, 'inline', html), 'block', html)), ['g（serif）', 'span（serif）']);
  }
});

test('主字体脚本能识别带逗号的引号族名，并按空白模式区分制表符与换行', () => {
  const text = { nodeType: 3, data: '字' };
  const style = { display: 'block', fontFamily: '  "Locked, Regular", serif', whiteSpace: 'normal' };
  const context = {
    document: {
      documentElement: { nodeType: 1, tagName: 'DIV', childNodes: [text] },
      fonts: [{ family: 'Locked, Regular', status: 'loaded' }],
    },
    getComputedStyle: () => style,
  };
  const errors = () => [...runInNewContext(PRIMARY_FONT_ERRORS_JS, context)];
  assert.deepEqual(errors(), []);
  style.fontFamily = "'Missing, Regular', serif";
  assert.deepEqual(errors(), ['div（Missing, Regular）']);
  text.data = ' \t\r\n';
  assert.deepEqual(errors(), []);
  style.whiteSpace = 'pre-line';
  assert.deepEqual(errors(), ['div（Missing, Regular）']);
  text.data = '\t';
  assert.deepEqual(errors(), []);
});

test('两端主字体只解码 CSS 写法，不能剥掉真实引号、首尾空格或命中裸通用族', () => {
  const chromium = buildPrimaryFontErrorsJs(new Map());
  const style = { display: 'block', fontFamily: '' };
  const face = { family: '', status: 'loaded' };
  const context = {
    document: { documentElement: { tagName: 'P', childNodes: [{ nodeType: 3, data: 'A' }] }, fonts: [face] },
    getComputedStyle: () => style,
  };
  for (const [literal, serialized, use, pass] of [
    ['Straße', '"Straße"', 'STRASSE', true],
    ['ΣΟΣ', 'ΣΟΣ', 'σοσ', true],
    ['İ', 'İ', 'i', false],
    ['é', 'é', '"e\u0301"', false],
    ['"Book"', '"\\"Book\\""', '"\\22 Book\\22 "', true],
    ['"Book"', '"\\"Book\\""', 'Book', false],
    [' A ', '" A "', 'A', false],
    ['A', 'A', '" A "', false],
    ['A,B\nC', '"A,B\\a C"', '"A\\2c B\\a C"', true],
    ['Book\\Face', '"Book\\\\Face"', '"Book\\\\Face"', true],
    ['serif', '"serif"', 's\\65 rif', false],
    ['serif', '"serif"', 'SeRiF', false],
    ['serif', '"serif"', 'ſerif', true],
    ['serif', '"serif"', '"SERIF"', true],
  ]) {
    style.fontFamily = use + ', serif';
    for (const [script, family] of [[chromium, literal], [PRIMARY_FONT_ERRORS_JS, serialized]]) {
      face.family = family;
      assert.equal(runInNewContext(script, context).length === 0, pass, family + ' / ' + use);
    }
  }
});

test('parseCli + validateMatrixCli：承接全部 7 个矩阵维度', () => {
  const opt = matrixCliDefaults('/tmp/out');
  parseCli(
    [
      '--viewport',
      '390x844',
      '--dpr',
      '3',
      '--font-size',
      '20',
      '--line-height',
      '1.5',
      '--writing-mode',
      'vertical-rl',
      '--theme',
      'dark',
      '--ui-scale',
      '1.25',
      'a.html',
    ],
    opt,
    matrixSetters(opt),
  );
  validateMatrixCli(opt);
  assert.deepEqual(opt.inputs, [resolve('a.html')]);
  assert.deepEqual(matrixVariant(opt), { vw: 390, vh: 844, variant: 'w390-h844-dpr3-f20-lh1.5-vrl-dark-s1.25' });
});

test('parseCli：未知参数、缺参数、原型链上的键都拒绝', () => {
  const opt = matrixCliDefaults('/tmp/out');
  assert.throws(() => parseCli(['--bogus'], opt, matrixSetters(opt)), /未知参数 --bogus/);
  assert.throws(() => parseCli(['--dpr'], opt, matrixSetters(opt)), /--dpr 缺参数/);
  assert.throws(() => parseCli(['--toString', 'x'], opt, matrixSetters(opt)), /未知参数/);
});

test('validateMatrixCli：非法视口 / DPR / 维度抛错，空输入默认跑冒烟语料', () => {
  const bad = (patch) => () => validateMatrixCli({ ...matrixCliDefaults('/o'), ...patch });
  assert.throws(bad({ viewport: '360' }), /--viewport/);
  assert.throws(bad({ viewport: '0x640' }), /--viewport/);
  assert.throws(bad({ dpr: 0 }), /--dpr/);
  assert.throws(bad({ theme: 'neon' }), /--theme/);
  const ok = matrixCliDefaults('/o');
  validateMatrixCli(ok);
  assert.equal(ok.inputs.length, 1);
  assert.match(ok.inputs[0], /corpus[\\/]smoke$/);
});

test('outputBase：越界路径拒绝', () => {
  const out = resolve('/tmp/out');
  assert.equal(outputBase(out, 'smoke/latin/basic.html', 'v'), resolve(out, 'smoke/latin/basic', 'v'));
  assert.throws(() => outputBase(out, '../../x.html', 'v'), /越界/);
  assert.throws(() => outputBase(out, 'a.html', '../../v'), /越界/);
});

test('buildDump：fl-tree/2 结构', () => {
  const d = buildDump({ engine: 'e', caseId: 'c.html', variant: 'v', vw: 1, vh: 2, dpr: 3 }, { path: '' });
  assert.deepEqual(d, {
    schema: 'fl-tree/2',
    meta: { engine: 'e', case_id: 'c.html', variant: 'v', viewport: { width: 1, height: 2 }, device_pixel_ratio: 3 },
    root: { path: '' },
  });
});
