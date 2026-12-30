#!/usr/bin/env node
// 输入取自 https://www.unicode.org/Public/18.0.0/ucd/CaseFolding.txt，保持原始字节。
// node tools/family_fold.mjs --write 路径/CaseFolding.txt   重新生成表
// node tools/family_fold.mjs --check 路径/CaseFolding.txt   逐字节检查表，并对照 Rust、JS 实际输出
// 生成和检查均不联网。升级版本时同步更新数据许可与 THIRD_PARTY_NOTICES。
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { resolveExecutable } from '../conformance/reference/proc.mjs';

const root = fileURLToPath(new URL('../', import.meta.url));
const rustTable = join(root, 'crates/fl_engine/data/family-fold/table.rs');
const jsModule = new URL('../conformance/reference/family_fold.mjs', import.meta.url);
const sha256 = 'a004797658a457bec4dc11683e39f69249ea3b595b752dbea6721c4c9f587b0d';

/** @typedef {{first:number, last:number, step:number, target:number[]}} Row */

/** @param {string} hex @returns {number} */
function scalar(hex) {
  const cp = Number.parseInt(hex, 16);
  if (!Number.isInteger(cp) || cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff)) {
    throw new Error('无效 Unicode 标量 ' + hex);
  }
  return cp;
}

/** @param {string} file @returns {Map<number, number[]>} */
function readMappings(file) {
  const bytes = readFileSync(file);
  if (createHash('sha256').update(bytes).digest('hex') !== sha256) {
    throw new Error('输入与锁定的 Unicode 18.0.0 CaseFolding.txt 不一致');
  }
  const mappings = new Map();
  for (const line of bytes.toString('utf8').split('\n')) {
    if (!line || line.startsWith('#')) continue;
    const [code, status, value] = line.split(';', 3).map(s => s.trim());
    if (status !== 'C' && status !== 'F') continue;
    const cp = scalar(code);
    if (mappings.has(cp)) throw new Error('重复的默认折叠映射 ' + code);
    mappings.set(cp, value.split(' ').map(scalar));
  }
  return mappings;
}

/**
 * 仅合并相邻、等差且目标偏移相同的单标量映射。展开映射独占一行。
 * @param {Row} row @param {number} cp @param {number[]} target @returns {boolean}
 */
function extendsRange(row, cp, target) {
  if (row.target.length !== 1 || target.length !== 1) return false;
  const step = cp - row.last;
  return (step === 1 || step === 2) && (row.first === row.last || row.step === step)
    && target[0] - row.target[0] === cp - row.first;
}

/** @param {Map<number, number[]>} mappings @returns {Row[]} */
function compact(mappings) {
  /** @type {Row[]} */
  const rows = [];
  for (const [cp, target] of mappings) {
    const row = rows.at(-1);
    if (row && extendsRange(row, cp, target)) {
      row.step = cp - row.last;
      row.last = cp;
    } else {
      rows.push({ first: cp, last: cp, step: 1, target });
    }
  }
  return rows;
}

/** @param {number} cp @returns {string} */
function hex(cp) {
  return '0x' + cp.toString(16).padStart(4, '0');
}

/** @param {Row} row @returns {string} */
function renderRow({ first, last, step, target }) {
  const value = target.length === 1
    ? 'Range(' + hex(first) + ', ' + hex(target[0]) + ', ' + step + ')'
    : 'Text("' + target.map(cp => String.raw`\u{${cp.toString(16)}}`).join('') + '")';
  return '    (' + hex(last) + ', ' + value + '),';
}

const begin = '// 由 tools/family_fold.mjs 生成，勿手改。';
const end = '// tools/family_fold.mjs 生成内容结束。';
const header = [
  begin,
  '// Unicode 18.0.0 默认完整折叠（C + F）。',
  '// https://www.unicode.org/Public/18.0.0/ucd/CaseFolding.txt',
  '// © 2026 Unicode®, Inc.，许可见 crates/fl_engine/data/family-fold/LICENSE。',
];

/** @param {Row[]} rows @returns {string} */
function renderRust(rows) {
  const [ascii, ...rest] = rows;
  const fast = [ascii.first, ascii.last, ascii.target[0]].map(hex);
  return [
    ...header,
    'use super::Mapping::{self, Range, Text};',
    '',
    '// ASCII 只有一段连续映射，可直接比较。依次为源起点、源终点、目标起点。',
    'pub(super) const ASCII: (u8, u8, u8) = (' + fast.join(', ') + ');',
    '',
    '// 每项先记源区间终点。Range 依次为源起点、目标起点和步长。',
    'pub(super) static MAPPINGS: &[(u32, Mapping)] = &[',
    ...rest.map(renderRow),
    '];',
    end,
    '',
  ].join('\n');
}

