# Shape: RomTools GUI

Inputs: `design/brief.md` and `docs/PARITY.md`. This file covers what the app does and where things live. It does not cover look and feel (no colors, fonts or pixel layouts).

## Assumptions added (brief.md must be synced)
- A1. Artifacts go to these places:
  - Firmware and container unpacks (payload, super, dat.br, sparse to raw, zstd, chunks to raw) write images to `input/`. They become the next operation's input.
  - Filesystem unpack writes a folder to `<project>/<partition>/` plus its `config/` files.
  - Every build or repack writes to `output/`.
  - Boot unpack writes to `<project>/boot/<image-name>/`.
- A2. One running operation per project. In v1 only one operation runs app-wide, because the work is disk-bound anyway. A queue is a **proposal**.
- A3. Operations do not change their inputs. A conversion writes a new file and never overwrites in place.
- A4. Users edit extracted folders outside the app (file manager, editor, adb push). The app provides "Open folder" (desktop) and "Show path / Share path" (Android).
- A5. Detection reads the file header, not the extension. Name patterns are used only where no header exists: `*.new.dat.br` + `*.transfer.list`, and `*_sparsechunk.N`.

## Product truth
- **User:** ROM porters at a desk on Windows or Linux, sometimes on a rooted phone. They are experts and run long sessions.
- **Job:** turn firmware into editable folders and back.
- **Success:** a correct image lands in `output/` and the user never has to wonder where it went.
- **Surface mode:** Operate.
- **Every session follows the same loop:** project, file, operation, wait, result.

## Glossary (one name per concept)
| Term | Meaning | Never call it |
|---|---|---|
| Workspace | Root folder that holds all projects | workdir, root |
| Project | One firmware port: `input/`, `output/`, partition folders, `config/` | job, session |
| Image | Any single file the app reads (payload.bin, super.img, system.img…) | ROM, file blob |
| Container | Wrapper around an image: sparse, dat.br, sparsechunk, zstd | format |
| Filesystem | ext4, erofs, f2fs | fstype (UI), format |
| Partition folder | Extracted tree `<project>/<partition>/` | dump, extracted dir |
| Metadata | `config/<part>_fs_config`, `_file_contexts`, `_symlinks` | contexts (alone) |
| Operation | One run of one tool (unpack, repack, convert…) | job, task |
| Log | Text output of an operation, kept per operation | console |
| Requirement | Why something is unavailable ("Needs mkfs.erofs", "Linux + root") | tier (UI) |

## Information architecture

**Desktop: left sidebar, 6 destinations plus a utility entry.**
- The **Project switcher** sits at the top of the sidebar. It is a dropdown with New / Open / Delete. Projects is not a destination, because every other screen is already scoped to one project.

| # | Destination | Contains (upstream menu #) | Why grouped |
|---|---|---|---|
| 1 | **Workspace** | Project browser: Input, Partition folders, Output, plus the detail pane | Home. Most operations start from a file here |
| 2 | **Firmware** | Payload unpack all/one, compile payload/OTA (9) · Super unpack (source: raw/sparse/sparsechunk/zstd/dat.br) and repack (1) · Incremental dynamic unpack/repack (2): the multi-partition set plus its op list, unlike Containers' single-image Raw→dat.br (verify against upstream `inc_dynamic_*`) | Whole-device images, many partitions per image |
| 3 | **Partitions** | Unpack/repack ext4/erofs/f2fs (4) · Convert filesystem, the 6 pairs in PARITY row 5 (5) · Rebuild ext4 (6) · Mount/umount/+resize (7) | Work on one partition's filesystem |
| 4 | **Containers** | dat.br↔raw, raw↔sparse (3) · Sparsechunk (8) · Zstd (12) | Byte-level re-wrapping with no filesystem awareness |
| 5 | **Boot** | Boot / vendor_boot / init_boot unpack and repack (0) | Different artifact (kernel, ramdisk), different users |
| 6 | **Metadata & Scripts** | Merge fs_config & file_contexts: OPLUS / product+system_ext (11) · Auto-generate metadata · Custom scripts (10) | Operate on `config/` or the project as a whole, not on one image |
| — | Settings (pinned at the bottom of the sidebar) | Workspace location, external tools status, Feature availability, About | Utility |
| — | Operation dock (bottom, collapsible) | Current operation, progress, Log | Always visible while an operation runs |

