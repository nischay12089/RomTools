//! One table of every upstream operation (PARITY.md). It feeds the tool pages, the inspector and
//! Settings › Feature availability, and turns a filled Operation sheet into a job for the worker.
use crate::detect::{chunk_base, size_str, sniff, Kind};
use romtools_core::progress::Progress;
use romtools_core::project::{validate_name, DynamicPartitions, Project};
use romtools_core::{bootimg, erofs, ext4, lp, payload, sdat, sparse, sparsechunk, zstd_tools};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq)]
pub enum Req {
    None,
    Tool(&'static str),  // Tier B: external tool, upstream ships Linux ELF only
    Linux(&'static str), // Tier C: Linux-only (root / bash)
    NotInCore,           // upstream feature the Rust core does not implement yet
}

pub struct OpDef {
    pub id: &'static str,
    pub group: i32, // page: 1 Firmware, 2 Partitions, 3 Containers, 4 Boot, 5 Metadata & Scripts
    pub title: &'static str,
    pub desc: &'static str,
    pub req: Req,
}

const fn op(id: &'static str, group: i32, title: &'static str, desc: &'static str, req: Req) -> OpDef {
    OpDef { id, group, title, desc, req }
}

pub const OPS: &[OpDef] = &[
    op("payload_all", 1, "Payload: unpack all", "Extract every partition from payload.bin or an OTA zip into input/", Req::None),
    op("payload_sel", 1, "Payload: unpack selected", "Pick partitions from payload.bin or an OTA zip, extract them into input/", Req::None),
    op("payload_compile", 1, "Payload: compile payload.bin", "Build a full payload.bin from images in output/", Req::Tool("delta_generator")),
    op("payload_compile_ota", 1, "Payload: compile OTA.zip", "Build a flashable OTA zip from images in output/", Req::Tool("delta_generator")),
    op("super_unpack", 1, "Super: unpack", "Split super (raw, sparse, sparsechunk, zstd or dat.br) into partition images in input/", Req::None),
    op("super_repack", 1, "Super: repack", "Build super.img in output/ from partition images, with slot layout and group size", Req::None),
    op("inc_unpack", 1, "Incremental dynamic: unpack", "Convert every *.new.dat.br + transfer.list set in input/ to raw images", Req::None),
    op("inc_repack", 1, "Incremental dynamic: repack", "Convert selected raw images to *.new.dat.br + transfer.list in output/", Req::None),
    op("unpack_fs", 2, "Unpack to folder", "Extract an ext4 or erofs image to <project>/<partition>/ plus config/ metadata", Req::None),
    op("unpack_f2fs", 2, "Unpack f2fs", "Extract an f2fs image to a partition folder", Req::Tool("extract.f2fs")),
    op("repack_ext4", 2, "Repack as ext4", "Build an ext4 image from a partition folder (same size, fit contents, extra free space, manual)", Req::Tool("make_ext4fs / e2fsdroid")),
    op("repack_erofs", 2, "Repack as erofs", "Build an erofs image from a partition folder", Req::Tool("mkfs.erofs")),
    op("repack_f2fs", 2, "Repack as f2fs", "Build an f2fs image from a partition folder", Req::Tool("mkfs.f2fs")),
    op("convert_fs", 2, "Convert filesystem", "ext4 / erofs / f2fs to another filesystem (extract, then build)", Req::Tool("mkfs.erofs / make_ext4fs / mkfs.f2fs for the build step")),
    op("rebuild_ext4", 2, "Rebuild ext4", "Rebuild an ext4 image from its contents, which removes AVB/dm-verity", Req::Tool("make_ext4fs")),
    op("mount", 2, "Mount image", "Mount an image read-write for in-place edits (with optional resize)", Req::Linux("root (loop devices)")),
    op("umount", 2, "Unmount image", "Unmount, optionally shrink to contents or add free space", Req::Linux("root (loop devices)")),
    op("datbr_raw", 3, "dat.br → raw", "Convert <name>.new.dat(.br) + transfer.list to a raw image in input/", Req::None),
    op("raw_datbr", 3, "raw → dat.br", "Convert a raw image to <name>.new.dat.br + transfer.list in output/", Req::None),
    op("sparse_raw", 3, "sparse → raw", "Expand an Android sparse image to raw in input/", Req::None),
    op("raw_sparse", 3, "raw → sparse", "Write an Android sparse copy of a raw image to output/", Req::None),
    op("chunk_comp", 3, "raw → sparsechunk", "Split a raw image into sparsechunk.N files in output/", Req::None),
    op("chunk_decomp", 3, "sparsechunk → raw", "Merge a sparsechunk.N set into one raw image in input/", Req::None),
    op("zstd_comp", 3, "Zstd compress", "Compress a file to <name>.zst in output/", Req::None),
    op("zstd_decomp", 3, "Zstd decompress", "Decompress a .zst file into input/", Req::None),
    op("boot_unpack", 4, "Boot image: unpack", "Unpack boot, vendor_boot, init_boot or recovery to boot/<name>/ (kernel, ramdisk, dtb, header)", Req::None),
    op("boot_repack", 4, "Boot image: repack", "Rebuild the image from a boot/<name>/ folder into output/", Req::None),
    op("boot_avb", 4, "Boot image: AVB re-sign", "Re-sign the repacked image so verified boot accepts it", Req::Tool("avbtool")),
    op("merge_oplus", 5, "Merge fs_config & file_contexts (OPLUS)", "Merge my_* partition metadata into the main partitions", Req::NotInCore),
    op("merge_nondyn", 5, "Merge fs_config & file_contexts (product + system_ext)", "Merge product and system_ext metadata into system", Req::NotInCore),
    op("autogen_meta", 5, "Auto-generate metadata", "Add fs_config and file_contexts entries for files added after unpacking", Req::NotInCore),
    op("custom_scripts", 5, "Custom scripts", "Run your bash scripts against the project", Req::Linux("bash")),
];

pub fn find(id: &str) -> Option<&'static OpDef> {
    OPS.iter().find(|o| o.id == id)
}

/// Empty = available. One line, "Needs <what> · Works on <where>".
pub fn reason(o: &OpDef) -> String {
    let linux = cfg!(target_os = "linux") && !cfg!(target_os = "android");
    match o.req {
        Req::None => String::new(),
        // shortcut: core::external is a stub, so even Linux has no runner yet; enable per tool once it lands.
        Req::Tool(t) if linux => format!("{t} not bundled yet · Settings › Feature availability"),
        Req::Tool(t) => format!("Needs {t} · Works in the Linux build"),
        Req::Linux(w) if linux => format!("Linux with {w} · not wired in this build yet"),
        Req::Linux(w) => format!("Needs Linux with {w} · Linux build only"),
        Req::NotInCore => "Not in the Rust core yet · coming in a later build".into(),
    }
}

/// Operations offered for a selected item (shape.md detection table). Disabled rows stay listed.
pub fn for_kind(kind: Kind, name: &str) -> Vec<&'static str> {
    let superish = name.to_ascii_lowercase().contains("super");
    let mut v: Vec<&str> = match kind {
        Kind::Zip | Kind::Payload => vec!["payload_all", "payload_sel"],
        Kind::Super => vec!["super_unpack", "raw_sparse", "raw_datbr", "chunk_comp"],
        Kind::SparseSuper => vec!["super_unpack", "sparse_raw"],
        Kind::Sparse | Kind::SparseFs => vec!["sparse_raw"],
        Kind::Ext4 => vec!["unpack_fs", "convert_fs", "rebuild_ext4", "raw_sparse", "raw_datbr", "chunk_comp", "mount"],
        Kind::Erofs => vec!["unpack_fs", "convert_fs", "raw_sparse", "raw_datbr", "chunk_comp", "mount"],
        Kind::F2fs => vec!["unpack_f2fs", "convert_fs", "raw_sparse", "raw_datbr", "chunk_comp", "mount"],
        Kind::DatBr => vec!["datbr_raw", "inc_unpack"],
        Kind::Chunk => vec!["chunk_decomp"],
        Kind::Zstd => vec!["zstd_decomp"],
        Kind::Boot => vec!["boot_unpack"],
        Kind::PartDir => vec!["repack_ext4", "repack_erofs", "repack_f2fs", "autogen_meta"],
        Kind::BootDir => vec!["boot_repack", "boot_avb"],
        Kind::TransferList | Kind::Unknown => vec![],
    };
    // "Super unpack (via <container>)" only when the inner image is super; containers have no header for it.
    if superish && matches!(kind, Kind::DatBr | Kind::Chunk | Kind::Zstd) {
        v.push("super_unpack");
    }
    if !matches!(kind, Kind::Zstd | Kind::PartDir | Kind::BootDir | Kind::TransferList) {
        v.push("zstd_comp");
    }
    v
}

