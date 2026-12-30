import {test} from 'node:test';
import assert from 'node:assert/strict';
import {verifyBatchRows, verifyCriticalReplay, verifyRun} from './verify_typography_run.mjs';

const l2 = {level:'L2',group:'smoke',id:'b',variant:'v',pass:false,failedPixels:7};
const l3 = {level:'L3',group:'wpt',id:'a',variant:'v',pass:true,failedPixels:0};
const diagnostic = {level:'L2',group:'smoke',case_id:'b',variant:'v',failed_pixels:7};
const r = {ok:false, fatal_errors:[], missing:[], blocking_total:1, blocking_passed:0,
  passed_checks:[],regressions:[diagnostic],unpassed_entries:[],
  unpassed_total:0,unpassed_now_passing:0,unpassed_still_failing:0};
const c = {complete:true, failures:[], scope:{matrix:'core',glyphMetrics:'exact',variants:['v']},
  results:[l2,l3]};
const base = {cells:{x:{total:1,pass:1}}};
const check = (status=1, report=r, run=c, actual={cells:{x:{total:1,pass:0}}}) =>
  verifyRun(status, report, run, base, actual, [{id:'a'}]);

test('清单换成更短或同数量的旧版时，即使已报告项全能逐行对应，也要拦住实际自绘回退', () => {
  const current = {...r, blocking_total: 2, regressions: [diagnostic,
    {level: 'L3', group: 'wpt', case_id: 'a', variant: 'v', failed_pixels: 1}]};
  const wrongPass = {level: 'L3', group: 'wpt', case_id: 'other', variant: 'v'};
  const sameCount = {...r, blocking_total: 2, blocking_passed: 1, passed_checks: [wrongPass]};
  const replay = {status: 1, stdout: Buffer.from(JSON.stringify(current))};
  for (const old of [r, sameCount]) {
    assert.throws(() => verifyCriticalReplay(1, old, replay), /重算结果不符/);
  }
  // 单列追踪项、升级候选与分类计数随登记变化时同样不得沿用旧报告。
  for (const mismatch of [{categories: []}, {promotion_candidates: ['b']}, {unpassed_total: 1}]) {
    assert.throws(() => verifyCriticalReplay(1, {...current, ...mismatch}, replay), /重算结果不符/);
  }
});

test('重算的实际差异允许进入后续判定，退出码矛盾、断管与损坏输出均不能放行', () => {
  const replay = {status: 1, stdout: Buffer.from(JSON.stringify(r, null, 2))};
  assert.doesNotThrow(() => verifyCriticalReplay(1, structuredClone(r), replay));
  const passed = {...r, ok:true, blocking_passed:1, regressions:[],
    passed_checks:[{level:'L3',group:'wpt',case_id:'a',variant:'v'}]};
  assert.doesNotThrow(() => verifyCriticalReplay(0, passed, {status:0, stdout:Buffer.from(JSON.stringify(passed))}));
  for (const change of [{status: 0}, {status: 2}, {status: null, signal:'SIGTERM'}, {error: new Error('EPIPE')},
    {stdout: Buffer.from('{')}, {stdout: Buffer.from([0xff])}]) {
    assert.throws(() => verifyCriticalReplay(1, r, {...replay, ...change}));
  }
  assert.throws(() => verifyCriticalReplay(2, r, {...replay, status: 2}));
});

test('单独重放时逐项核对初始态失败，不把回归页、交互步骤或像素差异算入批量分母', () => {
  const row = {level:'L1', group:'smoke', id:'smoke/a.html', variant:'v', pass:false};
  const first = {case_id:row.id, variant:'v', passed:false};
  const second = {...first, variant:'w'};
  const summary = {'L1/smoke': {total:3, pass:1}, 'L1/regression': {total:1, pass:0},
    'L1/interaction': {total:1, pass:0}, 'L2/smoke': {total:1, pass:0}, 'L3/wpt': {total:1, pass:1}};
  const checks = {summary, results:[row, {...row, variant:'w'}, {...row, id:'smoke/b.html', pass:true},
    {...row, group:'regression', id:'a.html'}, {...row, group:'interaction', variant:'v-step1'}, l2,l3]};
  const batch = {case_errors:[], total_runs:3, failed_runs:2, passed_runs:1, failures:[second, first]};
  assert.doesNotThrow(() => verifyBatchRows(checks, batch));
  for (const wrong of [first, {...second, case_id:'smoke/b.html'}, {...second, variant:'v-step1'},
    {...second, passed:true}, {...second, error:'failed'}]) {
    assert.throws(() => verifyBatchRows(checks, {...batch, failures:[first, wrong]}), /失败项不符/);
  }
  for (const change of [{total_runs:4}, {passed_runs:0}, {failed_runs:1}, {case_errors:['error']}]) {
    assert.throws(() => verifyBatchRows(checks, {...batch,...change}));
  }
  assert.throws(() => verifyBatchRows({...checks, summary:{}},batch), /分组汇总/);
});

