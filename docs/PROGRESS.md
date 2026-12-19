# Progress log

## 2026-12-19 — Milestone 0: scaffold

- Forked Danda420/RomTools. The Rust port lives in `rust/` on branch `rust-port`. The upstream bash/Python tree is untouched.
- Cargo workspace: `core` (all format logic, no UI), `cli` (`romtools` binary, replaces upstream `-e`), `gui` (Slint, Windows + Android, not built yet).
- `docs/PARITY.md`: every upstream menu feature mapped to tier A (pure Rust), B (needs external tool), C (Linux/root only: mount, custom bash scripts).
- `rust/build.ps1`: this PC has no MSVC Build Tools, so builds use the GNU Rust toolchain plus the Android NDK's llvm-dlltool. The old 32-bit `C:\MinGW` is removed from PATH during builds.
- Core is pure Rust (zstd via ruzstd), so it cross-compiles to Android without a C toolchain.
- `core::fsmeta`: writes upstream-compatible `config/<part>_fs_config` and `_file_contexts`, plus a `_symlinks` manifest, because NTFS and Android shared storage can't hold uid/gid/mode/xattrs/symlinks. 1 test passing.
