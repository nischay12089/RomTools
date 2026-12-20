# Audit: romtools-core, round 1

VERDICT: FAIL

Tests: `build.ps1 test -p romtools-core` reports 45 passed, 0 failed, 1 ignored. Findings 1 to 3 were reproduced with a scratch program in `%LOCALAPPDATA%\Temp\claude\audit`. The other findings come from reading the code, and the ones marked "suspicion" have not been reproduced.

## Findings (most severe first)

1. **payload.rs:320**: a manifest `partition_name` is joined to the output path without any check. A name of `../../PLESCAPE` wrote `PLESCAPE.img` two levels above out_dir (reproduced). An absolute name such as `C:\...` replaces out_dir entirely. Fix: check names against `[A-Za-z0-9_.-]`, with no `..` and no leading dot, before writing anything.
2. **lp.rs:298** (and lp.rs:498): the same problem for super partition names, which are up to 36 bytes. `repack` accepts `../../LPESCAPE`, and `unpack` then writes outside out_dir (reproduced). Fix: share one name validator (project::validate_name, or something stricter) between unpack and layout.
3. **erofs.rs:237, 317, 345**: index and table allocations come straight from `inode.size`. A 24 KiB image whose file has size 2^60 and the chunk layout makes the process abort with "memory allocation of 1125899906842624 bytes failed" (reproduced). The GUI dies. Fix: reject any inode whose required table bytes exceed the image length, and use checked_mul.
4. **payload.rs:333, 166-183**: `blob.resize(data_length)` takes its size from the file and is unbounded, and the BZ/XZ/ZSTD output buffer `data` is unbounded too (decompression bomb). Fix: require `data_offset + data_length <= file len`, and decode through `.take(want + 1)`.
5. **payload.rs:187, 194, 205**: `num_blocks*bs`, `start_block*bs` and `(start+num)*bs` are unchecked. In a debug build that overflows into a panic; in release it wraps. Extents are never checked against the partition size, so the code can seek to a huge offset and create a multi-TB file. Fix: checked math, and require extent end <= size.
6. **ext4.rs:234-250** (suspicion): an extent index node is never checked to have depth equal to the parent's depth minus 1. A self-referencing index block gives 340^5 recursions and fills the runs Vec. `indirect` (216) is similar when the file size is huge. Fix: enforce the depth decrement, and cap the run count at `size/bs`.
7. **ext4.rs:143, 245, 280, 298**: `tbl*bs` and `pb*bs` can overflow, because a 48-bit physical block times a 64 KiB block is 2^64. That panics in debug and reads the wrong offset in release. Fix: checked_mul, returning InvalidData.
8. **lp.rs:94, 307, 309, 264**: `num_sectors*512` and `target_data*512` can overflow and panic. Also, a forged geometry's `metadata_max_size` (up to 4 GiB) is allocated as-is, because the SHA-256 checksum is unkeyed and anyone can recompute it. Fix: checked math, and cap metadata_max_size at about 1 MiB.
9. **bootimg/ramdisk.rs:49-91**: gzip, bzip2, xz, lzma, lz4 and zstd output all goes into an unbounded Vec, so a small ramdisk bomb can exhaust memory. Fix: limit with `.take(cap)`, for example 1 GiB, and error when the limit is hit.
10. **sdat.rs:19-35**: range values come from an untrusted transfer.list, and `(end-begin)*4096`, `max*4096` and `begin*4096` can overflow. `set_len(end_bytes)` can make a TB-sized file, and the header block count is parsed but ignored. Fix: require end <= the declared block count, and use checked math.
11. **sparse.rs:41, sparsechunk.rs:71**: the final `set_len(total*4096)` ignores the header's `blk_sz`, so a sparse image with any block size other than 4096 comes out truncated or wrongly padded. Fix: have `decode` return `total*blk` in bytes.
12. **Partial outputs**: `lp::unpack` (299), `sparse_to_raw`, `chunks_to_raw`, `sdat_to_raw`, `zstd::decompress` and ext4/erofs extract all leave truncated files on an error or a cancel, and nothing marks them as incomplete. This is not consistent with `lp::repack` and payload, which do clean up. Fix: write to `*.tmp` and rename on success, or remove the file on Err.
13. **fsmeta.rs:57, 64, 67**: ext4, erofs and cpio names may contain `\n` or spaces, and symlink targets may contain ` -> `. These lines are written unescaped, which injects or garbles lines in fs_config, file_contexts and symlinks that repack later trusts. Fix: reject control characters in `sink::name`/`norm`, and escape or reject separators.
14. **project.rs:189-193**: `delete_all` runs `remove_dir_all` on every directory in the workspace root, not only projects. Any user folder placed in /sdcard/RomTools is wiped. `project()` also accepts any directory. Fix: treat a directory as a project only if `config/dynamic_partitions.conf` exists.
15. **payload.rs:153**: the temporary file `ota.payload.bin.tmp` goes next to the user's zip. `File::create` truncates an existing file with that name, the step fails on read-only or SAF folders, and a crash leaves a multi-GB file behind. Fix: create it with create_new in the project or output folder.
16. **payload.rs:225 / lp.rs:297**: duplicate partition names in a manifest make two payload workers write the same file at the same time. In lp the later partition silently overwrites the earlier one. Fix: reject duplicate names.
17. **ext4.rs:291** (suspicion): `set_len(ino.size)` uses the inode's size as-is. On NTFS, a later seek-and-write past the valid data length zero-fills, so a forged size can fill the disk. Fix: cap the size, for example at the image's block count times the block size.
18. **bootimg.rs:178**: `fs::read` loads the whole file before checking the magic, so choosing a multi-GB image by mistake reads all of it into RAM. Fix: check the header and that the size is at most 512 MiB first.
19. **bootimg.rs:280**: `off + size` overflows on 32-bit (armv7) Android builds, causing a panic. Fix: checked_add.
20. **ext4.rs:328 / erofs.rs:381** (suspicion): recursion depth is unbounded, so a very deep directory chain overflows the stack. Fix: cap the depth (for example 4096) or iterate with an explicit stack.

