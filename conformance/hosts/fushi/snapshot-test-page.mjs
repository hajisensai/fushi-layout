import { rmSync } from 'node:fs';
import { Cdp, createPageTarget, evaluateString, launch } from '../../reference/extract.mjs';
import { freezeDocument } from './snapshot.mjs';

/**
 * 为快照回放测试启动独立的浏览器页面。
 * @param {import('node:test').TestContext} t
 * @param {string} chrome
 */
export async function openSnapshotTestPage(t, chrome) {
  const { transport, proc, profile } = await launch(chrome, 30000);
  /** @type {Cdp | undefined} */
  let cdp;
  t.after(async () => {
    cdp?.ws.close();
    proc.kill();
    if (proc.exitCode === null && proc.signalCode === null) await new Promise((resolve) => proc.once('exit', resolve));
    try { rmSync(profile, { recursive: true, force: true }); } catch { /* Windows 子进程可能尚未释放目录。 */ }
  });
  const session = await Cdp.connect(transport, 30000);
  cdp = session;
  const targetId = await createPageTarget(session);
  const { sessionId } = await session.send('Target.attachToTarget', { targetId, flatten: true });
  const ev = (/** @type {string} */ js) => evaluateString(session, sessionId, js);
  const mount = (/** @type {string} */ html) => ev('document.open(); document.write(' + JSON.stringify(html) + '); document.close(); "ok"');
  const freeze = () => ev('(' + freezeDocument.toString() + ')({}, "", [], false, "data-fl-matrix-layer-order")');
  return { ev, mount, freeze };
}
