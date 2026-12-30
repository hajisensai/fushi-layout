// host.mjs / static_page.mjs 中不依赖 Chromium、flutter 与引擎的逻辑的单测（node --test，只用内置模块）。
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';
import { pathToFileURL } from 'node:url';
import { parseActiveImports } from './font_imports.mjs';

import {
  assertChapterCoverage,
  assertReaderVerdict,
  assertSafeOut,
  allPrimaryPassed,
  assertSameRender,
  beginRefresh,
  bookDirectory,
  bucket,
  buildDiag,
  buildSummary,
  classifyBaselineDiff,
  classifyDiff,
  classifyEngineError,
  errorKind,
  isEngineError,
  loadPrepared,
  nativeReplayCount,
  parseDiffResult,
  primaryOf,
  redact,
  referenceProblems,
} from './host.mjs';
import { expandProfiles } from './profiles.mjs';
import { readerTestBatch } from './host-test-batch.mjs';
import { htmlDocumentMode, toStandardsMode } from './static_page.mjs';

/** 参考端 L1：html > body > (p「文字」, img)。 */
const REF = {
  path: '',
  children: [{ path: '0' }, { path: '1', children: [{ path: '1/0', texts: [{}] }, { path: '1/1' }] }],
};

test('classifyDiff：取文档顺序第一个不一致叶子的机制作主因，祖先差异不算源头', () => {
  const mism = [
    { kind: 'box_rect', path: '' },
    { kind: 'box_rect', path: '1' },
    { kind: 'cluster_rect', path: '1/0' },
    { kind: 'box_rect', path: '1/1' },
  ];
  const features = { '': [], 1: [], '1/0': ['inline', 'book-font'], '1/1': ['image'] };
  const r = classifyDiff(mism, features, REF);
  assert.equal(r.pass, false);
  assert.equal(r.mismatches, 4);
  assert.equal(r.primary, 'book-font');
  assert.deepEqual(r.mechanisms, ['image', 'book-font', 'inline']);
  assert.deepEqual(r.kinds, { box_rect: 3, cluster_rect: 1 });
});

test('classifyDiff：结构差异归 dom-structure；没有差异即通过', () => {
  assert.equal(classifyDiff([{ kind: 'missing_child', path: '1' }], {}, REF).primary, 'dom-structure');
  const ok = classifyDiff([], {}, REF);
  assert.equal(ok.pass, true);
  assert.equal(ok.primary, null);
});

test('classifyDiff：按文档顺序选主因，同路径并列时保留原始首项', () => {
  const features = { '1/0': ['vertical', 'ruby'], '1/1': ['image'], '2': ['table'] };
  const mism = [
    { kind: 'meta' },
    { kind: 'box_rect', path: '2' },
    { kind: 'box_rect', path: '1/1' },
    { kind: 'box_rect', path: '1' },
    { kind: 'cluster_rect', path: '1/0' },
    { kind: 'cluster_offset', path: '1/0' },
  ];
  const expected = {
    pass: false,
    mismatches: 6,
    primary: 'vertical/ruby',
    mechanisms: ['dom-structure', 'vertical', 'ruby', 'image', 'table'],
    kinds: { meta: 1, box_rect: 3, cluster_rect: 1, cluster_offset: 1 },
  };
  assert.deepEqual(classifyDiff(mism, features, REF), expected);
  assert.equal(classifyDiff([...mism].reverse(), features, REF).primary, 'dom-structure');
});

test('classifyDiff：参考树外路径按输入顺序并列，纯环境差异仍计入失败', () => {
  const mism = [{ kind: 'box_rect', path: '9' }, { kind: 'box_rect', path: '3' }];
  assert.equal(classifyDiff(mism, { '9': ['image'], '3': ['table'] }, REF).primary, 'image');
  assert.deepEqual(classifyDiff([{ kind: 'meta' }], {}, REF), {
    pass: false, mismatches: 1, primary: null, mechanisms: [], kinds: { meta: 1 },
  });
});

test('默认 diff 以容差过滤后的数组判定通过，工具错误和矛盾输出不能计入对照', () => {
  const parse = (status, stdout) => parseDiffResult({ status, stdout, stderr: '' });
  const diff = [{ kind: 'box_rect', path: '1' }];
  assert.deepEqual(parse(0, ' [] '), []);
  assert.deepEqual(parse(1, JSON.stringify(diff)), diff);
  assert.throws(() => parse(1, '[]'), /退出码与差异数组不符/);
  assert.throws(() => parse(0, JSON.stringify(diff)), /退出码与差异数组不符/);
  assert.throws(() => parse(0, 'null'), /差异数组/);
  assert.throws(() => parse(0, 'invalid'), /有效 JSON/);
  assert.throws(() => parse(2, '[]'), /异常退出 2/);
  assert.throws(() => parse(null, '[]'), /异常退出/);
});

