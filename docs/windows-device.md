# Windows 同机离屏对照

在同一台 Windows x64 机器上交替启动 Flutter 发布版和系统 WebView2。两端读取相同的原创日文网页和锁定字体。此工具只使用独立进程、不可见窗口和新的浏览器数据目录。它不会接入 Fushi 的用户数据库。

## 复跑

使用 Windows x64、PowerShell 7、Visual Studio 2022 的 x64 开发者环境、Node 24.2 以上、Flutter Windows 工具链、Rust MSVC 工具链、.NET 8 SDK 与稳定版 WebView2 运行时。在仓库根目录执行。Flutter 构建复用本机 pub 缓存，WebView2 使用本机 NuGet 缓存中的 `Microsoft.Web.WebView2 1.0.2792.45`。首次准备依赖时，先在可联网的环境中缓存 [Flutter 工程依赖](../conformance/hosts/device/windows/flutter/pubspec.yaml) 与 [WebView2 工程依赖](../conformance/hosts/device/windows/webview2/FlWebBench.csproj)。

```powershell
node conformance/fonts/fetch_fonts.mjs
node --test conformance/hosts/device/windows/*.test.mjs
./conformance/hosts/device/windows/build.ps1 -Batch 01
node conformance/hosts/device/windows/run.mjs run 01 4
node conformance/hosts/device/windows/run.mjs report 01
```

构建前选择尚未使用的编号，从 01 开始，不足两位补零。构建在 `target/windows-host-01` 生成两个程序、输入清单和版本信息。正式数据写入 `conformance/out/windows-host-01`。每次运行使用新批次，同批不续跑。采样时停止其他构建和性能测试。第二个数字为轮数，每轮 72 个进程、8,724 帧。奇数轮每组先测 Flutter，偶数轮先测 WebView2。

## 操作及完整性

| 内容 | 本端操作 | 每轮每组每端帧数 |
|---|---|---:|
| 阅读器 | 48 段、1,488 个学习单位。字号 20 与 16 交替，沿块轴每次滚动 24 px，再建立分页，按 1、2、1、0 往返 | 122 |
| 弹窗、SRS | 命中脚本按钮，展开收起或翻面，核对目标词，再滚动和整屏进退 | 121 |
| 歌词、漫画 | 分别按词或按位置切换高亮，随后移除标记、滚动和整屏进退 | 121 |
| 小工具 | 重排字号、滚动和整屏进退 | 121 |

共六类，每类覆盖横排、从右向左竖排，以及明、暗、纸色三种主题。每个新进程首帧一次，随后完整重载 30 次、重排或交互 30 次、滚动 30 次、翻页或整屏进退 30 次。阅读器另测首次分页。视口为 440 × 620 CSS px，DPR 2。网页和原生操作都核对目标状态。阅读器复用位图时核对申报的文档号、已交付的修订号和目标帧像素。朗读节点复用标志与版本号分别校验。

[输入生成器](../conformance/hosts/device/windows/scenarios.mjs)限定正文、脚本、操作、颜色和字体。构建时核对完整清单，随后将清单摘要写进两个程序。WebView2 只允许内存中的文档和字体。Flutter 加载随包的 `fl_dart.dll`，只给静态内容提供字体资源，只有弹窗和 SRS 开启脚本。

每帧核对 880 × 1,240 的 RGBA 像素数、纸色与正文墨色面积。翻页、滚动及交互后必须出现变化，回到同状态的画面和跨轮重放必须逐字节稳定。两种排版器可以有不同断行和抗锯齿。

每份原始记录都绑定启动进程和内容摘要。未完成、中断、串组、重复样本、字体或程序发生变化均阻断汇总。独立 `report` 只读记录和仓库固定计划，已有 `report.json` 须与复算结果一致。设备信息、进程记录、原始 JSONL 与浏览器目录只留在本机。

## 计时边界

- 两端先备好窗口环境、清单和字体字节。冷测包括原生库和工作线程初始化或 WebView2 环境与控件创建。进程启动及采样后的校验与写盘在计时外。
- `readyUs` 计到 Flutter 的 `RenderRepaintBoundary.toImage` 返回，或 WebView2 的 `CapturePreviewAsync` 返回 PNG。后者含截图编码。两端的 `rgbaUs` 均计到可读取的 RGBA 像素。WebView2 还需解码 PNG。不能由此推断屏幕呈现延迟、触屏帧率或单独的排版耗时。
- 各组分别报告样本量、最近秩 P50、P95 及最大值。阅读器另列首两次前进与其余往返。每轮只有一个冷测和一次首次分页，小样本的 P95 可能等于最大值。
- 内存取进程工作集。Flutter 统计宿主，WebView2 统计宿主、浏览器与当前顶层渲染器。按每一帧读回附近的当前值求和，取各轮峰值。各进程生命周期峰值另列，不相加。共享页可能重复计数，独立 GPU 等进程未计入。`slower` 保留 Flutter 的 RGBA 读回分位和采样内存较高的项目，`slowerReady` 另列图像就绪分位。

这组离屏结果只用于定位性能问题。移动真机合成、实际应用交互、系统读屏和真实语料的放行条件见[联测记录](integration-acceptance.md)。macOS 与 WKWebView 的独立方法见[阅读器同机对照](reader-device.md)。
