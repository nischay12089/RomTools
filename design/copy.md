# RomTools copy deck

Every user-facing string, in one place. Operations are keyed by their id in `rust/gui/src/ops.rs`.
Layout model follows `design/simplify.md`: **Files** (home) · **Tools** · **Settings**; one primary
action per selected file plus **More actions**; details and log collapsed by default.

## Voice card

```
Register: dry-technical
We sound like: a modder friend sitting next to you who already knows what super and payload are
We never: show tool internals (raw → sparse, header bytes, config/ metadata) · say "unknown" or "Locked" · use exclamation marks or emoji
Sentence shape: short declaratives, verb first · reading age ~12 · one idea per line
```

Rules applied below:
- Buttons are a verb plus an object, three words at most: Unpack super, Show in folder.
- Use Android words (boot image, super, payload, partition, flash). Avoid tool words (raw, LP metadata, transfer list set).
- The same thing keeps one name everywhere: **project**, **Input folder**, **Output folder**, **unpacked folder**, **projects folder**. The word "workspace" is gone.
- Errors say what happened and what to do next. Technical detail goes to the log, never the headline.
- Paths are shown short (`miui_alioth › Output › boot.img`). The full path appears only under **Show full path**.

## Fact sheet

- RomTools unpacks and repacks Android firmware: payload.bin and OTA zips, super, sparse, dat.br, sparsechunk, zstd, ext4, erofs, f2fs and boot images.
- It runs on Windows, Linux and Android. It is free software under GPL-3.0.
- Work happens inside a project folder with `input/`, `output/`, one folder per unpacked partition, and `config/`.
- Some tools need Linux programs (mkfs.erofs, make_ext4fs, e2fsdroid, mkfs.f2fs, extract.f2fs, delta_generator, avbtool) that no build includes yet.
- Mount, unmount and custom scripts need Linux (root or bash).
- Merging fs_config and file_contexts and auto-generating metadata are not built yet.
- On Android, projects live in /sdcard/RomTools and need All files access. This build is sideload only.
- Payload unpacking supports full OTAs only. Incremental OTAs are rejected before anything is written.

---

## 1. Navigation

| Place | Label | Tooltip / subtitle |
|---|---|---|
| Nav item 1 (home) | Files | Your firmware files and what you can do with them |
| Nav item 2 | Tools | Every tool, grouped by job |
| Nav item 3 | Settings | Projects folder, theme, what works on this device |
| Window title | RomTools · {project} | |

Tools page groups (replace Firmware / Partitions / Containers / Boot images / Metadata & Scripts):

| Group heading | Subtitle |
|---|---|
| Firmware packages | Payload, OTA zips, super and dat.br sets |
| Partition images | Unpack to a folder, edit, repack |
| Boot images | boot, vendor_boot, init_boot and recovery |
| Convert and compress | Change how an image is stored. Files inside stay the same. |
| Project config and scripts | fs_config, file_contexts and your own scripts |

## 2. Project switcher

| Element | Text |
|---|---|
| Label | Project |
| Placeholder (none open) | Choose a project |
| Menu item | New project… |
| Menu item | Open project folder |
| Menu item | Delete project… |
| Button on Files page | Add firmware files |
| Button on Files page | Open Input folder |
| Button on Files page | Refresh files |

New project dialog:
- Title: New project
- Field: Project name · hint: "e.g. miui_alioth"
- Helper: Letters, numbers, - and _. RomTools creates Input and Output folders inside it.
- Primary: Create project · Secondary: Cancel
- Error, bad name: Use only letters, numbers, - and _ in the name.
- Error, exists: A project called {name} already exists. Pick another name.

## 3. Files page

Section headings (replace "Input · 9", "Partition folders · 0", "Output · 2"):

| Section | Heading | Empty text |
|---|---|---|
| input/ | Input · {n} files | Copy firmware files here: an OTA zip, payload.bin, super.img or partition images. |
| unpacked folders | Unpacked folders · {n} | Folders appear here after you unpack a partition or boot image. |
| output/ | Output · {n} files | Repacked and converted files appear here. |

