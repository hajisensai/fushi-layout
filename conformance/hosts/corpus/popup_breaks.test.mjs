import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { browserRows, nativeRows, pairedBreaks, popupCargoPath, popupChromePath, probeFlags } from './popup_breaks.mjs';

const point = offset => ['', 0, offset];
const run = { node_index: 0, clusters: [0, 2, 3].map(offset => ({
  offset, rects: [{ width: offset === 2 ? 0 : 10, height: 10 }],
})) };
const dump = { root: { path: '', texts: [run] } };
const glyph = i => ({ text: [1, i] });
const native = rows => nativeRows({ dump, trace: { sources: 2, nodes: [[1, '', 0]],
  lines: rows.map((row, i) => [0, i, row]) } });
const select = (text, offset) => ({ at: point(offset), text, selected: text,
  start: point(offset), end: point(offset + text.length), finish: point(offset + text.length) });

test('独立观测有两个可见行首，跳过零宽折叠空格并保留 UTF-16 偏移', () => {
  const expected = { lines: [point(0), point(3)], columns: [point(0)] };
  const records = [select('𠮷', 0), select('中', 3)];
  assert.deepEqual(browserRows({ records }, dump).breaks, expected);
  assert.deepEqual(native([[glyph(0), glyph(1)], [glyph(2)]]).breaks, expected);
  assert.equal(browserRows({ records, unsupported: true }, dump).breaks, undefined);
});

test('漏采、重复及无源锚点不出具证据', () => {
  assert.equal(native([[glyph(0)]]).breaks, undefined);
  assert.equal(native([[glyph(0), glyph(2)], [glyph(2)]]).breaks, undefined);
  assert.equal(native([[glyph(0), glyph(2), glyph(3)]]).breaks, undefined);
  assert.equal(browserRows({ records: [select('𠮷', 0)] }, dump).breaks, undefined);
});

test('仅选到半个字素或两个起点共享行尾时保持未验证', () => {
  for (const field of [{ end: point(1) }, { finish: point(4) }, { start: null }]) {
    const records = [{ ...select('𠮷', 0), ...field }, select('中', 3)];
    assert.equal(browserRows({ records }, dump).breaks, undefined);
  }
});

test('注音轨道可单独定位，归属未定时不并入基文冒充完整行', () => {
  const ruby = native([[{ ruby: { base: [glyph(0)], rt: [glyph(2)], rtc: [] } }]]);
  assert.deepEqual(ruby.starts, [point(0), point(3)]);
  assert.equal(ruby.breaks, undefined);
  assert.equal(native([[{ atomic: 1 }, glyph(0), glyph(2)]]).breaks, undefined);
});

test('嵌套行回到外层时，保留注音锚点及歧义，不把外层拆成两行', () => {
  const third = { ...run, clusters: [...run.clusters, { offset: 4, rects: [{ width: 5, height: 10 }] }] };
  const records = [select('𠮷', 0), select('と', 3), { ...select('𠮷', 0), at: point(4), text: '。' }];
  const result = browserRows({ records }, { root: { path: '', texts: [third] } });
  assert.deepEqual(result.starts, [point(0), point(3)]);
  assert.ok(result.issues.includes('嵌套行的归属待确认'));
  assert.equal(result.breaks, undefined);
});

test('源节点缺测和单行内的乱序不能仅靠总数通过', () => {
  const hidden = { ...run, node_index: 1 };
  const partial = nativeRows({ dump: { root: { path: '', texts: [run, hidden] } },
    trace: { sources: 2, nodes: [[1, '', 0]], lines: [[0, 0, [glyph(0), glyph(2)]]] } });
  assert.equal(partial.breaks, undefined);
  assert.equal(native([[glyph(2), glyph(0)]]).breaks, undefined);
});

test('原生轨道找不到源路径或文本节点时记录缺测', () => {
  for (const node of [[1, '9', 0], [1, '', 9]]) {
    const result = nativeRows({ dump, trace: { sources: 2, nodes: [node], lines: [[0, 0, [glyph(0), glyph(2)]]] } });
    assert.ok(result.issues.includes('源文本节点无法定位'));
    assert.equal(result.breaks, undefined);
  }
});

// 两个根下各有一个文本节点，外层正文遇到独立行内盒或注音。
const cluster = { rects: [{ width: 10, height: 10 }], offset: 0 };
const nested = { root: { path: '', texts: [{ node_index: 1, clusters: [cluster] }],
  children: [{ path: '0', texts: [{ node_index: 0, clusters: [cluster] }] }] } };
const at = ['0', 0, 0], next = ['', 1, 0], finish = ['0', 0, 1];
const head = { at, text: '名', selected: '名', start: at, end: finish, finish };
const tail = { ...head, at: next, text: ' ' };
const items = { sources: 4, nodes: [[2, '0', 0], [3, '', 1]], elements: [[0, ''], [1, '0']] };

