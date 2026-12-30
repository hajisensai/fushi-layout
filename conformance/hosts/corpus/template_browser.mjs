// 隔离的本机 Chrome 运行同一份页面。保留页面自己的 CSS、脚本和字体链。
// 此处只比较内容、方向、脚本和可操作性，不把系统回退字体下的像素计入规范基线。
import {
  Cdp, closeBrowser, createPageTarget, evaluateString, launch, navigateAndWaitLoad, waitEmulatedMetrics,
} from '../../reference/extract.mjs';
import { check, checkOrientation, checkProgression, checkResources, foldedPage, view } from './template_inputs.mjs';
import { verifyPng } from './template_png.mjs';

const policy = "default-src 'none'; base-uri 'none'; form-action 'none'; frame-src 'none'; " +
  "object-src 'none'; connect-src 'none'; worker-src 'none'; media-src 'none'; " +
  "img-src data: blob:; style-src 'self' 'unsafe-inline'; font-src 'self' data:; " +
  "script-src 'self' 'unsafe-inline'";

export function response(page, base, request, type, loaded) {
  if (request.method !== 'GET') return null;
  if (type === 'Document' && request.url === base + 'index.html') {
    return { mime:'text/html; charset=utf-8', data:Buffer.from(page.html) };
  }
  if (type === 'Other' && request.url === base + 'favicon.ico') {
    return { mime:'image/x-icon', data:Buffer.alloc(0) };
  }
  for (const [key, asset] of page.assets) {
    if (request.url === base + key && type.toLowerCase() === asset.kind) {
      loaded.add(key);
      return asset;
    }
  }
  return null;
}

/** @param {{label:string}} disclosure @param {'initial'|'open'|'close'} action @returns {void} */
function setDisclosure(disclosure, action) {
  // 卡面会用 ::before 输出本地化标题，textContent 本身只有计数。
  const hasLabel = summary => [summary, ...summary.querySelectorAll('*')].some(el => {
    if (getComputedStyle(el).visibility !== 'visible' || !el.getClientRects().length) return false;
    return el.textContent.includes(disclosure.label) || ['::before', '::after'].some(pseudo =>
      getComputedStyle(el, pseudo).content === JSON.stringify(disclosure.label));
  });
  const labels = [...document.querySelectorAll('details > summary')].filter(hasLabel);
  if (labels.length !== 1) throw new Error('找不到唯一的可见折叠标题');
  const summary = labels[0], owner = summary.parentElement;
  if (owner.querySelector(':scope > summary') !== summary || owner.open !== (action === 'close')) {
    throw new Error('折叠标题的归属或初始状态错误');
  }
  if (action !== 'initial') summary.click();
  if (owner.open !== (action === 'open')) throw new Error('折叠状态未改变');
}

/** @param {Node} node @param {Range} range @returns {boolean} */
function visibleText(node, range) {
  if (node.parentElement.closest('style,script,noscript,template')) return false;
  // 强制测量在部分浏览器里能取得折叠内容的矩形，仍须逐层检查所属槽位。
  for (let el = node.parentElement; el; el = el.parentElement) {
    if (el.localName === 'details' && !el.open &&
        !el.querySelector(':scope > summary')?.contains(node)) return false;
  }
  if (getComputedStyle(node.parentElement).visibility !== 'visible') return false;
  range.selectNodeContents(node);
  return [...range.getClientRects()].some(r => r.width > 0 && r.height > 0);
}

/**
 * 浏览器侧只返回布尔值、数量以及样本的矩形。跨标签拆成多个字素的 OCR
 * 仍按实际文本节点创建 Range，不依赖内联标签数或应用私有选择器。
 * @param {typeof setDisclosure} toggle @param {typeof visibleText} visible
 * @param {string[]} words @param {boolean} select @param {{label:string, hidden:string[]}|null} disclosure
 * @param {'initial'|'open'|'close'} action @returns {Promise<string>}
 */
async function inspect(toggle, visible, words, select, disclosure, action) {
  if (disclosure) toggle(disclosure, action);
  await document.fonts.ready;
  await new Promise(ok => requestAnimationFrame(() => requestAnimationFrame(ok)));
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  const runs = [];
  const range = new Range();
  let text = '';
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    if (!visible(node, range)) continue;
    runs.push({ node, start:text.length });
    text += node.data;
  }
  if (disclosure && action !== 'open' && disclosure.hidden.some(word => text.includes(word))) {
    throw new Error('折叠内容仍被读取');
  }
  function point(at) {
    const run = runs.findLast(item => item.start <= at);
    return [run.node, at - run.start];
  }
  const samples = words.map(word => text.indexOf(word));
  if (samples.some(i => i < 0)) return JSON.stringify({ present:false });
  const start = samples[0];
  const [first, a] = point(start);
  const [last, b] = point(start + words[0].length - 1);
  range.setStart(first, a);
  range.setEnd(last, b + 1);
  function sampleBoxes(word, index) {
    let offset = samples[index];
    return [...word].map(char => {
      const r = new Range();
      r.setStart(...point(offset));
      offset += char.length;
      const [node, end] = point(offset - 1);
      r.setEnd(node, end + 1);
      return r.getBoundingClientRect().toJSON();
    });
  }
  const boxes = select ? words.map((word, index) => sampleBoxes(word, index)) : [];
  const rect = select ? DOMRect.fromRect(boxes[0][Math.floor(boxes[0].length / 2)]) :
    range.getBoundingClientRect();
  const hit = document.elementFromPoint(
    (Math.max(0, rect.x) + Math.min(innerWidth, rect.right)) / 2,
    (Math.max(0, rect.y) + Math.min(innerHeight, rect.bottom)) / 2,
  );
  let selected = false;
  if (select) {
    const selection = window.getSelection();
    selection.removeAllRanges();
    selection.addRange(range);
    selected = selection.toString().replace(/\s/g, '') === words[0];
    selection.removeAllRanges();
  }
  return JSON.stringify({
    rect:rect.toJSON(), boxes, selected, hit:Boolean(hit), present:true, nodes:runs.length,
    fine:matchMedia('(any-pointer:fine)').matches, coarse:matchMedia('(pointer:coarse)').matches,
    fonts:[...document.fonts].filter(f => f.status === 'error').length,
  });
}

