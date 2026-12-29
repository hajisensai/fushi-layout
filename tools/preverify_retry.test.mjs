import assert from 'node:assert/strict';
import { appendFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { nextRetryOffset } from './preverify_retry.mjs';

/** @param {import('node:test').TestContext} t @returns {string} */
function logPath(t) {
  const dir = mkdtempSync(join(tmpdir(), 'preverify-retry-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return join(dir, 'step.log');
}

test('前轮网络错误不能触发本轮确定性失败或无输出失败的重试', (t) => {
  const file = logPath(t);
  const first = '连接中断 ECONNRESET\r\n';
  writeFileSync(file, first);
  const start = nextRetryOffset(file, 0);
  assert.equal(start, Buffer.byteLength(first));
  assert.equal(nextRetryOffset(file, start), null);
  const second = 'error[E0308] 类型不匹配\n';
  appendFileSync(file, second);
  assert.equal(nextRetryOffset(file, start), null);
  assert.equal(readFileSync(file, 'utf8'), first + second);
});

test('连续网络错误逐轮重试，中文和缺少末尾换行不影响边界', (t) => {
  const file = logPath(t);
  const first = '首次超时 ETIMEDOUT';
  const second = 'EAI_AGAIN';
  writeFileSync(file, first);
  const start = nextRetryOffset(file, 0);
  assert.equal(start, Buffer.byteLength(first));
  appendFileSync(file, second);
  const next = nextRetryOffset(file, start);
  assert.equal(next, Buffer.byteLength(first + second));
  appendFileSync(file, '断言失败');
  assert.equal(nextRetryOffset(file, next), null);
});

test('仍只认末尾 80 行，缺失的日志不触发重试', (t) => {
  const file = logPath(t);
  assert.equal(nextRetryOffset(file, 0), null);
  writeFileSync(file, 'TLS\n' + 'x\n'.repeat(78) + 'end');
  assert.notEqual(nextRetryOffset(file, 0), null);
  appendFileSync(file, '\nend');
  assert.equal(nextRetryOffset(file, 0), null);
});

test('命令路径不构成网络故障，新的网关错误可以单独触发重试', (t) => {
  const file = logPath(t);
  const command = '$ /work/network/bin/cargo test --locked -p ssl-test\n';
  writeFileSync(file, command + '断言失败\n');
  assert.equal(nextRetryOffset(file, 0), null);
  const text = command + 'HTTP 502: Bad Gateway\n';
  writeFileSync(file, text);
  assert.equal(nextRetryOffset(file, 0), Buffer.byteLength(text));
  appendFileSync(file, command + 'HTTP 404: Not Found\n');
  assert.equal(nextRetryOffset(file, Buffer.byteLength(text)), null);
});

test('连接与下载错误均可重试，网关状态码须完整且命令行不能触发重试', (t) => {
  const file = logPath(t);
  for (const message of [
    'TLS', 'SSL', 'Handshake', 'timed out', 'timeout', 'connection reset', 'Connection refused',
    'connection closed', 'could not resolve', 'network', 'ECONNRESET', 'ETIMEDOUT', 'EAI_AGAIN',
    'failed to download', 'spurious', 'HTTP 502', 'http\t503', 'HTTP  504: gateway error',
  ]) {
    const line = '错误：' + message;
    writeFileSync(file, line);
    assert.equal(nextRetryOffset(file, 0), Buffer.byteLength(line), message);
  }
  for (const line of ['HTTP 500', 'HTTP 501', 'HTTP 5041', 'HTTP 502x', '$ echo HTTP 503', '$ echo failed to download']) {
    writeFileSync(file, line);
    assert.equal(nextRetryOffset(file, 0), null, line);
  }
});
