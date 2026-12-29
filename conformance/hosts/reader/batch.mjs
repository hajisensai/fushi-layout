// 阅读器本地批次。标记、来源摘要和原始文件仅供本机校验，不进入公开汇总。
import { createHash } from 'node:crypto';
import { closeSync, existsSync, lstatSync, mkdirSync, openSync, readFileSync, readSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, isAbsolute, join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { SCHEMA } from '../../reference/common.mjs';
import { expandProfiles, variantId } from './profiles.mjs';

/** @param {number} n @returns {string} */
export function chapterDir(n) {
  return `ch${String(n).padStart(4, '0')}`;
}

/** @param {string} p @returns {any} */
export function readJson(p) {
  return JSON.parse(readFileSync(p, 'utf8'));
}

// diff 要支持跨引擎比较，故意不校验 meta.engine。阅读器必须先独立确认两端的身份，
// 还要区分元数据相同的活页、定格页和去除缺失字体的诊断副本。
/** @typedef {import('./profiles.mjs').Profile} Profile */
const utf8 = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });

/**
 * @param {Buffer} bytes @param {string} caseId @param {Profile} profile
 * @param {string | null} chromium 指定本批 Chromium，null 表示原生引擎
 * @returns {void}
 */
export function assertDump(bytes, caseId, profile, chromium) {
  const dump = JSON.parse(utf8.decode(bytes));
  const meta = dump?.meta;
  const name = meta?.engine;
  const expected = typeof name === 'string' && (chromium === null
    ? /^fushi-layout\/\S+$/.test(name)
    : /^chromium\/\S+$/.test(name) && name === chromium);
  if (!expected || dump.schema !== SCHEMA ||
      meta.case_id !== caseId || meta.variant !== variantId(profile) ||
      meta.viewport?.width !== profile.width || meta.viewport?.height !== profile.height ||
      meta.device_pixel_ratio !== profile.dpr || dump.root?.tag !== 'html' || dump.root.path !== '') {
    throw new Error('转储来源、组合或视口与本轮不符，请重新执行 render 和 baseline');
  }
}

/** 按块复核长章节，不把整份原始转储和差异数组载入汇总进程。
 * @param {string} file @param {(bytes: Buffer) => void} [check] @returns {string} */
function artifactHash(file, check) {
  const stat = lstatSync(file);
  if (!stat.isFile() || !stat.size) throw new Error('章节转储缺失或不是普通文件');
  const hash = createHash('sha256');
  if (check) {
    const bytes = readFileSync(file);
    check(bytes);
    return hash.update(bytes).digest('hex');
  }
  const buffer = Buffer.alloc(Math.min(256 * 1024, stat.size));
  const fd = openSync(file, 'r');
  try {
    for (let n; (n = readSync(fd, buffer)) > 0;) hash.update(buffer.subarray(0, n));
  } finally {
    closeSync(fd);
  }
  return hash.digest('hex');
}

/** @param {unknown} value @returns {string} */
function evidenceHash(value) {
  return createHash('sha256').update(JSON.stringify(value)).digest('hex');
}

/**
 * 每个角色都有独立的摘要槽位，连同输入和渲染版本一起绑定。新渲染来自 buildDump，
 * 运行 baseline 和读取无摘要的旧记录时解析转储，后续按原始字节复核。
 * @param {string} dir @param {Profile} profile @param {any} info @param {string} chromium
 * @param {boolean} [verifyIdentity] @returns {string}
 */
export function referenceProof(dir, profile, info, chromium, verifyIdentity = false) {
  if (typeof chromium !== 'string' || !/^chromium\/\S+$/.test(chromium)) {
    throw new Error('清单缺少参考端版本，请重新执行 render 和 baseline');
  }
  const names = ['frozen', 'features'];
  if (!profile.staticPage) names.push('live');
  if (info.diagFile) names.push('diag', 'diag.features');
  const files = names.map(name => {
    /** @type {((bytes: Buffer) => void) | undefined} */
    const check = verifyIdentity && !name.endsWith('features')
      ? bytes => assertDump(bytes, info.caseId, profile, chromium) : undefined;
    return [name, artifactHash(join(dir, name + '.json'), check)];
  });
  return evidenceHash([info.caseId, info.version, info.chapterSource, chromium, variantId(profile),
    info.diagFile, info.diagSource, info.diagReferenceProblems, files]);
}

