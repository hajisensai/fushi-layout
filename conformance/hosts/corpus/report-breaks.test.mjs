import test from 'node:test';
import assert from 'node:assert/strict';
import { breaks } from './report.mjs';

test('行首和栏首排除零面积字素，跨片段字素只需一段有面积', () => {
  // 公开 MDX 弹窗列表项的折叠换行仍有一个 0 × 22 的矩形。
  const collapsed = { x: 51.625, y: 95, width: 0, height: 22 };
  const flat = { x: 0, y: 0, width: 16, height: 0 };
  const visible = { x: -12, y: 0, width: 0.5, height: 16 };
  const clusters = [
    { offset: 0, text: '\n', rects: [collapsed] },
    { offset: 1, text: ' ', rects: [flat] },
    { offset: 2, text: ' ', rects: [collapsed, flat] },
    { offset: 3, text: '甲', rects: [collapsed, visible] },
    { offset: 4, text: '乙', rects: [visible, flat] },
  ];
  const tree = { root: { path: '', children: [{ path: '0', texts: [{ node_index: 1, clusters }] }] } };
  for (const offset of [0, 1, 2]) {
    assert.throws(() => breaks([['0', 1, offset]], tree), /输入或证据无效/);
  }
  const starts = [['0', 1, 4], ['0', 1, 3]];
  assert.deepEqual(breaks(starts, tree), starts.map(row => JSON.stringify(row)));
});