test('重新归类可以改变机制，不能用同名旧差异改变比对事实', () => {
  const source = { caseId: 'b01/ch0000/desktop-horizontal', version: 'v1', refName: 'frozen' };
  const mism = [{ kind: 'box_rect', path: '1', actual: { height: 32 } }];
  const first = classifyBaselineDiff(source, mism, {}, REF);
  assert.equal(first.primary, 'block');
  const updated = classifyBaselineDiff(source, mism, { 1: ['ruby'] }, REF, first);
  assert.equal(updated.primary, 'ruby');
  assert.equal(updated.pass, false);
  assert.equal(updated.diffHash, first.diffHash);
  for (const stale of [[], [{ ...mism[0], actual: { height: 48 } }], [{ ...mism[0], path: '0' }]]) {
    assert.throws(() => classifyBaselineDiff(source, stale, {}, REF, updated), /baseline/);
  }
  for (const change of [{ version: 'v2' }, { caseId: 'other' }, { refName: 'diag' }]) {
    assert.throws(() => classifyBaselineDiff({ ...source, ...change }, mism, {}, REF, updated), /baseline/);
  }
  for (const change of [{ pass: true }, { mismatches: 0 }, { kinds: {} }]) {
    assert.throws(() => classifyBaselineDiff(source, mism, {}, REF, { ...updated, ...change }), /baseline/);
  }
});

test('无摘要的旧记录只有完整零差异才可安全重算', () => {
  const source = { caseId: 'sample', version: 'v1', refName: 'diag' };
  const empty = classifyDiff([], {}, REF);
  assert.equal(classifyBaselineDiff(source, [], {}, REF, empty).pass, true);
  const mism = [{ kind: 'box_rect', path: '1' }];
  const old = classifyDiff(mism, {}, REF);
  assert.throws(() => classifyBaselineDiff(source, [], {}, REF, old), /baseline/);
  assert.throws(() => classifyBaselineDiff(source, mism, {}, REF, old), /baseline/);
  assert.throws(() => classifyBaselineDiff(source, [], {}, REF, { ...empty, diffHash: '' }), /baseline/);
});

test('primaryOf：按优先级取；竖排细分为 vertical/<次级机制>', () => {
  assert.equal(primaryOf(['inline', 'image']), 'image');
  assert.equal(primaryOf(['vertical', 'inline']), 'vertical/inline');
  assert.equal(primaryOf(['vertical']), 'vertical/block');
  assert.equal(primaryOf([]), null);
});

test('classifyEngineError：只看退出码与诊断变体是否跑通，不匹配报错文字', () => {
  assert.equal(classifyEngineError(101, true), 'engine-error:panic');
  assert.equal(classifyEngineError(2, true), 'engine-error:font-face');
  assert.equal(classifyEngineError(2, false), 'engine-error:other');
});

test('isEngineError：只认引擎报错，不把跑通后的差异算进去', () => {
  assert.equal(isEngineError({ primary: 'engine-error:other' }), true);
  assert.equal(isEngineError({ primary: 'engine-error:font-face' }), true);
  assert.equal(isEngineError({ primary: 'line-break' }), false);
  assert.equal(isEngineError({ pass: true }), false);
  assert.equal(isEngineError(undefined), false);
});

test('referenceProblems：字体回退、字体加载失败、外网请求都判为参考端无法判定', () => {
  assert.deepEqual(referenceProblems({ unlocked: [], fontErrors: [], blocked: [] }), []);
  assert.deepEqual(referenceProblems({ unlocked: ['Arial'], fontErrors: ['X'], blocked: ['https://a/'] }), [
    'unlocked-font',
    'font-load-error',
    'external-request',
  ]);
});