/// Kinds an operation accepts as its single input (tool-first picker). None = no single input.
pub fn accepts(id: &str, kind: Kind, name: &str) -> Option<bool> {
    Some(match id {
        "super_repack" | "inc_unpack" | "inc_repack" | "payload_compile" | "payload_compile_ota" | "merge_oplus"
        | "merge_nondyn" | "custom_scripts" => return None,
        "zstd_comp" => !matches!(kind, Kind::Zstd | Kind::PartDir | Kind::BootDir | Kind::TransferList),
        "super_unpack" => matches!(kind, Kind::Super | Kind::SparseSuper | Kind::Sparse | Kind::DatBr | Kind::Chunk | Kind::Zstd),
        "chunk_decomp" => kind == Kind::Chunk && name.ends_with(".0"),
        _ => for_kind(kind, name).contains(&id),
    })
}

// ---------- jobs ----------

pub type Log = dyn Fn(&str, String) + Sync;
pub type Job = Box<dyn FnOnce(&mut dyn Progress, &Log) -> io::Result<String> + Send>;

pub struct Plan {
    pub job: Job,
    /// Extent-bar segments (name, bytes). Empty = 64 equal blocks.
    pub weights: Vec<(String, f32)>,
    /// done/total are bytes (false: items, e.g. inodes while extracting a filesystem).
    pub bytes: bool,
    pub dest: PathBuf,
}

