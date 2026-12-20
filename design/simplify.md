# Simplify: RomTools GUI (distill pass)

Goal: fewer things on screen at once. **Every feature stays reachable** (see the table in section 8). This spec overrides `design/shape.md` where they conflict. It does not cover look and feel: no colors, fonts or pixel values.
Op ids refer to `rust/gui/src/ops.rs`, kinds to `rust/gui/src/detect.rs`.

## Rules (apply everywhere)
1. **Show one obvious next step per screen.** Use one primary button. Everything else is quieter: text buttons, menu items, or disclosures.
2. **Main surface shows names, friendly types and human sizes only.** No full paths, byte counts, header bytes or file extensions as badges.
3. **No keyboard hints in the nav.** The shortcuts still work. They are listed in Settings › Keyboard, and each nav item shows its shortcut as a tooltip.
4. **Use plain words.** Copy follows the glossary in section 9. Never show "unknown", "Locked", "raw → sparse" or "Containers".
5. **Unavailable operations never sit inline with available ones.** They are grouped under one collapsed line (section 3).

## 1. Navigation

### Desktop: 3 destinations, down from 6
Jobs 1-4 in brief.md all start from a file the user already has. That makes file-first the frequent path. Tool-first is only needed for the 8 multi-input operations. Four separate tool destinations cost the user a choice on every visit while serving the rarer path.

| Destination | Contains | Replaces |
|---|---|---|
| **Files** (home) | Project files, detail panel, actions | Workspace |
| **Tools** | All operations on one page, in 5 plain-word groups (below) | Firmware, Partitions, Containers, Boot images, Metadata & Scripts |
| **Settings** (pinned at the bottom) | Workspace folder, Feature availability, Keyboard, About | Settings |

- **Project switcher:** stays at the top of the sidebar (section 5).
- **Shortcuts:** Ctrl+1 = Files, Ctrl+2 = Tools, Ctrl+, = Settings.

**Tools page groups.** One scrolling page with group headings. A heading is not a tab. Each row has the operation name and a one-line description. Selecting a row opens the operation dialog with an input picker.

| Group heading | Ops (id) |
|---|---|
| **Firmware packages** (OTA, payload, super) | payload_all, payload_sel, super_unpack, super_repack, payload_compile, payload_compile_ota, inc_unpack, inc_repack |
| **Partition images** (ext4, erofs, f2fs) | unpack_fs, unpack_f2fs, repack_ext4, repack_erofs, repack_f2fs, convert_fs, rebuild_ext4, mount, umount |
| **Boot images** | boot_unpack, boot_repack (AVB re-sign is an option inside it) |
| **Convert & compress** | datbr_raw, raw_datbr, sparse_raw, raw_sparse, chunk_decomp, chunk_comp, zstd_comp, zstd_decomp |
| **Project config & scripts** | merge_oplus, merge_nondyn, autogen_meta, custom_scripts |

- **Unavailable ops on the Tools page:** each group puts its unavailable ops last, under the collapsed line "Not available on Windows (N)" (section 3).
- **Search:** a filter box at the top of Tools matches op names and descriptions. This is a **proposal**, cheap to add. Skip it if time is short.

### Android (compact): bottom bar with 3 items
- **Bar items:** Files · Tools · Settings. These are the same three destinations, so there is no "More" page.
- **Project switcher:** the title in the top app bar.
- **Running operation:** the running strip sits above the bottom bar.
- **Medium and expanded widths:** a navigation rail with the same 3 items.

## 2. Files (home)

### List
One list with three sections, in this order:
- **Input:** files to work on (`input/`)
- **Unpacked:** partition folders and boot folders
- **Output:** built results (`output/`)

**Section headers:**
- Each header shows its name and a count.
- A collapsed section remembers its state.
- An empty section shows one quiet line: "Nothing unpacked yet".

**Rows:**
- A row shows **name · friendly type · human size**.
- Sizes use 1 decimal and drop ".0": "64 KB", "1.2 GB", "200 MB". Use KB/MB/GB, not KiB.
- Folders show the number of items instead of a size.
- `*.transfer.list` and `*_sparsechunk.1..N` are **not separate rows**. They fold into their parent row: "odm (dat.br + list)" or "super (8 chunks)". This removes noise and avoids confusing selections.

**Header bar actions:**
- **Add files** (primary when the project is empty, quiet otherwise).
- **Open project folder** (text button).
- There is no Refresh button. The list refreshes when the window gets focus and after each operation finishes. Refresh moves to the ⋯ menu, with F5 as its shortcut.