## Checked and correct

- liblp struct offsets and sizes (geometry 52, header 128/256 with flags at 128, partition 52, extent 24, group 48, block device 64) and lpmake reserved/alignment math.
- Boot header v0-v4 and vendor_boot v3/v4 field offsets, and the 108-byte vendor ramdisk entry.
- Payload op numbers: REPLACE 0, BZ 1, ZERO 6, DISCARD 7, XZ 8, ZSTD 14 (from memory of AOSP update_metadata.proto, not fetched).
- Payload tag numbers, sparse chunk types, the sdat2img range format, and ext4 inode/extent/xattr offsets.
- cpio `norm` traversal guard, ext4/erofs `sink::name` with `host_name`, and dir-cycle `seen` sets.

## Not checked

- erofs compact-index math against the kernel.
- ruzstd streaming memory use.
- Real-firmware samples.
- Android SAF behaviour.

## Resolution

19 findings fixed and 1 partly fixed (15). `build.ps1 test -p romtools-core`: 57 passed, 0 failed, 1 ignored (was 45), no warnings. No public signature changed. New crate-internal helpers: `project::safe_name`, `progress::remove_on_err`, `progress::Capped`, `fsmeta::check`, `ext4::sink::run`.

1. Fixed. Payload names go through the shared `project::safe_name` (`[A-Za-z0-9_.-]`, no leading `.`/`-`, no trailing `.`, no device names) before anything is written. Test: `payload::rejects_path_escape_and_duplicate_names`.
2. Fixed. `lp::unpack` checks names with the same `safe_name` (plus duplicates) before `create_dir_all`, and `layout` uses it too. Test: `lp::unpack_rejects_escaping_and_duplicate_names`, which forges both metadata copies.
3. Fixed. erofs `Fs::read` refuses reads past the image length before it allocates. The chunk table and lcluster count use checked math and are bounded by the image size. Test: `erofs::huge_chunk_inode_is_rejected_without_allocating`.
4. Fixed. `check_ops` requires `data_base+offset+length <= file len` and caps op data at 256 MiB. Decompression goes into a `Capped` writer limited to the extent size. Test: `payload::rejects_huge_data_length_without_allocating`, which covers both a forged length and a bz2 bomb.
5. Fixed. Extent ends use checked math and must be within the partition size, and a partition may be at most 256 GiB. `part_size` saturates. Test: `payload::rejects_overflowing_or_outside_extents`.
6. Fixed. The extent depth must equal the parent's depth minus 1. Every index or leaf entry, and every indirect pointer, uses up a budget of `2*(image_len/bs)+16`. Test: `ext4::extent_fanout_bomb_is_bounded`, which checks both a self-reference and a 4x84^3 fan-out.
7. Fixed. All block-to-byte conversions go through `Fs::off`, which uses checked_mul/checked_add, and `Fs::read` is bounded by the image length.
8. Fixed. `metadata_max_size` is capped at 1 MiB. Extent `(target+num)*512` is checked in `parse_metadata`, `partition_size` saturates, and `unpack` refuses any partition larger than the super file.
9. Fixed. Every ramdisk codec writes through `Capped` with a 512 MiB limit, and lz4_legacy offsets use checked_add. Test: `ramdisk::tests::decompression_bomb_is_capped`.
10. Fixed, with one deviation from the suggested fix. Line 2 of transfer.list is the count of blocks written, not the image size, so the check is that the total of new blocks is at most line 2. Range ends are capped at 1 TiB (marked `shortcut:` in the code), which keeps all later math in range. Test: `sdat::rejects_forged_ranges`.
11. Fixed. `sparse::decode` returns `total*blk_sz` bytes and both callers `set_len` to that value. The DONT_CARE seek uses a checked i64 conversion. Test: `sparse::honours_header_block_size`.
12. Fixed. `remove_on_err` deletes the output only after this call created it, on any error including cancel. This covers lp unpack, sparse<->raw, chunks_to_raw, sdat_to_raw and zstd. For ext4/erofs, the partial file is always deleted, and `out_dir` is deleted if the call created it.
13. Fixed (spaces left alone on purpose). `sink::name` and cpio `norm` reject control characters. `fsmeta::write` rejects control characters in paths, contexts and targets, and ` -> ` in symlink paths and targets. A ramdisk with such a symlink is kept as a raw blob. Spaces in names are still written unescaped. The brief limited this fix to control characters and ` -> `, and rejecting spaces could break real images. Test: `fsmeta::rejects_line_injection`.
14. Fixed. A directory counts as a project only if it contains `config/dynamic_partitions.conf`. That check is applied in `list`, in `project()` (so `open_project`, `delete` and `last` too), and therefore in `delete_all`. Test: `project::delete_all_spares_non_project_folders`.
15. Partly fixed. The truncation and wrong-delete risk is gone. The temp file sits next to the zip with a unique `payload-<pid>-<n>.tmp` name and is opened with `create_new`, so Drop only ever deletes that file. It stays next to the zip because the Android temp dir is not writable by apps. Two problems remain: a read-only or SAF folder still fails, and a crash still leaves `<zip>.payload-<pid>-<n>.tmp` behind. These files now pile up instead of being overwritten, so the UI should offer to clean them up.
16. Fixed. Duplicate names are rejected in payload (this includes repeated `only` entries), in lp unpack, and in the existing lp layout check.
17. Fixed. ext4 regular files larger than the image are refused before `set_len` (marked `shortcut:` in the code, since Android images contain no such sparse files). Directory and symlink reads are capped at the image length.
18. Fixed. The magic is checked from an 8-byte read and the file must be at most 512 MiB before `fs::read`.
19. Fixed. The vendor ramdisk entry uses `off.checked_add(size)`.
20. Fixed. ext4 and erofs `walk` stop at a depth of 384 (`ext4::MAX_DEPTH`). That is lower than the suggested 4096 so that a debug-build stack does not overflow first. No test was added.
