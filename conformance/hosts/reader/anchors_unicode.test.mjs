import assert from 'node:assert/strict';
import { test } from 'node:test';
import { runInNewContext } from 'node:vm';
import { anchorExpression, compareStudy } from './anchors.mjs';

// 用独立给定的学习单位起点驱动实际页面表达式，记录传给 Range 的边界。
// 浏览器可能为截断的 Range 返回整字矩形，不能只看可见性。
/** @param {{text: string, starts: number[]}[]} sources @param {number[]} [order]
 * @returns {Promise<{ranges: number[][], live: any}>} */
async function probe(sources, order = sources.map((_, i) => i)) {
  const root = { children: [] };
  const parent = { parentElement: root, childNodes: [], closest: () => null };
  root.children.push(parent);
  const nodes = sources.map(({ text }, i) => ({
    textContent: text, parentElement: parent, nodeType: 3,
    compareDocumentPosition: other => parent.childNodes.indexOf(other) > i ? 4 : 2,
  }));
  parent.childNodes = nodes;
  const hits = [], ranges = [], nodeStartOffsets = new Map();
  for (const i of order) {
    nodeStartOffsets.set(nodes[i], hits.length);
    sources[i].starts.forEach((_, remaining) => hits.push({ node: nodes[i], remaining }));
  }
  const window = {
    __flCalls: [],
    fushiStudyUnits: { unitStartOffset: (text, i) => sources.find(s => s.text === text).starts[i] },
    fushiReader: {
      _textIndex: () => ({ total: hits.length }), buildNodeOffsets() {}, nodeStartOffsets,
      textNodeAtCharOffset: i => hits[i] ?? null, charOffsetInRange: i => i >= 0 && i < hits.length,
      restoreToCharOffset() {},
    },
  };
  const document = {
    documentElement: root,
    createRange() {
      let start;
      return {
        setStart(node, offset) { start = [nodes.indexOf(node), offset]; },
        setEnd(node, offset) { assert.equal(nodes.indexOf(node), start[0]); ranges.push([...start, offset]); },
        getClientRects: () => [{ width: 10, height: 10, left: 0, top: 0, right: 10, bottom: 10 }],
      };
    },
  };
  const live = await runInNewContext(anchorExpression(hits.map((_, i) => i)), {
    window, document, innerWidth: 100, innerHeight: 100, requestAnimationFrame: fn => fn(),
    Node: { TEXT_NODE: 3, DOCUMENT_POSITION_FOLLOWING: 4 },
  });
  return { ranges, live: structuredClone(live) };
}

test('页面 Range 覆盖整个字素，保留 UTF-16 原偏移及 RTL 逻辑顺序', async () => {
  const { ranges, live } = await probe([
    { text: 'a\u0301𠀀水', starts: [0, 2, 4] },
    { text: '👩‍🚀灯', starts: [0, 5] },
    { text: 'بِ مَ', starts: [0, 3] },
  ]);
  const expected = [[0, 0, 2], [0, 2, 4], [0, 4, 5], [1, 0, 5], [1, 5, 6], [2, 0, 2], [2, 3, 5]];
  assert.deepEqual(ranges, [...expected, expected[0], expected[3], expected[6], expected[0]]);
  assert.deepEqual(live.points.map(p => [p.node, p.offset, p.offset + p.extent]), expected);
  assert.deepEqual(live.visits, [true, true, true, true]);
});

test('附标、ZWJ、低代理项及非整数偏移不能被取整或顺延为有效定位', async () => {
  for (const [text, offset] of [['a\u0301', 1], ['👩‍🚀', 2], ['👩‍🚀', 3], ['𠀀', 1],
    ['𠀀\u{e0101}', 2], ['ش\u0651\u064e', 2], ['क्ष', 2], ['ক্ষ', 2],
    ['水', 0.5], ['水', null], ['水', undefined], ['\ud800', 0], ['\udc00', 0]]) {
    const { live, ranges } = await probe([{ text, starts: [offset] }]);
    assert.deepEqual(live.points, [null]);
    assert.deepEqual(ranges, []);
  }
});

test('一个学习单位可能含多个字素，Range 只取首字素并保留后续原偏移', async () => {
  const { ranges } = await probe([
    { text: 'سَلام ش\u0651\u064e', starts: [0, 6] },
    { text: 'क्षमा त्र', starts: [0, 6] },
    { text: '𠀀\u{e0101}水', starts: [0, 4] },
  ]);
  assert.deepEqual(ranges.slice(0, 6), [
    [0, 0, 2], [0, 6, 9], [1, 0, 3], [1, 6, 9], [2, 0, 4], [2, 4, 5],
  ]);
});

test('相同首码点在不同位置仍须按 DOM 顺序命中，禁止交换节点或节点内次序', async () => {
  for (const { live } of [
    await probe([{ text: '水', starts: [0] }, { text: '水', starts: [0] }], [1, 0]),
    await probe([{ text: '水水', starts: [1, 0] }]),
  ]) {
    assert.equal(live.points[1], null);
    assert.ok(live.visits.includes(false));
  }
});

test('引擎只保留首码点、丢失组合附标时不能通过', async () => {
  const { live } = await probe([{ text: 'a\u0301', starts: [0] }]);
  const study = { total: 1, anchors: [[0, 97]] };
  const cluster = { text: 'a\u0301', offset: 0, rects: [{ width: 10, height: 10 }] };
  const root = { tag: 'p', path: '0', texts: [{ node_index: 0, clusters: [cluster] }] };
  assert.equal(compareStudy(study, live, root).pass, true);
  cluster.text = 'a';
  assert.equal(compareStudy(study, live, root).pass, false);
});

test('同一首码点和 UTF-16 长度不能掩盖附标、选择符或 ZWJ 后续字符变化', async () => {
  for (const [original, wrong] of [['a\u0301', 'a\u0300'], ['木\u{e0101}', '木\u{e0100}'], ['👩‍🚀', '👩‍🔬']]) {
    const { live } = await probe([{ text: original, starts: [0] }]);
    const study = { total: 1, anchors: [[0, original.codePointAt(0)]] };
    const cluster = { text: original, offset: 0, rects: [{ width: 10, height: 10 }] };
    const root = { tag: 'p', path: '0', texts: [{ node_index: 0, clusters: [cluster] }] };
    assert.equal(compareStudy(study, live, root).pass, true);
    cluster.text = wrong;
    assert.equal(compareStudy(study, live, root).pass, false);
  }
});