Detail panel (collapsed parts in brackets):
- Line 1: {file name} · {friendly type}
- Line 2: {size} · in {Input | Output | project}
- [Show full path] · [Show file info] (header version, block size, inodes; for modders who want it)
- Primary button: per type, see section 5.
- Secondary: More actions ▾ · Show in folder
- No file selected: Select a file to see what you can do with it.

## 4. Friendly file type names

The badge in the file list uses the short name. The detail panel uses the long name.

| Detected kind | Badge | Long name | Note shown in detail panel |
|---|---|---|---|
| Zip (OTA) | OTA zip | OTA package | Contains payload.bin. |
| Payload | payload | Payload (payload.bin) | |
| Super | super | Super image | Holds system, vendor, product and the other dynamic partitions. |
| SparseSuper | super | Super image (sparse) | |
| Sparse, SparseFs | sparse | Sparse image | Convert to a normal image to unpack or edit it. |
| Ext4 | ext4 | ext4 partition image | |
| Erofs | erofs | EROFS partition image | Read-only by design. Unpack to edit, then repack. |
| F2fs | f2fs | F2FS partition image | |
| DatBr | dat.br | Brotli dat image ({name}.new.dat.br) | Needs {name}.transfer.list next to it. |
| DatBr (no .br) | dat | dat image ({name}.new.dat) | Needs {name}.transfer.list next to it. |
| TransferList | list | Transfer list | Goes with {name}.new.dat.br. Select that file instead. |
| Chunk | chunk | Sparse chunk {i} of a set | Select chunk .0 to join the whole set. |
| Zstd | zst | Zstandard-compressed file | |
| Boot (boot) | boot | Boot image | |
| Boot (vendor_boot) | vendor_boot | Vendor boot image | |
| Boot (init_boot) | init_boot | Init boot image | |
| Boot (recovery) | recovery | Recovery image | |
| PartDir | folder | Unpacked partition folder | Edit files here, then repack. |
| BootDir | boot folder | Unpacked boot image | Kernel, ramdisk and dtb. Edit, then repack. |
| Unknown | ? | Unrecognized file | RomTools can't tell what this is. You can still compress it with zstd. |

## 5. Primary action per file type

| Kind | Primary button | In More actions |
|---|---|---|
| OTA zip, payload | Unpack all partitions | Pick partitions · Compress with zstd |
| Super | Extract partitions | Make sparse copy · Make dat.br · Split into chunks · Compress with zstd |
| Sparse super | Extract partitions | Expand sparse image · Compress with zstd |
| Sparse | Expand sparse image | Compress with zstd |
| ext4, EROFS | Unpack to folder | Convert filesystem · Rebuild ext4 (ext4 only) · Make sparse copy · Make dat.br · Split into chunks · Mount image · Compress with zstd |
| F2FS | Unpack to folder | Same as ext4 |
| dat.br, dat | Make normal image | Convert all dat.br · Extract partitions (when the name contains "super") · Compress with zstd |
| Sparse chunk | Join chunks | Extract partitions (when the name contains "super") · Compress with zstd |
| Zstd file | Decompress file | Extract partitions (when the name contains "super") |
| Boot image | Unpack boot image | Compress with zstd |
| Unpacked partition folder | Repack partition (dialog picks ext4, EROFS or F2FS; defaults to the original) | Add file metadata · Show in folder |
| Unpacked boot image | Repack boot image (re-sign is an option inside) | Show in folder |
| Transfer list | (none) | (none) · panel says: Goes with {name}.new.dat.br. Select that file instead. |
| Unrecognized | (none) · button Open in Tools | Compress with zstd |

When the primary action is unavailable, the button stays visible but disabled and the reason sits directly under it (section 7).

## 6. Operations

