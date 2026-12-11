# 对照标准

「完美实现」在本项目里只有一个含义：**全自动对照全部通过**。本文定义对照的三层标准、参考端、矩阵和流水线。

## 三层标准

| 层 | 比什么 | 通过条件 | 为什么能严格 |
|---|---|---|---|
| **L1 布局几何** | 每个元素的 border box；每个文本节点里每个扩展字素簇（UAX #29）的矩形 | 四个分量与参考端相差都 ≤ 1/64 CSS px（Chromium `LayoutUnit` 精度） | 两端用同一批锁定字体、同源整形算法（HarfBuzz 系），字形前进宽度本应完全一致 |
| **L2 像素** | Fushi 里 Flutter（Impeller）最终画面 vs 参考端截图 | 非字形边缘像素零差异；只放宽字形边缘的抗锯齿 | Skia 与 Impeller 光栅化不同，逐像素全等做不到也没意义；但颜色、背景、装饰线、遮挡错误都在非边缘区 |
| **L3 规范自测** | W3C WPT reftest（测试页与参考页都由我们自己渲染） | 像素完全相等 | 同一个引擎画两遍，没有光栅化差异 |

不和浏览器做「整张截图逐像素全等」：那条标准永远是红的，也说明不了任何问题。

## L1 转储格式

格式定义在 `crates/fl_tree`（`fl-tree/1`），参考端和被测端都输出它：

- 元素路径 `path`：从 `<html>` 起每层取「在父元素的元素子节点里的下标」，用 `/` 连接，根为空串；
- 文本按 DOM 文本节点记录（`node_index` 是在父元素全部子节点里的下标），每个字素簇记 UTF-16 偏移和 `getClientRects()` 等价的矩形列表；
- `head` / `script` / `style` / `title` / `template` / `noscript` 内的文本不导出；
- 带脚本的用例：两端都执行脚本，导出的是 `load` 之后的布局（交互步骤见 [dictionaries.md](dictionaries.md#脚本)）。

比对：`cargo run -p fl_conformance -- diff <参考.json> <被测.json>`，输出全部不一致（JSON），退出码 0 = 通过。

### 简体中文断行候选引擎

先用 `node conformance/fonts/fetch_fonts.mjs` 下载锁定字体，再运行 `node conformance/reference/check_kinsoku.mjs`。此命令让 Rust 被测端独立解析语料并输出布局树和 PNG，运行核心组合与两两覆盖。结果写入 `conformance/out/kinsoku-results.json`。加 `--core` 可只查核心组合并另存核心报告。

L2 结合两张辅助参考截图来识别字形边缘。一张移除字形填充，一张在透明底上绘制不透明字形，确认像素是否被字形部分覆盖。覆盖率图还在视口右侧与底部各取一个设备像素，用于识别被视口裁掉的字形边缘。L3 对被测端生成的测试页与参考页逐像素比较。报告记录各层差异和格子通过数。

加 `--flutter` 时，测试程序将 Rust 输出的字形路径交给启用了 Impeller 的 Flutter 测试进程绘制，报告写入 `conformance/out/kinsoku-flutter-results.json`。如果 Flutter 未加入 PATH，可用 `FLUTTER` 指定可执行文件。此测试进程验证绘制命令，Fushi 的产品页面接入另行验证。

Windows 候选端用原生 Skia 字体度量取得竖排字形的墨迹上缘，并按 CSS 字号乘设备像素比选择全覆盖字色的合成精度。绘制仍由测试指定的渲染器执行。 [竖排字形原点](https://chromium.googlesource.com/chromium/src/+/main/third_party/blink/renderer/platform/fonts/opentype/open_type_vertical_data.cc) · [Skia 字形蒙版尺寸上限](https://skia.googlesource.com/skia/+/fffef10476400601a867fb75f005c495414e1f84/src/core/SkScalerContext.cpp)

## 参考端

`conformance/reference/extract.mjs`：只用 Node 内置模块，直连 Chrome DevTools Protocol 驱动无头 Chromium（Chrome / Edge），输出 L1 JSON 和 L2 PNG。

**确定性保护**：页面里任何文字用到非 `@font-face` 锁定字体（`CSS.getPlatformFontsForNode` 报 `isCustomFont=false`），或字体加载失败，该用例直接判失败，不产出参考答案。

第二参考端（WebKit，经 Playwright WebKit 或 WPE）待接入；两端不一致的点按 [GOVERNANCE.md](../GOVERNANCE.md) 的仲裁顺序登记进 `conformance/divergences.toml`。

## 锁定字体

`conformance/fonts/fonts.json` 固定到 google/fonts 的一个提交，逐文件校验 sha256。`fetch_fonts.mjs` 下载到 `conformance/fonts/files/`（不入库）。用例里用 `var(--fl-font-<文字>)`，不写通用族。

## 矩阵

`conformance/matrix.toml`：视口 × 设备像素比 × 基准字号 × 行高 × 横竖排 × 主题 × UI 缩放。`[[core]]` 组合每个用例必跑，其余维度用两两覆盖（pairwise）生成。

简体中文断行候选端用 `data-fl-matrix-writing-mode` 让语料选择受矩阵书写方向控制的块。主题使用 `conformance/themes.json` 的纸色与字色，UI 缩放乘到根字号上，CSS 像素与设备像素比仍按各自维度解释。

## 语料

| 目录 | 内容 |
|---|---|
| `corpus/smoke/<文字>/` | 每个 T0 文字的冒烟用例（覆盖守卫要求至少一个） |
| `corpus/wpt/` | 从 WPT 引入的 css-writing-modes / css-ruby / css-text / css-text-decor / css-fonts 子集（待接入） |
| `corpus/dict/<格式>/` | 词典条目冒烟用例（MDX / Yomitan / DSL / StarDict，原创内容，含带脚本的 MDX 条目）；真实词典只在本机对照，见 [dictionaries.md](dictionaries.md) |
| `corpus/fuzz/` | 按 CSS 子集随机生成的用例，失败的自动 delta 缩减后收进来（待接入） |

## 守卫

- **只升不降**：`conformance/ratchet.json` 每个「文字/特性」格子的通过数，CI 里下降即红。
- **词典格式覆盖**：见 [dictionaries.md](dictionaries.md#守卫)。
- **语言覆盖**：`conformance/ui_locales.txt`（Fushi 界面语言）每个都映射到 T0 文字；每个 T0 文字有冒烟用例；每个 T0 特性有守卫格子。

## 切换门槛

见 [GOVERNANCE.md](../GOVERNANCE.md#切换门槛)：某类内容的语料 × 全矩阵 × 全 T0 格子三层 100% 才切换。