/** @param {Row[]} rows @returns {string} */
function renderJs(rows) {
  const data = rows.map(({ first, last, step, target }) => {
    const mapped = target.length === 1 ? hex(target[0]) : JSON.stringify(String.fromCodePoint(...target));
    return '  [' + [hex(first), hex(last), step, mapped].join(', ') + '],';
  });
  return [
    ...header,
    "import { createFoldFamily } from './family_fold_runtime.mjs';",
    '',
    '// 依次为源起点、终点、步长和目标起点或完整展开文本。',
    '/** @type {[number, number, number, number | string][]} */',
    'const rows = [',
    ...data,
    '];',
    '',
    'const fold = createFoldFamily(rows);',
    '/** 字面族名直接折叠，不剥离引号和空白。@param {string} value @returns {string} */',
    'export function foldFamily(value) {',
    '  return fold(value);',
    '}',
    '',
    '// 可直接嵌入参考端的表达式，数据只来自锁定表。',
    "export const FOLD_FAMILY_JS = '(' + createFoldFamily.toString() + ')(' + JSON.stringify(rows) + ')';",
    end,
    '',
  ].join('\n');
}

/** @param {Map<number, number[]>} mappings @returns {Promise<void>} */
async function checkJs(mappings) {
  const { foldFamily } = await import(jsModule.href);
  for (let cp = 0; cp <= 0x10ffff; cp++) {
    if (cp >= 0xd800 && cp <= 0xdfff) continue;
    const raw = String.fromCodePoint(cp);
    const target = mappings.get(cp);
    const expected = target ? String.fromCodePoint(...target) : raw;
    if (foldFamily(raw) !== expected) throw new Error('JS 折叠结果与原始数据不一致，码点 ' + hex(cp));
  }
}

// 逐个调用真实入口。只输出发生变化的标量，未列出的任何额外变化也会导致不相等。
const harness = [
  '#[path = "../../crates/fl_engine/src/family_fold.rs"]',
  'mod family_fold;',
  'fn main() {',
  '    let mut buf = [0; 4];',
  '    let mut count = 0;',
  '    for ch in (0..=0x10ffff).filter_map(char::from_u32) {',
  '        count += 1;',
  '        let raw: &str = ch.encode_utf8(&mut buf);',
  '        let folded = family_fold::fold(raw);',
  '        if folded != raw { println!("{:x} {}", u32::from(ch), folded); }',
  '    }',
  '    assert_eq!(count, 1_112_064);',
  '}',
].join('\n');

/** @param {Map<number, number[]>} mappings @returns {void} */
function checkRust(mappings) {
  const target = join(root, 'target');
  mkdirSync(target, { recursive: true });
  const dir = mkdtempSync(join(target, 'family-fold-'));
  try {
    const exe = join(dir, process.platform === 'win32' ? 'check.exe' : 'check');
    writeFileSync(join(dir, 'check.rs'), harness);
    execFileSync(resolveExecutable('rustc'), ['--edition=2021', '-O', 'check.rs', '-o', exe], { cwd: dir });
    const actual = execFileSync(exe, { encoding: 'utf8' }).split('\n');
    let i = 0;
    for (const [cp, mapped] of mappings) {
      const expected = cp.toString(16) + ' ' + String.fromCodePoint(...mapped);
      if (actual[i++] !== expected) throw new Error('Rust 折叠结果与原始数据不一致，预期 ' + expected);
    }
    if (actual.length !== i + 1 || actual[i] !== '') throw new Error('Rust 折叠结果存在多余映射');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/**
 * 两端都确认是生成物后才写入，防止覆盖同路径下的手写文件。
 * @param {string} path @returns {void}
 */
function checkMarkers(path) {
  if (!existsSync(path)) return;
  const text = readFileSync(path, 'utf8');
  if (!text.startsWith(begin + '\n') || !text.endsWith('\n' + end + '\n')
    || text.lastIndexOf(begin) !== 0 || text.indexOf(end) !== text.lastIndexOf(end)) {
    throw new Error('字体折叠表的生成标记损坏：' + path);
  }
}

/**
 * @param {Map<number, number[]>} mappings @param {string} rust @param {string} js
 * @param {boolean} write @returns {number}
 */
export function generateTables(mappings, rust, js, write) {
  const rows = compact(mappings);
  const [ascii, next] = rows;
  if (!ascii || !next || ascii.step !== 1 || ascii.last >= 128 || next.first < 128 || ascii.target.length !== 1) {
    throw new Error('ASCII 映射无法使用单段快速路径');
  }
  checkMarkers(rust);
  checkMarkers(js);
  for (const [path, result] of [[rust, renderRust(rows)], [js, renderJs(rows)]]) {
    if (write) writeFileSync(path, result);
    if (readFileSync(path, 'utf8') !== result) throw new Error('字体折叠表已过期，请使用 --write 重新生成');
  }
  return rows.length;
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const [mode, file] = process.argv.slice(2);
  if (!['--write', '--check'].includes(mode) || !file || process.argv.length !== 4) {
    throw new Error('用法：node tools/family_fold.mjs --write|--check 路径/CaseFolding.txt');
  }
  const mappings = readMappings(file);
  const count = generateTables(mappings, rustTable, fileURLToPath(jsModule), mode === '--write');
  checkRust(mappings);
  await checkJs(mappings);
  console.log('Rust、JS 均已核对全部 1,112,064 个标量，' + mappings.size + ' 条映射，合并后共 ' + count + ' 项。');
}