**Android phone (compact width): bottom navigation bar with 5 items.**
- **Bar items:** Workspace · Firmware · Partitions · Containers · More. The order follows the brief's job ranking (#1 to #3, with Workspace as home).
- **More** is a list page containing Boot, Metadata & Scripts, Operations history, and Settings. Boot goes in More because it is job #4 and has the narrowest audience.
- The **project switcher** is the top app bar title (tap it to open a project sheet).
- **Running operation:** a running-operation strip sits above the bottom bar on every tab. Tapping it opens the Operation sheet, which has the progress and Log tabs.
- **Medium and expanded widths (tablets, foldables):**
  - Switch to a navigation rail that holds all 6 destinations.
  - Workspace becomes list-detail.

**Desktop keyboard:**
- **Ctrl+1…6** jump to destinations.
- **Ctrl+O** imports a file.
- **Ctrl+L** toggles the Log dock.
- **Esc** closes a sheet. It never cancels an operation.
- A command palette (**Ctrl+K**) is a **proposal**.

## Core interaction: file-first and tool-first, one Operation sheet

Both entry paths open the **same Operation sheet** for a given operation, so no form exists twice.

- **File-first (default):** select an item in Workspace. The app detects its type and the detail pane (desktop) or action sheet (Android) lists only valid operations. Each operation is one row with a one-line description and a Run button. Choosing one opens the Operation sheet with the input pre-filled.
- **Tool-first:** a tool page lists that group's operations as rows. Choosing one opens the Operation sheet with an input picker scoped to the current project.
- **Tool-first is required** for operations with several inputs or no single input:
  - Super repack
  - Payload compile
  - Merge metadata
  - Sparsechunk chunks→raw
  - Incremental dynamic

| Detected (header) | Offered operations |
|---|---|
| OTA zip containing payload.bin | Payload: unpack all, unpack selected (reads the zip directly, no extract) |
| payload.bin (`CrAU`) | Same as above. Incremental (delta) payload is disabled: "Incremental OTA needs source images, not supported" |
| super (LP metadata) raw/sparse | Super unpack |
| Android sparse | Sparse→raw; if inner is super, then Super unpack |
| ext4 / erofs / f2fs | Unpack to folder · Convert filesystem · Rebuild ext4 (ext4 only) · Raw→sparse · Raw→dat.br · Raw→sparsechunk · Zstd compress · Mount (Linux) |
| `*.new.dat.br` + transfer.list | dat.br→raw · Incremental unpack · Super unpack (via dat.br) |
| `*_sparsechunk.N` set | Chunks→raw (the whole set is the input) · Super unpack (via sparsechunk) |
| zstd (`28 B5 2F FD`) | Zstd decompress · Super unpack (via zstd) |

"Super unpack (via <container>)" is one composed operation: unwrap, then unpack. It is offered only when the inner image is super; otherwise it is hidden. The same choice exists tool-first as a source picker in Firmware › Super › Unpack (raw / sparse / sparsechunk / zstd / dat.br).
| `ANDROID!` / `VNDRBOOT` | Boot unpack |
| Partition folder (has `config/`) | Repack (filesystem picker) · Auto-generate metadata · Open folder |
| Boot folder | Boot repack |
| Anything else | **Unknown type** state: shows the header bytes plus "Choose operation manually…", which opens tool pages |

**Operation sheet regions, top to bottom:**
1. Title (operation)
2. Input(s)
3. Options (operation-specific)
4. Destination path (read-only and shown, with an "Open" link)
5. Pre-flight results
6. Run (primary) / Close

## Long operations
- **Pre-flight, before Run is enabled:**
  - Free-space check: needed vs available, as a blocking error.
  - Output exists: confirm Overwrite or Keep both.
  - Requirements met.
  - No other operation running. If one is: "Waiting for <op> in <project>", and Run is disabled.
- **Running state:**
  - Stage label ("Extracting system (3/12)").
  - Determinate bar with bytes done / total, throughput and ETA.
  - Indeterminate only while the total is unknown.
  - Elapsed time.
  - Desktop: the dock also shows a compact version in the sidebar footer.
