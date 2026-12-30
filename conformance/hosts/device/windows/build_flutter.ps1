# 在仓库根目录运行，仅复用本地 Flutter SDK、缓存依赖和传入的原生库。
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Manifest,
    [Parameter(Mandatory)][string] $Library,
    [Parameter(Mandatory)][string] $Output
)
$ErrorActionPreference = 'Stop'

function Assert-FlutterStep([string] $Name) {
    if ($LASTEXITCODE -ne 0) { throw "$Name 失败，退出码 $LASTEXITCODE" }
}

function Get-AssetDigest([string] $Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

$root = (Resolve-Path -LiteralPath "$PSScriptRoot/../../../..").Path
$device = Join-Path $root 'conformance/hosts/device'
$source = Join-Path $PSScriptRoot 'flutter'
foreach ($path in @($Manifest, $Library, $Output)) {
    if (-not [IO.Path]::IsPathFullyQualified($path)) { throw "需要绝对路径 $path" }
}
if (Test-Path -LiteralPath $Output) { throw "请指定新的输出目录 $Output" }
$font = Join-Path $root 'conformance/fonts/files/NotoSansJP.ttf'
$manifestHash = node "$PSScriptRoot/scenarios.mjs" verify $Manifest $font
Assert-FlutterStep '验证全部内置场景、脚本和锁定字体'
if ($manifestHash -isnot [string] -or $manifestHash -cnotmatch '^[0-9a-f]{64}$') {
    throw '未得到已验证的清单摘要'
}
$expected = Get-AssetDigest $font
$libraryHash = Get-AssetDigest $Library
$project = Join-Path $root ('target/win-check/flutter-' + [Guid]::NewGuid().ToString('N'))
$ciBefore = $env:CI
$analyticsBefore = $env:FLUTTER_SUPPRESS_ANALYTICS
Push-Location $root
try {
    $env:CI = 'true'
    $env:FLUTTER_SUPPRESS_ANALYTICS = 'true'
    flutter create --platforms=windows --empty --no-pub --project-name fl_bench $project
    Assert-FlutterStep '生成离屏工程'
    Copy-Item -LiteralPath "$source/pubspec.yaml" -Destination "$project/pubspec.yaml"
    Copy-Item -LiteralPath "$source/main.cpp","$source/CMakeLists.txt" -Destination "$project/windows/runner"
    Copy-Item -LiteralPath "$source/main.dart","$source/measurements.dart","$device/bridge.dart" -Destination "$project/lib"
    New-Item -ItemType Directory -Path "$project/test" -Force | Out-Null
    Copy-Item -LiteralPath "$source/bridge_test.dart" -Destination "$project/test"
    foreach ($suite in 'reader','corpus') {
        Copy-Item -LiteralPath "$device/../$suite/device/main.dart" -Destination "$project/lib/$suite.dart"
    }
    Push-Location $project
    try {
        flutter pub get --offline
        Assert-FlutterStep '离线解析依赖'
        dart analyze lib test
        Assert-FlutterStep '检查采样宿主'
        flutter test --no-pub test/bridge_test.dart
        Assert-FlutterStep '核对设备桥的复用凭据'
        flutter build windows --release --no-pub "--dart-define=SCENARIOS_SHA256=$manifestHash"
        Assert-FlutterStep '构建 Flutter AOT'
    } finally { Pop-Location }

    $release = Join-Path $project 'build/windows/x64/runner/Release'
    if (-not (Test-Path -LiteralPath "$release/fl_bench.exe" -PathType Leaf)) { throw '缺少离屏程序' }
    $assets = @(
        @{ source = $Manifest; name = 'scenarios.json'; hash = $manifestHash },
        @{ source = $font; name = 'font.ttf'; hash = $expected },
        @{ source = $Library; name = 'fl_dart.dll'; hash = $libraryHash }
    )
    foreach ($asset in $assets) {
        $destination = Join-Path $release $asset.name
        Copy-Item -LiteralPath $asset.source -Destination $destination
        if ((Get-AssetDigest $destination) -cne $asset.hash) { throw "打包后摘要不符 $destination" }
    }
    New-Item -ItemType Directory -Path $Output | Out-Null
    Get-ChildItem -LiteralPath $release | Copy-Item -Destination $Output -Recurse
    Write-Output (Join-Path $Output 'fl_bench.exe')
} finally {
    Pop-Location
    $env:CI = $ciBefore
    $env:FLUTTER_SUPPRESS_ANALYTICS = $analyticsBefore
}