test('buildDiag：去掉引擎加载不了的 @font-face，样式表副本按组合区分；无问题返回 null', () => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-reader-diag-'));
  try {
    writeFileSync(join(dir, 'book.css'), '@font-face{font-family:R;src:url("https://x.invalid/r.woff2")} p{color:red}');
    const page = join(dir, 'ch.fl-a.html');
    writeFileSync(
      page,
      '<html><head><link rel="stylesheet" href="book.css"><style>@font-face{font-family:M;src:url("missing.ttf")}</style></head><body></body></html>',
    );
    const d = buildDiag(page, 'desktop-vertical');
    assert.ok(d);
    assert.deepEqual(d.problems, { missing: 1, remote: 1 });
    const html = readFileSync(d.file, 'utf8');
    assert.match(html, /href="book\.fl-diag\.desktop-vertical\.css"/);
    assert.doesNotMatch(html, /missing\.ttf/);
    assert.equal(readFileSync(join(dir, 'book.fl-diag.desktop-vertical.css'), 'utf8'), ' p{color:red}');
    const clean = join(dir, 'clean.html');
    writeFileSync(clean, '<html><head><style>p{}</style></head></html>');
    assert.equal(buildDiag(clean, 'x'), null);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('buildDiag：书内样式表按链接 URL 解码一次，副本保持导入基准和每个链接的查询与片段', (t) => {
  const book = mkdtempSync(join(tmpdir(), 'fl-reader-sheet-'));
  t.after(() => rmSync(book, { recursive: true, force: true }));
  const chapter = join(book, 'Text');
  const styles = join(book, 'Book Styles');
  const literal = join(book, 'Book%20Styles');
  for (const dir of [chapter, styles, literal]) mkdirSync(dir);
  const bad = '@font-face{font-family:M;src:url(absent.ttf)}';
  const css = '@import "nested/base.css";@font-face{font-family:A;src:url("local%20face.ttf")}';
  writeFileSync(join(styles, 'local face.ttf'), Buffer.from([0, 1, 0, 0]));
  writeFileSync(join(styles, 'face.css'), css + bad);
  writeFileSync(join(literal, 'face.css'), 'p{color:red}' + bad);
  const page = join(chapter, 'ch.html');
  const links = [
    '<link rel="stylesheet" href="../Book%20Styles/face.css">',
    '<link rel="stylesheet" href="../Book%20Styles/face.css?v=1#first">',
    '<link rel="stylesheet" href="../Book%2520Styles/face.css#second">',
  ].join('');
  writeFileSync(page, links);
  const result = buildDiag(page, 'desktop-horizontal', book);
  assert.ok(result);
  const copy = 'face.fl-diag.desktop-horizontal.css';
  assert.equal(readFileSync(result.file, 'utf8'), links.replaceAll('face.css', copy));
  assert.equal(readFileSync(join(styles, copy), 'utf8'), css);
  assert.equal(readFileSync(join(literal, copy), 'utf8'), 'p{color:red}');
  assert.equal(readFileSync(join(styles, 'face.css'), 'utf8'), css + bad);
  const activeImports = new Map([[join(styles, 'face.css'), new Set()]]);
  assert.equal(buildDiag(page, 'phone-horizontal', { activeImports }), null);
  const selected = buildDiag(page, 'phone-horizontal', { bookRoot: book, activeImports });
  assert.deepEqual(selected?.problems, { missing: 1 });
  assert.equal(existsSync(join(literal, 'face.fl-diag.phone-horizontal.css')), false);
});

test('buildDiag：带编码的越界、不可解码和远程样式表不写副本', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'fl-reader-invalid-sheet-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const book = join(root, 'book');
  mkdirSync(book);
  writeFileSync(join(root, 'outside.css'), '@font-face{font-family:M;src:url(absent.ttf)}');
  const page = join(book, 'ch.html');
  mkdirSync(join(book, 'not-a-file.css'));
  const hrefs = [
    '%2e%2e/outside.css?x', '%FF.css', 'https://example.invalid/face.css', '//example.invalid/face.css', 'not-a-file.css',
  ];
  writeFileSync(page, hrefs.map((href) => `<link rel="stylesheet" href="${href}">`).join(''));
  assert.equal(buildDiag(page, 'desktop-horizontal', book), null);
  assert.equal(existsSync(join(root, 'outside.fl-diag.desktop-horizontal.css')), false);
});

test('redact 与 bucket：去掉路径 / URL，计数只给量级', () => {
  const s = redact('读不到 C:\\books\\a.html，又见 /home/u/书.epub 与 file:///tmp/x.html 和 https://fushi.local/f.woff2');
  assert.doesNotMatch(s, /books|home|tmp|fushi\.local|a\.html|书/);
  assert.deepEqual([0, 7, 42, 512, 48155].map(bucket), ['0', '1-9', '10-99', '100-999', '1000+']);
});

test('批次覆盖按输入书目逐本核对，不能缺书、替换或重复', () => {
  const job = { samples: 2, books: [{ id: 'b01' }, { id: 'b02' }] };
  const first = { id: 'b01', chapterCount: 1, chapters: [{ index: 0 }] };
  const second = { ...first, id: 'b02' };
  const manifest = { samples: 2, books: [second, first] };
  assert.doesNotThrow(() => assertChapterCoverage(job, manifest));
  for (const books of [[first], [first, first], [first, { ...second, id: 'b03' }]]) {
    assert.throws(() => assertChapterCoverage(job, { ...manifest, books }), /批次书目/);
  }
  assert.throws(() => assertChapterCoverage({ ...job, books: [first, first] }, manifest), /批次书目/);
  assert.throws(() => assertChapterCoverage({ ...job, books: [] }, { ...manifest, books: [] }), /批次书目/);
  assert.throws(() => assertChapterCoverage(job, { ...manifest, samples: 1 }), /抽样数量/);
});

test('章节按书脊下标确定性抽样，重复路径合法，重复下标或漏抽无效', () => {
  const job = { samples: 2, books: [{ id: 'b01' }] };
  /** @param {number} chapterCount @param {(number|string)[]} indices @returns {void} */
  function check(chapterCount, indices) {
    const chapters = indices.map((index) => ({ index, path: 'same.xhtml' }));
    assertChapterCoverage(job, { samples: 2, books: [{ id: 'b01', chapterCount, chapters }] });
  }
  assert.doesNotThrow(() => check(2, [0, 1]));
  assert.doesNotThrow(() => check(11, [2, 8]));
  assert.throws(() => check(0, []), /章节抽样/);
  for (const indices of [[], [2], [2, 8, 9], [2, 2], [0, 1], [8, 2], [2, 11], [2, '8']]) {
    assert.throws(() => check(11, indices), /章节抽样/);
  }
});

test('buildSummary：匿名章节编号、计数分桶、参考端无法判定不计入通过率、主对照无保真字段', () => {
  const manifest = {
    codehibiki: { commit: 'abc', dirty: false },
    chromium: 'chromium/1',
    samples: 2,
    profiles: [
      { id: 'd-h', group: 'primary' },
      { id: 'd-p', group: 'paged-reference' },
    ],
    books: [
      {
        id: 'b01',
        language: 'ja-JP',
        chapterCount: 123,
        embeddedFontFamilies: 5,
        chapters: [
          { index: 17, sourceMode: 'quirks', served: { 'd-h': { writingMode: 'h' }, 'd-p': { writingMode: 'v' } } },
          { index: 40, sourceMode: 'no-quirks', served: { 'd-h': { writingMode: 'h' }, 'd-p': { writingMode: 'v' } } },
        ],
      },
    ],
  };
  const strict = { pass: false, primary: 'image', mechanisms: ['image'], mismatches: 48155, kinds: { cluster_rect: 48000 } };
  /** @type {Record<string, any>} */
  const data = {
    'b01/17/d-h': { info: { ok: true, reference: 'ok', referenceProblems: [] }, base: { strict } },
    'b01/17/d-p': { info: { ok: true, reference: 'ok', referenceProblems: [] }, base: { strict, fidelityMismatches: 0, fidelityKinds: {} } },
    'b01/40/d-h': { info: { ok: true, reference: 'undetermined', referenceProblems: ['unlocked-font'] }, base: {} },
    'b01/40/d-p': { info: { ok: false, error: '打不开 /home/u/b.html' }, base: {} },
  };
  const s = buildSummary(manifest, (b, c, p) => data[`${b}/${c}/${p}`]);
  const text = JSON.stringify(s);
  assert.doesNotMatch(text, /48155|48000|chapterCount|"17"|:17|home/);
  assert.deepEqual(
    s.rows.map((/** @type {any} */ r) => r.chapter),
    ['c1', 'c1', 'c2', 'c2'],
  );
  assert.equal(s.rows[0].strict.mismatches, '1000+');
  assert.equal(s.rows[0].fidelity, null);
  assert.equal(s.rows[1].fidelity.ok, true);
  assert.equal(s.books[0].embeddedFontFamilies, '4+');
  assert.equal(s.byProfile['d-h'].referenceUndetermined, 1);
  assert.equal(s.byProfile['d-h'].fidelityOk, null);
  assert.equal(s.byProfile['d-p'].fidelityOk, 1);
  assert.equal(s.byGroup.primary.judged, 1);
  assert.deepEqual(s.byGroup.primary.primaryChapters, { image: 1 });
});

test('主组与分页组不得错置，不能折叠重复 ID，也不能缺分组', () => {
  const full = expandProfiles([]);
  const served = Object.fromEntries(full.map(({ id }) => [id, {}]));
  const books = [{ id: 'b01', chapters: [{ index: 0, served }] }];
  for (const profiles of [
    full.map((p) => p.id === 'phone-dark' ? { ...p, group: 'paged-reference' } : p),
    full.map((p) => p.id === 'phone-paged' ? { ...p, group: 'primary' } : p),
    full.map((p) => p.id === 'desktop-dark' ? { id: p.id } : p),
    full.map((p) => p.id === 'phone-dark' ? { ...p, id: [p.id] } : p),
    [...full, full[0]], [],
  ]) {
    assert.throws(() => buildSummary({ profiles, books }, () => assert.fail('不应加载结果')), /组合重复或分组无效/);
  }
});

test('六个主组合逐章验收，分页组独立，合法子集仍可诊断', () => {
  const full = expandProfiles([]);
  const served = Object.fromEntries(full.map(({ id }) => [id, {}]));
  const books = [{ id: 'b01', chapters: [{ index: 1, served }, { index: 3, served }] }];
  const primary = full.filter((p) => p.group === 'primary');
  const paged = full.filter((p) => p.group === 'paged-reference');
  for (const profiles of [full, primary, paged, primary.slice(1), [primary[0], paged[0]]]) {
    const result = buildSummary({ profiles, books }, (_, __, id) => ({
      info: { ok: true, reference: 'ok' }, base: { strict: { pass: !id.endsWith('-paged') } },
    }));
    assert.equal(result.rows.length, profiles.length * 2);
    const count = profiles.filter((p) => p.group === 'primary').length;
    assert.equal(result.byGroup.primary?.strictPass ?? 0, count * 2);
    assert.equal(allPrimaryPassed(result), count === 6);
  }
});

test('额外的诊断组合不能扩大主组分母', () => {
  const profiles = [...expandProfiles([]), { id: 'extra', group: 'primary' }];
  const served = Object.fromEntries(profiles.map(({ id }) => [id, {}]));
  const books = [{ id: 'b01', chapters: [{ index: 0, served }] }];
  const result = buildSummary({ profiles, books }, () => ({
    info: { ok: true, reference: 'ok' }, base: { strict: { pass: true } },
  }));
  assert.equal(result.byGroup.primary.strictPass, 7);
  assert.equal(allPrimaryPassed(result), false);
});

test('assertSafeOut：仓库外与 conformance/out/ 之下放行；仓库里其余位置（含语料目录）拒绝', () => {
  const repo = resolve(import.meta.dirname, '..', '..', '..');
  assert.doesNotThrow(() => assertSafeOut(join(tmpdir(), 'fl-reader-out'), repo));
  assert.doesNotThrow(() => assertSafeOut(join(repo, 'conformance', 'out', 'reader'), repo));
  assert.throws(() => assertSafeOut(join(repo, 'conformance', 'corpus', 'x'), repo), /conformance\/out/);
  assert.throws(() => assertSafeOut(join(repo, 'crates', 'x'), repo), /gitignore/);
  assert.throws(() => assertSafeOut(repo, repo), /gitignore/);
  assert.throws(() => assertSafeOut(join(repo, 'conformance', 'out'), repo), /gitignore/);
  // 仓库里名字以 .. 开头的目录不是仓库外
  assert.throws(() => assertSafeOut(join(repo, '..tmp', 'x'), repo), /gitignore/);
  assert.doesNotThrow(() => assertSafeOut(join(repo, '..', 'sibling'), repo));
});

test('htmlDocumentMode：按 HTML 规范的 doctype 判定表', () => {
  assert.equal(htmlDocumentMode('<?xml version="1.0"?>\n<html></html>'), 'quirks');
  assert.equal(htmlDocumentMode('<!DOCTYPE html><html></html>'), 'no-quirks');
  assert.equal(htmlDocumentMode('\u00a0<!DOCTYPE html><html></html>'), 'quirks');
  assert.equal(
    htmlDocumentMode(
      '<?xml version="1.0"?>\n<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.0 Transitional//EN" "http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd">',
    ),
    'limited-quirks',
  );
  assert.equal(
    htmlDocumentMode('<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.1//EN" "http://www.w3.org/TR/xhtml11/DTD/xhtml11.dtd">'),
    'no-quirks',
  );
  assert.equal(htmlDocumentMode('<!DOCTYPE HTML PUBLIC "-//W3C//DTD HTML 4.01 Transitional//EN">'), 'quirks');
  assert.equal(
    htmlDocumentMode('<!DOCTYPE HTML PUBLIC "-//W3C//DTD HTML 4.01 Transitional//EN" "http://www.w3.org/TR/html4/loose.dtd">'),
    'limited-quirks',
  );
  assert.equal(htmlDocumentMode('<!-- c --><!DOCTYPE svg><svg/>'), 'quirks');
  assert.equal(
    htmlDocumentMode('<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.1//EN" "http://www.ibm.com/data/dtd/v11/ibmxhtml1-transitional.dtd">'),
    'quirks',
  );
});

test('toStandardsMode：去 XML 声明、原 doctype 统一换成 <!DOCTYPE html>', () => {
  assert.equal(toStandardsMode('\uFEFF<?xml version="1.0"?>\n<html><body/></html>'), '<!DOCTYPE html>\n<html><body/></html>');
  assert.equal(
    toStandardsMode('<?xml version="1.0"?>\n<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.0 Transitional//EN" "x.dtd">\n<html></html>'),
    '<!DOCTYPE html>\n<html></html>',
  );
  assert.equal(htmlDocumentMode(toStandardsMode('<html></html>')), 'no-quirks');
});

test('渲染成功必须是布尔值，参考可判定不能同时列出字体或页面问题', () => {
  const good = classifyDiff([], {}, REF);
  const info = { ok: true, reference: 'ok', referenceProblems: [] };
  const problems = referenceProblems({ unlocked: [], fontErrors: ['missing'], blocked: [] });
  assert.doesNotThrow(() => assertReaderVerdict(info, good));
  assert.doesNotThrow(() => assertReaderVerdict({ ok: false }, undefined));
  assert.doesNotThrow(() => assertReaderVerdict(
    { ok: true, reference: 'undetermined', referenceProblems: problems }, undefined));
  for (const invalid of [
    { ...info, ok: 'false' }, { ...info, ok: 1 }, { ...info, referenceProblems: problems },
    { ...info, referenceProblems: ['page-error'] }, { ...info, referenceProblems: '' },
    { ...info, restored: false }, { ...info, jsErrors: 1 },
  ]) {
    assert.throws(() => assertReaderVerdict(invalid, good), /参考渲染判定无效/);
  }
});

test('落盘的严格结果只接受布尔判定，成功必须有零差异证据', () => {
  const info = { ok: true, reference: 'ok' };
  const good = classifyDiff([], {}, REF);
  assert.doesNotThrow(() => assertReaderVerdict(info, good));
  assert.doesNotThrow(() => assertReaderVerdict(info, classifyDiff([{ kind: 'meta' }], {}, REF)));
  assert.doesNotThrow(() => assertReaderVerdict(info, { pass: false, primary: 'engine-error:panic' }));
  for (const invalid of [
    { ...good, pass: 'false' }, { ...good, pass: 1 }, { ...good, pass: null },
    { ...good, mismatches: 1 }, { ...good, mismatches: '0' }, { pass: true },
    { ...good, primary: 'engine-error:panic' }, { ...good, primary: 'image' },
    { ...good, mechanisms: ['ruby'] }, { ...good, kinds: { box_rect: 1 } },
  ]) {
    assert.throws(() => assertReaderVerdict(info, invalid), /严格比对判定无效/);
  }
});

test('errorKind：只给错误类别，不带路径或文件名', () => {
  const enoent = Object.assign(new Error("ENOENT: no such file, open 'C:\\Users\\me\\My Books\\Some Title Vol 1\\OEBPS\\c1.xhtml'"), { code: 'ENOENT' });
  assert.equal(errorKind(enoent), 'ENOENT');
  assert.equal(errorKind(new Error('Runtime.evaluate timed out after 30000ms')), 'timeout');
  assert.equal(errorKind(new TypeError('/home/u/My Books/Title X.epub 无法读取')), 'TypeError');
  assert.equal(errorKind('\\\\server\\share\\Book Name.epub 失败'), 'error');
});

test('doctype 边缘写法：内部子集判 quirks 且能整体剥掉；PUBLIC 后缺空白标识符照样生效', () => {
  const subset = '<?xml version="1.0"?>\n<!DOCTYPE html [<!ENTITY nbsp "&#160;">]>\n<html><body>x</body></html>';
  assert.equal(htmlDocumentMode(subset), 'quirks');
  assert.equal(toStandardsMode(subset), '<!DOCTYPE html>\n<html><body>x</body></html>');
  assert.equal(
    htmlDocumentMode('<!DOCTYPE html PUBLIC"-//W3C//DTD XHTML 1.0 Transitional//EN" "http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd"><html></html>'),
    'limited-quirks',
  );
});

test('汇总不携带错误原文、语言字段中的自由文本、实际滚动坐标和精确计数', () => {
  const manifest = {
    profiles: [{ id: 'desktop-paged', group: 'paged-reference' }],
    books: [{
      id: 'b01', language: 'private-title', originalWritingMode: 'private',
      chapters: [{ index: 7, served: { 'desktop-paged': {} } }],
    }],
  };
  const info = {
    ok: false, error: 'private-title private-book.xhtml',
    freezeNotes: ['scrolled:0,4756', 'cssom-rewritten'], jsErrors: 4756, diagProblems: { missing: 4756 },
  };
  const s = buildSummary(manifest, () => ({ info, base: {} }));
  assert.doesNotMatch(JSON.stringify(s), /private|4756/);
  assert.deepEqual(s.rows[0].freezeNotes, ['scrolled', 'cssom-rewritten']);
  assert.equal(s.rows[0].diagProblems.missing, '1000+');
});

test('缺组合、未判定、诊断变体或单个视口通过都不算整章通过', () => {
  const profiles = expandProfiles([]).filter((p) => p.group === 'primary');
  const served = Object.fromEntries(profiles.map(({ id }) => [id, {}]));
  const manifest = { profiles, books: [{ id: 'b01', chapters: [{ index: 0, served }] }] };
  const ok = { info: { ok: true, reference: 'ok' }, base: { strict: { pass: true } } };
  const result = (bad) => buildSummary(manifest, (_, __, p) => p === 'desktop-vertical' ? bad : ok);
  assert.equal(allPrimaryPassed(result(ok)), true);
  for (const row of [
    { info: { ok: true, reference: 'undetermined' }, base: {} },
    { info: { ok: false }, base: {} },
    { info: ok.info, base: { strict: { pass: false, primary: 'engine-error:font-face' }, diag: { pass: true } } },
  ]) {
    const s = result(row);
    assert.equal(s.byGroup.primary.chaptersPassingAllProfiles, 0);
    assert.equal(s.byGroup.primary.strictPass, 5);
    assert.equal(allPrimaryPassed(s), false);
  }
  delete served['desktop-vertical'];
  assert.throws(() => result(ok), /缺少已选组合/);
  manifest.profiles = profiles.slice(0, 1);
  assert.equal(allPrimaryPassed(result(ok)), false);
});

test('summary 和 verify 核对渲染与基线的书、章节和组合，同版本的整对错放也要拒绝', (t) => {
  const out = mkdtempSync(resolve(tmpdir(), 'fl-reader-bind-'));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const run = 'run-abc123';
  const { profiles, source } = readerTestBatch(out, run, 17);
  const root = join(out, run, 'cases', 'b01', 'ch0017');
  const target = 'desktop-horizontal';
  const expected = 'b01/ch0017/' + target;
  /** @param {string} id @param {string} renderId @param {string} baseId @param {string} version */
  function writePair(id, renderId, baseId, version) {
    const dir = join(root, id);
    mkdirSync(dir, { recursive: true });
    const info = { caseId: renderId, version, ok: true, reference: 'ok', ...source(id) };
    const base = { caseId: baseId, version, strict: { pass: true, mismatches: 0 } };
    writeFileSync(join(dir, 'render.json'), JSON.stringify(info));
    writeFileSync(join(dir, 'baseline.json'), JSON.stringify(base));
  }
  for (const { id } of profiles) writePair(id, 'b01/ch0017/' + id, 'b01/ch0017/' + id, id);
  /** @param {string} command @param {number} status */
  function check(command, status) {
    const cli = join(import.meta.dirname, 'host.mjs');
    const result = spawnSync(process.execPath, [cli, command, '--out', out], {
      encoding: 'utf8', windowsHide: true, timeout: 15000,
    });
    assert.ifError(result.error);
    assert.equal(result.status, status, result.stderr);
    if (status === 2) assert.match(result.stderr, /当前用例不符/);
  }
  check('verify', 0);
  const other = 'b01/ch0017/desktop-vertical';
  for (const file of ['render.json', 'baseline.json']) {
    copyFileSync(join(root, 'desktop-vertical', file), join(root, target, file));
  }
  check('verify', 2);
  check('summary', 2);
  const wrongChapter = 'b01/ch0018/' + target;
  const wrongBook = 'b02/ch0017/' + target;
  for (const [renderId, baseId] of [
    [other, expected], [expected, other], [wrongChapter, wrongChapter], [wrongBook, wrongBook],
  ]) {
    writePair(target, renderId, baseId, target);
    check('verify', 2);
  }
});

test('旧输出不得冒充新渲染的结果', () => {
  assert.throws(() => assertSameRender({ version: 'new' }, { version: 'old' }), /baseline/);
  assert.throws(() => assertSameRender({}, {}), /baseline/);
  assert.doesNotThrow(() => assertSameRender({ version: 'new' }, { version: 'new' }));
});

test('旧书签交互与进程内复核各自计数，不接受真假混填或漏测', () => {
  const records = Array.from({ length: 8 }, (_, n) => ({ caseId: String(n) }));
  const native = records.map(r => ({ ...r, native: true }));
  assert.equal(nativeReplayCount(records), 0);
  assert.equal(nativeReplayCount(records.map(r => ({ ...r, native: false }))), 0);
  assert.equal(nativeReplayCount(native), 8);
  for (const bad of [native.slice(1), [...native.slice(1), records[0]],
    [...native.slice(1), { native: 'true' }], undefined]) {
    assert.throws(() => nativeReplayCount(bad), /复核不完整/);
  }
});

test('只将外部样式表的诊断副本写入当前解包目录', () => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-reader-boundary-'));
  try {
    const sub = join(dir, 'book');
    mkdirSync(sub);
    writeFileSync(join(dir, 'unrelated.css'), '@font-face{font-family:X;src:url(missing.ttf)}');
    const page = join(sub, 'ch.html');
    writeFileSync(page, '<link rel="stylesheet" href="../unrelated.css">');
    assert.equal(buildDiag(page, 'phone-horizontal'), null);
    assert.equal(existsSync(join(dir, 'unrelated.fl-diag.phone-horizontal.css')), false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('引擎的图片权限仅授予当前批次的单本书目录', () => {
  const out = mkdtempSync(join(tmpdir(), 'fl-reader-books-'));
  try {
    const books = join(out, 'run-abc123', 'books');
    const book = join(books, 'b01');
    mkdirSync(book, { recursive: true });
    assert.equal(bookDirectory(out, 'run-abc123', 'b01'), realpathSync(book));
    assert.throws(() => bookDirectory(out, 'run-abc123', '..'));
    assert.throws(() => bookDirectory(out, 'run-abc123', 'b01/../b01'));
    assert.throws(() => bookDirectory(out, '../run-abc123', 'b01'));
    symlinkSync(book, join(books, 'b02'), 'junction');
    assert.throws(() => bookDirectory(out, 'run-abc123', 'b02'));
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
});

test('buildDiag：嵌套导入按所在目录查字体，循环和重复边不重复计数，保留有效后备与媒体条件', (t) => {
  const book = mkdtempSync(join(tmpdir(), 'fl-reader-import-'));
  t.after(() => rmSync(book, { recursive: true, force: true }));
  const sub = join(book, 'sub dir');
  mkdirSync(sub);
  const page = join(book, 'page.html');
  const root = join(book, 'root.css');
  const middle = join(sub, 'middle.css');
  const leaf = join(sub, 'leaf.css');
  const bad = '@font-face{font-family:Missing;src:url(absent.ttf)}';
  const good = '@font-face{font-family:Book;src:url(absent.ttf),url(local.woff2)}';
  writeFileSync(join(sub, 'local.woff2'), 'wOF2xxxx');
  writeFileSync(page, '<link rel="stylesheet" href="root.css">');
  writeFileSync(root, '/* @import "ignored.css"; */@import "sub%20dir/middle.css";@import "sub%20dir/middle.css";');
  writeFileSync(middle, '@import "../root.css";@import url(leaf.css?v=1#frag) screen and (min-width: 800px);');
  writeFileSync(leaf, bad + good);
  writeFileSync(join(book, 'ignored.css'), bad);
  const phone = new Map([[root, new Set([middle])], [middle, new Set([root])]]);
  const desktop = new Map([[root, new Set([middle])], [middle, new Set([root, leaf])]]);
  assert.equal(buildDiag(page, 'phone-horizontal', book, phone), null);
  assert.equal(buildDiag(page, 'phone-horizontal', undefined, phone), null);
  assert.equal(buildDiag(page, 'phone-horizontal', { activeImports: phone }), null);
  const active = buildDiag(page, 'desktop-vertical', { activeImports: desktop });
  assert.deepEqual(active?.problems, { missing: 1 });
  const d = buildDiag(page, 'desktop-horizontal', book, desktop);
  assert.ok(d);
  assert.deepEqual(d.problems, { missing: 1 });
  /** @param {string} file @returns {string} */
  const copy = (file) => readFileSync(file.replace(/\.css$/, '.fl-diag.desktop-horizontal.css'), 'utf8');
  assert.equal(copy(leaf), good);
  assert.equal(readFileSync(leaf, 'utf8'), bad + good);
  assert.equal(copy(root).match(/middle\.fl-diag\.desktop-horizontal\.css/g)?.length, 2);
  assert.match(copy(root), /^\/\* @import "ignored\.css"; \*\//);
  assert.match(copy(middle), /root\.fl-diag\.desktop-horizontal\.css/);
  assert.match(copy(middle), /leaf\.fl-diag\.desktop-horizontal\.css\?v=1#frag.* screen and \(min-width: 800px\);/);
});

test('buildDiag：共享样式表只按当前入口启用的导入生成诊断', (t) => {
  const book = mkdtempSync(join(tmpdir(), 'fl-reader-import-active-'));
  t.after(() => rmSync(book, { recursive: true, force: true }));
  const page = join(book, 'page.html');
  const shared = join(book, 'shared.css');
  const parent = join(book, 'parent.css');
  const enabled = '<style>@import "shared%2Ecss" supports(display: grid);</style>';
  const disabled = '<style>@import "shared.css" print;</style>';
  const link = '<link rel="stylesheet" href="parent.css">';
  writeFileSync(page, enabled + disabled + link);
  writeFileSync(shared, '@font-face{font-family:M;src:url(absent.ttf)}');
  writeFileSync(parent, '@import "shared.css" print;');
  const cssom = JSON.stringify([['inline:0', [pathToFileURL(shared).href.replace('shared.css', 'shared%2Ecss')]]]);
  const diag = buildDiag(page, 'desktop-horizontal', book, parseActiveImports(cssom));
  assert.deepEqual(diag?.problems, { missing: 1 });
  assert.equal(readFileSync(diag.file, 'utf8'), enabled.replace('shared%2Ecss', 'shared.fl-diag.desktop-horizontal.css') + disabled + link);
  assert.equal(existsSync(join(book, 'parent.fl-diag.desktop-horizontal.css')), false);
});

test('buildDiag：只跟随书内导入，保留无问题的导入和普通声明中的同名文本', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-reader-import-boundary-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const book = join(dir, 'book');
  mkdirSync(book);
  const bad = '@font-face{font-family:M;src:url(absent.ttf)}';
  writeFileSync(join(dir, 'outside.css'), bad);
  writeFileSync(join(book, 'good.css'), 'p{color:red}');
  writeFileSync(join(book, 'bad.css'), bad);
  const page = join(book, 'page.html');
  const imports = '@import "%2e%2e/outside.css";@import "https://example.invalid/a.css";@import "good.css";';
  const tail = 'p::before{content:\'@import "bad.css";\'}';
  writeFileSync(page, '<style>' + imports + tail + '</style>');
  assert.equal(buildDiag(page, 'desktop-horizontal', book), null);
  writeFileSync(page, '<style>' + imports + '@import "bad.css";' + tail + '</style>');
  const d = buildDiag(page, 'desktop-horizontal', book);
  assert.ok(d);
  assert.deepEqual(d.problems, { missing: 1 });
  const output = readFileSync(d.file, 'utf8');
  assert.ok(output.includes(imports) && output.includes(tail));
  assert.match(output, /bad\.fl-diag\.desktop-horizontal\.css/);
  assert.equal(existsSync(join(dir, 'outside.fl-diag.desktop-horizontal.css')), false);
  assert.equal(existsSync(join(book, 'good.fl-diag.desktop-horizontal.css')), false);
});

test('buildDiag：导入深度上限处仍处理当前字体，越过上限的导入原样保留', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-reader-import-depth-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const page = join(dir, 'page.html');
  writeFileSync(page, '<style>@import "1.css";</style>');
  const bad = '@font-face{font-family:M;src:url(absent.ttf)}';
  for (let i = 1; i <= 17; i++) {
    writeFileSync(join(dir, `${i}.css`), `@import "${i + 1}.css";${i >= 16 ? bad : ''}`);
  }
  const d = buildDiag(page, 'desktop-horizontal', dir);
  assert.deepEqual(d?.problems, { missing: 1 });
  assert.equal(readFileSync(join(dir, '16.fl-diag.desktop-horizontal.css'), 'utf8'), '@import "17.css";');
  assert.equal(existsSync(join(dir, '17.fl-diag.desktop-horizontal.css')), false);
});

test('重录在用例之间中断后，局部补跑只能解除所选用例，重跑对照也不能跳过未完成的渲染', (t) => {
  const out = mkdtempSync(join(tmpdir(), 'fl-reader-refresh-'));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const run = 'run-sample';
  const root = join(out, run);
  readerTestBatch(out, run);
  const read = () => loadPrepared(out);
  assert.doesNotThrow(read);
  beginRefresh(root, 'render', ['first', 'second']);
  assert.throws(read, /请重新执行 render/);
  assert.throws(() => loadPrepared(out, 'baseline'), /请重新执行 render/);
  assert.doesNotThrow(() => loadPrepared(out, 'render'));
  beginRefresh(root, 'render', ['first'], true)();
  beginRefresh(root, 'render', ['unrelated'], true)();
  assert.throws(read, /请重新执行 render/);
  beginRefresh(root, 'render', ['second'], true)();
  assert.doesNotThrow(read);

  beginRefresh(root, 'baseline');
  assert.throws(read, /请重新执行 baseline/);
  beginRefresh(root, 'render', ['first', 'second'])();
  assert.throws(read, /请重新执行 baseline/);
  assert.doesNotThrow(() => loadPrepared(out, 'baseline'));
  beginRefresh(root, 'baseline')();
  assert.doesNotThrow(read);
});
