// 两个 Windows 端从同一份只读清单取样。只生成仓库原创固定内容，命令行不能指定网页、脚本和字体。
import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { lock, resolutions, themes } from '../harness.mjs';
import { schedule as bookSchedule } from '../../reader/device.mjs';
import { schedule as surfaceSchedule, items } from '../../corpus/device.mjs';

const palette = {
  light: ['#ffffff', '#111111'], dark: ['#121212', '#eaeaea'], sepia: ['#f4ecd8', '#3b2f1e'],
};
const samples = {
  popup: ['星明かり【名詞】', '星の光で辺りが明るいこと'],
  lyrics: ['遠い光をたどる', '朝の海へ向かう'],
  srs: ['裏返して読みを確認', 'ほしあかり'],
  manga: ['港まで少し急ごう', '船はまだ出ないよ'],
  tools: ['辞書の文字見本', '振り仮名と余白の確認'],
};
const styles = {
  popup: '#toggle{border:2px solid;font-weight:700}',
  lyrics: 'p{letter-spacing:1px}span{display:block}',
  srs: '#toggle{text-align:center;border:2px solid;border-radius:8px}',
  manga: 'p{width:132px;height:136px;padding:8px;transform:translate(4px,4px);border:2px solid;border-radius:16px}',
  tools: 'p{padding:0.25em;border-block-end:1px solid}',
};
const texts = {
  popup: '用例　<ruby>星<rt>ほし</rt></ruby>明かりの下で、古い地図を開いた。',
  lyrics: '窓を開けて　新しい風を迎えよう。',
  srs: '例文　夜空に星が一つ輝く。<ruby>夜空<rt>よぞら</rt></ruby>を見上げた。',
  manga: '次の角を右に曲がると船着き場だ。',
  tools: '見出し語と解説。<ruby>言葉<rt>ことば</rt></ruby>の使い方を読み比べる。',
};

/** @param {string} color @returns {number[]} */
const rgb = color => [1, 3, 5].map(i => Number.parseInt(color.slice(i, i + 2), 16));
/** @param {number} i @returns {string} */
function number(i) {
  const digits = '〇一二三四五六七八九';
  return digits[Math.floor(i / 10)] + digits[i % 10];
}

/** @returns {{body:string,css:string,units:number,code:string}} */
function book() {
  let body = '', units = 0;
  for (let i = 1; i <= 48; i++) {
    const start = `第${number(i)}節。風がやみ、通りの向こうで小さな灯がともった。`;
    const base = '夜空', end = 'を見上げた。';
    body += `<p>${start}<ruby>${base}<rt>よぞら</rt></ruby>${end}</p>`;
    units += [...(start + base + end).replaceAll(/[、。]/g, '')].length;
  }
  return { body, units, css: 'p{margin:0;padding:0 0 0.25em}', code: '' };
}

/** @param {string} item @returns {{body:string,css:string,units:number,code:string}} */
function surface(item) {
  const words = samples[item];
  let body, code = '';
  if (item === 'popup' || item === 'srs') {
    body = `<div id=toggle role=button tabindex=0>${words[0]}</div>`;
    code = `const toggle=document.getElementById('toggle');let active=false;
toggle.onclick=function(){active=!active;toggle.textContent=${JSON.stringify(words)}[Number(active)];};`;
  } else if (item === 'manga') {
    body = `<p>${words[0]}</p><p>${words[1]}</p>`;
  } else {
    body = `<span id=one>${words[0]}</span><span id=two>${words[1]}</span>`;
  }
  for (let i = 1; i <= 60; i++) body += `<p><b>${number(i)}</b>　${texts[item]}</p>`;
  const css = 'p{margin:0;padding-block-end:0.5em}#toggle{padding:6px;font-size:1.125em;line-height:2}' + styles[item];
  return { body, units:60, css, code };
}

/** @param {string} item @param {string} mode @param {string} bg @param {string} fg
 * @returns {{html:string,units:number}} */
