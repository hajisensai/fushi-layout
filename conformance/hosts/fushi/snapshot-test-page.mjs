import { Cdp, closeBrowser, createPageTarget, evaluateString, launch } from '../../reference/extract.mjs';
import { freezeDocument } from './snapshot.mjs';

/**
 * 为快照回放测试启动独立的浏览器页面。
 * @param {import('node:test').TestContext} t
 * @param {string} chrome
 */
export async function openSnapshotTestPage(t, chrome) {
  const browser = await launch(chrome, 30000);
  /** @type {Cdp | undefined} */
  let cdp;
  t.after(() => closeBrowser(cdp, browser));
  const session = await Cdp.connect(browser.transport, 30000);
  cdp = session;
  const targetId = await createPageTarget(session);
  const { sessionId } = await session.send('Target.attachToTarget', { targetId, flatten: true });
  const ev = (/** @type {string} */ js) => evaluateString(session, sessionId, js);
  const mount = (/** @type {string} */ html) => ev('document.open(); document.write(' + JSON.stringify(html) + '); document.close(); "ok"');
  const freeze = () => ev('(' + freezeDocument.toString() + ')({}, "", [], false, "data-fl-matrix-layer-order")');
  return { ev, mount, freeze };
}
