//! One table of every upstream operation (PARITY.md), worded per design/copy.md. It feeds the Files detail
//! panel, the Tools page and Settings › What works here, and turns a filled dialog into a job for the worker.
use crate::detect::{chunk_base, human, sniff, Kind};
use romtools_core::progress::Progress;
use romtools_core::project::{validate_name, DynamicPartitions, Project};
use romtools_core::{bootimg, erofs, ext4, lp, payload, sdat, sparse, sparsechunk, zstd_tools};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq)]
pub enum Req {
    None,
    /// Tier B: needs a Linux program no build bundles yet.
    Tool(&'static str),
    /// Tier C: Linux only. (short reason off Linux, long reason for Settings)
    Linux(&'static str, &'static str),
    /// Upstream feature the Rust core does not implement yet.
    NotInCore,
}

pub struct OpDef {
    pub id: &'static str,
    /// Tools group: 1 Firmware packages, 2 Partition images, 3 Boot images, 4 Convert and compress,
    /// 5 Project config and scripts, 0 = option inside another dialog (Settings only).
    pub group: i32,
    pub button: &'static str,
    pub desc: &'static str,
    /// Dialog title; `{name}` = input stem.
    pub dialog: &'static str,
    pub verb: &'static str,
    pub req: Req,
}

const fn op(id: &'static str, group: i32, button: &'static str, desc: &'static str, dialog: &'static str, verb: &'static str, req: Req) -> OpDef {
    OpDef { id, group, button, desc, dialog, verb, req }
}

const ROOT: Req = Req::Linux("Linux only, needs root", "Needs Linux with root (loop devices).");

pub const OPS: &[OpDef] = &[
    op("payload_all", 1, "Unpack all partitions", "Extract every partition from payload.bin or an OTA zip into Input", "Unpack all partitions", "Unpacking", Req::None),
    op("payload_sel", 1, "Pick partitions", "Choose which partitions to extract from payload.bin or an OTA zip", "Pick partitions to unpack", "Unpacking", Req::None),
    op("super_unpack", 1, "Extract partitions", "Split super into partition images in Input", "Extract partitions from super", "Extracting", Req::None),
    op("super_repack", 1, "Build super", "Build super.img in Output from your partition images", "Build super image", "Building", Req::None),
    op("payload_compile", 1, "Build payload.bin", "Build a full payload.bin from the images in Output", "Build payload.bin", "Building", Req::Tool("delta_generator")),
    op("payload_compile_ota", 1, "Build OTA zip", "Build a flashable OTA zip from the images in Output", "Build flashable OTA zip", "Building", Req::Tool("delta_generator")),
    op("inc_unpack", 1, "Convert all dat.br", "Turn every .new.dat.br set in Input into partition images", "Convert dat.br files", "Converting", Req::None),
    op("inc_repack", 1, "Make dat.br files", "Turn selected images into .new.dat.br files for a flashable zip", "Make dat.br files", "Converting", Req::None),
    op("unpack_fs", 2, "Unpack to folder", "Extract the files from this partition into a folder you can edit", "Unpack {name}", "Unpacking", Req::None),
    op("unpack_f2fs", 2, "Unpack to folder", "Extract the files from this F2FS partition into a folder", "Unpack {name}", "Unpacking", Req::Tool("extract.f2fs")),
    op("repack_fs", 2, "Repack partition", "Build a flashable image from this folder", "Repack {name}", "Building", Req::Tool("make_ext4fs and e2fsdroid, mkfs.erofs or mkfs.f2fs")),
    op("convert_fs", 2, "Convert filesystem", "Change this image to ext4, EROFS or F2FS. Files inside stay the same.", "Convert {name}", "Converting", Req::Tool("mkfs.erofs, make_ext4fs and e2fsdroid, or mkfs.f2fs")),
    op("rebuild_ext4", 2, "Rebuild ext4", "Rebuild this image from its own files. Removes AVB and dm-verity.", "Rebuild {name}", "Building", Req::Tool("make_ext4fs and e2fsdroid")),
    op("mount", 2, "Mount image", "Open this image read-write so you can edit it in place", "Mount {name}", "Mounting", ROOT),
    op("umount", 2, "Unmount image", "Unmount and optionally shrink or grow the image", "Unmount {name}", "Unmounting", ROOT),
    op("boot_unpack", 3, "Unpack boot image", "Extract the kernel, ramdisk and dtb into a folder you can edit", "Unpack {name}", "Unpacking", Req::None),
    op("boot_repack", 3, "Repack boot image", "Build a flashable boot image from this folder", "Repack {name}", "Building", Req::None),
    op("boot_avb", 0, "Re-sign image", "Re-sign the repacked image so verified boot accepts it", "", "", Req::Tool("avbtool")),
    op("datbr_raw", 4, "Make normal image", "Turn a .new.dat.br file and its transfer list into an image in Input", "Convert to image", "Converting", Req::None),
    op("raw_datbr", 4, "Make dat.br", "Turn an image into a .new.dat.br file for a flashable zip", "Make dat.br", "Converting", Req::None),
    op("sparse_raw", 4, "Expand sparse image", "Expand this sparse image so you can unpack or edit it", "Expand sparse image", "Converting", Req::None),
    op("raw_sparse", 4, "Make sparse copy", "Save a sparse copy for fastboot flashing in Output", "Make sparse copy", "Converting", Req::None),
    op("chunk_decomp", 4, "Join chunks", "Join a full set of sparsechunk files into one image in Input", "Join chunks", "Joining", Req::None),
    op("chunk_comp", 4, "Split into chunks", "Split this image into sparsechunk files for fastboot", "Split into chunks", "Splitting", Req::None),
    op("zstd_comp", 4, "Compress with zstd", "Save a smaller .zst copy of this file in Output", "Compress with zstd", "Compressing", Req::None),
    op("zstd_decomp", 4, "Decompress file", "Unpack this .zst file into Input", "Decompress file", "Decompressing", Req::None),
    // group -1: not listed in Tools (the Files "Add firmware files" button)
    op("add_files", -1, "Add firmware files", "Copy firmware files into Input", "Add firmware files", "Copying", Req::None),
    op("merge_oplus", 5, "Merge OPLUS metadata", "Merge my_* partition fs_config and file_contexts into the main ones", "Merge OPLUS metadata", "Merging", Req::NotInCore),
    op("merge_nondyn", 5, "Merge into system", "Merge product and system_ext fs_config and file_contexts into system", "Merge into system", "Merging", Req::NotInCore),
    op("autogen_meta", 5, "Add file metadata", "Add fs_config and file_contexts lines for files you added", "Add metadata for new files", "Adding", Req::NotInCore),
    op("custom_scripts", 5, "Run your script", "Run one of your bash scripts on this project", "Run a script", "Running", Req::Linux("Linux only, scripts run in bash", "Needs Linux with bash.")),
];

pub const GROUPS: [(&str, &str); 5] = [
    ("Firmware packages", "Payload, OTA zips, super and dat.br sets"),
    ("Partition images", "Unpack to a folder, edit, repack"),
    ("Boot images", "boot, vendor_boot, init_boot and recovery"),
    ("Convert and compress", "Change how an image is stored. Files inside stay the same."),
    ("Project config and scripts", "fs_config, file_contexts and your own scripts"),
];

pub fn find(id: &str) -> Option<&'static OpDef> {
    OPS.iter().find(|o| o.id == id)
}

