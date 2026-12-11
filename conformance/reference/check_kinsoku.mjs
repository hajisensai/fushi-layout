// 简体中文断行禁则的端到端对照。
import { spawnSync } from 'node:child_process';
import { mkdirSync, statSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../../', import.meta.url));
const target = resolve(root, process.env.CARGO_TARGET_DIR || 'target');
const exe = process.platform === 'win32' ? '.exe' : '';
const compare = join(target, 'debug', `fl-conformance${exe}`);
const engine = join(target, 'debug', `fl_kinsoku${exe}`);
const dimensions = ['viewport', 'device_pixel_ratio', 'font_size_px', 'line_height',
  'writing_mode', 'theme', 'ui_scale'];
const tests = ['smoke/han-simplified/kinsoku', 'wpt/han-simplified/kinsoku-normal'];
const reftest = 'wpt/han-simplified/kinsoku-normal-ref';

/** @param {string} program @param {string[]} args @param {boolean} assertions @returns {{pass: boolean, stdout: string}} */
function run(program, args, assertions = false) {
  const result = spawnSync(program, args, { cwd: root, encoding: 'utf8', timeout: 120000 });
  if (result.error) throw result.error;
  if (result.status === 0 || (assertions && result.status === 1)) {
    return { pass: result.status === 0, stdout: result.stdout };
  }
  throw new Error(`${program} ${args.join(' ')}\n${result.stdout}${result.stderr}`);
}

/** @param {Array<string | number>} variant @returns {string[]} */
function pairs(variant) {
  return variant.flatMap((left, index) => variant.slice(index + 1)
    .map((right, offset) => JSON.stringify([index, left, index + offset + 1, right])));
}

/** @param {Record<string, Array<string | number>>} values @param {Array<Array<string | number>>} core @returns {Array<Array<string | number>>} */
function pairwise(values, core) {
  const combinations = dimensions.reduce((rows, name) => rows.flatMap(row =>
    values[name].map(value => [...row, value])), [[]]);
  const candidates = combinations.map(row => ({ row, pairs: pairs(row) }));
  const uncovered = new Set(candidates.flatMap(candidate => candidate.pairs));
  for (const row of core) {
    for (const pair of pairs(row)) uncovered.delete(pair);
  }
  const selected = [...core];
  while (uncovered.size) {
    let best;
    let score = 0;
    for (const candidate of candidates) {
      const count = candidate.pairs.filter(pair => uncovered.has(pair)).length;
      if (count > score) {
        best = candidate;
        score = count;
      }
    }
    if (!best) throw new Error('矩阵存在无法覆盖的参数对');
    selected.push(best.row);
    for (const pair of best.pairs) uncovered.delete(pair);
  }
  return selected;
}

/** @param {string} variant @param {string[]} fixtures @param {string[]} inputs @returns {boolean} */
function cachedReferenceIsCurrent(variant, fixtures, inputs) {
  const timestamp = path => statSync(join(root, path), { throwIfNoEntry: false })?.mtimeMs ?? 0;
  const sources = [...inputs, 'conformance/reference/extract.mjs', 'conformance/fonts/fonts.css',
    'conformance/fonts/fonts.json', 'conformance/fonts/files/NotoSansSC.ttf', 'conformance/themes.json'];
  const lastEdit = Math.max(...sources.map(timestamp));
  return fixtures.every(fixture => ['.png', '.json', '-glyph-background.png', '-glyph-coverage.png'].every(suffix =>
    timestamp(`conformance/out/reference/${fixture}/${variant}${suffix}`) >= lastEdit));
}

/** @param {string[]} args @returns {void} */
function captureReference(args) {
  for (let attempt = 1; attempt <= 3; attempt++) {
    try {
      run(process.execPath, args);
      return;
    } catch (error) {
      if (attempt === 3 || !String(error).includes('连不上 ws://127.0.0.1:')) throw error;
    }
  }
}

/** @param {{input: string, output: string}[]} jobs @returns {void} */
function renderWithFlutter(jobs) {
  const manifest = join(root, 'conformance/out/flutter-render-manifest.json');
  writeFileSync(manifest, JSON.stringify(jobs));
  const flutter = process.env.FLUTTER || 'flutter';
  const options = {
    cwd: join(root, 'conformance/flutter'), encoding: 'utf8', timeout: 480000,
    env: { ...process.env, FL_RENDER_MANIFEST: manifest, FL_CONFORMANCE_FLUTTER: flutter },
  };
  const test = ['test', '--enable-impeller', '--reporter', 'expanded', 'test/render_test.dart'];
  const result = process.platform === 'win32'
    ? spawnSync('powershell.exe', ['-NoProfile', '-Command',
      '& $env:FL_CONFORMANCE_FLUTTER test --enable-impeller --reporter expanded test/render_test.dart; exit $LASTEXITCODE'], options)
    : spawnSync(flutter, test, options);
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`Flutter Impeller 截图失败\n${result.stdout}${result.stderr}`);
  const started = statSync(manifest).mtimeMs;
  for (const job of jobs) {
    const output = statSync(job.output, { throwIfNoEntry: false });
    if (!output || output.mtimeMs < started) {
      throw new Error(`Flutter 没有生成本轮截图：${job.output}`);
    }
  }
}

