import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { pathToFileURL } from 'node:url';
import { buildDump } from '../../reference/common.mjs';
import { assertSameRender, chapterSources, classifyBaselineDiff } from './host.mjs';
import { assertDump, checkReferences, comparisonProof, referenceProof, writeBatchJson } from './batch.mjs';
import { expandProfiles, variantId } from './profiles.mjs';
import { readerTestBatch } from './host-test-batch.mjs';

/** @param {import('./profiles.mjs').Profile} p @param {string} engine @param {number} [x] */
function sampleDump(p, engine, x = 0) {
  return buildDump({ engine, caseId: 'b01/ch0000/' + p.id, variant: variantId(p),
    vw: p.width, vh: p.height, dpr: p.dpr },
  { path: '', tag: 'html', rect: { x, y: 0, width: 32, height: 12 } });
}

test('转储必须分别来自本批浏览器和原生引擎，核对编号、视口、DPR 及版本', () => {
  const p = expandProfiles(['phone-horizontal'])[0];
  const ref = sampleDump(p, 'chromium/159');
  const engine = sampleDump(p, 'fushi-layout/0.1.0');
  const check = (dump, name) => assertDump(Buffer.from(JSON.stringify(dump)), ref.meta.case_id, p, name);
  assert.doesNotThrow(() => check(engine, null));
  assert.doesNotThrow(() => check(ref, ref.meta.engine));
  assert.throws(() => check(engine, ref.meta.engine), /转储来源/);
  assert.throws(() => check(ref, null), /转储来源/);
  assert.throws(() => check(ref, 'chromium/158'), /转储来源/);
  assert.throws(() => check({ ...ref, schema: 'fl-tree/1' }, ref.meta.engine), /转储来源/);
  for (const change of [{ case_id: 'b02/ch0000/phone-horizontal' }, { variant: variantId(p) + '-step1' },
    { viewport: { width: p.width + 1, height: p.height } }, { viewport: { width: p.width, height: p.height - 1 } },
    { device_pixel_ratio: p.dpr + 0.125 }]) {
    for (const [dump, name] of [[ref, ref.meta.engine], [engine, null]]) {
      assert.throws(() => check({ ...dump, meta: { ...dump.meta, ...change } }, name), /转储来源/);
    }
  }
});

test('同编号的分页活页、定格页与字体诊断页不能串用，嵌套诊断样式也绑定本轮', t => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-reader-proof-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const run = 'run-matrix';
  const { manifest } = readerTestBatch(dir, run);
  const pid = 'desktop-paged';
  manifest.profiles = expandProfiles([pid]);
  const [p] = manifest.profiles;
  const chapter = manifest.books[0].chapters[0];
  const { file } = chapter.served['desktop-horizontal'];
  chapter.served = { [pid]: { file } };
  const pageFile = file.replace(/\.html$/, '.frozen.html');
  const diagFile = file.replace(/\.html$/, '.diag.html');
  const sheet = file.replace(/\.html$/, '.diag.css');
  writeFileSync(pageFile, 'original');
  writeFileSync(diagFile, 'diagnostic');
  writeFileSync(sheet, 'p { color: red }');
  const sources = chapterSources(manifest, dir);
  const diagSource = sources.start('b01', diagFile);
  diagSource.addStyle(pathToFileURL(sheet).href);
  const info = { caseId: 'b01/ch0000/' + pid, version: 'render-1', ok: true, pageFile, diagFile,
    ...sources.start('b01', file).finish(pid), diagSource: diagSource.finish(pid) };
  for (const [i, name] of ['live', 'frozen', 'diag'].entries()) {
    writeBatchJson(join(dir, name + '.json'), sampleDump(p, manifest.chromium, i));
  }
  writeBatchJson(join(dir, 'features.json'), { 1: ['block'] });
  writeBatchJson(join(dir, 'diag.features.json'), { 1: ['ruby'] });
  const original = referenceProof(dir, p, info, manifest.chromium);
  assert.throws(() => checkReferences(dir, p, info, { ...manifest, chromium: null }), /参考端版本/);
  const bound = { ...info, referenceProof: original };
  manifest.referenceProof = 1;
  const check = () => checkReferences(dir, p, bound, manifest, true);
  assert.equal(check(), original);
  assert.throws(() => checkReferences(dir, p, info, manifest), /参考转储/);
  assert.throws(() => checkReferences(dir, p, { ...bound, version: 'replayed' }, manifest), /参考转储/);
  for (const name of ['live', 'diag', 'features', 'diag.features']) {
    const path = join(dir, name + '.json');
    const bytes = readFileSync(path);
    writeFileSync(path, readFileSync(join(dir, 'frozen.json')));
    assert.throws(check, /参考转储/);
    writeFileSync(path, bytes);
  }
  const checkSource = () => chapterSources(manifest, dir).check(bound, 'b01', file, pid);
  assert.doesNotThrow(checkSource);
  writeFileSync(sheet, 'p { color: green }');
  assert.throws(checkSource, /章节来源/);
});

