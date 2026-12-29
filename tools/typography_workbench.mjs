// 阶段 5 C 泳道：多语种排版美学并排视觉与量化对比工作台（零外部依赖，仅使用 Node 标准库）。
//
// 核心纯函数模块导出：
// - `analyzeLayoutDump(dump, displayListOrFrame)`：解析 `fl-tree/2` 布局转储（及可选显示列表 / fl-display 帧），
//   提取行基线节奏、行距均匀度标准差（`lineStepStdDev`）、行填满率、字距拉伸热力分级、Ruby 探出与悬挂标点候选区间；
// - `renderWorkbenchHtml({ title, cases })`：生成单文件自包含交互式并排对比 HTML 报告（含 SVG 叠加层开关与 V2 指标表）；
// - `parseCliArgs(argv)` / `runCli(argv)`：命令行入口支持离线 JSON/PNG 对比与直接驱动 `fl-engine` 双模式渲染。

import { isEntryPoint } from './entry_point.mjs';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';

const BLOCK_TAGS = new Set([
  'article', 'aside', 'blockquote', 'body', 'dd', 'div', 'dt',
  'figcaption', 'footer', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6',
  'header', 'li', 'main', 'nav', 'p', 'pre', 'section', 'td', 'th',
]);

const ANNOTATION_TAGS = new Set(['rt', 'rtc', 'rp']);

// 行首允许悬挂的开括弧 / 引号（JLREQ cl-01 / CSS Text 4 hanging-punctuation: first）。
const HANGING_OPEN_CHARS = new Set([
  '「', '『', '（', '【', '《', '〈', '〔', '［', '｛', '“', '‘', '(', '[', '"', "'", '«', '‹',
]);

// 行尾 / 段末允许悬挂的句读、闭括弧与连字符（JLREQ cl-02/cl-06/cl-07 / CSS Text 4）。
const HANGING_END_CHARS = new Set([
  '。', '、', '．', '，', '！', '？', '：', '；',
  '」', '』', '）', '】', '》', '〉', '〕', '］', '｝', '”', '’',
  '.', ',', ';', ':', '!', '?', '-', '‐', '—', ')', ']', '"', "'", '»', '›',
]);

const NOISE_EPS = 1e-12;

/**
 * 转储没有作者样式。仅记录接触物理边界、且同侧正文未越界的悬挂候选。
 * @param {{ isSpace: boolean, rect: {x: number, width: number} }[]} items
 * @param {{ isSpace: boolean, rect: {x: number, width: number} }} item
 * @param {Set<object>} hangingSet
 * @param {object[]} hangingBoxes
 * @param {{side: 'start' | 'end', rect: {x: number, width: number}, containerRect: {x: number, width: number}}} candidate
 * @returns {void}
 */
function recordHangingCandidate(items, item, hangingSet, hangingBoxes, candidate) {
  const left = candidate.side === 'start';
  const { x, width } = candidate.containerRect;
  const boundary = left ? x - 0.5 : x + width + 0.5;
  const touches = left ? item.rect.x + item.rect.width >= boundary : item.rect.x <= boundary;
  if (!touches || !items.every((other) => other === item || other.isSpace ||
    (left ? other.rect.x >= boundary : other.rect.x + other.rect.width <= boundary))) return;
  hangingSet.add(item);
  hangingBoxes.push(candidate);
}

/**
 * @param {{x:number,y:number,width:number,height:number}} a
 * @param {{x:number,y:number,width:number,height:number}} b
 * @returns {{x:number,y:number,width:number,height:number}}
 */
function intersectRects(a, b) {
  const x = Math.max(a.x, b.x);
  const y = Math.max(a.y, b.y);
  return {
    x, y,
    width: Math.max(0, Math.min(a.x + a.width, b.x + b.width) - x),
    height: Math.max(0, Math.min(a.y + a.height, b.y + b.height) - y),
  };
}

/** @typedef {{list:object[],maxHeight:number}} WordGapColumn */

/**
 * 等宽段落可有上万行空格落在同一个 x。按纵坐标限定搜索区间，保留重叠行的全部候选。
 * @param {object[]} gaps
 * @returns {Map<number, WordGapColumn>}
 */
function indexWordGaps(gaps) {
  const byLeft = new Map();
  for (const gap of gaps) {
    if (gap.kind !== 'space') continue;
    if (!byLeft.has(gap.x)) byLeft.set(gap.x, { list: [], maxHeight: 0 });
    const group = byLeft.get(gap.x);
    group.list.push(gap);
    group.maxHeight = Math.max(group.maxHeight, gap.height);
  }
  for (const { list } of byLeft.values()) list.sort((a, b) => a.y - b.y);
  return byLeft;
}

/** @param {number[][] | undefined} radii @returns {boolean} */
function hasSquareCorners(radii) {
  return radii == null || (Array.isArray(radii) && radii.length === 4 &&
    radii.every(pair => Array.isArray(pair) && pair.length === 2 && pair.every(v => v === 0)));
}

/**
 * null 表示没有裁剪，undefined 表示无法从当前图层可靠推断矩形。
 * @param {WorkbenchRect|null|undefined} parent
 * @param {object} cmd
 * @returns {WorkbenchRect|null|undefined}
 */
function nestedClip(parent, cmd) {
  const clip = cmd.clip;
  if (parent === undefined || cmd.op !== 'push' || clip?.transform || !hasSquareCorners(clip?.radii)) {
    return undefined;
  }
  if (!clip) return parent;
  const rect = clip.rect;
  if (!isFiniteRect(rect) || rect.width < 0 || rect.height < 0) return undefined;
  return parent ? intersectRects(parent, rect) : rect;
}

/** @param {number[]|undefined} linear @returns {boolean} */
function hasHorizontalClipAxis(linear) {
  return linear === undefined || (Array.isArray(linear) && linear.length === 4 &&
    Number.isFinite(linear[0]) && linear[0] > 0 && linear[1] === 0 && linear[2] === 0 &&
    Number.isFinite(linear[3]) && linear[3] > 0);
}

/**
 * 对应 horizontal_line.rs 中字素簇左右边界的 floor_layout_unit / ceil_layout_unit。
 * 只用于关联转储，度量和热力分级仍取原始布局数据。
 * @param {Map<number, WordGapColumn>} byLeft
 * @param {object} glyph
 * @returns {object[]}
 */
function matchingWordGaps(byLeft, glyph) {
  if (!Number.isFinite(glyph?.x) || !Number.isFinite(glyph.y) ||
      !Number.isFinite(glyph.x_advance) || glyph.x_advance <= 0) return [];
  const group = byLeft.get(Math.floor(glyph.x * 64) / 64);
  if (!group) return [];
  const { list, maxHeight } = group;
  const right = Math.ceil((glyph.x + glyph.x_advance) * 64) / 64;
  const hits = [];
  for (let i = lowerBound(list, 'y', glyph.y - maxHeight); i < list.length; i++) {
    const gap = list[i];
    if (gap.y > glyph.y) break;
    if (gap.x + gap.width === right && glyph.y < gap.y + gap.height) hits.push(gap);
  }
  return hits;
}

/**
 * 无法裁剪的字形也参与配对，避免同一空格被另一条绘制命令误认成唯一命中。
 * @param {Map<object, WorkbenchRect|null>} clips
 * @param {Map<number, WordGapColumn>} byLeft
 * @param {object} run
 * @param {WorkbenchRect|null|undefined} clip
 * @returns {void}
 */
function recordWordClips(clips, byLeft, run, clip) {
  const horizontal = hasHorizontalClipAxis(run.linear);
  for (const glyph of run.glyphs) {
    const hits = matchingWordGaps(byLeft, glyph);
    for (const gap of hits) {
      const unique = hits.length === 1 && !clips.has(gap);
      clips.set(gap, unique && horizontal && !glyph.y_advance ? clip ?? null : null);
    }
  }
}

/**
 * 只限制截图上的词间热力色块。帧没有 DOM 路径，必须能唯一配对空格簇和字形。
 * @param {object[]} gaps
 * @param {object|null} frame
 * @returns {Map<object, object|null>}
 */
function wordGapClips(gaps, frame) {
  const clips = new Map();
  if ((frame?.schema !== 'fl-display/1' && frame?.schema !== 'fl-display/2') ||
      !Array.isArray(frame.commands) || Array.isArray(frame.items) ||
      !frame.commands.some(c => c?.clip?.rect)) return clips;

  const byLeft = indexWordGaps(gaps);
  if (!byLeft.size) return clips;

  const stack = [null];
  for (const cmd of frame.commands) {
    if (/^push(?:_|$)/.test(cmd?.op)) {
      stack.push(nestedClip(stack.at(-1), cmd));
    } else if (cmd?.op === 'pop') {
      if (stack.length === 1) return new Map();
      stack.pop();
    } else if (cmd?.op === 'glyph_run' && Array.isArray(cmd.glyphs)) {
      recordWordClips(clips, byLeft, cmd, stack.at(-1));
    }
  }
  return stack.length === 1 ? clips : new Map();
}

/** 严格转义 HTML 文本与属性值，防止报告中注入任意标签或脚本。 */
export function escapeHtml(value) {
  return String(value ?? '')
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#39;');
}

function isFiniteRect(rect) {
  return Boolean(
    rect &&
    typeof rect === 'object' &&
    Number.isFinite(rect.x) &&
    Number.isFinite(rect.y) &&
    Number.isFinite(rect.width) &&
    Number.isFinite(rect.height),
  );
}

function cleanZero(value) {
  return Math.abs(value) < NOISE_EPS ? 0 : value;
}

/** 只对测量时新建的数值列表排序，避免长行再复制一份数组。
 * @param {number[]} values @returns {number}
 */
function medianInPlace(values) {
  if (!values.length) return 0;
  values.sort((a, b) => a - b);
  const mid = Math.floor(values.length / 2);
  return values.length % 2 === 1 ? values[mid] : (values[mid - 1] + values[mid]) / 2;
}

function dedupSorted(values, tol = 1e-3) {
  const sorted = [...values].filter(Number.isFinite).sort((a, b) => a - b);
  const out = [];
  for (const v of sorted) {
    if (!out.length || Math.abs(v - out.at(-1)) > tol) {
      out.push(v);
    }
  }
  return out;
}

/** @typedef {{horizontal:boolean, vertical:boolean, incomplete:boolean}} FlowObservations */

/**
 * 此处只判断坐标轴方向。基线提取还需要可靠的位置，另按 composeBaselineTransform 校验。
 * @param {number[]|undefined} matrix
 * @returns {boolean}
 */
function preservesFlowAxes(matrix) {
  return Array.isArray(matrix) && matrix.length === 9 &&
    matrix[1] === 0 && matrix[3] === 0 && matrix[6] === 0 && matrix[7] === 0 &&
    matrix[0] > 0 && matrix[4] > 0 && matrix[8] > 0;
}

/**
 * @param {object} item
 * @param {boolean} transformed
 * @param {FlowObservations} observations
 * @returns {boolean} 是否发现非横向的字形轴
 */
function observeGlyphAxes(item, transformed, observations) {
  if (!Array.isArray(item.glyphs) || !item.glyphs.length) return false;
  // 变换分组内的前进量是局部坐标，不能当成视口中的文字轴。
  if (transformed) {
    observations.incomplete = true;
    return false;
  }
  const linear = item.linear;
  const hasLinear = Array.isArray(linear) && linear.length === 4 && linear.every(Number.isFinite);
  if (!hasLinear) observations.incomplete = true;
  for (const glyph of item.glyphs) {
    const x = glyph?.x_advance;
    const y = glyph?.y_advance;
    if (!Number.isFinite(x) || !Number.isFinite(y)) {
      observations.incomplete = true;
      continue;
    }
    if (x === 0 && y === 0) continue;
    // 斜体的横向剪切 c 不改变行进轴，侧转字形的 b 则非零。
    if (hasLinear && linear[1] !== 0) return true;
    observations.horizontal ||= x !== 0;
    observations.vertical ||= y !== 0;
  }
  return false;
}

