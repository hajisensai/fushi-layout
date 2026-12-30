# 在 Windows 复跑五类公开模板

输入、采样范围和输出含义见[公开模板说明](README.md#复跑-fushi-的公开模板)。在 PowerShell 7 中从 fushi-layout 根目录运行。将 `FUSHI_APP` 设为 Fushi 独立检出的 `fushi` 应用目录，将 `FL_CHROME` 设为 Chrome for Testing 的 `chrome.exe` 或 `chrome-headless-shell.exe` 绝对路径。版本取自[仓库工作流](../../../.github/actions/chrome-for-testing/action.yml)。Windows 结果单列，不能代替 Linux 的参考结果。

先按照 Fushi 的工作树说明完成 `tool/setup_worktree.ps1`，确认应用依赖、本机原生库和该版本的 Flutter SDK 已就绪。公开样本不需要登录或私有语料。

```powershell
$ErrorActionPreference = 'Stop'
$layout = (Get-Location).Path
$repo = Split-Path -Parent $env:FUSHI_APP
$lock = Get-Content -Raw -Encoding utf8 conformance/hosts/corpus/templates.lock.json | ConvertFrom-Json
if ((git -C $repo rev-parse HEAD) -ne $lock.revision) { throw 'Fushi 版本不符' }
node conformance/fonts/fetch_fonts.mjs
if ($LASTEXITCODE) { throw '未取得锁定字体' }
node --test conformance/hosts/corpus/templates.test.mjs
if ($LASTEXITCODE) { throw '模板自测失败' }
cargo build --locked --release -p fl_host --example fl_view_host
if ($LASTEXITCODE) { throw '宿主构建失败' }

$events = Join-Path ([IO.Path]::GetTempPath()) ("fl-generation-" + [guid]::NewGuid() + ".jsonl")
Push-Location -LiteralPath $env:FUSHI_APP
try {
    . "$repo\tool\flutter_sdk_env.ps1"
    $flutter = Use-FushiFlutterSdk -RepoRoot $repo
    dart tool/heavy.dart --here -- $flutter test --no-pub -r expanded `
        --file-reporter "json:$events" `
        "$layout\conformance\hosts\corpus\dart\public_templates_test.dart"
    if ($LASTEXITCODE) { throw '生成公开模板失败' }
} finally {
    Pop-Location
}
$dirs = @(Get-Content -LiteralPath $events -Encoding utf8 | ForEach-Object {
    $event = $_ | ConvertFrom-Json
    if ($event.type -eq 'print' -and $event.message -match '^FL_PUBLIC_DIR=(.+)$') { $Matches[1] }
})
if ($dirs.Count -ne 1) { throw '本轮未获得唯一的模板目录' }
node conformance/hosts/corpus/templates.mjs $dirs[0]
if ($LASTEXITCODE) { throw '公开模板双端验收失败' }
```

保留本轮的测试事件，确认实际执行了生成用例。再次验证另一份宿主构建可直接复用同一个未修改的 `$dirs[0]`，此时应把 `CARGO_TARGET_DIR` 指向对应的目标根目录。模板字节按清单逐一校验，行尾也参与摘要。若不符，请检查两个检出的 Git 行尾和版本，不要修改清单或重写生成物。

报告检查 10 页的正文、脚本、资源、语义、搜索和命中。搜索结果应有正面积的选区矩形。查询后的像素、视口、滚动位置和语义树应与加载时一致。测试事件和生成目录留在本机。公开样本通过后，真实内容、真机交互和性能仍需独立验收。
