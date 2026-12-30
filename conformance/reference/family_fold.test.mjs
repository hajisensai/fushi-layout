import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { test } from 'node:test';
import { runInNewContext } from 'node:vm';
import { FOLD_FAMILY_JS, foldFamily } from './family_fold.mjs';

// 与浏览器注入使用相同的固定表达式，不提供宿主变量或动态代码生成能力。
const injected = runInNewContext(FOLD_FAMILY_JS, {}, { contextCodeGeneration: { strings: false, wasm: false } });

test('Node 和注入函数都只折叠字面族名，不做 CSS 解析或 Unicode 规范化', () => {
  for (const fold of [foldFamily, injected]) {
    assert.equal(fold(''), '');
    assert.equal(fold('\t "A  B"\u00a0\'C\''), '\t "a  b"\u00a0\'c\'');
    assert.equal(fold('É E\u0301 Ａ①'), 'é e\u0301 ａ①');
    assert.equal(fold('Iİıi Σςσ ΟΣ'), 'ii\u0307ıi σσσ οσ');
    assert.equal(fold('STRAẞE ﬃ ΐ'), 'strasse ffi ι\u0308\u0301');
    assert.equal(fold('\u{1df40}\u{1df95}'), '\u{1df41}ss');
    assert.equal(fold('\u0000\ud7ff\ue000字😀\u{10ffff}'), '\u0000\ud7ff\ue000字😀\u{10ffff}');
    assert.equal(fold('\ud800A\udfff'), '\ud800a\udfff');
  }
});

test('全部 Unicode 标量的折叠与注入结果一致，非恒等映射摘要固定到 Unicode 18.0.0', () => {
  // 直接从原始 C、F 记录逐行取源标量小写十六进制、空格、目标 UTF-8 和换行。
  const digest = createHash('sha256');
  let changed = 0;
  for (let cp = 0; cp <= 0x10ffff; cp++) {
    if (cp >= 0xd800 && cp <= 0xdfff) continue;
    const raw = String.fromCodePoint(cp);
    const folded = foldFamily(raw);
    assert.equal(injected(raw), folded);
    if (folded === raw) continue;
    assert.equal(foldFamily(folded), folded);
    changed++;
    digest.update(cp.toString(16) + ' ' + folded + '\n');
  }
  assert.equal(changed, 1606);
  assert.equal(digest.digest('hex'), '8d241c08f04d7c02bd6f7f44a7b5a0353934345040825efe74206c0878c50c14');
});
