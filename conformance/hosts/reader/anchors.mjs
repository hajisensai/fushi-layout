// 只在本地阅读器回归里使用。传给页面的是抽样序号，原生首码点不注入参考端。
const norms = [2500, 5000, 7500, 9899];
// 与 fl_host 的章节 Index 一致，从 body 开始，排除整棵非正文子树。
// fl-tree/2 没有元素属性，工具栏标记只能在页面 DOM 上核对。
export const excludedTags = Object.freeze(['head', 'rt', 'rp', 'rtc', 'script', 'style', 'template', 'noscript',
  'title', 'noembed', 'noframes', 'datalist']);
const excludedSelector = [...excludedTags, 'body[data-fushi-chrome]', 'body [data-fushi-chrome]'].join(',');

/** @param {any} records @param {number} total @param {boolean} continuous */
export function validBookmarks(records, total, continuous) {
  if (!Array.isArray(records) || records.length !== (continuous ? norms.length : 0)) return false;
  return records.every((m, i) => {
    if (m?.norm !== norms[i] || ![m.before, m.after].every(a =>
      Array.isArray(a) && a.length === 2 && a.every(Number.isFinite))) return false;
    if (m.unit === null) return m.path === null && m.node === null &&
      m.before[0] === m.after[0] && m.before[1] === m.after[1];
    return Number.isSafeInteger(m.unit) && m.unit >= 0 && m.unit < total &&
      typeof m.path === 'string' && /^\d+(?:\/\d+)*$/.test(m.path) &&
      Number.isSafeInteger(m.node) && m.node >= 0;
  });
}

/** @param {any} records @param {number} total @param {boolean} continuous */
export function validWindows(records, total, continuous) {
  return Array.isArray(records) && records.length === (continuous ? 9 : 0) &&
    records.every(m => Number.isFinite(m?.x) && Number.isFinite(m.y) &&
      [m.start, m.read, m.end].every(n => Number.isSafeInteger(n) && n >= 0 && n <= total) &&
      m.end >= m.start);
}

/** 只替换原阅读器启动配置中的精确偏移，不在加载后再补一次定位。
 * @param {string} boot @param {number} unit @param {number} total */
export function resumeBoot(boot, unit, total) {
  const prefix = 'window.__fushiReaderConfig = ';
  const suffix = ';window.__fushiEngine.install(window.__fushiReaderConfig);';
  if (!Number.isSafeInteger(unit) || unit <= 0 || !Number.isSafeInteger(total) || unit >= total ||
      !boot.startsWith(prefix) || !boot.endsWith(suffix)) throw new Error('重开参数不合法');
  const config = JSON.parse(boot.slice(prefix.length, -suffix.length));
  if (config.viewMode !== 'continuous' || config.initialCharOffset !== -1 ||
      config.initialCharOffsetEnd !== -1 || config.initialFragment !== null ||
      config.initialProgress !== 0) throw new Error('重开参考须从原始连续阅读配置启动');
  return prefix + JSON.stringify({ ...config, initialCharOffset: unit }) + suffix;
}

/** @param {any} record @param {any} live @param {number} total */
export function restoredFromDisk(record, live, total) {
  const p = live?.points?.[0];
  return live?.total === total && live.mismatch === false && live.points?.length === 1 &&
    p?.visible === true && p.drawn === true && p.index === record.unit &&
    p.path === record.path && p.node === record.node && p.offset === record.offset;
}