function intercept(cdp, sid, page, base, loaded) {
  const pending = new Set();
  let failed = false;
  async function reply(event) {
    const { requestId, request, resourceType } = event;
    const resource = response(page, base, request, resourceType, loaded);
    if (!resource) {
      failed = true;
      await cdp.send('Fetch.failRequest', { requestId, errorReason:'BlockedByClient' }, sid);
      return;
    }
    await cdp.send('Fetch.fulfillRequest', {
      requestId, responseCode:200, body:resource.data.toString('base64'),
      responseHeaders:[
        { name:'Content-Type', value:resource.mime },
        { name:'Content-Security-Policy', value:policy },
        { name:'X-Content-Type-Options', value:'nosniff' },
        { name:'Cache-Control', value:'no-store' },
      ],
    }, sid);
  }
  const off = cdp.on('Fetch.requestPaused', sid, event => {
    const job = reply(event).catch(() => { failed = true; }).finally(() => pending.delete(job));
    pending.add(job);
  });
  return { off, async verify() {
    await Promise.all(pending);
    check(!failed, '浏览器请求未获离线包授权');
    checkResources(page, loaded);
  } };
}

async function pageResult(cdp, page) {
  const targetId = await createPageTarget(cdp);
  const base = 'https://' + page.name + '.invalid/';
  const stop = [];
  try {
    const { sessionId:sid } = await cdp.send('Target.attachToTarget', { targetId, flatten:true });
    const resources = intercept(cdp, sid, page, base, new Set());
    let exceptions = 0;
    let logs = 0;
    stop.push(resources.off,
      cdp.on('Runtime.exceptionThrown', sid, () => { exceptions++; }),
      cdp.on('Runtime.consoleAPICalled', sid, event => {
        if (event.type === 'error' || event.type === 'assert') logs++;
      }));
    await Promise.all([
      cdp.send('Page.enable', {}, sid),
      cdp.send('Runtime.enable', {}, sid),
      cdp.send('Fetch.enable', { patterns:[{urlPattern:'*://*'}] }, sid),
      cdp.send('Emulation.setDeviceMetricsOverride', {
        width:view.width, height:view.height, deviceScaleFactor:view.dpr, mobile:false,
      }, sid),
      cdp.send('Emulation.setTouchEmulationEnabled', {enabled:page.touch}, sid),
      cdp.send('Emulation.setTimezoneOverride', {timezoneId:'UTC'}, sid),
    ]);
    await waitEmulatedMetrics(cdp, sid, { vw:view.width, vh:view.height, dpr:view.dpr });
    await navigateAndWaitLoad(cdp, sid, base + 'index.html');
    const select = page.name.startsWith('manga-');
    const inspectState = async (words, action) => {
      const args = JSON.stringify([words, select, page.disclosure, action]);
      // 在同一次页面执行中切换、等待字体和取样，显式传入浏览器端依赖。
      const js = `(${inspect})(${setDisclosure}, ${visibleText}, ...${args})`;
      const result = JSON.parse(await evaluateString(cdp, sid, js, {awaitPromise:true}));
      check(result.present && result.hit && result.nodes > 0, '浏览器缺少样本或命中目标');
      check(result.fonts === 0, '浏览器字体异常');
      check(page.touch ? result.coarse : result.fine, '浏览器未提供对应指针');
      const png = await cdp.send('Page.captureScreenshot', { format:'png', fromSurface:true }, sid);
      verifyPng(png.data, view);
      return { result, png:png.data };
    };
    const closed = foldedPage(page);
    const initial = await inspectState(closed.words, 'initial');
    const { result, png } = page.disclosure ? await inspectState(page.words, 'open') : initial;
    if (select) check(result.selected === !page.touch, '浏览器拖选与翻页模式不符');
    if (select) {
      check(result.boxes.length === page.words.length);
      page.words.forEach((word, i) => checkProgression(page, word, result.boxes[i]));
    } else {
      checkOrientation(page, result.rect);
    }
    if (page.disclosure) {
      const folded = await inspectState(closed.words, 'close');
      check(initial.png !== png && folded.png !== png, '展开与收起没有更新浏览器画面');
    }
    await resources.verify();
    check(exceptions === 0 && logs === 0, '浏览器页面脚本或日志报错');
    return { nodes:result.nodes, selected:result.selected, exceptions, logs,
      ...(page.disclosure && { toggles:2 }) };
  } finally {
    for (const off of stop) off();
    await cdp.send('Target.closeTarget', {targetId}).catch(() => {});
  }
}

export async function withBrowser(chrome, visit) {
  const timeout = 30000;
  const launched = await launch(chrome, timeout);
  let cdp;
  try {
    cdp = await Cdp.connect(launched.transport, timeout);
    const { product } = await cdp.send('Browser.getVersion');
    check(/^(Headless)?Chrome\/[0-9.]+$/.test(product));
    return await visit(page => pageResult(cdp, page), product);
  } finally {
    await closeBrowser(cdp, launched);
  }
}
