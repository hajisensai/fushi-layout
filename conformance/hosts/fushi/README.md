# 查词弹窗和整条阅读的快照复核

这套工具在本机按 [Fushi 宿主对照](../../../docs/conformance.md#fushi-宿主对照本机) 加载导出物。报告区分活页是否定格成功、快照是否忠实、引擎是否匹配快照。浏览器差异用于诊断，产品切换仍按[治理规则](../../../GOVERNANCE.md#切换门槛)验收。

## 在本机复核

先用 `node conformance/fonts/fetch_fonts.mjs` 下载锁定字体，用 `run.mjs export` 生成抽样清单和数据。导出物、活页布局、快照、截图及结果只能存放在本机忽略目录或仓库外，不能随 PR 发布。设置 `FUSHI_REPO`、`FUSHI_ARTICLE_REPO` 和 `CHROME` 后可执行以下命令。

~~~sh
node conformance/hosts/fushi/run.mjs snapshot --pixels
node conformance/hosts/fushi/run.mjs engine --pixels
node conformance/hosts/fushi/run.mjs report
~~~

只核对布局时，两步均省略 `--pixels`，无须另抓活页截图。离线采样时两步均传 `--offline`。`--only` 可选择已完成快照中的子集，报告会注明仅供调试。重录子集后要重新生成完整快照，才能对整批计分。

## 用真实 Fushi 资源和原创条目复测

设置 `FUSHI_REPO`、`CHROME` 和 `FL_ENGINE` 后，执行 `node conformance/hosts/fushi/verify_public_snapshots.mjs`。如未指定 `FUSHI_ARTICLE_REPO`，整条阅读也从 `FUSHI_REPO` 取脚本和样式。该命令不需要数据库、词典或 Dart 插件。它会创建新的本机忽略目录，绝不向语料库复制应用资源。

四份原创输入生成八页，涵盖 MDX 样式的 HTML、Yomitan 形态的释义、多条混排、横排与竖排整条阅读。工具逐页核查快照、可定位正文与尾批是否齐全，要求至少一份横排和一份竖排实测。若应用根据正文将竖排请求改成横排，按实际容器的 `writing-mode` 标明未测，不将这页计入竖排通过率。

## 如何判定

- 定格时保存样式表的启用、媒体条件和规则，按控件的实际选中状态生成静态标记。保留 `pre`、`listing`、`textarea` 的首换行和正文中的回车。嵌套链接按记录的恢复数量核对。
- 子文档由内向外定格。滚动偏移、模态对话框、已打开的弹出层、构造样式表变动、未能还原的子文档和不可静态表达的表单状态，都会令整页失真。仍连接且已取得绘图上下文或已移交离屏的画布也保守排除，不能据此断言存在可见笔迹。页面脚本错误或被拦截的请求同样单列。
- `--pixels` 先用同版 Chromium 严格比较活页与快照截图。仅几何和像素都保真的用例参与引擎 CPU L2 诊断。活页 PNG 写入本机工作目录下的 `live` 子目录。检测到实时编辑、表单状态丢失或子文档未能还原时不保存该页的新截图。不要将工作目录当成脱敏产物。
- 工具显式限定引擎的外部资源根为仓库锁定字体目录。临时 HTML 与仓库在不同磁盘时也能加载锁定字体。词典媒体与样式由宿主内联。
- 快照凭据将本轮导出、组装后的宿主、定格 HTML、活页布局和状态绑定在一起。开始重录时，工具先将下游结果标记为失效。引擎报告也绑定本轮清单和逐项结果。缺页、错版、比对退出码与输出矛盾、重录中断时不能用旧文件补齐。旧版无清单报告只作历史记录。

## 原创回归

将 `CHROME` 和 `FL_ENGINE` 分别指向本机 Chromium 和已构建的 `fl-engine`，`fl-conformance` 与引擎放在同一目录。回归通过临时的原创宿主和样本自行采集，不读取已导入的词典。

~~~sh
node --test --test-concurrency=1 conformance/hosts/fushi/snapshot*.test.mjs
~~~

其中焦点色样本的活页和定格页几何相同，24 × 24 像素的色块却有差别。测试要求保真复核找出全部 576 个差异像素，并阻止该页参与引擎计分。
