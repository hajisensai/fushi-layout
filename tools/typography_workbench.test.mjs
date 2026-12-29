// 阶段 5 C 泳道排版美学并排对比工作台（typography_workbench.mjs）单元测试。
import test from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, linkSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { fileURLToPath } from 'node:url';
import { join, relative } from 'node:path';

import {
  measureLineBounds,
  analyzeLayoutDump,
  escapeHtml,
  parseCliArgs,
  renderWorkbenchHtml,
  runCli,
} from './typography_workbench.mjs';

function makeCluster(offset, text, x, y, width, height = 20) {
  return { offset, text, rects: [{ x, y, width, height }] };
}

test('不同块按视觉行排序后，行索引与热力图提示指向同一行', () => {
  // DOM 顺序为右上、下、左上，映射到视觉行号是三循环，可检出映射方向写反。
  const children = [
    [makeCluster(0, 'A', 60, 0, 10), makeCluster(1, ' ', 70, 0, 5), makeCluster(2, 'B', 75, 0, 10)],
    [makeCluster(0, '丙', 0, 60, 20), makeCluster(1, '丁', 27, 60, 20)],
    [makeCluster(0, '甲', 0, 0, 20), makeCluster(1, '乙', 25, 0, 20)],
  ].map((clusters, i) => ({
    tag: 'p', path: String(i), rect: { ...clusters[0].rects[0], width: 50 },
    texts: [{ node_index: 0, clusters }],
  }));
  const rect = { x: 0, y: 0, width: 120, height: 100 };
  const analysis = analyzeLayoutDump({ schema: 'fl-tree/2', root: { tag: 'body', rect, children } });
  assert.deepEqual(analysis.lines.map((l) => [l.index, l.containerPath]), [[0, '2'], [1, '0'], [2, '1']]);
  assert.equal(analysis.spacingGaps.length, 3);
  for (const gap of analysis.spacingGaps) {
    const line = analysis.lines[gap.lineIndex];
    assert.equal(line.topY, gap.y);
    assert.ok(line.startX < gap.x && gap.x < line.endX);
  }
  const html = renderWorkbenchHtml({ cases: [{ baseline: { analysis }, publication: { analysis } }] });
  assert.match(html, /<title>行 1 · 字间空隙/);
  assert.match(html, /<title>行 2 · 词间空白/);
  assert.match(html, /<title>行 3 · 字间空隙/);
});

test('基线搜索包含上下边界，等字号按原绘制顺序取最后一项', () => {
  const rect = { x: 0, y: 0, width: 100, height: 160 };
  const clusters = [10, 50, 90, 130].map((y, i) => makeCluster(i, '甲', 0, y, 20));
  const root = { tag: 'p', rect, texts: [{ node_index: 0, clusters }] };
  const runs = [
    [32, 20], [32, 20], [7.999, 40], [32.001, 40], [8, 20], [21, 8],
    [48, 19], [48, 18], [72, 19], [71, 18], [109, 20], [95, 10],
  ];
  const commands = runs.map(([y, font_size]) => ({ op: 'glyph_run', font_size, glyphs: [{ x: 0, y }] }));
  const items = runs.map(([baseline_y, font_size]) => ({
    op: 'glyph_run', baseline_y, font_size, glyphs: [{ x: 400, y: 400 }],
  }));
  for (const frame of [{ schema: 'fl-display/2', commands }, { items }]) {
    assert.deepEqual(analyzeLayoutDump({ root }, frame).baselineYs, [8, 72, 109, 146]);
  }
  const reversed = { commands: [...commands].reverse() };
  assert.deepEqual(analyzeLayoutDump({ root }, reversed).baselineYs, [32, 48, 109, 146]);
});

test('重叠行可复用同一条基线，空区间仍按行高估算', () => {
  const rect = { x: 0, y: 0, width: 100, height: 120 };
  const clusters = [0, 40, 50, 90].map((y, i) => makeCluster(i, '乙', 0, y, 20));
  const root = { tag: 'p', rect, texts: [{ node_index: 0, clusters }] };
  const glyphs = [{ x: 0, y: 58 }, { x: 10, y: 52 }];
  const commands = [{ op: 'glyph_run', font_size: 18, glyphs }];
  assert.deepEqual(analyzeLayoutDump({ root }, { commands }).baselineYs, [16, 55, 55, 106]);
  assert.deepEqual(analyzeLayoutDump({ root }, { commands: [] }).baselineYs, [16, 56, 66, 106]);
});

/** 构造模拟归档基线 fl-tree/2 转储：含 <ruby> 撑裂行距与松散字距河流。 */
function createBaselineDump() {
  return {
    schema: 'fl-tree/2',
    meta: {
      engine: 'webview-baseline/freetype',
      case_id: 'v2/novel-sample.html',
      variant: 'w320-h480-dpr2-f20-lh1.4-hor-light-s1',
      viewport: { width: 320, height: 240 },
      device_pixel_ratio: 2,
    },
    root: {
      path: '',
      tag: 'html',
      rect: { x: 0, y: 0, width: 320, height: 240 },
      children: [
        { path: '0', tag: 'head', rect: { x: 0, y: 0, width: 0, height: 0 } },
        {
          path: '1',
          tag: 'body',
          rect: { x: 0, y: 0, width: 320, height: 240 },
          children: [
            {
              path: '1/0',
              tag: 'p',
              rect: { x: 20, y: 10, width: 240, height: 150 },
              texts: [
                {
                  node_index: 0,
                  clusters: [
                    // 第 1 行（y=10）：松散词间河流（space=18px -> overstretched, space=10px -> loose）
                    makeCluster(0, 'A', 20, 10, 20, 20),
                    makeCluster(1, ' ', 40, 10, 18, 20),
                    makeCluster(2, 'B', 58, 10, 20, 20),
                    makeCluster(3, ' ', 78, 10, 10, 20),
                    makeCluster(4, 'C', 88, 10, 20, 20),
                    // 第 2 行（y=44，因 <ruby> 撑裂导致步长 34px）
                    makeCluster(5, 'る', 90, 44, 20, 20),
                    // 第 3 行（y=72，普通行步长 28px，且含正常空格 5px 与偏松字间空隙 5px）
                    makeCluster(6, 'あ', 20, 72, 20, 20),
                    makeCluster(7, ' ', 40, 72, 5, 20),
                    makeCluster(8, 'い', 45, 72, 20, 20),
                    makeCluster(9, 'う', 70, 72, 20, 20),
                    // 第 4 行（y=106，再遇 <ruby> 步长 34px）
                    makeCluster(10, '完', 20, 106, 20, 20),
                  ],
                },
              ],
              children: [
                {
                  // 归档模式 ruby-overhang: none，ruby 盒宽与 rt 盒宽齐平，零探出。
                  path: '1/0/0',
                  tag: 'ruby',
                  rect: { x: 20, y: 44, width: 70, height: 20 },
                  texts: [
                    {
                      node_index: 0,
                      clusters: [makeCluster(0, '承', 45, 44, 20, 20)],
                    },
                  ],
                  children: [
                    {
                      path: '1/0/0/0',
                      tag: 'rt',
                      rect: { x: 20, y: 32, width: 70, height: 10 },
                      texts: [
                        {
                          node_index: 0,
                          clusters: [makeCluster(0, 'うけたまわ', 20, 32, 70, 10)],
                        },
                      ],
                    },
                  ],
                },
              ],
            },
          ],
        },
      ],
    },
  };
}

/** 构造模拟出版级 fl-tree/2 转储：行网格严格等步（36px）、含 Ruby 探出与行首/行尾悬挂标点。 */
function createPublicationDump() {
  return {
    schema: 'fl-tree/2',
    meta: {
      engine: 'fushi-layout/0.1.0-exact',
      case_id: 'v2/novel-sample.html',
      variant: 'w320-h480-dpr2-f20-lh1.8-hor-light-s1',
      viewport: { width: 320, height: 240 },
      device_pixel_ratio: 2,
    },
    root: {
      path: '',
      tag: 'html',
      rect: { x: 0, y: 0, width: 320, height: 240 },
      children: [
        { path: '0', tag: 'head', rect: { x: 0, y: 0, width: 0, height: 0 } },
        {
          path: '1',
          tag: 'body',
          rect: { x: 0, y: 0, width: 320, height: 240 },
          children: [
            {
              path: '1/0',
              tag: 'p',
              rect: { x: 20, y: 10, width: 240, height: 144 },
              texts: [
                {
                  node_index: 0,
                  clusters: [
                    // 第 1 行（y=10）：行首开括弧「悬挂至左外侧（x=0 < 20），正文填满 20..260，句点。悬挂至右外侧（260..280）
                    makeCluster(0, '「', 0, 10, 20, 20),
                    makeCluster(1, '春', 20, 10, 20, 20),
                    makeCluster(2, ' ', 40, 10, 5, 20),
                    makeCluster(3, '風', 45, 10, 215, 20),
                    makeCluster(4, '。', 260, 10, 20, 20),
                    // 第 2 行（y=46，步长精确 36px）：含 <ruby> 探出后的后续假名「る」
                    makeCluster(5, 'あ', 20, 46, 20, 20),
                    makeCluster(6, 'る', 100, 46, 160, 20),
                    // 第 3 行（y=82，步长精确 36px）
                    makeCluster(7, '秋', 20, 82, 240, 20),
                    // 第 4 行（y=118，步长精确 36px）
                    makeCluster(8, '冬', 20, 118, 120, 20),
                  ],
                },
              ],
              children: [
                {
                  // 出版级 ruby-overhang: auto：ruby 盒占 40..100（宽 60），rt 探出左右各 5px（35..105，宽 70）。
                  path: '1/0/0',
                  tag: 'ruby',
                  rect: { x: 40, y: 46, width: 60, height: 20 },
                  texts: [
                    {
                      node_index: 0,
                      clusters: [makeCluster(0, '承', 60, 46, 20, 20)],
                    },
                  ],
                  children: [
                    {
                      path: '1/0/0/0',
                      tag: 'rt',
                      rect: { x: 35, y: 34, width: 70, height: 10 },
                      texts: [
                        {
                          node_index: 0,
                          clusters: [makeCluster(0, 'うけたまわ', 35, 34, 70, 10)],
                        },
                      ],
                    },
                  ],
                },
              ],
            },
          ],
        },
      ],
    },
  };
}

/** 构造模拟 fl-display/2 Frame JSON，校验基线精确对齐提取逻辑。 */
function createPublicationFrame() {
  return {
    schema: 'fl-display/2',
    viewport: [320, 240],
    dpr: 2,
    fonts: [],
    images: [],
    commands: [
      { op: 'glyph_run', font: 0, font_size: 20, font_weight: 400, color: [0, 0, 0, 255], linear: [1, 0, 0, 1], glyphs: [{ glyph_id: 1, x: 20, y: 26.5, x_advance: 20, y_advance: 0 }] },
      { op: 'glyph_run', font: 0, font_size: 20, font_weight: 400, color: [0, 0, 0, 255], linear: [1, 0, 0, 1], glyphs: [{ glyph_id: 2, x: 20, y: 62.5, x_advance: 20, y_advance: 0 }] },
      { op: 'glyph_run', font: 0, font_size: 10, font_weight: 400, color: [0, 0, 0, 255], linear: [1, 0, 0, 1], glyphs: [{ glyph_id: 9, x: 35, y: 42.5, x_advance: 10, y_advance: 0 }] },
      { op: 'glyph_run', font: 0, font_size: 20, font_weight: 400, color: [0, 0, 0, 255], linear: [1, 0, 0, 1], glyphs: [{ glyph_id: 3, x: 20, y: 98.5, x_advance: 20, y_advance: 0 }] },
      { op: 'glyph_run', font: 0, font_size: 20, font_weight: 400, color: [0, 0, 0, 255], linear: [1, 0, 0, 1], glyphs: [{ glyph_id: 4, x: 20, y: 134.5, x_advance: 20, y_advance: 0 }] },
    ],
  };
}

