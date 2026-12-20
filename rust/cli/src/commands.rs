//! One function per subcommand. Each resolves paths through `ctx`, calls the core, and prints the result.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use romtools_core::ext4::ExtractReport;
use romtools_core::project::{validate_name, DynamicPartitions, Project};
use romtools_core::{bootimg, erofs, ext4, lp, payload, sdat, sparse, sparsechunk, zstd_tools};

use crate::ctx::{distinct, file_name, in_path, invalid, need, out_path, part_dir, partition_name, Ctx};
use crate::detect::{chunk_base, ensure_raw, has_magic, sdat_prefix, zstd_out_name, F2FS_MAGIC, SUPER_MAGIC, ZSTD};
use crate::progress::with_bar;

const DYN_FILE: &str = "dynamic_partitions.conf";
const SUPER_DIR: &str = "super";
const SUPER_GEOMETRY_OFFSET: u64 = 4096;
/// lpmake --metadata-size, the usual value (upstream default).
const METADATA_SIZE: u32 = 65536;

fn non_empty(v: Vec<String>) -> Option<Vec<String>> {
    (!v.is_empty()).then_some(v)
}

/// Input path and default-named output path for a one-file conversion.
fn io_pair(ctx: &Ctx, input: &Path, out: Option<&Path>, suffix: &str) -> io::Result<(PathBuf, PathBuf)> {
    let proj = ctx.project()?;
    let src = in_path(&proj, input);
    need(&src)?;
    let dst = out_path(&proj, out, &format!("{}{suffix}", file_name(&src)?));
    distinct(&src, &dst)?;
    Ok((src, dst))
}

/// Raw image for a super or filesystem command, converting into the project's output/ if needed.
fn raw_image(proj: &Project, path: &Path) -> io::Result<PathBuf> {
    with_bar(|bar| ensure_raw(path, &proj.output(), bar))
}

fn print_report(r: &ExtractReport) {
    println!("files {}  dirs {}  symlinks {}  specials {}", r.files, r.dirs, r.symlinks, r.specials);
    for c in &r.case_collisions {
        println!("note: renamed {c}");
    }
}

fn print_boot(info: &bootimg::BootInfo) {
    let kind = if info.vendor_boot { " (vendor_boot)" } else { "" };
    println!("boot image{kind}: header v{}, page size {}", info.header_version, info.page_size);
    for (part, comp) in &info.ramdisks {
        println!("  ramdisk {part}: {comp}");
    }
    if info.avb_footer {
        println!("  AVB footer present");
    }
}

// ---- project -------------------------------------------------------------------------------

pub fn project_new(ctx: &Ctx, name: &str) -> io::Result<()> {
    let p = ctx.ws.create(name)?;
    println!("created {}", p.dir.display());
    Ok(())
}

pub fn project_open(ctx: &Ctx, name: &str) -> io::Result<()> {
    let p = ctx.ws.open_project(name)?;
    println!("opened {}", p.name);
    Ok(())
}

pub fn project_list(ctx: &Ctx) -> io::Result<()> {
    let last = ctx.ws.last()?.map(|p| p.name);
    for name in ctx.ws.list()? {
        let mark = if last.as_deref() == Some(name.as_str()) { "*" } else { " " };
        println!("{mark} {name}");
    }
    Ok(())
}

pub fn project_delete(ctx: &Ctx, name: &str) -> io::Result<()> {
    ctx.ws.delete(name)?;
    println!("deleted project {name}");
    Ok(())
}

pub fn project_clean(ctx: &Ctx) -> io::Result<()> {
    let proj = ctx.project()?;
    proj.clean()?;
    println!("cleaned {} (input/ and config/ kept)", proj.dir.display());
    Ok(())
}

// ---- payload -------------------------------------------------------------------------------

pub fn payload_list(ctx: &Ctx, file: &Path) -> io::Result<()> {
    let proj = ctx.project()?;
    let path = in_path(&proj, file);
    need(&path)?;
    for p in payload::open(&path)?.partitions() {
        println!("{:<24} {:>14} bytes  {} ops", p.name, p.size, p.op_count);
    }
    Ok(())
}

