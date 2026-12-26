import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { test } from 'node:test';
import { EXTRACT_JS } from '../../reference/extract.mjs';
import { accountForTopLayer } from './engine.mjs';
import { openSnapshotTestPage } from './snapshot-test-page.mjs';
import { parserNormalize, readSnapshotTopLayer } from './snapshot.mjs';

const chrome = process.env.CHROME ?? '';
const topLayer = '(' + readSnapshotTopLayer.toString() + ')()';

test('普通 open 与 show() 保留位置，showModal() 的顶层位置无法从相同 HTML 回放', {
  skip: !existsSync(chrome) && '需要 CHROME',
}, async (t) => {
  const { ev, mount, freeze } = await openSnapshotTestPage(t, chrome);
  const state = () => ev('JSON.stringify(' + topLayer + ')');
  const position = () => ev('JSON.stringify([document.querySelector("dialog").getBoundingClientRect().left,' +
    'document.querySelector("dialog").getBoundingClientRect().top])');
  await mount('<!doctype html><style>body{margin:0}dialog{position:fixed;inset:0;margin:0}</style>' +
    '<body><section style="transform:translate(64px,77px)"><dialog open></dialog></section>');
  const open = await freeze();
  assert.equal(await state(), '{"modalDialog":false,"openPopover":false}');
  assert.equal(await position(), '[64,77]');
  await ev('const dialog=document.querySelector("dialog"); dialog.close(); dialog.show(); "ok"');
  assert.equal(await state(), '{"modalDialog":false,"openPopover":false}');
  assert.equal(await position(), '[64,77]');
  assert.equal(await freeze(), open);
  await ev('dialog.close(); dialog.showModal(); "ok"');
  assert.equal(await state(), '{"modalDialog":true,"openPopover":false}');
  assert.equal(await position(), '[0,0]');
  assert.equal(await freeze(), open);
  await ev('dialog.close(); "ok"');
  assert.equal(await state(), '{"modalDialog":false,"openPopover":false}');
  await mount(open);
  assert.equal(await state(), '{"modalDialog":false,"openPopover":false}');
  assert.equal(await position(), '[64,77]');
});

test('显式显示的弹出层仍会丢失 :popover-open 样式，即使 L1 与 HTML 完全相同', {
  skip: !existsSync(chrome) && '需要 CHROME',
}, async (t) => {
  const { ev, mount, freeze } = await openSnapshotTestPage(t, chrome);
  const state = () => ev('JSON.stringify(' + topLayer + ')');
  const color = () => ev('getComputedStyle(document.querySelector("[popover]")).backgroundColor');
  await mount('<!doctype html><style>[popover]{display:block;position:fixed;inset:0;margin:0;' +
    'width:40px;height:40px;background:blue}[popover]:popover-open{background:red}</style>' +
    '<div popover="manual"></div>');
  const hidden = await freeze();
  const l1 = await ev(EXTRACT_JS);
  assert.equal(await color(), 'rgb(0, 0, 255)');
  assert.equal(await state(), '{"modalDialog":false,"openPopover":false}');
  await ev('const popup=document.querySelector("[popover]"); popup.showPopover(); "ok"');
  assert.equal(await state(), '{"modalDialog":false,"openPopover":true}');
  assert.equal(await color(), 'rgb(255, 0, 0)');
  assert.equal(await ev(EXTRACT_JS), l1);
  assert.equal(await freeze(), hidden);
  await ev('popup.hidePopover(); "ok"');
  assert.equal(await state(), '{"modalDialog":false,"openPopover":false}');
  await mount(hidden);
  assert.equal(await state(), '{"modalDialog":false,"openPopover":false}');
  assert.equal(await color(), 'rgb(0, 0, 255)');
});

test('观察开放影子树、补行组前和另一文档创建的模态对话框', {
  skip: !existsSync(chrome) && '需要 CHROME',
}, async (t) => {
  const { ev, mount } = await openSnapshotTestPage(t, chrome);
  const state = () => ev('JSON.stringify(' + topLayer + ')');
  await mount('<!doctype html><div id="host"></div><table></table>');
  await ev('const shadow=document.getElementById("host").attachShadow({mode:"open"});' +
    'shadow.innerHTML="<div popover=manual></div>"; shadow.firstElementChild.showPopover(); "ok"');
  assert.equal(await state(), '{"modalDialog":false,"openPopover":true}');
  await ev('const row=document.createElement("tr"); row.innerHTML="<td><dialog></dialog></td>";' +
    'document.querySelector("table").append(row); row.querySelector("dialog").showModal();' +
    'shadow.firstElementChild.showPopover(); "ok"');
  assert.equal(await state(), '{"modalDialog":true,"openPopover":true}');
  await ev('(' + parserNormalize.toString() + ')("data-fl-matrix-layer-order",false).join(",")');
  assert.equal(await ev('String(document.querySelector("dialog").matches(":modal"))'), 'false');
  await ev('const frame=document.createElement("iframe"); document.body.append(frame);' +
    'const adopted=frame.contentDocument.createElement("dialog"); document.body.append(adopted); adopted.showModal(); "ok"');
  assert.equal(await ev('String(adopted.ownerDocument === document)'), 'true');
  assert.equal(await ev('String(' + topLayer + '.modalDialog)'), 'true');
});

test('相同 L1 或表格行组豁免不能放过顶层状态，旧证据保留原判定', () => {
  const modal = { fidelity: /** @type {const} */ ('exact'), fidelityKinds: {} };
  accountForTopLayer(modal, { modalDialog: true });
  assert.equal(modal.fidelity, 'mismatch');
  assert.deepEqual(modal.fidelityKinds, { modal_dialog: 1 });
  const popover = { fidelity: /** @type {const} */ ('exact'), fidelityKinds: {} };
  accountForTopLayer(popover, { openPopover: true });
  assert.equal(popover.fidelity, 'mismatch');
  assert.deepEqual(popover.fidelityKinds, { open_popover: 1 });
  for (const fidelity of /** @type {const} */ (['exact', 'table-rowgroup', 'mismatch'])) {
    const result = { fidelity, fidelityKinds: { box_rect: 1 } };
    accountForTopLayer(result, {});
    accountForTopLayer(result, { modalDialog: false, openPopover: false });
    assert.equal(result.fidelity, fidelity);
    accountForTopLayer(result, { modalDialog: true, openPopover: true });
    assert.equal(result.fidelity, 'mismatch');
    assert.deepEqual(result.fidelityKinds, { box_rect: 1, modal_dialog: 1, open_popover: 1 });
  }
});