fn on_linux() -> bool {
    cfg!(target_os = "linux") && !cfg!(target_os = "android")
}

/// "Windows" / "Android" / "this build" (copy.md §7).
pub fn platform_word() -> &'static str {
    if cfg!(target_os = "android") {
        "Android"
    } else if cfg!(windows) {
        "Windows"
    } else {
        "this build"
    }
}

/// Name in lists outside the detail panel, where two "Unpack to folder" rows would look the same.
pub fn list_title(o: &OpDef) -> &'static str {
    if o.id == "unpack_f2fs" { "Unpack F2FS partition" } else { o.button }
}

/// Short reason shown everywhere (copy.md §7). Empty = available.
pub fn reason(o: &OpDef) -> String {
    match o.req {
        Req::None => String::new(),
        Req::Tool(_) => "Needs a Linux tool that this version doesn't include yet".into(),
        // shortcut: on Linux these are not wired either (no root helper / script runner yet).
        Req::Linux(_, _) if on_linux() => "Coming in a later update".into(),
        Req::Linux(short, _) => short.into(),
        Req::NotInCore => "Coming in a later update".into(),
    }
}

/// Long reason for Settings › What works here; names the program.
pub fn long_reason(o: &OpDef) -> String {
    match o.req {
        Req::None => String::new(),
        Req::Tool(t) => format!("Needs {t}. Not bundled in any build yet."),
        Req::Linux(_, long) => long.into(),
        Req::NotInCore => "Not built yet.".into(),
    }
}

/// (primary, more actions) for a selected item, per copy.md §5. Unavailable ones are split out by the caller.
pub fn actions(kind: Kind, name: &str) -> (Option<&'static str>, Vec<&'static str>) {
    let sup = name.to_ascii_lowercase().contains("super");
    let if_super = |v: &mut Vec<&'static str>| {
        if sup {
            v.push("super_unpack")
        }
    };
    match kind {
        Kind::Zip | Kind::Payload => (Some("payload_all"), vec!["payload_sel", "zstd_comp"]),
        Kind::Super => (Some("super_unpack"), vec!["raw_sparse", "raw_datbr", "chunk_comp", "zstd_comp"]),
        Kind::SparseSuper => (Some("super_unpack"), vec!["sparse_raw", "zstd_comp"]),
        Kind::Sparse | Kind::SparseFs => (Some("sparse_raw"), vec!["zstd_comp"]),
        Kind::Ext4 => (Some("unpack_fs"), vec!["convert_fs", "rebuild_ext4", "raw_sparse", "raw_datbr", "chunk_comp", "mount", "zstd_comp"]),
        Kind::Erofs => (Some("unpack_fs"), vec!["convert_fs", "raw_sparse", "raw_datbr", "chunk_comp", "mount", "zstd_comp"]),
        Kind::F2fs => (Some("unpack_f2fs"), vec!["convert_fs", "raw_sparse", "raw_datbr", "chunk_comp", "mount", "zstd_comp"]),
        Kind::DatBr => {
            let mut v = vec!["inc_unpack"];
            if_super(&mut v);
            v.push("zstd_comp");
            (Some("datbr_raw"), v)
        }
        Kind::Chunk => {
            let mut v = vec![];
            if_super(&mut v);
            v.push("zstd_comp");
            (Some("chunk_decomp"), v)
        }
        Kind::Zstd => {
            let mut v = vec![];
            if_super(&mut v);
            (Some("zstd_decomp"), v)
        }
        Kind::Boot => (Some("boot_unpack"), vec!["zstd_comp"]),
        Kind::PartDir => (Some("repack_fs"), vec!["autogen_meta"]),
        Kind::BootDir => (Some("boot_repack"), vec![]),
        Kind::TransferList => (None, vec![]),
        Kind::Unknown => (None, vec!["zstd_comp"]),
    }
}