test('悬挂候选不含整行缩进、超宽词及脱离边界的标点，行宽仍计入这些标点', () => {
  const rect = { x: 40, y: 0, width: 80, height: 160 };
  const clusters = [
    makeCluster(0, '「', 0, 0, 20), makeCluster(1, '春', 20, 0, 20), makeCluster(2, '雨', 40, 0, 20),
    makeCluster(3, 'W', 110, 30, 20), makeCluster(4, '.', 130, 30, 5),
    // 标点贴边，但正文与标点重叠且也越界。
    makeCluster(5, '「', 20, 60, 20), makeCluster(6, '春', 35, 60, 20),
    makeCluster(7, '雨', 105, 90, 20), makeCluster(8, '。', 120, 90, 20),
    // 单独移出容器的标点不贴边。
    makeCluster(9, '「', 0, 120, 20), makeCluster(10, '春', 40, 120, 20), makeCluster(11, '。', 140, 120, 20),
  ];
  const root = { tag: 'p', rect, texts: [{ node_index: 0, clusters }] };
  const analysis = analyzeLayoutDump({ schema: 'fl-tree/2', root });
  assert.equal(analysis.hangingBoxes.length, 0);
  assert.deepEqual(analysis.lines.map((line) => line.contentWidth), [60, 25, 35, 35, 160]);
});

test('悬挂候选分侧判断，较早的宽簇溢出右边缘时仍可识别行首悬挂', () => {
  const rect = { x: 40, y: 0, width: 80, height: 20 };
  const clusters = [
    makeCluster(0, '「', 20, 0, 20), makeCluster(1, '春', 40, 0, 90),
    makeCluster(2, '雨', 100, 0, 20), makeCluster(3, '。', 120, 0, 20),
  ];
  const root = { tag: 'p', rect, texts: [{ node_index: 0, clusters }] };
  const analysis = analyzeLayoutDump({ schema: 'fl-tree/2', root });
  assert.deepEqual(analysis.hangingBoxes.map((box) => box.side), ['start']);
  assert.equal(analysis.lines[0].contentWidth, 100);
});

test('悬挂候选允许部分及整字探出，报告不声称已知作者样式', () => {
  const rect = { x: 40, y: 0, width: 80, height: 20 };
  const clusters = [
    makeCluster(0, '「', 20, 0, 20), makeCluster(1, '春', 40, 0, 20),
    makeCluster(2, '雨', 98, 0, 20), makeCluster(3, '。', 118, 0, 20),
  ];
  const root = { tag: 'p', rect, texts: [{ node_index: 0, clusters }] };
  const analysis = analyzeLayoutDump({ schema: 'fl-tree/2', root });
  assert.deepEqual(analysis.hangingBoxes.map((box) => box.overhangPx), [20, 18]);
  assert.equal(analysis.lines[0].contentWidth, 78);
  const html = renderWorkbenchHtml({ cases: [{ baseline: { analysis }, publication: { analysis } }] });
  assert.match(html, /<title>悬挂候选/);
  assert.match(html, /2 处悬挂候选/);
});

test('analyzeLayoutDump 精确区分归档基线行距抖动与出版级零方差行网格，并识别探出框、悬挂框与字距热力', () => {
  const base = analyzeLayoutDump(createBaselineDump());
  const pub = analyzeLayoutDump(createPublicationDump(), createPublicationFrame());

  // 1. 行距均匀度标准差：出版级精确为 0，归档基线显著 > 0。
  assert.equal(base.lines.length, 4);
  assert.deepEqual(base.lineSteps, [34, 28, 34]);
  assert.ok(base.lineStepStdDev > 2.5, `基线标准差应 > 2.5，实得 ${base.lineStepStdDev}`);

  assert.equal(pub.lines.length, 4);
  assert.deepEqual(pub.baselineYs, [26.5, 62.5, 98.5, 134.5]);
  assert.deepEqual(pub.lineSteps, [36, 36, 36]);
  assert.equal(pub.lineStepStdDev, 0);
  assert.equal(pub.metrics.lineStepStdDev, 0);

  // 2. 字距拉伸热力分级：基线检出 overstretched 与 loose 河流，出版级全为 normal。
  assert.equal(base.metrics.spacingCounts.overstretched, 1);
  assert.equal(base.metrics.spacingCounts.loose, 2);
  assert.equal(base.metrics.spacingCounts.normal, 1);
  assert.equal(base.metrics.maxStretchPx, 18);

  assert.equal(pub.metrics.spacingCounts.overstretched, 0);
  assert.equal(pub.metrics.spacingCounts.loose, 0);
  assert.equal(pub.metrics.spacingCounts.normal, 1);
  assert.ok(pub.metrics.maxStretchPx < base.metrics.maxStretchPx);
  assert.ok(pub.metrics.avgFillRatio > base.metrics.avgFillRatio);

  // 3. Ruby 探出区间：基线为 0，出版级检出左右各 5px 探出框。
  assert.equal(base.overhangSpans.length, 0);
  assert.equal(pub.rubyBoxes.length, 1);
  assert.equal(pub.overhangSpans.length, 2);
  assert.equal(pub.overhangSpans[0].side, 'start');
  assert.equal(pub.overhangSpans[0].overhangPx, 5);
  assert.equal(pub.overhangSpans[1].side, 'end');
  assert.equal(pub.overhangSpans[1].overhangPx, 5);

  // 4. 悬挂标点区间：基线为 0，出版级检出行首「与行尾。各 20px 悬挂框。
  assert.equal(base.hangingBoxes.length, 0);
  assert.equal(pub.hangingBoxes.length, 2);
  assert.deepEqual(
    pub.hangingBoxes.map((b) => ({ char: b.char, side: b.side, overhangPx: b.overhangPx })),
    [
      { char: '「', side: 'start', overhangPx: 20 },
      { char: '。', side: 'end', overhangPx: 20 },
    ],
  );
});

/** 每段宽 100px，每行用一个字素簇表示占用宽度。 */
function paragraphDump(widthsByParagraph) {
  let y = 0;
  const children = widthsByParagraph.map((widths, index) => {
    const rect = { x: 0, y, width: 100, height: widths.length * 24 };
    const clusters = widths.map((width, i) => makeCluster(i, '文', 0, y + i * 24, width));
    y += rect.height;
    return { path: String(index), tag: 'p', rect, texts: [{ node_index: 0, clusters }] };
  });
  return { schema: 'fl-tree/2', root: { tag: 'body', rect: { x: 0, y: 0, width: 100, height: y }, children } };
}

test('非末行填充率逐段排除末行，按行加权，不计单行标题', () => {
  const dump = paragraphDump([[20], [100, 80, 10], [60, 30]]);
  const result = analyzeLayoutDump(dump);
  assert.equal(result.metrics.lineCount, 6);
  // 有效行宽为 100、80、60，两个段落的非末行数量不同。
  assert.ok(Math.abs(result.metrics.avgFillRatio - 0.8) < 1e-9);
});

test('全为单行段落时填充率取所有行的平均值，空页为零', () => {
  assert.equal(analyzeLayoutDump(paragraphDump([[25], [75]])).metrics.avgFillRatio, 0.5);
  assert.equal(analyzeLayoutDump(paragraphDump([])).metrics.avgFillRatio, 0);
});

