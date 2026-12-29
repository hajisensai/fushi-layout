import assert from 'node:assert/strict';
import { test } from 'node:test';
import { nodeWorktreeFiles } from './preverify_node_files.mjs';

test('本地 Node 预检只补充明确范围内的新文件，语法和单测共用在盘清单', () => {
  const tracked = ['tools/deleted.test.mjs', 'conformance/reference/已有 集.test.mjs', 'tools/renamed-old.test.mjs'];
  const fresh = [
    'tools/renamed new.test.mjs', 'tools/new.mjs', 'tools/real.browser.test.mjs',
    'conformance/hosts/reader/read.test.mjs', 'crates/fl_engine/scripts/check.test.mjs',
    'conformance/hosts/fushi/local.test.mjs',
    'bindings/flutter/native/mobile.test.mjs', 'conformance/reference/feature.test.mjs',
    'conformance/hosts/corpus/summary.test.mjs', 'conformance/hosts/srs/card.test.mjs',
    'conformance/hosts/device/windows/report.test.mjs',
  ];
  const files = nodeWorktreeFiles((args) => {
    if (!args.includes('--others')) {
      assert.deepEqual(args, ['ls-files', '*.mjs']);
      return tracked;
    }
    for (const flag of ['--exclude-standard', '--exclude=target/', '--exclude=node_modules/']) assert.ok(args.includes(flag));
    assert.deepEqual(args.filter((a) => a.startsWith(':(glob)')).sort(), [
      ':(glob)bindings/flutter/native/*.mjs', ':(glob)conformance/hosts/corpus/*.mjs',
      ':(glob)conformance/hosts/device/*.mjs', ':(glob)conformance/hosts/device/windows/*.mjs',
      ':(glob)conformance/hosts/fushi/*.mjs', ':(glob)conformance/hosts/reader/*.mjs',
      ':(glob)conformance/hosts/srs/*.mjs', ':(glob)conformance/reference/*.mjs',
      ':(glob)crates/fl_engine/scripts/*.mjs', ':(glob)tools/*.mjs',
    ]);
    return [...fresh, 'tools/.hidden.test.mjs', 'tools/scratch/demo.test.mjs', 'docs/personal.test.mjs'];
  }, (f) => f !== tracked[0] && f !== tracked[2]);
  assert.deepEqual(files.mjs, [tracked[1], ...fresh]);
  assert.deepEqual(files.tests, [tracked[1], fresh[0], fresh[3], fresh[4], ...fresh.slice(6)]);
});

test('排除生成目录和非普通文件，去重后保留已跟踪的其他项目单测', () => {
  const current = 'conformance/hosts/corpus/report.test.mjs';
  const files = nodeWorktreeFiles((args) => args.includes('--others') ? [] : [
    current, current, 'tools/node_modules/pkg/test.test.mjs', 'target/generated.test.mjs', 'tools/link.test.mjs',
  ], (f) => f !== 'tools/link.test.mjs');
  assert.deepEqual(files, { mjs: [current], tests: [current] });
});

test('没有任何普通单测时拒绝让 node --test 隐式发现其他文件', () => {
  assert.throws(() => nodeWorktreeFiles(() => ['tools/real.browser.test.mjs'], () => true), /没有.*Node 单测/);
});
