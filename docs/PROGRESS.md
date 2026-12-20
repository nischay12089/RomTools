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

## 2026-12-19 — Milestone 2: ext4/erofs readers + GUI build pipeline

- `ext4.rs` / `erofs.rs` (Opus): pure-Rust extract with fs_config/file_contexts/symlinks via fsmeta. ext4: extents, block maps, inline data, htree, xattrs. erofs: plain, inline, chunked, compressed (LZ4, LZMA, deflate, zstd). Case collisions and Windows-reserved names are renamed and reported.
- Verified against 16 real mkfs.erofs/mkfs.ext4 images (opt-in test, `ROMTOOLS_REALIMG`). Unsupported, with clear errors: erofs fragments/48-bit/multi-device, ext4 META_BG.
- GUI pipeline (Opus): Slint hello-world builds for Windows (GNU + rust-lld) and as an Android APK via cargo-apk 0.10 (NDK 29, arm64, minSdk 28, MANAGE_EXTERNAL_STORAGE). The APK installed and launched on a real device without crashing. See `docs/BUILD.md` and `rust/build-android.ps1`.
- `build.ps1`: links with rust-lld (GNU ld + llvm-dlltool mislinked duplicate imports, causing a startup crash).
- `Cargo.toml`: dev profile uses line-tables-only debuginfo (the debug build was 4.7 GB on a nearly full disk).

## 2026-12-20 — Milestone 3: core security audit fixes + romtools CLI

- Opus audit of core: FAIL with 20 findings (`docs/AUDIT-core-1.md`). Path traversal via payload/super partition names (reproduced), allocation crashes from forged sizes (reproduced), `delete_all` wiping non-project folders, decompression bombs, partial outputs left on error/cancel.
- Opus fixer: 19 fixed + 1 partial (#15: payload temp file still beside the zip, because the Android temp dir is not writable). Shared name validator, checked math + size caps, extent-depth/recursion limits, partial outputs removed on error/cancel, projects identified by `config/dynamic_partitions.conf`. 12 regression tests added (45 to 57).
- `romtools` CLI (Haiku): project, payload, super, boot, unpack, sparse, chunks, sdat, zstd, info subcommands. Exit codes 0/1/2 (2 = unsupported on this platform). No Ctrl+C handling yet.
- Note: `fsmeta::default_context` is an intentional unimplemented stub (TODO(human)) reserved for the user; nothing calls it.

## 2026-12-20 — Milestone 4: functional GUI (pre-redesign) + default_context

- GUI (Opus native specialist): Slint app wired to core. Payload extract, super unpack (raw/sparse/chunk/zstd/dat.br) + repack, incremental dynamic, dat.br to/from raw, sparse to/from raw, sparsechunk, zstd, ext4/erofs unpack, boot unpack/repack, projects. Progress + cancel on a worker thread. 13 Tier B/C ops are shown disabled with reasons. Desktop verified (real zstd job); the APK builds and launches, but the on-screen Android check is pending (phone locked). JNI storage-grant code added, untested.
- `fsmeta::default_context` implemented (head): bin/xbin to the configured exec label, vendor/odm(+dlkm) to `vendor_file`, everything else to `system_file`. Test added.
- User feedback: the UI is too technical/complicated and looks generic, so a redesign is in progress (`design/simplify.md` done; new direction D2 and copy deck in progress).

## 2026-12-20 — Milestone 5: GUI redesign ("Signal")

- User rejected D1 (generic navy/mono) and D2 "Paper & Kiln", and chose direction A, now D3A "Signal": white/ink, one orange signal `#FF4F00` in 3 places, charcoal dark mode, Archivo + Red Hat Mono (bundled, OFL).
- Simplified IA (`design/simplify.md`): 3 destinations (Files/Tools/Settings). One primary action per file, plus "More actions" and a collapsed "Not available". Details and log are hidden by default.
- Plain-language copy deck (`design/copy.md`) applied to all strings.
- Android: the APK runs on device and All files access was granted by the user. Known issues being fixed: status-bar overlap (fix built, not yet installed because the phone is disconnected), stray nav indicator, one ambiguous disabled label.

## 2026-12-20 — Milestone 6: critique fixes + D4 direction

- Design critic scored v3 24/40 (`design/reports/critique-v3.md`). 14 of 15 fixes applied: Lucide icons (ISC), Add firmware files (copies into Input), Android safe areas, sheet with handle/Close, More actions popover card, friendly labels, keyboard-only focus ring, System/Light/Dark theme setting, empty states. The fixed APK was installed on the device earlier (no crash).
- User asked for a pro desktop feel "like the Claude Code desktop app" plus smooth animations, so there is a new direction D4 (inspiration only, no Anthropic branding/fonts): warm graphite dark-first, teal accent, Newsreader + Hanken Grotesk + Geist Mono (OFL). Pending user approval; motion spec in progress.