test('截图中的词间热力色块遵守嵌套矩形裁剪，完整排版统计和无图报告不变', () => {
  const rect = { x: 0, y: 0, width: 100, height: 120 };
  const clusters = [0, 30, 60, 90].flatMap((y, i) => [
    makeCluster(3 * i, 'A', 0, y, 20),
    makeCluster(3 * i + 1, ' ', 20, y, 20),
    makeCluster(3 * i + 2, 'B', 40, y, 20),
  ]);
  const dump = { root: { tag: 'p', rect, texts: [{ clusters }] } };
  const line = y => ({ op: 'glyph_run', font_size: 20, glyphs: [{ x: 20, y: y + 16, x_advance: 20 }] });
  const frame = { schema: 'fl-display/2', dpr: 2, commands: [
    { op: 'push', clip: { rect: { x: 0, y: 0, width: 34, height: 53 } } },
    { op: 'push', clip: { rect: { x: 24, y: 4, width: 20, height: 26.5 } } },
    line(0), line(30), { op: 'pop' }, line(60), { op: 'pop' }, line(90),
  ] };
  const saved = structuredClone(frame);
  const analysis = analyzeLayoutDump(dump, frame);
  assert.deepEqual(analysis.baselineYs, [16, 46, 76, 106]);
  assert.equal(analysis.metrics.spacingCounts.overstretched, 4);
  const html = renderWorkbenchHtml({ cases: [{
    baseline: { dump, frame }, publication: { dump, frame, pngPath: 'actual.png' },
  }] });
  const cells = [...html.matchAll(/<rect x="([\d.]+)" y="([\d.]+)" width="([\d.]+)" height="([\d.]+)" class="heat-cell([^"]*)"/g)]
    .filter((match) => !match[5].includes('heat-layout-fallback'));
  assert.deepEqual(cells.map(m => m.slice(1, 5).map(Number)), [
    [20, 0, 20, 20], [20, 30, 20, 20], [20, 60, 20, 20], [20, 90, 20, 20],
    [24, 4, 10, 16], [24, 30, 10, 0.5], [20, 90, 20, 20],
  ]);
  assert.equal((html.match(/行 2 · 词间空白 20.0px/g) ?? []).length, 3);
  assert.equal((html.match(/class="heat-cell [^"]+ heat-layout-fallback"/g) ?? []).length, 3);
  assert.equal((html.match(/class="clip-note"/g) ?? []).length, 1);
  assert.deepEqual(analyzeLayoutDump(dump, frame), analysis);
  assert.deepEqual(frame, saved);
});

test('词间裁剪仅匹配唯一的字形前进区间，歧义、非矩形与未匹配输入保留布局标记', () => {
  const rect = { x: 0, y: 0, width: 120, height: 40 };
  const clusters = [
    makeCluster(0, 'A', 0, 0, 29.3125),
    makeCluster(1, ' ', 29.3125, 0, 3.65625),
    makeCluster(2, 'B', 32.96875, 0, 15),
  ];
  const dump = { root: { tag: 'p', rect, texts: [{ clusters }] } };
  const run = { op: 'glyph_run', glyphs: [{ x: 29.326, y: 15, x_advance: 3.64 }] };
  const clip = { rect: { x: 50, y: 0, width: 20, height: 20 } };
  const push = { op: 'push', clip };
  const pop = { op: 'pop' };
  const count = commands => {
    const side = { dump, frame: { schema: 'fl-display/2', commands }, pngPath: 'page.png' };
    const html = renderWorkbenchHtml({ cases: [{ baseline: side, publication: side }] });
    return [...html.matchAll(/class="heat-cell([^"]*)"/g)].filter((match) => !match[1].includes('heat-layout-fallback')).length;
  };
  assert.equal(count([push, run, pop]), 0);
  const square = { ...clip, radii: [[0, 0], [0, 0], [0, 0], [0, 0]] };
  assert.equal(count([{ op: 'push', clip: square }, run, pop]), 0);
  assert.equal(count([push, run, pop, pop]), 2);
  assert.equal(count([push, run, pop, { op: 'push_effect' }, run, pop]), 2);
  assert.equal(count([push, { op: 'push', clip: null }, run, pop, pop]), 0);
  assert.equal(count([push, { ...run, linear: [0, 1, -1, 0] }, pop]), 2);
  assert.equal(count([push, { ...run, linear: [1, 0, 0.25, 1] }, pop]), 2);
  assert.equal(count([{ op: 'push', clip: { ...clip, radii: [[0, 0]] } }, run, pop]), 2);
  assert.equal(count([{ op: 'push', clip: { ...clip, transform: [1, 0, 0, 1, 5, 2] } }, run, pop]), 2);
  assert.equal(count([push, run, pop, run]), 2);
  assert.equal(count([push, { ...run, glyphs: [{ x: 29.326, y: 15, x_advance: 4 }] }, pop]), 2);
  assert.equal(count([push, { ...run, glyphs: [{ x: 29.326, y: 24, x_advance: 3.64 }] }, pop]), 2);
  assert.equal(count([{ op: 'push_path' }, run, pop]), 2);
  assert.equal(count([{ op: 'push', clip: { ...clip, radii: [[5, 5]] } }, run, pop]), 2);
  assert.equal(count([{ op: 'push_transform' }, push, run, pop, pop]), 2);
  assert.equal(count([push, run]), 2);
});

test('analyzeLayoutDump 兼容旧版 DisplayList 基线输入并识别 <rtc> 副注音探出框', () => {
  const dump = createPublicationDump();
  // 在已有 <ruby> 下补充一个更宽的 <rtc> 副注音盒（左探出 8px、右探出 10px）。
  const ruby = dump.root.children[1].children[0].children[0];
  ruby.children.push({
    path: '1/0/0/1',
    tag: 'rtc',
    rect: { x: 32, y: 68, width: 78, height: 10 },
    texts: [{ node_index: 0, clusters: [makeCluster(0, 'Annotation', 32, 68, 78, 10)] }],
  });

  const legacyDisplayList = {
    width: 320,
    height: 240,
    items: [
      { op: 'glyph_run', font_family: 'JP', font_size: 20, font_weight: 400, color: [0, 0, 0, 255], baseline_y: 26, glyphs: [] },
      { op: 'glyph_run', font_family: 'JP', font_size: 20, font_weight: 400, color: [0, 0, 0, 255], baseline_y: 62, glyphs: [] },
      { op: 'glyph_run', font_family: 'JP', font_size: 10, font_weight: 400, color: [0, 0, 0, 255], baseline_y: 42, glyphs: [] },
      { op: 'glyph_run', font_family: 'JP', font_size: 20, font_weight: 400, color: [0, 0, 0, 255], baseline_y: 98, glyphs: [] },
      { op: 'glyph_run', font_family: 'JP', font_size: 20, font_weight: 400, color: [0, 0, 0, 255], baseline_y: 134, glyphs: [] },
    ],
  };

  const res = analyzeLayoutDump(dump, legacyDisplayList);
  assert.deepEqual(res.baselineYs, [26, 62, 98, 134]);
  assert.equal(res.lineStepStdDev, 0);
  const rtcOverhangs = res.overhangSpans.filter((s) => s.annotationTag === 'rtc');
  assert.equal(rtcOverhangs.length, 2);
  assert.equal(rtcOverhangs[0].overhangPx, 8);
  assert.equal(rtcOverhangs[1].overhangPx, 10);
});

test('超长预格式化单行逐簇计边，正文与两端悬挂分别度量', () => {
  const n = 131_072;
  const rect = { x: 0, y: 0, width: n, height: 20 };
  const clusters = Array.from({ length: n }, (_, i) => makeCluster(i, 'x', i, 3, 1, 12));
  clusters[0] = makeCluster(0, '「', -1, 2, 2, 14);
  clusters[n - 1] = makeCluster(n - 1, '。', n - 1, 4, 2, 14);
  const root = { tag: 'pre', rect, texts: [{ node_index: 0, clusters }] };
  const result = analyzeLayoutDump({ schema: 'fl-tree/2', root });
  assert.equal(result.lines.length, 1);
  const [line] = result.lines;
  assert.equal(line.clusterCount, n);
  assert.deepEqual([line.topY, line.bottomY], [2, 18]);
  assert.deepEqual([line.startX, line.endX, line.contentWidth], [1, n - 1, n - 2]);
  assert.deepEqual([line.inkStartX, line.inkEndX], [-1, n + 1]);
  assert.deepEqual(result.hangingBoxes.map(box => box.side), ['start', 'end']);
  assert.equal(result.spacingGaps.length, 0);
});

test('只有空格或悬挂标点的行仍按全部字素计物理宽度，正文排除空白', () => {
  const rect = { x: 0, y: 0, width: 40, height: 60 };
  const clusters = [
    makeCluster(0, ' ', 3, 0, 8),
    makeCluster(1, '「', -4, 30, 4), makeCluster(2, ' ', 0, 30, 8),
  ];
  const root = { tag: 'pre', rect, texts: [{ node_index: 0, clusters }] };
  const lines = [[clusters[0]], clusters.slice(1)].map(group => measureLineBounds(
    group.map(c => ({ text: c.text, rect: c.rects[0], isSpace: !c.text.trim() })),
  ));
  assert.deepEqual(lines.map(l => [l.startX, l.endX, l.contentWidth]), [[3, 11, 8], [-4, 8, 12]]);
  const body = analyzeLayoutDump({ root });
  assert.deepEqual(body.lines.map(l => [l.inkStartX, l.inkEndX, l.contentWidth]), [[-4, 8, 4]]);
  assert.deepEqual(body.lineSteps, []);
  assert.equal(body.metrics.avgFillRatio, 0.1);
});

test('保留空格的空行不影响正文填充率，基线保留实际间距', () => {
  const analyze = (middle) => analyzeLayoutDump({ root: {
    tag: 'p', rect: { x: 0, y: 0, width: 100, height: 90 },
    texts: [{ clusters: [
      makeCluster(0, '松', 0, 0, 20), ...middle, makeCluster(5, '石', 0, 60, 20),
    ] }],
  } });
  const blank = [0, 1, 2, 3].map((i) => makeCluster(i + 1, ' ', i * 4, 30, 4));
  const actual = analyze(blank);
  assert.equal(actual.metrics.avgFillRatio, 0.2);
  assert.deepEqual(actual.lineSteps, [60]);
  assert.deepEqual(actual.spacingGaps, []);
  assert.deepEqual(actual, analyze([makeCluster(1, '\u200b', 0, 30, 0)]));
});

test('词间空格两侧须有正文，保留连续词间空格，排除首尾空格和纯空白行', () => {
  const analyze = (text) => analyzeLayoutDump({ root: {
    tag: 'p', rect: { x: 0, y: 0, width: 200, height: 30 },
    texts: [{ clusters: Array.from(text, (c, i) => makeCluster(i, c, i * 20, 0, 20)) }],
  } });
  const result = analyze('　　松　　石　　');
  assert.deepEqual(result.spacingGaps.map((gap) => gap.x), [60, 80]);
  assert.equal(result.metrics.avgFillRatio, 0.4);
  assert.deepEqual(analyze('  松  ').spacingGaps, []);
  const blank = analyze('　　　');
  assert.equal(blank.metrics.lineCount, 0);
  assert.equal(blank.metrics.avgFillRatio, 0);
  assert.equal(blank.metrics.maxStretchPx, 0);
});

test('仅有悬挂标点时按标点自身回退测宽，首尾保留空格不计入正文', () => {
  const result = analyzeLayoutDump({ root: {
    tag: 'p', rect: { x: 20, y: 0, width: 100, height: 30 },
    texts: [{ clusters: [
      makeCluster(0, ' ', 5, 0, 5), makeCluster(1, '「', 10, 0, 20), makeCluster(2, ' ', 30, 0, 5),
    ] }],
  } });
  assert.equal(result.metrics.hangingCount, 1);
  assert.equal(result.metrics.avgFillRatio, 0.2);
  const [line] = result.lines;
  assert.deepEqual([line.startX, line.endX], [10, 30]);
  assert.deepEqual([line.inkStartX, line.inkEndX], [5, 35]);
});

test('离线工作台拒绝同侧帧与布局转储错配，保留已有报告', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-wb-invalid-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const dumpPath = join(dir, 'dump.json');
  const framePath = join(dir, 'frame.json');
  const out = join(dir, 'report.html');
  writeFileSync(dumpPath, JSON.stringify(createPublicationDump()));
  writeFileSync(out, '保留原报告');
  const frame = createPublicationFrame();
  for (const [flag, input, field] of [
    ['--baseline-frame', { ...frame, viewport: [640, 240] }, 'viewport'],
    ['--publication-frame', { ...frame, viewport: [320, 480] }, 'viewport'],
    ['--baseline-frame', { ...frame, viewport: [320, 240, 1] }, 'viewport'],
    ['--baseline-frame', { ...frame, dpr: 1.5 }, 'dpr'],
    ['--publication-frame', { ...frame, dpr: undefined }, 'dpr'],
    ['--publication-frame', { ...frame, schema: 'fl-display/3' }, 'schema'],
    ['--baseline-frame', createPublicationDump(), 'schema'],
    ['--publication-frame', { ...frame, items: [] }, 'commands'],
    ['--baseline-frame', { ...frame, commands: undefined }, 'commands'],
    ['--publication-frame', null, 'schema'],
  ]) {
    writeFileSync(framePath, JSON.stringify(input));
    assert.throws(() => runCli([
      '--baseline-json', dumpPath, '--publication-json', dumpPath, flag, framePath, '--out', out,
    ]), new RegExp(flag + '.*' + field));
    assert.equal(readFileSync(out, 'utf8'), '保留原报告');
  }
});

test('离线工作台允许两侧独立设置视口和 DPR，兼容旧帧与长文档显示列表', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-wb-valid-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const basePath = join(dir, 'base.json');
  const pubPath = join(dir, 'pub.json');
  const baseFramePath = join(dir, 'base.frame.json');
  const framePath = join(dir, 'frame.json');
  const out = join(dir, 'report.html');
  const base = createBaselineDump();
  base.meta.viewport = { width: 420, height: 300 };
  base.meta.device_pixel_ratio = 1.5;
  base.meta.case_id = 'other.html';
  writeFileSync(basePath, JSON.stringify(base));
  const pub = createPublicationDump();
  const frame = createPublicationFrame();
  writeFileSync(baseFramePath, JSON.stringify({ ...frame, viewport: [420, 300], dpr: 1.5, commands: [] }));
  const legacy = { width: 400, height: 900, items: [
    { op: 'glyph_run', font_size: 20, baseline_y: 26.5, glyphs: [] },
  ] };
  for (const [dump, input] of [
    [pub, frame], [pub, { ...frame, schema: 'fl-display/1' }], [pub, legacy],
    [{ ...pub, meta: undefined }, frame],
  ]) {
    writeFileSync(pubPath, JSON.stringify(dump));
    writeFileSync(framePath, JSON.stringify(input));
    writeFileSync(out, '');
    runCli([
      '--baseline-json', basePath, '--baseline-frame', baseFramePath,
      '--publication-json', pubPath, '--publication-frame', framePath, '--out', out,
    ]);
    // 未读取帧时第一行基线为 26，确保旧格式的基线仍实际进入报告。
    assert.match(readFileSync(out, 'utf8'), /y1="26\.50".*?class="grid-baseline"/);
  }
});

test('analyzeLayoutDump 拒绝旧版 schema 或缺失 root 的转储', () => {
  assert.throws(() => analyzeLayoutDump(null), /缺少 root/);
  assert.throws(() => analyzeLayoutDump({ schema: 'fl-tree/1', root: {} }), /fl-tree\/2/);
});

test('工作台拒绝两个方向上会被静默忽略的参数，并指出具体冲突', () => {
  const offline = ['--baseline-json', 'a.json', '--publication-json', 'b.json'];
  const runner = ['--run-fl-engine', 'engine', '--case', 'sample.html'];
  const checkConflict = (args, flag, value) => {
    for (const mixed of [[flag, value, ...args], [...args, flag, value]]) {
      assert.throws(
        () => parseCliArgs([...mixed, '--out', 'out.html']),
        (error) => error.message.includes('不能同时混用')
          && error.message.includes(flag) && error.message.includes(args[0]),
      );
    }
  };
  for (const side of ['baseline', 'publication']) {
    for (const kind of ['json', 'png', 'frame']) checkConflict(runner, `--${side}-${kind}`, 'file');
  }
  // 即便与引擎默认值相同，显式传入的渲染参数在离线模式下仍不会生效。
  checkConflict(offline, '--viewport', '480x640');
  checkConflict(offline, '--dpr', '2');
  checkConflict(offline, '--font-size', '16');
  checkConflict(offline, '--lang', 'ja');
});

test('工作台保留合法选项组合、后值覆盖与形似选项的标题', () => {
  const common = ['--out', 'out.html', '--title', '--case', '--case-name', '--baseline-json'];
  const offline = parseCliArgs([
    ...common, '--baseline-json', 'a.json', '--publication-json', 'b.json',
    '--baseline-png', 'a.png', '--publication-frame', 'b.frame.json',
    '--baseline-png', 'new.png',
  ]);
  assert.equal(offline.baselinePng, 'new.png');
  assert.equal(offline.publicationFrame, 'b.frame.json');
  assert.equal(offline.title, '--case');
  const runner = parseCliArgs([
    '--dpr', '3', '--run-fl-engine', 'engine', '--case', 'sample.html', '--dpr', '1', ...common,
  ]);
  assert.equal(runner.dpr, '1');
  assert.equal(runner.caseName, '--baseline-json');
});