/**
 * @param {string} dir @param {Profile} profile @param {any} info @param {any} manifest
 * @param {boolean} [baseline] @returns {string}
 */
export function checkReferences(dir, profile, info, manifest, baseline = false) {
  const bound = manifest.referenceProof === 1 || info.referenceProof !== undefined;
  const proof = referenceProof(dir, profile, info, manifest.chromium, baseline || !bound);
  if (bound && info.referenceProof !== proof) {
    throw new Error('参考转储或特征与本次渲染不符，请重新执行 render 和 baseline');
  }
  return proof;
}

/**
 * 旧版没有绑定转储的轮次，读取实际文件时至少核对两端身份。新轮次必须同时持有
 * 对照摘要，删除任何一份已计分转储或丢失摘要都不能通过。
 * @param {string} dir @param {Profile} profile @param {any} info @param {any} base
 * @param {string} reference @param {boolean} [legacy] @returns {string}
 */
export function comparisonProof(dir, profile, info, base, reference, legacy = false) {
  const files = [];
  for (const [field, name] of [['strict', 'frozen'], ['diag', 'diag']]) {
    if (!base[field] || String(base[field].primary).startsWith('engine-error:')) continue;
    /** @type {((bytes: Buffer) => void) | undefined} */
    const check = legacy ? bytes => assertDump(bytes, info.caseId, profile, null) : undefined;
    const output = artifactHash(join(dir, 'engine.' + name + '.json'), check);
    const diff = legacy ? null : artifactHash(join(dir, 'engine.' + name + '.diff.json'));
    files.push([name, base[field].pass, base[field].diffHash, output, diff]);
  }
  return evidenceHash([reference, base.comparison, files]);
}

/**
 * 汇总前按 prepare 的书目和 Dart 导出器的 _sampleIndices 核对章节。
 * 同一路径可以在书脊中出现多次，必须按书内下标计数。
 * @param {{samples: number, books: {id: string}[]}} job
 * @param {{samples: number, books: {id: string, chapterCount: number, chapters: {index: unknown}[]}[]}} manifest
 * @returns {void}
 */
export function assertChapterCoverage(job, manifest) {
  const { samples, books } = job;
  if (!Number.isSafeInteger(samples) || samples < 1 || manifest.samples !== samples ||
      !Array.isArray(books) || !books.length || !Array.isArray(manifest.books) || manifest.books.length !== books.length) {
    throw new Error('批次书目或抽样数量不符，请重新执行 prepare');
  }
  const pending = new Set(books.map((book) => book.id));
  for (const { id, chapterCount, chapters } of manifest.books) {
    if (typeof id !== 'string' || !/^b\d{2,}$/.test(id) || !pending.delete(id)) {
      throw new Error('批次书目重复或不符，请重新执行 prepare');
    }
    if (!Number.isSafeInteger(chapterCount) || chapterCount < 1 || !Array.isArray(chapters) ||
        chapters.length !== Math.min(chapterCount, samples)) {
      throw new Error('章节抽样数量不符，请重新执行 prepare');
    }
    for (const [i, chapter] of chapters.entries()) {
      const expected = chapterCount <= samples ? i : Math.floor((i + 0.5) * chapterCount / samples);
      if (chapter.index !== expected) throw new Error('章节抽样下标不符，请重新执行 prepare');
    }
  }
}

/**
 * 导出给 Dart 的配置不含 DPR、移动模拟和统计分组。由同一份 profiles.mjs 补齐并核对，
 * 避免修改清单后用两侧完全相同的错误视口冒充标准组合。
 * @param {any} job @param {any} manifest @returns {void}
 */