test('出版验收区分 Chrome 诊断、自绘回归、漏跑和工具错误', () => {
  assert.equal(check(), 1);
  assert.throws(() => check(2));
  assert.throws(() => check(1,{...r,regressions:[{level:'L3'}]}), /关键自绘回归/);
  assert.throws(() => check(1,{...r,missing:['a']}));
  assert.throws(() => check(1,r,{...c,results:[l2]}), /漏跑自绘用例/);
  assert.throws(() => check(1,r,{...c,failures:['a']}));
  assert.throws(() => check(1,r,c,{cells:{}}));
});

test('历史 L2 差异必须对应本次同组、同用例、同组合的失败像素数', () => {
  for (const changed of [{group:'dict'}, {id:'c'}, {variant:'w'}, {failedPixels:8},
    {pass:true,failedPixels:0}]) {
    const results = [{...l2,...changed},l3];
    assert.throws(() => check(1,r,{...c,results}), /L2 差异与本次检查不一致/);
  }
  assert.throws(() => check(1,r,{...c,results:[l2,l2,l3]}), /重复的关键检查/);
  const twice = {...r,blocking_total:2,regressions:[diagnostic,diagnostic]};
  assert.throws(() => check(1,twice), /L2 差异与本次检查不一致/);
});

test('单列追踪项按同一用例累计，允许部分组合和清单外差异，禁止复用相同结果', () => {
  const entry = {level:'L2',group:'smoke',case_id:'b',total_variants:1,
    passed_variants:0,failed_variants:1,missing_variants:0,pixels_by_variant:{w:7},promotion_ready:false};
  const run = {...c,scope:{...c.scope,variants:['v','w','x']},
    results:[l2,l3,{...l2,variant:'w'},{...l3,variant:'w'},
      {...l2,variant:'x',pass:true,failedPixels:0},{...l3,variant:'x'}]};
  const report = {...r,unpassed_entries:[entry],unpassed_total:1,unpassed_still_failing:1};
  assert.equal(check(1,report,run), 1);
  const mismatch = /单列追踪项与本次检查不一致/;
  assert.throws(() => check(1,report), mismatch);
  assert.throws(() => check(1,{...r,unpassed_entries:[entry,entry]},run), mismatch);
  const passed = {...entry,passed_variants:1,failed_variants:0,pixels_by_variant:{x:0},promotion_ready:true};
  const both = {...report,unpassed_entries:[entry,passed],unpassed_total:2,unpassed_now_passing:1};
  assert.equal(check(1,both,run), 1);
  // 对调两项所在的组合后，旧版按用例累计的通过和失败总数仍相符。
  const swapped = [{...entry,pixels_by_variant:{x:7}},{...passed,pixels_by_variant:{w:0}}];
  assert.throws(() => check(1,{...both,unpassed_entries:swapped},run), mismatch);
  for (const change of [{total_variants:2},{passed_variants:1},{failed_variants:-1},
    {missing_variants:1},{pixels_by_variant:{w:8}},{promotion_ready:true}]) {
    assert.throws(() => check(1,{...report,unpassed_entries:[{...entry,...change}]},run));
  }
  assert.throws(() => check(1,{...report,unpassed_entries:[]},run));
});

test('拒绝把旧的通过报告配给同时缩减范围与结果的检查', () => {
  const entry = {level:'L3',group:'wpt',case_id:'a',total_variants:2,
    passed_variants:2,failed_variants:0,missing_variants:0,pixels_by_variant:{v:0,w:0},promotion_ready:true};
  const report = {...r,ok:true,blocking_passed:1,regressions:[],unpassed_entries:[entry],
    passed_checks:[{level:'L2',group:'smoke',case_id:'b',variant:'v'}],unpassed_total:2,unpassed_now_passing:2};
  const run = {...c,results:[{...l2,pass:true,failedPixels:0},l3]};
  assert.throws(() => check(0,report,run), /单列追踪项与本次检查不一致/);
  assert.equal(check(0,report,{...run,scope:{...run.scope,variants:['v','w']},
    results:[...run.results,{...l3,variant:'w'}]}), 0);
});

test('全通过的旧报告不能顶替漏跑、同名错组、真实回退或重复的零差异记录', () => {
  const row = {level:'L2',group:'smoke',case_id:'b',variant:'v'};
  const report = {...r,ok:true,blocking_passed:1,regressions:[],passed_checks:[row]};
  const pass = {...l2,pass:true,failedPixels:0};
  const run = {...c,results:[pass,l3]};
  assert.equal(check(0,report,run), 0);
  for (const results of [[l3],[l2,l3],[{...pass,group:'dict'},l3],[pass,{...l3,group:'smoke'}],
    [pass,{...l3,id:['a']}],[pass,{...l3,variant:['v']}],[pass,l3,{...l2,id:'other',failedPixels:0}]]) {
    assert.throws(() => check(0,report,{...run,results}));
  }
  assert.throws(() => check(0,{...report,passed_checks:undefined},run), /通过项缺少明细/);
  assert.throws(() => check(0,{...report,blocking_total:200,blocking_passed:200},run), /通过项数量不符/);
  assert.throws(() => check(0,{...report,blocking_total:2,blocking_passed:2,passed_checks:[row,row]},run),
    /关键通过项与本次检查不一致/);
  assert.throws(() => check(0,report,{...run,scope:{...c.scope,variants:['v','v']}}), /核心组合重复/);
});