/** 每个子块独立排版。坐标按 DOM 顺序输入，屏幕上的行序可以交错。 */
function gridDump(blocks) {
  const rect = { x: 0, y: 0, width: 280, height: 240 };
  const children = blocks.map(([x, ...ys], i) => ({
    tag: 'p', path: String(i),
    rect: { x, y: ys[0], width: 110, height: ys.at(-1) + 20 - ys[0] },
    texts: [{ node_index: 0, clusters: ys.map((y, j) => makeCluster(j, '行', x, y, 20)) }],
  }));
  return { schema: 'fl-tree/2', root: { tag: 'body', rect, children } };
}

/** 两个面板分别走转储与预分析入口，提取全部标注的位置和数值。 */
function checkGrid(dump, steps, expected) {
  const analysis = analyzeLayoutDump(dump);
  assert.deepEqual(analysis.lineSteps, steps);
  const saved = JSON.stringify(analysis);
  // 经过 JSON 保存的分析同样保留实际配对和显示位置。
  const restored = JSON.parse(saved);
  assert.deepEqual(restored.gridStepPairs.map(({ from, to }) => to - from), steps);
  const html = renderWorkbenchHtml({ cases: [{ baseline: { dump }, publication: { analysis: restored } }] });
  assert.equal(JSON.stringify(restored), saved);
  const grids = [...html.matchAll(/<g class="layer-grid"[^>]*>([\s\S]*?)<\/g>/g)];
  assert.equal(grids.length, 2);
  for (const [, grid] of grids) {
    assert.equal((grid.match(/class="grid-baseline"/g) ?? []).length, analysis.lines.length);
    const labels = [...grid.matchAll(/<text x="([^"]+)" y="([^"]+)" class="grid-step-label">Δ([^<]+)px<\/text>/g)];
    assert.deepEqual(labels.map(([, x, y, step]) => [Number(x), Number(y), Number(step)]), expected);
  }
}

test('行网格按独立块标步长，不标段间留白或夹在中间的单行块', () => {
  checkGrid(gridDump([[4, 112, 150], [4, 8, 40], [4, 78]]), [38, 32], [[56, 147, 38], [56, 40, 32]]);
});

test('等高双栏的两个行距分别标在各自栏内', () => {
  checkGrid(gridDump([[4, 8, 40], [144, 8, 40]]), [32, 32], [[56, 40, 32], [196, 40, 32]]);
});

test('错位双栏各自配对，步长与指标一致且不跨栏', () => {
  checkGrid(gridDump([[144, 20, 56], [4, 8, 40]]), [36, 32], [[196, 54, 36], [56, 40, 32]]);
});

test('全单行块采用去重后的全局基线，空页与单行不标步长', () => {
  checkGrid(gridDump([[4, 8], [144, 8], [4, 40]]), [32], [[222, 40, 32]]);
  checkGrid(gridDump([[4, 8], [144, 8]]), [], []);
  checkGrid(gridDump([[4, 8], [144, 8.0005], [4, 40]]), [32], [[222, 40, 32]]);
  checkGrid(gridDump([[4, 8]]), [], []);
  checkGrid(gridDump([]), [], []);
});

test('行高差异导致基线顺序反转时，步长仍按原行顶顺序计量', () => {
  const dump = gridDump([[4, 8, 28]]);
  dump.root.children[0].texts[0].clusters[0].rects[0].height = 60;
  checkGrid(dump, [-12], [[56, 50, -12]]);
});

test('窄栏的步长标注起点不能越过该栏左边界', () => {
  const dump = gridDump([[144, 8, 40]]);
  dump.root.children[0].rect.width = 48;
  checkGrid(dump, [32], [[144, 40, 32]]);
});

test('旧分析仅在配对与原统计一致时恢复步长标注，基线仍完整绘制', () => {
  const dump = gridDump([[4, 8, 40], [144, 8, 40]]);
  const legacy = JSON.parse(JSON.stringify(analyzeLayoutDump(dump)));
  delete legacy.gridStepPairs;
  const incompatible = { ...legacy, lineSteps: [32] };
  const before = JSON.stringify(legacy);

  const html = renderWorkbenchHtml({ cases: [{ baseline: { analysis: legacy }, publication: { analysis: incompatible } }] });
  const grids = [...html.matchAll(/<g class="layer-grid"[^>]*>([\s\S]*?)<\/g>/g)];
  assert.equal(grids.length, 2);
  assert.deepEqual(grids.map(([, grid]) => (grid.match(/class="grid-step-label"/g) ?? []).length), [2, 0]);
  assert.deepEqual(grids.map(([, grid]) => (grid.match(/class="grid-baseline"/g) ?? []).length), [4, 4]);
  assert.equal(JSON.stringify(legacy), before);
});

test('字素矩形有宽度时，零宽格式控制符也不产生词间空格或正文簇', () => {
  const analyze = (clusters) => analyzeLayoutDump({ root: {
    tag: 'p', rect: { x: 0, y: 0, width: 100, height: 30 },
    texts: [{ clusters }],
  } });
  // 实排中 NBSP 后的零宽控制符可与下一个字重叠 1/64 px。
  const left = makeCluster(0, '山', 0, 0, 20);
  const nbsp = makeCluster(1, '\u00a0', 20, 0, 4.5);
  const right = makeCluster(3, '泉', 24.5, 0, 20);
  const reference = analyze([left, nbsp, right]);
  assert.deepEqual(reference.spacingGaps.map((gap) => gap.gapPx), [4.5]);
  const controls = [
    '\ufeff', '\u200b', '\u2060', '\u200b\ufeff\u2060',
    '\u200c', '\u200d', '\u061c', '\u200e', '\u202a\u202c', '\u2067\u2069',
  ];
  for (const text of controls) {
    const control = makeCluster(2, text, 24.5, 0, 1 / 64);
    const result = analyze([left, nbsp, control, right]);
    assert.deepEqual(result, reference);
    assert.equal(analyze([control]).metrics.lineCount, 0);
  }
});

test('排除控制符时保留同宽的实际空格、未折叠空格与相邻正文之间的空隙', () => {
  const analyze = (middle) => analyzeLayoutDump({ root: {
    tag: 'p', rect: { x: 0, y: 0, width: 100, height: 30 },
    texts: [{ clusters: [
      makeCluster(0, '山', 0, 0, 20), ...middle, makeCluster(4, '泉', 30, 0, 20),
    ] }],
  } });
  const spaces = analyze([
    makeCluster(1, ' ', 20, 0, 1 / 64), makeCluster(2, ' ', 21, 0, 0),
    makeCluster(3, ' ', 22, 0, 8),
  ]);
  assert.deepEqual(spaces.spacingGaps.map((gap) => gap.gapPx), [1 / 64, 8]);
  const gap = analyze([makeCluster(1, '\u2060', 20, 0, 1 / 64)]);
  assert.deepEqual(gap.spacingGaps.map((g) => [g.kind, g.gapPx]), [['inter-cluster', 10]]);
});

test('真实空白与连写字符共簇时仍算空格，其他可见字符继续参与测量', () => {
  const analyze = (space, text) => analyzeLayoutDump({ root: {
    tag: 'p', rect: { x: 0, y: 0, width: 100, height: 30 },
    texts: [{ clusters: [
      makeCluster(0, '山', 0, 0, 20),
      makeCluster(1, space, 20, 0, 4.5),
      makeCluster(3, text, 24.5, 0, 20),
    ] }],
  } });
  for (const space of [' ', '\u00a0']) {
    for (const joiner of ['\u200c', '\u200d']) {
      const mixed = analyze(space + joiner, 'ب' + joiner);
      assert.deepEqual(mixed, analyze(space, 'ب'));
      assert.deepEqual(mixed.spacingGaps.map((gap) => [gap.kind, gap.gapPx]), [['space', 4.5]]);
    }
  }
  const emoji = analyze('\u00a0', '👩\u200d💻');
  assert.equal(emoji.lines[0].clusterCount, 3);
  assert.equal(emoji.lines[0].contentWidth, 44.5);
  assert.equal(analyze(' ', '\u00ad').lines[0].contentWidth, 44.5);
});

test('renderWorkbenchHtml 生成自包含交互式 SVG 叠加层报告并严格防 XSS 转义', () => {
  const baseDump = createBaselineDump();
  baseDump.meta.engine = 'legacy<script>alert(1)</script>';
  const pubDump = createPublicationDump();

  const html = renderWorkbenchHtml({
    title: 'V2 对比台 <script>alert("title")</script> & "quotes"',
    cases: [
      {
        name: '日文小说 <img src=x onerror=alert(2)>',
        description: '验证 & <b>转义</b>',
        baseline: {
          label: '归档基线 <bad>',
          dump: baseDump,
          pngBase64: 'iVBORw0KGgo=',
        },
        publication: {
          label: 'fushi-layout 出版级',
          dump: pubDump,
          frame: createPublicationFrame(),
          pngPath: 'pub.png',
        },
      },
    ],
  });

  // 必备可视化叠加层、开关与指标对比表。
  assert.ok(html.includes('data-toggle="grid"'));
  assert.ok(html.includes('data-toggle="heatmap"'));
  assert.ok(html.includes('data-toggle="annotations"'));
  assert.ok(html.includes('class="layer-grid"'));
  assert.ok(html.includes('class="layer-heatmap"'));
  assert.ok(html.includes('class="layer-annotations"'));
  assert.ok(html.includes('class="metrics-table"'));
  assert.ok(html.includes('grid-baseline'));
  assert.ok(html.includes('heat-overstretched'));
  assert.ok(html.includes('overhang-box'));
  assert.ok(html.includes('hanging-box'));
  assert.ok(html.includes('Δ36.0px'));
  assert.ok(html.includes('data:image/png;base64,iVBORw0KGgo='));
  assert.ok(html.includes('src="pub.png"'));

  // 严格防 XSS：任意注入标签均已被转义，绝不出现未转义攻击载荷。
  assert.ok(!html.includes('<script>alert('));
  assert.ok(!html.includes('<img src=x onerror='));
  assert.ok(!html.includes('<bad>'));
  assert.ok(html.includes('&lt;script&gt;alert(&quot;title&quot;)&lt;/script&gt;'));
  assert.ok(html.includes(escapeHtml('日文小说 <img src=x onerror=alert(2)>')));
});

test('离线 PNG 按同侧视口与 DPR 检查，正确处理非整数物理尺寸和独立对照', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-wb-png-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const png = fileURLToPath(new URL('../bindings/flutter/example/assets/horizontal.png', import.meta.url));
  const base = createBaselineDump();
  const pub = createPublicationDump();
  base.meta.viewport = { width: 360, height: 640 };
  base.meta.device_pixel_ratio = 1;
  // 现有样图为 360×640，宽向上、高向下取整均应接受。
  pub.meta.viewport = { width: 239.875, height: 426.75 };
  pub.meta.device_pixel_ratio = 1.5;
  const basePath = join(dir, 'base.json');
  const pubPath = join(dir, 'pub.json');
  const out = join(dir, 'report.html');
  const report = () => {
    writeFileSync(basePath, JSON.stringify(base));
    writeFileSync(pubPath, JSON.stringify(pub));
    runCli([
      '--baseline-json', basePath, '--baseline-png', png,
      '--publication-json', pubPath, '--publication-png', png, '--out', out,
    ]);
    return readFileSync(out, 'utf8');
  };
  const aligned = report();
  assert.equal(aligned.match(/class="stage-img"/g)?.length, 2);
  assert.ok(aligned.includes('viewBox="0 0 360 640"'));
  assert.ok(aligned.includes(`viewBox="0 0 240 ${640 / 1.5}"`));
  assert.ok(aligned.includes(`aspect-ratio: 240 / ${640 / 1.5};`));
  base.meta.viewport.width = 361;
  const mismatched = report();
  assert.equal(mismatched.match(/class="stage-img"/g)?.length, 1);
  assert.match(mismatched, /360×640.*361×640.*DPR 1/);
  assert.match(mismatched, /class="layer-backdrop"/);
  assert.equal(mismatched.match(/data:image\/png;base64,/g)?.length, 2);
  base.meta.viewport.width = 360;
  pub.meta.device_pixel_ratio = 2;
  assert.match(report(), /360×640.*239\.875×426\.75.*DPR 2/);
  delete pub.meta.device_pixel_ratio;
  assert.match(report(), /无法核对/);
  const previous = readFileSync(out, 'utf8');
  assert.throws(() => runCli([
    '--baseline-json', basePath, '--publication-json', pubPath, '--baseline-png', basePath, '--out', out,
  ]), /PNG.*IHDR/);
  assert.equal(readFileSync(out, 'utf8'), previous);
});

