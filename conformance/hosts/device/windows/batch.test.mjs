import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { linkSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { batchName, checkBuild, checkReceipt, fingerprint, plan, readFile, recompute, rowsFrom, samples, sha, writeNew } from './batch.mjs';
import { makeManifest, verifyInputs } from './scenarios.mjs';
import { assertCompleted, failureRecord, main, runtimeEnvironment } from './run.mjs';

test('两端共用六类、三主题、两排向的固定内容，脚本只在交互项授权', () => {
  const manifest = makeManifest();
  assert.equal(samples.length, 36);
  assert.equal(new Set(samples.map(c => c.html)).size, 36);
  assert.equal(samples.reduce((sum, c) => sum + c.steps.length, 0), 4362);
  for (const c of samples) {
    const reader = c.item === 'reader';
    const script = c.html.match(/<script>([\s\S]+)<\/script>/)?.[1];
    assert.equal(Boolean(script), ['popup','srs'].includes(c.item));
    if (script) {
      const hash = createHash('sha256').update(script).digest('base64');
      assert.ok(c.html.includes(`script-src 'sha256-${hash}'`));
    } else assert.ok(c.html.includes("script-src 'none'"));
    assert.equal(c.units, reader ? 1488 : 60);
    assert.equal(c.steps.length, reader ? 122 : 121);
    assert.equal(c.steps.filter(s => s.op === 'load').length, 31);
    assert.equal(c.steps.filter(s => s.op === 'page').length, reader ? 31 : 0);
    assert.equal(c.steps.filter(s => s.stage === 'turn').length, 30);
  }
  const bytes = Buffer.from(JSON.stringify(manifest));
  assert.equal(sha(bytes), fingerprint);
  assert.throws(() => verifyInputs(bytes, Buffer.alloc(0)), /字体/);
  manifest.cases.at(-1).script += ' ';
  assert.throws(() => verifyInputs(Buffer.from(JSON.stringify(manifest)), Buffer.alloc(0)), /清单/);
});

test('轮次按端点交替，每次启动只绑定一个新的记录文件', () => {
  const jobs = plan(2);
  assert.equal(jobs.length, 144);
  assert.equal(new Set(jobs.map(j => j.file)).size, 144);
  assert.deepEqual(jobs.slice(0, 2).map(j => j.backend), ['flutter','webview2']);
  assert.deepEqual(jobs.slice(72, 74).map(j => j.backend), ['webview2','flutter']);
  const bytes = Buffer.from('{"result":1}\r\n');
  assert.deepEqual(rowsFrom(bytes), [{result:1}]);
  const seen = new Set();
  const receipt = { file:jobs[0].file, pid:10, sha256:sha(bytes) };
  checkReceipt(receipt, jobs[0].file, bytes, seen);
  assert.throws(() => checkReceipt(receipt, jobs[0].file, bytes, seen), /重复/);
  assert.throws(() => checkReceipt(receipt, jobs[1].file, bytes, new Set()), /不匹配/);
  assert.throws(() => checkReceipt(receipt, jobs[0].file, Buffer.from('{}\n'), new Set()), /不匹配/);
  assert.throws(() => rowsFrom(Buffer.from('{}')), /末行/);
  assert.throws(() => rowsFrom(Buffer.from([255, 10])));
});

test('末帧后退出异常仍然终止批次，保存失败进程与有界的本地诊断', () => {
  const done = { status:0, pid:3, signal:null, stderr:Buffer.alloc(0) };
  assert.doesNotThrow(() => assertCompleted(done));
  for (const invalid of [{ pid:0 }, { status:null }, { signal:'SIGTERM' }, { error:new Error('launch') }]) {
    assert.throws(() => assertCompleted({ ...done, ...invalid }), /未正常退出/);
  }
  const stderr = Buffer.from('x'.repeat(32768) + '关闭期间未收到进程退出通知');
  const file = plan(2)[90].file;
  const timeout = Object.assign(new Error('timeout'), { code:'ETIMEDOUT' });
  assert.throws(() => assertCompleted({ ...done, error:timeout, status:null, stderr:null }), error => {
    const { process } = failureRecord(error, 90, file);
    assert.deepEqual(process, { pid:3, status:null, signal:null, code:'ETIMEDOUT', stderr:'' });
    return true;
  });
  assert.throws(() => assertCompleted({ ...done, status:2, stderr }), error => {
    const record = failureRecord(error, 90, file);
    assert.deepEqual([record.failed, record.completed, record.file], [true, 90, file]);
    assert.deepEqual([record.process.pid, record.process.status], [3, 2]);
    assert.equal(Buffer.byteLength(record.process.stderr), 16384);
    assert.match(record.process.stderr, /关闭期间未收到进程退出通知$/);
    assert.doesNotMatch(record.message, /进程退出通知/);
    return true;
  });
  assert.equal(failureRecord(new Error('结果校验出错'), 144, undefined).file, null);
});

test('运行参数限制在预定目录，子进程不接收外部程序和用户目录覆盖', () => {
  for (const bad of ['', '00', '-1', '1', '001', '1.5', '12/..', '../01', 'C:\\temp', null]) {
    assert.throws(() => batchName(bad));
  }
  assert.equal(batchName('02'), 'windows-host-02');
  for (const n of [0, 0.5, 21, Infinity, NaN]) assert.throws(() => plan(n));
  assert.throws(() => main(['run', '01', '0']));
  assert.throws(() => main(['report', '01', '2']));
  const env = runtimeEnvironment({
    SystemRoot:'C:\\Windows', PATH:'unrelated', WEBVIEW2_USER_DATA_FOLDER:'different',
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:'override', NODE_OPTIONS:'unknown', GH_TOKEN:'private',
  });
  assert.deepEqual(Object.keys(env).sort(), ['PATH','SystemRoot']);
  assert.ok(!env.PATH.includes('unrelated'));
  assert.throws(() => checkBuild({source:'0'.repeat(40), dirty:false}), /构建/);
});

test('中止、缺项、重复链接和替换摘要均不能生成报告，旧记录不被覆盖', (t) => {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'fl-win-ledger-')));
  t.after(() => rmSync(dir, { recursive:true, force:true }));
  const device = { schema:1, arch:'x64', manifest:fingerprint };
  writeNew(dir, 'device.json', device);
  assert.throws(() => writeNew(dir, 'device.json', {}));
  const bytes = readFile(dir, 'device.json');
  assert.deepEqual(JSON.parse(bytes.toString()), device);
  assert.throws(() => readFile(dir, 'device.json', 2));
  assert.throws(() => recompute(dir), /设备/);
  linkSync(join(dir, 'device.json'), join(dir, 'linked.json'));
  assert.throws(() => readFile(dir, 'device.json'));
  mkdirSync(join(dir, 'folder'));
  assert.throws(() => readFile(dir, 'folder'));
  writeFileSync(join(dir, 'failed.json'), '{}');
  assert.throws(() => recompute(dir), /中断/);
  assert.deepEqual(readFileSync(join(dir,'device.json')), bytes);
});
