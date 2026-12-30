// 真浏览器用例在本机单独跑时允许因缺依赖跳过。正式验收中，每个文件都须有实测结果。
import { resolve } from 'node:path';
import { run } from 'node:test';
import { spec } from 'node:test/reporters';

const files = process.argv.slice(2).map((file) => resolve(file));
const pending = new Set(files);
if (!files.length || pending.size !== files.length) throw new Error('浏览器测试清单为空或包含重复文件');

// 逐文件串行运行，避免多个 Chromium 进程争用同一台机器时干扰取样。
const tests = run({ files, concurrency: 1 });
// 整组跳过（describe.skip / todo）不计入汇总的用例数，只在该组自己的事件里带标记。
/** @param {{name: string, file?: string, skip?: string | boolean, todo?: string | boolean}} event */
function rejectSkipped({ name, file, skip, todo }) {
  if (skip === undefined && todo === undefined) return;
  console.error('浏览器测试被跳过或标为待办', file, name);
  process.exitCode = 1;
}
tests.on('test:pass', rejectSkipped);
tests.on('test:fail', () => { process.exitCode = 1; });
tests.on('test:summary', ({ file, counts, success }) => {
  if (!file) return;
  if (!pending.delete(resolve(file)) || !success || !counts.tests || counts.passed !== counts.tests) {
    console.error('浏览器测试未全部执行并通过', file, counts);
    process.exitCode = 1;
  }
});
tests.on('end', () => {
  if (pending.size) {
    console.error('缺少浏览器测试结果', [...pending]);
    process.exitCode = 1;
  }
});
tests.compose(spec).pipe(process.stdout);
