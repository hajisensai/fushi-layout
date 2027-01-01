import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { ALLOWED_AUTHORS } from './gate_policy.mjs';
import { PR_UNITS, UNIT_SCHEME } from './unit_status.mjs';

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const CI_YML = readFileSync(resolve(REPO_ROOT, '.github/workflows/ci.yml'), 'utf8');
const CODEOWNERS = readFileSync(resolve(REPO_ROOT, '.github/CODEOWNERS'), 'utf8');
const LOCAL_GATE = readFileSync(resolve(REPO_ROOT, 'tools/local_gate.mjs'), 'utf8');
const DESKTOP_ACTION = readFileSync(resolve(REPO_ROOT, '.github/actions/desktop-determinism/action.yml'), 'utf8');
const PR_CLEANUP_YML = readFileSync(resolve(REPO_ROOT, '.github/workflows/pr-cleanup.yml'), 'utf8');

/** @param {string} name @returns {string} */
function job(name) {
  return CI_YML.split('\n  ' + name + ':')[1].split(/\n  [\w-]+:/)[0];
}

test('ci.yml 彻底不派发到 self-hosted runner', () => {
  const runsOnLines = CI_YML.split(/\r?\n/).filter((l) => /^\s+runs-on:/.test(l));
  assert.ok(runsOnLines.length >= 12, `预期至少 12 个 runs-on，实际 ${runsOnLines.length}`);
  for (const line of runsOnLines) {
    assert.ok(!line.includes('self-hosted'), `发现禁止的 self-hosted 派发：${line.trim()}`);
    assert.ok(!line.includes('FL_SELF_HOSTED'), `发现残留 FL_SELF_HOSTED：${line.trim()}`);
  }
});