/// Kinds an operation accepts as its single input (Tools picker). None = no single input.
pub fn accepts(id: &str, kind: Kind, name: &str) -> Option<bool> {
    Some(match id {
        "super_repack" | "inc_unpack" | "inc_repack" | "payload_compile" | "payload_compile_ota" | "merge_oplus"
        | "merge_nondyn" | "custom_scripts" => return None,
        "zstd_comp" => !matches!(kind, Kind::Zstd | Kind::PartDir | Kind::BootDir | Kind::TransferList),
        "super_unpack" => matches!(kind, Kind::Super | Kind::SparseSuper | Kind::Sparse | Kind::DatBr | Kind::Chunk | Kind::Zstd),
        _ => {
            let (p, more) = actions(kind, name);
            p == Some(id) || more.contains(&id)
        }
    })
}

/// Ops whose dialog has no choice: the detail panel's primary button runs them at once (simplify.md §4).
pub fn instant(id: &str) -> bool {
    matches!(id, "payload_all" | "super_unpack" | "unpack_fs" | "boot_unpack" | "boot_repack" | "sparse_raw" | "datbr_raw" | "zstd_decomp" | "chunk_decomp")
}

/// Multi-image jobs can leave one half-written image when stopped (copy.md §8 cancel dialog).
pub fn multi_image(id: &str) -> bool {
    matches!(id, "payload_all" | "payload_sel" | "super_unpack" | "inc_unpack" | "inc_repack" | "chunk_comp" | "raw_datbr" | "unpack_fs" | "boot_unpack")
}

// ---------- jobs ----------

pub type Log = dyn Fn(&str, String) + Sync;
pub type Job = Box<dyn FnOnce(&mut dyn Progress, &Log) -> io::Result<String> + Send>;

pub struct Plan {
    pub job: Job,
    /// Partition names; empty = single file.
    pub parts: bool,
    /// done/total are bytes (false: files).
    pub bytes: bool,
    pub dest: PathBuf,
}

#[derive(Clone)]
pub struct Ctx {
    pub prj: Project,
    pub input: Option<PathBuf>,
    pub fields: Vec<String>,
    pub choice: usize,
    pub checks: Vec<(String, PathBuf, bool)>,
}

/// One dialog option: (label, default, hint, advanced).
pub struct FieldSpec {
    pub label: &'static str,
    pub value: String,
    pub hint: &'static str,
    pub advanced: bool,
}

pub struct SheetSpec {
    pub fields: Vec<FieldSpec>,
    pub choice_label: &'static str,
    pub choices: Vec<&'static str>,
    pub checks_label: &'static str,
    pub checks: Vec<(String, u64, PathBuf, bool)>,
    /// Disabled option with its reason (AVB re-sign in Boot repack).
    pub off_option: String,
    pub note: String,
}

fn f(label: &'static str, value: impl Into<String>, hint: &'static str, advanced: bool) -> FieldSpec {
    FieldSpec { label, value: value.into(), hint, advanced }
}

pub fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}
pub fn stem(p: &Path) -> String {
    let n = file_name(p);
    n.split('.').next().unwrap_or(&n).to_string()
}

fn images_in(dir: &Path, want: impl Fn(Kind) -> bool) -> Vec<(String, u64, PathBuf)> {
    let mut v: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && want(sniff(p)))
        .map(|p| (stem(&p), fs::metadata(&p).map(|m| m.len()).unwrap_or(0), p))
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

fn datbr_sets(dir: &Path) -> Vec<(String, u64, PathBuf)> {
    images_in(dir, |k| k == Kind::DatBr).into_iter().filter(|(n, _, _)| dir.join(format!("{n}.transfer.list")).is_file()).collect()
}

