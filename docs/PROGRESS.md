# Progress log

## 2026-12-19 — Milestone 0: scaffold

- Forked Danda420/RomTools. The Rust port lives in `rust/` on branch `rust-port`. The upstream bash/Python tree is untouched.
- Cargo workspace: `core` (all format logic, no UI), `cli` (`romtools` binary, replaces upstream `-e`), `gui` (Slint, Windows + Android, not built yet).
- `docs/PARITY.md`: every upstream menu feature mapped to tier A (pure Rust), B (needs external tool), C (Linux/root only: mount, custom bash scripts).
- `rust/build.ps1`: this PC has no MSVC Build Tools, so builds use the GNU Rust toolchain plus the Android NDK's llvm-dlltool. The old 32-bit `C:\MinGW` is removed from PATH during builds.
- Core is pure Rust (zstd via ruzstd), so it cross-compiles to Android without a C toolchain.
- `core::fsmeta`: writes upstream-compatible `config/<part>_fs_config` and `_file_contexts`, plus a `_symlinks` manifest, because NTFS and Android shared storage can't hold uid/gid/mode/xattrs/symlinks. 1 test passing.

## 2026-12-19 — Milestone 1: core formats + design

- `project.rs` (Haiku): workspace/projects, `romtools.conf`, per-project `dynamic_partitions.conf`. Names are validated for Windows/Android. `clean()` keeps `config/`.
- `sparse`/`sparsechunk`/`sdat`/`zstd_tools` (Haiku): sparse to/from raw, sparsechunk split/merge, dat(.br) to/from raw (transfer.list v1-4), zstd via ruzstd (fastest level only, known limit).
- `lp.rs` (Opus): super.img read (checksums, backup fallback), unpack, repack (A-only, A/B, virtual A/B), lpmake layout parity. Not yet tested on a real stock super.
- `payload.rs` (Opus): payload.bin / OTA.zip extract (REPLACE, BZ, XZ, ZSTD, ZERO, DISCARD), multithreaded, sha256 verify. Incremental OTAs are rejected. Not yet tested on a real OTA.
- `bootimg.rs` (Opus): boot/recovery/init_boot v0-v4, vendor_boot v3/v4, 8 ramdisk compressions, cpio with metadata round-trip. AVB is not re-signed (Tier B).
- Design: brief, shape (IA: 6 destinations + Settings), direction D1 "Workbench Ledger", Slint theme tokens, diagrams (IA map, desktop + Android layouts, unpack-repack flow) in `design/`.
- Decision: Android uses All-files access, workspace `/sdcard/RomTools` (sideload, not Play Store).
- `PARITY.md`: Tier C is now "visible but disabled".
