import assert from 'node:assert/strict';
import { existsSync, rmSync } from 'node:fs';
import { test } from 'node:test';
import { Cdp, EXTRACT_JS, createPageTarget, evaluateString, launch } from '../../reference/extract.mjs';
import { freezeDocument } from './snapshot.mjs';

const chrome = process.env.CHROME ?? '';

/** @param {import('node:test').TestContext} t */
async function browserPage(t) {
  const { transport, proc, profile } = await launch(chrome, 30000);
  const cdp = await Cdp.connect(transport, 30000);
  t.after(async () => {
    cdp.ws.close();
    proc.kill();
    if (proc.exitCode === null && proc.signalCode === null) await new Promise((ok) => proc.once('exit', ok));
    try { rmSync(profile, { recursive: true, force: true }); } catch { /* Windows 子进程可能尚未释放目录。 */ }
  });
  const targetId = await createPageTarget(cdp);
  const { sessionId: sid } = await cdp.send('Target.attachToTarget', { targetId, flatten: true });
  const ev = (/** @type {string} */ js) => evaluateString(cdp, sid, js);
  const mount = (/** @type {string} */ html) => ev('document.open(); document.write(' + JSON.stringify(html) + '); document.close(); "ok"');
  const freeze = () => ev('(' + freezeDocument.toString() + ')({}, "", [], false, "data-fl-matrix-layer-order")');
  const lost = () => ev('String(window.__flFreezeStats.formStateLost)');
  return { ev, mount, freeze, lost };
}

test('快照保留选项实际状态和文本区首行，不保存实时输入', {
  skip: !existsSync(chrome) && '需要 CHROME',
}, async (t) => {
  const { ev, mount, freeze, lost } = await browserPage(t);
  const state = () => ev('JSON.stringify([...document.querySelectorAll("select")].map(s => ' +
    '[...s.selectedOptions].map(o => o.index)))');
  const implicit = '<select><optgroup disabled=""><option>A</option></optgroup><option>B</option></select>';
  await mount('<!doctype html><style>div{width:11px} select:has(.pick:checked)+div{width:83px}</style>' +
    '<select><optgroup label="G"><option selected>A</option><option class="pick">B</option></optgroup></select><div></div>' +
    '<select multiple><option selected>A</option><option>B</option><option>C</option></select>' +
    '<select size="3"><option selected>A</option><option>B</option></select>' + implicit +
    '<textarea>\n\nA &amp; B</textarea>');
  await ev('(() => { const [single, multi, list] = document.querySelectorAll("select");' +
    'single.selectedIndex = 1; multi.options[0].selected = false; multi.options[1].selected = true;' +
    'multi.options[2].selected = true; list.selectedIndex = -1; return "ok" })()');
  const expected = '[[1],[1,2],[],[1]]';
  assert.equal(await state(), expected);
  const before = await ev(EXTRACT_JS);
  const html = await freeze();
  assert.equal(await lost(), 'false');
  assert.equal(await state(), expected);
  assert.equal(await ev(EXTRACT_JS), before);
  await mount(html);
  assert.equal(await state(), expected);
  assert.ok(html.includes(implicit));
  assert.equal(await ev('document.querySelector("textarea").defaultValue'), '\nA & B');
  assert.equal(await ev(EXTRACT_JS), before);
  await freeze();
  assert.equal(await lost(), 'false');

  // 两种情况都能维持原有几何，但静态 HTML 不能同时表达原 DOM 和当前状态。
  await mount('<!doctype html><select><option>A</option></select>');
  await ev('document.querySelector("select").selectedIndex = -1; "ok"');
  await freeze();
  assert.equal(await lost(), 'true');
  await mount('<!doctype html><textarea>base</textarea><input type="password">');
  await ev('document.querySelector("textarea").value = "sample-edit";' +
    'document.querySelector("input").value = "sample-pass"; "ok"');
  const dirty = await freeze();
  assert.equal(await lost(), 'true');
  assert.doesNotMatch(dirty, /sample-edit|sample-pass/);
  assert.ok(dirty.includes('<textarea>base</textarea>'));
});

test('快照保留复选框与各表单内的单选互斥，半选标记为失真', {
  skip: !existsSync(chrome) && '需要 CHROME',
}, async (t) => {
  const { ev, mount, freeze, lost } = await browserPage(t);
  const states = () => ev('JSON.stringify([...document.querySelectorAll("input[type=checkbox],input[type=radio]")].map(el => el.checked))');
  await mount('<!doctype html><style>i{display:block;width:11px}input:checked+i{width:83px}</style>' +
    '<input type="checkbox"><i></i><input type="checkbox" checked><i></i>' +
    '<form><input type="radio" name="pair" checked><i></i><input type="radio" name="pair"><i></i></form>' +
    '<form><input type="radio" name="pair" checked><i></i></form>' +
    '<input type="text"><input type="password">');
  await ev('(() => { const inputs = document.querySelectorAll("input");' +
    'inputs[0].checked = true; inputs[1].checked = false; inputs[3].checked = true;' +
    'inputs[5].value = "sample-edit"; inputs[6].value = "sample-pass"; return "ok" })()');
  const expected = '[true,false,false,true,true]';
  assert.equal(await states(), expected);
  const before = await ev(EXTRACT_JS);
  const html = await freeze();
  assert.equal(await lost(), 'false');
  assert.doesNotMatch(html, /sample-edit|sample-pass/);
  assert.equal(await states(), expected);
  await mount(html);
  assert.equal(await states(), expected);
  assert.equal(await ev(EXTRACT_JS), before);

  await ev('document.querySelector("input").indeterminate = true; "ok"');
  await freeze();
  assert.equal(await lost(), 'true');
});