### Friendly type names (Kind → label → primary action)
| Kind | Label shown | Primary action (one button) | "More actions" (enabled ones) |
|---|---|---|---|
| Zip | Firmware package (OTA zip) | **Unpack all partitions** (payload_all) | Unpack selected partitions… (payload_sel), Compress (zstd_comp) |
| Payload | Firmware package (payload) | **Unpack all partitions** (payload_all) | payload_sel, zstd_comp |
| Super | Super partition | **Extract partitions** (super_unpack) | Make sparse copy (raw_sparse), Make flashable dat.br (raw_datbr), Split into chunks (chunk_comp), zstd_comp |
| SparseSuper | Super partition (sparse) | **Extract partitions** (super_unpack) | Convert to normal image (sparse_raw), zstd_comp |
| Sparse / SparseFs | Sparse image | **Convert to normal image** (sparse_raw) | zstd_comp |
| Ext4 | ext4 partition | **Unpack to folder** (unpack_fs) | raw_sparse, raw_datbr, chunk_comp, zstd_comp (+ convert_fs, rebuild_ext4, mount when available) |
| Erofs | erofs partition | **Unpack to folder** (unpack_fs) | raw_sparse, raw_datbr, chunk_comp, zstd_comp (+ convert_fs, mount) |
| F2fs | f2fs partition | **Unpack to folder** (unpack_f2fs) | raw_sparse, raw_datbr, chunk_comp, zstd_comp (+ convert_fs, mount) |
| DatBr | Flashable dat.br image | **Convert to normal image** (datbr_raw) | Unpack all dat.br in Input (inc_unpack), Extract partitions (super_unpack, only if the name contains "super"), zstd_comp |
| Chunk | Sparse chunks (N parts) | **Join chunks** (chunk_decomp) | super_unpack (if super), zstd_comp |
| Zstd | Compressed image (zstd) | **Decompress** (zstd_decomp) | super_unpack (if super) |
| Boot | Boot image | **Unpack** (boot_unpack) | zstd_comp |
| PartDir | Unpacked partition | **Repack** (repack dialog, filesystem picker defaults to the original fs) | Fix missing permissions (autogen_meta), Open folder |
| BootDir | Unpacked boot image | **Repack** (boot_repack) | Open folder |
| Unknown | Unrecognized file | none | "Open in Tools…" button (goes to Tools) + zstd_comp |

**When the primary action is unavailable on this build** (for example PartDir on Windows, because repack needs Tier B tools):
- The primary button is replaced by a disabled button with the same label.
- One line under it gives the reason: "Repack needs the Linux build for now". Its link reads "What works on Windows".
- **Do not** promote some other operation to primary.

**Output rows:** use the same table. The primary action for an image in Output is **Show in folder**. Its operations stay under More actions.

### Detail panel (desktop right side; Android bottom sheet on tap)
Top to bottom:
1. **Name** and friendly type. No badge box.
2. **One line of facts.** Size, plus at most 2 type facts:
   - payload: "17 partitions · full OTA"
   - boot: "Header v4 · Android 14"
   - partition: "Filesystem ext4"
3. **Primary action** button.
4. **More actions ▸** (collapsed). It opens a plain list of enabled operations, each as one line with a name. The description appears as a tooltip on desktop and as a second line on Android.
   - The last item in the list is **"Not available on Windows (N) ▸"**. It is collapsed and nested (section 3).
5. **Details ▸** (collapsed). It contains:
   - Full path, with Copy and Show in folder
   - Exact bytes
   - Header bytes (Unknown type only)
   - Detected container/fs
6. **Show in folder.** A quiet text button. It replaces "Open folder" as a big button.

**Nothing selected:**
- Desktop: the panel shows "Select a file to see what you can do with it".
- Android: there is no panel.

## 3. Unavailable operations (replaces the inline disabled-row pattern)
- Wherever operations are listed (More actions, Tools groups), unavailable ops go **last, under one collapsed line**: "Not available on Windows (2)". The platform word follows the build: Windows / Android / "in this build".
- **Expanded,** each row shows the operation name and one short reason, without the "Unavailable ·" prefix:
  - Tier B: "Needs the Linux build" (do not name the binary on the surface).
  - Tier C: "Needs Linux with root".
  - NotInCore: "Coming in a later update".