test('相邻段落的字形基线只匹配本行横向范围，与帧命令顺序无关', () => {
  const rect = { x: 0, y: 0, width: 200, height: 80 };
  const children = [[10, 0], [120, 4], [10, 44], [120, 40]].map(([x, y], i) => ({
    tag: 'p', path: String(i), rect,
    texts: [{ node_index: 0, clusters: [makeCluster(0, '風', x, y, 20)] }],
  }));
  const dump = { schema: 'fl-tree/2', root: { tag: 'body', rect, children } };
  const commands = [[10, 15, 20], [120, 19, 20], [10, 59, 16], [120, 57, 24], [10, 46, 10]]
    .map(([x, y, font_size]) => ({ op: 'glyph_run', font_size, glyphs: [{ x, y, x_advance: 20 }] }));
  for (const order of [commands, [...commands].reverse()]) {
    const result = analyzeLayoutDump(dump, { schema: 'fl-display/2', dpr: 2, commands: order });
    assert.deepEqual(result.lines.map(l => [l.containerPath, l.baselineY]),
      [['0', 15], ['1', 19], ['3', 57], ['2', 59]]);
  }
});

test('紧密双栏按各段的绘制基线计算步长，不把右栏首行配给左栏次行', () => {
  // 精确度量 Noto Serif 20px/30px，段内均为 A<br>A。保留字素框宽和字形前进量的精度差。
  const children = [[0, 1], [120, 13]].map(([x, y], i) => ({
    tag: 'p', path: '1/' + i, rect: { x, y, width: 100, height: 60 },
    texts: [y + 1, y + 31].map((top, j) => ({
      node_index: j * 2, clusters: [makeCluster(0, 'A', x, top, 14.109375, 27)],
    })),
  }));
  const root = { tag: 'body', rect: { x: 0, y: 0, width: 240, height: 0 }, children };
  // 左栏次行框 y = 32…59，同时包含右栏首行基线 35 和自身基线 53。
  const commands = [[0, 23], [0, 53], [120, 35], [120, 65]].map(([x, y]) => ({
    op: 'glyph_run', font_size: 20, glyphs: [{ x, y, x_advance: 14.1, y_advance: 0 }],
  }));
  const result = analyzeLayoutDump({ root }, { schema: 'fl-display/2', dpr: 2, commands });
  assert.deepEqual(result.lineSteps, [30, 30]);
  // 仅靠字素框估计也会得到等距步长，须确认匹配到了真实原点。
  assert.deepEqual(result.baselineYs, [23, 35, 53, 65]);
});

test('局部变换与嵌套裁剪不干扰组外横排行的基线匹配', () => {
  const rect = { x: 10, y: 0, width: 20, height: 20 };
  const root = { tag: 'p', rect, texts: [{ clusters: [makeCluster(0, '海', 10, 0, 20)] }] };
  const commands = [
    { op: 'push_transform', matrix: [1, 0, 0, 0, 1, 120, 0, 0, 1] },
    { op: 'push' }, { op: 'push_path' }, { op: 'pop' }, { op: 'pop' },
    { op: 'glyph_run', font_size: 32, glyphs: [{ x: 10, y: 11 }] },
    { op: 'pop' },
    { op: 'glyph_run', font_size: 20, glyphs: [{ x: 10, y: 15 }] },
    { op: 'glyph_run', font_size: 24, glyphs: [{ x: 80, y: 18 }] },
  ];
  assert.deepEqual(analyzeLayoutDump({ root }, { commands }).baselineYs, [15]);
});

test('横向相接不算重叠，缺少横坐标的帧保留纵向匹配', () => {
  const rect = { x: 10, y: 0, width: 20, height: 20 };
  const root = { tag: 'p', rect, texts: [{ clusters: [makeCluster(0, '海', 10, 0, 20)] }] };
  const baseline = glyphs => analyzeLayoutDump({ root },
    { commands: [{ op: 'glyph_run', font_size: 20, glyphs }] }).baselineYs;
  assert.deepEqual(baseline([{ x: 0, y: 13, x_advance: 10 }, { x: 30, y: 13, x_advance: 10 }]), [16]);
  assert.deepEqual(baseline([{ x: 5, y: 13, x_advance: 10 }]), [13]);
  assert.deepEqual(baseline([{ x: 35, y: 13, x_advance: -10 }]), [13]);
  assert.deepEqual(baseline([{ x: 10, y: 13 }]), [13]);
  assert.deepEqual(baseline([{ x: 30, y: 13, x_advance: 0 }]), [16]);
  assert.deepEqual(baseline([{ y: 13 }]), [13]);
});

test('嵌套平移和正向缩放按父子顺序合成，裁剪和弹栈不改变其他行', () => {
  const rect = { x: 0, y: 0, width: 280, height: 180 };
  const children = [[10, 0], [120, 80], [202, 80]].map(([x, y], i) => ({
    tag: 'p', path: String(i), rect,
    texts: [{ node_index: 0, clusters: [makeCluster(0, '風', x, y, 20)] }],
  }));
  const dump = { schema: 'fl-tree/2', root: { tag: 'body', rect, children } };
  const commands = [
    { op: 'push_transform', matrix: [2, 0, 100, 0, 1.5, 70, 0, 0, 1] },
    { op: 'push' },
    { op: 'push_transform', matrix: [1, 0, 4, 0, 1, 5, 0, 0, 1] },
    // 局部 [0, 8) 投影为 [108, 124)，与第二行相交。基线 11 投影到 94。
    { op: 'glyph_run', font_size: 20, glyphs: [{ x: 0, y: 11, x_advance: 8 }] },
    { op: 'pop' }, { op: 'pop' },
    { op: 'glyph_run', font_size: 20, glyphs: [{ x: 51, y: 18, x_advance: 10 }] },
    { op: 'pop' },
    { op: 'glyph_run', font_size: 20, glyphs: [{ x: 10, y: 15 }] },
  ];
  const frame = { schema: 'fl-display/2', dpr: 2, commands };
  const saved = structuredClone(frame);
  const result = analyzeLayoutDump(dump, frame);
  assert.deepEqual(result.lines.map(l => [l.containerPath, l.baselineY]), [['0', 15], ['1', 94], ['2', 97]]);
  assert.deepEqual(frame, saved);
});

test('分组内已展平的轮廓缩放不重复作用于原点，非水平字形保持估计', () => {
  const rect = { x: 110, y: 90, width: 20, height: 20 };
  const root = { tag: 'p', rect, texts: [{ clusters: [makeCluster(0, '海', 110, 90, 20)] }] };
  const commands = [
    { op: 'push_transform', matrix: [1, 0, 100, 0, 1, 90, 0, 0, 1] },
    { op: 'glyph_run', font_size: 20, linear: [1.5, 0, 0, 1.25], glyphs: [{ x: 10, y: 14 }] },
    { op: 'pop' },
  ];
  assert.deepEqual(analyzeLayoutDump({ root }, { commands }).baselineYs, [104]);
  commands[1].linear = [0, 1, -1, 0];
  assert.deepEqual(analyzeLayoutDump({ root }, { commands }).baselineYs, [106]);
  commands[1].linear = [1, 0, 0, 1];
  commands[1].glyphs[0].y_advance = 20;
  assert.deepEqual(analyzeLayoutDump({ root }, { commands }).baselineYs, [106]);
});

test('跳过旋转、斜切、透视、翻转和异常矩阵的子树，弹栈后恢复基线匹配', () => {
  const rect = { x: 10, y: 0, width: 20, height: 20 };
  const root = { tag: 'p', rect, texts: [{ clusters: [makeCluster(0, '海', 10, 0, 20)] }] };
  for (const matrix of [
    [0, -1, 0, 1, 0, 0, 0, 0, 1], [1, 0.1, 0, 0, 1, 0, 0, 0, 1],
    [1, 0, 0, 0, 1, 0, 0.01, 0, 1], [-1, 0, 40, 0, 1, 0, 0, 0, 1],
    [1, 0, 0, 0, 0, 0, 0, 0, 1], [1, 0, 0, 0, Infinity, 0, 0, 0, 1], [], null,
  ]) {
    const commands = [
      { op: 'push_transform', matrix },
      { op: 'push_transform', matrix: [1, 0, 0, 0, 1, 1, 0, 0, 1] },
      { op: 'glyph_run', font_size: 20, glyphs: [{ x: 10, y: 12 }] },
      { op: 'pop' }, { op: 'pop' },
    ];
    assert.deepEqual(analyzeLayoutDump({ root }, { commands }).baselineYs, [16]);
    commands.push({ op: 'glyph_run', font_size: 16, glyphs: [{ x: 10, y: 14 }] });
    assert.deepEqual(analyzeLayoutDump({ root }, { commands }).baselineYs, [14]);
  }
});

test('非整数平移不舍入，嵌套后的每一条正文基线均保留小数', () => {
  const rect = { x: 0, y: 0, width: 100, height: 120 };
  const root = { tag: 'p', rect, texts: [{ clusters:
    [0, 36, 72].map((y, i) => makeCluster(i, '海', 0.42, y + 0.78, 18)) }] };
  const commands = [
    { op: 'push_transform', matrix: [1, 0, 0.23, 0, 1, 0.37, 0, 0, 1] },
    { op: 'push_transform', matrix: [1, 0, 0.19, 0, 1, 0.41, 0, 0, 1] },
    ...[16, 52, 88].map(y => ({ op: 'glyph_run', font_size: 18, glyphs: [{ x: 0, y, x_advance: 18 }] })),
    { op: 'pop' }, { op: 'pop' },
  ];
  const result = analyzeLayoutDump({ root }, { schema: 'fl-display/2', commands });
  assert.deepEqual(result.baselineYs, [16.78, 52.78, 88.78]);
  assert.deepEqual(result.lineSteps, [36, 36]);
  assert.equal(result.baselineCoverage, undefined);
});

test('正文与旋转侧栏并存时保留全量行距，单列有帧依据的连续段内步长', () => {
  const rect = { x: 0, y: 0, width: 300, height: 130 };
  const children = [[10, [0, 36, 72]], [220, [20, 24]]].map(([x, ys], i) => ({
    tag: 'p', path: String(i), rect,
    texts: [{ clusters: ys.map((y, j) => makeCluster(j, '文', x, y, 18)) }],
  }));
  const dump = { root: { tag: 'body', rect, children } };
  const commands = [
    ...[15, 51, 87].map(y => ({ op: 'glyph_run', font_size: 18, glyphs: [{ x: 10, y, x_advance: 18 }] })),
    { op: 'push_transform', matrix: [0, -1, 237, 1, 0, 20, 0, 0, 1] },
    { op: 'glyph_run', font_size: 26, glyphs: [{ x: 0, y: 17 }, { x: 4, y: 17 }] },
    { op: 'pop' },
  ];
  const result = analyzeLayoutDump(dump, { commands });
  assert.deepEqual(result.lineSteps, [36, 36, 4]);
  assert.equal(result.metrics.lineCount, 5);
  assert.ok(result.metrics.lineStepStdDev > 15);
  assert.deepEqual(result.baselineCoverage, {
    matchedLines: 3, estimatedLines: 2, matchedSteps: [36, 36], matchedStepStdDev: 0,
  });
  const html = renderWorkbenchHtml({ cases: [{ baseline: { dump }, publication: { analysis: result } }] });
  assert.match(html, /估计 2 行/);
  assert.match(html, /段内实测步长 2 个/);
  assert.match(html, /基线覆盖不完整/);
  const broken = analyzeLayoutDump(dump, { commands: commands.filter(c => c.glyphs?.[0]?.y !== 51) });
  assert.equal(broken.lineSteps.length, 3);
  assert.deepEqual(broken.baselineCoverage.matchedSteps, []);
  assert.equal(broken.baselineCoverage.matchedStepStdDev, null);
});