pub fn sheet(id: &str, prj: &Project, input: Option<&Path>) -> SheetSpec {
    let mut s = SheetSpec { fields: vec![], choice_label: "", choices: vec![], checks_label: "", checks: vec![], off_option: String::new(), note: String::new() };
    match id {
        "payload_sel" => {
            s.checks_label = "Partitions";
            match input.map(payload::open) {
                Some(Ok(p)) => s.checks = p.partitions().into_iter().map(|x| (x.name, x.size, PathBuf::new(), true)).collect(),
                Some(Err(_)) => s.note = "This zip has no payload.bin inside. Pick an OTA zip from a full ROM, or payload.bin itself.".into(),
                None => {}
            }
        }
        "super_repack" => {
            let d = DynamicPartitions::load(&prj.config().join("dynamic_partitions.conf")).unwrap_or_default();
            s.fields = vec![
                f("Super partition size, bytes", d.super_size.to_string(), "from your firmware's dynamic_partitions.conf", false),
                f("Group name", d.group_table.clone(), "qti_dynamic_partitions", true),
                f("Group size, bytes, 0 = no limit", d.group_table_size.to_string(), "", true),
                f("Metadata size, bytes", "65536", "65536", true),
            ];
            s.choice_label = "Slot type";
            s.choices = vec!["A-only", "A/B", "Virtual A/B"];
            let fs_kind = |k| matches!(k, Kind::Ext4 | Kind::Erofs | Kind::F2fs);
            // Output copies are used first when both hold the same partition
            let mut parts = images_in(&prj.output(), fs_kind);
            for x in images_in(&prj.input(), fs_kind) {
                if !parts.iter().any(|p| p.0 == x.0) {
                    parts.push(x);
                }
            }
            s.checks_label = "Partitions";
            s.checks = parts.into_iter().map(|(n, l, p)| (n, l, p, true)).collect();
        }
        "inc_unpack" => {
            s.checks_label = "dat.br files in Input";
            s.checks = datbr_sets(&prj.input()).into_iter().map(|(n, l, p)| (n, l, p, true)).collect();
        }
        "inc_repack" => {
            s.fields = vec![f("Compression level, 0 fastest to 11 smallest", "6", "6", true)];
            s.checks_label = "Images in Input";
            s.checks = images_in(&prj.input(), Kind::is_raw_image).into_iter().map(|(n, l, p)| (n, l, p, false)).collect();
        }
        "raw_datbr" => s.fields = vec![f("Compression level, 0 fastest to 11 smallest (empty = no Brotli)", "6", "6", true)],
        "chunk_comp" => {
            let pat = input.map(|p| format!("{}_sparsechunk", file_name(p))).unwrap_or_default();
            s.fields = vec![f("Chunk size, MiB", "512", "512", true), f("File name start", pat, "super.img_sparsechunk", true)];
        }
        "chunk_decomp" => {
            let out = input.and_then(|p| chunk_base(&file_name(p)).map(|b| b.trim_end_matches("_sparsechunk").to_string()));
            s.fields = vec![f("Save as", out.unwrap_or_default(), "super.img", true)];
        }
        "zstd_comp" => s.fields = vec![f("Compression level, 1 fastest to 22 smallest", "9", "9", true)],
        "boot_repack" => s.off_option = format!("Re-sign image · {}", reason(find("boot_avb").unwrap())),
        _ => {}
    }
    s
}

/// "Keep both": never overwrite an existing file; add _2, _3 before the extension.
fn keep_both(p: PathBuf) -> PathBuf {
    if !p.exists() {
        return p;
    }
    let name = file_name(&p);
    let (base, ext) = match name.split_once('.') {
        Some((b, e)) => (b.to_string(), format!(".{e}")),
        None => (name.clone(), String::new()),
    };
    (2..).map(|i| p.with_file_name(format!("{base}_{i}{ext}"))).find(|c| !c.exists()).unwrap()
}

/// Where the result goes. Single-file outputs never overwrite (keep both).
pub fn dest(id: &str, prj: &Project, input: Option<&Path>, fields: &[String]) -> PathBuf {
    let inp = input.map(Path::to_path_buf).unwrap_or_default();
    let fld = |i: usize| fields.get(i).map(|s| s.trim().to_string()).unwrap_or_default();
    match id {
        "payload_all" | "payload_sel" | "super_unpack" | "inc_unpack" => prj.input(),
        "super_repack" => keep_both(prj.output().join("super.img")),
        "inc_repack" | "raw_datbr" | "chunk_comp" => prj.output(),
        "unpack_fs" => prj.dir.join(stem(&inp)),
        "datbr_raw" => keep_both(prj.input().join(format!("{}.img", stem(&inp)))),
        "sparse_raw" => keep_both(prj.input().join(format!("{}.raw.img", stem(&inp)))),
        "raw_sparse" => keep_both(prj.output().join(file_name(&inp))),
        "chunk_decomp" => keep_both(prj.input().join(fld(0))),
        "zstd_comp" => keep_both(prj.output().join(format!("{}.zst", file_name(&inp)))),
        "zstd_decomp" => {
            let n = file_name(&inp);
            keep_both(prj.input().join(n.strip_suffix(".zst").map(str::to_string).unwrap_or(n + ".raw")))
        }
        "boot_unpack" => prj.dir.join("boot").join(stem(&inp)),
        "boot_repack" => keep_both(prj.output().join(format!("{}.img", file_name(&inp)))),
        "add_files" => prj.input(),
        _ => prj.output(),
    }
}