/**
 * push_transform 和其他图层共用 pop，只有分组内的文字受变换影响。
 * @param {object|null} item
 * @param {boolean[]} stack
 * @param {FlowObservations} observations
 * @returns {void}
 */
function trackFlowTransform(item, stack, observations) {
  const op = item?.op;
  if (op === 'push' || (typeof op === 'string' && op.startsWith('push_'))) {
    const changed = op === 'push_transform' && !preservesFlowAxes(item.matrix);
    stack.push(changed || Boolean(stack.at(-1)));
  } else if (op === 'pop') {
    if (!stack.length) observations.incomplete = true;
    stack.pop();
  }
}

/**
 * 帧里没有字形到 DOM 块的归属。纵中横也会产生两轴前进量，因此只报告绘制证据，
 * 不从字形、矩形长宽或矩阵 variant 推断某个块的 CSS writing-mode。
 * @param {object|null} frame
 * @returns {'unverified'|'horizontal-advances'|'vertical-advances'|'mixed-advances'|'nonhorizontal-glyph-axis'}
 */
function inspectFlow(frame) {
  const legacy = Array.isArray(frame?.items);
  const commands = legacy ? frame.items : frame?.commands;
  if (!Array.isArray(commands)) return 'unverified';
  const stack = [];
  // 旧版列表没有字形旋转矩阵，仅有水平前进量时无法排除竖排侧转。
  const observations = { horizontal: false, vertical: false, incomplete: legacy };
  for (const item of commands) {
    if (item?.op !== 'glyph_run' && item?.op !== 'glyph_stroke') {
      trackFlowTransform(item, stack, observations);
      continue;
    }
    if (observeGlyphAxes(item, Boolean(stack.at(-1)), observations)) return 'nonhorizontal-glyph-axis';
  }
  const { horizontal, vertical, incomplete } = observations;
  if (vertical) return horizontal ? 'mixed-advances' : 'vertical-advances';
  return horizontal && !incomplete && !stack.length ? 'horizontal-advances' : 'unverified';
}

/** @typedef {{sx: number, sy: number, tx: number, ty: number}} BaselineTransform */

/**
 * 行主序矩阵作用于 CSS 像素列向量。只合成正向轴对齐变换，子组继承父组的限制。
 * @param {BaselineTransform | null} parent
 * @param {number[]} matrix
 * @returns {BaselineTransform | null}
 */
function composeBaselineTransform(parent, matrix) {
  if (!parent || !Array.isArray(matrix) || matrix.length !== 9 || !matrix.every(Number.isFinite)) return null;
  const [a, c, e, b, d, f, p, q, w] = matrix;
  if (a <= 0 || d <= 0 || b !== 0 || c !== 0 || p !== 0 || q !== 0 || w !== 1) return null;
  const sx = parent.sx * a;
  const sy = parent.sy * d;
  const tx = parent.sx * e + parent.tx;
  const ty = parent.sy * f + parent.ty;
  if (sx <= 0 || sy <= 0 || ![sx, sy, tx, ty].every(Number.isFinite)) return null;
  return { sx, sy, tx, ty };
}

/** @typedef {{left:number, right:number}} GlyphSpan */
/** @typedef {{baselineY:number, fontSize:number, order:number, spans?:GlyphSpan[]}} BaselineRun */
const IDENTITY_TRANSFORM = { sx: 1, sy: 1, tx: 0, ty: 0 };

/**
 * 原点是当前坐标系中的 CSS 像素。只映射每个字形自身的前进区间，不累加或乘 DPR。
 * 仅未变换的旧帧允许缺少横坐标，仍可按纵向位置配对。
 * @param {object[]} glyphs
 * @param {BaselineTransform} transform
 * @returns {{ys:number[],spans:GlyphSpan[]}}
 */
function projectGlyphs(glyphs, transform) {
  const { sx, sy, tx, ty } = transform;
  const ys = [];
  const spans = [];
  for (const glyph of glyphs) {
    if (!Number.isFinite(glyph?.y)) continue;
    const y = glyph.y * sy + ty;
    if (!Number.isFinite(y)) continue;
    if (!Number.isFinite(glyph.x)) {
      if (transform === IDENTITY_TRANSFORM) ys.push(y);
      continue;
    }
    const x = glyph.x * sx + tx;
    const end = Number.isFinite(glyph.x_advance) ? x + glyph.x_advance * sx : x;
    if (!Number.isFinite(x) || !Number.isFinite(end)) continue;
    spans.push({ left: Math.min(x, end), right: Math.max(x, end) });
    ys.push(y);
  }
  return { ys, spans };
}

/**
 * @param {object} item
 * @param {BaselineTransform} transform
 * @param {number} order
 * @returns {BaselineRun|null}
 */
function glyphBaseline(item, transform, order) {
  const fontSize = Number.isFinite(item.font_size) ? item.font_size : 0;
  if (Number.isFinite(item.baseline_y)) {
    // 旧版 DisplayList 的字形坐标可能相对 run 原点，保留显式基线。
    if (transform !== IDENTITY_TRANSFORM) return null;
    return { baselineY: item.baseline_y, fontSize, order };
  }
  if (!Array.isArray(item.glyphs) || !item.glyphs.length) return null;
  // linear 只作用于轮廓。排除旋转、翻转及竖向前进的字形，不能把它再乘到原点。
  if (item.linear && (item.linear[1] !== 0 || !(item.linear[0] > 0 && item.linear[3] > 0))) return null;
  if (item.glyphs.some(g => g?.y_advance)) return null;
  const { ys, spans } = projectGlyphs(item.glyphs, transform);
  return ys.length ? { baselineY: medianInPlace(ys), fontSize, spans, order } : null;
}

/**
 * 普通图层和变换组共用 pop。局部坐标无法可靠换算时，跳过该组直到弹栈。
 * @param {object|null} item
 * @param {(BaselineTransform|null)[]} stack
 * @returns {void}
 */
function trackBaselineTransform(item, stack) {
  if (/^push(?:_|$)/.test(item?.op)) {
    const transform = stack.at(-1);
    stack.push(item.op === 'push_transform' ? composeBaselineTransform(transform, item.matrix) : transform);
  } else if (item?.op === 'pop' && stack.length > 1) {
    stack.pop();
  }
}

/**
 * 从旧版 DisplayList 或 fl-display 帧提取横排基线及对应的字形横向区间。
 * @param {object|null} displayListOrFrame
 * @returns {BaselineRun[]}
 */
function extractGlyphBaselines(displayListOrFrame) {
  if (!displayListOrFrame || typeof displayListOrFrame !== 'object') return [];
  const items = Array.isArray(displayListOrFrame.items) ? displayListOrFrame.items : displayListOrFrame.commands;
  if (!Array.isArray(items)) return [];
  const runs = [];
  const stack = [IDENTITY_TRANSFORM];
  for (const item of items) {
    if (item?.op !== 'glyph_run') {
      trackBaselineTransform(item, stack);
      continue;
    }
    const transform = stack.at(-1);
    if (!transform) continue;
    const run = glyphBaseline(item, transform, runs.length);
    if (run) runs.push(run);
  }
  return runs.sort((a, b) => a.baselineY - b.baselineY);
}

/**
 * 在有序列表中找到第一个不小于下界的元素，找不到时返回数组长度。
 * @template T
 * @param {T[]} entries
 * @param {keyof T} key
 * @param {number} min
 * @returns {number}
 */
