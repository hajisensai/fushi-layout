# 从仓库根目录构建进程内 Android 试读 APK。每次新建工程和临时调试签名，禁止用于分发。
[CmdletBinding()]
param(
    [string] $Flutter = 'flutter',
    [string] $Ndk = $env:ANDROID_NDK_HOME,
    [string] $BuildTools = '36.0.0',
    [switch] $Offline
)
$ErrorActionPreference = 'Stop'

function Assert-NativeReaderStep([string] $Name) {
    if ($LASTEXITCODE -ne 0) { throw "$Name 失败（退出码 $LASTEXITCODE）" }
}

function Build-ReaderLibrary([string] $Target) {
    $paths = @(node bindings/flutter/native/build.mjs $Target)
    Assert-NativeReaderStep "构建 $Target"
    $library = Join-Path $cargoDir "fl-dart/$Target/libfl_dart.so"
    if ([IO.Path]::GetFullPath($paths[-1]) -ne [IO.Path]::GetFullPath($library)) {
        throw "适配器输出路径不符 $Target"
    }
    node crates/fl_engine/scripts/check_imports.mjs $library
    Assert-NativeReaderStep "核对 $Target 导入"
    $exports = @(& "$bin/llvm-nm.exe" --dynamic --defined-only --extern-only --format=just-symbols $library)
    Assert-NativeReaderStep "读取 $Target 导出"
    if ($exports.Count -ne 1 -or $exports[0] -cne 'fl_dart_api_v1') {
        throw "适配器未保持单一入口 $Target"
    }
}

function New-PreviewCertificate {
    $env:FL_PREVIEW_STORE_PASSWORD = [Guid]::NewGuid().ToString('N')
    $store = Join-Path $project 'android/preview.p12'
    $keytool = Join-Path $env:JAVA_HOME 'bin/keytool.exe'
    $keyArgs = @('-keystore', $store, '-storetype', 'PKCS12', '-storepass:env', 'FL_PREVIEW_STORE_PASSWORD',
                 '-alias', 'androiddebugkey')
    & $keytool -genkeypair @keyArgs -keyalg RSA -keysize 2048 -validity 365 -dname 'CN=Android Debug,O=Android,C=US'
    Assert-NativeReaderStep '创建本轮试读证书'
    & $keytool -exportcert @keyArgs -file "$project/preview.der"
    Assert-NativeReaderStep '导出试读公钥证书'
}

function Test-ReaderPackage([string] $Apk) {
    $signature = @(& "$tools/apksigner.bat" verify --print-certs $Apk)
    Assert-NativeReaderStep '核对 APK 签名'
    $cert = (Get-FileHash -LiteralPath "$project/preview.der" -Algorithm SHA256).Hash
    $signers = @($signature | Where-Object { $_ -match '^Signer #\d+ certificate SHA-256 digest:' })
    if ($signers.Count -ne 1 -or $signers[0] -ne "Signer #1 certificate SHA-256 digest: $cert") {
        throw '签名并非本次工程生成的调试证书'
    }
    $info = @(& "$tools/aapt.exe" dump badging $Apk)
    Assert-NativeReaderStep '核对应用标识和最低系统版本'
    if (-not ($info -match "^package: name='dev\.fushilayout\.fl_native_reader' ") -or
        -not ($info -match "^sdkVersion:'24'$") -or ($info -match '^application-debuggable')) {
        throw 'APK 包名、最低系统版本或构建模式不符'
    }
    & "$tools/zipalign.exe" -c -P 16 4 $Apk
    Assert-NativeReaderStep '核对 APK 16 KiB 对齐'
    python -B $helper --target $cargoDir verify $Apk --out "$project/size-report.json"
    Assert-NativeReaderStep '核对原生架构、引擎、AOT、字体及许可'
}

$root = (Resolve-Path -LiteralPath "$PSScriptRoot/../..").Path
$project = Join-Path $root ('target/fl-native-' + [Guid]::NewGuid().ToString('N'))
$helper = Join-Path $PSScriptRoot 'android_preview/native_reader.py'
$cargoDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
$sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { $env:ANDROID_SDK_ROOT }
if (-not $Ndk) { $Ndk = Join-Path $sdk 'ndk/28.2.13676358' }
foreach ($path in @($sdk, $Ndk, $env:JAVA_HOME, $cargoDir)) {
    if (-not $path -or -not [IO.Path]::IsPathFullyQualified($path)) { throw 'SDK、NDK、JDK 和 Cargo 输出目录须为绝对路径' }
}
if ($BuildTools -notmatch '^\d+\.\d+\.\d+$') { throw '请指定 Android Build Tools 版本号' }
$tools = (Resolve-Path -LiteralPath "$sdk/build-tools/$BuildTools").Path
$bin = (Resolve-Path -LiteralPath "$Ndk/toolchains/llvm/prebuilt/windows-x86_64/bin").Path
$revision = Select-String -LiteralPath "$Ndk/source.properties" -Pattern '^Pkg\.Revision\s*=\s*(\d+\.\d+\.\d+)$'
if (-not $revision) { throw '无法确认 NDK 版本' }
$version = $revision.Matches[0].Groups[1].Value
$abis = @(Get-Content -LiteralPath "$PSScriptRoot/android_preview/abis.json" -Raw -Encoding utf8 |
          ConvertFrom-Json | ForEach-Object { $_ } | Where-Object { $_.flutter })
$platforms = ($abis | ForEach-Object { $_.flutter }) -join ','
$before = @{}
foreach ($key in 'ANDROID_NDK_HOME','CARGO_TARGET_DIR','CARGO_BUILD_JOBS','CARGO_NET_OFFLINE',
                 'CI','FLUTTER_SUPPRESS_ANALYTICS','FL_PREVIEW_STORE_PASSWORD') {
    $before[$key] = [Environment]::GetEnvironmentVariable($key)
}
Push-Location $root
try {
    $env:CI = 'true'
    $env:FLUTTER_SUPPRESS_ANALYTICS = 'true'
    $env:ANDROID_NDK_HOME = $Ndk
    $env:CARGO_TARGET_DIR = $cargoDir
    $env:CARGO_BUILD_JOBS = '2'
    if ($Offline) { $env:CARGO_NET_OFFLINE = 'true' }
    foreach ($abi in $abis) { Build-ReaderLibrary $abi.rust }
    New-Item -ItemType Directory -Path $project | Out-Null
    & $Flutter create --no-pub --empty --platforms android --org dev.fushilayout --project-name fl_native_reader $project
    Assert-NativeReaderStep '创建 Android 试读工程'
    python -B $helper --target $cargoDir prepare $project $version
    Assert-NativeReaderStep '装配进程内阅读器'
    New-PreviewCertificate
    Push-Location $project
    try {
        $gradleArgs = @(':app:assembleRelease', '--no-daemon', '--max-workers=2', "-Ptarget-platform=$platforms")
        if ($Offline) {
            & $Flutter pub get --offline
            $gradleArgs += '--offline'
        } else {
            & $Flutter pub get
        }
        Assert-NativeReaderStep '解析 Flutter 依赖'
        Set-Location -LiteralPath android
        & .\gradlew.bat @gradleArgs
        Assert-NativeReaderStep '构建 Android 发布模式 APK'
    } finally { Pop-Location }
    $apk = Join-Path $project 'build/app/outputs/flutter-apk/app-release.apk'
    Test-ReaderPackage $apk
    Write-Output $apk
} finally {
    Pop-Location
    foreach ($key in $before.Keys) { [Environment]::SetEnvironmentVariable($key, $before[$key]) }
}
