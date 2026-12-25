// 只消费脱敏的 report.mjs 输出。原文、样本名、来源路径和错误字符串不进入 README。
// 切换以 V1–V4、可见正文不丢失和真机宿主验收为准（GOVERNANCE.md 裁定 R1）。report.mjs 不采集
// 这些证据，对应两列固定为未验证，报告里出现同名字段也不采信。Q 系列只作诊断。
import { readFileSync, writeFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

const types = new Map([
  ['popup', '查词与混排弹窗'], ['lyrics', '歌词与有声书'], ['reader', '阅读器'],
  ['srs', 'Anki / SRS'], ['manga', '漫画叠加层'], ['tools', '小工具'],
]);
const keys = ['q0Text', 'q1Geometry', 'q1', 'q2'];
const unproven = '未验证 | 未验证';
const start = '<!-- fl-corpus:start -->';
const end = '<!-- fl-corpus:end -->';
function valid(ok) {
  if (!ok) throw new Error('汇总数据或表格标记无效');
}
function natural(n) {
  return Number.isSafeInteger(n) && n >= 0;
}
function checkCounts(row) {
  valid(natural(row.documents));
  for (const k of keys) {
    const c = row[k];
    valid(c && [c.pass, c.fail, c.unverified].every(natural) &&
      c.pass + c.fail + c.unverified === row.documents);
  }
  valid(row.q1.pass <= row.q1Geometry.pass);
}

export function table(reports) {
  const byType = new Map();
  for (const report of reports) {
    valid(types.has(report.category) && !byType.has(report.category));
    valid(natural(report.errors) && Array.isArray(report.groups) && report.groups.length);
    checkCounts(report);
    for (const g of report.groups) {
      checkCounts(g);
      valid(natural(g.minimum) && g.minimum > 0);
    }
    valid(report.groups.reduce((n, g) => n + g.documents, 0) === report.documents);
    for (const k of keys) for (const field of ['pass', 'fail', 'unverified']) {
      valid(report[k][field] === report.groups.reduce((n, g) => n + g[k][field], 0));
    }
    byType.set(report.category, report);
  }
  const rows = [start, '| 内容 | V1–V4 | 真机与宿主验收 | 诊断文档 | Q0 文本 | Q1 几何候选 | Q1 含断点 | Q2 | 说明 |',
    '|---|---|---|---:|---:|---:|---:|---:|---|'];
  for (const [id, title] of types) {
    const r = byType.get(id);
    if (!r) {
      rows.push(`| ${title} | ${unproven} | — | — | — | — | — | 无诊断样本 |`);
      continue;
    }
    const missing = r.groups.filter(g => g.documents < g.minimum).length;
    const gaps = ['仅诊断，不计入切换'];
    if (missing) gaps.push(`${missing} 组样本不足`);
    if (r.errors) gaps.push(`${r.errors} 次输入或工具错误`);
    if (r.q1.unverified) gaps.push(`${r.q1.unverified} 份 Q1 缺断点证据`);
    const scores = keys.map(k => r.documents && r[k].unverified !== r.documents ? `${r[k].pass}/${r.documents}` : '—');
    rows.push(`| ${title} | ${unproven} | ${r.documents} | ${scores.join(' | ')} | ${gaps.join('，')} |`);
  }
  return [...rows, end].join('\n');
}

export function update(text, reports) {
  valid(text.split(start).length === 2 && text.split(end).length === 2 &&
    text.indexOf(start) < text.indexOf(end));
  const newline = text.includes('\r\n') ? '\r\n' : '\n';
  return text.slice(0, text.indexOf(start)) + table(reports).replaceAll('\n', newline)
    + text.slice(text.indexOf(end) + end.length);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const [, , mode, ...inputs] = process.argv;
    valid(['--check', '--write', '--preview'].includes(mode) && inputs.length);
    const reports = inputs.map(p => JSON.parse(readFileSync(p, 'utf8')));
    if (mode === '--preview') console.log(table(reports));
    else {
      const path = new URL('../README.md', import.meta.url);
      const original = readFileSync(path, 'utf8');
      const updated = update(original, reports);
      if (mode === '--check') {
        if (updated !== original) process.exitCode = 1;
      } else if (updated !== original) writeFileSync(path, updated);
    }
  } catch {
    console.error('需要 --check、--write 或 --preview 和有效的文档级报告。');
    process.exitCode = 2;
  }
}
