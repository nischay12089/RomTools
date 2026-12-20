# Windows build helper. No MSVC Build Tools on this machine, so use the GNU toolchain.
# Its bundled dlltool needs an assembler it does not ship, so borrow the NDK's llvm-dlltool
# (copied as dlltool.exe; it picks its mode from the file name). Old 32-bit C:\MinGW is dropped from PATH.
# Usage: .\build.ps1 check | .\build.ps1 test -p romtools-core | .\build.ps1 build --release
$tools = Join-Path $PSScriptRoot '.wintools'
if (-not (Test-Path "$tools\dlltool.exe")) {
    $src = Get-ChildItem "$env:LOCALAPPDATA\Android\Sdk\ndk\*\toolchains\llvm\prebuilt\windows-x86_64\bin\llvm-dlltool.exe" | Select-Object -Last 1
    if (-not $src) { Write-Error 'Android NDK not found: need its llvm-dlltool.exe'; exit 1 }
    New-Item -ItemType Directory -Force $tools | Out-Null
    Copy-Item $src.FullName "$tools\dlltool.exe"
}
# GNU ld + llvm-dlltool mislinks duplicate Windows imports (0xc0000005 at startup); link with rust-lld instead.
$env:COMPILER_PATH = "$tools\lld"
$rest = $env:PATH -split ';' | Where-Object { $_ -notmatch 'MinGW' }
$env:PATH = (@($tools) + $rest) -join ';'
Set-Location $PSScriptRoot
cargo +stable-x86_64-pc-windows-gnu @args
exit $LASTEXITCODE

