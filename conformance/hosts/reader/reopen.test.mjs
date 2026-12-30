import assert from 'node:assert/strict';
import { test } from 'node:test';
import { SCHEMA } from '../../reference/common.mjs';
import { restoredFromDisk } from './anchors.mjs';
import { matchesReopenSource } from './reopen.mjs';

const caseId = 'b02/ch0000/desktop-horizontal';
const variant = 'w1280-h720-dpr1-f16-lhnormal-hor-light-s1';
const engine = 'chromium/test';
const record = { unit: 6, path: '1/2/0', node: 0, offset: 0 };
const point = { ...record, index: record.unit, cp: 0x96e8, visible: true, drawn: true };

/** @param {number} node_index @param {string} text @returns {object} */
function run(node_index, text) {
  const segments = new Intl.Segmenter('und', { granularity: 'grapheme' }).segment(text);
  const clusters = Array.from(segments, ({ index: offset, segment }) => ({
    text: segment, offset, rects: [{ x: 0, y: 10, width: 12, height: 20 }],
  }));
  return { node_index, clusters };
}

/** 标题和目标字相同，短语被内联节点分开。@param {string} a @param {string} b @param {string} tail @returns {any} */
function chapter(a = '旧', b = '新', tail = '声') {
  const blocks = [a, b].map((before, i) => ({
    tag: 'p', path: '1/' + (i + 1), texts: [run(0, before), run(2, tail)],
    children: [{ tag: 'span', path: '1/' + (i + 1) + '/0', texts: [run(0, '雨')] }],
  }));
  return { tag: 'html', path: '', children: [
    { tag: 'head', path: '0' },
    { tag: 'body', path: '1', children: [{ tag: 'h1', path: '1/0', texts: [run(0, '漫步')] }, ...blocks] },
  ] };
}

/** @param {any} liveRoot @param {any} [overrides] @returns {boolean} */
function check(liveRoot, overrides = {}) {
  const ref = { schema: SCHEMA, meta: { case_id: caseId, variant, engine }, root: chapter(), ...overrides };
  return matchesReopenSource(ref, liveRoot, point, caseId, variant, engine);
}

test('同标题、同首码点与同 DOM 偏移不足以证明仍在原来的重复段落', () => {
  assert.ok(restoredFromDisk(record, { total: 8, points: [point], mismatch: false }, 8));
  assert.ok(check(chapter()));
  for (const changed of [chapter('新', '旧'), chapter('旧', '北'), chapter('旧', '新', '后'),
    chapter('南', '北', '后')]) assert.equal(check(changed), false);
});

test('窗口移动或重排不影响判定，注音和新附加的界面节点不替代正文', () => {
  const root = chapter();
  const body = root.children[1];
  const span = body.children[2].children[0];
  span.texts[0].clusters[0].rects = [{ x: 35, y: 70, width: 20, height: 22 }];
  span.children = [{ tag: 'rt', path: '1/2/0/0', texts: [run(0, '雨')] }];
  body.children.push({ tag: 'aside', path: '1/3', texts: [run(0, '雨')] });
  const original = chapter();
  original.children[1].children.push({ tag: 'datalist', path: '1/4', texts: [run(0, '第一版')] });
  body.children.push({ tag: 'datalist', path: '1/4', texts: [run(0, '新版')] });
  assert.ok(check(root, {root: original}));
  span.texts = [];
  assert.equal(check(root), false);
});

test('重复字不能替代缺失、不可见、偏移漂移或首码点不符的目标', () => {
  for (const changed of [{ text: '云' }, { offset: 1 }, { rects: [] }, { rects: [{ width: 0, height: 2 }] }]) {
    const root = chapter();
    Object.assign(root.children[1].children[2].children[0].texts[0].clusters[0], changed);
    assert.equal(check(root), false);
    assert.equal(check(chapter(), { root }), false);
  }
  const root = chapter();
  root.children[1].children[2].children.push(root.children[1].children[2].children[0]);
  assert.equal(check(root), false);
});

test('拒绝无正文、跨章节、错误组合和跨浏览器版本的静态参考', () => {
  for (const change of [{ schema: 'fl-tree/1' }, { root: {} },
    { meta: { case_id: 'b02/ch0001/desktop-horizontal', variant, engine } },
    { meta: { case_id: caseId, variant: 'other', engine } },
    { meta: { case_id: caseId, variant, engine: 'chromium/other' } }]) {
    assert.equal(check(chapter(), change), false);
  }
});

test('同文两处保留书签指定的节点，完整 UTF-16 字素范围在原节点核对', () => {
  const live = chapter('同文', '同文');
  const combining = 'e\u0301';
  const extended = '🧑‍🔬';
  const text = '雨' + combining + extended + '声';
  const [first, second] = live.children[1].children.slice(1);
  for (const block of [first, second]) block.children[0].texts = [run(0, text)];
  const reference = { schema: SCHEMA, meta: { case_id: caseId, variant, engine }, root: structuredClone(live) };
  const known = { ...point, offset: 1 + combining.length, cp: extended.codePointAt(0), extent: extended.length };
  const matches = value => matchesReopenSource(reference, live, value, caseId, variant, engine);
  assert.ok(matches(known));
  assert.ok(matches({ ...known, offset: 1, cp: combining.codePointAt(0), extent: combining.length }));
  for (const wrong of [{ offset: 2, cp: 0x0301, extent: 1 }, { offset: known.offset + 2 },
    { extent: 2 }, { node: 1 }]) assert.equal(matches({ ...known, ...wrong }), false);
  const otherOccurrence = { ...known, path: first.children[0].path };
  const saved = { ...record, offset: known.offset };
  const restore = p => restoredFromDisk(saved, { total: 8, points: [p], mismatch: false }, 8);
  assert.ok(restore(known));
  assert.equal(restore(otherOccurrence), false);
});
