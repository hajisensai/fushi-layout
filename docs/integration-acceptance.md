# 桌面联测与生产切换条件

2026-12-29，Windows x64，Flutter 3.50.3。对照起点为 [引擎 #301 的 c59982ef](https://github.com/hajisensai/fushi-layout/commit/c59982ef8008aa19de8a2c529c989dd7ba8c5521)。应用端使用 [Fushi #5986](https://github.com/hajisensai/Fushi/pull/5986) 的桌面试用绑定。公开模板另用清单锁定的 Fushi 版本。

**目前 0/6 类具备整类切换证据。** 桌面试用覆盖 EPUB 与查词。独立阅读器可直接调用 Windows 原生库。应用试用仍走随包宿主进程，视觉小说和歌词沿用原渲染路径。

## 六类内容实测

| 内容 | 这批输入验证了什么 | 切换前还要验证什么 |
|---|---|---|
| 查词弹窗 | 公开模板 1 页。真实弹窗脚本加原创输入得到 8 页，定格前后的几何和像素均一致。应用试用绑定通过亮暗两色的混排、查词和音频请求测试 | 在目标设备验证真实词典分组、弹窗与整条阅读、长条目、交互及资源策略。音频请求测试只核对目标，不播放音频 |
| 歌词和有声书 | 横排、竖排模板 2 页，正文、搜索、选区和脚本检查通过 | 播放时钟、后台恢复、换句、跨页跟随和长时间滚动 |
| 阅读器 | 2 本原创书、4 章、8 组设置。1,168 个学习位置和 128 次恢复通过。桌面进程与进程内绑定分别跑通 8 组旧书签往返 | 在用户授权的书库样本和设备上走查插图、复杂注音、连续流、对开、换向、旧存档与系统读屏 |
| Anki / SRS | 正反面 2 页。答案页收起时隐藏释义不进入语义树或搜索，展开后全部检出，再收起后消失 | 实际复习流程、输入法、各模板脚本、媒体、撤销与焦点 |
| 漫画叠加层 | 鼠标与触屏各横竖两页，共 4 页。逐字方向、查找和触屏翻页手势分工通过 | 设备缩放、旋转、翻页时的图文配准和触控 |
| 小工具 | 样式预览 1 页，核对脚本关闭状态、内容和画面 | 其他工具实际入口、输入、剪辑与导出 |

[五类公开模板](../conformance/hosts/corpus/README.md#复跑-fushi-的公开模板)由固定版本应用生成，18 份文件逐项符合摘要。Chrome for Testing 158 和 Chrome 159 分别与原生宿主运行同一批 10 页，每轮 26 次正向搜索、2 次折叠态负向搜索、61 个原生语义节点。所有带脚本的页面均未静态回退。两轮使用相同样本，分母仍为 10。

[弹窗快照](../conformance/hosts/fushi/README.md)中一次请求竖排后被应用自动切回横排，只计入快照保真，不计入该方向的引擎对照。其余 7 份对 Chrome 严格几何通过 2 份，CPU 像素通过 0 份。[阅读器样书](../conformance/hosts/reader/README.md)对 Chrome 严格几何通过 12/24 份连续流和 4/8 份分页诊断。锚点与截图分别计分。两份原创字典页面在 360×640、DPR 2 下的独立行首分别为 27、16 个，Q0 文本、Q1 含断点和 Q2 各通过 2/2。

## 引擎回归

| 检查 | 改动前 | 本次 |
|---|---:|---:|
| 视口溢出传播、边距折叠与两种竖排的独立小样 | 9/17 | 17/17 |
| 核心矩阵，Chrome 159 严格 L1 几何 | 1,214/1,731 | 1,215/1,731 |
| 核心矩阵，CPU 绘制对 Chrome 159 截图 | 104/1,731 | 104/1,731 |
| 核心矩阵，自绘 WPT | 99/99 | 99/99 |
| 两两覆盖，自绘 WPT | 989/990 | 990/990 |

前后三组核心对照复用同一套参考文件，均采用 Exact 与 tiny-skia。逐项比对 3,561 条结果，没有从通过变为失败的项。`cjk-counter-styles.html` 的纸色大视口严格几何恢复，通过数变化属于引擎回归页。登记格子分母与计分未变。关键清单保留 54 条历史 Chrome L2 差异，无漏测或关键自绘失败。

按 [CSS Overflow 3 §3.3](https://www.w3.org/TR/css-overflow-3/#overflow-propagation) 从原始文档确定视口的溢出来源，避免匿名栏组改变滚动归属。分数 DPR 下按设备格线统一直角盒、边框内外沿与裁剪。先前 `available-size-001` 在 1.5 倍下有 90 个像素露出底色。新增测试还覆盖相邻奇偶宽色块、不同缩放、共享边框与裁剪。

## 复测

从仓库根目录运行。四层标准和跨平台检查见[对照文档](conformance.md)，Windows 打包见 [Flutter 绑定](../bindings/flutter/README.md)。

```sh
node conformance/fonts/fetch_fonts.mjs
node tools/preverify.mjs
node crates/fl_engine/scripts/conformance.mjs --wpt-only --full --jobs 2
cargo build --locked --release -p fl_host --example fl_view_host
```

将 `FUSHI_LAYOUT_ROOT` 设为本仓绝对路径，然后在备好应用依赖的 Fushi 检出内进入 `fushi/`，运行下列 PowerShell 命令。测试从本地读取锁定字体和已构建的宿主，调用应用的组词、阅读器学习单位计算及绘制绑定。缺少宿主会失败。

```powershell
dart tool/heavy.dart -- flutter test --no-pub -r expanded `
  "--dart-define=FUSHI_LAYOUT_ROOT=$env:FUSHI_LAYOUT_ROOT" `
  "$env:FUSHI_LAYOUT_ROOT/conformance/hosts/fushi/desktop_trial_test.dart"
```

## 放行前还缺的共同证据

逐类按[治理规则](../GOVERNANCE.md#切换门槛)保留同一候选版本的八路确定性结果、真实语料的分组质量指标、真机最终画面、核心交互、无障碍与同设备首字、翻页、滚动 P50/P95 和内存数据。桌面组件回读不能代替移动端合成与系统辅助技术验证。满足条件后按内容类型启用，保留整类回退开关并观察一个发布周期。私有书籍、词典正文、快照和本机路径不进入 PR。
