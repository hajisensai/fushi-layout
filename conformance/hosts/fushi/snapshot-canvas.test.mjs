import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { test } from 'node:test';
import { EXTRACT_JS } from '../../reference/extract.mjs';
import { accountForCanvas } from './engine.mjs';
import { openSnapshotTestPage } from './snapshot-test-page.mjs';
import { monitorCanvas, observeCanvas } from './snapshot.mjs';

const chrome = process.env.CHROME ?? '';

test('画布状态不能被相同 L1 或表格行组豁免掩盖，无观察记录时保持原判定', () => {
  for (const fidelity of /** @type {const} */ (['exact', 'table-rowgroup', 'mismatch'])) {
    const result = { fidelity, fidelityKinds: { box_rect: 1 } };
    accountForCanvas(result);
    accountForCanvas(result, false);
    assert.equal(result.fidelity, fidelity);
    accountForCanvas(result, true);
    assert.equal(result.fidelity, 'mismatch');
    assert.deepEqual(result.fidelityKinds, { box_rect: 1, canvas_context: 1 });
  }
});

test('默认画布无观察记录，取得上下文或清空后仍保守计入', {
  skip: !existsSync(chrome) && '需要 CHROME',
}, async (t) => {
  const { ev, mount, freeze } = await openSnapshotTestPage(t, chrome);
  await mount('<!doctype html><script>(' + observeCanvas.toString() + ')()</script>' +
    '<canvas width="8" height="8"></canvas>');
  const observed = () => ev('String(window.__flCanvasContextObserved)');
  const pixel = () => ev('ctx.getImageData(0, 0, 1, 1).data.join(",")');
  const geometry = await ev(EXTRACT_JS);
  assert.equal(await observed(), 'false');
  assert.equal(await ev('const canvas = document.querySelector("canvas"); String(canvas.getContext("unknown"))'), 'null');
  assert.equal(await observed(), 'false');
  await ev('const ctx = canvas.getContext("2d"); "ok"');
  assert.equal(await observed(), 'true');
  assert.equal(await pixel(), '0,0,0,0');
  await ev('ctx.fillStyle = "red"; ctx.fillRect(0, 0, 8, 8); "ok"');
  assert.equal(await pixel(), '255,0,0,255');
  assert.equal(await ev(EXTRACT_JS), geometry);
  assert.equal(await ev('String(canvas.getContext("2d") === ctx)'), 'true');
  const staticHtml = await freeze();
  assert.doesNotMatch(staticHtml, /__flCanvasContextObserved|data:image/);
  await ev('ctx.clearRect(0, 0, 8, 8); "ok"');
  assert.equal(await pixel(), '0,0,0,0');
  assert.equal(await observed(), 'true');
  await ev('canvas.remove(); "ok"');
  assert.equal(await observed(), 'false');
  await mount(staticHtml);
  assert.equal(await ev(EXTRACT_JS), geometry);
  assert.equal(await ev('document.querySelector("canvas").getContext("2d").getImageData(0,0,1,1).data.join(",")'), '0,0,0,0');
});

test('移交到离屏前不锁定空画布，移交成功才产生观察记录', {
  skip: !existsSync(chrome) && '需要 CHROME',
}, async (t) => {
  const { ev, mount } = await openSnapshotTestPage(t, chrome);
  await mount('<!doctype html><script>(' + observeCanvas.toString() + ')()</script><canvas></canvas>');
  const observed = () => ev('String(window.__flCanvasContextObserved)');
  assert.equal(await observed(), 'false');
  assert.equal(await ev('const canvas = document.querySelector("canvas"); String(canvas.transferControlToOffscreen() instanceof OffscreenCanvas)'), 'true');
  assert.equal(await observed(), 'true');
  assert.equal(await ev('try { canvas.transferControlToOffscreen(); } catch (error) { error.name; }'), 'InvalidStateError');
});

test('缺少画布观察环境或布尔结果时拒绝将其解释为无观察记录', async () => {
  /** @type {(event: { context: { id: number, auxData: { frameId: string, isDefault: boolean } } }) => void} */
  let contextCreated = () => {};
  /** @type {boolean | undefined} */
  let value;
  let stopped = false;
  const cdp = /** @type {import('../../reference/extract.mjs').Cdp} */ (/** @type {unknown} */ ({
    on(event, session, callback) {
      assert.equal(event, 'Runtime.executionContextCreated');
      assert.equal(session, 'session');
      contextCreated = callback;
      return () => { stopped = true; };
    },
    async send(method, params, session) {
      assert.equal(session, 'session');
      if (method === 'Page.addScriptToEvaluateOnNewDocument') {
        assert.match(params.source, /observeCanvas/);
        return {};
      }
      assert.equal(method, 'Runtime.evaluate');
      assert.equal(params.contextId, 2);
      return { result: { value } };
    },
  }));
  const monitor = await monitorCanvas(cdp, 'session');
  contextCreated({ context: { id: 1, auxData: { frameId: 'child', isDefault: false } } });
  await assert.rejects(monitor.hasObservedContext('child'), /缺少画布所在/);
  contextCreated({ context: { id: 2, auxData: { frameId: 'child', isDefault: true } } });
  await assert.rejects(monitor.hasObservedContext('child'), /未能取得宿主画布观察记录/);
  value = false;
  assert.equal(await monitor.hasObservedContext('child'), false);
  value = true;
  assert.equal(await monitor.hasObservedContext('child'), true);
  monitor.stop();
  assert.equal(stopped, true);
});