- The binary name ("make_ext4fs / e2fsdroid") appears only in **Settings › Feature availability**. The short reason links there.
- **Accessibility:** the collapsed line can be focused. Its accessible label is "2 actions not available on Windows, expand to see why".
- **Options inside a dialog** follow the shape.md rule: the control is disabled with a short reason. Example: AVB re-sign in Boot repack.
- **This supersedes** shape.md's "every row always visible inline". Nothing is hidden silently: the line states the count.

## 4. Operation dialog
**Order:**
1. Title (verb + object): "Unpack system to a folder"
2. Required choice(s) only
3. Smart defaults, already applied
4. **Advanced ▸** (collapsed)
5. Primary button: the verb itself ("Unpack", "Repack", "Extract 17 partitions"), never "Run". A quiet Cancel sits next to it.

**Destination:** shown as one line, "Saves to Output" or "Saves to Unpacked › system". The full path is in Advanced. Pre-flight problems appear inline above the button, only when there is a problem.

**Shown by default and hidden in Advanced, per operation:**
| Op | Visible by default | In Advanced |
|---|---|---|
| unpack_fs / unpack_f2fs / boot_unpack / sparse_raw / datbr_raw / zstd_* / chunk_* / raw_sparse / raw_datbr | nothing: input name + destination line only, so these are one click | Output name, overwrite behaviour, full path |
| payload_all | nothing | Destination path |
| payload_sel | partition checklist (name + size, running total vs free space, Select all) | — |
| super_unpack | nothing (source container auto-detected) | Source type override (raw / sparse / sparsechunk / zstd / dat.br), partitions to extract |
| repack_ext4 / erofs / f2fs | Filesystem (defaults to the original) | ext4 size mode (default **Same as original**, plus Fit contents / Add free space / Exact size, each with its computed number), output name |
| convert_fs | Target filesystem | Size mode (ext4 target) |
| rebuild_ext4 | nothing | Output name |
| boot_repack | nothing | Edit kernel command line, AVB re-sign (disabled with reason where unavailable) |
| super_repack | Partitions checklist (preselected from the original super if known, Output preferred), size bar | Device super size, Slot layout (default from the original metadata, else A/B), Group name/size, Output raw/sparse |
| inc_unpack | nothing (all sets in Input) | — |
| inc_repack | Images checklist | dat.br compression level (if exposed) |
| payload_compile / _ota | Images checklist (all of Output preselected) | Output name |
| merge_oplus / merge_nondyn / autogen_meta | nothing | Which partitions |
| mount / umount | nothing | Resize option |
| custom_scripts | Script picker | — |

**Behaviour:**
- **Overwrite:** default is "Keep both" (adds a suffix) with no dialog. Advanced has "Replace existing".
- **Pre-flight errors:** shown inline, one sentence with the fix: "Not enough space: needs 6.2 GB, 3.1 GB free".
- **No-choice ops run immediately.** If an op has no required choice (most single-file ops), the Primary action from the detail panel runs it at once; the status bar shows "Saving to Output…". Ops that need more than 1 GB free still open the dialog so the space check is visible. Choosing from More actions or Tools always opens the dialog.

## 5. Project switcher
- **Control:** a dropdown with the current project name. Its list shows project name and last opened.
- **Footer:** **+ New project**.
- **Removed from the sidebar:** the New and Delete buttons.
- **Delete:** moves to a ⋯ menu next to the switcher. The menu has Rename (**proposal**), Show in folder, and Delete project…
  - Confirm text: "Delete miui_alioth? This removes 12.4 GB from disk and cannot be undone."
  - The user must type the project name. The dialog shows the space it frees.
  - Delete is the only destructive-styled control in the app, and it appears only inside this dialog.
- **Android:** tap the app-bar title to open a sheet with the list and + New project. Long-press a project for Delete…

## 6. Status bar and log (replaces the always-open dock)
**The log is collapsed by default.** A one-line **status bar** sits at the bottom of the window. On Android it is the strip above the bottom bar.

| State | Status bar shows | Actions |
|---|---|---|
| Idle, nothing run yet | nothing (bar hidden) | — |
| Running | "Extracting system (3/12) · 1.2 of 4.0 GB · 2 min left" + thin progress | Stop (with confirm), Show log |
| Done | "Done: vendor_bin.img.zst in Output (50 MB, 13 s)" | **Show in folder** (primary), Select it (jumps to the row in Files), Show log |
| Done with warnings | "Done with 3 warnings" | Show log (opens on the warnings) |
| Failed | "Failed: Not enough space on drive C:" | Retry, Show log |
| Cancelled | "Stopped. Finished files kept in Input." | Show log |

