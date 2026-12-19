# Feature parity: upstream bash/Python → Rust port

Upstream menu tree (`tool/functions`, `tool_cli`) mapped to the Rust port.

Tiers:
- **A**: pure Rust, works on Windows, Linux and Android.
- **B**: needs a bundled external tool (mkfs.erofs, mkfs.f2fs, e2fsdroid, delta_generator). Upstream ships these only as Linux ELF, so they work on Linux now and need Windows/Android builds later.
- **C**: needs Linux loop devices and root. Visible but disabled on Windows and Android, with a one-line reason.

| # | Upstream menu | Function(s) | Tier | Rust module | Status |
|---|---|---|---|---|---|
| P | Projects: create / open last / delete | `prj_create`, `prj_open`, `prj_delete` | A | `core::project` | todo |
| 0 | Boot image editor: unpack | `unpack_bootimg` | A | `core::bootimg` | todo |
| 0 | Boot image editor: repack | `repack_bootimg` | A (AVB re-sign: B) | `core::bootimg` | todo |
| 1 | Super: unpack raw / sparse / sparsechunk / zstd / dat.br | `super_u_*` | A | `core::lp` + converters | todo |
| 1 | Super: repack | `super_r` | A | `core::lp` | todo |
| 2 | Incremental dynamic: repack raw → dat.br | `inc_dynamic_compress` | A | `core::sdat` | todo |
| 2 | Incremental dynamic: unpack | `inc_dynamic_decompress` | A | `core::sdat` | todo |
| 3 | dat.br → raw, raw → dat.br | `datbr_raw`, `raw_datbr` | A | `core::sdat` | todo |
| 3 | raw ↔ sparse | `raw_sparse`, `sparse_raw` | A | `core::sparse` | todo |
| 4 | Unpack ext4 / erofs | `unpack_ext4`, `unpack_erofs` | A | `core::ext4`, `core::erofs` | todo |
| 4 | Unpack f2fs | `unpack_f2fs` | B (extract.f2fs) | `core::external` | todo |
| 4 | Repack ext4 (old size / folder size / free space / manual) | `repack_ext4_img_*` | B (make_ext4fs/e2fsdroid) | `core::external` | todo |
| 4 | Repack erofs / f2fs | `repack_erofs`, `repack_f2fs` | B | `core::external` | todo |
| 5 | Convert fstype (6 pairs) | `convert_*` | A extract + B build | composed | todo |
| 6 | Rebuild ext4 (removes AVB) | `rebuild_ext4` | B | `core::external` | todo |
| 7 | Mount / umount (+resize) | `mount_*`, `umount_*` | C | n/a | Linux only |
| 8 | Sparsechunk: raw → chunks, chunks → raw | `sparsechunk_comp/decomp` | A | `core::sparsechunk` | todo |
| 9 | Payload: unpack all / one partition | `payload_all`, `payload_s_part` | A (full OTA ops) | `core::payload` | todo |
| 9 | Payload: compile payload.bin / OTA.zip | `payload_compile*` | B (delta_generator) | `core::external` | todo |
| 10 | Custom scripts | `custom_scripts` | C (bash) | n/a | Linux only |
| 11 | Merge fs_config & file_contexts (OPLUS / product+system_ext) | `merge_oplus`, `merge_non_dynamic` | A | `core::fsmeta` | todo |
| 12 | Zstd compress / decompress | `compress_zstd`, `decompress_zstd` | A | `core::zstd_tools` | todo |
| — | Auto-generate fs_config & file_contexts | `patch_merge_fsconf_contexts` | A | `core::fsmeta` | todo |

## Extracted tree format (why it differs from upstream)

NTFS and Android shared storage cannot hold uid/gid, mode bits, SELinux xattrs or device nodes, and NTFS is case-insensitive.
Upstream relies on Linux keeping that metadata on disk. The port writes it next to the files instead:

```
<workdir>/<project>/
  input/                    files to unpack
  output/                   repacked results
  <partition>/              extracted files
  config/<partition>_fs_config        path uid gid mode [capabilities]
  config/<partition>_file_contexts    path selinux-context
  config/<partition>_symlinks         path -> target  (symlinks are never created on disk)
```

The `config/` names match upstream's so repack logic and custom scripts read the same files.