/// "Saves to: Output › name" (copy.md §6 footer).
pub fn dest_line(prj: &Project, d: &Path) -> String {
    let rel = d.strip_prefix(&prj.dir).unwrap_or(d);
    let mut parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    match parts.first().map(String::as_str) {
        Some("input") => parts[0] = "Input".into(),
        Some("output") => parts[0] = "Output".into(),
        _ => parts.insert(0, "project folder".into()),
    }
    format!("Saves to: {}", parts.join(" › "))
}

fn num<T>(s: &str, lo: T, hi: T) -> Result<T, String>
where
    T: std::str::FromStr + PartialOrd + std::fmt::Display + Copy,
{
    let v: T = s.trim().parse().map_err(|_| "Enter a number.".to_string())?;
    if v < lo || v > hi {
        return Err(format!("Enter a number from {lo} to {hi}."));
    }
    Ok(v)
}

/// Remove a half-written single output when the user stops the job.
fn single(dst: PathBuf, r: io::Result<()>) -> io::Result<()> {
    if matches!(&r, Err(e) if e.kind() == io::ErrorKind::Interrupted) {
        let _ = fs::remove_file(&dst);
    }
    r
}

pub fn chunk_set(first: &Path) -> io::Result<Vec<PathBuf>> {
    let dir = first.parent().unwrap_or(Path::new("."));
    let base = chunk_base(&file_name(first)).unwrap_or_default().to_string();
    let mut v: Vec<(u32, PathBuf)> = fs::read_dir(dir)?
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let (b, i) = n.rsplit_once('.')?;
            (b == base).then(|| i.parse().ok().map(|i| (i, e.path()))).flatten()
        })
        .collect();
    v.sort();
    if let Some(missing) = v.iter().enumerate().find(|(i, x)| x.0 != *i as u32).map(|(i, _)| i) {
        return Err(io::Error::new(io::ErrorKind::NotFound, format!("Chunk {missing} is missing from this set.")));
    }
    Ok(v.into_iter().map(|x| x.1).collect())
}

pub fn transfer_list_for(dat: &Path) -> PathBuf {
    let n = file_name(dat);
    let base = n.strip_suffix(".new.dat.br").or_else(|| n.strip_suffix(".new.dat")).unwrap_or(&n);
    dat.with_file_name(format!("{base}.transfer.list"))
}

fn size_of(p: &Path) -> String {
    human(fs::metadata(p).map(|m| m.len()).unwrap_or(0))
}

fn missing_list(dat: &Path) -> io::Error {
    let n = stem(dat);
    io::Error::new(io::ErrorKind::NotFound, format!("{n}.transfer.list is missing. Copy it into Input next to {n}.new.dat.br."))
}

