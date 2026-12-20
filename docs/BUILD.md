# Building RomTools (Rust)

All commands run from `rust/` in PowerShell (never Git Bash: its `/usr/bin/link` shadows linkers).

## Windows desktop (GNU toolchain, no MSVC)
    $env:COMPILER_PATH = "$PWD\.wintools\lld"   # see gotcha 1; build-android.ps1 creates .wintools\lld\ld.exe
    .\build.ps1 build -p romtools-gui --release
    .\target\release\romtools-gui.exe

## Linux desktop (expected; untested)
    sudo apt install libfontconfig1-dev libxkbcommon-dev   # winit/femtovg runtime deps
    cargo build -p romtools-gui --release && ./target/release/romtools-gui

## Android APK (arm64-v8a, minSdk 28, targetSdk 35, debug-signed)
    cargo install cargo-apk
    rustup target add aarch64-linux-android --toolchain stable-x86_64-pc-windows-gnu
    .\build-android.ps1            # -> target\release\apk\romtools-gui.apk (~9 MB)
    C:\adb\adb.exe install -r target\release\apk\romtools-gui.apk
The script sets ANDROID_HOME / ANDROID_NDK_HOME (newest complete NDK, currently 29), JAVA_HOME, and signs with
`~/.android/debug.keystore`. Manifest asks for "All files access": `MANAGE_EXTERNAL_STORAGE` plus
`READ/WRITE_EXTERNAL_STORAGE` (maxSdkVersion 29). Default workspace: `/sdcard/RomTools`. The runtime grant
flow (ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION) is not in the app yet; grant it in Settings for now.

## Stack
Slint 1.19 (GPL-3.0). Desktop: winit + femtovg/software renderers (pure Rust). Android: Slint's
`backend-android-activity-06`, which always renders with Skia (prebuilt binary downloaded at build time).

## Gotchas
1. Host exes crash with 0xc0000005 (Slint build scripts, the GUI exe): two crates import the same kernel32
   fn via `raw-dylib`; NDK llvm-dlltool + GNU ld leave an IAT slot unbound. Fix: link host artifacts with
   rust-lld, which gcc picks up as `ld` from `COMPILER_PATH`. (`RUSTFLAGS` would not reach build scripts
   under `--target`.)
2. NDK 30 directory here is incomplete (no clang); the script skips it.
3. `cargo apk build` panics on the desktop `[[bin]]` ("Bin is not compatible with Cdylib"): pass `--lib`.
4. `--release` needs a keystore: the script points `CARGO_APK_RELEASE_KEYSTORE` at the debug keystore.
5. Skia needs libc++: `gui/build.rs` links `c++_shared` so cargo-apk bundles it. Skia's prebuilt also needs
   `std::__ndk1::__hash_memory`, which no NDK <= r29 libc++ exports; `gui/src/lib.rs` defines it (FNV-1a).
6. Disk: `target/` grows to several GB with both platforms; a link failed once with "No space left on device".
