// CHROME=<无头 Chromium> node --test conformance/hosts/reader/font_imports.browser.test.mjs
import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { pathToFileURL } from 'node:url';

import { Cdp, closeBrowser, createPageTarget, evaluateString, launch, navigateAndWaitLoad, waitEmulatedMetrics } from '../../reference/extract.mjs';
import { ACTIVE_IMPORTS_JS, parseActiveImports } from './font_imports.mjs';
import { buildDiag } from './host.mjs';

const chrome = process.env.CHROME ?? '';
const skip = !chrome || !existsSync(chrome) ? '未设置无头 Chromium 路径 CHROME' : false;

test('诊断只改当前视口生效的外链、内联和导入，导入条件由浏览器计算', { skip }, async (t) => {
  const book = mkdtempSync(join(tmpdir(), 'fl-reader-active-'));
  t.after(() => rmSync(book, { recursive: true, force: true }));
  const page = join(book, 'ch.html');
  const missing = '@font-face{font-family:M;src:url(absent.ttf)}';
  const printOnly = '<link rel="stylesheet" href="print.css" media="print">' +
    '<link rel="stylesheet" href="outer.css" media="print"><style media="print">' + missing + '</style>';
  writeFileSync(page, '<!doctype html><link rel="stylesheet" href="outer.css">' +
    printOnly + '<style>@import "inline.css" supports(display:grid);</style><p>文</p>');
  writeFileSync(join(book, 'outer.css'),
    '@import "wide.css" (min-width:600px);@import "narrow.css" (max-width:599px);@import "unsupported.css" supports(display:unknown);');
  for (const name of ['wide', 'narrow', 'unsupported', 'inline', 'print']) {
    writeFileSync(join(book, name + '.css'), missing + 'p{color:red}');
  }
  const browser = await launch(chrome, 30000);
  /** @type {Cdp | undefined} */
  let cdp;
  try {
    cdp = await Cdp.connect(browser.transport, 30000);
    const targetId = await createPageTarget(cdp);
    const { sessionId: sid } = await cdp.send('Target.attachToTarget', { targetId, flatten: true });
    await cdp.send('Page.enable', {}, sid);
    for (const width of [800, 360]) {
      const [enabled, disabled] = width === 800 ? ['wide', 'narrow'] : ['narrow', 'wide'];
      await cdp.send('Emulation.setDeviceMetricsOverride', { width, height: 640, deviceScaleFactor: 1, mobile: false }, sid);
      await waitEmulatedMetrics(cdp, sid, { vw: width, vh: 640, dpr: 1, mobile: false });
      await navigateAndWaitLoad(cdp, sid, pathToFileURL(page).href);
      const active = parseActiveImports(await evaluateString(cdp, sid, ACTIVE_IMPORTS_JS));
      const diag = buildDiag(page, String(enabled), book, active);
      assert.ok(diag);
      assert.deepEqual(diag.problems, { missing: 2 });
      const html = readFileSync(diag.file, 'utf8');
      assert.ok(html.includes(printOnly));
      assert.ok(html.includes('inline.fl-diag.' + enabled + '.css'));
      const css = readFileSync(join(book, 'outer.fl-diag.' + enabled + '.css'), 'utf8');
      assert.ok(css.includes(enabled + '.fl-diag.' + enabled + '.css'));
      assert.ok(css.includes('"' + disabled + '.css"') && css.includes('"unsupported.css"'));
    }
    await cdp.send('Target.closeTarget', { targetId });
  } finally {
    await closeBrowser(cdp, browser);
  }
});