/** @param {number[]} offsets @param {boolean} [continuous] @param {boolean} [initialOnly] */
export function anchorExpression(offsets, continuous = false, initialOnly = false) {
  if (!Array.isArray(offsets) || offsets.length > 64 ||
      offsets.some((v, i) => !Number.isSafeInteger(v) || v < 0 || (i && v <= offsets[i - 1]))) {
    throw new Error('阅读位置样本无效');
  }
  return `(async () => {
    const reader = window.fushiReader;
    const units = window.fushiStudyUnits;
    const total = reader._textIndex().total;
    const offsets = ${JSON.stringify(offsets)};
    const graphemes = new Intl.Segmenter('und', { granularity: 'grapheme' });
    let previous;
    const locate = (index, ordered = false) => {
      const hit = reader.textNodeAtCharOffset(index);
      if (!hit || !reader.charOffsetInRange(index) || hit.node?.nodeType !== Node.TEXT_NODE ||
          !Number.isSafeInteger(hit.remaining) || hit.remaining < 0) return null;
      const base = reader.nodeStartOffsets.get(hit.node);
      if (!Number.isSafeInteger(base) || base < 0 || base + hit.remaining !== index) return null;
      const text = hit.node.textContent;
      const offset = units.unitStartOffset(text, hit.remaining);
      if (!Number.isSafeInteger(offset) || offset < 0 || offset >= text.length) return null;
      // 与 fl-tree/2 一样，在原 DOM 文本节点内按扩展字素取半开区间。禁止向前吸附。
      const part = graphemes.segment(text).containing(offset);
      if (!part || part.index !== offset) return null;
      const cp = text.codePointAt(offset);
      if (cp >= 0xd800 && cp <= 0xdfff) return null;
      const extent = part.segment.length;
      const range = document.createRange();
      range.setStart(hit.node, offset);
      range.setEnd(hit.node, offset + extent);
      const rects = [...range.getClientRects()].filter(r => r.width > 0 && r.height > 0);
      const drawn = rects.length > 0;
      const visible = rects.some(r => r.right > 0 && r.bottom > 0 && r.left < innerWidth && r.top < innerHeight);
      const el = hit.node.parentElement;
      if (!el || el.closest(${JSON.stringify(excludedSelector)})) return null;
      const path = [];
      for (let n = el; n !== document.documentElement; n = n.parentElement) {
        if (!n.parentElement) return null;
        path.push(Array.prototype.indexOf.call(n.parentElement.children, n));
      }
      // 只有初始抽样序号递增。复位、旧进度等跳转可以逆向，不能沿用上一次抽样位置。
      if (ordered) {
        if (previous && (previous.node === hit.node
          ? offset <= previous.offset
          : !(previous.node.compareDocumentPosition(hit.node) & Node.DOCUMENT_POSITION_FOLLOWING))) return null;
        previous = { node: hit.node, offset };
      }
      // 首码点和长度相同也可能是不同的组合附标或异体选择符。完整字素只在核对时留在内存中。
      return { index, cp, extent, grapheme: part.segment, drawn, visible, path: path.reverse().join('/'),
        node: Array.prototype.indexOf.call(el.childNodes, hit.node), offset };
    };
    reader.buildNodeOffsets();
    const points = offsets.map(index => locate(index, true));
    if (${initialOnly === true}) return {total, points, mismatch: window.__flCalls.includes('onTextMapMismatch')};
    const visits = [];
    if (offsets.length) {
      for (const n of [0, Math.floor(offsets.length / 2), offsets.length - 1, 0]) {
        const index = offsets[n];
        await reader.restoreToCharOffset(index);
        await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
        const current = locate(index);
        const before = points[n];
        visits.push(Boolean(before && current && current.visible && current.path === before.path &&
          current.node === before.node && current.offset === before.offset &&
          current.grapheme === before.grapheme));
      }
    }
    const bookmarks = [];
    const windows = [];
    if (${continuous === true}) {
      const sample = () => {
        const details = window.fushiProgressDetails().split(',').map(Number);
        const [read, count, start, end] = details;
        if (details.length !== 4 || count !== total || !details.every(Number.isSafeInteger) ||
            read !== (reader.isAtEnd() ? total : reader.firstVisibleCharOffsetByScan()))
          throw new Error('阅读器进度与首边计数不一致');
        windows.push({ x: scrollX, y: scrollY, read, start, end });
      };
      sample();
      for (const norm of ${JSON.stringify(norms)}) {
        const progress = norm / 10000;
        const node = reader.findNodeAtProgress(progress);
        const before = [scrollX, scrollY];
        await reader.restoreProgress(progress);
        await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
        const unit = node ? reader.nodeStartOffsets.get(node) : null;
        const point = node ? locate(unit) : null;
        if (node && (!point || !point.drawn || reader.textNodeAtCharOffset(unit).node !== node))
          throw new Error('进度目标缺少正文坐标');
        bookmarks.push({ norm, unit, path: point?.path ?? null, node: point?.node ?? null,
          before, after: [scrollX, scrollY] });
        sample();
      }
      await reader.restoreProgress(0.5);
      await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
      const x = scrollX, y = scrollY;
      for (const delta of [17, 60, 160, 317]) {
        const vertical = reader.isVertical();
        scrollTo({left: vertical ? x - delta : x, top: vertical ? y : y + delta, behavior: 'instant'});
        await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
        sample();
      }
    }
    return { total, points, visits, bookmarks, windows, bounds: !reader.charOffsetInRange(-1) &&
      !reader.charOffsetInRange(total) && reader.textNodeAtCharOffset(total) === null,
      mismatch: window.__flCalls.includes('onTextMapMismatch') };
  })()`;
}