- **Cancel:** opens a confirm dialog that says what happens. "Stop unpacking? Images already written stay in input/. The partial system.img will be deleted. Input files are not touched." Options: Stop / Keep running.
- **Log:**
  - Desktop: bottom dock, resizable, with its size remembered.
  - Android: a Log tab in the Operation sheet.
  - Autoscroll pauses while the user scrolls up.
  - Actions: Copy all and Open log file. The log is saved to `<project>/logs/<timestamp>_<op>.log`.
- **Android background:**
  - A foreground-service notification shows stage, progress and a Cancel action. That Cancel opens the app to the confirm dialog.
  - System back or leaving the app does **not** stop the operation.
  - On finish, a notification shows Done/Failed. Tapping it opens the Result card.
- **Result card:**
  - **Done:** output path(s), size, duration, and the actions Open folder / Show in Workspace / View log. A "Suggested next operation" is a **proposal**.
  - **Failed:** a one-line cause, the last 20 log lines, Retry, and View full log.
  - **Cancelled:** what was kept and what was deleted.

## Disabled-feature pattern
- Every operation row is always visible. An unavailable row is greyed out: it cannot be run but can still be focused, and screen readers read its reason.
- The reason is one line under the row, in the form **"Needs <what> · Works on <where>"**:
  - Tier B on Windows/Android: "Needs mkfs.erofs · Works in the Linux build".
  - Tier B on Linux with the tool missing: "mkfs.erofs not found · Settings › Tools".
  - Tier C: "Needs Linux with root (loop devices) · Linux build only".
- **The rule for partial availability:**
  - If the operation's main output needs a missing requirement, the whole operation is disabled, and its reason names the missing step.
    - Convert filesystem: "Build step needs mkfs.f2fs · Works in the Linux build".
    - Payload compile: "Needs delta_generator · Works in the Linux build".
  - If only an optional extra needs it, the operation stays enabled and only that control is disabled, with its reason.
    - Boot repack runs, but the AVB re-sign checkbox is disabled.
- **Settings › Feature availability:** a table of every operation with its status on this build. It is the single page reasons can link to.

## First run
1. **Welcome:** one sentence about what the app does, then Continue.
2. **Workspace location:**
   - Desktop: a folder picker that defaults to `Documents/RomTools`. It warns if the drive has less than 20 GB free, or if the folder is on FAT32 (4 GB file limit).
   - All platforms: if `core` detects that the volume is case-insensitive, a one-line warning appears: "This folder ignores letter case. Unpacked partitions with case-only name clashes get renamed copies." It does not block setup.
   - Android: two options are shown side by side. **This is still an open decision.** The default is set below.
     - **Shared storage** `/storage/emulated/0/RomTools`:
       - Needs All-files access (the system settings page). Other apps (file managers, editors, Termux) can open the partition folders, so in-place editing works.
       - Files are used where they are, with no copy.
     - **App storage** `Android/data/<pkg>/files`:
       - No special permission.
       - Other apps **cannot** reach it on Android 11 and later, so the edit step is impossible except by Export/Import.
       - Every import through the system picker is a copy (so a 6 GB OTA needs 6 GB extra plus the unpack space).
     - **Default:** Shared storage is recommended, because the edit step requires it. App storage is the fallback.
     - **Branch:** if the permission is denied, fall back to App storage. A banner then explains the trade-off and offers "Grant access".
3. **Tools check (Linux only):** lists detected external tools with found/missing status. Missing tools do not block setup.
4. **Create first project:** name field (validated: no `/ \ : * ? " < > |`, unique, not empty), then Create. It lands in an empty Workspace.
5. **Returning user:** opens the last project directly. If the workspace folder is missing, the app shows a "Workspace not found" screen with Locate… / Create new.

## Primary flows

**F1. Unpack payload OTA → partitions (desktop or Android)**
1. In Workspace (empty project), choose Import. Desktop: drag-drop or Add files, with Copy or Move. Android: system picker; if the file is already in the workspace, it is used in place.
2. Select `ota.zip`. It is detected as OTA with payload.bin, and the detail pane shows the partition count, total size and the full/incremental flag.
   - **Branch:** incremental payload. The operation is disabled with its reason.
   - **Branch:** corrupt zip or no payload. Shown as Unknown type with the reason.