pub fn plan(id: &str, c: Ctx) -> Result<Plan, String> {
    let o = find(id).ok_or("Unknown tool")?;
    if o.req != Req::None {
        return Err(reason(o));
    }
    let input = c.input.clone();
    let need_input = || input.clone().ok_or_else(|| "Select a file first.".to_string());
    let dst = dest(id, &c.prj, input.as_deref(), &c.fields);
    let field = |i: usize| c.fields.get(i).cloned().unwrap_or_default();
    let checked: Vec<(String, PathBuf)> = c.checks.iter().filter(|x| x.2).map(|x| (x.0.clone(), x.1.clone())).collect();
    let prj = c.prj.clone();
    let (mut parts, mut bytes) = (false, true);
    let d = dst.clone();

    let job: Job = match id {
        "payload_all" | "payload_sel" => {
            let src = need_input()?;
            let p = payload::open(&src).map_err(|_| "This zip has no payload.bin inside.".to_string())?;
            let only: Option<Vec<String>> = (id == "payload_sel").then(|| checked.iter().map(|x| x.0.clone()).collect());
            if only.as_ref().is_some_and(Vec::is_empty) {
                return Err("Tick at least one partition.".into());
            }
            parts = true;
            let threads = std::thread::available_parallelism().map_or(2, |n| n.get());
            Box::new(move |pr, log| {
                log("INFO", format!("{} · {threads} threads · hash check on", file_name(&src)));
                let out = p.extract(&d, only.as_deref(), threads, true, pr)?;
                Ok(format!("Unpacked {} partitions to Input.", out.len()))
            })
        }
        "super_unpack" => {
            let src = need_input()?;
            let kind = sniff(&src);
            parts = kind == Kind::Super;
            Box::new(move |pr, log| {
                let tmp = d.join(".romtools_super_tmp.img");
                let raw = match kind {
                    Kind::Super => src.clone(),
                    Kind::Sparse | Kind::SparseSuper => {
                        log("INFO", "Expanding sparse image first".into());
                        single(tmp.clone(), sparse::sparse_to_raw(&src, &tmp, pr))?;
                        tmp.clone()
                    }
                    Kind::Zstd => {
                        log("INFO", "Decompressing first".into());
                        single(tmp.clone(), zstd_tools::decompress(&src, &tmp, pr))?;
                        tmp.clone()
                    }
                    Kind::DatBr => {
                        let tl = transfer_list_for(&src);
                        if !tl.is_file() {
                            return Err(missing_list(&src));
                        }
                        log("INFO", "Converting dat.br first".into());
                        single(tmp.clone(), sdat::sdat_to_raw(&tl, &src, &tmp, pr))?;
                        tmp.clone()
                    }
                    Kind::Chunk => {
                        let set = chunk_set(&src)?;
                        log("INFO", format!("Joining {} chunks first", set.len()));
                        single(tmp.clone(), sparsechunk::chunks_to_raw(&set, &tmp, pr))?;
                        tmp.clone()
                    }
                    _ => return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{} doesn't contain a super image.", file_name(&src)))),
                };
                let r = lp::unpack(&raw, &d, None, pr);
                if raw == tmp {
                    let _ = fs::remove_file(&tmp);
                }
                let out = r?;
                for p in &out {
                    log("INFO", format!("input/{}", file_name(p)));
                }
                Ok(format!("Unpacked {} partitions from super to Input.", out.len()))
            })
        }
        "super_repack" => {
            let super_size: u64 = num(&field(0), 1u64 << 20, u64::MAX)?;
            let group_name = field(1).trim().to_string();
            if group_name.is_empty() || !group_name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                return Err("Use only letters, numbers and _ in the group name.".into());
            }
            let group_size: u64 = num(&field(2), 0, super_size)?;
            let metadata_size: u32 = num(&field(3), 4096, 1 << 20)?;
            if checked.is_empty() {
                return Err("Tick at least one partition.".into());
            }
            let total: u64 = checked.iter().map(|x| fs::metadata(&x.1).map(|m| m.len()).unwrap_or(0)).sum();
            let limit = if group_size > 0 { group_size } else { super_size };
            if total > limit {
                return Err(format!("The selected partitions are {} larger than super.", human(total - limit)));
            }
            parts = true;
            let spec = lp::RepackSpec {
                super_size,
                metadata_size,
                metadata_slots: if c.choice == 0 { 2 } else { 3 },
                group_name,
                group_size,
                active_slot: (c.choice > 0).then_some('a'),
                virtual_ab: c.choice == 2,
                readonly: true,
                partitions: checked.clone(),
            };
            Box::new(move |pr, log| {
                log("INFO", format!("{} partitions", spec.partitions.len()));
                fs::create_dir_all(d.parent().unwrap_or(&d))?;
                single(d.clone(), lp::repack(&spec, &d, pr))?;
                Ok(format!(
                    "{} saved to Output ({} used of {}). Use \"Make sparse copy\" if your device flashes sparse.",
                    file_name(&d),
                    human(total),
                    human(spec.super_size)
                ))
            })
        }
        "inc_unpack" => {
            if checked.is_empty() {
                return Err("Tick at least one dat.br file.".into());
            }
            parts = true;
            Box::new(move |pr, log| {
                for (name, dat) in &checked {
                    let tl = transfer_list_for(dat);
                    if !tl.is_file() {
                        return Err(missing_list(dat));
                    }
                    let out = d.join(format!("{name}.img"));
                    log("INFO", format!("input/{name}.img"));
                    single(out.clone(), sdat::sdat_to_raw(&tl, dat, &out, pr))?;
                }
                Ok(format!("Converted {} images to Input.", checked.len()))
            })
        }
        "inc_repack" => {
            let lvl: u32 = num(&field(0), 0, 11)?;
            if checked.is_empty() {
                return Err("Tick at least one image.".into());
            }
            parts = true;
            Box::new(move |pr, log| {
                fs::create_dir_all(&d)?;
                for (name, img) in &checked {
                    log("INFO", format!("output/{name}.new.dat.br"));
                    sdat::raw_to_sdat(img, &d, name, 4, Some(lvl), pr)?;
                }
                Ok(format!("Saved {} dat.br sets to Output.", checked.len()))
            })
        }
        "datbr_raw" => {
            let src = need_input()?;
            let tl = transfer_list_for(&src);
            if !tl.is_file() {
                return Err(missing_list(&src).to_string());
            }
            Box::new(move |pr, _| {
                single(d.clone(), sdat::sdat_to_raw(&tl, &src, &d, pr))?;
                Ok(format!("{} saved to Input ({}).", file_name(&d), size_of(&d)))
            })
        }
        "raw_datbr" => {
            let src = need_input()?;
            let lvl = match field(0).trim() {
                "" => None,
                s => Some(num(s, 0u32, 11)?),
            };
            Box::new(move |pr, _| {
                fs::create_dir_all(&d)?;
                let n = stem(&src);
                sdat::raw_to_sdat(&src, &d, &n, 4, lvl, pr)?;
                Ok(format!("{n}.new.dat{} and {n}.transfer.list saved to Output.", if lvl.is_some() { ".br" } else { "" }))
            })
        }
        "sparse_raw" | "raw_sparse" | "zstd_decomp" | "zstd_comp" => {
            let src = need_input()?;
            let lvl: i32 = if id == "zstd_comp" { num(&field(0), 1, 22)? } else { 0 };
            let id = id.to_string();
            Box::new(move |pr, _| {
                fs::create_dir_all(d.parent().unwrap_or(&d))?;
                let r = match id.as_str() {
                    "sparse_raw" => sparse::sparse_to_raw(&src, &d, pr),
                    "raw_sparse" => sparse::raw_to_sparse(&src, &d, pr),
                    "zstd_comp" => zstd_tools::compress(&src, &d, lvl, pr),
                    _ => zstd_tools::decompress(&src, &d, pr),
                };
                single(d.clone(), r)?;
                let folder = if id == "raw_sparse" || id == "zstd_comp" { "Output" } else { "Input" };
                let what = if id == "raw_sparse" { format!("Sparse {}", file_name(&d)) } else { file_name(&d) };
                Ok(format!("{what} saved to {folder} ({}).", size_of(&d)))
            })
        }
        "chunk_comp" => {
            let src = need_input()?;
            let mib: u64 = num(&field(0), 1, 1 << 20)?;
            let pat = field(1).trim().to_string();
            if pat.is_empty() || pat.contains(['/', '\\']) {
                return Err("Enter a file name without folders.".into());
            }
            Box::new(move |pr, _| {
                fs::create_dir_all(&d)?;
                let out = sparsechunk::raw_to_chunks(&src, &d, &pat, mib << 20, pr)?;
                Ok(format!("Saved {} chunks ({pat}.0 to .{}) to Output.", out.len(), out.len().saturating_sub(1)))
            })
        }
        "chunk_decomp" => {
            let src = need_input()?;
            let name = field(0).trim().to_string();
            if name.is_empty() || name.contains(['/', '\\']) {
                return Err("Enter a file name without folders.".into());
            }
            let set = chunk_set(&src).map_err(|e| e.to_string())?;
            Box::new(move |pr, log| {
                log("INFO", format!("{} chunks", set.len()));
                single(d.clone(), sparsechunk::chunks_to_raw(&set, &d, pr))?;
                Ok(format!("{} saved to Input ({}).", file_name(&d), size_of(&d)))
            })
        }
        "unpack_fs" => {
            let src = need_input()?;
            let part = stem(&src);
            validate_name(&part).map_err(|e| e.to_string())?;
            let kind = sniff(&src);
            bytes = false;
            Box::new(move |pr, log| {
                let r = if kind == Kind::Erofs {
                    erofs::extract(&src, &part, &d, &prj.config(), pr)?
                } else {
                    ext4::extract(&src, &part, &d, &prj.config(), pr)?
                };
                log("INFO", format!("{} files · {} folders · {} symlinks · {} special", r.files, r.dirs, r.symlinks, r.specials));
                for c in &r.case_collisions {
                    log("WARN", format!("renamed: {c}"));
                }
                Ok(if r.case_collisions.is_empty() {
                    format!("Unpacked {part} to the {part} folder.")
                } else {
                    format!("Unpacked {part}. {} files had names that differ only by case.", r.case_collisions.len())
                })
            })
        }
        "boot_unpack" => {
            let src = need_input()?;
            Box::new(move |pr, log| {
                let i = bootimg::unpack(&src, &d, pr)
                    .map_err(|e| io::Error::new(e.kind(), format!("{} isn't a boot image RomTools can read. ({e})", file_name(&src))))?;
                log("INFO", format!("header v{} · page {} · {} ramdisk(s) · AVB footer {}", i.header_version, i.page_size, i.ramdisks.len(), i.avb_footer));
                let n = stem(&src);
                Ok(format!("Unpacked {n} to boot › {n}."))
            })
        }
        "boot_repack" => {
            let src = need_input()?;
            Box::new(move |pr, log| {
                fs::create_dir_all(d.parent().unwrap_or(&d))?;
                let i = bootimg::repack(&src, &d, pr)?;
                let mut msg = format!("{} saved to Output.", file_name(&d));
                if i.avb_footer_dropped {
                    let w = "The AVB signature was not rebuilt. Re-sign the image before flashing on a device with verified boot.";
                    log("WARN", w.into());
                    msg = format!("{msg} {w}");
                }
                Ok(msg)
            })
        }
        "add_files" => {
            if checked.is_empty() {
                return Err("Select a file first.".into());
            }
            Box::new(move |pr, log| {
                let total: u64 = checked.iter().map(|x| fs::metadata(&x.1).map_or(0, |m| m.len())).sum();
                let mut done = 0u64;
                fs::create_dir_all(&d)?;
                for (_, src) in &checked {
                    let dst = keep_both(d.join(file_name(src)));
                    let r = copy_with_progress(src, &dst, &mut done, total, pr);
                    single(dst.clone(), r)?;
                    log("INFO", format!("input/{}", file_name(&dst)));
                }
                Ok(format!("Copied {} files to Input.", checked.len()))
            })
        }
        _ => return Err(reason(o)),
    };
    Ok(Plan { job, parts, bytes, dest: dst })
}

