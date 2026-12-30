# 本机文档级汇总

复用 [Fushi 弹窗](../../../docs/conformance.md#fushi-宿主对照本机) 和 [阅读器](../reader/README.md) 的 Chromium 与引擎 fl-tree/2 文件。运行前固定输入范围、样本数、文字、方向、格式和组合。真实清单、转储及断点文件保留在仓库外或忽略的 `conformance/local-dict/`，不要提交。

```sh
cargo build -p fl_conformance
node --test "conformance/hosts/corpus/report*.test.mjs" "tools/scoreboard*.test.mjs"
node conformance/hosts/corpus/report.mjs <manifest.local.json> <fl-conformance 可执行文件>
```

默认只读取仓库的 `conformance/local-dict/` 直属的 `.local.json` 清单。若清单位于子目录或仓库外，先将环境变量 `FL_CORPUS_ROOT` 设为清单所在目录的绝对路径。清单内的 JSON 文件使用相对路径，不允许跨出清单目录。比对器限 Cargo 目标目录的 release 或 debug 下的 fl-conformance，省略时使用 release。自定义目标目录请设置 `CARGO_TARGET_DIR`。报告只含固定枚举与计数。

两端的视口宽高与设备像素比必须均为有限正数且逐项相等。采用[标准矩阵编号](../../../docs/matrix-injection.md#variant-id-格式)时，三项还须与编号一致，带 `-stepN` 的交互步也适用。宿主自定义编号按完整名称匹配，不从名称片段推断视口。错配按输入错误计数。

同一入口支持 `popup`、`reader`、`srs`、`lyrics`、`manga`、`tools`。一类一份清单，分组顺序由清单预先确定，输出只包含组序号、最低数量和计数。下面的 `v` 在实际使用时须替换为完整 variant。每个文档只出现一次，必测组合全过才计通过。缺样本、坏文件和工具错误返回 2，有失败或缺断点返回 1，静态检查全过返回 0。

```json
{"category":"reader","groups":[{"minimum":1,"variants":["v"],"documents":[
  {"id":"d01","samples":{"v":{"reference":"ref/a.json","actual":"out/a.json","breaks":"breaks/a.json"}}}
]}]}
```

文档与组合编号不能只含空白。参考端和被测端的 `case_id` 必须是非空白字符串，提供断点文件时三方均按原值匹配。空白的 `case_id` 按输入错误计入该变体，不公开编号或来源路径。

同一清单内，完成比对的参考端与被测端转储文件各只能使用一次，跨组也适用。更换文档 ID、另一端的文件、路径分隔符或硬链接名称不能重复计数。重复使用时清单无效，返回 2 且不生成汇总。文件系统不提供文件号时只能按路径检查，独立副本仍需在抽样时去重。

可选的独立断点文件需包含同一 `case_id`、`variant`、`reference` 与 `actual`。两端分别提供 `lines` 和 `columns`，按阅读顺序列出每行与每栏首个可见字素的三元组 `[元素路径, 文本节点下标, UTF-16 偏移]`，单栏也需记录起点。每个锚点必须唯一对应一个有正宽、正高矩形的字素，不能使用仅有零面积矩形的折叠空白。每端的首栏从首行开始，栏首必须按顺序出现在行首列表中。锚点歧义、重复或本端行栏矛盾按输入错误处理。两端各自有效再逐项比对。检查器无法证明外部提供的断点列表没有漏项，验收前还需核实采集端。未提供独立证据时几何候选保持未验证。

`documents` 是清单中的文档数，漏测不会缩小分母。`insufficient` 只表示该组文档数低于 `minimum`，不能据此判断所有组合都已测完。缺组合或读取异常按变体计入 `errors`，即使样本数达标也返回 2。每项指标分别按文档汇总，任一组合已失败则记失败，全部通过才记通过，其余记为未验证。

`q0Text` 仅比较同构正文中有矩形的文本节点及其字素序列，不含实际绘制、脚本展开、运行时预算、可访问性或截图。无可见文本的参考页不可据此验收。Q0 运行时、Q3、交互与性能保持 null。Q 系列只作诊断，切换以 V1–V4、可见正文不丢失和真机宿主验收为准（见 [切换门槛](../../../GOVERNANCE.md#切换门槛)）。该命令不作生产切换决定。

## 公开弹窗断点诊断

在已安装锁定字体、Node ≥ 22、Rust 离线依赖和 Chrome 的仓库中运行。命令仅采集仓库内静态的 `dict/mdx/grid-table-popup.html`、`dict/yomitan/structured-content.html`，固定为 360×640、DPR 2、其余默认矩阵轴，排版使用精确字形度量。

```sh
node --test conformance/hosts/corpus/popup_breaks.test.mjs
CHROME="/absolute/path/to/chrome" node conformance/hosts/corpus/popup_breaks.mjs
```

PowerShell 中先设置 `$env:CHROME = 'C:\Program Files\Google\Chrome\Application\chrome.exe'`，再运行 `node conformance/hosts/corpus/popup_breaks.mjs`。 `CHROME` 使用你信任的本机 Chromium 可执行文件的绝对路径。Cargo 从 `CARGO`、`FL_CARGO` 或 Cargo 的安装目录读取。使用其他安装位置时请显式设定 Cargo 可执行文件的绝对路径。

工具以 `cargo test --locked --offline -j 2` 运行仅测试构建的探针，记录实际断行后的文本和字素下标，由转储器提供源节点位置。Chromium 在截图后用 `Selection.modify` 查找行首、行尾，从行首选取一个完整字素核对 UTF-16 边界。两端各自核查可见源字素的覆盖和顺序。单栏取源 DOM 阅读顺序中的首个可见字素。生成内容没有源文本锚点。此方法不适用于分页、多栏、竖排、双向重排和交互场景。

注音和行内原子盒有各自的行。原生端按行内项的源元素区分轨道，Chromium 按本端计算样式区分。行首或行尾的光标可能与内层相同，每个行序列只登记本行直接持有的首个可见字素。只有光标确实退到紧邻的行首原子盒首字，才允许从该盒后的正文开始记录外层。漏字、重复、同一序列内乱序、归属不明均只写诊断。原始观测、行首和归属路径保存在 `*.diagnostic.json`。

每次在 Cargo 目标目录下新建 `popup-breaks-*/`，编号 0 为 MDX，1 为 Yomitan。参考树为 `<case_id 去掉 .html>/<variant>.json`，引擎树为 `<编号>.actual.json`。两端独立记录均完整时才写 `<编号>.breaks.json`，完整但不一致的两份断点也原样保留。设置 `FL_POPUP_PROFILE=release` 可复用发布构建，`FL_POPUP_REQUIRE_EVIDENCE=1` 使缺测返回 1。缺测与已观测到的差异分别记录。

本轮清单 `public.local.json` 只含这两份公开输入。将 `FL_CORPUS_ROOT` 设为采集命令打印的最后一行绝对目录，在仓库根目录复跑下列命令。报告的分母独立于真实词典抽样，不能合并到历史三份本机快照中。

```sh
cargo build --locked --release -p fl_conformance
node conformance/hosts/corpus/report.mjs "$FL_CORPUS_ROOT/public.local.json"
```

## 生成试验表

将上面命令的标准输出保存到本机 JSON，先运行 `node tools/scoreboard.mjs --preview <报告.json> ...`。一类一份，所有要保留的类别必须在同一次调用提供。确认 README 的平台、版本和样本说明与本批对应后，用 `--write` 更新标记之间的表格，`--check` 验证结果。输出只含固定类别、数字和固定状态文案，其他字段不会进入表格。V1–V4 与真机宿主两列固定显示未验证，因为报告不含这些证据。脚本只生成试验表，不自动变更切换进度。

报告与 README 均以严格 UTF-8 读取。记分表逐组核对从零开始的清单序号、抽样下限和缺样状态，逐项核对分组与总计。Q2 通过必为 Q1 几何候选，几何候选必须保留可见字素序列。Q2 无法替代独立断点验证，已知几何失败也不能算作断点未验证。

## 复跑 Fushi 的公开模板

Windows 可按[独立检出与本机复测](templates-windows.md)准备应用环境。

输入来自 [Fushi cdde696](https://github.com/hajisensai/Fushi/tree/cdde696a517cb88933ac9ab876da95ddab850d6d/fushi)，使用应用自身的生成器和内置样本。查词弹窗 1 页、歌词横竖排 2 页、漫画的鼠标与触屏横竖排 4 页、卡片正反面 2 页、工具预览 1 页。阅读器的独立测试见[章节和书脊对照](../reader/README.md)。

### 生成输入

在本仓库根目录设置 `FUSHI_APP`，指向上述检出的 `fushi` 子目录。使用应用指定的 Flutter、已准备的 Dart 依赖和本机原生库。测试把结果写入随机创建的临时目录，只把 18 个文件的名字和摘要登记到 [templates.lock.json](templates.lock.json)。测试不读取用户词典、媒体、数据库或书架。

```sh
set -eu
layout="$PWD"
test "$(git -C "$FUSHI_APP" rev-parse HEAD)" = cdde696a517cb88933ac9ab876da95ddab850d6d
node conformance/fonts/fetch_fonts.mjs
node --test conformance/hosts/corpus/templates.test.mjs
(
  cd "$FUSHI_APP"
  dart tool/heavy.dart --here -- "$(command -v flutter)" test --no-pub -r expanded \
    "$layout/conformance/hosts/corpus/dart/public_templates_test.dart"
)
```

### 独立加载与比较

将输出中 `FL_PUBLIC_DIR=` 后的路径设为同名环境变量。生成与复跑须使用同一系统临时目录；只接受它实际列出的直接子目录，不能用联接、链接或转存目录。`FL_CHROME` 指向本机 Chrome for Testing。原生宿主使用 [#241](https://github.com/hajisensai/fushi-layout/pull/241) 的控制台计数与输入能力协议。可在联合工作区构建，也可将 `CARGO_TARGET_DIR` 指向提供该协议的独立构建目录。缺少协议时检查失败。不能把缺项当作零错误。

```sh
cargo build --locked --release -p fl_host --example fl_view_host
FL_CHROME="$FL_CHROME" node conformance/hosts/corpus/templates.mjs "$FL_PUBLIC_DIR"
```

- 加载前逐一检查普通文件、字节上限、锁定摘要和 UTF-8 文档。资源按页面、用途和路径单独授权。浏览器和原生宿主都只得到清单内的输入。临时目录有额外文件、文件链接、资源缺失或版本不符时直接失败。
- 两端分别核验正文、几何和资源请求。9 个有脚本的页面须无异常、控制台错误、失败断言和静态回退。原生端解码并校验整幅 PNG、语义标签、26 个正向搜索请求和版本一致的命中。查询后再次取帧，必须与查询前逐字节相同。漫画逐字检查行进方向，触屏模式把拖动留给翻页，仍须支持搜索高亮。
- 卡片答案页还要执行两次折叠标题操作。初始和再次收起时，隐藏的词性不能进入可见语义，也不能通过搜索得到选区。展开后仍逐个检查完整词表。浏览器根据实际标题和生成文本定位首个 summary，原生端按当前帧的语义坐标激活并核实修订号。不能用强制测量得到的隐藏矩形冒充可见释义。
- 报告里的 `host.css` 依次记录未知属性、未知规则、拒绝的选择器和不支持的值。保留原始计数，以便复核具体能力。两端字形和几何允许按各自的排版规则计算。本项没有用互相相等的截图代替语种规范断言。
- 这十页是可公开复跑的应用模板。真实内容抽样、同设备性能与发布切换有不同的验收条件，不能把这些页面计入用户语料。另见[五类宿主同机采样](../../../docs/host-device.md)。