const args = process.argv.slice(2);
if (args.some(arg => !['--core', '--reuse-reference', '--flutter'].includes(arg))) {
  throw new Error('用法：node conformance/reference/check_kinsoku.mjs [--core] [--reuse-reference] [--flutter]');
}
run('cargo', ['build', '--locked', '-p', 'fl_kinsoku', '-p', 'fl_conformance']);
const matrix = JSON.parse(run(engine, ['--matrix-json', 'conformance/matrix.toml']).stdout);
const core = matrix.core.map(row => dimensions.map(name => row[name]));
const coreOnly = args.includes('--core');
const variants = coreOnly ? core : pairwise(matrix.dimensions, core);
const useFlutter = args.includes('--flutter');
const png = useFlutter ? '.flutter.png' : '.png';
const fixtures = [...tests, reftest];
const inputs = fixtures.map(test => `conformance/corpus/${test}.html`);
const jobs = [];
const rendered = [];
const results = [];

for (const [viewport, dpr, fontSize, lineHeight, writingMode, theme, uiScale] of variants) {
  const [width, height] = viewport.split('x');
  const id = `w${width}-h${height}-dpr${dpr}-f${fontSize}-lh${lineHeight}`;
  const variant = writingMode === 'horizontal-tb' && theme === 'light' && uiScale === 1
    ? id : `${id}-${writingMode}-${theme}-scale${uiScale}`;
  if (!args.includes('--reuse-reference') || !cachedReferenceIsCurrent(variant, fixtures, inputs)) {
    captureReference(['conformance/reference/extract.mjs', '--glyph-background', '--glyph-coverage', '--viewport', viewport,
      '--dpr', String(dpr), '--font-size', String(fontSize), '--line-height', lineHeight,
      '--writing-mode', writingMode, '--theme', theme, '--ui-scale', String(uiScale), ...inputs]);
  }
  for (const [index, fixture] of fixtures.entries()) {
    const prefix = `conformance/out/actual/${fixture}/${variant}`;
    run(engine, [inputs[index], prefix,
      viewport, String(dpr), String(fontSize), lineHeight, writingMode, theme, String(uiScale),
      ...(useFlutter ? ['--scene-only'] : [])]);
    if (useFlutter) jobs.push({ input: join(root, `${prefix}.scene.json`), output: join(root, `${prefix}${png}`) });
  }
  rendered.push(variant);
}

if (useFlutter) renderWithFlutter(jobs);
for (const variant of rendered) {
  const checks = tests.map(test => {
    const expected = `conformance/out/reference/${test}/${variant}`;
    const actual = `conformance/out/actual/${test}/${variant}`;
    const layout = run(compare, ['diff', `${expected}.json`, `${actual}.json`], true);
    const pixels = run(engine, ['--compare-pixels', `${expected}.png`, `${actual}${png}`,
      `${expected}-glyph-background.png`, `${expected}-glyph-coverage.png`], true);
    return { test, layoutDifferences: JSON.parse(layout.stdout).length,
      pixelDifferences: Number(pixels.stdout) };
  });
  const l3 = run(engine, ['--compare-pixels', `conformance/out/actual/${reftest}/${variant}${png}`,
    `conformance/out/actual/${tests[1]}/${variant}${png}`], true);
  const reftestDifferences = Number(l3.stdout);
  console.log(`${variant}  L1 ${checks.filter(check => check.layoutDifferences === 0).length}/${tests.length}` +
    `  L2 ${checks.filter(check => check.pixelDifferences === 0).length}/${tests.length}` +
    `  L3 ${Number(l3.pass)}/1`);
  results.push({ variant, checks, reftestDifferences });
}

mkdirSync(join(root, 'conformance/out'), { recursive: true });
const renderer = useFlutter ? 'flutter/impeller' : 'tiny-skia';
const checks = results.flatMap(row => row.checks);
const summary = {
  variants: results.length,
  layout: { pass: checks.filter(check => check.layoutDifferences === 0).length, total: checks.length },
  pixels: { pass: checks.filter(check => check.pixelDifferences === 0).length, total: checks.length },
  reftests: { pass: results.filter(row => row.reftestDifferences === 0).length, total: results.length },
};
const cell = {
  pass: results.reduce((count, row) => count + row.checks.filter(check =>
    check.layoutDifferences === 0 && check.pixelDifferences === 0
    && (check.test !== tests[1] || row.reftestDifferences === 0)).length, 0),
  total: checks.length,
};
const name = `kinsoku${useFlutter ? '-flutter' : ''}${coreOnly ? '-core' : ''}-results.json`;
writeFileSync(join(root, 'conformance/out', name),
  JSON.stringify({ renderer, dimensions, summary, cell, results }, null, 2) + '\n');
if (results.some(row => row.reftestDifferences || row.checks.some(check =>
  check.layoutDifferences || check.pixelDifferences))) process.exitCode = 1;
