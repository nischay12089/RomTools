# Builds the RomTools Android APK (arm64-v8a, debug-signed) with cargo-apk.
# Usage: .\build-android.ps1            -> release-optimised APK, signed with ~/.android/debug.keystore
#        .\build-android.ps1 -Debug     -> unoptimised debug APK
# Needs: cargo install cargo-apk; rustup target add aarch64-linux-android --toolchain stable-x86_64-pc-windows-gnu
param([switch]$Debug)

$sdk = "$env:LOCALAPPDATA\Android\Sdk"
# NDK 30 dir on this machine is incomplete; take the newest NDK that actually has clang.
$ndk = Get-ChildItem "$sdk\ndk" -Directory | Sort-Object { [version]$_.Name } -Descending |
    Where-Object { Test-Path "$($_.FullName)\toolchains\llvm\prebuilt\windows-x86_64\bin\clang.exe" } | Select-Object -First 1
if (-not $ndk) { Write-Error "No complete NDK under $sdk\ndk"; exit 1 }
$env:ANDROID_HOME = $sdk
$env:ANDROID_NDK_ROOT = $ndk.FullName
$env:ANDROID_NDK_HOME = $ndk.FullName
if (-not $env:JAVA_HOME) { $env:JAVA_HOME = 'C:\Program Files\Android\Android Studio\jbr' }

# Same host setup as build.ps1: GNU host toolchain (no MSVC), NDK llvm-dlltool, no 32-bit C:\MinGW.
$tools = Join-Path $PSScriptRoot '.wintools'
if (-not (Test-Path "$tools\dlltool.exe")) {
    New-Item -ItemType Directory -Force $tools | Out-Null
    Copy-Item "$($ndk.FullName)\toolchains\llvm\prebuilt\windows-x86_64\bin\llvm-dlltool.exe" "$tools\dlltool.exe"
}
# Host build scripts (Slint's) import the same kernel32 fn via raw-dylib from two crates; GNU ld + llvm-dlltool
# then leaves an IAT slot unbound -> 0xc0000005. Link host artifacts with rust-lld instead: gcc searches
# COMPILER_PATH for `ld` first (host RUSTFLAGS would not reach build scripts under --target).
if (-not (Test-Path "$tools\lld\ld.exe")) {
    New-Item -ItemType Directory -Force "$tools\lld" | Out-Null
    Copy-Item "$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\rust-lld.exe" "$tools\lld\ld.exe"
}
$env:COMPILER_PATH = "$tools\lld"
$rest = $env:PATH -split ';' | Where-Object { $_ -notmatch 'MinGW' }
$env:PATH = (@($tools, "$env:JAVA_HOME\bin") + $rest) -join ';'
$env:RUSTUP_TOOLCHAIN = 'stable-x86_64-pc-windows-gnu'  # cargo-apk calls plain `cargo`

Set-Location $PSScriptRoot
Write-Host "NDK: $($ndk.Name)"
$cargoArgs = @('apk', 'build', '-p', 'romtools-gui', '--lib')  # --lib: cargo-apk panics on the desktop [[bin]]
if (-not $Debug) {
    $cargoArgs += '--release'
    # Release-optimised but debug-signed (the SDK's public debug keystore; "android" is its standard password).
    $env:CARGO_APK_RELEASE_KEYSTORE = "$env:USERPROFILE\.android\debug.keystore"
    $env:CARGO_APK_RELEASE_KEYSTORE_PASSWORD = 'android'
}
cargo @cargoArgs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$prof = if ($Debug) { 'debug' } else { 'release' }
$apk = Get-ChildItem "$PSScriptRoot\target\$prof\apk\*.apk" | Sort-Object LastWriteTime | Select-Object -Last 1
Write-Host "APK: $($apk.FullName) ($([math]::Round($apk.Length / 1MB, 1)) MB)"
