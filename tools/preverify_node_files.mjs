import { posix } from 'node:path';

// 对照 ci.yml 的通配符，只补充这些目录的直接子文件。
// fushi 目录按 *.mjs 检查语法，单测由 CI 点名，不能自动执行新增的本机脚本。
const TEST_DIRS = new Set([
  'tools', 'bindings/flutter/native', 'crates/fl_engine/scripts', 'conformance/reference',
  'conformance/hosts/reader', 'conformance/hosts/corpus', 'conformance/hosts/srs', 'conformance/hosts/device/windows',
]);
const SYNTAX_DIRS = new Set([...TEST_DIRS, 'conformance/hosts/fushi', 'conformance/hosts/device']);

/**
 * 保留已跟踪的项目脚本，按工作区现状补充未忽略的新文件并排除删除项。
 * @param {(args: string[]) => string[]} gitList
 * @param {(file: string) => boolean} isFile
 * @returns {{ mjs: string[], tests: string[] }}
 */
export function nodeWorktreeFiles(gitList, isFile) {
  const tracked = new Set(gitList(['ls-files', '*.mjs']));
  const added = gitList(['ls-files', '--others', '--exclude-standard', '--exclude=target/', '--exclude=node_modules/',
    ...Array.from(SYNTAX_DIRS, (d) => `:(glob)${d}/*.mjs`),
  ])
    .filter((f) => SYNTAX_DIRS.has(posix.dirname(f)) && !posix.basename(f).startsWith('.'));
  const mjs = [...new Set([...tracked, ...added])].filter((f) =>
    !/(^|\/)(target|node_modules)\//.test(f) && isFile(f));
  // 真浏览器测试需要锁定的 Chrome / WebKit 宿主，留给 CI 的 reference / webkit-host 作业。
  const tests = mjs.filter((f) => f.endsWith('.test.mjs') && !f.endsWith('.browser.test.mjs')
    && (tracked.has(f) || TEST_DIRS.has(posix.dirname(f))));
  // 空清单会让 node --test 自动搜索工作区，包括本次未选中的测试。
  if (!tests.length) throw new Error('没有可运行的 Node 单测，请检查工作区文件');
  return { mjs, tests };
}
