import test from 'node:test';
import assert from 'node:assert/strict';
import { breaks, documentBreaks } from './report.mjs';

const visible = { width: 8, height: 16 };

test('一个断点三元组只能对应一个有矩形的字素簇', () => {
  const clusters = [
    { offset: 0, text: '甲', rects: [visible] },
    { offset: 0, text: '乙', rects: [visible] },
    { offset: 2, text: '丙', rects: [visible] },
  ];
  const tree = { root: { path: '1', texts: [{ node_index: 0, clusters }] } };
  assert.throws(() => breaks([['1', 0, 0]], tree), /输入或证据无效/);
  assert.throws(() => breaks([['1', 0, 2], ['1', 0, 0]], tree), /输入或证据无效/);
  // 其他偏移的歧义不影响当前锚点。
  assert.deepEqual(breaks([['1', 0, 2]], tree), [JSON.stringify(['1', 0, 2])]);
});

test('多矩形按一簇计，隐藏簇不计，同偏移的不同路径和节点下标各自独立', () => {
  const run = { node_index: 0, clusters: [
    { offset: 0, rects: [{ width: 0, height: 16 }, visible] },
    { offset: 0, rects: [] },
  ] };
  const tree = { root: {
    path: '1', texts: [run, { ...run, node_index: 1 }],
    children: [{ path: '1/0', texts: [run] }],
  } };
  const starts = [['1', 0, 0], ['1', 1, 0], ['1/0', 0, 0]];
  assert.deepEqual(breaks(starts, tree), starts.map(row => JSON.stringify(row)));
});

test('栏首必须从首行起按阅读顺序选取，不能用两端同样矛盾的记录证明 Q1', () => {
  const clusters = [0, 1, 2, 3, 4].map(offset => ({ offset, rects: [visible] }));
  const tree = { root: { path: '1', texts: [{ node_index: 0, clusters }] } };
  // 书写方向、双向重排可使阅读顺序不同于源偏移。仅按证据中的行序核对。
  const starts = offsets => offsets.map(offset => ['1', 0, offset]);
  const lines = starts([4, 0, 2, 3]);
  for (const offsets of [[4], [4, 0, 3], [4, 0, 2, 3]]) {
    const columns = starts(offsets);
    assert.deepEqual(documentBreaks({ lines, columns }, tree), {
      lines: lines.map(row => JSON.stringify(row)), columns: columns.map(row => JSON.stringify(row)),
    });
  }
  for (const offsets of [[], [0], [4, 1], [4, 3, 2], [4, 0, 0]]) {
    assert.throws(() => documentBreaks({ lines, columns: starts(offsets) }, tree), /输入或证据无效/);
  }
});

test('转储与断点同时含非法三元组也不得通过', () => {
  for (const [path, index, offset] of [[null, 0, 0], ['', -1, 0], ['', 0, -1], ['', 0, 1.5]]) {
    const run = { node_index: index, clusters: [{ offset, rects: [visible] }] };
    const tree = { root: { path, texts: [run] } };
    assert.throws(() => breaks([[path, index, offset]], tree), /输入或证据无效/);
  }
});
