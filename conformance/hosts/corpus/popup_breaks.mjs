// 两份公开静态弹窗的双端断点诊断。只读各端自身的文本和断行结果，不按坐标聚类。
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { accessSync, constants, mkdirSync, mkdtempSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { extname, isAbsolute, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { isEntryPoint, matrixCliDefaults, matrixVariant } from '../../reference/common.mjs';
import { Cdp, closeBrowser, evaluateString, EXTRACT_JS, extractCase, launchReference } from '../../reference/extract.mjs';
import { buildMatrixInjectScript, LAYER_ORDER_ATTR } from '../../reference/matrix_inject.mjs';
import { resolveExecutable } from '../../reference/proc.mjs';

// 原生行首可能是等价光标位置，如注音前的基字尾。让 Chromium 从该位置选取一个字素，
// 严格核对两端及文本。不会把该偏移直接当作字素，也不靠偏移加减猜测下一节点。
const collect = '(' + function collect(root, attr) {
  const selection = getSelection();
  const records = [], scopes = [];
  const paths = new Map();
  const point = (n, offset) => n?.nodeType === Node.TEXT_NODE && paths.has(n.parentElement)
    ? [paths.get(n.parentElement), [...n.parentElement.childNodes].indexOf(n), offset] : null;
  let unsupported = false;
  // 行尾可能位于尚未采样的后代或兄弟节点，先为整棵树建立索引。
  function indexTree(el, box) {
    paths.set(el, box.path);
    let child = 0;
    for (const c of el.children) if (!c.hasAttribute(attr)) indexTree(c, box.children[child++]);
    if (child !== (box.children?.length ?? 0)) throw new Error('源子树与转储不符');
  }
  indexTree(document.documentElement, root);
  function visit(el, box) {
    if (el.localName !== box.tag) throw new Error('源元素与转储不符');
    const css = getComputedStyle(el);
    // 注音与行内原子盒各自建立行序列。只用本端的计算样式，不读取另一端的分组。
    if (css.display === 'ruby-text') scopes.push([box.path, 'annotation']);
    if (['inline-block', 'inline-flex', 'inline-grid', 'inline-table'].includes(css.display)) {
      scopes.push([box.path, 'atomic']);
    }
    if (css.columnCount !== 'auto' || css.columnWidth !== 'auto' || css.writingMode !== 'horizontal-tb' ||
        css.direction !== 'ltr' || css.order !== '0') unsupported = true;
    let child = 0;
    el.childNodes.forEach((node, index) => {
      if (node.nodeType === Node.ELEMENT_NODE && !node.hasAttribute(attr)) visit(node, box.children[child++]);
      const run = box.texts?.find(t => t.node_index === index);
      for (const c of run?.clusters ?? []) {
        if (!c.rects.some(r => r.width > 0 && r.height > 0)) continue;
        selection.collapse(node, c.offset + c.text.length);
        selection.modify('move', 'backward', 'lineboundary');
        selection.modify('extend', 'forward', 'character');
        const start = point(selection.anchorNode, selection.anchorOffset);
        const end = point(selection.focusNode, selection.focusOffset), selected = selection.toString();
        selection.collapse(node, c.offset);
        selection.modify('move', 'forward', 'lineboundary');
        records.push({ at: point(node, c.offset), text: c.text, start, end, selected,
          finish: point(selection.focusNode, selection.focusOffset) });
      }
    });
  }
  // 行首可能在同一行更早的节点，按 DOM 逻辑顺序遍历。
  try {
    visit(document.documentElement, root);
  } finally {
    selection.removeAllRanges();
  }
  return JSON.stringify({ unsupported, records, scopes });
}.toString() + ')(JSON.parse(' + EXTRACT_JS + '),' + JSON.stringify(LAYER_ORDER_ATTR) + ')';

/** @typedef {[string, number, number]} Point */
/** @param {unknown} point @returns {string} */
const key = point => JSON.stringify(point);

/** @param {string} path @param {string} parent @returns {boolean} */
const inside = (path, parent) => !parent || path === parent || path.startsWith(parent + '/');

// 列出各个独立行序列的根。未声明的嵌套、同一根的矛盾归属一律不能生成断点。
function indexScopes(scopes, dump, issues) {
  const roots = new Map();
  for (const [path, kind] of scopes) {
    const box = path && path.split('/').reduce((b, k) => b?.children?.[k], dump.root);
    if (!box?.path || box.path !== path || roots.has(path) || !['atomic', 'annotation'].includes(kind)) {
      issues.add('行归属缺少唯一的源元素');
    } else roots.set(path, kind);
  }
  // 三元组的首项是父元素路径。逐级向上，取最近的独立行序列。
  const of = point => {
    let path = point?.[0] || '';
    while (path && !roots.has(path)) path = path.slice(0, Math.max(0, path.lastIndexOf('/')));
    return path;
  };
  return { of, roots };
}

// 每一条行序列必须按 DOM 顺序覆盖其全部可见源字素。外层正文在注音前后可以
// 连续，但序列内 A → B → A、重复字素和未登记的交错都必须被拒绝。
function summarize(all, rows, issues, dump, scopes) {
  const visible = new Set();
  function scan(box) {
    for (const t of box.texts ?? []) for (const c of t.clusters) {
      if (!c.rects.some(r => Number.isFinite(r.width) && Number.isFinite(r.height) &&
          r.width > 0 && r.height > 0)) continue;
      const id = key([box.path, t.node_index, c.offset]);
      if (visible.has(id)) issues.add('源字素重复');
      visible.add(id);
    }
    for (const child of box.children ?? []) scan(child);
  }
  scan(dump.root);
  const order = new Map(all.map((p, i) => [key(p), i]));
  rows.sort((a, b) => order.get(key(a[0])) - order.get(key(b[0])));
  const members = rows.flat().map(key);
  if (!all.length || visible.size !== all.length || members.some(p => !visible.has(p)) ||
      members.length !== all.length || new Set(members).size !== all.length ||
      order.size !== all.length || members.some(p => !order.has(p))) issues.add('字素有遗漏或重复');
  const last = new Map();
  for (const row of rows) {
    const scope = scopes.of(row[0]);
    for (const point of row) {
      const index = order.get(key(point));
      if (scopes.of(point) !== scope || index <= (last.get(scope) ?? -1)) issues.add('源字素顺序与行顺序不符');
      last.set(scope, index);
    }
  }
  const starts = rows.map(row => row[0]);
  const result = { visible: all.length, starts, issues: [...issues],
    owners: starts.map(point => scopes.of(point)),
    tracks: all.map(point => {
      const path = scopes.of(point);
      return [point, path, scopes.roots.get(path) ?? 'body'];
    }) };
  if (!issues.size) result.breaks = { lines: starts, columns: [all[0]] };
  return result;
}

export function browserRows({ unsupported, records, scopes = [] }, dump) {
  const issues = new Set();
  if (unsupported) issues.add('分栏或非默认阅读顺序');
  const index = indexScopes(scopes, dump, issues);
  const groups = new Map(), ends = new Map(), previous = new Map();
  const glyphs = new Map(records.map(r => [key(r.at), r]));
  for (const [i, r] of records.entries()) {
    const scope = index.of(r.at);
    const id = key([scope, r.start]), first = glyphs.get(key(r.start));
    if (!r.start || !r.finish || !first || first.text !== r.selected ||
        key(r.end) !== key([r.start[0], r.start[1], r.start[2] + first.text.length])) {
      issues.add('无法唯一确定行首字素');
    }
    if (!groups.has(id)) {
      // 从紧随行首原子盒的正文回退时，浏览器可以落到盒内首字。该字已经是内层
      // 行首，外层只登记本行直接持有的首个可见字素。必须有连续的原子盒实证。
      if (first !== r && !isLeadingAtomic(records, i, first, scope, index)) {
        issues.add('行首与首个可见字素不符');
      }
      groups.set(id, []);
    } else if (previous.get(scope) !== id) issues.add('嵌套行的归属待确认');
    const finish = key([scope, r.finish]);
    if (ends.has(id) && ends.get(id) !== finish) issues.add('同一行起点对应多个终点');
    ends.set(id, finish);
    groups.get(id).push(r.at);
    previous.set(scope, id);
  }
  if (new Set(ends.values()).size !== ends.size) issues.add('多行共用同一终点');
  return summarize(records.map(r => r.at), [...groups.values()], issues, dump, index);
}

function isLeadingAtomic(records, at, first, scope, index) {
  if (!first) return false;
  const child = index.of(first.at);
  if (child === scope || !inside(child, scope) || index.roots.get(child) !== 'atomic') return false;
  let start = at;
  while (start > 0 && inside(records[start - 1].at[0], child)) start--;
  return start < at && records[start] === first && key(first.start) === key(first.at);
}

/**
 * 在读取行之前按源序建立字素索引。不可见项保留空位，避免后续下标偏移。
 * @param {{ nodes: [number, string, number][], sources: number }} trace
 * @param {{ root: any }} dump @param {Set<string>} issues
 * @returns {{ nodes: Map<number, (Point|null)[]>, all: Point[] }}
 */
function indexSourceNodes(trace, dump, issues) {
  const nodes = new Map(), all = [];
  for (const [id, path, index] of trace.nodes) {
    if (!Number.isSafeInteger(id) || id < 0 || id >= trace.sources || nodes.has(id)) {
      issues.add('源文本节点编号非法或重复');
    }
    const box = (path ? path.split('/') : []).reduce((b, k) => b?.children?.[k], dump.root);
    const run = box?.texts?.find(t => t.node_index === index);
    if (!run) {
      issues.add('源文本节点无法定位');
      continue;
    }
    nodes.set(id, run.clusters.map(c => {
      if (!c.rects.some(r => r.width > 0 && r.height > 0)) return null;
      /** @type {Point} */
      const point = [path, index, c.offset];
      all.push(point);
      return point;
    }));
  }
  return { nodes, all };
}

export function nativeRows({ trace, dump }) {
  const issues = new Set(), rows = [];
  const elements = new Map(trace.elements), scopes = new Map();
  if (elements.size !== (trace.elements ?? []).length || new Set(elements.values()).size !== elements.size) {
    issues.add('源元素编号与路径不是一一对应');
  }
  const { nodes, all } = indexSourceNodes(trace, dump, issues);
  /** @param {number} id @param {string} kind @returns {string|undefined} */
  function boundary(id, kind) {
    const path = elements.get(id);
    if (!path || (scopes.has(path) && scopes.get(path) !== kind)) {
      issues.add('嵌套行的归属待确认');
    } else scopes.set(path, kind);
    return path;
  }
  /** @param {[number, number]} text @param {Point[]} row @returns {void} */
  function readText([node, cluster], row) {
    if (node >= trace.sources) return; // 伪元素生成内容没有源文本锚点。
    const point = nodes.get(node)?.[cluster];
    if (point === undefined) issues.add('源字素无法定位');
    if (point) row.push(point);
  }
  /** @param {any} ruby @param {Point[]} row @returns {void} */
  function readRuby(ruby, row) {
    visit(ruby.base, row);
    for (const name of ['rt', 'rtc']) {
      const part = ruby[name];
      if (!part.length) continue;
      const owner = boundary(ruby[name + '_elem'], 'annotation');
      const track = readLine(part);
      if (owner && track.some(p => !inside(p[0], owner))) issues.add('注音不属于声明的轨道');
    }
  }
  /** @param {any[]} items @param {Point[]} row @returns {void} */
  function visit(items, row) {
    for (const item of items) {
      if (item.text) readText(item.text, row);
      else if (item.ruby) readRuby(item.ruby, row);
      else if (item.atomic !== undefined) boundary(item.atomic, 'atomic');
      else if (item !== 'marker') issues.add('未知行内项');
    }
  }
  /** @param {any[]} items @returns {Point[]} */
  function readLine(items) {
    const row = [];
    visit(items, row);
    if (row.length) rows.push(row);
    return row;
  }
  // 嵌套容器可能先于外层完成排版。同一容器的逻辑行序须在跨容器排序之前核对，
  // 否则只交换相邻两行内容，按 DOM 排序后会恢复成看似正确的断点。
  const order = new Map(all.map((p, i) => [key(p), i]));
  const previous = new Map(), lastMember = new Map();
  for (const [container, line, items] of trace.lines) {
    if (!Number.isSafeInteger(line) || line <= (previous.get(container) ?? -1)) {
      issues.add('容器的逻辑行号重复或倒序');
    }
    previous.set(container, line);
    for (const p of readLine(items)) {
      const rank = order.get(key(p));
      if (rank === undefined || rank <= (lastMember.get(container) ?? -1)) issues.add('原生逻辑行与源字素次序不符');
      lastMember.set(container, rank);
    }
  }
  return summarize(all, rows, issues, dump, indexScopes(scopes, dump, issues));
}

// 旧断点格式只有行首与栏首。即使行首列表相同，漏掉一层原子盒也会改变其含义。
// 只校验两边是否观察了同一批源字素及其层级，实际在哪一字折行仍分别记录。
export function pairedBreaks(reference, actual) {
  if (!reference.breaks || !actual.breaks) return null;
  if (!reference.tracks?.length || key(reference.tracks) !== key(actual.tracks)) return null;
  return { reference: reference.breaks, actual: actual.breaks };
}

/** @param {string} path */
function directExecutable(path) {
  const file = realpathSync(path);
  if (process.platform === 'win32' && extname(file).toLowerCase() !== '.exe') {
    throw new Error('Windows 工具必须是可直接启动的 .exe 文件');
  }
  accessSync(file, constants.X_OK);
  // 保留调用名称，Cargo 等工具的代理入口按启动文件名选择命令。
  return path;
}

/** @param {string | undefined} configured 由运行者通过 CHROME 配置的本机程序 */
export function popupChromePath(configured = process.env.CHROME) {
  if (!configured || !isAbsolute(configured)) throw new Error('请将 CHROME 设为 Chromium 可执行文件的绝对路径');
  return directExecutable(resolveExecutable(configured));
}

/** @param {NodeJS.ProcessEnv} env */
export function popupCargoPath(env = process.env) {
  // 仅使用显式工具链覆盖或 Cargo 安装目录，禁止从启动目录与 PATH 寻找程序。
  return directExecutable(resolveExecutable('cargo', { ...env, PATH: '', PATHEXT: '.EXE' }));
}

/** @param {NodeJS.ProcessEnv} env @returns {string[]} */
export function probeFlags(env) {
  const profile = env.FL_POPUP_PROFILE ?? 'debug';
  if (!['debug', 'release'].includes(profile)) throw new Error('FL_POPUP_PROFILE 只接受 debug 或 release');
  return profile === 'release' ? ['--release'] : [];
}

/** @returns {Promise<void>} */
async function main() {
  const chrome = popupChromePath();
  const cargo = popupCargoPath();
  const repo = fileURLToPath(new URL('../../../', import.meta.url));
  const log = execFileSync(cargo, ['test', '--locked', '--offline', ...probeFlags(process.env),
    '-j', '2', '-p', 'fl_engine', '--lib',
    'layout::popup_probe::public_popups', '--', '--exact', '--ignored', '--nocapture'],
    { cwd: repo, encoding: 'utf8', maxBuffer: 8 * 1024 * 1024, windowsHide: true });
  const runs = log.split(/\r?\n/).filter(line => line.startsWith('FL_POPUP ')).map(line => JSON.parse(line.slice(9)));
  assert.deepEqual(runs.map(r => r.dump.meta.case_id),
    ['dict/mdx/grid-table-popup.html', 'dict/yomitan/structured-content.html']);
  const target = resolve(repo, process.env.CARGO_TARGET_DIR || 'target');
  mkdirSync(target, { recursive: true });
  const out = mkdtempSync(join(target, 'popup-breaks-'));
  const opt = { ...matrixCliDefaults(out), viewport: '360x640', dpr: 2 };
  const matrix = matrixVariant(opt);
  const documents = [];
  const launched = await launchReference(chrome, 60000);
  let cdp;
  try {
    cdp = await Cdp.connect(launched.transport, 60000);
    const { product } = await cdp.send('Browser.getVersion');
    for (const [i, run] of runs.entries()) {
      const { case_id, variant } = run.dump.meta;
      assert.equal(variant, matrix.variant);
      const actual = nativeRows(run);
      let observed;
      await extractCase(cdp, join(repo, 'conformance/corpus', case_id), case_id, {
        ...matrix, engine: 'chromium/' + product.split('/')[1], injectScript: buildMatrixInjectScript(opt),
        out, dpr: opt.dpr,
        async inspectSnapshot(sid, contextId) {
          assert.equal(observed, undefined);
          const evaluate = expression => evaluateString(cdp, sid, expression, { contextId });
          const before = await evaluate(EXTRACT_JS);
          observed = JSON.parse(await evaluate(collect));
          assert.equal(await evaluate(EXTRACT_JS), before);
        },
      });
      const file = join(out, case_id.slice(0, -5), variant + '.json');
      const ref = JSON.parse(readFileSync(file, 'utf8'));
      assert.equal(ref.meta.case_id, case_id);
      assert.equal(ref.meta.variant, variant);
      const reference = browserRows(observed, ref);
      const save = (name, data) => writeFileSync(join(out, i + '.' + name + '.json'), JSON.stringify(data) + '\n');
      save('actual', run.dump);
      save('diagnostic', { case_id, variant, reference, actual, observed, trace: run.trace });
      const sample = { reference: case_id.slice(0, -5) + '/' + variant + '.json', actual: i + '.actual.json' };
      documents.push({ id: case_id, samples: { [variant]: sample } });
      const pair = pairedBreaks(reference, actual);
      if (pair) {
        // 各自完备时即使两端不一致也原样交给 report.mjs 判定。
        save('breaks', { case_id, variant, ...pair });
        sample.breaks = i + '.breaks.json';
        console.log(case_id, '已取得独立断点', reference.starts.length, actual.starts.length);
      } else {
        console.log(case_id, '未验证', [...reference.issues, ...actual.issues].join('、') || '两端源字素的轨道归属不一致');
        if (process.env.FL_POPUP_REQUIRE_EVIDENCE === '1') process.exitCode = 1;
      }
    }
  } finally {
    await closeBrowser(cdp, launched);
  }
  // 只代表这两份公开样本，和本机真实词典的抽样清单隔离。
  const plan = { category: 'popup', groups: [{ minimum: 2, variants: [matrix.variant], documents }] };
  writeFileSync(join(out, 'public.local.json'), JSON.stringify(plan, null, 2) + '\n');
  console.log(out);
}

if (isEntryPoint(import.meta.url)) {
  if (process.argv.length > 2) throw new Error('请通过 CHROME 配置 Chromium；本命令不接收位置参数');
  await main();
}