test('原子盒与外层行的原生光标可重合，每个源字素只归属一条行序列', () => {
  const trace = { ...items, lines: [[1, 0, [{ text: [2, 0] }]], [0, 0, [{ atomic: 1 }, { text: [3, 0] }]]] };
  const observed = { records: [head, tail], scopes: [['0', 'atomic']] };
  const expected = { lines: [at, next], columns: [at] };
  assert.deepEqual(nativeRows({ trace, dump: nested }).breaks, expected);
  assert.deepEqual(browserRows(observed, nested).breaks, expected);
  const reference = browserRows(observed, nested);
  assert.deepEqual(pairedBreaks(reference, nativeRows({ trace, dump: nested })),
    { reference: expected, actual: expected });
  const lost = nativeRows({ trace: { ...trace, lines: [trace.lines[0], [0, 0, [{ text: [3, 0] }]]] }, dump: nested });
  assert.deepEqual(lost.breaks, expected);
  assert.equal(pairedBreaks(reference, lost), null);
  for (const scopes of [[['1', 'atomic']], [['0', 'annotation']], [['0', 'atomic'], ['0', 'atomic']]]) {
    assert.equal(browserRows({ ...observed, scopes }, nested).breaks, undefined);
  }
  for (const elements of [[], [[1, '0'], [1, '1']], [[1, '9']]]) {
    assert.equal(nativeRows({ trace: { ...trace, elements }, dump: nested }).breaks, undefined);
  }
});

test('有独立源轨的注音容许与正文共享行尾，错配归属不得出证', () => {
  const base = { at: ['', 0, 0], text: '花', selected: '花', start: ['', 0, 0], end: ['', 0, 1], finish };
  const tree = { root: { ...nested.root, texts: [{ node_index: 0, clusters: [cluster] }] } };
  const observed = { records: [base, head], scopes: [['0', 'annotation']] };
  const nativeRuby = (rt_elem) => nativeRows({ trace: { ...items, nodes: [[3, '', 0], [2, '0', 0]],
    lines: [[0, 0, [{ ruby: { base: [{ text: [3, 0] }], rt: [{ text: [2, 0] }], rtc: [], rt_elem } }]]] },
    dump: tree });
  const expected = { lines: [base.at, at], columns: [base.at] };
  assert.deepEqual(browserRows(observed, tree).breaks, expected);
  assert.deepEqual(nativeRuby(1).breaks, expected);
  assert.equal(nativeRuby(0).breaks, undefined);
  assert.equal(nativeRuby(9).breaks, undefined);
  assert.equal(browserRows({ ...observed, scopes: [] }, tree).breaks, undefined);
});

test('重复的原生行号与源节点编号不能按字素数量蒙混过关', () => {
  assert.equal(native([[glyph(2)], [glyph(0)]]).breaks, undefined);
  const source = { sources: 2, nodes: [[1, '', 0]], lines: [[0, 0, [glyph(0)]], [0, 1, [glyph(2)]]] };
  assert.equal(nativeRows({ trace: { ...source, nodes: [...source.nodes, ...source.nodes] }, dump }).breaks, undefined);
  for (const line of [0, -1, NaN]) {
    const lines = [source.lines[0], [0, line, [glyph(2)]]];
    assert.equal(nativeRows({ trace: { ...source, lines }, dump }).breaks, undefined);
  }
});

test('采集命令只允许本机默认和 CI 发布配置', () => {
  assert.deepEqual(probeFlags({}), []);
  assert.deepEqual(probeFlags({ FL_POPUP_PROFILE: 'release' }), ['--release']);
  assert.throws(() => probeFlags({ FL_POPUP_PROFILE: 'typo' }), /FL_POPUP_PROFILE/);
});

test('两端分别采集到相同行数时仍保留不同的断点', () => {
  const extended = { ...run, clusters: [...run.clusters, { offset: 4, rects: [{ width: 10, height: 10 }] }] };
  const tree = { root: { path: '', texts: [extended] } };
  const first = select('𠮷', 0);
  const second = { ...select('中', 3), finish: point(5) };
  const reference = browserRows({ records: [first, second, { ...second, at: point(4), text: '。' }] }, tree);
  const actual = nativeRows({ dump: tree, trace: {
    sources: 2, nodes: [[1, '', 0]], lines: [[0, 0, [glyph(0), glyph(2)]], [0, 1, [glyph(3)]]],
  } });
  assert.deepEqual(reference.breaks, { lines: [point(0), point(3)], columns: [point(0)] });
  assert.deepEqual(actual.breaks, { lines: [point(0), point(4)], columns: [point(0)] });
});

test('Chromium 从 CHROME 取现有绝对可执行文件路径', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-popup-chrome-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const file = join(dir, process.platform === 'win32' ? 'chrome.exe' : 'chrome');
  assert.throws(() => popupChromePath(''), /CHROME/);
  assert.throws(() => popupChromePath('chrome'), /绝对路径/);
  assert.throws(() => popupChromePath(file), /找不到可执行文件/);
  writeFileSync(file, '', { mode: 0o700 });
  assert.equal(popupChromePath(file), file);
});

test('Cargo 使用绝对安装目录或显式覆盖', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-popup-cargo-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const name = process.platform === 'win32' ? 'cargo.exe' : 'cargo';
  const cargoHome = join(dir, 'toolchain');
  const install = join(cargoHome, 'bin', name);
  const override = join(dir, name);
  writeFileSync(override, '', { mode: 0o700 });
  const env = { CARGO_HOME: cargoHome, PATH: dir };
  assert.throws(() => popupCargoPath(env), /找不到 cargo/);
  mkdirSync(join(cargoHome, 'bin'), { recursive: true });
  writeFileSync(install, '', { mode: 0o700 });
  assert.equal(popupCargoPath(env), install);
  assert.equal(popupCargoPath({ ...env, CARGO: override }), override);
});