**Log rules:**
- "Show log" opens a panel (desktop: bottom panel, size remembered; Android: sheet).
- The panel has **Copy all** and **Open log file**. Ctrl+L toggles it.
- **Paths in log lines are relative to the project:** `output/vendor_bin.img.zst`, not `C:\Users\...`.
- **The result path is written once.** The status bar names it and the log logs it once at the end. Remove the "→ path" on the start line.
- **Hide timestamps relative to start** when an operation ran under a minute.
- **Long operations:** on failure, the log opens automatically.
- Operations history (past logs) is reached from the log panel header ("Earlier operations ▸").

## 7. Empty states and first run
| Situation | Message | Action |
|---|---|---|
| First launch | "RomTools unpacks Android firmware into folders you can edit, then builds it back." | Continue |
| Workspace folder | "Where should RomTools keep your projects?" Default `Documents/RomTools` (desktop), `/sdcard/RomTools` (Android, All-files access already decided) | Choose folder / Use default |
| Android permission denied | Banner: "Other apps can't see your files. Unpacked folders can only be edited inside RomTools." | Grant access |
| No projects | "Create a project for each firmware you work on." | **New project** |
| Empty project | "Put firmware files in the Input folder: an OTA zip, payload.bin, super.img or any partition image." | **Add files** (primary), **Open Input folder** |
| Nothing unpacked | "Unpack a partition or boot image to edit its files." | — |
| Output empty | "Repacked images appear here." | — |
| Unrecognized file | "RomTools doesn't recognize this file." | **Open in Tools…** · Details ▸ (header bytes) |
| Workspace folder missing | "The workspace folder was moved or deleted." | Locate… / Create new |

- **Returning user:** reopens the last project in Files, nothing preselected.
- **Tools check (Linux):** removed from first run. It lives in Settings › Feature availability, so first run is 3 steps, down from 5.

## 8. Feature → location map (nothing lost)
"Primary" = the main button on the detail panel for that file type. "More" = More actions. "Unavail" = under "Not available on … (N)" on Windows and Android today. Every op is also on the **Tools** page in its group.

| PARITY row | Feature (op id) | Files: where | Tools group |
|---|---|---|---|
| P | Create project | Switcher › + New project; empty state | — |
| P | Open project / open last | Switcher; auto on launch | — |
| P | Delete project | Switcher ⋯ › Delete project… (typed confirm) | — |
| 0 | Boot unpack (boot_unpack) | Boot image › Primary | Boot images |
| 0 | Boot repack (boot_repack) | Unpacked boot image › Primary | Boot images |
| 0 | AVB re-sign (boot_avb) | Boot repack dialog › Advanced (disabled + reason) | Boot images (inside repack) |
| 1 | Super unpack raw/sparse | Super partition › Primary | Firmware packages |
| 1 | Super unpack via sparsechunk / zstd / dat.br | Chunks / Zstd / dat.br › More (if super); dialog Advanced › Source type | Firmware packages |
| 1 | Super repack (super_repack) | — (multi-input) | Firmware packages |
| 2 | Incremental dynamic unpack (inc_unpack) | dat.br › More "Unpack all dat.br in Input" | Firmware packages |
| 2 | Incremental dynamic repack (inc_repack) | — (multi-input) | Firmware packages |
| 3 | dat.br → raw (datbr_raw) | dat.br › Primary "Convert to normal image" | Convert & compress |
| 3 | raw → dat.br (raw_datbr) | Partition / Super › More "Make flashable dat.br" | Convert & compress |
| 3 | sparse → raw (sparse_raw) | Sparse image › Primary | Convert & compress |
| 3 | raw → sparse (raw_sparse) | Partition / Super › More "Make sparse copy" | Convert & compress |
| 4 | Unpack ext4 / erofs (unpack_fs) | ext4 / erofs partition › Primary | Partition images |
| 4 | Unpack f2fs (unpack_f2fs) | f2fs partition › Primary (Unavail on Win/Android: disabled primary + reason) | Partition images |
| 4 | Repack ext4 + 4 size modes (repack_ext4) | Unpacked partition › Primary "Repack" (fs = ext4), size in Advanced; Unavail on Win/Android | Partition images |
| 4 | Repack erofs / f2fs | Unpacked partition › Repack › Filesystem choice; Unavail on Win/Android | Partition images |
| 5 | Convert filesystem, 6 pairs (convert_fs) | Partition › More (Unavail on Win/Android) | Partition images |
| 6 | Rebuild ext4 (rebuild_ext4) | ext4 partition › More (Unavail) | Partition images |
| 7 | Mount / umount / resize (mount, umount) | Partition › More (Unavail: needs Linux + root) | Partition images |
| 8 | raw → sparsechunk (chunk_comp) | Partition / Super › More "Split into chunks" | Convert & compress |
| 8 | sparsechunk → raw (chunk_decomp) | Sparse chunks › Primary "Join chunks" | Convert & compress |
| 9 | Payload unpack all (payload_all) | Firmware package › Primary | Firmware packages |
| 9 | Payload unpack one/selected (payload_sel) | Firmware package › More | Firmware packages |
| 9 | Compile payload.bin (payload_compile) | — (multi-input) | Firmware packages (Unavail) |
| 9 | Compile OTA.zip (payload_compile_ota) | — (multi-input) | Firmware packages (Unavail) |
| 10 | Custom scripts (custom_scripts) | — | Project config & scripts (Unavail: Linux) |
| 11 | Merge OPLUS (merge_oplus) | — | Project config & scripts (Unavail: coming later) |
| 11 | Merge product + system_ext (merge_nondyn) | — | Project config & scripts (Unavail: coming later) |
| 12 | Zstd compress (zstd_comp) | Most files › More "Compress (zstd)" | Convert & compress |
| 12 | Zstd decompress (zstd_decomp) | Compressed image › Primary "Decompress" | Convert & compress |
| — | Auto-generate metadata (autogen_meta) | Unpacked partition › More "Fix missing permissions"; repack pre-check | Project config & scripts |
| — | Log, history | Status bar › Show log › Earlier operations | — |
| — | Feature availability, tool names | Settings › Feature availability | — |
| — | Workspace location | Settings › Workspace folder | — |