pub fn payload_extract(ctx: &Ctx, file: &Path, only: Vec<String>, threads: Option<usize>, verify: bool) -> io::Result<()> {
    let proj = ctx.project()?;
    let path = in_path(&proj, file);
    need(&path)?;
    let threads = match threads {
        Some(0) => return Err(invalid("--threads must be 1 or more")),
        Some(n) => n,
        None => ctx.threads(),
    };
    let only = non_empty(only);
    let pl = payload::open(&path)?;
    let outs = with_bar(|bar| pl.extract(&proj.output(), only.as_deref(), threads, verify, bar))?;
    for o in outs {
        println!("wrote {}", o.display());
    }
    Ok(())
}

// ---- super ---------------------------------------------------------------------------------

pub fn super_list(ctx: &Ctx, image: &Path) -> io::Result<()> {
    let proj = ctx.project()?;
    let path = in_path(&proj, image);
    need(&path)?;
    let raw = raw_image(&proj, &path)?;
    for p in lp::list_partitions(&raw)? {
        println!("{:<24} {:>14} bytes  group {:<20} attrs {:#x}", p.name, p.size, p.group, p.attrs);
    }
    Ok(())
}

pub fn super_unpack(ctx: &Ctx, image: &Path, only: Vec<String>) -> io::Result<()> {
    let proj = ctx.project()?;
    let path = in_path(&proj, image);
    need(&path)?;
    let raw = raw_image(&proj, &path)?;
    let dir = proj.partition_dir(SUPER_DIR)?;
    let only = non_empty(only);
    let outs = with_bar(|bar| lp::unpack(&raw, &dir, only.as_deref(), bar))?;
    if outs.is_empty() {
        println!("no partitions with data were written");
    }
    for o in outs {
        println!("wrote {}", o.display());
    }
    Ok(())
}

/// Builds super.img from `<project>/super/<name>.img` (all .img there when no names are given),
/// using the project's config/dynamic_partitions.conf.
pub fn super_repack(ctx: &Ctx, partitions: Vec<String>) -> io::Result<()> {
    let proj = ctx.project()?;
    let dynp = DynamicPartitions::load(&proj.config().join(DYN_FILE))?;
    let src = proj.partition_dir(SUPER_DIR)?;
    let mut parts: Vec<(String, PathBuf)> = if partitions.is_empty() {
        let mut found = Vec::new();
        for entry in fs::read_dir(&src)? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "img") && path.is_file() {
                found.push((partition_name(&file_name(&path)?).to_string(), path));
            }
        }
        found
    } else {
        partitions
            .iter()
            .map(|n| {
                validate_name(n)?;
                let path = src.join(format!("{n}.img"));
                need(&path)?;
                Ok((n.clone(), path))
            })
            .collect::<io::Result<_>>()?
    };
    if parts.is_empty() {
        return Err(io::Error::new(ErrorKind::NotFound, format!("no partition images in {}", src.display())));
    }
    parts.sort_by(|a, b| a.0.cmp(&b.0));
    let ab = dynp.active_slot.is_some();
    let spec = lp::RepackSpec {
        super_size: dynp.super_size,
        metadata_size: METADATA_SIZE,
        metadata_slots: if ab { 3 } else { 2 },
        group_name: dynp.group_table.clone(),
        group_size: dynp.group_table_size,
        active_slot: dynp.active_slot,
        virtual_ab: ab,
        readonly: false,
        partitions: parts,
    };
    let out = proj.output().join("super.img");
    with_bar(|bar| lp::repack(&spec, &out, bar))?;
    println!("wrote {}", out.display());
    Ok(())
}

// ---- boot ----------------------------------------------------------------------------------

pub fn boot_unpack(ctx: &Ctx, image: &Path) -> io::Result<()> {
    let proj = ctx.project()?;
    let path = in_path(&proj, image);
    need(&path)?;
    let dir = part_dir(&proj, &partition_name(&file_name(&path)?))?;
    let info = with_bar(|bar| bootimg::unpack(&path, &dir, bar))?;
    print_boot(&info);
    println!("wrote {}", dir.display());
    Ok(())
}