test('工作台禁止报告覆盖输入文件和别名，允许其他目录中的同名目标', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-wb-output-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const files = [
    ['--baseline-json', 'a.json', JSON.stringify(createBaselineDump())],
    ['--publication-json', 'b.json', JSON.stringify(createPublicationDump())],
    ['--baseline-frame', 'a.frame.json', JSON.stringify(createPublicationFrame())],
    ['--publication-frame', 'b.frame.json', JSON.stringify(createPublicationFrame())],
    ['--baseline-png', 'a.png', readFileSync(new URL('../bindings/flutter/example/assets/horizontal.png', import.meta.url))],
    ['--publication-png', 'b.png', readFileSync(new URL('../bindings/flutter/example/assets/vertical.png', import.meta.url))],
  ];
  const args = files.flatMap(([flag, name, bytes]) => {
    const path = join(dir, name);
    writeFileSync(path, bytes);
    return [flag, path];
  });
  for (const [, name, bytes] of files) {
    const path = join(dir, name);
    assert.throws(() => runCli([...args, '--out', path]), /--out.*覆盖输入/);
    assert.deepEqual(readFileSync(path), Buffer.from(bytes));
  }
  const source = join(dir, 'a.json');
  const alias = join(dir, 'report.html');
  linkSync(source, alias);
  assert.throws(() => runCli([...args, '--out', alias]), /--out.*覆盖输入/);
  assert.throws(() => runCli([...args, '--out', relative(process.cwd(), source)]), /--out.*覆盖输入/);
  assert.equal(readFileSync(source, 'utf8'), JSON.stringify(createBaselineDump()));

  const input = join(dir, 'case.html');
  writeFileSync(input, '<p>待排版</p>');
  assert.throws(() => runCli([
    '--run-fl-engine', join(dir, 'missing-engine'), '--case', input, '--out', input,
  ]), /--out.*覆盖输入/);
  assert.equal(readFileSync(input, 'utf8'), '<p>待排版</p>');
  const executable = join(dir, 'engine');
  writeFileSync(executable, '不得截断');
  assert.throws(() => runCli([
    '--run-fl-engine', executable, '--case', input, '--out', executable,
  ]), /--out.*覆盖输入/);
  assert.equal(readFileSync(executable, 'utf8'), '不得截断');

  mkdirSync(join(dir, 'reports'));
  const output = join(dir, 'reports', 'a.json');
  writeFileSync(output, '旧报告');
  runCli([...args, '--out', output]);
  assert.match(readFileSync(output, 'utf8'), /^<!doctype html>/);
  assert.equal(readFileSync(source, 'utf8'), JSON.stringify(createBaselineDump()));
});

test('parseCliArgs 与离线 runCli 端到端生成报告并在结束时清理临时目录', () => {
  assert.throws(() => parseCliArgs([]), /--out/);
  assert.throws(() => parseCliArgs(['--out', 'a.html', '--unknown']), /未知参数/);
  assert.throws(
    () => parseCliArgs(['--baseline-json', 'a.json', '--run-fl-engine', 'bin', '--out', 'r.html']),
    /不能同时混用/,
  );

  const runnerOpts = parseCliArgs([
    '--run-fl-engine', 'target/debug/fl-engine',
    '--case', 'demo.html',
    '--lang', 'ja',
    '--out', 'report.html',
  ]);
  assert.equal(runnerOpts.runFlEngine, 'target/debug/fl-engine');
  assert.equal(runnerOpts.lang, 'ja');

  // 使用 os.tmpdir()（由环境固定在 D:\fushi gemini\.tmp）验证离线 CLI 完整产出并清理。
  const workDir = mkdtempSync(join(tmpdir(), 'fl-wb-test-'));
  try {
    const basePath = join(workDir, 'base.json');
    const pubPath = join(workDir, 'pub.json');
    const framePath = join(workDir, 'pub.frame.json');
    const outPath = join(workDir, 'report.html');

    writeFileSync(basePath, JSON.stringify(createBaselineDump()), 'utf8');
    writeFileSync(pubPath, JSON.stringify(createPublicationDump()), 'utf8');
    writeFileSync(framePath, JSON.stringify(createPublicationFrame()), 'utf8');

    const written = runCli([
      '--baseline-json', basePath,
      '--publication-json', pubPath,
      '--publication-frame', framePath,
      '--case-name', '日文小说对比',
      '--out', outPath,
    ]);
    assert.equal(written, outPath);

    const report = readFileSync(outPath, 'utf8');
    assert.ok(report.startsWith('<!doctype html>'));
    assert.ok(report.includes('日文小说对比'));
    assert.ok(report.includes('0.000 px'));
  } finally {
    rmSync(workDir, { recursive: true, force: true });
  }
});

/** 单段两栏，列内步长 32px。片段顺序可与屏幕横坐标相反。 */
function columnExample({ shift = 0, rtl = false, one = false } = {}) {
  const rect = { x: 0, y: 0, width: 240, height: 128 };
  const fragments = [0, 140].map(x => ({ x, y: x ? 32 : 32 + shift, width: 100, height: one ? 20 : 52 }));
  if (rtl) fragments.reverse();
  const clusters = fragments.flatMap(({ x, y }, i) => {
    const widths = i ? [60, 10] : [100, 90];
    return widths.slice(0, one ? 1 : 2).map((width, j) => ({
      offset: i * (one ? 1 : 2) + j, text: '字', rects: [{ x, y: y + j * 32, width, height: 20 }],
    }));
  });
  const paragraph = {
    path: '0', tag: 'p', rect: { x: 0, y: 32, width: 240, height: fragments[0].height + shift },
    fragments, children: [{ path: '0/0', tag: 'span', texts: [{ node_index: 0, clusters }] }],
  };
  return { schema: 'fl-tree/2', root: { tag: 'body', path: '', rect, children: [paragraph] } };
}

test('同段等高双栏独立聚行，栏间空白不计字距', () => {
  const a = analyzeLayoutDump(columnExample());
  assert.deepEqual(a.lines.map(l => [l.contentWidth, l.availableWidth]), [[100, 100], [60, 100], [90, 100], [10, 100]]);
  assert.deepEqual(a.lineSteps, [32, 32]);
  assert.deepEqual(a.spacingGaps, []);
  assert.deepEqual(a.lines.map(l => l.index), [0, 1, 2, 3]);
});

test('双栏中的悬挂标点和字素矩形向外取整不破坏栏归属、段尾与帧基线', () => {
  // 两栏同段，右栏基线因注音下移 3px。整段若退回并集框，会误报 3 / 25px 交替行距。
  const rect = { x: 16, y: 16, width: 328, height: 87 };
  const fragments = [16, 196].map(x => ({ ...rect, x, width: 148 }));
  const clusters = [makeCluster(0, '「', 0, 18, 16, 24)];
  const commands = [];
  for (const [i, { x }] of fragments.entries()) {
    for (let row = 0; row < 3; row++) {
      const y = 18 + i * 3 + row * 28;
      const tail = i === 1 && row === 2;
      clusters.push(makeCluster(clusters.length, '甲', x, y, 16, 24));
      clusters.push(makeCluster(clusters.length, '乙', x + 16, y, tail ? 16 : 132 + 1 / 64, 24));
      commands.unshift({
        op: 'glyph_run', font_size: 16, linear: [1, 0, 0, 1],
        glyphs: [{ x, y: y + 19, x_advance: 16, y_advance: 0 }],
      });
    }
  }
  const root = { tag: 'p', path: '1', rect, fragments, texts: [{ clusters }] };
  const analysis = analyzeLayoutDump({ root }, { schema: 'fl-display/2', commands });
  assert.deepEqual(analysis.baselineYs, [37, 40, 65, 68, 93, 96]);
  assert.deepEqual(analysis.lineSteps, [28, 28, 28, 28]);
  assert.deepEqual(analysis.gridStepPairs.map(pair => pair.rect.x), [16, 16, 196, 196]);
  assert.ok(analysis.lines.every(l => l.availableWidth === 148));
  assert.equal(analysis.metrics.avgFillRatio, 1);
  assert.equal(analysis.metrics.lineStepStdDev, 0);
  assert.deepEqual(analysis.hangingBoxes.map(b => b.char), ['「']);
  assert.deepEqual(analysis.spacingGaps, []);
  const html = renderWorkbenchHtml({ cases: [{ baseline: { analysis }, publication: { analysis } }] });
  assert.match(html, /x1="16\.00" y1="37\.00" x2="164\.00"/);
  assert.match(html, /x1="196\.00" y1="40\.00" x2="344\.00"/);
  assert.equal(html.match(/Δ28\.0px/g)?.length, 8);
  assert.doesNotMatch(html, /Δ(?:3|25)\.0px/);
});

test('跨行 Ruby 仅用当前行的基文与注音片段量宽、定位探出并画框', () => {
  const rect = { x: 8, y: 8, width: 90, height: 84 };
  const fragments = [
    { x: 80, y: 8, width: 18, height: 26 },
    { x: 8, y: 37, width: 81, height: 26 },
    { x: 8, y: 66, width: 18, height: 26 },
  ];
  const rt = fragments.map((r, i) => ({
    x: r.x - (i === 1 ? 2 : 0), y: r.y - 7,
    width: r.width + (i === 1 ? 5 : 0), height: 13,
  }));
  const ruby = {
    tag: 'ruby', path: '1/0', rect, fragments,
    texts: [{ clusters: fragments.map(({ x, y }, i) => makeCluster(i, '字', x, y, 18, 26)) }],
    children: [{ tag: 'rt', rect: { x: 6, y: 1, width: 92, height: 71 }, fragments: rt }],
  };
  const root = {
    tag: 'p', path: '1', rect, children: [ruby],
    texts: [{ clusters: [makeCluster(0, '前', 8, 8, 72, 26), makeCluster(1, '後', 26, 66, 36, 26)] }],
  };
  const analysis = analyzeLayoutDump({ meta: { viewport: { width: 360, height: 120 } }, root });
  assert.equal(analysis.metrics.rubyCount, 1);
  assert.deepEqual(analysis.lines.map(l => [l.startX, l.endX]), [[8, 98], [8, 89], [8, 62]]);
  assert.deepEqual(analysis.spacingGaps, []);
  assert.deepEqual(analysis.overhangSpans.map(s => [s.side, s.overhangPx, s.rubyRect.y]),
    [['start', 2, 37], ['end', 3, 37]]);
  const html = renderWorkbenchHtml({ cases: [{ baseline: { analysis }, publication: { analysis } }] });
  assert.equal(html.match(/class="ruby-base-box"/g)?.length, 6);
  assert.equal(html.match(/class="ruby-rt-box"/g)?.length, 6);
  assert.equal(html.match(/<text x="302\.00" [^>]*class="grid-step-label"/g)?.length, 4);
});

test('空白行不污染下一个行号的帧证据，缺失行与跨栏缝隙均不参加实测步长', () => {
  const dump = columnExample();
  const p = dump.root.children[0];
  p.children[0].texts[0].clusters.unshift(makeCluster(8, ' ', 0, 38, 4, 4));
  const commands = [[0, 48], [0, 80], [140, 48]].map(([x, y]) => ({
    op: 'glyph_run', linear: [1, 0, 0, 1], font_size: 20, glyphs: [{ x, y, x_advance: 20, y_advance: 0 }],
  }));
  const analysis = analyzeLayoutDump(dump, { schema: 'fl-display/2', commands });
  assert.equal(analysis.metrics.lineCount, 4);
  assert.deepEqual(analysis.lineSteps, [32, 32]);
  assert.deepEqual(analysis.baselineCoverage, {
    matchedLines: 3, estimatedLines: 1, matchedSteps: [32], matchedStepStdDev: null,
  });
});

