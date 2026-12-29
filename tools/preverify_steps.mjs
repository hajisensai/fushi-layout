/** @typedef {{ code: number, note?: string, failedBeforeAbort?: boolean, retryable?: boolean }} StepOutcome */

/**
 * 其他道中止时，保留本步在中止前已确认的失败。
 * @param {StepOutcome} outcome @param {boolean} aborted @returns {'ok'|'FAIL'|'aborted'}
 */
export function stepResult({ code, failedBeforeAbort }, aborted) {
  if (code === 0) return 'ok';
  return aborted && !failedBeforeAbort ? 'aborted' : 'FAIL';
}

/**
 * 限并发检查整批文件。只计入中止前结束的失败，避免把被终止的检查当成语法错误。
 * @param {string[]} files @param {number} width
 * @param {(cmd: string, args: string[]) => Promise<number>} run
 * @param {() => boolean} isAborted @returns {Promise<StepOutcome>}
 */
export async function checkSyntax(files, width, run, isAborted) {
  let cursor = 0;
  let passed = 0;
  let failed = 0;
  let first = '';
  let launchError = '';
  /** @param {string} file @param {number} code @returns {void} */
  function recordExit(file, code) {
    if (code === 0) passed++;
    else if (!isAborted()) {
      if (!failed) first = file;
      failed++;
    }
  }
  /** @returns {Promise<void>} */
  const worker = async () => {
    while (!isAborted() && !launchError && cursor < files.length) {
      const file = files[cursor++];
      let code;
      try {
        code = await run(process.execPath, ['--check', file]);
      } catch (e) {
        // 避免 Promise.all 提前拒绝、关闭还在被其他检查使用的日志。
        if (!isAborted()) launchError ||= `启动 ${file} 失败：${e instanceof Error ? e.message : String(e)}`;
        return;
      }
      recordExit(file, code);
    }
  };
  await Promise.all(Array.from({ length: width }, worker));
  if (failed || launchError) {
    const detail = failed ? `已确认 ${failed} 个文件检查失败，首个 ${first}` : '';
    return { code: launchError ? 2 : 1, failedBeforeAbort: true, note: [detail, launchError].filter(Boolean).join('，') };
  }
  return { code: passed === files.length ? 0 : 1 };
}
