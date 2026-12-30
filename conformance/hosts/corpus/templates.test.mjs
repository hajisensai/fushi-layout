// 不读取外部应用，也不启动浏览器、Flutter 或宿主。
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import test from 'node:test';
import { mkdtempSync, realpathSync, rmdirSync, symlinkSync, unlinkSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { crc32, deflateSync } from 'node:zlib';
import { assetFor, cases, checkOrientation, checkProgression, checkResources, foldedPage, inputSet, templateDirectory, view } from './template_inputs.mjs';
import { response } from './template_browser.mjs';
import { checkFrame, exercise } from './template_host.mjs';
import { verifyPng } from './template_png.mjs';

const base = 'https://layout.invalid/';
const data = Buffer.from('a{}');
const page = {
  ...cases.find(c => c.name === 'manga-vertical'), html:'<!doctype html>',
  resources:['a.css'], assets:new Map([['a.css',{ data, kind:'stylesheet', mime:'text/css' }]]),
};

function chunk(name, content) {
  const block = Buffer.alloc(12 + content.length);
  block.writeUInt32BE(content.length);
  block.write(name, 4);
  content.copy(block, 8);
  block.writeUInt32BE(crc32(block.subarray(4,-4)), block.length - 4);
  return block;
}
function png({ solid = false, channels = 3, badFilter = false } = {}) {
  const width = view.width * view.dpr;
  const height = view.height * view.dpr;
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width);
  header.writeUInt32BE(height, 4);
  header[8] = 8;
  header[9] = channels === 3 ? 2 : 6;
  const pixels = Buffer.alloc((width * channels + 1) * height);
  if (!solid) pixels[channels] = 255;
  if (badFilter) pixels[0] = 5;
  return Buffer.concat([Buffer.from('89504e470d0a1a0a','hex'), chunk('IHDR', header),
    chunk('IDAT',deflateSync(pixels)), chunk('IEND', Buffer.alloc(0))]).toString('base64');
}

test('十页覆盖五类、正反面及两个方向，应用脚本和标点字体分开授权', () => {
  assert.deepEqual(cases.map(p => p.name), [
    'popup','lyrics-horizontal','lyrics-vertical','manga-horizontal','manga-vertical',
    'manga-touch-horizontal','manga-touch-vertical','srs-question','srs-answer','tools',
  ]);
  assert.equal(cases.filter(p => !p.scripts).length, 1);
  assert.deepEqual(cases.filter(p => p.resources.some(key => key.endsWith('.woff2'))).map(p => p.name),
    ['lyrics-vertical']);
  assert.throws(() => checkOrientation(page, {x:1,y:5,width:70,height:12}));
  assert.throws(() => checkOrientation(page, {x:440,y:5,width:10,height:70}));
});

test('离线包只接受逐字匹配的名称、用途、来源与容量', () => {
  const request = { kind:'stylesheet', key:'a.css', limit:data.length };
  assert.equal(assetFor(page,request).data,data);
  for (const bad of [{key:'../a.css'}, {key:'a.css?x'}, {key:'__proto__'}, {kind:'script'},
    {limit:1}, {limit:NaN}, {limit:Infinity}]) {
    assert.equal(assetFor(page,{...request,...bad}),null);
  }
  const loaded = new Set();
  const get = (url, type, method = 'GET') => response(page,base,{url,method},type,loaded);
  assert.equal(get(base + 'a.css','Script'), null);
  assert.equal(get(base + 'a.css','Stylesheet','POST'), null);
  assert.equal(get('https://elsewhere.invalid/a.css','Stylesheet'),null);
  assert.equal(get(base + 'a.css?q','Stylesheet'),null);
  assert.throws(() => checkResources(page,loaded));
  assert.equal(get(base + 'a.css','Stylesheet').data, data);
  checkResources(page,loaded);
  loaded.add('x');
  assert.throws(() => checkResources(page,loaded));
});

