// 在当前 Fushi 的真实弹窗脚本中渲染原创输入。只需要项目资源，不连接数据库，不导出本机词典。
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { isEntryPoint } from '../../reference/common.mjs';
import { compareSnapshots } from './engine.mjs';
import { writeReport } from './report.mjs';
import { recordHostVersions } from './run.mjs';
import { measuredDirection } from './snapshot-batch.mjs';
import { runSnapshots } from './snapshot.mjs';

/** @param {string} expression @param {string} reading @param {string} dictionary @param {string} content */
function entry(expression, reading, dictionary, content) {
  return {
    expression, reading, matched: expression, rules: [], deinflectionTrace: [], frequencies: [], pitches: [],
    glossaries: [{ dictionary, content, definitionTags: '', termTags: '' }],
  };
}

/** @param {string} work */
function writeOriginalCases(work) {
  const dir = join(work, 'export');
  mkdirSync(join(dir, 'cases'), { recursive: true });
  const dictionaries = [
    { name: '星影', anon: 'd01', format: 'mdx', cases: 2, missingMedia: 0 },
    { name: '風鈴', anon: 'd02', format: 'yomitan', cases: 1, missingMedia: 0 },
  ];
  const moon = entry('月夜', 'つきよ', '星影', '<div><ruby>月<rt>つき</rt></ruby>の光が静かな海に映る。</div>');
  const wind = entry('朝風', 'あさかぜ', '星影', '<div style="writing-mode:vertical-rl"><ruby>朝<rt>あさ</rt></ruby>の風が丘を吹き抜ける。</div>');
  const cloud = entry('雲', 'くも', '風鈴', JSON.stringify(['朝の空に淡い影が残る。']));
  const light = entry('光', 'ひかり', '風鈴', JSON.stringify(['窓辺が明るくなる。']));
  const cases = {
    'd01-e001': [moon], 'd01-e002': [wind], 'd02-e001': [cloud], q001: [moon, cloud, light],
  };
  writeFileSync(join(dir, 'styles.json'), '{}');
  writeFileSync(join(dir, 'dictionaries.local.json'), JSON.stringify({
    sampleKind: 'original', dictionaries, caseIds: Object.keys(cases),
  }));
  for (const [id, entries] of Object.entries(cases)) {
    writeFileSync(join(dir, 'cases', id + '.json'), JSON.stringify({
      id, kind: entries.length > 1 ? 'lookup' : 'entry', popupJson: JSON.stringify(entries),
      dictionaries: [...new Set(entries.map((e) => e.glossaries[0].dictionary))],
      kanjiResults: [], media: {}, assets: {},
    }));
  }
}

/** @param {any} node @returns {string} */
function positionedText(node) {
  const text = (node.texts ?? []).flatMap((row) => row.clusters)
    .filter((cluster) => (cluster.rects ?? []).some((r) => r.width > 0 && r.height > 0))
    .map((cluster) => cluster.text).join('');
  return text + (node.children ?? []).map(positionedText).join('');
}

/** @param {string} name @returns {string} */
function requiredPath(name) {
  const path = process.env[name];
  if (!path || !existsSync(path)) throw new Error('缺少本机路径 ' + name);
  return resolve(path);
}

/** @returns {Promise<void>} */
async function main() {
  const chrome = requiredPath('CHROME');
  const engine = requiredPath('FL_ENGINE');
  const differ = join(dirname(engine), process.platform === 'win32' ? 'fl-conformance.exe' : 'fl-conformance');
  const fushiRepo = requiredPath('FUSHI_REPO');
  const articleRepo = process.env.FUSHI_ARTICLE_REPO ? requiredPath('FUSHI_ARTICLE_REPO') : fushiRepo;
  const base = fileURLToPath(new URL('../../local-dict/', import.meta.url));
  mkdirSync(base, { recursive: true });
  const work = mkdtempSync(join(base, 'original-popup-'));
  console.log('本机工作目录', work);
  writeOriginalCases(work);
  const opt = { work, chrome, fushiRepo, articleRepo, only: [], concurrency: 1, pixels: true, offline: true, glyphMetrics: 'exact' };
  recordHostVersions(opt);
  assert.equal(await runSnapshots(opt), 0);
  assert.equal(await compareSnapshots(opt, engine, differ), 0);
  const results = JSON.parse(readFileSync(join(work, 'results.local.json'), 'utf8'));
  assert.equal(results.length, 8);
  const phrases = new Map([
    ['d01-e001', ['静かな海']], ['d01-e002', ['丘を吹き']], ['d02-e001', ['朝の空']],
    ['q001', ['静かな海', '朝の空', '窓辺が明るく']],
  ]);
  for (const row of results) {
    assert.equal(row.fidelity, 'exact', '快照与活页不一致');
    assert.equal(row.snapshotFailedPixels, 0);
    assert.equal(row.engineExit, 0);
    for (const layer of ['live', 'engine']) {
      const tree = JSON.parse(readFileSync(join(work, layer, row.host, row.id + '.json'), 'utf8'));
      const text = positionedText(tree.root);
      const expected = phrases.get(row.id);
      assert.ok(expected?.every((phrase) => text.includes(phrase)), layer + ' 正文缺少矩形或尾批词条');
    }
  }
  const measured = results.filter(measuredDirection);
  assert.ok(measured.some((r) => r.host === 'article-h'), '缺少实测横排');
  assert.ok(measured.some((r) => r.host === 'article-v'), '缺少实测竖排');
  assert.ok(measured.every((r) => Number.isSafeInteger(r.pixels?.failedPixels)), '缺少 CPU 绘制结果');
  writeReport({ work, reportOut: join(work, 'report.local.md') });
  console.log('原创页面活页与快照严格一致', results.length, '份，按实测排向计分', measured.length, '份');
  console.log('引擎与 Chromium 的文字几何和 CPU 像素为诊断结果，不代表 Flutter 最终画面。');
}

if (isEntryPoint(import.meta.url)) await main();