3. Choose **Unpack all** or **Unpack selected**. With Unpack selected, the user picks partitions from a checklist showing name and size, with Select all / none. **The user decides here and needs to see each partition's size against free space.**
4. Pre-flight runs (space, overwrite), then Run, then progress per partition ("vendor 4/17").
5. Done: images appear in `input/`. The Result card offers Show in Workspace.
   - **Branch:** cancelled. Finished images stay and the partial image is removed.
   - **Branch:** a hash mismatch fails the operation and names the partition.

**F2. Unpack ext4 → edit → repack**
1. Select `system.img` in Workspace. Detection gives ext4, or sparse with ext4 inside, which offers "Convert to raw first" as a one-tap step.
2. **Unpack to folder.** The output is `system/` plus `config/system_*`.
   - **Branch (case-insensitive workspace volume: NTFS, Android storage, FAT/exFAT):** names that differ only by case collide. The operation finishes, and the Result card warns "N case-collisions. Renamed copies listed in log". Repack will then not match the original exactly.
   - **Branch:** device nodes and symlinks are recorded only in `config/`.
3. **Edit outside the app:** Open folder (desktop) or Show path (Android). The app does nothing until the user returns.
4. Select the `system/` folder and choose **Repack**. The Filesystem picker (ext4/erofs/f2fs) defaults to the original filesystem.
   - **Branch (Windows/Android today):** Repack is disabled with "Needs make_ext4fs/e2fsdroid · Works in the Linux build".
5. **Metadata pre-check:** "N files have no fs_config/file_contexts entry". The user can Auto-generate (the upstream patch step) or continue anyway.
6. **ext4 size mode.** This is a segmented choice, and each mode shows its computed number:
   - **Same as original:** the original image size. It errors if the folder is now larger.
   - **Fit contents:** the folder size plus filesystem overhead, as computed by `core::ext4`.
   - **Contents + free space:** the user enters extra MB, and the resulting total is shown.
   - **Manual:** the user enters a size. It is validated against the minimum (folder size plus overhead), with an inline error if too small.
7. Run, then progress, then `output/system.img`. The Result card offers optional follow-ups: Raw→sparse and Raw→dat.br.

**F3. Boot unpack / repack**
1. Select `boot.img` / `init_boot.img` / `vendor_boot.img`. The detail pane shows the header version, page size, cmdline and OS version.
2. **Unpack.** The output is `boot/boot/` containing the kernel, ramdisk (extracted to a folder plus its cpio metadata), dtb and a header info file.
3. The user edits the ramdisk or kernel outside the app.
4. Select the boot folder and choose **Repack**. The options are prefilled header fields (editable cmdline) and an AVB re-sign checkbox. The checkbox is disabled with its reason where it is unavailable.
5. The output is `output/boot.img`. The Result card shows the old vs new size, and warns if the new image is larger than the original partition size.

**F4. Super repack (tool-first)**
1. Go to Firmware › Super › **Repack**.
2. **Partitions:** a checklist of the images in `input/` and `output/`, with output preferred when both exist. Each row shows name and size.
3. **Device super size** is prefilled from the original super's metadata if one was unpacked; otherwise the user enters it.
4. **Slot layout:** a segmented choice of A-only / A/B / Virtual A/B. The metadata slot count follows from it.
5. **Group name** is prefilled from the original metadata. Group size defaults to super size minus metadata reserve.
6. **Output:** raw or sparse.
7. **Validation:** a live total of selected sizes against the group size against the super size, shown as a bar with numbers. Run stays disabled while the total exceeds the size, and the reason names the overflow in MB.
8. Run, then progress, then `output/super.img`.