test('公开模板只能选择系统临时目录的实际直接子目录，拒绝同名嵌套目录与链接', t => {
  const root = mkdtempSync(join(tmpdir(), 'fl-public-'));
  const nested = mkdtempSync(join(root, 'fl-public-'));
  const linked = root + '-alias';
  t.after(() => {
    rmdirSync(nested);
    rmdirSync(root);
  });
  const canonical = realpathSync(root);
  assert.equal(templateDirectory(root).root, canonical);
  assert.equal(templateDirectory(canonical).root, canonical);
  assert.throws(() => inputSet(root)); // 缺少锁定文件。
  for (const bad of [nested, tmpdir(), basename(root), root + sep + '..' + sep + basename(root)]) {
    assert.throws(() => templateDirectory(bad));
  }
  symlinkSync(root, linked, process.platform === 'win32' ? 'junction' : 'dir');
  try {
    assert.throws(() => templateDirectory(linked));
  } finally {
    unlinkSync(linked);
  }
});

test('从目录链接启动也必须实际执行验收，缺参不能静默成功', t => {
  const root = mkdtempSync(join(tmpdir(), 'fl-cli-'));
  const linked = join(root, 'alias');
  const dir = fileURLToPath(new URL('./', import.meta.url));
  t.after(() => rmdirSync(root));
  symlinkSync(dir, linked, process.platform === 'win32' ? 'junction' : 'dir');
  try {
    for (const baseDir of [dir, linked]) {
      const child = spawnSync(process.execPath, [join(baseDir, 'templates.mjs')], {
        encoding:'utf8', windowsHide:true,
      });
      assert.equal(child.status, 1);
      assert.equal(child.stdout, '');
      assert.match(child.stderr, /^验收失败/);
      assert.ok(!child.stderr.includes(baseDir));
    }
  } finally {
    unlinkSync(linked);
  }
});

const sample = png();
test('PNG 拒绝全空帧、错误尺寸、非法滤波、截断和校验错误', () => {
  verifyPng(sample, view);
  verifyPng(png({channels:4}), view);
  assert.throws(() => verifyPng(png({solid:true}), view));
  assert.throws(() => verifyPng(png({badFilter:true}), view));
  assert.throws(() => verifyPng(sample,{...view,dpr:1}));
  assert.throws(() => verifyPng(sample.slice(0,-4),view));
  const corrupt = Buffer.from(sample,'base64');
  corrupt[40] ^= 1;
  assert.throws(() => verifyPng(corrupt.toString('base64'),view));
});

const version = { document:1, revision:0 };
const frame = {
  ...version, schema:'fl-display/2', viewport:[view.width,view.height], dpr:view.dpr, png:sample,
  diagnostics:{ static_fallback:false, script_errors:0, console_errors:0, permission_denied:0, resource_errors:0,
    unknown_properties:0, unknown_at_rules:0, rejected_selectors:0, unsupported_values:0 },
  semantics:page.words.map(label => ({ label, rect:{x:14,y:25,width:22,height:72} })),
};
function host(changes) {
  return { call({op, query}) {
    if (Object.hasOwn(changes,op)) return changes[op];
    if (op === 'close') return { closed:true };
    if (op === 'search') return { ...version, matches:1, overlay:tiles(query) };
    if (op === 'load_resilient' || op === 'frame') return frame;
    return {...version, path:'1/2', matches:1, overlay:tiles(page.words[0])};
  }};
}