test('重复横坐标的裁剪按纵向区间匹配，交叠行不能共用歧义字形', () => {
  const rect = { x: 0, y: 0, width: 120, height: 400 };
  const clusters = [80, 0, 20, 25].flatMap((y, i) => [
    makeCluster(3 * i, '甲', 0, y, 20), makeCluster(3 * i + 1, ' ', 20, y, 8),
    makeCluster(3 * i + 2, '乙', 28, y, 20),
  ]);
  const dump = { root: { tag: 'p', rect, texts: [{ clusters }] } };
  const commands = [
    { op: 'push', clip: { rect: { ...rect, width: 24 } } },
    ...[96, 32, 16].map(y => ({ op: 'glyph_run', glyphs: [{ x: 20, y, x_advance: 8 }] })),
    { op: 'pop' },
  ];
  const side = { dump, frame: { schema: 'fl-display/2', commands }, pngDataUrl: 'data:image/png;base64,AA==' };
  const html = renderWorkbenchHtml({ cases: [{ baseline: side, publication: side }] });
  const clipped = [...html.matchAll(/<rect x="20" y="(\d+)" width="4" [^>]*heat-screenshot-only"/g)];
  assert.deepEqual(clipped.map(m => m[1]), ['0', '80', '0', '80']);
});

test('片段阅读顺序从右向左，保留视觉顺序并忽略尾部空片段', () => {
  const dump = columnExample({ rtl: true });
  dump.root.children[0].fragments.push({ x: 280, y: 32, width: 100, height: 52 });
  dump.root.children[0].rect.width = 380;
  const a = analyzeLayoutDump(dump);
  assert.deepEqual(a.lines.map(l => l.contentWidth), [60, 100, 10, 90]);
  // 右栏行距缩至 28px，应在左栏的 32px 之前输出。
  dump.root.children[0].children[0].texts[0].clusters[1].rects[0].y -= 4;
  assert.deepEqual(analyzeLayoutDump(dump).lineSteps, [28, 32]);
});

test('各片段均只有一行时，不把跨栏高差当行距', () => {
  const a = analyzeLayoutDump(columnExample({ shift: 12, one: true }));
  assert.deepEqual(a.lineSteps, []);
});

test('中间空白栏不截断段落，前栏的末行计入填充率，窄缝也计为字距观测', () => {
  const rect = { x: 0, y: 0, width: 340, height: 100 };
  const fragments = [240, 120, 0].map(x => ({ ...rect, x, width: 100 }));
  const clusters = [
    makeCluster(0, '甲', 240, 0, 40), makeCluster(1, '乙', 280.25, 0, 39.75),
    makeCluster(2, ' ', 120, 36, 20), makeCluster(3, '丙', 0, 70, 20),
  ];
  const root = { tag: 'p', rect, fragments, texts: [{ clusters }] };
  const analysis = analyzeLayoutDump({ root });
  assert.deepEqual(analysis.lines.map(l => l.contentWidth), [80, 20]);
  assert.equal(analysis.metrics.avgFillRatio, 0.8);
  assert.deepEqual(analysis.lineSteps, []);
  assert.equal(analysis.spacingSampleCount, 1);
  assert.deepEqual(analysis.spacingGaps, []);
});

test('相接的栏没有栏沟，跨栏字素交错时仍各自按 2px 容差聚行', () => {
  const rect = { x: 0, y: 0, width: 120, height: 24 };
  const fragments = [0, 60].map(x => ({ ...rect, x, width: 60 }));
  const clusters = [
    makeCluster(0, '今', 20, 0, 20), makeCluster(1, '天', 40, 2, 20),
    makeCluster(2, '天', 60, 1, 20), makeCluster(3, '晴', 80, 3, 20),
  ];
  const root = { path: '', tag: 'p', rect, fragments, texts: [{ node_index: 0, clusters }] };
  const a = analyzeLayoutDump({ schema: 'fl-tree/2', root });
  assert.deepEqual(a.lines.map(l => [l.startX, l.contentWidth, l.clusterCount]), [[20, 40, 2], [60, 40, 2]]);
  assert.deepEqual(a.lineSteps, []);
});

test('普通段落和缺片段的宽行维持原布局，不能按大空隙推断分栏', () => {
  const dump = columnExample();
  const p = dump.root.children[0];
  delete p.fragments;
  const a = analyzeLayoutDump(dump);
  assert.deepEqual(a.lines.map(l => [l.contentWidth, l.availableWidth]), [[200, 240], [150, 240]]);
  assert.deepEqual(a.lineSteps, [32]);
  assert.deepEqual(a.spacingGaps.map(g => g.gapPx), [40, 50]);
  for (const fs of [
    [p.rect],
    [p.rect, p.rect],
    [{ ...p.rect, width: 90 }, { ...p.rect, x: 140, width: 100 }],
    [p.rect, null],
    [{ ...p.rect, width: 100 }, { ...p.rect, x: 140, width: 0 }],
    [{ ...p.rect, width: 100 }, { ...p.rect, x: 140, width: 100, height: 40 }],
  ]) {
    p.fragments = fs;
    assert.deepEqual(analyzeLayoutDump(dump), a);
  }
});

test('跨栏标题独立计行，标题和正文不配对，标题不缩至单栏宽度', () => {
  const dump = columnExample();
  const heading = { x: 0, y: 0, width: 240, height: 20 };
  dump.root.children.unshift({
    path: '1', tag: 'h2', rect: heading,
    texts: [{ node_index: 0, clusters: [makeCluster(0, '题', 0, 0, 210)] }],
  });
  const a = analyzeLayoutDump(dump);
  assert.equal(a.metrics.lineCount, 5);
  assert.equal(a.lines[0].availableWidth, 240);
  assert.equal(a.lines[0].contentWidth, 210);
  assert.deepEqual(a.lineSteps, [32, 32]);
});

test('四栏错位且各栏宽度不同，字距和行距仅取同一片段内的相邻项', () => {
  const rect = { x: 0, y: 0, width: 460, height: 96 };
  const fragments = [100, 80, 110, 100].map((width, i) => ({
    x: i * 120, y: i ? 0 : 12, width, height: i === 0 || i === 3 ? 64 : 96,
  }));
  const clusters = [];
  for (const f of fragments) {
    for (let y = f.y; y < f.y + f.height; y += 32) {
      clusters.push(makeCluster(clusters.length, '春', f.x, y, 20));
      clusters.push(makeCluster(clusters.length, '风', f.x + 25, y, 20));
    }
  }
  const root = { path: '', tag: 'p', rect, fragments, texts: [{ node_index: 0, clusters }] };
  const a = analyzeLayoutDump({ schema: 'fl-tree/2', root });
  assert.equal(a.lines.length, 10);
  assert.deepEqual(a.lineSteps, [32, 32, 32, 32, 32, 32]);
  assert.equal(a.spacingGaps.length, 10);
  for (const line of a.lines) {
    const width = fragments.find(f => f.x === line.startX).width;
    assert.equal(line.availableWidth, width);
    assert.equal(line.contentWidth, 45);
    assert.equal(line.fillRatio, 45 / width);
  }
  for (const gap of a.spacingGaps) {
    assert.equal(gap.gapPx, 5);
    assert.equal(a.lines[gap.lineIndex].startX + 20, gap.x);
    assert.equal(a.lines[gap.lineIndex].topY, gap.y);
  }
});

test('工作台保留截图失败时可恢复的结构底图', () => {
  const dump = createBaselineDump();
  const html = renderWorkbenchHtml({ cases: [{
    name: '截图回退',
    baseline: { dump, pngPath: 'screenshot.png' },
    publication: { dump },
  }] });
  assert.match(html, /class="stage-img" src="screenshot\.png"/);
  assert.match(html, /<g class="layer-backdrop image-fallback"><rect/);
  assert.match(html, /<g class="layer-backdrop"><rect/);
  assert.match(html, /\.stage-img \+ \.overlay-svg \.image-fallback \{ display: none; \}/);
  assert.match(html, /截图加载失败，已切换为线框/);
});

test('多用例报告区分空页、间隔不足和有实测依据的零差值', () => {
  const ys = [0, 30, 60, 100];
  const side = (n, paired = true) => ({ dump: {
    schema: 'fl-tree/2',
    root: { tag: 'body', path: '', rect: { x: 0, y: 0, width: 100, height: 200 },
      texts: [{ node_index: 0, clusters: ys.slice(0, n).flatMap((y, i) => {
        const first = makeCluster(2 * i, '文', 0, y, 20);
        return paired ? [first, makeCluster(2 * i + 1, '字', 20, y, 20)] : [first];
      }) }] },
  }, frame: {
    schema: 'fl-display/2', commands: ys.slice(0, n).map(y => ({
      op: 'glyph_run', font_size: 20, linear: [1, 0, 0, 1],
      glyphs: (paired ? [0, 20] : [0]).map(x => ({ x, y: y + 16, x_advance: 20, y_advance: 0 })),
    })),
  } });
  const empty = analyzeLayoutDump(side(0).dump);
  assert.equal(empty.metrics.avgFillRatio, 0);
  const full = side(3);
  const unpaired = side(3, false);
  const measuredSpacing = analyzeLayoutDump(full.dump);
  const missingSpacing = analyzeLayoutDump(unpaired.dump);
  assert.equal(measuredSpacing.metrics.maxStretchPx, 0);
  assert.equal(missingSpacing.metrics.maxStretchPx, 0);
  assert.equal(measuredSpacing.spacingSampleCount, 3);
  assert.equal(missingSpacing.spacingSampleCount, 0);
  const cases = [0, 1, 2, 3].map((n) => ({ baseline: side(4), publication: side(n) }));
  cases.push({ baseline: full, publication: full }, { baseline: side(0), publication: full },
    { baseline: full, publication: unpaired });
  const html = renderWorkbenchHtml({ cases });
  const tables = [...html.matchAll(/<tbody>([\s\S]*?)<\/tbody>/g)].map((m) => m[1]);
  assert.equal(tables.length, cases.length);
  for (const i of [0, 5]) {
    assert.equal(tables[i].match(/>样本不足</g)?.length ?? 0, 3);
    assert.doesNotMatch(tables[i], /持平|优于基线|需关注/);
  }
  for (const i of [1, 2]) assert.equal(tables[i].match(/>样本不足</g)?.length ?? 0, 1);
  assert.match(tables[3], /优于基线/);
  assert.equal(tables[4].match(/>持平</g)?.length ?? 0, 3);
  const spacingRow = tables[6].match(/<tr>\s*<td>最大字距拉伸[\s\S]*?<\/tr>/)?.[0];
  assert.match(spacingRow, /0\.00 px[\s\S]*?<td>—<\/td>[\s\S]*?>样本不足</);
  assert.throws(() => renderWorkbenchHtml({ cases: [{ baseline: full }] }), /缺少/);
});

test('预分析数据缺失或非有限时不把指标强转为零，其他项仍可比较', () => {
  const analysis = analyzeLayoutDump(createPublicationDump(), createPublicationFrame());
  const render = (metrics) => renderWorkbenchHtml({ cases: [{
    baseline: { analysis }, publication: { analysis: { ...analysis, metrics } },
  }] });
  const partial = render({ ...analysis.metrics, lineStepStdDev: undefined,
    avgFillRatio: null, maxStretchPx: NaN });
  assert.equal(partial.match(/>样本不足</g)?.length ?? 0, 3);
  assert.doesNotMatch(partial, /需关注|优于基线|持平|— px/);
  assert.equal(render({ ...analysis.metrics, avgFillRatio: Infinity }).match(/>持平</g)?.length ?? 0, 2);
  const short = renderWorkbenchHtml({ cases: [{
    baseline: { analysis }, publication: { analysis: { ...analysis, lineSteps: [36] } },
  }] });
  assert.equal(short.match(/>样本不足</g)?.length ?? 0, 1);
  const missing = render(undefined);
  assert.equal(missing.match(/>样本不足</g)?.length ?? 0, 3);
  assert.doesNotMatch(missing, /undefined|NaN|— px/);
  const legacy = { ...analysis };
  delete legacy.spacingSampleCount;
  const legacyReport = renderWorkbenchHtml({ cases: [{ baseline: { analysis }, publication: { analysis: legacy } }] });
  assert.equal(legacyReport.match(/>持平</g)?.length ?? 0, 3);
});

test('两轴前进量共存时停用整页横排指标，保留页面和另一侧可用的网格', () => {
  const dump = createPublicationDump();
  const frame = createPublicationFrame();
  // 纵中横与横竖混排都可能产生这组前进量，不能宣称已经识别具体的 CSS 模式。
  frame.commands.push({ op: 'glyph_run', glyphs: [{ x: 100, y: 10, x_advance: 0, y_advance: -16 }] });
  const analysis = analyzeLayoutDump(dump, frame);
  assert.equal(analysis.flowEvidence, 'mixed-advances');
  assert.equal(analysis.metrics, null);
  assert.equal(analysis.lineStepStdDev, null);
  assert.ok(analysis.blockRects.length);
  for (const key of ['lines', 'spacingGaps', 'overhangSpans', 'rubyBoxes', 'hangingBoxes']) {
    assert.deepEqual(analysis[key], []);
  }
  const html = renderWorkbenchHtml({ cases: [{
    baseline: { dump, frame: createPublicationFrame() }, publication: { analysis, pngPath: 'mixed.png' },
  }] });
  assert.ok(html.includes('横纵两轴的字形前进量'));
  assert.ok(html.includes('src="mixed.png"'));
  assert.equal(html.match(/class="grid-baseline"/g)?.length, 4);
  assert.doesNotMatch(html, /<table|优于基线|持平|需关注/);
});

test('分组内的局部前进量不证明书写方向，直接侧转的字形可停止横排评分', () => {
  const dump = createPublicationDump();
  const run = createPublicationFrame().commands[0];
  const rotate = { op: 'push_transform', matrix: [0, -1, 100, 1, 0, 0, 0, 0, 1] };
  const pop = { op: 'pop' };
  const analyze = (...commands) => analyzeLayoutDump(dump, { schema: 'fl-display/2', commands });
  const rotated = analyze(rotate, { op: 'push' }, { op: 'push_effect' }, pop, run, pop, pop);
  assert.equal(rotated.flowEvidence, 'unverified');
  assert.ok(rotated.metrics);
  const groupedVertical = analyze(rotate, {
    ...run, glyphs: [{ x: 10, y: 10, x_advance: 0, y_advance: 16 }],
  }, pop);
  assert.equal(groupedVertical.flowEvidence, 'unverified');
  const sideways = analyze({ ...run, linear: [0, 1, -1, 0] });
  assert.equal(sideways.flowEvidence, 'nonhorizontal-glyph-axis');
  assert.equal(sideways.metrics, null);
  const incompleteSideways = analyze({ ...run, linear: [0, 1, -1, 0], glyphs: [{ x: 10, y: 10 }] });
  assert.equal(incompleteSideways.flowEvidence, 'unverified');
  assert.ok(incompleteSideways.metrics);
  const plain = analyze(rotate, { op: 'box' }, pop, { ...run, linear: [1, 0, -0.25, 1] });
  assert.equal(plain.flowEvidence, 'horizontal-advances');
  assert.equal(plain.metrics.lineCount, 4);
  const page = { analysis: plain };
  const html = renderWorkbenchHtml({ cases: [{ baseline: page, publication: page }] });
  assert.ok(html.includes('持平'));
  const uncertain = renderWorkbenchHtml({ cases: [{ baseline: page, publication: { analysis: rotated } }] });
  assert.ok(uncertain.includes('方向未核实'));
  assert.doesNotMatch(uncertain, /优于基线|持平|需关注/);
  assert.equal(analyze({ ...run, linear: undefined }).flowEvidence, 'unverified');
});

test('描边字形可核对方向但不提供正文基线，缺测时逐项保留判定依据', () => {
  const rect = { x: 0, y: 0, width: 80, height: 90 };
  const clusters = [0, 30, 60].map((y, i) => makeCluster(i, '文', 0, y, 20));
  const dump = { root: { tag: 'p', rect, texts: [{ clusters }] } };
  const stroke = { op: 'glyph_stroke', linear: [1, 0, 0, 1],
    glyphs: [{ x: 0, y: 12, x_advance: 20, y_advance: 0 }] };
  const frame = { schema: 'fl-display/2', commands: [stroke] };
  const analysis = analyzeLayoutDump(dump, frame);
  assert.equal(analysis.flowEvidence, 'horizontal-advances');
  assert.deepEqual(analysis.baselineYs, [16, 46, 76]);
  assert.deepEqual(analysis.baselineCoverage, {
    matchedLines: 0, estimatedLines: 3, matchedSteps: [], matchedStepStdDev: null,
  });
  const unbalanced = analyzeLayoutDump(dump, { ...frame, commands: [stroke, { op: 'pop' }] });
  assert.equal(unbalanced.flowEvidence, 'unverified');
  const html = renderWorkbenchHtml({ cases: [{ baseline: { analysis }, publication: { analysis: unbalanced } }] });
  const table = html.match(/<tbody>([\s\S]*?)<\/tbody>/)[1];
  assert.deepEqual([...table.matchAll(/<span class="badge neutral">([^<]+)<\/span>/g)].map(m => m[1]),
    ['基线覆盖不完整', '方向未核实', '样本不足', '行数 3 → 3']);
  assert.match(html, /段内实测步长 0 个，样本不足，未计算其标准差。/);
  const sideways = analyzeLayoutDump(dump, { ...frame, commands: [{ ...stroke, linear: [0, 1, -1, 0] }] });
  assert.equal(sideways.flowEvidence, 'nonhorizontal-glyph-axis');
  assert.equal(sideways.metrics, null);
});

test('不从矩阵标签及零前进量猜测方向，旧列表的纵向前进量仍能阻止误判', () => {
  const dump = createPublicationDump();
  dump.meta.variant = 'w320-h240-dpr2-f20-lh1.8-vrl-light-s1';
  const item = { op: 'glyph_run', baseline_y: 26, glyphs: [{ x_advance: 0, y_advance: 0 }] };
  assert.equal(analyzeLayoutDump(dump).flowEvidence, 'unverified');
  assert.equal(analyzeLayoutDump(dump, { items: [item] }).flowEvidence, 'unverified');
  const html = renderWorkbenchHtml({ cases: [{ baseline: { dump }, publication: { dump } }] });
  assert.ok(html.includes('方向未核实'));
  assert.doesNotMatch(html, /优于基线|持平|需关注/);
  item.glyphs.push({ x_advance: 0, y_advance: -16 });
  const vertical = analyzeLayoutDump(dump, { items: [item] });
  assert.equal(vertical.flowEvidence, 'vertical-advances');
  assert.equal(vertical.metrics, null);
});

// CHROME 指向本机 Chromium。报告和测试用例均在内存中生成。
const chrome = process.env.CHROME ?? '';

test('工作台窄屏与缩放时页面不横溢，保留完整表格、图层命中和宽屏双栏', {
  skip: !existsSync(chrome) && '需要 CHROME',
}, async (t) => {
  const { Cdp, closeBrowser, createPageTarget, evaluateString, launch, waitEmulatedMetrics } =
    await import('../conformance/reference/extract.mjs');
  const browser = await launch(chrome, 30000);
  let cdp;
  t.after(() => closeBrowser(cdp, browser));
  cdp = await Cdp.connect(browser.transport, 30000);
  const targetId = await createPageTarget(cdp);
  const { sessionId: sid } = await cdp.send('Target.attachToTarget', { targetId, flatten: true });
  const evaluate = (/** @type {string} */ js) => evaluateString(cdp, sid, js);
  const rect = { x: 0, y: 0, width: 360, height: 640 };
  const clusters = [270, 325].map(x => ({ text: '字', rects: [{ x, y: 20, width: 20, height: 20 }] }));
  const longName = 'sample'.repeat(32);
  const side = {
    label: longName + '-mode',
    dump: {
      schema: 'fl-tree/2',
      meta: { engine: longName + '-engine' },
      root: { tag: 'p', rect, texts: [{ clusters }] },
    },
  };
  const html = renderWorkbenchHtml({
    title: longName + '-title',
    cases: [
      { name: longName, description: longName + '-description', baseline: side, publication: side },
      { name: '第二个用例', baseline: side, publication: side },
    ],
  });
  await evaluate(`document.open(); document.write(${JSON.stringify(html)}); document.close(); "ok"`);
  for (const [width, zoom] of [[320, 1], [390, 1], [500, 1.25], [640, 2], [1280, 1]]) {
    await cdp.send('Emulation.setDeviceMetricsOverride', { width, height: 800, deviceScaleFactor: 1, mobile: false }, sid);
    await waitEmulatedMetrics(cdp, sid, { vw: width, vh: 800, dpr: 1 });
    const state = JSON.parse(await evaluate(`(() => {
      document.documentElement.style.zoom = ${zoom};
      window.scrollTo(0, 0);
      const grid = document.querySelector('.compare-grid');
      const [first, second] = grid.children;
      const table = document.querySelector('table');
      const container = table.parentElement;
      const regions = [...document.querySelectorAll('.metrics-scroll')];
      const names = regions.map(region => region.getAttribute('aria-label'));
      const panelOverflow = [...document.querySelectorAll('.panel-head')]
        .some(head => head.scrollWidth > head.clientWidth);
      container.scrollLeft = container.scrollWidth;
      const endVisible = table.getBoundingClientRect().right <= container.getBoundingClientRect().right + 1;
      const toggle = document.querySelector('[data-toggle=heatmap]');
      toggle.scrollIntoView({ block: 'center' });
      const button = toggle.getBoundingClientRect();
      return JSON.stringify({
        width: innerWidth, overflow: document.documentElement.scrollWidth - innerWidth,
        gridOverflow: grid.scrollWidth - grid.clientWidth, panelOverflow, endVisible, names,
        columns: first.offsetTop === second.offsetTop ? 2 : 1,
        x: button.x + button.width / 2, y: button.y + button.height / 2,
      });
    })()`));
    assert.equal(state.width, width);
    assert.equal(state.overflow, 0, `视口 ${width}，缩放 ${zoom}`);
    assert.equal(state.gridOverflow, 0);
    assert.equal(state.panelOverflow, false);
    assert.ok(state.endVisible);
    assert.deepEqual(state.names, [longName + '的排版指标', '第二个用例的排版指标']);
    assert.equal(state.columns, width === 1280 ? 2 : 1);
    for (const hidden of [true, false]) {
      for (const type of ['mousePressed', 'mouseReleased']) {
        await cdp.send('Input.dispatchMouseEvent', {
          type, x: state.x, y: state.y, button: 'left', clickCount: 1,
        }, sid);
      }
      assert.equal(await evaluate("String(document.querySelector('[data-layer=heatmap]').getClientRects().length === 0)"),
        String(hidden));
    }
    if (width === 320) {
      assert.equal(await evaluateString(cdp, sid, `new Promise(resolve => {
        const container = document.querySelector('.metrics-scroll');
        container.scrollLeft = 0;
        container.scrollIntoView({ block: 'center' });
        container.focus({ preventScroll: true });
        requestAnimationFrame(() => requestAnimationFrame(() => {
          resolve(String(document.activeElement === container));
        }));
      })`, { awaitPromise: true }), 'true');
      const key = { key: 'ArrowRight', code: 'ArrowRight', windowsVirtualKeyCode: 39 };
      await cdp.send('Input.dispatchKeyEvent', { type: 'rawKeyDown', ...key }, sid);
      try {
        const scroll = JSON.parse(await evaluateString(cdp, sid, `new Promise(resolve => {
          const deadline = performance.now() + 2500;
          const container = document.querySelector('.metrics-scroll');
          function check() {
            if (container.scrollLeft > 0 || performance.now() >= deadline) {
              resolve(JSON.stringify({ tableX: container.scrollLeft, pageX: window.scrollX }));
            } else {
              requestAnimationFrame(check);
            }
          }
          check();
        })`, { awaitPromise: true }));
        assert.ok(scroll.tableX > 0, '方向键应滚动指标表');
        assert.equal(scroll.pageX, 0, '方向键不应横移整页');
      } finally {
        await cdp.send('Input.dispatchKeyEvent', { type: 'keyUp', ...key }, sid);
      }
    }
    // 用原始 CSS 坐标推算热区中心。滚动只改变纵坐标，不能靠横向滚动移入视口。
    assert.equal(await evaluate(`(() => {
      const stage = document.querySelector('.stage');
      window.scrollBy(0, stage.getBoundingClientRect().top - 50);
      const r = stage.getBoundingClientRect();
      const hit = document.elementFromPoint(r.x + r.width * 307.5 / 360, r.y + r.height * 30 / 640);
      return String(hit?.classList.contains('heat-cell'));
    })()`), 'true');
  }
});