function lowerBound(entries, key, min) {
  let lo = 0;
  let hi = entries.length;
  while (lo < hi) {
    const mid = Math.floor((lo + hi) / 2);
    if (entries[mid][key] < min) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

/** 根据像素间距与参考字宽判定字距拉伸热力等级（`normal` / `loose` / `overstretched`）。 */
function classifyStretchLevel(kind, gapPx, emSize, nominalSpace) {
  if (kind === 'space') {
    const ratio = nominalSpace > 0 ? gapPx / nominalSpace : 1;
    if (ratio >= 2.4 || gapPx >= emSize * 0.72) {
      return { level: 'overstretched', stretchRatio: ratio };
    }
    if (ratio >= 1.5 || gapPx >= emSize * 0.45) {
      return { level: 'loose', stretchRatio: ratio };
    }
    return { level: 'normal', stretchRatio: ratio };
  }
  const ratio = emSize > 0 ? gapPx / emSize : 0;
  if (ratio >= 0.45) {
    return { level: 'overstretched', stretchRatio: ratio };
  }
  if (ratio >= 0.2) {
    return { level: 'loose', stretchRatio: ratio };
  }
  return { level: 'normal', stretchRatio: ratio };
}

/** @typedef {{ x:number, y:number, width:number, height:number }} WorkbenchRect */
/** @typedef {{ rect:WorkbenchRect, ruby?:{rect:WorkbenchRect,path:string}|null, isSpace:boolean, text:string, tag?:string }} LineItem */

/** @param {WorkbenchRect} r @returns {boolean} */
function hasArea(r) {
  return isFiniteRect(r) && r.width > 0 && r.height > 0;
}

/** @param {{rect:WorkbenchRect,fragments?:WorkbenchRect[]}} node @returns {WorkbenchRect[]} */
function inlineRects(node) {
  if (Array.isArray(node.fragments) && node.fragments.length > 1 && node.fragments.every(hasArea)) {
    return node.fragments;
  }
  return hasArea(node.rect) ? [node.rect] : [];
}

/**
 * 跨行的 Ruby 并集框可能覆盖整段。仅把当前基文片段计入对应行。
 * 同序分片的注音按片段配对，其余只使用唯一相交的基文；不猜测歧义项的探出量。
 * @param {WorkbenchRect[]} parts
 * @param {WorkbenchRect} rect
 * @param {number} [index]
 * @returns {WorkbenchRect | null}
 */
function rubyFragment(parts, rect, index) {
  if (parts.length === 1) return parts[0];
  const paired = parts[index];
  if (paired && paired.x < rect.x + rect.width && rect.x < paired.x + paired.width) return paired;
  let match = null;
  for (const part of parts) {
    if (part.x >= rect.x + rect.width || rect.x >= part.x + part.width) continue;
    if (part.y >= rect.y + rect.height || rect.y >= part.y + part.height) continue;
    if (match) return null;
    match = part;
  }
  return match;
}

/** Ruby 的基文按整柱外框计边，避免把柱内均分留白误判为字距拉伸。
 * @param {LineItem} item @returns {number}
 */
function slotLeft(item) {
  return item.ruby ? Math.min(item.rect.x, item.ruby.rect.x) : item.rect.x;
}

/** @param {LineItem} item @returns {number} */
function slotRight(item) {
  const right = item.rect.x + item.rect.width;
  return item.ruby ? Math.max(right, item.ruby.rect.x + item.ruby.rect.width) : right;
}

/**
 * 在互不重叠的显式栏片段中按实际占用区间定位。整字悬挂可以恰好贴在栏外。
 * 字素向外取整或标点越界时还须同一行内有独立的栏内正文作证。
 * @param {LineItem} item
 * @param {WorkbenchRect[]} byX
 * @returns {WorkbenchRect | null}
 */
function columnFor(item, byX) {
  const left = slotLeft(item);
  const right = slotRight(item);
  const i = lowerBound(byX, 'x', left);
  const prev = byX[i - 1];
  const next = byX[i];
  if (prev && prev.x + prev.width > left) {
    if (next && right > next.x) return null;
    return prev;
  }
  if (next && right > next.x) {
    if (byX[i + 1] && right > byX[i + 1].x) return null;
    return next;
  }
  if (right === next?.x && HANGING_OPEN_CHARS.has(item.text)) return next;
  if (prev && left === prev.x + prev.width && HANGING_END_CHARS.has(item.text)) return prev;
  return null;
}

/** @typedef {{rect:WorkbenchRect,anchorY:number,items:LineItem[],anchored:boolean}} LineGroup */

/** @param {WorkbenchRect[]} fragments @returns {WorkbenchRect[]|null} */
function disjointColumns(fragments) {
  if (!fragments.every(hasArea)) return null;
  const byX = [...fragments].sort((a, b) => a.x - b.x);
  for (let i = 1; i < byX.length; i++) {
    if (byX[i - 1].x + byX[i - 1].width > byX[i].x) return null;
  }
  return byX;
}

/**
 * 同一块内仍按视觉顺序聚行，每栏独立维护 2px 的行首锚点。
 * @param {LineItem} item
 * @param {WorkbenchRect} rect
 * @param {LineGroup[]} rows
 * @param {Map<WorkbenchRect,LineGroup>} lastByRect
 * @param {boolean} inColumn
 * @returns {void}
 */
function appendToRow(item, rect, rows, lastByRect, inColumn) {
  let row = lastByRect.get(rect);
  if (!row || Math.abs(item.rect.y - row.anchorY) > 2.0) {
    row = { rect, anchorY: item.rect.y, items: [], anchored: !inColumn };
    rows.push(row);
    lastByRect.set(rect, row);
  }
  row.items.push(item);
  if (!row.anchored && !item.isSpace && slotLeft(item) >= rect.x && slotRight(item) <= rect.x + rect.width) {
    row.anchored = true;
  }
}

/**
 * 片段互相重叠、字素横跨多栏或一整行没有明确归属时，调用方以块的并集框重新聚行。
 * @param {LineItem[]} sorted
 * @param {WorkbenchRect} container
 * @param {WorkbenchRect[]} [fragments]
 * @returns {LineGroup[] | null}
 */
function groupLines(sorted, container, fragments) {
  const byX = fragments ? disjointColumns(fragments) : null;
  if (fragments && !byX) return null;
  const lastByRect = new Map();
  const rows = [];
  for (const item of sorted) {
    const rect = byX ? columnFor(item, byX) : container;
    if (!rect || (byX && (item.rect.y < rect.y || item.rect.y + item.rect.height > rect.y + rect.height))) {
      return null;
    }
    appendToRow(item, rect, rows, lastByRect, Boolean(byX));
  }
  return rows.some(row => !row.anchored && row.items.some(item => !item.isSpace)) ? null : rows;
}

/**
 * 物理边界包含全部保留空格与悬挂标点，正文指标另按首尾非空白位置计算。
 * 长预格式化行可能超过函数实参数量上限，逐簇计边。
 * @param {LineItem[]} items 按横向坐标排序的可见字素矩形
 * @returns {{topY:number,bottomY:number,startX:number,endX:number,contentWidth:number,
 *   firstIndex:number,lastIndex:number,rightX:number} | null}
 */
export function measureLineBounds(items) {
  if (!items.length) return null;
  let topY = Infinity;
  let bottomY = -Infinity;
  let startX = Infinity;
  let endX = -Infinity;
  let firstIndex = -1;
  let lastIndex = -1;
  let rightX = -Infinity;
  for (let i = 0; i < items.length; i++) {
    const item = items[i];
    topY = Math.min(topY, item.rect.y);
    bottomY = Math.max(bottomY, item.rect.y + item.rect.height);
    startX = Math.min(startX, slotLeft(item));
    endX = Math.max(endX, slotRight(item));
    if (item.isSpace) continue;
    if (firstIndex === -1) firstIndex = i;
    lastIndex = i;
    rightX = Math.max(rightX, item.rect.x + item.rect.width);
  }
  return {
    topY, bottomY, startX, endX, contentWidth: endX - startX,
    firstIndex, lastIndex, rightX: firstIndex === -1 ? endX : rightX,
  };
}

/** @typedef {{path:string, rect:WorkbenchRect, clusters:LineItem[]}} Paragraph */
/** @typedef {{path:string, baseRects:WorkbenchRect[]}} RubyBase */

/**
 * @param {object} run
 * @param {string} tag
 * @param {RubyBase|null} activeRuby
 * @param {LineItem[]} items
 * @returns {void}
 */
function collectRunItems(run, tag, activeRuby, items) {
  for (const cluster of run?.clusters ?? []) {
    const text = String(cluster?.text ?? '');
    // 控制符可能带正宽矩形，也可能与空格共簇。仅在判断正文与空白时去掉它们。
    const spacingText = text.replace(/[\u200b-\u200d\u2060\ufeff\p{Bidi_Control}]/gu, '');
    if (text && !spacingText) continue;
    const rects = Array.isArray(cluster?.rects) ? cluster.rects : [];
    for (const r of rects) {
      if (!hasArea(r)) continue;
      const isSpace = spacingText.trim().length === 0;
      const ruby = activeRuby
        ? { path: activeRuby.path, rect: rubyFragment(activeRuby.baseRects, r) ?? r }
        : null;
      items.push({ text, rect: r, isSpace, tag, ruby });
    }
  }
}

/**
 * 按块容器路径归集正文可见字素簇。方向不适合横排分析时只保留块框。
 * @param {object} root
 * @param {WorkbenchRect} rootRect
 * @param {boolean} unsupported
 * @returns {{containerBuckets:Map<string,Paragraph>,blockFragments:Map<string,WorkbenchRect[]>,
 *   rubyBoxes:object[],overhangSpans:object[],blockRects:object[]}}
 */
function collectLayout(root, rootRect, unsupported) {
  const containerBuckets = new Map();
  const blockFragments = new Map();
  const rubyBoxes = [];
  const overhangSpans = [];
  const blockRects = [];

  /** @param {string} containerPath @param {WorkbenchRect} containerRect @returns {Paragraph} */
  function ensureBucket(containerPath, containerRect) {
    if (!containerBuckets.has(containerPath)) {
      containerBuckets.set(containerPath, {
        path: containerPath,
        rect: containerRect,
        clusters: [],
      });
    }
    return containerBuckets.get(containerPath);
  }

  /** @param {object} rubyNode @returns {RubyBase|null} */
  function collectRubyDetails(rubyNode) {
    const baseRects = inlineRects(rubyNode);
    if (!baseRects.length) return null;
    const path = String(rubyNode.path ?? '');
    const rtRects = [];
    const rtcRects = [];

    /** @param {object} node @returns {void} */
    function scanRubyChildren(node) {
      for (const child of node.children ?? []) {
        const tag = String(child.tag ?? '').toLowerCase();
        if (tag === 'ruby') continue;
        if (tag === 'rt' || tag === 'rtc') recordAnnotations(child, tag);
        scanRubyChildren(child);
      }
    }

    /** @param {object} node @param {'rt'|'rtc'} annotationTag @returns {void} */
    function recordAnnotations(node, annotationTag) {
      const parts = inlineRects(node);
      const output = annotationTag === 'rt' ? rtRects : rtcRects;
      for (const [index, annotationRect] of parts.entries()) {
        output.push(annotationRect);
        const ordinal = parts.length === baseRects.length ? index : undefined;
        const rubyRect = rubyFragment(baseRects, annotationRect, ordinal);
        if (!rubyRect) continue;
        const right = rubyRect.x + rubyRect.width;
        const { x, y, width, height } = annotationRect;
        for (const [side, edge, overhangPx] of [['start', x, rubyRect.x - x], ['end', right, x + width - right]]) {
          if (overhangPx <= 0.5) continue;
          overhangSpans.push({
            side, rect: { x: edge, y, width: overhangPx, height },
            overhangPx, rubyRect, annotationRect, annotationTag,
          });
        }
      }
    }
    scanRubyChildren(rubyNode);
    rubyBoxes.push({ path, baseRect: rubyNode.rect, baseRects, rtRects, rtcRects });
    return { path, baseRects };
  }

  /**
   * @param {object} node
   * @param {string} tag
   * @param {string} path
   * @param {WorkbenchRect} rect
   * @returns {void}
   */
  function recordBlock(node, tag, path, rect) {
    if (Array.isArray(node.fragments) && node.fragments.length > 1) {
      blockFragments.set(path, node.fragments);
    }
    if (tag !== 'body' && tag !== 'html') {
      blockRects.push({ path, tag, rect });
    }
  }

  /**
   * @param {object} node
   * @param {string} containerPath
   * @param {WorkbenchRect} containerRect
   * @param {boolean} inAnnotation
   * @param {RubyBase|null} activeRuby
   * @returns {void}
   */
  function walk(node, containerPath, containerRect, inAnnotation, activeRuby) {
    if (!node || typeof node !== 'object') return;
    const tag = String(node.tag ?? '').toLowerCase();
    const path = String(node.path ?? '');
    const rect = isFiniteRect(node.rect) ? node.rect : containerRect;

    const nextInAnnotation = inAnnotation || ANNOTATION_TAGS.has(tag);
    let activePath = containerPath;
    let activeRect = containerRect;
    if (!nextInAnnotation && BLOCK_TAGS.has(tag) && rect && rect.width > 0) {
      activePath = path || tag;
      activeRect = rect;
      recordBlock(node, tag, activePath, rect);
    }

    let nextRuby = activeRuby;
    if (!unsupported && tag === 'ruby' && !inAnnotation) {
      nextRuby = collectRubyDetails(node);
    }

    if (!unsupported && !nextInAnnotation && Array.isArray(node.texts) && node.texts.length > 0 && activeRect) {
      const bucket = ensureBucket(activePath, activeRect);
      for (const run of node.texts) {
        collectRunItems(run, tag, nextRuby, bucket.clusters);
      }
    }

    for (const child of node.children ?? []) {
      walk(child, activePath, activeRect, nextInAnnotation, nextRuby);
    }
  }

  walk(root, 'root', rootRect, false, null);
  return { containerBuckets, blockFragments, rubyBoxes, overhangSpans, blockRects };
}

/** @typedef {NonNullable<ReturnType<typeof measureLineBounds>>} LineBounds */

/**
 * 字形须与本行字素范围重合，避免相邻段落串用基线。缺少横坐标时沿用纵向匹配。
 * @param {BaselineRun[]} glyphRuns
 * @param {LineBounds} bounds
 * @param {number} leftX
 * @returns {number|null}
 */
function matchLineBaseline(glyphRuns, { topY, bottomY, rightX }, leftX) {
  let baselineY = null;
  let bestFontSize = -1;
  let bestOrder = -1;
  const firstCandidate = lowerBound(glyphRuns, 'baselineY', topY - 2.0);
  for (let i = firstCandidate; i < glyphRuns.length; i++) {
    const run = glyphRuns[i];
    if (run.baselineY > bottomY + 2.0) break;
    // 等字号仍取原绘制顺序中的最后一项，不能按排序后的 y 决定。
    if (run.fontSize < bestFontSize || (run.fontSize === bestFontSize && run.order < bestOrder)) continue;
    if (run.spans?.length && !run.spans.some(({ left, right }) =>
      left === right ? left >= leftX && left < rightX : left < rightX && right > leftX)) continue;
    bestOrder = run.order;
    bestFontSize = run.fontSize;
    baselineY = run.baselineY;
  }
  return baselineY;
}

/**
 * @param {LineGroup} raw
 * @param {LineItem} first
 * @param {LineItem} last
 * @param {string} containerPath
 * @param {object[]} hangingBoxes
 * @returns {Set<LineItem>}
 */
function lineHangingItems(raw, first, last, containerPath, hangingBoxes) {
  const containerLeft = raw.rect.x;
  const containerRight = raw.rect.x + raw.rect.width;
  const hangingSet = new Set();
  if (HANGING_OPEN_CHARS.has(first.text) && first.rect.x < containerLeft - 0.5) {
    recordHangingCandidate(raw.items, first, hangingSet, hangingBoxes, {
      char: first.text,
      side: 'start',
      rect: first.rect,
      containerRect: raw.rect,
      overhangPx: containerLeft - first.rect.x,
      containerPath,
    });
  }
  const lastRight = last.rect.x + last.rect.width;
  if (!hangingSet.has(last) && HANGING_END_CHARS.has(last.text) && lastRight > containerRight + 0.5) {
    recordHangingCandidate(raw.items, last, hangingSet, hangingBoxes, {
      char: last.text,
      side: 'end',
      rect: last.rect,
      containerRect: raw.rect,
      overhangPx: lastRight - containerRight,
      containerPath,
    });
  }
  return hangingSet;
}

/**
 * 悬挂标点参与本行 1em 的估计，正文宽度单独扣除悬挂区间。
 * @param {LineGroup} raw
 * @param {LineItem} first
 * @param {LineItem} last
 * @param {Set<LineItem>} hangingSet
 * @returns {{startX:number,endX:number,contentWidth:number,availableWidth:number,fillRatio:number,emSize:number}}
 */
function measureLineBody(raw, first, last, hangingSet) {
  let startX = Infinity;
  let endX = -Infinity;
  const charSizes = [];
  for (const it of raw.items) {
    if (it.isSpace) continue;
    charSizes.push(Math.max(it.rect.width, it.rect.height * 0.8));
    if (hangingSet.has(it)) continue;
    startX = Math.min(startX, slotLeft(it));
    endX = Math.max(endX, slotRight(it));
  }
  // 全是悬挂标点时回退到标点自身，首尾空白仅计入整行物理范围。
  if (startX === Infinity) {
    startX = Math.min(slotLeft(first), slotLeft(last));
    endX = Math.max(slotRight(first), slotRight(last));
  }
  const contentWidth = Math.max(0, endX - startX);
  const availableWidth = Math.max(0, raw.rect.width);
  const fillRatio = availableWidth > 0 ? Math.min(1, contentWidth / availableWidth) : 0;
  return { startX, endX, contentWidth, availableWidth, fillRatio, emSize: medianInPlace(charSizes) };
}

/**
 * @param {LineItem[]} items
 * @param {LineBounds} bounds
 * @param {number} emSize
 * @param {number} lineIndex
 * @param {object[]} spacingGaps
 * @returns {number} 包含零空隙的有效观测数
 */
function measureLineSpacing(items, { firstIndex, lastIndex }, emSize, lineIndex, spacingGaps) {
  let spacingSampleCount = 0;
  const nominalSpace = Math.max(2, emSize * 0.3);

  // 1) 词间空格簇宽度（两端对齐拉伸空格或河流效应）。
  // 仅检查首尾非空白簇之间的空格，排除连续缩进和尾随空格。
  for (let i = firstIndex + 1; i < lastIndex; i++) {
    const cur = items[i];
    if (!cur.isSpace) continue;
    const { level, stretchRatio } = classifyStretchLevel('space', cur.rect.width, emSize, nominalSpace);
    spacingSampleCount++;
    spacingGaps.push({
      lineIndex,
      kind: 'space',
      x: cur.rect.x,
      y: cur.rect.y,
      width: cur.rect.width,
      height: cur.rect.height,
      gapPx: cur.rect.width,
      stretchRatio,
      level,
    });
  }

  // 2) 相邻字素簇之间的显式空隙（如 CJK 字距拉伸或词间视觉空白）。
  for (let i = 0; i + 1 < items.length; i++) {
    const left = items[i];
    const right = items[i + 1];
    if (left.isSpace || right.isSpace) continue;
    const rubyPath = left.ruby?.path;
    if (rubyPath !== undefined && rubyPath === right.ruby?.path) continue;
    // 即使空隙低于热力标注阈值，也已有一项可用字距观测。
    spacingSampleCount++;
    const leftEdge = slotRight(left);
    const rightEdge = slotLeft(right);
    const gap = rightEdge - leftEdge;
    if (gap <= 0.25) continue;
    const { level, stretchRatio } = classifyStretchLevel('inter-cluster', gap, emSize, nominalSpace);
    spacingGaps.push({
      lineIndex,
      kind: 'inter-cluster',
      x: leftEdge,
      y: Math.min(left.rect.y, right.rect.y),
      width: gap,
      height: Math.max(left.rect.height, right.rect.height),
      gapPx: gap,
      stretchRatio,
      level,
    });
  }
  return spacingSampleCount;
}

/**
 * @typedef {{index:number, containerPath:string, columnRect?:WorkbenchRect, topY:number, bottomY:number,
 *   baselineY:number, startX:number, endX:number, inkStartX:number, inkEndX:number, contentWidth:number,
 *   availableWidth:number, fillRatio:number, clusterCount:number}} MeasuredLine
 * @typedef {{lines:MeasuredLine[], estimated:Set<number>, hangingBoxes:object[], spacingGaps:object[],
 *   spacingSampleCount:number}} LineMeasurements
 */

/**
 * @param {LineGroup} raw
 * @param {string} containerPath
 * @param {boolean} inColumn
 * @param {BaselineRun[]} glyphRuns
 * @param {LineMeasurements} measurements
 * @returns {MeasuredLine|null}
 */
function measureRow(raw, containerPath, inColumn, glyphRuns, measurements) {
  raw.items.sort((a, b) => a.rect.x - b.rect.x);
  const bounds = measureLineBounds(raw.items);
  // 空白行没有可计量的正文，不能给下一行留下“估计基线”的标记。
  if (!bounds || bounds.firstIndex === -1) return null;
  const { topY, bottomY, firstIndex, lastIndex } = bounds;
  const first = raw.items[firstIndex];
  const last = raw.items[lastIndex];
  const { lines, estimated, hangingBoxes, spacingGaps } = measurements;
  let baselineY = matchLineBaseline(glyphRuns, bounds, first.rect.x);
  if (baselineY === null) {
    estimated.add(lines.length);
    baselineY = topY + (bottomY - topY) * 0.8;
  }

  const hanging = lineHangingItems(raw, first, last, containerPath, hangingBoxes);
  const { startX, endX, contentWidth, availableWidth, fillRatio, emSize } = measureLineBody(raw, first, last, hanging);
  const lineIndex = lines.length;
  const lineObj = {
    index: lineIndex,
    containerPath,
    ...(inColumn && { columnRect: raw.rect }),
    topY,
    bottomY,
    baselineY,
    startX,
    endX,
    inkStartX: bounds.startX,
    inkEndX: bounds.endX,
    contentWidth,
    availableWidth,
    fillRatio,
    clusterCount: raw.items.length,
  };
  lines.push(lineObj);
  measurements.spacingSampleCount += measureLineSpacing(raw.items, bounds, emSize, lineIndex, spacingGaps);
  return lineObj;
}

/**
 * @param {Paragraph} bucket
 * @param {WorkbenchRect[]|undefined} fragments
 * @param {BaselineRun[]} glyphRuns
 * @param {LineMeasurements} measurements
 * @returns {Map<WorkbenchRect,MeasuredLine[]>}
 */
function measureParagraph(bucket, fragments, glyphRuns, measurements) {
  // 只排序 collectLayout 新建的正文列表，保持转储中的字素和片段顺序不变。
  bucket.clusters.sort((a, b) => a.rect.y - b.rect.y || a.rect.x - b.rect.x);
  const columns = fragments && groupLines(bucket.clusters, bucket.rect, fragments);
  const rawLines = columns ?? groupLines(bucket.clusters, bucket.rect);
  // 统计顺序按转储中的片段顺序，兼容从右向左分栏。
  const linesByRect = new Map((columns ? fragments : [bucket.rect]).map(r => [r, []]));
  for (const raw of rawLines) {
    const line = measureRow(raw, bucket.path, Boolean(columns), glyphRuns, measurements);
    if (line) linesByRect.get(raw.rect).push(line);
  }
  return linesByRect;
}

/**
 * 按转储里的片段顺序保留整段行序列，行距只统计片段内的相邻行。
 * @param {Map<WorkbenchRect,MeasuredLine[]>} linesByRect
 * @param {Set<number>} estimated
 * @param {{gridStepPairs:object[], matchedSteps:number[], nonLastLines:MeasuredLine[], hasColumns:boolean}} steps
 * @returns {void}
 */
function recordParagraphSteps(linesByRect, estimated, steps) {
  const { gridStepPairs, matchedSteps, nonLastLines } = steps;
  let paragraphTail;
  for (const [rect, group] of linesByRect) {
    if (!group.length) continue;
    if (paragraphTail) {
      // 换栏后上一栏的末行仍计入填充率，但与本栏首行不组成行距。
      steps.hasColumns = true;
      nonLastLines.push(paragraphTail);
    }
    for (let i = 1; i < group.length; i++) {
      const prev = group[i - 1];
      const line = group[i];
      nonLastLines.push(prev);
      const from = prev.baselineY;
      const to = line.baselineY;
      gridStepPairs.push({ from, to, rect });
      if (!estimated.has(prev.index) && !estimated.has(line.index)) matchedSteps.push(to - from);
    }
    paragraphTail = group.at(-1);
  }
}

/**
 * @param {ReturnType<typeof collectLayout>} layout
 * @param {BaselineRun[]} glyphRuns
 * @returns {LineMeasurements & {matchedSteps:number[], nonLastLines:MeasuredLine[], gridStepPairs:object[],
 *   baselineYs:number[], topYs:number[], lineSteps:number[]}}
 */
function measureLayoutLines({ containerBuckets, blockFragments }, glyphRuns) {
  const measurements = { lines: [], estimated: new Set(), hangingBoxes: [], spacingGaps: [], spacingSampleCount: 0 };
  const steps = { gridStepPairs: [], matchedSteps: [], nonLastLines: [], hasColumns: false };
  for (const bucket of containerBuckets.values()) {
    if (!bucket.clusters.length) continue;
    const groups = measureParagraph(bucket, blockFragments.get(bucket.path), glyphRuns, measurements);
    recordParagraphSteps(groups, measurements.estimated, steps);
  }

  const { lines, spacingGaps } = measurements;
  const { gridStepPairs, matchedSteps, nonLastLines, hasColumns } = steps;
  lines.sort((a, b) => a.baselineY - b.baselineY || a.startX - b.startX);
  // 空隙记录的是遍历块容器时的行号，排序后同步映射到视觉行号。
  const visualIndices = new Array(lines.length);
  lines.forEach((line, index) => {
    visualIndices[line.index] = index;
    line.index = index;
  });
  for (const gap of spacingGaps) {
    gap.lineIndex = visualIndices[gap.lineIndex];
  }
  const baselineYs = lines.map((l) => l.baselineY);
  const topYs = lines.map((l) => l.topY);

  // 单行块退回全局基线序列。明确分栏时，跨栏高差不能当成行距。
  if (!gridStepPairs.length && !hasColumns) {
    const uniqueBaselines = dedupSorted(baselineYs, 1e-3);
    for (let i = 0; i + 1 < uniqueBaselines.length; i++) {
      gridStepPairs.push({ from: uniqueBaselines[i], to: uniqueBaselines[i + 1] });
    }
  }
  const lineSteps = gridStepPairs.map(({ from, to }) => to - from);
  return { ...measurements, matchedSteps, nonLastLines, gridStepPairs, baselineYs, topYs, lineSteps };
}

/**
 * 全量步长始终包含估计行。只把同一块内两端都匹配到帧的相邻步长单列，不能跨过缺测行。
 * @param {ReturnType<typeof measureLayoutLines>} measurements
 * @param {object|null} frame
 * @returns {object|undefined}
 */
function baselineCoverageFor({ lines, estimated, matchedSteps }, frame) {
  if (!estimated.size || !Array.isArray(frame?.commands)) return undefined;
  const mean = matchedSteps.length ? matchedSteps.reduce((sum, v) => sum + v, 0) / matchedSteps.length : 0;
  return {
    matchedLines: lines.length - estimated.size,
    estimatedLines: estimated.size,
    matchedSteps,
    matchedStepStdDev: matchedSteps.length < 2 ? null
      : cleanZero(Math.sqrt(matchedSteps.reduce((sum, v) => sum + (v - mean) ** 2, 0) / matchedSteps.length)),
  };
}

/**
 * @param {ReturnType<typeof collectLayout>} layout
 * @param {ReturnType<typeof measureLayoutLines>} measurements
 * @param {object|null} frame
 * @param {object} meta
 * @param {string} flowEvidence
 * @returns {object}
 */
function summarizeLayout(layout, measurements, frame, meta, flowEvidence) {
  const { blockRects, rubyBoxes, overhangSpans } = layout;
  const { lines, baselineYs, topYs, lineSteps, gridStepPairs, spacingGaps, spacingSampleCount,
    hangingBoxes, nonLastLines } = measurements;
  const baselineCoverage = baselineCoverageFor(measurements, frame);

  const meanLineStep = lineSteps.length > 0
    ? lineSteps.reduce((acc, s) => acc + s, 0) / lineSteps.length
    : 0;
  const rawVariance = lineSteps.length > 1
    ? lineSteps.reduce((acc, s) => acc + (s - meanLineStep) ** 2, 0) / lineSteps.length
    : 0;
  const lineStepVariance = cleanZero(rawVariance);
  const lineStepStdDev = cleanZero(Math.sqrt(lineStepVariance));

  // 逐个块容器排除末行，只有全页都没有非末行时才取全体行。
  const fillLines = nonLastLines.length > 0 ? nonLastLines : lines;
  const avgFillRatio = fillLines.length > 0
    ? fillLines.reduce((acc, l) => acc + l.fillRatio, 0) / fillLines.length
    : 0;

  const spacingCounts = { normal: 0, loose: 0, overstretched: 0 };
  let maxStretchPx = 0;
  let maxStretchRatio = 0;
  for (const gap of spacingGaps) {
    spacingCounts[gap.level] += 1;
    if (gap.gapPx > maxStretchPx) maxStretchPx = gap.gapPx;
    if (gap.stretchRatio > maxStretchRatio) maxStretchRatio = gap.stretchRatio;
  }

  return {
    meta,
    ...(baselineCoverage && { baselineCoverage }),
    flowEvidence,
    blockRects,
    lines,
    baselineYs,
    topYs,
    lineSteps,
    gridStepPairs,
    lineStepVariance,
    lineStepStdDev,
    spacingGaps,
    spacingSampleCount,
    rubyBoxes,
    overhangSpans,
    hangingBoxes,
    metrics: {
      lineCount: lines.length,
      meanLineStep: cleanZero(meanLineStep),
      lineStepVariance,
      lineStepStdDev,
      avgFillRatio: cleanZero(avgFillRatio),
      maxStretchPx: cleanZero(maxStretchPx),
      maxStretchRatio: cleanZero(maxStretchRatio),
      spacingCounts,
      rubyCount: rubyBoxes.length,
      overhangCount: overhangSpans.length,
      hangingCount: hangingBoxes.length,
    },
  };
}

/**
 * 解析 `fl-tree/2` 布局转储 JSON（及可选 `DisplayList` / `fl-display/2` 帧 JSON），
 * flowEvidence 只说明字形前进量和字形轴。横排假设与绘制证据冲突时，
 * metrics 及行距统计为 null，保留物理块框。方向未核实时保留横排估算。
 * @param {object} dump
 * @param {object|null} [displayListOrFrame]
 * @returns {object}
 */
export function analyzeLayoutDump(dump, displayListOrFrame = null) {
  if (!dump || typeof dump !== 'object' || !dump.root || typeof dump.root !== 'object') {
    throw new Error('无效的 fl-tree/2 布局转储：缺少 root 节点');
  }
  if (dump.schema !== undefined && dump.schema !== 'fl-tree/2') {
    throw new Error(`不支持的布局转储版本：${dump.schema}（预期 fl-tree/2）`);
  }

  const rootRect = isFiniteRect(dump.root.rect)
    ? dump.root.rect
    : { x: 0, y: 0, width: 480, height: 640 };
  const viewport = {
    width: Number.isFinite(dump.meta?.viewport?.width) ? dump.meta.viewport.width : rootRect.width,
    height: Number.isFinite(dump.meta?.viewport?.height) ? dump.meta.viewport.height : rootRect.height,
  };
  const meta = {
    engine: String(dump.meta?.engine ?? 'unknown'),
    caseId: String(dump.meta?.case_id ?? ''),
    variant: String(dump.meta?.variant ?? ''),
    viewport,
  };

  const flowEvidence = inspectFlow(displayListOrFrame);
  const unsupported = flowEvidence !== 'horizontal-advances' && flowEvidence !== 'unverified';
  const layout = collectLayout(dump.root, rootRect, unsupported);
  if (unsupported) {
    return {
      meta, flowEvidence, blockRects: layout.blockRects, metrics: null,
      lines: [], baselineYs: [], topYs: [], lineSteps: [], lineStepVariance: null, lineStepStdDev: null,
      gridStepPairs: [], spacingGaps: [], spacingSampleCount: 0, rubyBoxes: [], overhangSpans: [], hangingBoxes: [],
    };
  }

  const measurements = measureLayoutLines(layout, extractGlyphBaselines(displayListOrFrame));
  return summarizeLayout(layout, measurements, displayListOrFrame, meta, flowEvidence);
}

function resolveSideAnalysis(side) {
  if (!side || typeof side !== 'object') {
    throw new Error('对比用例缺少 baseline 或 publication 数据');
  }
  if (side.analysis) return side.analysis;
  if (side.dump) return analyzeLayoutDump(side.dump, side.frame ?? null);
  throw new Error('对比侧必须提供 analysis 或 dump');
}

function resolveImageSrc(side) {
  if (side.pngDataUrl) return side.pngDataUrl;
  if (side.pngBase64) return `data:image/png;base64,${side.pngBase64}`;
  if (side.pngPath) return side.pngPath;
  return null;
}

/** 计算层为无样本保留数值回退。报告只在有观测依据时显示和比较这些值。
 * @param {object} analysis @returns {object|null}
 */
function reportMetrics(analysis) {
  if (analysis.metrics === null) return null;
  const m = analysis.metrics ?? {};
  const lineCount = analysis.lines?.length ?? m.lineCount;
  const hasLines = Number.isSafeInteger(lineCount) && lineCount > 0;
  // 至少两个行距才能比较均匀度。多个段落的总行数不一定能代表实际参与统计的间隔数。
  const intervals = analysis.lineSteps?.length ?? (lineCount - 1);
  const spacingSamples = analysis.spacingSampleCount;
  // 旧预分析对象没有观测数，保留按行数判断的行为。
  const hasSpacingSample = hasLines && (spacingSamples === undefined ||
    (Number.isSafeInteger(spacingSamples) && spacingSamples > 0));
  return {
    ...m,
    lineCount: fmtCount(lineCount),
    lineStepStdDev: hasLines && intervals >= 2 ? m.lineStepStdDev : undefined,
    avgFillRatio: hasLines && Number.isFinite(m.avgFillRatio) ? m.avgFillRatio : undefined,
    maxStretchPx: hasSpacingSample ? m.maxStretchPx : undefined,
  };
}

/** @param {number|undefined} value @returns {string} */
function fmtCount(value) {
  return Number.isSafeInteger(value) && value >= 0 ? String(value) : '—';
}

/** @param {object} metrics @returns {string} */
function stretchCell(metrics) {
  if (!Number.isFinite(metrics.maxStretchPx)) return '—';
  const counts = metrics.spacingCounts;
  const ratio = Number.isFinite(metrics.maxStretchRatio) ? `${fmtNum(metrics.maxStretchRatio)}x` : '—';
  return `${fmtNum(metrics.maxStretchPx)} px (${ratio} · 过松 ${fmtCount(counts?.overstretched)} / 偏松 ${fmtCount(counts?.loose)})`;
}

function fmtNum(n, digits = 2) {
  return Number.isFinite(n) ? n.toFixed(digits) : '—';
}

function fmtPct(ratio) {
  return Number.isFinite(ratio) ? `${(ratio * 100).toFixed(1)}%` : '—';
}

function deltaBadge(baseVal, pubVal, lowerIsBetter) {
  if (!Number.isFinite(baseVal) || !Number.isFinite(pubVal)) {
    return '<span class="badge neutral">样本不足</span>';
  }
  const diff = pubVal - baseVal;
  if (Math.abs(diff) < 1e-6) {
    return '<span class="badge neutral">持平</span>';
  }
  const improved = lowerIsBetter ? diff < 0 : diff > 0;
  const sign = diff > 0 ? '+' : '';
  const cls = improved ? 'good' : 'warn';
  const label = improved ? '优于基线' : '需关注';
  return `<span class="badge ${cls}">${label} (${sign}${fmtNum(diff, 2)})</span>`;
}

/**
 * 尝试恢复未保存行距端点的旧分析。恢复结果须与原统计一致。
 * @param {{lines?: {index: number, containerPath: string, topY: number, baselineY: number}[], lineSteps?: number[]}} analysis
 * @returns {{from: number, to: number, path?: string}[]}
 */
function legacyGridStepPairs(analysis) {
  const lines = [...(analysis.lines ?? [])].sort((a, b) => a.index - b.index);
  const blocks = new Map();
  for (const line of lines) {
    if (!blocks.has(line.containerPath)) blocks.set(line.containerPath, []);
    blocks.get(line.containerPath).push(line);
  }

  const pairs = [];
  for (const [path, block] of blocks) {
    block.sort((a, b) => a.topY - b.topY);
    for (let i = 1; i < block.length; i++) {
      pairs.push({ from: block[i - 1].baselineY, to: block[i].baselineY, path });
    }
  }

  // 全部为单行块时退回全局基线，等高的行只取一次。
  if (pairs.length === 0) {
    const ys = dedupSorted(lines.map(l => l.baselineY));
    for (let i = 1; i < ys.length; i++) {
      pairs.push({ from: ys[i - 1], to: ys[i] });
    }
  }
  const steps = analysis.lineSteps ?? [];
  return pairs.length === steps.length && pairs.every(({ from, to }, i) => to - from === steps[i])
    ? pairs
    : [];
}

/**
 * 正常显示截图时隐藏线框，加载失败后恢复。无 PNG 时直接显示结构底图。
 * @param {object} analysis
 * @param {boolean} hasBackdropPng
 * @returns {string}
 */
function renderBackdrop(analysis, hasBackdropPng) {
  const backdropParts = [];
  for (const blk of analysis.blockRects ?? []) {
    const r = blk.rect;
    backdropParts.push(
      `<rect x="${fmtNum(r.x)}" y="${fmtNum(r.y)}" width="${fmtNum(r.width)}" height="${fmtNum(r.height)}" class="wire-block" />`,
    );
  }
  for (const line of analysis.lines ?? []) {
    backdropParts.push(
      `<rect x="${fmtNum(line.startX)}" y="${fmtNum(line.topY)}" width="${fmtNum(line.contentWidth)}" height="${fmtNum(Math.max(1, line.bottomY - line.topY))}" class="wire-line" />`,
    );
  }

  if (!backdropParts.length) return '';
  const fallback = hasBackdropPng ? ' image-fallback' : '';
  return `<g class="layer-backdrop${fallback}">${backdropParts.join('')}</g>`;
}

/**
 * 保留全页基线辅助线，步长只标在实际参与统计的行对之间。
 * @param {object} analysis
 * @param {number} vw
 * @returns {string}
 */
function renderGrid(analysis, vw) {
  const gridParts = [];
  const lines = analysis.lines ?? [];
  for (const line of lines) {
    const y = fmtNum(line.baselineY);
    const x1 = line.columnRect ? fmtNum(line.columnRect.x) : '0';
    const x2 = line.columnRect ? fmtNum(line.columnRect.x + line.columnRect.width) : fmtNum(vw);
    gridParts.push(
      `<line x1="${x1}" y1="${y}" x2="${x2}" y2="${y}" class="grid-baseline" />`,
    );
  }
  const rects = new Map((analysis.blockRects ?? []).map(b => [b.path, b.rect]));
  const pairs = analysis.gridStepPairs ?? legacyGridStepPairs(analysis);
  // 窄版单栏的行间通常有注音，若页边留白够宽，把步长移到正文外；分栏仍留在本栏。
  const useMargin = analysis.rubyBoxes?.length && lines.every(line =>
    !line.columnRect && line.inkEndX <= vw - 62) &&
    [...rects.values()].every(rect => rect.x + rect.width <= vw - 62);
  for (const { from, to, rect: measuredRect, path } of pairs) {
    const rect = measuredRect ?? rects.get(path);
    const right = rect && !useMargin ? Math.min(vw, rect.x + rect.width) : vw;
    const x = Math.max(4, rect?.x ?? 0, right - 58);
    gridParts.push(
      `<text x="${fmtNum(x)}" y="${fmtNum((from + to) * 0.5)}" class="grid-step-label">Δ${fmtNum(to - from, 1)}px</text>`,
    );
  }

  return gridParts.join('');
}

/**
 * 截图失效后线框仍显示完整布局。只有存在实际裁剪时才保留两套色块。
 * @param {object} analysis
 * @param {boolean} hasBackdropPng
 * @returns {string}
 */
function renderHeatmap(analysis, hasBackdropPng) {
  const heatParts = [];
  for (const gap of analysis.spacingGaps ?? []) {
    const clip = hasBackdropPng ? analysis.overlayClips?.get(gap) : null;
    const cls = `heat-${escapeHtml(gap.level)}`;
    const title = escapeHtml(
      `行 ${gap.lineIndex + 1} · ${gap.kind === 'space' ? '词间空白' : '字间空隙'} ${fmtNum(gap.gapPx, 1)}px (${fmtNum(gap.stretchRatio, 2)}x, ${gap.level})`,
    );
    const originalClass = clip ? ' heat-layout-fallback' : '';
    heatParts.push(
      `<rect x="${fmtNum(gap.x)}" y="${fmtNum(gap.y)}" width="${fmtNum(Math.max(1, gap.width))}" height="${fmtNum(Math.max(2, gap.height))}" class="heat-cell ${cls}${originalClass}"><title>${title}</title></rect>`,
    );
    if (!clip) continue;
    const cell = intersectRects(gap, clip);
    if (cell.width > 0 && cell.height > 0) {
      heatParts.push(
        `<rect x="${cell.x}" y="${cell.y}" width="${cell.width}" height="${cell.height}" class="heat-cell ${cls} heat-screenshot-only"><title>${title}</title></rect>`,
      );
    }
  }
  return heatParts.join('');
}

/**
 * Ruby 基文/注音盒、探出区间与悬挂候选框。
 * @param {object} analysis
 * @returns {string}
 */
function renderAnnotations(analysis) {
  const annParts = [];
  for (const ruby of analysis.rubyBoxes ?? []) {
    for (const br of ruby.baseRects ?? [ruby.baseRect]) {
      annParts.push(
        `<rect x="${fmtNum(br.x)}" y="${fmtNum(br.y)}" width="${fmtNum(br.width)}" height="${fmtNum(br.height)}" class="ruby-base-box" />`,
      );
    }
    for (const rt of [...(ruby.rtRects ?? []), ...(ruby.rtcRects ?? [])]) {
      annParts.push(
        `<rect x="${fmtNum(rt.x)}" y="${fmtNum(rt.y)}" width="${fmtNum(rt.width)}" height="${fmtNum(rt.height)}" class="ruby-rt-box" />`,
      );
    }
  }
  for (const span of analysis.overhangSpans ?? []) {
    const r = span.rect;
    const title = escapeHtml(`Ruby ${span.annotationTag} ${span.side} 探出 ${fmtNum(span.overhangPx, 2)}px`);
    annParts.push(
      `<rect x="${fmtNum(r.x)}" y="${fmtNum(r.y)}" width="${fmtNum(r.width)}" height="${fmtNum(r.height)}" class="overhang-box"><title>${title}</title></rect>`,
    );
  }
  for (const hang of analysis.hangingBoxes ?? []) {
    const r = hang.rect;
    const title = escapeHtml(`悬挂候选「${hang.char}」(${hang.side}) 探出 ${fmtNum(hang.overhangPx, 2)}px`);
    annParts.push(
      `<rect x="${fmtNum(r.x)}" y="${fmtNum(r.y)}" width="${fmtNum(r.width)}" height="${fmtNum(r.height)}" class="hanging-box"><title>${title}</title></rect>`,
    );
  }
  return annParts.join('');
}

/**
 * @param {object} analysis
 * @param {boolean} hasBackdropPng
 * @param {number} vw
 * @param {number} vh
 * @returns {string}
 */
function renderOverlaySvg(analysis, hasBackdropPng, vw, vh) {
  return `<svg class="overlay-svg" viewBox="0 0 ${vw} ${vh}" preserveAspectRatio="xMinYMin meet" role="img" aria-label="排版诊断叠加层">
    ${renderBackdrop(analysis, hasBackdropPng)}
    <g class="layer-grid" data-layer="grid">${renderGrid(analysis, vw)}</g>
    <g class="layer-heatmap" data-layer="heatmap">${renderHeatmap(analysis, hasBackdropPng)}</g>
    <g class="layer-annotations" data-layer="annotations">${renderAnnotations(analysis)}</g>
  </svg>`;
}

/** @param {object|undefined} coverage @returns {string} */
function renderCoverageNote(coverage) {
  if (!coverage) return '';
  const deviation = coverage.matchedStepStdDev === null
    ? '样本不足，未计算其标准差。'
    : `其标准差为 ${fmtNum(coverage.matchedStepStdDev, 3)} px。`;
  return `<p class="coverage-note">全量行距含估计 ${escapeHtml(coverage.estimatedLines)} 行，匹配帧基线 ${escapeHtml(coverage.matchedLines)} 行。`
    + `段内实测步长 ${escapeHtml(coverage.matchedSteps.length)} 个，${deviation}</p>`;
}

function renderPanel(side, analysis, defaultLabel) {
  const label = escapeHtml(side.label ?? defaultLabel);
  const engine = escapeHtml(analysis.meta?.engine ?? 'unknown');
  const imgSrc = resolveImageSrc(side);
  const vw = Number.isFinite(side.pngViewport?.width) ? side.pngViewport.width : Math.max(1, analysis.meta?.viewport?.width ?? 480);
  const vh = Number.isFinite(side.pngViewport?.height) ? side.pngViewport.height : Math.max(1, analysis.meta?.viewport?.height ?? 640);
  const warning = side.pngWarning && imgSrc
    ? `<details class="png-warning"><summary>${escapeHtml(side.pngWarning)} 已停用底图叠加，展开查看原图。</summary>
         <img src="${escapeHtml(imgSrc)}" alt="${label}" /></details>`
    : '';
  const imgHtml = imgSrc && !warning
    ? `<img class="stage-img" src="${escapeHtml(imgSrc)}" width="${fmtNum(vw, 0)}" height="${fmtNum(vh, 0)}" alt="${label}" />`
    : '';
  if (side.frame && imgHtml) {
    analysis = { ...analysis, overlayClips: wordGapClips(analysis.spacingGaps ?? [], side.frame) };
  }
  const coverageNote = renderCoverageNote(analysis.baselineCoverage);
  return `<div class="panel">
    <div class="panel-head">
      <strong>${label}</strong>
      <span class="meta-tag">${engine}</span>
    </div>
    ${warning}
    ${coverageNote}
    <div class="stage" style="aspect-ratio: ${vw} / ${vh};">
      ${imgHtml}
      ${renderOverlaySvg(analysis, Boolean(imgHtml), vw, vh)}
    </div>
  </div>`;
}

/** @param {string|undefined} evidence @returns {string} */
function flowNote(evidence) {
  switch (evidence) {
    case 'mixed-advances': return '发现横纵两轴的字形前进量，无法区分横竖混排与纵中横。';
    case 'vertical-advances': return '发现纵向字形前进量，无法按横排分析。';
    case 'nonhorizontal-glyph-axis': return '发现非横向的字形轴，无法按横排分析。';
    case 'horizontal-advances': return '';
    default: return '方向未核实，仅按横排估算。';
  }
}

/**
 * @param {string} caseName 已转义的用例名
 * @param {object} baseAnalysis
 * @param {object} pubAnalysis
 * @param {boolean} hasFlowNote
 * @returns {string}
 */
function renderMetricsTable(caseName, baseAnalysis, pubAnalysis, hasFlowNote) {
  const bm = reportMetrics(baseAnalysis);
  const pm = reportMetrics(pubAnalysis);
  if (!bm || !pm) {
    return '<p class="case-desc">暂停整页指标对比。请按正文方向拆分样本后分别核对。</p>';
  }
  const judge = (a, b, lowerIsBetter) => hasFlowNote && Number.isFinite(a) && Number.isFinite(b)
    ? '<span class="badge neutral">方向未核实</span>'
    : deltaBadge(a, b, lowerIsBetter);
  const lineStepBadge = baseAnalysis.baselineCoverage || pubAnalysis.baselineCoverage
    ? '<span class="badge neutral">基线覆盖不完整</span>'
    : judge(bm.lineStepStdDev, pm.lineStepStdDev, true);
  return `<div class="metrics-scroll" role="region" aria-label="${caseName}的排版指标" tabindex="0">
      <table class="metrics-table" aria-label="V2 排版量化指标对比表">
        <thead>
          <tr>
            <th>V2 量化指标</th>
            <th>归档基线</th>
            <th>fushi-layout 出版级</th>
            <th>对比判定</th>
          </tr>
        </thead>
        <tbody>
          <tr>
            <td>行距均匀度标准差（lineStepStdDev，越低越稳）</td>
            <td>${Number.isFinite(bm.lineStepStdDev) ? fmtNum(bm.lineStepStdDev, 3) + ' px' : '—'}</td>
            <td>${Number.isFinite(pm.lineStepStdDev) ? fmtNum(pm.lineStepStdDev, 3) + ' px' : '—'}</td>
            <td>${lineStepBadge}</td>
          </tr>
          <tr>
            <td>非末行平均行填充率（avgFillRatio，越高越饱满）</td>
            <td>${fmtPct(bm.avgFillRatio)}</td>
            <td>${fmtPct(pm.avgFillRatio)}</td>
            <td>${judge(bm.avgFillRatio * 100, pm.avgFillRatio * 100, false)}</td>
          </tr>
          <tr>
            <td>最大字距拉伸（maxStretchPx / 拉伸倍率）</td>
            <td>${stretchCell(bm)}</td>
            <td>${stretchCell(pm)}</td>
            <td>${judge(bm.maxStretchPx, pm.maxStretchPx, true)}</td>
          </tr>
          <tr>
            <td>Ruby 探出区间 / 悬挂候选（仅据几何判断）</td>
            <td>${fmtCount(bm.overhangCount)} 处探出 / ${fmtCount(bm.hangingCount)} 处悬挂候选</td>
            <td>${fmtCount(pm.overhangCount)} 处探出 / ${fmtCount(pm.hangingCount)} 处悬挂候选</td>
            <td><span class="badge neutral">行数 ${bm.lineCount} → ${pm.lineCount}</span></td>
          </tr>
        </tbody>
      </table>
      </div>`;
}

/**
 * 将多组「归档基线 vs `fushi-layout` 出版级模式」对比用例渲染为单文件自包含交互式 HTML 报告。
 */
export function renderWorkbenchHtml({ title = 'fushi-layout 排版美学并排对比台', cases = [] } = {}) {
  if (!Array.isArray(cases)) {
    throw new TypeError('renderWorkbenchHtml: cases 必须是数组');
  }
  const safeTitle = escapeHtml(title);

  const sections = cases.map((item, idx) => {
    const caseName = escapeHtml(item?.name ?? item?.id ?? `用例 ${idx + 1}`);
    const description = item?.description
      ? `<p class="case-desc">${escapeHtml(item.description)}</p>`
      : '';
    const baseAnalysis = resolveSideAnalysis(item.baseline);
    const pubAnalysis = resolveSideAnalysis(item.publication);
    const notes = [
      ['归档基线', flowNote(baseAnalysis.flowEvidence)],
      ['出版级', flowNote(pubAnalysis.flowEvidence)],
    ].filter(([, note]) => note).map(([label, note]) => `<p class="case-desc">${label}：${note}</p>`);
    const table = renderMetricsTable(caseName, baseAnalysis, pubAnalysis, notes.length > 0);
    return `<section class="case-card" data-case-index="${idx}">
      <header class="case-header">
        <h2>${caseName}</h2>
        ${description}
        ${notes.join('')}
      </header>
      ${table}
      <div class="compare-grid">
        ${renderPanel(item.baseline, baseAnalysis, '归档基线')}
        ${renderPanel(item.publication, pubAnalysis, 'fushi-layout 出版级模式')}
      </div>
    </section>`;
  });

  return `<!doctype html>
<html lang="zh-Hans">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>${safeTitle}</title>
<style>
  :root {
    --bg: #f6f7f9;
    --card: #ffffff;
    --ink: #17202a;
    --muted: #5b6673;
    --border: #dde2e8;
    --accent: #1d5fd0;
  }
  * { box-sizing: border-box; }
  body {
    margin: 0;
    padding: 24px;
    background: var(--bg);
    color: var(--ink);
    font-family: system-ui, -apple-system, "Segoe UI", sans-serif;
    line-height: 1.5;
  }
  .topbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 16px 20px;
    margin-bottom: 20px;
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 10px;
  }
  .topbar h1, .case-header, .panel-head { overflow-wrap: anywhere; }
  .topbar h1 { margin: 0; font-size: 20px; }
  .controls { display: flex; flex-wrap: wrap; gap: 16px; align-items: center; font-size: 14px; }
  .controls label { display: inline-flex; align-items: center; gap: 6px; cursor: pointer; user-select: none; }
  .legend { display: flex; flex-wrap: wrap; gap: 12px; font-size: 12px; color: var(--muted); margin-top: 8px; }
  .swatch { display: inline-block; width: 10px; height: 10px; border-radius: 2px; vertical-align: middle; margin-right: 4px; }
  .case-card {
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 20px;
    margin-bottom: 24px;
  }
  .case-header h2 { margin: 0 0 6px; font-size: 17px; }
  .case-desc { margin: 0 0 12px; color: var(--muted); font-size: 13px; }
  .metrics-scroll { overflow-x: auto; margin-bottom: 16px; }
  .metrics-table {
    width: 100%;
    min-width: 32rem;
    border-collapse: collapse;
    font-size: 13px;
  }
  .metrics-table th, .metrics-table td {
    text-align: left;
    padding: 8px 10px;
    border-bottom: 1px solid var(--border);
  }
  .metrics-table th { background: #f1f4f8; font-weight: 600; }
  .badge {
    display: inline-block;
    padding: 2px 8px;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 600;
  }
  .badge.good { background: #e3f6ea; color: #116b36; }
  .badge.warn { background: #fdecea; color: #9c221b; }
  .badge.neutral { background: #edf1f6; color: #465463; }
  .compare-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(320px, 100%), 1fr));
    gap: 16px;
  }
  .panel {
    border: 1px solid var(--border);
    border-radius: 8px;
    overflow: hidden;
    background: #fcfcfd;
  }
  .panel-head {
    display: flex;
    flex-wrap: wrap;
    column-gap: 8px;
    justify-content: space-between;
    align-items: center;
    padding: 8px 12px;
    background: #f1f4f8;
    border-bottom: 1px solid var(--border);
    font-size: 13px;
  }
  .meta-tag { font-family: ui-monospace, Consolas, monospace; font-size: 12px; color: var(--muted); }
  .stage {
    position: relative;
    width: 100%;
    background: #ffffff;
  }
  .stage-img, .overlay-svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    display: block;
  }
  .stage-img { object-fit: contain; object-position: top left; }
  .png-warning { padding: 10px 12px; color: #7b4100; background: #fff4dc; font-size: 13px; }
  .png-warning summary { cursor: pointer; }
  .png-warning img { display: block; max-width: 100%; margin-top: 8px; }
  .coverage-note { margin: 0; padding: 8px 12px; color: #724315; background: #fff5dc; font-size: 13px; }
  .wire-block { fill: #f9fafb; stroke: #d6dde6; stroke-width: 1; }
  .wire-line { fill: rgba(29, 95, 208, 0.08); stroke: rgba(29, 95, 208, 0.25); stroke-width: 0.75; }
  .stage-img + .overlay-svg .image-fallback { display: none; }
  .image-warning { margin: 8px 12px; font-size: 13px; color: #9c221b; }
  .grid-baseline { stroke: rgba(29, 95, 208, 0.55); stroke-width: 1; stroke-dasharray: 4 3; }
  .grid-step-label { fill: #1d5fd0; font-size: 9px; font-family: ui-monospace, Consolas, monospace; }
  .heat-normal { fill: rgba(34, 165, 89, 0.24); }
  .heat-loose { fill: rgba(235, 152, 0, 0.42); }
  .heat-overstretched { fill: rgba(217, 45, 32, 0.52); }
  .heat-screenshot-only { display: none; }
  .stage-img + .overlay-svg .heat-screenshot-only { display: inline; }
  .stage-img + .overlay-svg .heat-layout-fallback { display: none; }
  .clip-note { display: none; margin: 0; color: #475569; font-size: 13px; }
  body:not(.hide-heatmap):has(.stage-img + .overlay-svg .heat-layout-fallback) .clip-note { display: inline; }
  .ruby-base-box { fill: none; stroke: rgba(124, 58, 237, 0.75); stroke-width: 1; }
  .ruby-rt-box { fill: rgba(124, 58, 237, 0.14); stroke: rgba(124, 58, 237, 0.85); stroke-width: 0.8; }
  .overhang-box { fill: rgba(192, 38, 211, 0.35); stroke: #a21caf; stroke-width: 1.2; }
  .hanging-box { fill: rgba(8, 145, 178, 0.28); stroke: #0e7490; stroke-width: 1.2; stroke-dasharray: 2 2; }
  body.hide-grid [data-layer="grid"] { display: none; }
  body.hide-heatmap [data-layer="heatmap"] { display: none; }
  body.hide-annotations [data-layer="annotations"] { display: none; }
</style>
</head>
<body>
  <div class="topbar">
    <div>
      <h1>${safeTitle}</h1>
      <div class="legend">
        <span><i class="swatch" style="background:#1d5fd0"></i>行网格基线</span>
        <span><i class="swatch" style="background:#22a559"></i>正常字距</span>
        <span><i class="swatch" style="background:#eb9800"></i>偏松字距 (loose)</span>
        <span><i class="swatch" style="background:#d92d20"></i>过松字距 (overstretched)</span>
        <span><i class="swatch" style="background:#a21caf"></i>Ruby 探出区间</span>
        <span><i class="swatch" style="background:#0e7490"></i>悬挂候选框</span>
      </div>
    </div>
    <div class="controls" role="group" aria-label="可视化图层开关">
      <label><input type="checkbox" checked data-toggle="grid" /> 行网格基线辅助线</label>
      <label><input type="checkbox" checked data-toggle="heatmap" /> 字距拉伸热力图</label>
      <label><input type="checkbox" checked data-toggle="annotations" /> Ruby 探出与悬挂候选框</label>
      <span class="clip-note">已匹配的词间色块按帧内矩形裁剪，宽度提示和指标按完整排版计算。</span>
    </div>
  </div>
  <main>
    ${sections.join('\n')}
  </main>
  <script>
    (function () {
      for (const image of document.querySelectorAll('.stage-img')) {
        const showWireframe = () => {
          const stage = image.parentElement;
          if (!stage) return;
          const warning = document.createElement('p');
          warning.className = 'image-warning';
          warning.setAttribute('role', 'status');
          warning.textContent = '截图加载失败，已切换为线框。';
          image.remove();
          stage.after(warning);
        };
        if (image.complete) {
          if (!image.naturalWidth || !image.naturalHeight) showWireframe();
        } else {
          image.addEventListener('error', showWireframe, { once: true });
        }
      }
      const inputs = document.querySelectorAll('input[data-toggle]');
      for (const input of inputs) {
        input.addEventListener('change', () => {
          const layer = input.getAttribute('data-toggle');
          document.body.classList.toggle('hide-' + layer, !input.checked);
        });
      }
    })();
  </script>
</body>
</html>
`;
}

const USAGE = String.raw`用法：
  两种模式的专用参数不能混用。--title、--case-name 和 --out 可用于任一模式。

  横排指标使用绘制帧核对字形前进轴。发现纵向前进量或非横向的字形轴时，仅保留页面对照。
  模式 A（离线对比已导出的 fl-tree/2 JSON 与可选 PNG / Frame）：
    node tools/typography_workbench.mjs --baseline-json <a.json> --publication-json <b.json> \
      [--baseline-frame <a.frame.json>] [--publication-frame <b.frame.json>] \
      [--baseline-png <a.png>] [--publication-png <b.png>] \
      [--title <报告标题>] [--case-name <用例名>] --out <report.html>
    PNG 应为同侧完整视口截图。尺寸不匹配或无法核对时，原图单独展示。

  模式 B（直接调用 fl-engine 双模式渲染并生成报告）：
    node tools/typography_workbench.mjs --run-fl-engine <fl-engine可执行文件> --case <用例.html> \
      [--viewport 480x640] [--dpr 2] [--font-size 16] [--lang <bcp47>] \
      [--title <报告标题>] [--case-name <用例名>] --out <report.html>`;

/** 解析命令行参数，返回结构化选项对象。 */
export function parseCliArgs(argv) {
  const opts = {
    baselineJson: null,
    publicationJson: null,
    baselineFrame: null,
    publicationFrame: null,
    baselinePng: null,
    publicationPng: null,
    runFlEngine: null,
    caseFile: null,
    out: null,
    title: 'fushi-layout 多语种出版级排版并排对比台',
    caseName: null,
    viewport: '480x640',
    dpr: '2',
    fontSize: '16',
    lang: null,
  };

  // 只记录实际解析到的选项名，避免把默认值或形似选项的标题计入模式判断。
  const offline = new Set();
  const runner = new Set();
  for (let i = 0; i < argv.length; i++) {
    const flag = argv[i];
    const next = (modeFlags) => {
      modeFlags?.add(flag);
      if (i + 1 >= argv.length) throw new Error(`${flag} 缺少参数`);
      i += 1;
      return argv[i];
    };
    switch (flag) {
      case '--baseline-json': opts.baselineJson = next(offline); break;
      case '--publication-json': opts.publicationJson = next(offline); break;
      case '--baseline-frame': opts.baselineFrame = next(offline); break;
      case '--publication-frame': opts.publicationFrame = next(offline); break;
      case '--baseline-png': opts.baselinePng = next(offline); break;
      case '--publication-png': opts.publicationPng = next(offline); break;
      case '--run-fl-engine': opts.runFlEngine = next(runner); break;
      case '--case': opts.caseFile = next(runner); break;
      case '--out': opts.out = next(); break;
      case '--title': opts.title = next(); break;
      case '--case-name': opts.caseName = next(); break;
      case '--viewport': opts.viewport = next(runner); break;
      case '--dpr': opts.dpr = next(runner); break;
      case '--font-size': opts.fontSize = next(runner); break;
      case '--lang': opts.lang = next(runner); break;
      case '-h':
      case '--help':
        throw new Error(USAGE);
      default:
        throw new Error(`未知参数：${flag}\n${USAGE}`);
    }
  }

  if (!opts.out) {
    throw new Error(`缺少必需参数 --out\n${USAGE}`);
  }
  if (offline.size && runner.size) {
    throw new Error(
      `不能同时混用离线参数 ${[...offline].join('、')} 与渲染参数 ${[...runner].join('、')}`,
    );
  }
  if (runner.size) {
    if (!opts.runFlEngine || !opts.caseFile) {
      throw new Error('--run-fl-engine 与 --case 必须成对提供');
    }
  } else if (!opts.baselineJson || !opts.publicationJson) {
    throw new Error(`必须提供 --baseline-json 与 --publication-json，或 --run-fl-engine 与 --case\n${USAGE}`);
  }
  return opts;
}

function readOptionalJson(filePath) {
  return filePath ? JSON.parse(readFileSync(filePath, 'utf8')) : null;
}

/**
 * 对照 pixel.rs 的 ensure_size_matches_meta，非整数物理尺寸允许向上或向下取整。
 * @param {string | null} filePath
 * @param {{viewport?: {width: number, height: number}, device_pixel_ratio?: number}} [meta]
 * @returns {{pngBase64?: string, pngViewport?: {width: number, height: number}, pngWarning?: string}}
 */
function readOptionalPng(filePath, meta) {
  if (!filePath) return {};
  const bytes = readFileSync(filePath);
  // 8 字节 PNG 签名，随后是长度为 13 的 IHDR 块（含 CRC 共需 33 字节）。
  if (bytes.length < 33 || bytes.toString('hex', 0, 16) !== '89504e470d0a1a0a0000000d49484452') {
    throw new Error('截图缺少有效的 PNG 签名或 IHDR 头');
  }
  const width = bytes.readUInt32BE(16);
  const height = bytes.readUInt32BE(20);
  if (!width || !height) throw new Error('PNG 截图尺寸不能为零');
  const pngBase64 = bytes.toString('base64');
  const viewport = meta?.viewport;
  const dpr = meta?.device_pixel_ratio;
  if (!viewport || typeof dpr !== 'number' ||
      ![viewport.width, viewport.height, dpr].every(n => Number.isFinite(n) && n > 0)) {
    return { pngBase64, pngWarning: '缺少有效视口或 DPR，无法核对 PNG 尺寸。' };
  }
  const fits = (/** @type {number} */ px, /** @type {number} */ css) =>
    px === Math.floor(css * dpr) || px === Math.ceil(css * dpr);
  if (!fits(width, viewport.width) || !fits(height, viewport.height)) {
    const pngWarning = `PNG ${width}×${height} 与视口 ${viewport.width}×${viewport.height}（DPR ${dpr}）不符。`;
    return { pngBase64, pngWarning };
  }
  // PNG 和 SVG 共享原点与缩放；取整改变画布边界，不应再次缩放字形坐标。
  return { pngBase64, pngViewport: { width: width / dpr, height: height / dpr } };
}

/**
 * @param {string} jsonPath
 * @param {string | null} framePath
 * @param {string | null} pngPath
 */
function readSideFiles(jsonPath, framePath, pngPath) {
  const dump = readOptionalJson(jsonPath);
  return { dump, frame: readOptionalJson(framePath), ...readOptionalPng(pngPath, dump?.meta) };
}

/**
 * 两种模式均按同一侧核对。Frame 没有 case_id，两侧也可能刻意选用不同的视口。
 * @param {string} flag
 * @param {{dump: {meta?: {viewport?: {width: number, height: number}, device_pixel_ratio?: number}},
 *   frame: {schema?: string, commands?: unknown[], items?: unknown[], viewport?: number[], dpr?: number} | null}} side
 * @returns {void}
 */
function checkSideFrame(flag, { dump, frame }) {
  // 旧版 DisplayList 无版本号，width、height 是整篇文档的尺寸。
  if (Array.isArray(frame?.items) && frame.schema === undefined && frame.commands === undefined) return;
  if (frame?.schema !== 'fl-display/1' && frame?.schema !== 'fl-display/2') {
    throw new Error(`${flag} 的 schema 无效，需要 fl-display/1、fl-display/2 或旧版 DisplayList`);
  }
  if (!Array.isArray(frame.commands) || frame.items !== undefined) {
    throw new Error(`${flag} 必须使用 commands 数组，不能混用 items`);
  }
  const { viewport, dpr } = frame;
  const meta = dump?.meta;
  if (!Array.isArray(viewport) || viewport.length !== 2 ||
      !viewport.every(n => Number.isFinite(n) && n > 0) ||
      (meta?.viewport !== undefined &&
        (viewport[0] !== meta.viewport?.width || viewport[1] !== meta.viewport?.height))) {
    throw new Error(`${flag} 的 viewport 无效或与同侧布局转储不一致`);
  }
  if (typeof dpr !== 'number' || !Number.isFinite(dpr) || dpr <= 0 ||
      (meta?.device_pixel_ratio !== undefined && dpr !== meta.device_pixel_ratio)) {
    throw new Error(`${flag} 的 dpr 无效或与同侧布局转储不一致`);
  }
}

/**
 * 写已有文件时会截断其内容。跟随符号链接，并用文件标识识别硬链接和路径别名。
 * @param {string} output
 * @param {ReturnType<typeof parseCliArgs>} opts
 * @returns {void}
 */
function checkReportOutput(output, opts) {
  const target = statSync(output, { bigint: true, throwIfNoEntry: false });
  if (!target) return;
  const inputs = opts.runFlEngine ? [resolve(opts.caseFile), opts.runFlEngine] : [
    opts.baselineJson, opts.publicationJson, opts.baselineFrame, opts.publicationFrame,
    opts.baselinePng, opts.publicationPng,
  ];
  for (const path of inputs) {
    if (!path) continue;
    // 引擎也可只给命令名，此时不把不存在的相对路径当作输入。
    const source = statSync(path, { bigint: true, throwIfNoEntry: false });
    if (!source) continue;
    const same = source.ino && target.ino
      ? source.dev === target.dev && source.ino === target.ino
      : realpathSync.native(path) === realpathSync.native(output);
    if (same) throw new Error(`--out 不能覆盖输入文件：${path}`);
  }
}

/** 执行 CLI 工作流并写出单文件自包含 HTML 报告。 */
export function runCli(argv) {
  const opts = parseCliArgs(argv);
  const outPath = resolve(opts.out);
  checkReportOutput(outPath, opts);
  let caseItem;

  if (opts.runFlEngine) {
    const workDir = mkdtempSync(join(tmpdir(), 'fl-workbench-'));
    try {
      const baseJson = join(workDir, 'baseline.json');
      const baseFrame = join(workDir, 'baseline.frame.json');
      const basePng = join(workDir, 'baseline.png');
      const pubJson = join(workDir, 'publication.json');
      const pubFrame = join(workDir, 'publication.frame.json');
      const pubPng = join(workDir, 'publication.png');

      const commonArgs = [
        resolve(opts.caseFile),
        '--viewport', opts.viewport,
        '--dpr', opts.dpr,
        '--font-size', opts.fontSize,
      ];
      if (opts.lang) {
        commonArgs.push('--lang', opts.lang);
      }

      execFileSync(opts.runFlEngine, [
        ...commonArgs,
        '--glyph-metrics', 'freetype',
        '--out', baseJson,
        '--frame-out', baseFrame,
        '--png-out', basePng,
      ], { stdio: 'inherit' });

      execFileSync(opts.runFlEngine, [
        ...commonArgs,
        '--glyph-metrics', 'exact',
        '--out', pubJson,
        '--frame-out', pubFrame,
        '--png-out', pubPng,
      ], { stdio: 'inherit' });

      caseItem = {
        name: opts.caseName ?? basename(opts.caseFile),
        baseline: {
          label: '归档基线（FreeType）',
          ...readSideFiles(baseJson, baseFrame, basePng),
        },
        publication: {
          label: 'fushi-layout 出版级（Exact）',
          ...readSideFiles(pubJson, pubFrame, pubPng),
        },
      };
    } finally {
      rmSync(workDir, { recursive: true, force: true });
    }
  } else {
    caseItem = {
      name: opts.caseName ?? basename(opts.publicationJson),
      baseline: {
        label: '归档基线',
        ...readSideFiles(opts.baselineJson, opts.baselineFrame, opts.baselinePng),
      },
      publication: {
        label: 'fushi-layout 出版级',
        ...readSideFiles(opts.publicationJson, opts.publicationFrame, opts.publicationPng),
      },
    };
  }

  if (opts.runFlEngine || opts.baselineFrame) checkSideFrame('归档帧 --baseline-frame', caseItem.baseline);
  if (opts.runFlEngine || opts.publicationFrame) checkSideFrame('出版帧 --publication-frame', caseItem.publication);
  const html = renderWorkbenchHtml({ title: opts.title, cases: [caseItem] });
  mkdirSync(dirname(outPath), { recursive: true });
  writeFileSync(outPath, html, 'utf8');
  return outPath;
}

if (isEntryPoint(import.meta.url)) {
  try {
    runCli(process.argv.slice(2));
  } catch (err) {
    console.error(err instanceof Error ? err.message : String(err));
    process.exitCode = 2;
  }
}