function assertProfileCoverage(job, manifest) {
  const canonical = new Map(expandProfiles([]).map(p => [p.id, p]));
  if (!Array.isArray(job.profiles) || !job.profiles.length || !Array.isArray(manifest.profiles) ||
      job.profiles.length !== manifest.profiles.length || job.studySamples !== manifest.studySamples) {
    throw new Error('批次配置或学习单位抽样数量不符，请重新执行 prepare');
  }
  const selected = new Set();
  for (const [i, p] of manifest.profiles.entries()) {
    const exported = job.profiles[i];
    const expected = canonical.get(p.id);
    if (typeof p.id !== 'string' || !/^[a-z0-9][a-z0-9-]*$/.test(p.id) || selected.has(p.id) ||
        !exported || exported.id !== p.id || !['primary', 'paged-reference'].includes(p.group) ||
        Object.entries(exported).some(([key, value]) => p[key] !== value) ||
        (expected && Object.entries(expected).some(([key, value]) => p[key] !== value))) {
      throw new Error('清单组合重复或不符合本批配置，请重新执行 prepare');
    }
    selected.add(p.id);
  }
  for (const book of manifest.books) for (const chapter of book.chapters) {
    if (!chapter.served || Object.keys(chapter.served).length !== selected.size ||
        [...selected].some(id => !Object.hasOwn(chapter.served, id))) {
      throw new Error('章节缺少已选组合或多出其他组合，请重新执行 prepare');
    }
  }
}

/**
 * 单例版本号无法识别两例之间的中断，后续用例仍可能保留上轮成对的通过记录。
 * @param {string} out @param {'render' | 'baseline' | 'read'} [stage] @returns {any}
 */
export function loadPrepared(out, stage = 'read') {
  const manifest = readJson(join(out, 'manifest.json'));
  const job = readJson(join(out, 'job.json'));
  if (!/^run-[a-z0-9]{6}$/i.test(manifest.run) || join(out, manifest.run, 'host') !== job.out) {
    throw new Error('当前批次导出不完整，请重新执行 prepare');
  }
  const root = join(out, manifest.run);
  if (stage !== 'render' && existsSync(join(root, 'render.pending.json'))) {
    throw new Error('当前批次渲染未完成，请重新执行 render');
  }
  if (stage === 'read' && existsSync(join(root, 'baseline.pending.json'))) {
    throw new Error('当前批次对照未完成，请重新执行 baseline');
  }
  assertChapterCoverage(job, manifest);
  assertProfileCoverage(job, manifest);
  return manifest;
}

/**
 * 在启动外部程序前登记本次范围，整轮写完才撤销。中断后 --only 只能补齐实际选中的用例。
 * baseline 总是整批运行，只需标记文件存在。正常记录的失败用例仍由汇总按原口径处理。
 * @param {string} root @param {'render' | 'baseline'} stage
 * @param {string[]} [selected] @param {boolean} [partial] @returns {() => void}
 */
export function beginRefresh(root, stage, selected = [], partial = false) {
  const path = join(root, `${stage}.pending.json`);
  const pending = new Set(selected);
  const remaining = partial && existsSync(path)
    ? readJson(path).filter((/** @type {string} */ id) => !pending.has(id))
    : [];
  writeAtomic(path, JSON.stringify([...remaining, ...pending]));
  return () => {
    if (remaining.length) writeAtomic(path, JSON.stringify(remaining));
    else rmSync(path);
  };
}

/** @param {string} p @param {unknown} v @returns {void} */
export function writeJson(p, v) {
  mkdirSync(dirname(p), { recursive: true });
  writeBatchJson(p, v);
}

/**
 * 原子写：先写同目录临时文件再改名（并发 worker 写同一路径时不会读到半截内容）。
 * @param {string} p
 * @param {string | ((fd: number) => void)} content
 * @param {number} [mode]
 * @returns {void}
 */