## 9. Glossary changes (surface words)
| Was | Now |
|---|---|
| Workspace (screen) | Files (the *folder* is still "workspace folder" in Settings) |
| Partition folders | Unpacked |
| Containers | Convert & compress |
| Metadata & Scripts | Project config & scripts |
| Metadata / fs_config & file_contexts (on the surface) | Permissions and SELinux labels ("Fix missing permissions"); the file names stay in descriptions and in Details |
| unknown | Unrecognized file |
| Locked / Run… | the verb ("Unpack", "Join chunks"); disabled buttons keep their verb |
| raw → sparse / sparse → raw | Make sparse copy / Convert to normal image |
| raw → dat.br / dat.br → raw | Make flashable dat.br / Convert to normal image |
| raw → sparsechunk / sparsechunk → raw | Split into chunks / Join chunks |
| Incremental dynamic: unpack / repack | Unpack all dat.br in Input / Make dat.br set from images |
| Payload: unpack all | Unpack all partitions |
| Unavailable · Needs X · Works in the Linux build | Needs the Linux build (X only in Settings) |
| Open input/ | Open Input folder |

The technical term stays in each row's description and tooltip ("Android sparse format"), so experts can still match it to upstream.

## 10. Removed from the main surface (all still reachable)
| Item | Where it went |
|---|---|
| Full Windows paths | Details ▸, Advanced, log |
| Byte counts | Details ▸ |
| Header bytes | Details ▸ (Unrecognized file only) |
| Ctrl+N hints in the sidebar | Tooltips, Settings › Keyboard |
| Refresh button | Auto refresh, ⋯ menu, F5 |
| New / Delete buttons in the sidebar | Switcher footer, ⋯ menu |
| Always-open log dock | Status bar + Show log |
| Repeated result path | Status bar, once |
| Inline disabled rows with long reasons | Collapsed "Not available on … (N)" |
| Tools-check step in first run | Settings |
| 4 tool destinations | 1 Tools page with 5 groups |
| transfer.list and chunk .1..N rows | Folded into their parent row |
| Type badges (boxed extensions) | Plain friendly type text |

## Open risks (defaults chosen)
1. **Instant run without a dialog** (section 4, last bullet) could surprise users. Default: on, but only for ops that need no choice, write new files and need under 1 GB. If testing shows confusion, always open the dialog.
2. **Superseding shape.md's "always visible inline" disabled rows.** The count line keeps them discoverable. The owner of shape.md should note the change.
3. **Desktop power users lose one-click tool tabs.** Mitigations: Ctrl+2 goes to Tools, and its group headings act as jump links. A command palette stays a proposal.
