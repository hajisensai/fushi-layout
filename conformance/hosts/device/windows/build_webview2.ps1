# 在仓库根目录执行。只允许本地缓存、仓库生成的固定清单与锁定字体。
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $Manifest,
    [Parameter(Mandatory)] [string] $Output
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (-not [IO.Path]::IsPathFullyQualified($Manifest) -or -not [IO.Path]::IsPathFullyQualified($Output)) {
    throw '清单与输出目录必须使用绝对路径'
}

$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../../..'))
$project = Join-Path $PSScriptRoot 'webview2/FlWebBench.csproj'
$font = Join-Path $repo 'conformance/fonts/files/NotoSansJP.ttf'
$packageRoot = $env:NUGET_PACKAGES
if (-not $packageRoot) { $packageRoot = Join-Path $HOME '.nuget/packages' }
if (-not (Test-Path -LiteralPath (Join-Path $packageRoot 'microsoft.web.webview2/1.0.2792.45'))) {
    throw '需要本地 NuGet 缓存 Microsoft.Web.WebView2 1.0.2792.45'
}

# 不把调用方给出的任意 HTML 或脚本编入基准。二进制内只写经逐字节复核的清单摘要。
$scenarios = Join-Path $PSScriptRoot 'scenarios.mjs'
$hash = node $scenarios verify $Manifest $font
if ($LASTEXITCODE -ne 0 -or $hash -cnotmatch '^[0-9a-f]{64}$') { throw '清单或字体验证失败' }

$artifacts = Join-Path $repo 'target/win-check/webview2-build'
dotnet publish $project -c Release -r win-x64 --no-self-contained --artifacts-path $artifacts `
    --source $packageRoot -p:ScenarioHash=$hash -o $Output
if ($LASTEXITCODE -ne 0) { throw 'WebView2 宿主构建失败' }
Copy-Item -LiteralPath $Manifest -Destination (Join-Path $Output 'scenarios.json')
Copy-Item -LiteralPath $font -Destination (Join-Path $Output 'font.ttf')
$published = node $scenarios verify (Join-Path $Output 'scenarios.json') (Join-Path $Output 'font.ttf')
if ($LASTEXITCODE -ne 0 -or $published -cne $hash) { throw '部署文件与构建输入不符' }