test('折叠模板按初始、展开、收起三态逐次核验，不得靠隐藏的语义或选区通过', async () => {
  const disclosure = { label:'更多', hidden:['完整释义'] };
  const content = { ...page, name:'card', orient:false, words:['词头','完整释义'], disclosure };
  const expanded = png({channels:4});
  function stateful(fault) {
    let revision = 0;
    const labels = ['词头', disclosure.label];
    const current = () => {
      const words = [...labels];
      if (revision === 1 ? fault !== 'missing' : fault === 'leak') words.push('完整释义');
      return { ...frame, revision, png:revision === 1 && fault !== 'stale' ? expanded : sample,
        semantics:words.map(label => ({label, rect:{x:1, y:3, width:70, height:20}})) };
    };
    return {call({op, query}) {
      if (op === 'activate') {
        revision++;
        return {...current(), revision:fault === 'version' ? 0 : revision};
      }
      if (op === 'close') return {closed:revision === 2};
      if (op === 'frame' || op === 'load_resilient') return current();
      if (op === 'search' && query === '完整释义' && revision !== 1 &&
          !(revision === 2 && fault === 'persistent')) return {...version, revision, matches:0, overlay:[]};
      return { ...version, revision, path:'1/2', matches:1, overlay:tiles('字') };
    }};
  }
  const result = await exercise(stateful(), content);
  assert.deepEqual([result.searches, result.negativeSearches, result.toggles], [2, 2, 2]);
  for (const fault of ['leak', 'missing', 'persistent', 'version', 'stale']) {
    await assert.rejects(exercise(stateful(fault), content), undefined, fault);
  }
  for (const hidden of [[], ['未登记'], ['完整释义','完整释义'], content.words]) {
    assert.throws(() => foldedPage({ ...content, disclosure:{...disclosure, hidden} }));
  }
});
test('能出帧仍要检查脚本、资源和语义，透明文字必须能形成选区', async () => {
  for (const bad of [{static_fallback:true},{script_errors:1},{console_errors:1},{resource_errors:1},{permission_denied:1}]) {
    assert.throws(() => checkFrame({...frame,diagnostics:{...frame.diagnostics,...bad}},page));
  }
  assert.throws(() => checkFrame({...frame,semantics:frame.semantics.slice(0,1)},page));
  assert.equal((await exercise(host({}),page)).selected,true);
  const touch = {...page, name:'manga-touch-vertical', touch:true};
  await assert.rejects(exercise(host({}),touch));
  const noDrag = { ...version, path:'1/2', matches:0, overlay:[] };
  assert.equal((await exercise(host({hit:noDrag}),touch)).selected,false);
  for (const bad of [{hit:{...version,path:'1/2',matches:0,overlay:[]}},
    {search:{...version,matches:1,overlay:[]}}, {frame:{...version,png:'different'}},
    {hit:{...version,path:'1/2',matches:1,overlay:[{}],revision:2}}]) {
    await assert.rejects(exercise(host(bad),page));
  }
});

test('普通页面和漫画都要有真实选区，空分组不能冒充高亮', async () => {
  const plain = {...page, name:'popup', orient:false};
  const valid = tiles('字');
  const selected = { ...version, path:'1/2', matches:1, overlay:valid };
  assert.equal((await exercise(host({hit:selected}),plain)).selected, true);
  for (const overlay of [[{}], [{op:'push'}, {op:'pop'}],
    [{op:'box', rect:{x:0,y:0,width:0,height:10}}],
    [{op:'box', rect:{x:1,y:NaN,width:10,height:10}}]]) {
    await assert.rejects(exercise(host({search:{...selected,overlay}}), plain));
    await assert.rejects(exercise(host({hit:{...selected,overlay}}), page));
  }
  await assert.rejects(exercise(host({hit:{...selected,matches:0}}), plain));
  await assert.rejects(exercise(host({hit:{...selected,matches:2}}), plain));
});

test('回读 PNG 相同仍须对应同一视口、滚动位置和语义树', async () => {
  const replay = {...frame};
  delete replay.diagnostics; // 诊断只在加载时提供。
  assert.equal((await exercise(host({frame:replay}), page)).selected,true);
  for (const diff of [{schema:'fl-display/1'}, {viewport:[view.height,view.width]}, {dpr:1},
    {semantics:[]}, {scroll:[11,0]}, {limits:[10,12]}]) {
    await assert.rejects(exercise(host({frame:{...replay,...diff}}), page));
  }
});

function tiles(word) {
  return [...word].map((_, i) => ({ op:'box', rect:{ x:14, y:25+i*20, width:14, height:16 } }));
}
test('首字、末字、顺序和每一字的可见性都参与判断', () => {
  const word = page.words[0];
  const boxes = tiles(word).map(t => t.rect);
  checkProgression(page,word,boxes);
  assert.throws(() => checkProgression({...page,vertical:false},word,boxes));
  for (const bad of [boxes.slice(1),boxes.slice(0,-1),[...boxes].reverse(),
    [boxes[0],boxes[0],boxes[2]], [boxes[0],{...boxes[1],width:0},boxes[2]]]) {
    assert.throws(() => checkProgression(page,word,bad));
  }
});
test('关闭脚本必须报告未测，不能用零错误替代', () => {
  const inert = {...page,scripts:false};
  const d = {...frame.diagnostics,script_errors:null};
  assert.throws(() => checkFrame({...frame,diagnostics:d},inert));
  delete d.console_errors;
  assert.throws(() => checkFrame(frame,inert));
  assert.throws(() => checkFrame({...frame,diagnostics:d},page));
  checkFrame({...frame,diagnostics:d},inert);
});