function makePage(item, mode, bg, fg) {
  const { body, code, css, units } = item === 'reader' ? book() : surface(item);
  const permission = code ? `'sha256-${createHash('sha256').update(code).digest('base64')}'` : "'none'";
  const html = `<!doctype html><html lang="ja" data-fl-flow="neutral"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; font-src 'self'; style-src 'unsafe-inline'; script-src ${permission}">
<style>@font-face{font-family:T;src:url(font.ttf)}
html{writing-mode:${mode};background:${bg}}
body{margin:0;font:1rem/1.75 T;color:${fg};background:${bg}}
rt{font-size:0.5em}::-webkit-scrollbar{display:none}
${css}</style></head><body data-kind="${item}">${body}${code ? '<script>' + code + '</script>' : ''}</body></html>`;
  return { html, units };
}

// 下列函数在网页里执行，只能依赖实参及文档。先核实实际结果，再由 WebView2 获取画面。
/** @param {boolean} vertical @param {number} value @param {string[]} words @returns {number} */
function markBubble(vertical, value, words) {
  const x = vertical ? innerWidth - 20 - value * 152 : 22;
  const y = vertical ? 22 : 28 + value * 156;
  const caret = document.caretPositionFromPoint(x, y);
  if (caret?.offsetNode.nodeType !== Node.TEXT_NODE || caret.offsetNode.data !== words[value]) {
    throw new Error('未命中气泡正文');
  }
  const range = new Range();
  range.setStart(caret.offsetNode, caret.offset);
  range.setEnd(caret.offsetNode, caret.offset + 1);
  const selection = getSelection();
  selection.removeAllRanges();
  selection.addRange(range);
  if (selection.toString().length !== 1) throw new Error('气泡选区未生效');
  const rect = range.getBoundingClientRect();
  selection.removeAllRanges();
  if (!(rect.width > 0 && rect.height > 0)) throw new Error('选区几何为空');
  document.getElementById('mark')?.remove();
  const marker = document.createElement('div');
  marker.id = 'mark';
  Object.assign(marker.style, {
    position:'fixed', pointerEvents:'none', zIndex:1, background:'rgba(241,177,37,.361)',
    left:rect.left+'px', top:rect.top+'px', width:rect.width+'px', height:rect.height+'px',
  });
  document.body.appendChild(marker);
  if (marker.getBoundingClientRect().width <= 0) throw new Error('选区高亮不可见');
  return words.indexOf(range.startContainer.data);
}

/** @param {string} item @param {boolean} vertical @param {number} value @param {string[]} words
 * @param {typeof markBubble} mark @returns {number} */
function performAction(item, vertical, value, words, mark) {
  if (item === 'popup' || item === 'srs') {
    const button = document.elementFromPoint(vertical ? innerWidth - 24 : 24, 24);
    if (button?.id !== 'toggle') throw new Error('未命中展开或翻面按钮');
    button.click();
    return words.indexOf(button.textContent);
  }
  if (item === 'lyrics') {
    const lines = ['one', 'two'].map(id => document.getElementById(id));
    for (const line of lines) line.style.background = '';
    const chosen = lines.filter(line => line.textContent === words[value]);
    if (chosen.length !== 1) throw new Error('歌词定位失败');
    chosen[0].style.background = 'rgba(81,178,235,.412)';
    return lines.indexOf(chosen[0]);
  }
  if (item === 'manga') return mark(vertical, value, words);
  if (item !== 'tools') throw new Error('未知内容操作');
  document.documentElement.style.fontSize = value ? '20px' : '16px';
  return [16, 20].indexOf(Number.parseFloat(getComputedStyle(document.body).fontSize));
}

/** @param {boolean} vertical @param {number} value @returns {number} */
function showPage(vertical, value) {
  const body = document.body;
  const step = vertical ? innerHeight : innerWidth;
  if (!body.style.columnWidth) {
    scrollTo(0, 0);
    document.documentElement.style.overflow = 'hidden';
    Object.assign(body.style, {
      width:innerWidth+'px', height:innerHeight+'px', columnGap:'0px', columnFill:'auto',
      columnWidth:step+'px', overflow:'hidden',
    });
  }
  body.scrollTo(vertical ? 0 : value * step, vertical ? value * step : 0);
  if ((vertical ? body.scrollHeight : body.scrollWidth) < 3 * step) throw new Error('章节不足三页');
  return (vertical ? body.scrollTop : body.scrollLeft) / step;
}