test('六组逐端可复核，丢失摘要、对调引擎和浏览器结果或替换差异时阻断汇总和验收', t => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-reader-paired-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const run = 'run-matrix';
  const { profiles, source, manifest } = readerTestBatch(dir, run);
  const comparison = { id: 'current', glyphMetrics: 'exact', dumpProof: 1 };
  writeBatchJson(join(dir, 'manifest.json'), { ...manifest, comparison, referenceProof: 1 });
  const cases = join(dir, run, 'cases', 'b01', 'ch0000');
  for (const p of profiles) {
    const folder = join(cases, p.id);
    mkdirSync(folder, { recursive: true });
    const owner = { caseId: 'b01/ch0000/' + p.id, version: 'render-' + p.id };
    const info = { ...owner, ...source(p.id), ok: true, reference: 'ok',
      pageFile: manifest.books[0].chapters[0].served[p.id].file };
    const reference = sampleDump(p, manifest.chromium);
    writeBatchJson(join(folder, 'frozen.json'), reference);
    writeBatchJson(join(folder, 'features.json'), {});
    writeBatchJson(join(folder, 'engine.frozen.json'), sampleDump(p, 'fushi-layout/0.1.0'));
    writeBatchJson(join(folder, 'engine.frozen.diff.json'), []);
    const hash = referenceProof(folder, p, info, manifest.chromium);
    const strict = classifyBaselineDiff({ ...owner, refName: 'frozen' }, [], {}, reference.root);
    const base = { ...owner, strict, comparison };
    writeBatchJson(join(folder, 'render.json'), { ...info, referenceProof: hash });
    writeBatchJson(join(folder, 'baseline.json'), { ...base, dumpProof: comparisonProof(folder, p, info, base, hash) });
  }
  const check = (command, expected) => {
    const result = spawnSync(process.execPath, [join(import.meta.dirname, 'host.mjs'), command, '--out', dir],
      { encoding: 'utf8', windowsHide: true, timeout: 15000 });
    assert.ifError(result.error);
    assert.equal(result.status, expected, result.stderr);
  };
  check('verify', 0);
  check('classify', 0);
  const first = join(cases, profiles[0].id);
  for (const name of ['frozen', 'engine.frozen', 'engine.frozen.diff', 'render', 'baseline']) {
    const path = join(first, name + '.json');
    const bytes = readFileSync(path);
    const data = JSON.parse(bytes);
    if (name === 'render') delete data.referenceProof;
    else if (name === 'baseline') delete data.dumpProof;
    else if (name === 'engine.frozen.diff') data.push({ kind: 'box_rect' });
    else if (name === 'engine.frozen') data.root.rect.x++;
    else data.meta.engine = 'fushi-layout/0.1.0';
    writeBatchJson(path, data);
    check('verify', 2);
    check('summary', 2);
    writeFileSync(path, bytes);
  }
  check('verify', 0);
  const summary = readFileSync(join(dir, 'summary.json'), 'utf8');
  for (const privateKey of ['referenceProof', 'dumpProof', 'diffHash', 'chapterSource']) {
    assert.ok(!summary.includes(privateKey));
  }
});

