# fushi-layout

**A native HTML/CSS layout engine in Rust, built for text in every script, and checked against real browsers automatically.**

It takes HTML and CSS and lays them out: line breaking, shaping, bidi, vertical writing, ruby. Hosts can draw the positioned glyphs and rectangles in the display list with their own renderer. The command-line tool also includes CPU renderers for pixel comparisons.

## 项目进度 · Progress

截至 2026-12-14，**23 个格子有认领记录，22 个已有相关 PR 合入**，繁中注音 [#97](https://github.com/hajisensai/fushi-layout/pull/97) 待合并。[参与认领 →](CONTRIBUTING.md)

全仓 issue　[10 个已完成](https://github.com/hajisensai/fushi-layout/issues?q=is%3Aissue+is%3Aclosed+reason%3Acompleted) · [25 个仍开放](https://github.com/hajisensai/fushi-layout/issues?q=is%3Aissue+is%3Aopen) · [1 个不再计划处理](https://github.com/hajisensai/fushi-layout/issues/63)

| 主线目标 | L1 全过格子 | 进度 | 距目标还差 |
|---|---:|---|---|
| [T0 · 8 种界面文字](docs/scripts.md) | 40/46 | `█████████░` 87.0% | 6 格，16 项检查 |
| ↳ 其中东亚排版（日、中、韩） | 22/26 | `████████░░` 84.6% | 4 格，12 项检查 |
| [T1 · 18 种扩展文字](https://github.com/hajisensai/fushi-layout/issues/99) | 31/38 | `████████░░` 81.6% | 7 格，30 项检查 |
| [词典 · 4 种格式](docs/dictionaries.md) | 0/37 | `░░░░░░░░░░` 待测 | 37 格待建立有效基线 |
| **合计** | **71/121** | `██████░░░░` **58.7%** | **13 格未全过，37 格待测** |

[主线基线 `fa4591b`](https://github.com/hajisensai/fushi-layout/blob/fa4591b02152ffcfd8f19a64f19647cc734d3820/conformance/ratchet.json) 中有 **500/546** 项 L1 检查通过。每格代表一项文字特性或词典能力，至少有一项检查且全部通过才算全过。`0/0` 记为待测。[Linux 和 Windows 的差异](https://github.com/hajisensai/fushi-layout/issues/111)仍需复核。

<details>
<summary>展开查看认领人、已合并的工作和剩余格子</summary>

按下列 issue 中明确认领的格子去重，同一格的多次修复只计一次。认领记录包含已交付的子任务，接手前请查看对应讨论。

| 讨论 | 认领人及相关工作（链接指向已合并 PR） | L1 全过 | 仍有差异的特性 |
|---|---|---:|---|
| [拉丁 #9](https://github.com/hajisensai/fushi-layout/issues/9) | Hanwill-3139 [大小写](https://github.com/hajisensai/fushi-layout/pull/73)<br>jiongzzzz214-spec [文本装饰](https://github.com/hajisensai/fushi-layout/pull/83)、[断行](https://github.com/hajisensai/fushi-layout/pull/88) | 6/7 | `text-transform` |
| [西里尔 #10](https://github.com/hajisensai/fushi-layout/issues/10) | Hanwill-3139 [组合符](https://github.com/hajisensai/fushi-layout/pull/77)<br>jiongzzzz214-spec [文本装饰](https://github.com/hajisensai/fushi-layout/pull/82) | 4/4 | — |
| [阿拉伯 #11](https://github.com/hajisensai/fushi-layout/issues/11) | Hanwill-3139 [附标](https://github.com/hajisensai/fushi-layout/pull/93)、[双向排版](https://github.com/hajisensai/fushi-layout/pull/95)<br>jiongzzzz214-spec [两端对齐](https://github.com/hajisensai/fushi-layout/pull/90) | 5/6 | `bidi` |
| [泰文 #12](https://github.com/hajisensai/fushi-layout/issues/12) | Hanwill-3139 [词典断行](https://github.com/hajisensai/fushi-layout/pull/86) | 3/3 | — |
| [日文 #13](https://github.com/hajisensai/fushi-layout/issues/13) | Hanwill-3139 [横排](https://github.com/hajisensai/fushi-layout/pull/68)、[纵中横](https://github.com/hajisensai/fushi-layout/pull/74)、[注音](https://github.com/hajisensai/fushi-layout/pull/72)<br>jiongzzzz214-spec [着重号](https://github.com/hajisensai/fushi-layout/pull/89)、[竖排注音](https://github.com/hajisensai/fushi-layout/pull/92)、[标点挤压](https://github.com/hajisensai/fushi-layout/pull/98) | 8/9 | `font-fallback` |
| [简中 #14](https://github.com/hajisensai/fushi-layout/issues/14) | zitons [禁则](https://github.com/hajisensai/fushi-layout/pull/40)<br>Hanwill-3139 [字体回退](https://github.com/hajisensai/fushi-layout/pull/75)<br>jiongzzzz214-spec [竖排](https://github.com/hajisensai/fushi-layout/pull/84)、[注音](https://github.com/hajisensai/fushi-layout/pull/94) | 6/6 | — |
| [繁中 #15](https://github.com/hajisensai/fushi-layout/issues/15) | jiongzzzz214-spec 注音（待合并） | 4/6 | `ruby`、`vertical` |
| [韩文 #16](https://github.com/hajisensai/fushi-layout/issues/16) | Hanwill-3139 [字体回退](https://github.com/hajisensai/fushi-layout/pull/76) | 4/5 | `font-fallback` |
| [T1 #99](https://github.com/hajisensai/fushi-layout/issues/99) | samutw [希腊文大小写](https://github.com/hajisensai/fushi-layout/pull/102) | 31/38 | [老挝文](https://github.com/hajisensai/fushi-layout/issues/112) 2 格、蒙古文 2 格、Emoji 3 格 |
| [词典 #6](https://github.com/hajisensai/fushi-layout/issues/6) | jiongzzzz214-spec [MDX 网页字体语料](https://github.com/hajisensai/fushi-layout/pull/80) | 待测 | MDX 21 格、Yomitan 6 格、DSL 和 StarDict 各 5 格 |

</details>

**距离替换 WebView** · 查词弹窗 → 歌词 / Anki 模板 → 阅读器。各场景都要在全矩阵、全部 T0 格子上通过 [L1、L2、L3 三层验收](GOVERNANCE.md#切换门槛)。T0 的验收清单目前勾选 **0/46** 格。

[开发分支 #85](https://github.com/hajisensai/fushi-layout/pull/85) 的 Windows Skia 对照记录为 L1 **3000/3000**、L2 **3000/3000**、原始 L3 **958/990**，还差 **32** 项。该分支的 L2 使用 CPU 绘制，Flutter 最终画面仍待验证。

## Why

A WebView is a whole browser. Using one just to show your own HTML costs a lot:

- a heavy process and slow first paint;
- focus and keyboard trouble at the boundary with the host UI;
- rendering that differs from platform to platform;
- layout you cannot inspect or test from the host side.

This engine is for content you control: reader pages, dictionary entries, lyrics, card templates. It is not a general-purpose browser. Arbitrary websites still belong in a real browser engine.

## Goals

- **Every major script.** The first tier is Latin, Cyrillic, Arabic, Thai, Japanese, Simplified Chinese, Traditional Chinese and Korean. Eighteen more follow, including Hebrew, Devanagari, Bengali, Tamil, Khmer, Myanmar, Mongolian and Tibetan.
- **East Asian typography done properly.** This covers `writing-mode: vertical-rl`, ruby, line-breaking rules (kinsoku), punctuation compression and tate-chū-yoko.
- **Real-world dictionary content.** Entries from MDX/MDD, Yomitan, DSL and StarDict dictionaries must render correctly, including their CSS. The offline harness runs trusted MDX test scripts, including jQuery, with an embedded JS engine and a DOM subset. Keep scripting disabled for imported content.

## How correctness is measured

Correctness is not judged by eye. Every test page is rendered by reference browsers (headless Chromium, with WebKit as a second opinion) and by this engine, and the results are compared automatically. Each page runs across a matrix of viewport size, pixel density, font size, line height, writing mode, theme and UI scale.

| Layer | What is compared | Pass condition |
|---|---|---|
| L1 geometry | the rect of every box and every grapheme cluster | within 1/64 px of the reference |
| L2 pixels | the final frame vs a reference screenshot | identical except at glyph edges |
| L3 spec | WPT reftests | pixel-identical |

Fonts are pinned and hash-checked. A test that falls back to a system font fails instead of producing a reference. Each "script × feature" cell has a ratchet, so its pass count can only go up. A content type is considered done only when it passes 100%. Details: [docs/conformance.md](docs/conformance.md).

## Status

HTML parsing, style, shaping, layout and CPU painting run end to end. The [versioned display frame](docs/display.md) and the `fl-tree/1` conformance export share a layout pass. The offline dictionary harness can run scripts in [fl_script](crates/fl_script/README.md). See [engine verification](crates/fl_engine/README.md) for the full matrix, optional Windows renderer and remaining limitations. [WPT diagnostic runs](conformance/corpus/wpt/isolate_reftests.md) are reported separately.

## Quick start

Requires Rust 1.85+, Node 22+, and Chrome or Edge.

```sh
cargo test                                         # engine and harness tests, coverage guards
node conformance/fonts/fetch_fonts.mjs             # download pinned fonts (sha256-checked)
node conformance/reference/extract.mjs             # build reference dumps with local Chrome/Edge
cargo run -p fl_engine -- page.html --out actual.json
cargo run -p fl_conformance -- diff reference.json actual.json
```

`fl-conformance batch` runs the whole corpus across the matrix; run `fl-conformance --help` for every subcommand.

## Documentation

- [docs/architecture.md](docs/architecture.md): engine design and crate layout
- [docs/conformance.md](docs/conformance.md): comparison rules, matrix, arbitration between browsers
- [docs/scripts.md](docs/scripts.md): script tiers and per-feature progress
- [docs/dictionaries.md](docs/dictionaries.md): dictionary formats and capabilities
- [docs/matrix-injection.md](docs/matrix-injection.md), [docs/interaction-steps.md](docs/interaction-steps.md): how test variants and scripted interactions are defined

## Contributing

Pick a script or a feature, claim the issue, and fix things one class at a time. See [CONTRIBUTING.md](CONTRIBUTING.md) and [GOVERNANCE.md](GOVERNANCE.md). Issues and PRs in English or Chinese are both welcome.

## License

MPL-2.0. See [LICENSE](LICENSE). The test fonts are under OFL-1.1; they are downloaded by script and not stored in the repo.

## 中文简介

用 Rust 写的原生 HTML/CSS 排版引擎，目标是覆盖所有主要文字，包括竖排、注音和词典条目，并且全自动地与真实浏览器对照验证。引擎已接入七维布局、绘制和 WPT 对照，宿主切换仍需通过所有验收项。欢迎认领文字或特性，中英文 issue / PR 都可以。

---

Built first for [Fushi](https://github.com/hajisensai/Fushi), an immersion language-learning suite, with the goal of replacing the WebViews used for reading and dictionary lookup once conformance is verified.
