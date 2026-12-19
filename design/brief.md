# Brief: RomTools GUI (design only)

Assumptions (user absent for intake; inferred):
- Audience: Android ROM porters/modders. Technical, use the tool for hours, know partition names. Not beginners.
- Platforms: Windows/Linux desktop (mouse+keyboard, 1280-1920 wide) and Android phone (touch, 360-412dp). One Slint codebase, two layouts.
- Stack: Rust + Slint 1.x (`.slint` markup). No web, no CSS. Tokens must be expressible as Slint `global` properties.

## Product truth
RomTools turns firmware files into editable folders and back. Every job is: pick a project → pick an input file → pick an operation → watch a long op (seconds to many minutes, multi-GB) → find the result in output/ or an extracted folder.

## Jobs, by frequency
1. Unpack a firmware (payload.bin / super.img) into partitions.
2. Unpack a partition image (ext4/erofs/f2fs) into a folder, edit, repack.
3. Convert between containers (sparse/raw/dat.br/sparsechunk/zstd) and fstypes.
4. Boot image unpack/repack.
5. Manage projects.

## Feature tree (source: docs/PARITY.md)
Projects (create/open/delete) · Boot image (unpack/repack) · Super (unpack raw/sparse/sparsechunk/zstd/dat.br; repack) · Incremental dynamic (raw→dat.br; unpack) · Convert/compress (dat.br↔raw, raw↔sparse) · Unpack/repack ext4/erofs/f2fs (ext4 repack sizing: old size / folder size / free space / manual) · Convert fstype (6 pairs) · Rebuild ext4 (remove AVB) · Mount/umount (Linux only) · Sparsechunk · Payload (unpack all/one; compile payload.bin / OTA.zip) · Custom scripts (Linux only) · Merge fs_config & contexts · Zstd.

## Constraints
- Long ops: progress (bytes + stage), cancel, persistent log. Only one heavy op at a time per project is fine; a queue is optional.
- Platform gating: Tier B (needs external tool) and Tier C (Linux/root) features stay visible but disabled with a one-line reason. Never hidden silently.
- Android storage: DECIDED (user, 2026-12-19): All-files access (MANAGE_EXTERNAL_STORAGE), workspace at /sdcard/RomTools, so other apps can edit extracted folders. Not Play-Store-compatible; sideload/GitHub releases only. First run asks for the grant; if denied, fall back to app storage with a banner explaining the limit.
- 14 upstream menus are too many for a flat nav: group them by job, not by upstream menu number.

## Taste
- Never: generic "vibecoded" look (gradient heroes, glassmorphism, emoji icons, card soup).
- Wants: crafted, tool-like, dense but calm. Density dial 7/10. Think a pro utility (disk tools, IDE side panels), not a marketing app.