test('同一编号的成对旧结果不能冒充当前批次、章节顺序或 HTML', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'fl-reader-source-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const root = join(dir, 'run-aaaaaa', 'books', 'b01');
  mkdirSync(root, { recursive: true });
  const file = join(root, 'secret.html');
  writeFileSync(file, 'first');
  const chapters = [{ index: 2, path: 'a' }, { index: 5, path: 'b' }];
  const pid = 'desktop-horizontal';
  const manifest = { run: 'run-aaaaaa', profiles: expandProfiles([]), books: [{ id: 'b01', chapterCount: 6, chapters }] };
  const sources = chapterSources(manifest, dir);
  const info = { ok: true, version: 'v', ...sources.start('b01', file).finish(pid) };
  assertSameRender(info, { version: 'v' });
  assert.doesNotThrow(() => sources.check(info, 'b01', file, pid));
  assert.throws(() => sources.check({ ok: true }, 'b01', file, pid), /重新执行 render 和 baseline/);
  const stale = () => assert.throws(() => chapterSources(manifest, dir).check(info, 'b01', file, pid), /章节来源/);
  manifest.run = 'run-bbbbbb';
  const next = join(dir, manifest.run, 'books', 'b01');
  mkdirSync(next, { recursive: true });
  writeFileSync(join(next, 'secret.html'), 'other');
  assert.throws(() => chapterSources(manifest, dir).check(info, 'b01', join(next, 'secret.html'), pid), /章节来源/);
  manifest.run = 'run-aaaaaa';
  chapters.reverse();
  stale();
  chapters.reverse();
  const last = chapters.pop();
  stale();
  chapters.push(chapters[0]);
  assert.throws(() => chapterSources(manifest, dir), /章节编号重复/);
  chapters[1] = last;
  chapters[0].path = 'other';
  stale();
  chapters[0].path = 'a';
  assert.doesNotThrow(() => chapterSources(manifest, dir).check(info, 'b01', file, pid));
  const profile = manifest.profiles.find(p => p.id === pid);
  for (const [key, changed] of [['width', 640], ['height', 360], ['dpr', 2], ['mobile', true], ['staticPage', false]]) {
    const original = profile[key];
    profile[key] = changed;
    stale();
    profile[key] = original;
  }
  profile.note = '仅作记录';
  manifest.profiles.find(p => p.id === 'desktop-vertical').width = 640;
  assert.doesNotThrow(() => chapterSources(manifest, dir).check(info, 'b01', file, pid));
  writeFileSync(file, 'other');
  stale();
  rmSync(file);
  assert.throws(() => sources.check(info, 'b01', file, pid), { message: '无法读取导出的章节，请检查 prepare 产物' });
  assert.doesNotThrow(() => sources.check({ ok: false }, 'b01', file, pid));
});

test('只校验本书实际请求的本地样式表，拒绝依赖缺失、改写或越界', (t) => {
  const out = mkdtempSync(join(tmpdir(), 'fl-reader-css-'));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const pid = 'desktop-horizontal';
  const manifest = { run: 'run-aaaaaa', profiles: expandProfiles([]), books: [{ id: 'b01', chapters: [{ index: 0 }] }] };
  const root = join(out, manifest.run, 'books', 'b01');
  mkdirSync(join(root, 'css'), { recursive: true });
  const file = join(root, 'page.html');
  const top = join(root, 'top.css');
  const nested = join(root, 'css', '主题 1.css');
  const outside = join(out, 'other.css');
  writeFileSync(file, '<link rel="stylesheet" href="top.css">');
  writeFileSync(top, '@import "css/主题 1.css";');
  writeFileSync(nested, 'p { font-size: 16px }');
  writeFileSync(outside, '');
  const source = chapterSources(manifest, out).start('b01', file);
  const url = pathToFileURL(nested).href + '?v=1';
  source.addStyle(pathToFileURL(top).href);
  source.addStyle(url);
  source.addStyle(url);
  const info = { ok: true, ...source.finish(pid) };
  assert.equal(info.stylesheets.length, 2);
  const check = () => chapterSources(manifest, out).check(info, 'b01', file, pid);
  writeFileSync(join(root, 'unused.css'), 'p { color: blue }');
  assert.doesNotThrow(check);
  writeFileSync(nested, 'p { font-size: 42px }');
  assert.throws(check, /章节来源/);
  writeFileSync(nested, 'p { font-size: 16px }');
  assert.doesNotThrow(check);
  info.stylesheets = [];
  assert.throws(check, /章节来源/);
  for (const invalid of [pathToFileURL(outside).href, 'file://invalid.example/book.css', 'https://invalid.example/book.css']) {
    info.stylesheets = [invalid];
    assert.throws(check, { message: '无法核对书内样式表，请检查 prepare 产物' });
  }
  info.stylesheets = [url];
  rmSync(nested);
  assert.throws(check, /书内样式表/);
});