test('ci.yml 覆盖全部 7 个 PR_UNITS 且摘要方案版本与 unit_status.mjs 一致', () => {
  const schemes = [...CI_YML.matchAll(/\.update\(`(fl-unit-v\d+)\\n/g)].map((match) => match[1]);
  assert.deepEqual(schemes, [UNIT_SCHEME, UNIT_SCHEME, UNIT_SCHEME], '检查、登记、gate-status 的摘要方案须相同');
  for (const unit of PR_UNITS) {
    if (unit.startsWith('reference-extract/')) {
      const part = unit.slice('reference-extract/'.length);
      assert.ok(CI_YML.includes(part), `ci.yml 缺少 reference-extract 分片 ${part}`);
      assert.ok(CI_YML.includes('UNIT: reference-extract/${{ matrix.part }}'), 'ci.yml 缺少 reference-extract 单元声明');
    } else {
      assert.ok(CI_YML.includes(`UNIT: ${unit}`), `ci.yml 缺少工作单元 ${unit}`);
    }
    assert.ok(CI_YML.includes(`"${unit}"`), `gate-status 缺少工作单元 ${unit}`);
  }
});

test('ci.yml 的 gate-status 绝不检出 PR 代码且维护者白名单与 gate_policy.mjs 一致', () => {
  const gateIdx = CI_YML.indexOf('\n  gate-status:\n');
  assert.ok(gateIdx > 0, '缺少 gate-status job');
  const nextJobIdx = CI_YML.indexOf('\n  l1-issues-dry-run:\n', gateIdx);
  assert.ok(nextJobIdx > gateIdx, 'gate-status 位置异常');
  const gateBlock = CI_YML.slice(gateIdx, nextJobIdx);
  assert.ok(!gateBlock.includes('actions/checkout'), '安全边界违规：gate-status 不得检出 PR 代码');
  const m = gateBlock.match(/const allowed = \[([^\]]+)\];/);
  assert.ok(m, 'gate-status 缺少 allowed 维护者名单');
  const parsed = [...m[1].matchAll(/"([^"]+)"/g)].map((x) => x[1]);
  assert.deepEqual(
    parsed,
    ALLOWED_AUTHORS.map((a) => a.toLowerCase()),
  );
});

test('ci.yml 中所有内联 Node 脚本（回退 check/post 与 gate-status）均可无语法错误解析', () => {
  const checkMatch = CI_YML.match(/FL_UNIT_CHECK_FALLBACK: \|\r?\n([\s\S]*?)\r?\n  FL_UNIT_POST_FALLBACK:/);
  assert.ok(checkMatch, '找不到 FL_UNIT_CHECK_FALLBACK');
  assert.doesNotThrow(() => new Function(checkMatch[1]));

  const postMatch = CI_YML.match(/FL_UNIT_POST_FALLBACK: \|\r?\n([\s\S]*?)\r?\n\r?\n# 同一个 PR/);
  assert.ok(postMatch, '找不到 FL_UNIT_POST_FALLBACK');
  assert.doesNotThrow(() => new Function(postMatch[1]));

  const gateIdx = CI_YML.indexOf('\n  gate-status:\n');
  const nextJobIdx = CI_YML.indexOf('\n  l1-issues-dry-run:\n', gateIdx);
  const gateBlock = CI_YML.slice(gateIdx, nextJobIdx);
  const nodeMatch = gateBlock.match(/node -e '([\s\S]*?)\r?\n          '/);
  assert.ok(nodeMatch, '找不到 gate-status 的 node -e 脚本');
  assert.ok(!nodeMatch[1].includes("'"), 'gate-status 的单引号 node -e 脚本内不能包含单引号');
  assert.doesNotThrow(() => new Function(nodeMatch[1]));
});

test('ci.yml 的 READ_ONLY 表达式不得使用会落入空串假值的 `&& \'\' ||` 写法', () => {
  assert.ok(!CI_YML.includes("&& '' ||"), "发现会恒取右值的三元表达式 `&& '' ||`");
  const readOnlyLines = CI_YML.split(/\r?\n/).filter((l) => /^\s+READ_ONLY:/.test(l));
  assert.equal(readOnlyLines.length, 8, `预期 8 处 READ_ONLY，实际 ${readOnlyLines.length}`);
  for (const line of readOnlyLines) {
    assert.ok(line.includes("&& '--read-only' || ''"), `READ_ONLY 写法须为 !<cond> && '--read-only' || ''：${line.trim()}`);
  }
});

test('主仓库跨平台检查仅由同仓指定分支主动启用，四个作业检出同一提交', () => {
  assert.match(CI_YML, /FULL_PR: .*github\.event_name == 'pull_request' && github\.event\.pull_request\.head\.repo\.full_name == github\.repository && startsWith\(github\.head_ref, 'codex\/full-ci-'\)/);
  assert.match(CI_YML, /if \[ "\$FULL_PR" = true \]; then\s+echo "full=true"/);
  for (const name of ['webkit-host', 'determinism', 'determinism-android', 'determinism-compare']) {
    assert.match(job(name), /ref: \$\{\{ github\.event\.pull_request\.head\.sha \|\| github\.sha \}\}/);
  }
});

test('WebKit 与 macOS 确定性共用一台 Mac，八平台的完整摘要和脚本检查都不可省略', () => {
  const mac = job('webkit-host');
  const desktop = job('determinism');
  const compare = job('determinism-compare');
  const action = readFileSync(resolve(REPO_ROOT, '.github/actions/desktop-determinism/action.yml'), 'utf8');
  assert.match(mac, /runs-on: macos-latest/);
  assert.match(mac, /needs\.changes\.outputs\.full == 'true'/);
  assert.match(mac, /swiftc -O conformance\/reference\/wkwebview_host\.swift/);
  const clock = mac.indexOf('node --test conformance/reference/script_clock.browser.test.mjs');
  const condition = mac.indexOf("if: needs.changes.outputs.engine == 'true'");
  const local = 'uses: ./.github/actions/desktop-determinism';
  assert.ok(clock > 0 && clock < condition && condition < mac.indexOf(local));
  assert.ok(mac.includes('platform: macos-arm64') && desktop.includes(local));
  assert.doesNotMatch(desktop, /os: macos-/);
  assert.match(compare, /needs: \[changes, determinism, determinism-android, webkit-host\]/);
  assert.ok(compare.includes('MACOS: ${{ needs.webkit-host.result }}'));
  assert.ok(compare.includes('[ "$MACOS" != success ]'));
  const streams = ['linux-x86_64', 'linux-i686', 'linux-aarch64', 'windows-x86_64', 'windows-i686',
    'windows-x86_64-skia', 'macos-arm64', 'android-x86_64'];
  // 入口误判时导入表守卫会静默通过，各平台须先验证入口再运行守卫。
  const entry = action.indexOf('run: node --test tools/entry_point.test.mjs');
  assert.ok(entry > 0 && entry < action.indexOf('node crates/fl_engine/scripts/check_imports.mjs'));
  const hashes = [...compare.matchAll(/determinism-hash\/([a-z0-9_-]+)\.json/g)].map(m => m[1]);
  assert.deepEqual(hashes, streams);
  assert.deepEqual([...desktop.matchAll(/\{ name: ([a-z0-9_-]+), os:/g)].map(m => m[1]), streams.slice(0, 6));
  for (const part of ['nan_payload_survives_float64array_roundtrip', 'math_functions_use_deterministic_libm',
    'check_imports.mjs', 'determinism_dump.mjs dump', 'determinism_dump.mjs manifest',
    'determinism-hash-${{ inputs.platform }}', 'if-no-files-found: error']) assert.ok(action.includes(part), part);
});

test('托管和本机门都运行语料、阅读器、字体覆盖和宿主测试，原生浏览器用例等待宿主构建', () => {
  const build = 'cargo build --locked --release -q -p fl_host --example fl_view_host';
  const probe = 'FL_POPUP_PROFILE=release FL_POPUP_REQUIRE_EVIDENCE=1 node conformance/hosts/corpus/popup_breaks.mjs';
  assert.ok(job('engine-build').includes(build));
  assert.match(job('reference'), /needs: \[.*engine-build/);
  assert.match(job('rust'), /run: cargo test --locked\r?\n/);
  assert.match(LOCAL_GATE, /sync_fonts\r?\ncargo test --locked\r?\n/);
  assert.ok(job('windows-painter').includes('node --test bindings/flutter/native/toolchain.test.mjs'));
  assert.ok(LOCAL_GATE.includes("['--test', 'bindings/flutter/native/toolchain.test.mjs']"));
  for (const source of [CI_YML, LOCAL_GATE]) {
    assert.ok(source.includes('for f in conformance/reference/*.test.mjs conformance/hosts/reader/*.test.mjs; do'));
    assert.ok(source.includes('*.browser.test.mjs|*.locked.test.mjs|*/compare_refs.test.mjs) continue'));
    const offline = source.split('\n').find((line) => line.includes('node --test') && line.includes('offline[@]'));
    for (const dir of ['conformance/hosts/corpus', 'conformance/hosts/srs', 'conformance/hosts/device/windows', 'bindings/flutter/native',
      'conformance/fonts', 'crates/fl_engine/scripts', 'conformance/corpus/epub']) {
      assert.ok(offline?.includes(dir + '/*.test.mjs'), '普通测试未覆盖 ' + dir);
    }
    assert.ok(source.includes('node tools/ci_browser_tests.mjs conformance/reference/*.locked.test.mjs'));
  }
  for (const source of [job('reference'), LOCAL_GATE.slice(LOCAL_GATE.indexOf("if (unit === 'reference')"))]) {
    assert.ok(source.includes('node tools/ci_browser_tests.mjs tools/typography_workbench.test.mjs tools/verify_typography_run.test.mjs'));
    const host = source.indexOf('FL_GLYPH_METRICS=exact FL_ENGINE="$release/fl-engine" FL_VIEW_HOST="$release/examples/fl_view_host"');
    assert.ok(host > 0);
    const browser = source.slice(host).split('\n')[1];
    assert.ok(browser.includes('node tools/ci_browser_tests.mjs'));
    for (const pattern of ['fushi/snapshot*.test.mjs', 'fushi/layout.browser.test.mjs', 'reader/*.browser.test.mjs']) {
      assert.ok(browser.includes('conformance/hosts/' + pattern), '真浏览器测试未覆盖 ' + pattern);
    }
    assert.ok(source.indexOf(probe) > host);
  }
  assert.ok(LOCAL_GATE.indexOf(build) > 0 && LOCAL_GATE.indexOf(build) < LOCAL_GATE.indexOf(probe));
});

test('必跑浏览器用例有部分跳过、空文件或漏测时，其他文件全过也须失败', (t) => {
  const root = mkdtempSync(resolve(tmpdir(), 'fl-ci-browser-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const ok = resolve(root, 'ok.test.mjs');
  const sample = resolve(root, 'case.test.mjs');
  const env = { ...process.env };
  delete env.NODE_TEST_CONTEXT;
  const runner = resolve(REPO_ROOT, 'tools/ci_browser_tests.mjs');
  /** @param {string[]} files */
  function check(files) {
    const result = spawnSync(process.execPath, [runner, ...files], { encoding: 'utf8', env, windowsHide: true });
    assert.ifError(result.error);
    assert.equal(result.signal, null);
    return result.status;
  }
  const pass = "import test from 'node:test';test('通过', () => {});";
  writeFileSync(ok, pass);
  writeFileSync(sample, pass);
  assert.equal(check([ok, sample]), 0);
  writeFileSync(sample, pass + "test('父用例', async t => { await t.test('子用例', { skip: true }, () => {}); });");
  assert.equal(check([ok, sample]), 1);
  // 整组跳过或待办不计入用例数，同一文件的其他用例通过也不能掩盖。
  for (const group of ["describe.skip('组', () => { it('甲', () => {}); });", "describe.todo('组', () => { it('甲', () => {}); });",
    "describe('外', () => { describe('内', { skip: '缺依赖' }, () => { it('甲', () => {}); }); });"]) {
    writeFileSync(sample, "import {describe, it} from 'node:test';it('通过', () => {});" + group);
    assert.equal(check([ok, sample]), 1, group);
  }
  writeFileSync(sample, "import {describe, it} from 'node:test';describe('组', () => { it('通过', () => {}); });");
  assert.equal(check([ok, sample]), 0);
  writeFileSync(sample, '');
  assert.equal(check([ok, sample]), 1);
  assert.equal(check([ok, ok]), 1);
  assert.equal(check([]), 1);
});

test('G7：CODEOWNERS 保护关键回归清单，ci.yml 接入清单校验与阻断守卫', () => {
  assert.match(CODEOWNERS, /^\/conformance\/critical_regressions\.toml\s+@\S+/m, 'CODEOWNERS 缺少 critical_regressions.toml 评审保护');
  assert.ok(CI_YML.includes('critical validate conformance/critical_regressions.toml'), 'ci.yml rust job 缺少 critical validate');
  assert.ok(CI_YML.includes('critical check'), 'ci.yml reference job 缺少 critical check 阻断守卫');
  assert.ok(CI_YML.includes('conformance/critical_regressions.toml'), 'ci.yml 缺少关键清单路径');
});

/** 把 job 拆成步骤文本。 @param {string} text @returns {string[]} */
const stepsOf = (text) => text.split(/\n(?= {6}- )/).slice(1);

test('rust-cache 在 PR 上一律只读：PR 桶里的缓存别的 PR 读不到，只会挤掉 main 上共用的那份', () => {
  let count = 0;
  for (const source of [CI_YML, DESKTOP_ACTION]) {
    for (const step of source.split(/\n(?=\s+- )/).filter((s) => s.includes('uses: Swatinem/rust-cache@'))) {
      count += 1;
      assert.match(step, /save-if: (?:false|\$\{\{ github\.event_name != 'pull_request' \}\})(?:\r?\n|$)/, step);
    }
  }
  assert.ok(count >= 9, `预期至少 9 处 rust-cache，实际 ${count}`);
});

test('同一份锁定字体每个系统只存一个缓存键', () => {
  const keys = new Set([...CI_YML.matchAll(/key: (fonts-.*)/g)].map((m) => m[1].trim()));
  assert.deepEqual([...keys], ["fonts-${{ runner.os }}-${{ hashFiles('conformance/fonts/fonts.json') }}"]);
});

test('检查互不遮挡：前一项检查红了，后面的检查仍运行，登记绿单元仍要求全部成功', () => {
  for (const name of ['rust', 'script-engine-bench', 'windows-painter', 'reference-tests']) {
    const steps = stepsOf(job(name));
    const ready = steps.findIndex((s) => /\n\s+id: ready\r?\n/.test(s));
    const post = steps.findIndex((s) => s.includes('name: 登记工作单元已绿'));
    assert.ok(ready > 0 && post > ready + 1, `${name} 缺少就绪标记或登记步骤`);
    const seen = new Set(['ready']);
    for (const step of steps.slice(ready + 1, post)) {
      const cond = /if: \$\{\{ !cancelled\(\) && (.+) \}\}/.exec(step)?.[1];
      assert.ok(cond, `${name} 的步骤会被前面的失败跳过：\n${step}`);
      for (const part of cond.split(' && ')) {
        const id = /^steps\.(\w+)\.outcome == 'success'$/.exec(part)?.[1];
        assert.ok(id && seen.has(id), `${name} 的步骤依赖了不存在或排在后面的步骤：${part}`);
      }
      const id = /(?:^\s+- |\n\s+)id: (\w+)/.exec(step)?.[1];
      if (id) seen.add(id);
    }
    assert.match(steps[post], /if: \$\{\{ success\(\) &&/);
  }
});

test('每个 job 都有超时，挂住时不会占用托管名额到默认的 6 小时', () => {
  const names = [...CI_YML.slice(CI_YML.indexOf('\njobs:')).matchAll(/\n {2}([\w-]+):\r?\n/g)].map((m) => m[1]);
  assert.ok(names.length >= 15);
  for (const name of names) assert.match(job(name), /\n {4}timeout-minutes: \d+/, `${name} 缺少 timeout-minutes`);
});

test('PR 收尾清理只检出 main，不用 pull_request_target，也不跑在 fork PR 的只读令牌上', () => {
  assert.doesNotMatch(PR_CLEANUP_YML, /^\s+pull_request_target:/m);
  assert.match(PR_CLEANUP_YML, /\n\s+ref: main\r?\n\s+persist-credentials: false/);
  assert.ok(PR_CLEANUP_YML.includes('github.event.pull_request.head.repo.full_name == github.repository'));
  assert.match(PR_CLEANUP_YML, /run: node tools\/pr_cleanup\.mjs\r?\n/);
});

test('main push 按上一次全绿的 main 提交判断跨平台，找不到就照跑', { skip: process.platform === 'win32' }, () => {
  const script = job('changes').split('name: 判断改动路径')[1].split('run: |\n')[1].replace(/^ {10}/gm, '');
  const dir = mkdtempSync(resolve(tmpdir(), 'fl-changes-'));
  try {
    /** @param {string} name @param {string} body @returns {void} */
    const stub = (name, body) => writeFileSync(resolve(dir, name), `#!/bin/bash\n${body}\n`, { mode: 0o755 });
    stub('gh', '[ -n "$GREEN" ] && echo "$GREEN"; exit "${GH_RC:-0}"');
    stub('git', 'if [ "$1" = merge-base ]; then exit "${ANCESTOR_RC:-0}"; fi; echo "$*" >&2; printf "docs/a.md\\0"');
    stub('node', 'echo "node $*"');
    /** @param {Record<string, string>} env @returns {string} */
    const run = (env) => {
      const r = spawnSync('bash', ['-e', '-c', script], { encoding: 'utf8', env: {
        PATH: `${dir}:/usr/bin:/bin`, RUNNER_TEMP: dir, GITHUB_REPOSITORY: 'o/r', HEAD: 'head', BASE: '', MAIN_PUSH: 'true', ...env,
      } });
      assert.equal(r.status, 0, r.stderr);
      return r.stdout + r.stderr;
    };
    const compared = run({ GREEN: 'green' });
    assert.match(compared, /green\.\.\.head/);
    assert.doesNotMatch(compared, /--all/);
    for (const env of [{ GREEN: '' }, { GREEN: 'green', ANCESTOR_RC: '1' }, { GH_RC: '1' }, { GREEN: 'green', MAIN_PUSH: 'false' }]) {
      assert.match(run(env), /--all/);
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