## Screen inventory
| Screen / sheet / dialog | Purpose | Entry | Key components | States |
|---|---|---|---|---|
| Welcome | Orient on first run | First launch | Sentence, Continue | — |
| Workspace location | Pick the root folder | First run, Settings | Picker (desktop); two-option choice and permission request (Android) | permission denied, low space, FAT32 |
| Tools check | Show external tools on Linux | First run, Settings | Tool list with found/missing | all found, some missing |
| New project dialog | Create a project | Switcher, first run | Name field | invalid name, duplicate |
| Project switcher | Switch or open projects | Sidebar top / app-bar title | Project list with size and last opened; New; Delete | no projects |
| Delete project dialog | Remove a project from disk | Switcher | Size to be freed, type-name confirm | deleting, error (file in use) |
| Workspace | Browse the project and start operations file-first | Nav 1 | Three sections (Input, Partition folders, Output), Import, detail pane / action sheet | empty project, loading, item selected, unknown type, running (Run disabled) |
| Import | Bring files in | Workspace | Drag-drop/Add (desktop), system picker (Android), Copy/Move | copying with progress, no space, cancelled |
| Detail pane / Action sheet | Show type info and valid operations | Select an item | Detected type, size, header facts, operation rows | detecting, unknown, all disabled |
| Tool pages: Firmware, Partitions, Containers, Boot, Metadata & Scripts | Tool-first access | Nav 2–6 / More | Grouped operation rows with descriptions and requirements | normal, row disabled with reason |
| Operation sheet (one per operation) | Configure, pre-flight, run | File-first or tool-first | Inputs, options, destination, pre-flight list, Run | invalid input, pre-flight fail, ready, running, done, failed, cancelled |
| Partition picker (part of sheet) | Choose partitions for payload/super | F1, F4 | Checklist with sizes and a running total against free space | none selected, over limit |
| Ext4 size mode (part of sheet) | Choose repack size | F2 | Segmented 4 modes, each with its computed number | too small, folder larger than original |
| Metadata pre-check (part of sheet) | Find files missing from config | Repack | Count, Auto-generate, details list | clean, missing N |
| Overwrite dialog | Output already exists | Pre-flight | Overwrite / Keep both / Cancel | — |
| Operation dock (desktop) / strip and sheet (Android) | Watch the running operation | Automatic on Run | Stage, bar, bytes, ETA, Cancel, Log | running, indeterminate, finishing |
| Cancel dialog | Stop safely | Cancel button / notification | What is kept vs deleted | — |
| Result card | Find the output | Finish | Paths, size, duration, Open/Show/Log | done, done with warnings, failed, cancelled |
| Operations history | Past operations and logs | More (Android), dock tab (desktop) | List: op, project, status, time; open log | empty |
| Android notification | Progress while backgrounded | Run | Stage, %, Cancel | running, done, failed |
| Settings | Configuration | Sidebar footer / More | Workspace location, Tools, Feature availability, About | — |
| Feature availability | One place to see what this build can do | Settings, links from requirement lines | Table: operation, status, requirement | — |
| Workspace not found | Recover a moved folder | Launch | Locate / Create new | — |

## Content needs
- **Descriptions:** one-line descriptions for about 30 operations (writer, from upstream menu text).
- **Requirements:** requirement strings for each Tier B/C item (from PARITY).
- **Errors:** cause strings for core errors, mapped from `core` error enums. Each needs cause plus next step.
- **Android storage:** permission rationale copy.
- **Pre-flight and cancel:** pre-flight and cancel consequence strings for each operation.
- **Out of scope:** no imagery or marketing copy.

## Risks and open questions (default chosen so building can continue)
1. **Android storage.** Default: Shared storage + All-files access, with App storage as the fallback. This is fine for builds sideloaded from GitHub, but the Play Store would reject this permission. Owner: product.
2. **Artifact locations (A1)** may differ from upstream's paths. Default: A1. Verify against `tool/functions`.
3. **PARITY wording conflict.** PARITY says Tier C is "Hidden on Windows and Android", but this shape shows Tier C visible and disabled. **PARITY.md should be reworded** by its owner.
4. **Windows/Android repack.** Most of flow F2 is disabled until the Tier B tools are ported. The Partitions page will look mostly disabled on those platforms, and the copy must make "Linux build" obvious.
5. **Concurrency.** Default: one operation app-wide (A2). The queue is a proposal.
6. **Case collisions on case-insensitive volumes** (NTFS, Android storage, FAT/exFAT) change repack output. Default: warn and log. Blocking it is an alternative. `core` needs a volume case-sensitivity probe.
7. **Incremental vs plain dat.br.** The difference described in IA row 2 is inferred. Verify against upstream before building separate forms.