/** @param {string} op @param {number} value @param {string} item @param {boolean} vertical @returns {number} */
function scrollBlock(op, value, item, vertical) {
  getSelection().removeAllRanges();
  document.getElementById('mark')?.remove();
  if (item === 'lyrics') {
    for (const id of ['one', 'two']) document.getElementById(id).style.background = '';
  }
  const extent = vertical ? innerWidth : innerHeight;
  const step = op === 'scroll' ? 1 : extent;
  scrollTo(vertical ? -value * step : 0, vertical ? 0 : value * step);
  return (vertical ? -scrollX : scrollY) / step;
}

/** @param {[string, string, string[]]} config @param {typeof performAction} action @param {typeof markBubble} mark
 * @param {typeof showPage} page @param {typeof scrollBlock} move @param {string} op
 * @param {number} value @returns {Promise<number>} */
async function inspect([item, mode, words], action, mark, page, move, op, value) {
  const root = document.documentElement, body = document.body;
  if (innerWidth !== 440 || innerHeight !== 620 || devicePixelRatio !== 2 ||
      getComputedStyle(root).writingMode !== mode || body.dataset.kind !== item) throw new Error('网页环境与输入不符');
  const vertical = mode === 'vertical-rl';
  switch (op) {
    case 'load': {
      root.style.fontSize = '16px';
      const sample = item === 'reader' ? '風' : '星';
      if (!(await document.fonts.load('16px T', sample)).length) throw new Error('字体未加载');
      await document.fonts.ready;
      const total = { reader:48, manga:62 }[item] ?? 60;
      if (document.querySelectorAll('p').length !== total) throw new Error('文档内容不完整');
      return 0;
    }
    case 'reflow':
      root.style.fontSize = value + 'px';
      return Number.parseFloat(getComputedStyle(body).fontSize);
    case 'scroll':
    case 'turn': return move(op, value, item, vertical);
    case 'page': return page(vertical, value);
    case 'action': return action(item, vertical, value, words, mark);
    default: throw new Error('未知采样操作');
  }
}

/** @param {string} item @param {string} stage @returns {string} */
function operation(item, stage) {
  if (stage === 'cold' || stage === 'warm') return 'load';
  if (item === 'reader' && (stage === 'paginate' || stage === 'turn')) return 'page';
  return stage;
}

/** @returns {{schema:number,font:string,cases:object[]}} */
export function makeManifest() {
  const cases = [];
  for (const item of ['reader', ...items]) {
    const sequence = item === 'reader' ? bookSchedule() : surfaceSchedule();
    const steps = sequence.map(([stage, index, value]) => ({ stage, index, value, op:operation(item, stage) }));
    for (const theme of themes) {
      const [bg, fg] = palette[theme];
      for (const mode of resolutions) {
        const config = JSON.stringify([item, mode, samples[item] ?? []]);
        const script = `async (op,value) => (${inspect})(${config},${performAction},${markBubble},${showPage},${scrollBlock},op,value)`;
        cases.push({ item, theme, mode, width:440, height:620, dpr:2, count:30,
          ...makePage(item, mode, bg, fg), paper:rgb(bg), ink:rgb(fg), script, steps });
      }
    }
  }
  return { schema:1, font:lock.sha256, cases };
}

/**
 * 构建时核对整个输入，防止替换网页、动作函数或字体后直接沿用原编号。
 * @param {Buffer} contents @param {Buffer} font @returns {string}
 */
export function verifyInputs(contents, font) {
  const expected = makeManifest();
  if (!contents.equals(Buffer.from(JSON.stringify(expected)))) throw new Error('清单与固定页面和操作不符');
  if (createHash('sha256').update(font).digest('hex') !== expected.font) throw new Error('字体不符合锁定值');
  return createHash('sha256').update(contents).digest('hex');
}

if (import.meta.main) {
  const args = process.argv.slice(2);
  if (args.length === 3 && args[0] === 'verify') {
    console.log(verifyInputs(readFileSync(args[1]), readFileSync(args[2])));
  } else if (args.length === 1 && args[0] !== 'verify') {
    writeFileSync(args[0], JSON.stringify(makeManifest()), { flag:'wx' });
  } else throw new Error('需指定一个新文件，或使用 verify <清单> <字体>');
}