/// Repacks `<project>/<dir>` (or an absolute folder) into `output/<dir name>.img`.
pub fn boot_repack(ctx: &Ctx, dir: &Path) -> io::Result<()> {
    let proj = ctx.project()?;
    let folder = if dir.is_absolute() { dir.to_path_buf() } else { proj.dir.join(dir) };
    need(&folder)?;
    let name = file_name(&folder)?;
    let out = proj.output().join(format!("{name}.img"));
    let info = with_bar(|bar| bootimg::repack(&folder, &out, bar))?;
    print_boot(&info);
    if info.avb_footer_dropped {
        eprintln!("warning: AVB footer was not rebuilt; re-sign the image before flashing a locked device");
    }
    println!("wrote {}", out.display());
    Ok(())
}

// ---- filesystem images ---------------------------------------------------------------------

pub fn unpack_image(ctx: &Ctx, image: &Path) -> io::Result<()> {
    let proj = ctx.project()?;
    let path = in_path(&proj, image);
    need(&path)?;
    let raw = raw_image(&proj, &path)?;
    let part = partition_name(&file_name(&path)?);
    let dir = part_dir(&proj, &part)?;
    let cfg = dir.join("config");
    let report = if ext4::is_ext4(&raw) {
        with_bar(|bar| ext4::extract(&raw, &part, &dir, &cfg, bar))?
    } else if erofs::is_erofs(&raw) {
        with_bar(|bar| erofs::extract(&raw, &part, &dir, &cfg, bar))?
    } else if has_magic(&raw, 1024, F2FS_MAGIC)? {
        return Err(io::Error::new(ErrorKind::Unsupported, "f2fs is not supported yet (needs an external tool)"));
    } else if has_magic(&raw, 0, b"ANDROID!")? || has_magic(&raw, 0, b"VNDRBOOT")? {
        return Err(invalid("this is a boot image: use `boot unpack`"));
    } else if has_magic(&raw, SUPER_GEOMETRY_OFFSET, SUPER_MAGIC)? {
        return Err(invalid("this is a super image: use `super unpack`"));
    } else {
        return Err(invalid("unknown image: not ext4, erofs or f2fs"));
    };
    print_report(&report);
    println!("wrote {}", dir.display());
    Ok(())
}

// ---- sparse and sparsechunk ----------------------------------------------------------------

pub fn sparse_to_raw(ctx: &Ctx, input: &Path, out: Option<&Path>) -> io::Result<()> {
    let (src, dst) = io_pair(ctx, input, out, ".raw")?;
    with_bar(|bar| sparse::sparse_to_raw(&src, &dst, bar))?;
    println!("wrote {}", dst.display());
    Ok(())
}

pub fn sparse_to_sparse(ctx: &Ctx, input: &Path, out: Option<&Path>) -> io::Result<()> {
    let (src, dst) = io_pair(ctx, input, out, ".sparse")?;
    with_bar(|bar| sparse::raw_to_sparse(&src, &dst, bar))?;
    println!("wrote {}", dst.display());
    Ok(())
}

/// Merges sparsechunk pieces, in the order given, into one raw image.
pub fn chunks_merge(ctx: &Ctx, files: &[PathBuf], out: Option<&Path>) -> io::Result<()> {
    let proj = ctx.project()?;
    let paths: Vec<PathBuf> = files.iter().map(|f| in_path(&proj, f)).collect();
    let first = paths.first().ok_or_else(|| invalid("give the sparsechunk files in order"))?;
    for p in &paths {
        need(p)?;
    }
    let name = file_name(first)?;
    let default = chunk_base(&name).map_or_else(|| format!("{name}.raw"), str::to_string);
    let dst = out_path(&proj, out, &default);
    paths.iter().try_for_each(|p| distinct(p, &dst))?;
    with_bar(|bar| sparsechunk::chunks_to_raw(&paths, &dst, bar))?;
    println!("wrote {}", dst.display());
    Ok(())
}

