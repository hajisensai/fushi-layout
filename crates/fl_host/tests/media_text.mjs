// 只向 Chrome 传入查询原文。独立采集设备能力，逐条比较规范化文本和命中结果。
import { readFileSync } from 'node:fs';
import { Cdp, applyReferenceMedia, closeBrowser, createPageTarget, launch } from '../../../conformance/reference/extract.mjs';
import { POINTER_EXPRESSION } from '../../../conformance/reference/pointers.mjs';

const queries = readFileSync(new URL('./media_queries.json', import.meta.url), 'utf8');
const browser = await launch(process.env.FL_CHROME, 30000);
let cdp;
try {
  cdp = await Cdp.connect(browser.transport, 30000);
  const targetId = await createPageTarget(cdp);
  const { sessionId } = await cdp.send('Target.attachToTarget', { targetId, flatten: true });
  async function evaluate(expression) {
    const reply = await cdp.send('Runtime.evaluate', { expression, returnByValue: true }, sessionId);
    if (reply.exceptionDetails) throw new Error(reply.exceptionDetails.text);
    return reply.result.value;
  }
  await cdp.send('Emulation.setDeviceMetricsOverride', {
    width: 800, height: 600, deviceScaleFactor: 1, mobile: false,
  }, sessionId);
  await applyReferenceMedia(cdp, sessionId);
  const pointers = await evaluate(POINTER_EXPRESSION);
  const results = await evaluate(`(${queries}).map(q => {
    const list = matchMedia(q);
    return encodeURIComponent(JSON.stringify([list.media, list.matches]));
  })`);
  process.stdout.write(JSON.stringify({ pointers: pointers === 'none' ? [] : pointers.split(','), results }));
} finally {
  await closeBrowser(cdp, browser);
}