export function writeAtomic(p, content, mode = 0o666) {
  const tmp = `${p}.${process.pid}.${crypto.randomUUID()}.tmp`;
  // 只清理自己独占创建的临时文件，不删除重名文件或旧目标。
  const fd = openSync(tmp, 'wx', mode);
  try {
    try {
      if (typeof content === 'function') content(fd);
      else writeFileSync(fd, content);
    } finally {
      closeSync(fd);
    }
    renameSync(tmp, p);
  } catch (error) {
    rmSync(tmp, { force: true });
    throw error;
  }
}

/**
 * 批次文件分别完整发布。新任务先替换 job，清单完成前由 loadPrepared 拒绝跨批次读取。
 * @param {string} file
 * @param {unknown} value
 * @returns {void}
 */
export function writeBatchJson(file, value) {
  writeAtomic(file, JSON.stringify(value, null, 2) + '\n', 0o600);
}

/**
 * 依赖 URL 参与章节摘要，须保持原有 UTF-16 码元序，不能随系统语言或自然数排序变化。
 * @param {string} a @param {string} b @returns {number}
 */
function compareUrls(a, b) {
  if (a === b) return 0;
  return a < b ? -1 : 1;
}

/**
 * 同一 caseId 和成对的版本号也可能来自另一批书。抽样顺序决定报告中的匿名章号，
 * 先计算整批有序目录的摘要，再逐例绑定实际送入阅读器的 HTML（分页组用定格前的页面）。
 * 通过既有的 Fetch 拦截记录浏览器请求的本地样式表（含嵌套导入）、字体与插图。共享资源每次命令只读一次。
 * 摘要及依赖清单只留在本机 render.json，不能进入脱敏汇总。
 * @param {any} manifest
 * @param {string} out
 * @returns {{ start: (book: string, file: string) => {
 *   addStyle: (url: string) => void, addResource: (url: string) => void,
 *   finish: (pid: string) => { chapterSource: string, stylesheets: string[], resources: string[] }
 * }, check: (info: any, book: string, file: string, pid: string) => void }}
 */