Columns: **Button** (≤ 3 words) · **Description** (≤ 70 chars, shown under the button and in Tools) ·
**Dialog title** · **Options (default)** · **Success** (always followed by the button **Show in folder**).

### Firmware packages

| id | Button | Description | Dialog title | Options (default) | Success |
|---|---|---|---|---|---|
| payload_all | Unpack all partitions | Extract every partition from payload.bin or an OTA zip into Input | Unpack all partitions | none | Unpacked {n} partitions to Input. |
| payload_sel | Pick partitions | Choose which partitions to extract from payload.bin or an OTA zip | Pick partitions to unpack | Checklist "Partitions" with sizes (all ticked) · links: Select all, Select none | Unpacked {n} partitions to Input. |
| payload_compile | Build payload.bin | Build a full payload.bin from the images in Output | Build payload.bin | none yet | payload.bin saved to Output. |
| payload_compile_ota | Build OTA zip | Build a flashable OTA zip from the images in Output | Build flashable OTA zip | none yet | {name}.zip saved to Output. |
| super_unpack | Extract partitions | Split super into partition images in Input | Extract partitions from super | none (sparse, zstd, dat.br and chunk files are converted on the fly) | Unpacked {n} partitions from super to Input. |
| super_repack | Build super | Build super.img in Output from your partition images | Build super image | Partitions: checklist, Output copies used first (all ticked) · Slot type: A-only / A/B / Virtual A/B (A-only) · Super partition size, bytes (from your firmware's dynamic_partitions.conf) · Advanced, collapsed: Group name (qti_dynamic_partitions) · Group size, bytes, 0 = no limit (from firmware) · Metadata size, bytes (65536) | super.img saved to Output ({size} used of {limit}). Use "Make sparse copy" if your device flashes sparse. |
| inc_unpack | Convert all dat.br | Turn every .new.dat.br set in Input into partition images | Convert dat.br files | Checklist "dat.br files in Input" (all ticked) | Converted {n} images to Input. |
| inc_repack | Make dat.br files | Turn selected images into .new.dat.br files for a flashable zip | Make dat.br files | Checklist "Images in Input" (none ticked) · Compression level, 0 fastest to 11 smallest (6) | Saved {n} dat.br sets to Output. |

### Partition images

| id | Button | Description | Dialog title | Options (default) | Success |
|---|---|---|---|---|---|
| unpack_fs | Unpack to folder | Extract the files from this partition into a folder you can edit | Unpack {partition} | none | Unpacked {partition} to the {partition} folder. |
| unpack_f2fs | Unpack to folder | Extract the files from this F2FS partition into a folder | Unpack {partition} | none | Unpacked {partition} to the {partition} folder. |
| repack_ext4, repack_erofs, repack_f2fs (one dialog) | Repack partition | Build a flashable image from this folder | Repack {partition} | Filesystem: ext4 / EROFS / F2FS (the original type) · ext4 only, Image size: Same as original / Fit the files / Fit the files plus free space / Exact size (Same as original) · Free space, MiB (shown for "plus free space") · Size, bytes (shown for "Exact size") | {partition}.img saved to Output as {fstype} ({size}). |
| convert_fs | Convert filesystem | Change this image to ext4, EROFS or F2FS. Files inside stay the same. | Convert {partition} | Convert to: ext4 / EROFS / F2FS (the first one that differs from the current type) | {partition}.img saved to Output as {fstype}. |
| rebuild_ext4 | Rebuild ext4 | Rebuild this image from its own files. Removes AVB and dm-verity. | Rebuild {partition} | none · note: The rebuilt image no longer passes verified boot. | {partition}.img rebuilt in Output. AVB and dm-verity removed. |
| mount | Mount image | Open this image read-write so you can edit it in place | Mount {partition} | Add free space, MiB (0) | Mounted {partition} at {path}. |
| umount | Unmount image | Unmount and optionally shrink or grow the image | Unmount {partition} | After unmounting: Keep size / Shrink to fit / Add free space (Keep size) | Unmounted {partition}. |

### Convert and compress

| id | Button | Description | Dialog title | Options (default) | Success |
|---|---|---|---|---|---|
| datbr_raw | Make normal image | Turn a .new.dat.br file and its transfer list into an image in Input | Convert to image | none | {name}.img saved to Input ({size}). |
| raw_datbr | Make dat.br | Turn an image into a .new.dat.br file for a flashable zip | Make dat.br | Compress with Brotli: on (on) · Compression level, 0 fastest to 11 smallest (6) | {name}.new.dat.br and {name}.transfer.list saved to Output. |
| sparse_raw | Expand sparse image | Expand this sparse image so you can unpack or edit it | Expand sparse image | none | {name}.raw.img saved to Input ({size}). |
| raw_sparse | Make sparse copy | Save a sparse copy for fastboot flashing in Output | Make sparse copy | none | Sparse {name} saved to Output ({size}). |
| chunk_comp | Split into chunks | Split this image into sparsechunk files for fastboot | Split into chunks | Chunk size, MiB (512) · File name start ({file}_sparsechunk) | Saved {n} chunks ({pattern}.0 to .{last}) to Output. |
| chunk_decomp | Join chunks | Join a full set of sparsechunk files into one image in Input | Join chunks | Save as ({name}.img, from the chunk names) | {name} saved to Input ({size}). |
| zstd_comp | Compress with zstd | Save a smaller .zst copy of this file in Output | Compress with zstd | Compression level, 1 fastest to 22 smallest (9) | {name}.zst saved to Output ({size}). |
| zstd_decomp | Decompress file | Unpack this .zst file into Input | Decompress file | none | {name} saved to Input ({size}). |

### Boot images

| id | Button | Description | Dialog title | Options (default) | Success |
|---|---|---|---|---|---|
| boot_unpack | Unpack boot image | Extract the kernel, ramdisk and dtb into a folder you can edit | Unpack {name} | none | Unpacked {name} to boot › {name}. |
| boot_repack | Repack boot image | Build a flashable boot image from this folder | Repack {name} | none | {name}.img saved to Output. |
| boot_avb | Checkbox: Re-sign image | Re-sign the repacked image so verified boot accepts it | (a checkbox inside Repack {name}, no dialog of its own) | off; disabled with reason until avbtool ships | {name}.img repacked and re-signed in Output. |

Warning shown with boot_repack success when the original had an AVB footer:
"The AVB signature was not rebuilt. Re-sign the image before flashing on a device with verified boot."

### Project config and scripts

| id | Button | Description | Dialog title | Options (default) | Success |
|---|---|---|---|---|---|
| merge_oplus | Merge OPLUS metadata | Merge my_* partition fs_config and file_contexts into the main ones | Merge OPLUS metadata | none yet | Merged metadata for {n} partitions. |
| merge_nondyn | Merge into system | Merge product and system_ext fs_config and file_contexts into system | Merge into system | none yet | Merged product and system_ext into system. |
| autogen_meta | Add file metadata | Add fs_config and file_contexts lines for files you added | Add metadata for new files | none yet | Added entries for {n} new files. |
| custom_scripts | Run your script | Run one of your bash scripts on this project | Run a script | Script: list of scripts in the project's scripts folder | {script} finished. |

Shared dialog buttons: primary is the operation button text (Extract partitions, Join chunks), never Run. Secondary is **Cancel**.
Dialog footer line: Saves to: {Input | Output | project folder} › {name}.

## 7. Unavailable reasons

Unavailable operations sit last in every list (More actions, Tools groups), under one collapsed line:
**Not available on {Windows | Android | this build} ({n})**. Accessible label: "{n} actions not available on {platform}, expand to see why".
Expanded, each row is the operation name plus one reason (≤ 60 characters, no "Unavailable ·" prefix). Program names appear only in Settings › What works here.

| Requirement | Which ops | Short reason (everywhere) | Settings › What works here |
|---|---|---|---|
| Linux tool, not bundled (tier B) | unpack_f2fs, repack_ext4, repack_erofs, repack_f2fs, convert_fs, rebuild_ext4, payload_compile, payload_compile_ota, boot_avb | Needs a Linux tool that this version doesn't include yet | Needs {tool}. Not bundled in any build yet. |
| Root and loop devices (tier C) | mount, umount | Windows/Android: Linux only, needs root · Linux: Coming in a later update | Needs Linux with root (loop devices). |
| bash (tier C) | custom_scripts | Windows/Android: Linux only, scripts run in bash · Linux: Coming in a later update | Needs Linux with bash. |
| Not built yet | merge_oplus, merge_nondyn, autogen_meta | Coming in a later update | Not built yet. |

{tool} values: extract.f2fs · make_ext4fs and e2fsdroid · mkfs.erofs · mkfs.f2fs · delta_generator · avbtool.

Why not "Needs the Linux build" (simplify.md): on Linux these tools are not wired either (ops.rs `reason()`), so that line would be false there. One honest line works on every platform.

Replaces: "Locked", "Unavailable · Needs mkfs.erofs / make_ext4fs / mkfs.f2fs for the build step · Works in the Linux build".

## 8. Progress, cancel and log

| State | Text |
|---|---|
| Running, bytes | {Verb-ing} {item} · {done} of {total} · {speed}/s · {left} left |
| Running, items | {Verb-ing} {item} · {done} of {total} files · {elapsed} |
| Running, starting | Starting {operation}… |
| Stopping | Stopping… |
| Done | Done in {took} · {success message} |
| Failed | Failed · {failure headline} |
| Stopped | Stopped after {took} |
| Waiting | Waiting for the current job to finish |
| Log toggle | Show log / Hide log |
| Log button | Open log folder |

Verbs used: Unpacking, Extracting, Building, Converting, Compressing, Decompressing, Joining, Splitting.

Cancel button on the progress bar: **Stop job**

Cancel confirm dialog:
- Title: Stop {operation}?
- Body: Files that already finished stay. The file being written is deleted. Your input files are not touched.
- Body, multi-image jobs: Files that already finished stay. One half-written image may be left in {Input | Output}. Your input files are not touched.
- Primary (destructive): Stop job · Secondary: Keep running

After stopping: "Stopped. Finished files were kept and the half-written file was deleted."

## 9. Failure messages

Headline is shown in the status bar and dialog. Detail line is smaller. Raw error text goes to the log with **Show log**.

### Shared (every operation)

| Case | Headline | Detail |
|---|---|---|
| No file selected | Select a file first. | |
| Input file gone | {name} is no longer in {folder}. | It may have been moved or deleted. Refresh files and try again. |
| Wrong type | RomTools can't use {name} for this. | This tool needs {friendly type}. Pick another file. |
| Damaged or unreadable | Couldn't read {name}. | The file may be damaged or still downloading. Show log for details. |
| Not enough space | Not enough free space for {name}. | Free some space on this drive, or move the projects folder in Settings. |
| File over 4 GiB on FAT32 | This drive can't hold files over 4 GiB. | Move the projects folder to an NTFS, exFAT or ext4 drive in Settings. |
| File in use (Windows) | Couldn't write {name}. | Close any program that has it open, then try again. |
| Output already exists | {name} already exists in {folder}. | Rename or delete it, then try again. |
| No permission | RomTools isn't allowed to write to {folder}. | On Android, allow All files access. On desktop, pick another projects folder. |
| Cancelled | Stopped. | Finished files were kept. |
| Anything else | {operation} failed. | Show log for details. |

### Per operation

| id | Case | Headline | Detail |
|---|---|---|---|
| payload_all, payload_sel | Incremental OTA | This is an incremental OTA. | RomTools unpacks full OTAs only. Download the full ROM zip for your device. |
| payload_all, payload_sel | Not a payload | This zip has no payload.bin inside. | Pick an OTA zip from a full ROM, or payload.bin itself. |
| payload_sel | Nothing ticked | Tick at least one partition. | |
| super_unpack | Not super | {name} doesn't contain a super image. | Pick super.img, or its sparse, chunk, zstd or dat.br version. |
| super_repack | Too big | The selected partitions are {over} larger than super. | Untick a partition or raise the super partition size. |
| super_repack | Nothing ticked | Tick at least one partition. | |
| super_repack | Bad group name | Use only letters, numbers and _ in the group name. | |
| inc_unpack | Nothing ticked | Tick at least one dat.br file. | |
| inc_repack | Nothing ticked | Tick at least one image. | |
| datbr_raw, inc_unpack, super_unpack | Missing transfer list | {name}.transfer.list is missing. | Copy it into Input next to {name}.new.dat.br. |
| chunk_decomp | Incomplete set | Chunk {i} is missing from this set. | Copy every {pattern}.N file into the same folder. |
| chunk_comp, chunk_decomp | Bad file name | Enter a file name without folders. | |
| unpack_fs | Case collisions (Windows; warning, not failure) | Unpacked {partition}. {n} files had names that differ only by case. | Windows can't hold both, so RomTools renamed the copies. Show log for the list. |
| boot_unpack | Not a boot image | {name} isn't a boot image RomTools can read. | Supported: boot, vendor_boot, init_boot and recovery. |

### Field validation (inline, under the field)

| Case | Text |
|---|---|
| Not a number | Enter a number. |
| Out of range | Enter a number from {lo} to {hi}. |
| Empty required | Enter a {field name}. |

## 10. First run

Desktop:
- Title: Where should RomTools keep projects?
- Body: Unpacked firmware is large. Pick a drive with 20 GB or more free. FAT32 drives can't hold files over 4 GiB.
- Field: Projects folder (default: the RomTools folder in your Documents)
- Primary: Use this folder · Secondary: Choose another folder

Then, with no project:
- Title: Create your first project
- Body: A project is one folder per ROM. Put firmware files in its Input folder and results land in Output.
- Primary: New project

Empty project (no files in Input):
- Title: Add firmware to {project}
- Body: Copy an OTA zip, payload.bin, super.img or partition images into the Input folder, then refresh.
- Primary: Open Input folder · Secondary: Refresh files

## 11. Android storage permission

Screen (first run, before any project):
- Title: Allow access to your files
- Body: RomTools keeps projects in /sdcard/RomTools so file managers, text editors and Termux can open the unpacked folders. Android calls this permission "All files access".
- Small print: RomTools does not upload anything.
- Primary: Allow access (opens Settings › Apps › RomTools › All files access)
- Secondary: Use app storage

Returning from Settings without the grant:
- Text: Access is still off. Turn on "Allow access to manage all files" for RomTools.
- Buttons: Open Settings again · Use app storage

When Settings can't be opened:
- Text: Open Settings › Apps › RomTools › All files access and turn it on.

Banner when using app storage (persistent, on Files page):
- Text: Projects are in app storage. Other apps can't open them.
- Button: Allow access

## 12. Delete project

- Title: Delete {project}?
- Body: This removes the whole project folder from disk: Input, Output and every unpacked folder. You can't undo this.
- Field: Type {project} to confirm
- Primary (destructive, enabled only when the name matches): Delete project
- Secondary: Keep project
- Success toast: Deleted {project}.

## 13. Settings

| Element | Text |
|---|---|
| Section | Projects folder |
| Helper | Where every project lives. Pick a drive with 20 GB or more free. FAT32 can't hold files over 4 GiB. |
| Button | Change folder |
| Error | RomTools can't write to this folder. Pick another one. |
| Section | Storage access (Android) |
| Status, granted | All files access is on. Projects are in /sdcard/RomTools. |
| Status, denied | Projects are in app storage. Other apps can't open them. |
| Button | Allow access |
| Section | Appearance |
| Option | Theme: Dark / Light (Dark) |
| Option | Reduce motion: Off / On (Off) |
| Section | What works here |
| Helper | Tools that need something this device doesn't have, and why. |
| Section | About |
| Body | RomTools {version}. Unpacks and repacks Android firmware on Windows, Linux and Android. Free software under GPL-3.0. |
| Button | View source code |

## 14. Small UI strings

| Old | New |
|---|---|
| Run… | (operation button, e.g. Unpack super) |
| Locked | (disabled operation button + reason line) |
| Open input/ | Open Input folder |
| Open folder | Show in folder |
| Refresh | Refresh files |
| Open logs | Open log folder |
| Cancel (progress bar) | Stop job |
| Show path | Show full path |
| New (project) | New project |
| Delete (project) | Delete project… |
| unknown | Unrecognized file |
| Unknown type · header 26 74 ad… | RomTools can't tell what this is. (header bytes move to Show file info) |
| Operations | What you can do |
| Choose an operation manually from the tool pages. | You can still compress it with zstd. |
| Extract an ext4 or erofs image to `<project>/<partition>/` plus config/ metadata | Extract the files from this partition into a folder you can edit |
| raw → sparse · Write an Android sparse copy of a raw image to output/ | Make sparse copy · Save a sparse copy for fastboot flashing in Output |
| wrote C:\Users\…\output\vendor_bin.img.zst (50.01 MiB) · 00:00:13 | vendor_bin.img.zst saved to Output (50.01 MiB) · Show in folder |
| No workspace folder: set one in Settings | Choose a projects folder in Settings first. |
| Workspace not usable: {path} ({e}) | RomTools can't use {folder}. Pick another projects folder in Settings. |
| Create or open a project first | Create or open a project first. |
| Project is empty | (empty-project screen, section 10) |

---

## Assumptions and open questions

Assumptions made so the deck reads finished (each needs a yes from the owner):
1. Default Brotli level 6 for raw_datbr and inc_repack. The code today leaves it empty (raw_datbr: empty means plain .new.dat; inc_repack: required, no default). Upstream asks every time.
2. Default slot type A-only for super_repack, matching choice index 0 in ops.rs. Most current devices are Virtual A/B, so a default read from dynamic_partitions.conf would be better.
3. repack_ext4 size choices and the default "Same as original" come from PARITY.md (old size / folder size / free space / manual). The code has no sheet for it yet.
4. Default desktop projects folder in Documents. The code's current default is not confirmed.
5. Boot kind names (vendor_boot, init_boot, recovery) assume the detail panel can tell them apart from the header or file name; detect.rs gives one badge, "boot", for all.
6. "Not enough space", "no permission", "incomplete chunk set", "zip without payload.bin" and "not a boot image" assume the core returns a distinguishable error kind. Today some arrive as plain text and need mapping.
7. The privacy line on the Android permission screen ("does not upload anything") is true for the current code, which has no network calls. Keep it only while that stays true.

Needs confirming:
- Tier B short reason differs from simplify.md ("Needs the Linux build"); see section 7 for why.
- Whether custom_scripts uses a scripts folder inside the project, and its name.
- Mount point path shown in the mount success message.

Differences from design/simplify.md for the coordinator to reconcile:
- Tier B short reason: "Needs a Linux tool that this version doesn't include yet", not "Needs the Linux build" (section 7).
- Settings "Feature availability" is renamed "What works here"; "Workspace folder" is renamed "Projects folder".
- Group names use "and" instead of "&" ("Convert and compress", "Project config and scripts").
- Primary labels: sparse and dat.br use "Expand sparse image" / "Make normal image" (3 words) instead of "Convert to normal image"; Boot uses "Unpack boot image", BootDir "Repack boot image", PartDir "Repack partition", Zstd "Decompress file".
- autogen_meta is "Add file metadata", not "Fix missing permissions".
- First run uses "Use this folder" / "Create your first project" instead of a bare "Continue".