pub struct Ctx {
    pub prj: Project,
    pub input: Option<PathBuf>,
    pub fields: Vec<String>,
    pub choice: usize,
    pub checks: Vec<(String, PathBuf, bool)>,
}

/// Sheet contents for an operation: (label, default, hint) fields, choice row, checklist.
pub struct SheetSpec {
    pub fields: Vec<(&'static str, String, &'static str)>,
    pub choice_label: &'static str,
    pub choices: Vec<&'static str>,
    pub checks_label: &'static str,
    pub checks: Vec<(String, u64, PathBuf, bool)>,
    pub note: String,
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}
fn stem(p: &Path) -> String {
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
    images_in(dir, |k| k == Kind::DatBr)
        .into_iter()
        .filter(|(n, _, _)| dir.join(format!("{n}.transfer.list")).is_file())
        .collect()
}

pub fn sheet(id: &str, prj: &Project, input: Option<&Path>) -> SheetSpec {
    let mut s = SheetSpec { fields: vec![], choice_label: "", choices: vec![], checks_label: "", checks: vec![], note: String::new() };
    match id {
        "payload_sel" => {
            s.checks_label = "Partitions";
            match input.map(payload::open) {
                Some(Ok(p)) => {
                    s.checks = p.partitions().into_iter().map(|x| (x.name, x.size, PathBuf::new(), true)).collect();
                }
                Some(Err(e)) => s.note = format!("Cannot read payload: {e}"),
                None => {}
            }
        }
        "super_repack" => {
            let d = DynamicPartitions::load(&prj.config().join("dynamic_partitions.conf")).unwrap_or_default();
            s.fields = vec![
                ("Device super size (bytes)", d.super_size.to_string(), "from dynamic_partitions.conf"),
                ("Group name", d.group_table.clone(), "qti_dynamic_partitions"),
                ("Group size (bytes, 0 = unlimited)", d.group_table_size.to_string(), ""),
                ("Metadata size (bytes)", "65536".into(), "65536"),
            ];
            s.choice_label = "Slot layout";
            s.choices = vec!["A-only", "A/B", "Virtual A/B"];
            // output/ wins over input/ when both hold the same partition
            let mut parts = images_in(&prj.output(), |k| matches!(k, Kind::Ext4 | Kind::Erofs | Kind::F2fs));
            for x in images_in(&prj.input(), |k| matches!(k, Kind::Ext4 | Kind::Erofs | Kind::F2fs)) {
                if !parts.iter().any(|p| p.0 == x.0) {
                    parts.push(x);
                }
            }
            s.checks_label = "Partitions (output/ preferred)";
            s.checks = parts.into_iter().map(|(n, l, p)| (n, l, p, true)).collect();
        }
        "inc_unpack" => {
            s.checks_label = "dat.br sets in input/";
            s.checks = datbr_sets(&prj.input()).into_iter().map(|(n, l, p)| (n, l, p, true)).collect();
        }
        "inc_repack" => {
            s.fields = vec![("Brotli level (0-11)", String::new(), "upstream asks every time; 0 fastest, 11 smallest")];
            s.checks_label = "Raw images in input/";
            s.checks = images_in(&prj.input(), Kind::is_raw_image).into_iter().map(|(n, l, p)| (n, l, p, false)).collect();
        }
        "raw_datbr" => s.fields = vec![("Brotli level (0-11, empty = plain .new.dat)", String::new(), "e.g. 6")],
        "chunk_comp" => {
            let pat = input.map(|p| format!("{}_sparsechunk", file_name(p))).unwrap_or_default();
            s.fields = vec![("Chunk size (MiB)", "512".into(), "512"), ("Output name pattern", pat, "<image>.img_sparsechunk")];
        }
        "chunk_decomp" => {
            let out = input.and_then(|p| chunk_base(&file_name(p)).map(|b| b.trim_end_matches("_sparsechunk").to_string()));
            s.fields = vec![("Output file name", out.unwrap_or_default(), "super.img")];
        }
        "zstd_comp" => s.fields = vec![("Level (1-22)", "9".into(), "9")],
        _ => {}
    }
    s
}

