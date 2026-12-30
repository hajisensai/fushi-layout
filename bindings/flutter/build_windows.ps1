# 从仓库根目录构建独立的 Windows 桌面开发预览。只使用新建的输出目录。
[CmdletBinding()]
param([string] $Flutter = 'flutter', [switch] $Offline, [switch] $NativeReader)
$pubArgs = if ($Offline) { @('pub','get','--offline') } else { @('pub','get') }
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$example = Join-Path $PSScriptRoot 'example'
$project = Join-Path $root ('target/fl-preview-' + [Guid]::NewGuid().ToString('N'))
function Assert-PreviewStep([string]$Step) {
    if ($LASTEXITCODE -ne 0) { throw "$Step 失败（退出码 $LASTEXITCODE）" }
}

# 最终库来自适配器的本轮构建。使用同一批经哈希校验的文件组成资源清单。
function New-NativeReaderAssets {
    & "$PSScriptRoot/copy_preview_fonts.ps1" -pack $project -ReaderOnly
    New-Item -ItemType Directory -Path "$project/assets", "$project/tool" | Out-Null
    Copy-Item -LiteralPath "$project/fonts/fonts.css", "$project/fonts/files/NotoSansSC.ttf" -Destination "$project/assets"
    foreach ($name in 'page_demo_test.dart', 'flow_widget_test.dart', 'reader_transport.dart', 'tracked_transports.dart') {
        Copy-Item -LiteralPath "$example/tool/$name" -Destination "$project/tool"
    }
}

function Test-NativeReaderPackage([string]$pack, [string]$library) {
    Copy-Item -LiteralPath $library, "$project/NotoSansSC.ttf.OFL.txt" -Destination $pack
    foreach ($name in 'fonts.css', 'NotoSansSC.ttf') {
        $source = Get-FileHash -LiteralPath "$project/assets/$name"
        $packed = Get-FileHash -LiteralPath "$pack/data/flutter_assets/assets/$name"
        if ($source.Hash -ne $packed.Hash) { throw "阅读器随包资源不符 $name" }
    }
    $prior = $env:FL_TEST_READER_LIBRARY
    Push-Location $project
    try {
        $env:FL_TEST_READER_LIBRARY = "$pack/fl_dart.dll"
        & $Flutter test --no-pub --concurrency=1 tool/page_demo_test.dart tool/flow_widget_test.dart
        Assert-PreviewStep '原生阅读器分页、书签、手势与连续流'
    } finally {
        $env:FL_TEST_READER_LIBRARY = $prior
        Pop-Location
    }
}

Push-Location $root
try {
    node conformance/fonts/fetch_fonts.mjs
    Assert-PreviewStep '准备锁定字体'
    if ($NativeReader) {
        $build = @(node bindings/flutter/native/build.mjs x86_64-pc-windows-msvc)
        Assert-PreviewStep '构建原生适配器'
        $library = (Resolve-Path -LiteralPath $build[-1]).Path
    } else {
        cargo build --locked --release -p fl_host --example fl_view_host
        Assert-PreviewStep '构建宿主'
    }
    & $Flutter create --platforms=windows --no-pub --project-name fl_view_example $project
    Assert-PreviewStep '生成 Windows 工程'
    Get-ChildItem (Join-Path $example 'lib') -File | Copy-Item -Destination "$project/lib"
    $entry = 'lib/main.dart'
    if ($NativeReader) {
        New-NativeReaderAssets
        $entry = 'lib/native.dart'
    } else {
        Copy-Item -LiteralPath "$example/assets" -Destination "$project/assets" -Recurse
    }
    $yaml = [IO.File]::ReadAllText("$example/pubspec.yaml").Replace('path: ..', 'path: ../../bindings/flutter')
    [IO.File]::WriteAllText("$project/pubspec.yaml", $yaml, [Text.UTF8Encoding]::new($false))
    Push-Location $project
    try {
        & $Flutter @pubArgs
        Assert-PreviewStep '准备 Flutter 依赖'
        & $Flutter build windows --release --no-pub --target $entry
        Assert-PreviewStep '构建预览窗口'
    } finally { Pop-Location }
    $pack = Join-Path $project 'build/windows/x64/runner/Release'
    Copy-Item -LiteralPath 'LICENSE', 'THIRD_PARTY_NOTICES' -Destination $pack
    if ($NativeReader) {
        Test-NativeReaderPackage $pack $library
        $zip = Join-Path $project 'fl-reader-native-windows-x64.zip'
        Compress-Archive -Path "$pack/*" -DestinationPath $zip
        Get-FileHash -LiteralPath $zip
        return
    }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    Copy-Item -LiteralPath "$target/release/examples/fl_view_host.exe" -Destination $pack
    & "$PSScriptRoot/copy_preview_fonts.ps1" -pack $pack
    Copy-Item -LiteralPath 'conformance/corpus/dict/mdx/styled-entry.html' -Destination $pack
    $priorExe = $env:FL_TEST_EXE
    $priorFonts = $env:FL_TEST_FONTS
    Push-Location $example
    try {
        $env:FL_TEST_EXE = "$pack/fl_view_host.exe"
        $env:FL_TEST_FONTS = "$pack/fonts"
        & $Flutter @pubArgs
        Assert-PreviewStep '准备联调测试'
        & $Flutter test --no-pub tool/live_session_test.dart tool/live_widget_test.dart tool/scroll_pixels_test.dart
        Assert-PreviewStep '随包进程与界面联调'
    } finally {
        $env:FL_TEST_EXE = $priorExe
        $env:FL_TEST_FONTS = $priorFonts
        Pop-Location
    }
    $zip = Join-Path $project 'fl-view-live-windows-x64.zip'
    Compress-Archive -Path "$pack/*" -DestinationPath $zip
    Get-FileHash -LiteralPath $zip
} finally { Pop-Location }