fn copy_with_progress(src: &Path, dst: &Path, done: &mut u64, total: u64, pr: &mut dyn Progress) -> io::Result<()> {
    use std::io::{Read, Write};
    let mut r = fs::File::open(src)?;
    let mut w = io::BufWriter::new(fs::File::create(dst)?);
    let mut buf = vec![0u8; 1 << 20];
    let name = file_name(src);
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        w.write_all(&buf[..n])?;
        *done += n as u64;
        if !pr.step(&name, *done, total) {
            return Err(romtools_core::progress::cancelled());
        }
    }
    w.flush()
}

/// Status-bar headline for a failed job (copy.md §9). The raw error always goes to the log.
pub fn headline(id: &str, e: &io::Error, input: Option<&Path>) -> String {
    let name = input.map(file_name).unwrap_or_default();
    let title = find(id).map_or("This tool", |o| o.dialog).replace("{name}", &stem(Path::new(&name)));
    let text = e.to_string();
    match e.kind() {
        io::ErrorKind::StorageFull => format!("Not enough free space for {name}."),
        io::ErrorKind::PermissionDenied => "RomTools isn't allowed to write to this folder.".into(),
        io::ErrorKind::Unsupported if text.contains("incremental") => "This is an incremental OTA.".into(),
        // our own messages are already written for people
        _ if text.ends_with('.') && !text.contains(":\\") && !text.contains('/') => text,
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => format!("Couldn't read {name}."),
        _ => format!("{title} failed."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn table_and_actions() {
        for (i, o) in OPS.iter().enumerate() {
            assert!(OPS.iter().skip(i + 1).all(|x| x.id != o.id), "duplicate {}", o.id);
            assert_eq!(reason(o).is_empty(), o.req == Req::None);
            assert!(reason(o).len() <= 60, "{} reason too long", o.id);
            assert!(o.button.split(' ').count() <= 3, "{} button over 3 words", o.id);
        }
        let ids = |k, n| {
            let (p, m) = actions(k, n);
            p.into_iter().chain(m).collect::<Vec<_>>()
        };
        for k in [Kind::Zip, Kind::Super, Kind::Ext4, Kind::DatBr, Kind::Chunk, Kind::Zstd, Kind::Boot, Kind::PartDir, Kind::BootDir, Kind::Unknown] {
            assert!(ids(k, "super.img").iter().all(|i| find(i).is_some()));
        }
        assert!(ids(Kind::Chunk, "super.img_sparsechunk.0").contains(&"super_unpack"));
        assert!(!ids(Kind::Chunk, "system.img_sparsechunk.0").contains(&"super_unpack"));
        assert!(GROUPS.len() == 5 && OPS.iter().all(|o| (-1..=5).contains(&o.group)));
    }

    fn run(id: &str, prj: &Project, input: &Path, fields: &[&str]) -> PathBuf {
        let c = Ctx { prj: prj.clone(), input: Some(input.into()), fields: fields.iter().map(|s| s.to_string()).collect(), choice: 0, checks: vec![] };
        let p = plan(id, c).unwrap_or_else(|e| panic!("{id}: {e}"));
        let dest = p.dest.clone();
        (p.job)(&mut romtools_core::progress::Silent, &|_, _| {}).unwrap();
        dest
    }

    #[test]
    fn container_round_trips_through_plans() {
        let root = std::env::temp_dir().join(format!("romtools-gui-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let ws = romtools_core::project::Workspace::open(&root).unwrap();
        let prj = ws.create("t").unwrap();
        let raw: Vec<u8> = (0..4096 * 8).map(|i| if i < 4096 * 3 { (i % 251) as u8 } else { 0 }).collect();
        let img = prj.input().join("system.img");
        fs::write(&img, &raw).unwrap();

        let sparse_out = run("raw_sparse", &prj, &img, &[]);
        assert!(sparse::is_sparse(&sparse_out).unwrap());
        let back = run("sparse_raw", &prj, &sparse_out, &[]);
        assert_eq!(fs::read(&back).unwrap(), raw);
        // keep both: a second run never overwrites
        let again = run("raw_sparse", &prj, &img, &[]);
        assert_ne!(again, sparse_out);

        let zst = run("zstd_comp", &prj, &img, &["9"]);
        assert_eq!(sniff(&zst), Kind::Zstd);
        let unz = run("zstd_decomp", &prj, &zst, &[]);
        assert_eq!(fs::read(&unz).unwrap(), raw);

        let bad = Ctx { prj: prj.clone(), input: Some(img.clone()), fields: vec!["99".into()], choice: 0, checks: vec![] };
        assert_eq!(plan("zstd_comp", bad).err().unwrap(), "Enter a number from 1 to 22.");
        assert!(plan("repack_fs", Ctx { prj: prj.clone(), input: None, fields: vec![], choice: 0, checks: vec![] }).is_err());
        let _ = fs::remove_dir_all(&root);
    }
}