// 按原始 DOM 的元素路径、文本节点序号和 UTF-16 偏移严格定位，不能用全文搜索代替。
/** @param {{total:number,anchors:[number,number][]}} study @param {any} live @param {any} root */
export function compareStudy(study, live, root, limit = 64) {
  const { total, anchors } = study;
  if (!Number.isInteger(limit) || limit < 1 || limit > 64) throw new Error('抽样上限无效');
  const size = Math.min(limit, total);
  if (!Number.isSafeInteger(total) || total < 0 || !Array.isArray(anchors) || anchors.length !== size ||
      anchors.some(([i, cp], n) => i !== (size === 1 ? 0 : Math.floor(n * (total - 1) / (size - 1))) ||
        !Number.isInteger(cp) || cp < 0 || cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff))) throw new Error('原生阅读位置样本不完整');
  /** @type {Map<string,any[]>} */
  const index = new Map();
  /** @param {any} el */
  function visit(el) {
    if (excludedTags.includes(el.tag)) return;
    for (const run of el.texts ?? []) {
      const key = el.path + ':' + run.node_index;
      if (index.has(key)) throw new Error('正文节点重复');
      index.set(key, run.clusters);
    }
    for (const child of el.children ?? []) visit(child);
  }
  visit(root);
  const valid = live?.total === total && live.bounds === true && live.mismatch === false &&
    Array.isArray(live.points) && live.points.length === anchors.length;
  const positions = new Set();
  let js = 0, engine = 0;
  for (const [n, [i, cp]] of anchors.entries()) {
    const p = live?.points?.[n];
    if (!p || p.index !== i || p.cp !== cp || p.drawn !== true ||
        typeof p.grapheme !== 'string' || p.grapheme.length !== p.extent || p.grapheme.codePointAt(0) !== cp ||
        typeof p.path !== 'string' || !Number.isSafeInteger(p.node) || p.node < 0 ||
        !Number.isSafeInteger(p.offset) || p.offset < 0) continue;
    const key = p.path + ':' + p.node + ':' + p.offset;
    if (positions.has(key)) continue;
    positions.add(key);
    js++;
    const run = index.get(p.path + ':' + p.node);
    const matches = run?.filter(c => c.offset === p.offset);
    if (matches?.length === 1 && matches[0].text === p.grapheme &&
        matches[0].rects.some(/** @param {any} r */ r =>
          Number.isFinite(r.width) && Number.isFinite(r.height) && r.width > 0 && r.height > 0)) engine++;
  }
  const visits = Array.isArray(live?.visits) && live.visits.length === 4
    ? live.visits.filter(/** @param {boolean} v */ v => v === true).length : 0;
  return { valid, samples: size, js, engine, visits, pass: valid && size > 0 && visits === 4 && engine === size };
}


/**
 * 纯插图没有可供回跳的学习单位。仅在阅读器实际解码了图片、参考与引擎的可见图片逐个匹配时记为插图通过。
 * @param {{imageOnly?:boolean, study:{total:number, anchors:unknown[]}}} chapter
 * @param {number} decoded
 * @param {any} root
 * @returns {boolean}
 */
export function validImageChapter(chapter, decoded, root) {
  if (chapter.imageOnly !== true || chapter.study.total !== 0 || chapter.study.anchors.length ||
      !Number.isSafeInteger(decoded) || decoded < 1) return false;
  const paths = new Set();
  /** @param {any} el @returns {boolean} */
  function visit(el) {
    if (el.tag === 'img') {
      const r = el.rect;
      if (!r || !Number.isFinite(r.width) || !Number.isFinite(r.height) || r.width <= 0 || r.height <= 0 ||
          typeof el.path !== 'string' || paths.has(el.path)) return false;
      paths.add(el.path);
    }
    return (el.children ?? []).every(visit);
  }
  return visit(root) && paths.size === decoded;
}