test('章节依赖按原始 URL 码元序去重，并发请求次序不改变摘要', (t) => {
  const out = mkdtempSync(join(tmpdir(), 'fl-reader-order-'));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const manifest = { run: 'run-order', profiles: expandProfiles([]), books: [{ id: 'b01', chapters: [{ index: 0 }] }] };
  const root = join(out, manifest.run, 'books', 'b01');
  mkdirSync(root, { recursive: true });
  const file = join(root, 'page.html');
  writeFileSync(file, '<p>正文</p>');
  const urls = ['%E4%B9%A6', '10', '2', 'Z', 'a'].map(q => pathToFileURL(file).href + '?' + q);
  const forward = chapterSources(manifest, out).start('b01', file);
  const reverse = chapterSources(manifest, out).start('b01', file);
  for (const url of urls) {
    forward.addStyle(url);
    forward.addResource(url);
  }
  for (const url of [...urls, urls[2]].reverse()) {
    reverse.addStyle(url);
    reverse.addResource(url);
  }
  const result = reverse.finish('desktop-horizontal');
  assert.deepEqual(result.stylesheets, urls);
  assert.deepEqual(result.resources, urls);
  assert.deepEqual(result, forward.finish('desktop-horizontal'));
});

test('书内字体、插图、宿主脚本与启动配置逐一绑定，局部重录不得更换浏览器', (t) => {
  const out = mkdtempSync(join(tmpdir(), 'fl-reader-assets-'));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const run = 'run-matrix';
  const { manifest } = readerTestBatch(out, run);
  const pid = 'desktop-horizontal';
  const root = join(out, run, 'books', 'b01');
  const page = manifest.books[0].chapters[0].served[pid];
  const host = join(out, run, 'host');
  mkdirSync(host);
  page.engine = join(host, 'engine.js');
  page.boot = 'start()';
  const assets = [join(root, 'font.woff'), join(root, 'cover.png')];
  for (const file of [...assets, page.engine]) writeFileSync(file, 'before');
  const source = chapterSources(manifest, out).start('b01', page.file);
  for (const file of assets) source.addResource(pathToFileURL(file).href);
  const info = { ok: true, pageFile: page.file, ...source.finish(pid) };
  const check = () => chapterSources(manifest, out).check(info, 'b01', page.file, pid);
  assert.doesNotThrow(check);
  for (const file of [...assets, page.engine]) {
    writeFileSync(file, 'after');
    assert.throws(check, /章节来源/);
    writeFileSync(file, 'before');
  }
  page.boot = 'changed()';
  assert.throws(check, /章节来源/);
  page.boot = 'start()';
  manifest.chromium = 'chromium/upgrade';
  assert.throws(check, /章节来源/);
  manifest.chromium = 'chromium/test';
  info.pageFile = join(root, 'other.html');
  assert.throws(check, /渲染页面不属于本用例/);
  info.pageFile = page.file;
  assert.doesNotThrow(check);
  info.resources.pop();
  assert.throws(check, /章节来源/);
});

test('分页定格输入改变时，不得沿用同一组合的旧结果', (t) => {
  const out = mkdtempSync(join(tmpdir(), 'fl-reader-frozen-'));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const { manifest } = readerTestBatch(out, 'run-matrix');
  const pid = 'desktop-paged';
  manifest.profiles = expandProfiles([pid]);
  const chapter = manifest.books[0].chapters[0];
  const { file } = chapter.served['desktop-horizontal'];
  chapter.served = { [pid]: { file } };
  const pageFile = file.replace(/\.html$/, '.frozen.html');
  writeFileSync(pageFile, 'original');
  const info = { ok: true, pageFile, ...chapterSources(manifest, out).start('b01', file).finish(pid) };
  const check = () => chapterSources(manifest, out).check(info, 'b01', file, pid);
  assert.doesNotThrow(check);
  writeFileSync(pageFile, 'changed');
  assert.throws(check, /章节来源/);
});