export function chapterSources(manifest, out) {
  const catalog = [];
  const seen = new Set();
  const pages = new Map();
  for (const book of manifest.books) {
    const chapters = [];
    for (const chapter of book.chapters) {
      const key = `${book.id}/${chapterDir(chapter.index)}`;
      if (seen.has(key)) throw new Error('清单的章节编号重复，请重新执行 prepare');
      seen.add(key);
      chapters.push([chapter.index, chapter.path]);
      for (const [id, page] of Object.entries(chapter.served ?? {})) {
        if (!page.file || pages.has(page.file)) throw new Error('章节缺少文件或多个组合共用同一输出，请重新执行 prepare');
        pages.set(page.file, { id, page });
      }
    }
    catalog.push([book.id, book.chapterCount, chapters]);
  }
  const batch = createHash('sha256').update(JSON.stringify([manifest.run, catalog])).digest('hex');
  // 只绑定本组合实际传给渲染端的参数。横竖排和主题在导出时已写入页面样式。
  const geometry = new Map();
  for (const p of manifest.profiles) geometry.set(p.id, [p.id, variantId(p), p.mobile, p.staticPage]);
  /** @type {Map<string, string>} */
  const cache = new Map();
  /**
   * @param {string} book @param {string} file
   * @returns {{ addStyle: (url: string) => void, addResource: (url: string) => void,
   *   finish: (pid: string) => { chapterSource: string, stylesheets: string[], resources: string[] } }}
   */
  function start(book, file) {
    if (!/^b\d+$/.test(book)) throw new Error('清单的书号无效，请重新执行 prepare');
    const root = join(out, manifest.run, 'books', book);
    // 路径既来自浏览器也可能来自磁盘旧记录。先检查目录边界，再逐层拒绝符号链接和目录联接。
    /** @param {string} path @param {string} [directory] @returns {string} */
    function digest(path, directory = root) {
      const rel = relative(directory, path);
      if (!isAbsolute(path) || !rel || isAbsolute(rel) || rel.split(sep)[0] === '..') {
        throw new Error('章节输入不在当前书目录内');
      }
      let current = out;
      const parts = relative(out, path).split(sep);
      for (const [i, part] of parts.entries()) {
        current = join(current, part);
        const entry = lstatSync(current);
        if (i === parts.length - 1 ? !entry.isFile() : !entry.isDirectory()) {
          throw new Error('章节输入缺少普通文件或目录');
        }
      }
      return createHash('sha256').update(readFileSync(current)).digest('hex');
    }
    /** @param {string} path @param {string} [directory] @returns {string} */
    function shared(path, directory = root) {
      const key = JSON.stringify([directory, path]);
      const hash = cache.get(key) ?? digest(path, directory);
      cache.set(key, hash);
      return hash;
    }
    let html;
    let script;
    const entry = pages.get(file);
    try {
      html = digest(file);
      if (entry?.page.engine) {
        const { engine, boot } = entry.page;
        script = [engine, shared(engine, join(out, manifest.run, 'host')), boot];
      }
    } catch {
      throw new Error('无法读取导出的章节，请检查 prepare 产物');
    }
    /** @type {Map<string, string>} */
    const styles = new Map();
    /** @type {Map<string, string>} */
    const assets = new Map();
    /** @param {string} url @param {Map<string, string>} target @returns {void} */
    function record(url, target) {
      try {
        const parsed = new URL(url);
        if (parsed.protocol !== 'file:' || parsed.host) throw new Error('资源须为本机文件');
        target.set(url, shared(fileURLToPath(parsed)));
      } catch {
        const type = target === styles ? '样式表' : '资源';
        throw new Error(`无法核对书内${type}，请检查 prepare 产物`);
      }
    }
    /** @param {string} pid @returns {{ chapterSource: string, stylesheets: string[], resources: string[] }} */
    function finish(pid) {
      if (!geometry.has(pid) || (entry && entry.id !== pid)) throw new Error('清单缺少渲染组合或文件错置，请重新执行 prepare');
      // 请求的实际到达顺序受并发影响，写入前统一排序。
      const stylesheets = [...styles.keys()].sort(compareUrls);
      const resources = [...assets.keys()].sort(compareUrls);
      let frozen;
      if (entry && !manifest.profiles.find(p => p.id === pid).staticPage) {
        try {
          frozen = digest(file.replace(/\.html$/, '.frozen.html'));
        } catch {
          throw new Error('无法核对分页定格页，请重新执行 render 和 baseline');
        }
      }
      const inputs = [batch, manifest.chromium, geometry.get(pid), file, html, script, frozen,
        stylesheets.map(url => [url, styles.get(url)]), resources.map(url => [url, assets.get(url)])];
      const chapterSource = createHash('sha256').update(JSON.stringify(inputs)).digest('hex');
      return { chapterSource, stylesheets, resources };
    }
    return { addStyle: url => record(url, styles), addResource: url => record(url, assets), finish };
  }
  /** @param {any} record @param {string} book @param {string} file @param {string} pid @returns {boolean} */
  function matches(record, book, file, pid) {
    if (!Array.isArray(record?.stylesheets) || !Array.isArray(record.resources)) return false;
    const source = start(book, file);
    for (const url of record.stylesheets) source.addStyle(url);
    for (const url of record.resources) source.addResource(url);
    return record.chapterSource === source.finish(pid).chapterSource;
  }
  return {
    start,
    check(info, book, file, pid) {
      // 渲染失败（包括源文件无法读取）仍应进入失败统计。
      if (!info.ok) return;
      const profile = manifest.profiles.find(p => p.id === pid);
      const expected = profile?.staticPage ? file : file.replace(/\.html$/, '.frozen.html');
      if (info.pageFile !== undefined && info.pageFile !== expected) throw new Error('渲染页面不属于本用例，请重新执行 render 和 baseline');
      if (!matches(info, book, file, pid) || (info.diagFile && info.referenceProof !== undefined &&
          !matches(info.diagSource, book, info.diagFile, pid))) {
        throw new Error('渲染记录与当前章节来源不符，请重新执行 render 和 baseline');
      }
    },
  };
}