/// Where the result goes (shown in the sheet; also used for "output exists").
pub fn dest(id: &str, prj: &Project, input: Option<&Path>, fields: &[String]) -> PathBuf {
    let inp = input.map(Path::to_path_buf).unwrap_or_default();
    match id {
        "payload_all" | "payload_sel" | "super_unpack" | "inc_unpack" => prj.input(),
        "super_repack" => prj.output().join("super.img"),
        "inc_repack" | "raw_datbr" | "chunk_comp" => prj.output(),
        "unpack_fs" => prj.dir.join(stem(&inp)),
        "datbr_raw" => prj.input().join(format!("{}.img", stem(&inp))),
        "sparse_raw" => prj.input().join(format!("{}.raw.img", stem(&inp))),
        "raw_sparse" => prj.output().join(file_name(&inp)),
        "chunk_decomp" => prj.input().join(fields.first().map(String::as_str).unwrap_or("")),
        "zstd_comp" => prj.output().join(format!("{}.zst", file_name(&inp))),
        "zstd_decomp" => {
            let n = file_name(&inp);
            prj.input().join(n.strip_suffix(".zst").map(str::to_string).unwrap_or(n + ".raw"))
        }
        "boot_unpack" => prj.dir.join("boot").join(stem(&inp)),
        "boot_repack" => prj.output().join(format!("{}.img", file_name(&inp))),
        _ => prj.output(),
    }
}

fn num<T: std::str::FromStr>(s: &str, what: &str, lo: T, hi: T) -> Result<T, String>
where
    T: PartialOrd + std::fmt::Display + Copy,
{
    let v: T = s.trim().parse().map_err(|_| format!("{what}: enter a number"))?;
    if v < lo || v > hi {
        return Err(format!("{what}: must be {lo}-{hi}"));
    }
    Ok(v)
}