/// Splits a raw image into `output/<name>.0`, `.1`, ... of at most `chunk_mib` MiB each.
pub fn chunks_split(ctx: &Ctx, image: &Path, chunk_mib: u64) -> io::Result<()> {
    let proj = ctx.project()?;
    let path = in_path(&proj, image);
    need(&path)?;
    let max = chunk_mib.checked_mul(1 << 20).filter(|&n| n > 0).ok_or_else(|| invalid("--chunk-mib must be 1 or more"))?;
    let name = file_name(&path)?;
    let pieces = with_bar(|bar| sparsechunk::raw_to_chunks(&path, &proj.output(), &name, max, bar))?;
    for p in pieces {
        println!("wrote {}", p.display());
    }
    Ok(())
}

// ---- sdat ----------------------------------------------------------------------------------

pub fn sdat_to_raw(ctx: &Ctx, dat: &Path, out: Option<&Path>) -> io::Result<()> {
    let proj = ctx.project()?;
    let path = in_path(&proj, dat);
    need(&path)?;
    let name = file_name(&path)?;
    let prefix = sdat_prefix(&name).ok_or_else(|| invalid(format!("{name}: not a .dat or .dat.br file")))?;
    let list = path.parent().unwrap_or(Path::new(".")).join(format!("{prefix}.transfer.list"));
    need(&list)?;
    let dst = out_path(&proj, out, &format!("{prefix}.img"));
    distinct(&path, &dst)?;
    with_bar(|bar| sdat::sdat_to_raw(&list, &path, &dst, bar))?;
    println!("wrote {}", dst.display());
    Ok(())
}

pub fn sdat_from_raw(ctx: &Ctx, image: &Path, name: Option<String>, brotli: Option<u32>, version: u32) -> io::Result<()> {
    let proj = ctx.project()?;
    let path = in_path(&proj, image);
    need(&path)?;
    if brotli.is_some_and(|q| q > 11) {
        return Err(invalid("--brotli must be 0-11"));
    }
    let name = match name {
        Some(n) => n,
        None => partition_name(&file_name(&path)?),
    };
    validate_name(&name)?;
    with_bar(|bar| sdat::raw_to_sdat(&path, &proj.output(), &name, version, brotli, bar))?;
    let ext = if brotli.is_some() { ".br" } else { "" };
    println!("wrote {name}.new.dat{ext} and {name}.transfer.list to {}", proj.output().display());
    Ok(())
}

// ---- zstd ----------------------------------------------------------------------------------

pub fn zstd_compress(ctx: &Ctx, file: &Path, level: Option<i32>) -> io::Result<()> {
    let (src, dst) = io_pair(ctx, file, None, ".zst")?;
    if level.is_some() {
        // core/zstd_tools.rs: ruzstd only has its fastest encoder, so the level is not used yet.
        eprintln!("note: --level is not used yet; the zstd encoder runs at one fixed speed");
    }
    with_bar(|bar| zstd_tools::compress(&src, &dst, level.unwrap_or(3), bar))?;
    println!("wrote {}", dst.display());
    Ok(())
}

pub fn zstd_decompress(ctx: &Ctx, file: &Path) -> io::Result<()> {
    let proj = ctx.project()?;
    let path = in_path(&proj, file);
    need(&path)?;
    let dst = out_path(&proj, None, &zstd_out_name(&file_name(&path)?));
    distinct(&path, &dst)?;
    with_bar(|bar| zstd_tools::decompress(&path, &dst, bar))?;
    println!("wrote {}", dst.display());
    Ok(())
}

// ---- info ----------------------------------------------------------------------------------

