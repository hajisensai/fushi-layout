# 在 Windows x64 开发者 PowerShell 中构建一对离屏程序。编号不能复用，已有批次永不覆盖。
[CmdletBinding()]
param([Parameter(Mandatory)][ValidatePattern('^(?:0[1-9]|[1-9]\d{1,3})$')][string] $Batch)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Assert-DeviceStep([string] $Step) {
    if ($LASTEXITCODE -ne 0) { throw "$Step 失败，退出码 $LASTEXITCODE" }
}

$root = (Resolve-Path -LiteralPath "$PSScriptRoot/../../../..").Path
$work = Join-Path $root 'target'
if (-not [Environment]::Is64BitOperatingSystem -or $env:OS -ne 'Windows_NT' -or $env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
    throw '需要 Windows x64 工具链'
}
if (-not (Test-Path -LiteralPath $work)) {
    New-Item -ItemType Directory -Path $work | Out-Null
}
if ((Get-Item -LiteralPath $work).Attributes -band [IO.FileAttributes]::ReparsePoint) {
    throw '不能经由目录链接部署采样程序'
}
$folder = Join-Path $work "windows-host-$Batch"
New-Item -ItemType Directory -Path $folder | Out-Null
$manifest = Join-Path $folder 'scenarios.json'
Push-Location $root
try {
    $source = git rev-parse HEAD
    Assert-DeviceStep '读取代码版本'
    $changes = git status --porcelain
    Assert-DeviceStep '核对工作树'
    $flutter = flutter --version --machine | ConvertFrom-Json
    Assert-DeviceStep '读取 Flutter 版本'
    $rust = rustc --version
    Assert-DeviceStep '读取 Rust 版本'
    $dotnet = dotnet --version
    Assert-DeviceStep '读取 .NET 版本'
    $build = [ordered]@{
        source = $source
        dirty = [bool]$changes
        flutter = $flutter.frameworkVersion
        dart = $flutter.dartSdkVersion
        rust = $rust
        dotnet = $dotnet
    }
    node "$PSScriptRoot/scenarios.mjs" $manifest
    Assert-DeviceStep '生成同源清单'
    $native = @(node bindings/flutter/native/build.mjs x86_64-pc-windows-msvc)
    Assert-DeviceStep '构建排版适配器'
    $library = (Resolve-Path -LiteralPath $native[-1]).Path
    & "$PSScriptRoot/build_flutter.ps1" -Manifest $manifest -Library $library -Output (Join-Path $folder 'flutter')
    & "$PSScriptRoot/build_webview2.ps1" -Manifest $manifest -Output (Join-Path $folder 'webview2')
    $after = git rev-parse HEAD
    Assert-DeviceStep '复核代码版本'
    if ($after -cne $source) { throw '构建过程中代码版本发生变化' }
    $build.dirty = $build.dirty -or [bool](git status --porcelain)
    Assert-DeviceStep '复核工作树'
    [IO.File]::WriteAllText((Join-Path $folder 'build.json'), ($build | ConvertTo-Json), [Text.UTF8Encoding]::new($false))
} finally { Pop-Location }
