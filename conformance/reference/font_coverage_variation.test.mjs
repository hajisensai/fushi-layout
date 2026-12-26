import assert from 'node:assert/strict';
import test from 'node:test';
import { findFontProblems } from './font_coverage.mjs';

test('findFontProblems：簇内后续 VS16 不能跳过覆盖首字却缺少其余字符的族', () => {
  const coverage = new Map([
    ['lead', [{ ranges: null, cmap: new Set([0x1f3f3]) }]],
    ['full', [{ ranges: null, cmap: new Set([0x1f3f3, 0x26a7, 0x301]), emojiVariants: new Set([0x1f3f3, 0x26a7]) }]],
  ]);
  /** @param {string} text @param {string[]} [loadedFamilies] @returns {string[]} */
  function check(text, loadedFamilies = ['Lead', 'Full']) {
    return findFontProblems({
      usages: [{ families: 'Lead, Full', text, where: 'p' }],
      faces: loadedFamilies.map((family) => ({ family, status: 'loaded' })),
      unknown: [],
    }, coverage);
  }
  for (const suffix of ['', '\uFE0E', '\uFE0F']) {
    assert.match(check('🏳\u200D⚧' + suffix).join(), /U\+26A7 不在「Lead」里/);
  }
  // 相同码位再次出现，VS16 只修饰第二处；首族缺少附标仍须报告。
  assert.match(check('🏳\u200D🏳\uFE0F\u0301').join(), /U\+0301 不在「Lead」里/);
  // 首字自身要求变体，或首族已覆盖全部基字而只缺变体，仍可找下一族。
  for (const text of ['🏳\uFE0F\u200D⚧\uFE0F', '🏳\u200D🏳\uFE0F']) {
    assert.deepEqual(check(text), []);
    assert.match(check(text, ['Lead']).join(), /锁定字体「full」没有以 @font-face 加载/);
  }
  // 首字符的变体可用时，后继字符的 VS16 仍不能掩盖缺字。
  coverage.get('lead')[0].emojiVariants = new Set([0x1f3f3]);
  assert.match(check('🏳\uFE0F\u200D⚧\uFE0F').join(), /U\+26A7 不在「Lead」里/);
});