pub fn info(ctx: &Ctx, image: &Path) -> io::Result<()> {
    let proj = ctx.project()?;
    let path = in_path(&proj, image);
    need(&path)?;
    println!("file: {}", path.display());
    let name = file_name(&path)?;
    if sparse::is_sparse(&path)? {
        let kind = if chunk_base(&name).is_some() {
            "sparsechunk piece (merge with `chunks merge`)"
        } else {
            "sparse image (`sparse to-raw` to inspect)"
        };
        println!("type: {kind}");
        return Ok(());
    }
    if has_magic(&path, 0, b"ANDROID!")? {
        println!("type: boot image (`boot unpack` for details)");
        return Ok(());
    }
    if has_magic(&path, 0, b"VNDRBOOT")? {
        println!("type: vendor_boot image (`boot unpack` for details)");
        return Ok(());
    }
    let zip = has_magic(&path, 0, b"PK\x03\x04")?;
    if zip || has_magic(&path, 0, b"CrAU")? {
        match payload::open(&path) {
            Ok(pl) => {
                println!("type: {}", if zip { "OTA zip (payload.bin)" } else { "payload.bin" });
                let parts = pl.partitions();
                println!("partitions: {}", parts.len());
                for p in parts {
                    println!("  {:<24} {:>14} bytes", p.name, p.size);
                }
            }
            Err(e) if zip => println!("type: zip archive ({e})"),
            Err(e) => return Err(e),
        }
        return Ok(());
    }
    if has_magic(&path, 0, ZSTD)? {
        println!("type: zstd-compressed (`zstd decompress`)");
        return Ok(());
    }
    if has_magic(&path, SUPER_GEOMETRY_OFFSET, SUPER_MAGIC)? {
        let parts = lp::list_partitions(&path)?;
        println!("type: super (liblp), {} partitions", parts.len());
        for p in parts {
            println!("  {:<24} {:>14} bytes  group {}", p.name, p.size, p.group);
        }
        return Ok(());
    }
    if ext4::is_ext4(&path) {
        let i = ext4::info(&path)?;
        println!("type: ext4");
        println!("block size: {}", i.block_size);
        println!("blocks: {} ({} free)", i.blocks_count, i.free_blocks);
        println!("inodes: {}", i.inodes);
        println!("volume name: {}", i.volume_name);
        println!("journal: {}", i.has_journal);
        return Ok(());
    }
    if erofs::is_erofs(&path) {
        let i = erofs::info(&path)?;
        println!("type: erofs");
        println!("block size: {}", i.block_size);
        println!("blocks: {}", i.blocks);
        println!("inodes: {}", i.inos);
        println!("volume name: {}", i.volume_name);
        println!("incompat features: {:#x}", i.feature_incompat);
        return Ok(());
    }
    if has_magic(&path, 1024, F2FS_MAGIC)? {
        println!("type: f2fs (not supported yet: needs an external tool)");
        return Ok(());
    }
    println!("type: unknown");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use romtools_core::project::Workspace;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
            let dir = std::env::temp_dir().join(format!("romtools-cli-{tag}-{}-{nanos}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn ctx(tmp: &TempDir) -> Ctx {
        Ctx { ws: Workspace::open(tmp.0.join("ws")).unwrap(), spec: "auto".into() }
    }

    #[test]
    fn project_and_sparse_round_trip() {
        let tmp = TempDir::new("roundtrip");
        let ctx = ctx(&tmp);
        project_new(&ctx, "rom").unwrap();
        let proj = ctx.project().unwrap();
        let mut raw = vec![0xABu8; 16384];
        raw.extend(vec![0u8; 16384]);
        raw.extend((0..8192).map(|i| (i % 251) as u8));
        fs::write(proj.input().join("system.img"), &raw).unwrap();

        sparse_to_sparse(&ctx, Path::new("system.img"), None).unwrap();
        let sparse_path = proj.output().join("system.img.sparse");
        assert!(sparse::is_sparse(&sparse_path).unwrap());

        sparse_to_raw(&ctx, &sparse_path, None).unwrap();
        let back = proj.output().join("system.img.sparse.raw");
        assert_eq!(fs::read(&back).unwrap(), raw);

        // Writing over the input is refused.
        let err = sparse_to_raw(&ctx, &sparse_path, Some(sparse_path.as_path())).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidInput);
    }

    #[test]
    fn f2fs_is_reported_as_unsupported() {
        let tmp = TempDir::new("f2fs");
        let ctx = ctx(&tmp);
        project_new(&ctx, "rom").unwrap();
        let proj = ctx.project().unwrap();
        let mut img = vec![0u8; 4096];
        img[1024..1028].copy_from_slice(F2FS_MAGIC);
        fs::write(proj.input().join("data.img"), &img).unwrap();
        let err = unpack_image(&ctx, Path::new("data.img")).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Unsupported);
    }
}