/// Remove a half-written single output when the user cancels (shape: "The partial image is deleted").
fn single(dst: PathBuf, r: io::Result<()>) -> io::Result<()> {
    if matches!(&r, Err(e) if e.kind() == io::ErrorKind::Interrupted) {
        let _ = fs::remove_file(&dst);
    }
    r
}

fn chunk_set(first: &Path) -> io::Result<Vec<PathBuf>> {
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
    Ok(v.into_iter().map(|x| x.1).collect())
}

fn transfer_list_for(dat: &Path) -> PathBuf {
    let n = file_name(dat);
    let base = n.strip_suffix(".new.dat.br").or_else(|| n.strip_suffix(".new.dat")).unwrap_or(&n);
    dat.with_file_name(format!("{base}.transfer.list"))
}

pub fn plan(id: &str, c: Ctx) -> Result<Plan, String> {
    let o = find(id).ok_or("unknown operation")?;
    if o.req != Req::None {
        return Err(reason(o));
    }
    let input = c.input.clone();
    let need_input = || input.clone().ok_or_else(|| "Choose an input".to_string());
    let dst = dest(id, &c.prj, input.as_deref(), &c.fields);
    let field = |i: usize| c.fields.get(i).cloned().unwrap_or_default();
    let checked: Vec<(String, PathBuf)> = c.checks.iter().filter(|x| x.2).map(|x| (x.0.clone(), x.1.clone())).collect();
    let prj = c.prj.clone();
    let mut weights = Vec::new();
    let mut bytes = true;
    let d = dst.clone();

    let job: Job = match id {
        "payload_all" | "payload_sel" => {
            let src = need_input()?;
            let p = payload::open(&src).map_err(|e| format!("Cannot read payload: {e}"))?;
            let only: Option<Vec<String>> = (id == "payload_sel").then(|| checked.iter().map(|x| x.0.clone()).collect());
            if only.as_ref().is_some_and(Vec::is_empty) {
                return Err("Select at least one partition".into());
            }
            weights = p
                .partitions()
                .into_iter()
                .filter(|x| only.as_ref().is_none_or(|o| o.contains(&x.name)))
                .map(|x| (x.name, x.size as f32))
                .collect();
            let threads = std::thread::available_parallelism().map_or(2, |n| n.get());
            Box::new(move |pr, log| {
                log("INFO", format!("{} · {} threads · hash check on", file_name(&src), threads));
                let out = p.extract(&d, only.as_deref(), threads, true, pr)?;
                Ok(format!("{} images written to {}", out.len(), d.display()))
            })
        }
        "super_unpack" => {
            let src = need_input()?;
            let kind = sniff(&src);
            if kind == Kind::Super {
                weights = lp::list_partitions(&src)
                    .map_err(|e| format!("Cannot read LP metadata: {e}"))?
                    .into_iter()
                    .filter(|x| x.size > 0)
                    .map(|x| (x.name, x.size as f32))
                    .collect();
            }
            Box::new(move |pr, log| {
                let tmp = d.join(".romtools_super_tmp.img");
                let raw = match kind {
                    Kind::Super => src.clone(),
                    Kind::Sparse | Kind::SparseSuper => {
                        log("INFO", "sparse → raw (temporary)".into());
                        single(tmp.clone(), sparse::sparse_to_raw(&src, &tmp, pr))?;
                        tmp.clone()
                    }
                    Kind::Zstd => {
                        log("INFO", "zstd → raw (temporary)".into());
                        single(tmp.clone(), zstd_tools::decompress(&src, &tmp, pr))?;
                        tmp.clone()
                    }
                    Kind::DatBr => {
                        log("INFO", "dat.br → raw (temporary)".into());
                        single(tmp.clone(), sdat::sdat_to_raw(&transfer_list_for(&src), &src, &tmp, pr))?;
                        tmp.clone()
                    }
                    Kind::Chunk => {
                        let set = chunk_set(&src)?;
                        log("INFO", format!("{} sparsechunks → raw (temporary)", set.len()));
                        single(tmp.clone(), sparsechunk::chunks_to_raw(&set, &tmp, pr))?;
                        tmp.clone()
                    }
                    _ => return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a super image")),
                };
                let r = lp::unpack(&raw, &d, None, pr);
                if raw == tmp {
                    let _ = fs::remove_file(&tmp);
                }
                let out = r?;
                for p in &out {
                    log("INFO", format!("wrote {}", file_name(p)));
                }
                Ok(format!("{} partition images written to {}", out.len(), d.display()))
            })
        }
        "super_repack" => {
            let super_size: u64 = num(&field(0), "Super size", 1u64 << 20, u64::MAX)?;
            let group_name = field(1).trim().to_string();
            if group_name.is_empty() || !group_name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                return Err("Group name: letters, digits and _ only".into());
            }
            let group_size: u64 = num(&field(2), "Group size", 0, super_size)?;
            let metadata_size: u32 = num(&field(3), "Metadata size", 4096, 1 << 20)?;
            if checked.is_empty() {
                return Err("Select at least one partition".into());
            }
            let total: u64 = checked.iter().map(|x| fs::metadata(&x.1).map(|m| m.len()).unwrap_or(0)).sum();
            let limit = if group_size > 0 { group_size } else { super_size };
            if total > limit {
                return Err(format!("Selected images are {} over the {} limit", size_str(total - limit), size_str(limit)));
            }
            weights = checked.iter().map(|x| (x.0.clone(), fs::metadata(&x.1).map(|m| m.len()).unwrap_or(0) as f32)).collect();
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
                log("INFO", format!("{} partitions · {} used of {}", spec.partitions.len(), size_str(total), size_str(spec.super_size)));
                fs::create_dir_all(d.parent().unwrap_or(&d))?;
                single(d.clone(), lp::repack(&spec, &d, pr))?;
                Ok(format!("super.img written to {} (raw; use raw → sparse for a sparse copy)", d.display()))
            })
        }
        "inc_unpack" => {
            if checked.is_empty() {
                return Err("No *.new.dat.br + transfer.list set selected".into());
            }
            Box::new(move |pr, log| {
                for (name, dat) in &checked {
                    let out = d.join(format!("{name}.img"));
                    log("INFO", format!("{name}: dat.br → raw"));
                    single(out.clone(), sdat::sdat_to_raw(&transfer_list_for(dat), dat, &out, pr))?;
                }
                Ok(format!("{} images written to {}", checked.len(), d.display()))
            })
        }
        "inc_repack" => {
            let lvl: u32 = num(&field(0), "Brotli level", 0, 11)?;
            if checked.is_empty() {
                return Err("Select at least one image".into());
            }
            Box::new(move |pr, log| {
                fs::create_dir_all(&d)?;
                for (name, img) in &checked {
                    log("INFO", format!("{name}: raw → new.dat.br (v4, brotli {lvl})"));
                    sdat::raw_to_sdat(img, &d, name, 4, Some(lvl), pr)?;
                }
                Ok(format!("{} sets written to {}", checked.len(), d.display()))
            })
        }
        "datbr_raw" => {
            let src = need_input()?;
            let tl = transfer_list_for(&src);
            if !tl.is_file() {
                return Err(format!("Missing {}", file_name(&tl)));
            }
            Box::new(move |pr, _| {
                single(d.clone(), sdat::sdat_to_raw(&tl, &src, &d, pr))?;
                Ok(format!("wrote {}", d.display()))
            })
        }
        "raw_datbr" => {
            let src = need_input()?;
            let lvl = match field(0).trim() {
                "" => None,
                s => Some(num(s, "Brotli level", 0u32, 11)?),
            };
            Box::new(move |pr, _| {
                fs::create_dir_all(&d)?;
                sdat::raw_to_sdat(&src, &d, &stem(&src), 4, lvl, pr)?;
                Ok(format!("{}.new.dat{} + transfer.list written to {}", stem(&src), if lvl.is_some() { ".br" } else { "" }, d.display()))
            })
        }
        "sparse_raw" | "raw_sparse" | "zstd_decomp" | "zstd_comp" => {
            let src = need_input()?;
            let lvl: i32 = if id == "zstd_comp" { num(&field(0), "Level", 1, 22)? } else { 0 };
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
                Ok(format!("wrote {} ({})", d.display(), size_str(fs::metadata(&d).map(|m| m.len()).unwrap_or(0))))
            })
        }
        "chunk_comp" => {
            let src = need_input()?;
            let mib: u64 = num(&field(0), "Chunk size", 1, 1 << 20)?;
            let pat = field(1).trim().to_string();
            if pat.is_empty() || pat.contains(['/', '\\']) {
                return Err("Output name pattern: a file name, no folders".into());
            }
            Box::new(move |pr, _| {
                fs::create_dir_all(&d)?;
                let out = sparsechunk::raw_to_chunks(&src, &d, &pat, mib << 20, pr)?;
                Ok(format!("{} chunks {pat}.0-{} written to {}", out.len(), out.len().saturating_sub(1), d.display()))
            })
        }
        "chunk_decomp" => {
            let src = need_input()?;
            let name = field(0).trim().to_string();
            if name.is_empty() || name.contains(['/', '\\']) {
                return Err("Output file name: a file name, no folders".into());
            }
            Box::new(move |pr, log| {
                let set = chunk_set(&src)?;
                log("INFO", format!("{} chunks", set.len()));
                single(d.clone(), sparsechunk::chunks_to_raw(&set, &d, pr))?;
                Ok(format!("wrote {}", d.display()))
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
                log("INFO", format!("{} files · {} dirs · {} symlinks · {} special", r.files, r.dirs, r.symlinks, r.specials));
                for c in &r.case_collisions {
                    log("WARN", format!("renamed: {c}"));
                }
                let warn = if r.case_collisions.is_empty() {
                    String::new()
                } else {
                    format!(" · {} case collisions, renamed copies listed in log", r.case_collisions.len())
                };
                Ok(format!("{} unpacked to {}{warn}", part, d.display()))
            })
        }
        "boot_unpack" => {
            let src = need_input()?;
            Box::new(move |pr, log| {
                let i = bootimg::unpack(&src, &d, pr)?;
                log("INFO", format!("header v{} · page {} · {} ramdisk(s) · AVB footer {}", i.header_version, i.page_size, i.ramdisks.len(), i.avb_footer));
                Ok(format!("unpacked to {}", d.display()))
            })
        }
        "boot_repack" => {
            let src = need_input()?;
            Box::new(move |pr, log| {
                fs::create_dir_all(d.parent().unwrap_or(&d))?;
                let i = bootimg::repack(&src, &d, pr)?;
                if i.avb_footer_dropped {
                    log("WARN", "AVB footer not rebuilt: re-sign before flashing on a verified device".into());
                }
                Ok(format!("wrote {} ({})", d.display(), size_str(fs::metadata(&d).map(|m| m.len()).unwrap_or(0))))
            })
        }
        _ => return Err(reason(o)),
    };
    Ok(Plan { job, weights, bytes, dest: dst })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_op_is_listed_once_and_reasons_are_set() {
        for (i, o) in OPS.iter().enumerate() {
            assert!(OPS.iter().skip(i + 1).all(|x| x.id != o.id), "duplicate {}", o.id);
            assert_eq!(reason(o).is_empty(), o.req == Req::None);
        }
        assert!(for_kind(Kind::Chunk, "super.img_sparsechunk.0").contains(&"super_unpack"));
        assert!(!for_kind(Kind::Chunk, "system.img_sparsechunk.0").contains(&"super_unpack"));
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

        let zst = run("zstd_comp", &prj, &img, &["9"]);
        assert_eq!(sniff(&zst), Kind::Zstd);
        let unz = run("zstd_decomp", &prj, &zst, &[]);
        assert_eq!(fs::read(&unz).unwrap(), raw);

        assert!(plan("zstd_comp", Ctx { prj: prj.clone(), input: Some(img.clone()), fields: vec!["99".into()], choice: 0, checks: vec![] }).is_err());
        assert!(plan("repack_erofs", Ctx { prj: prj.clone(), input: None, fields: vec![], choice: 0, checks: vec![] }).is_err());
        let _ = fs::remove_dir_all(&root);
    }
}
