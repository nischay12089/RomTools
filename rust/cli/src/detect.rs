//! Image sniffing, and the "make it raw" step that filesystem and super commands run first.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use romtools_core::progress::Progress;
use romtools_core::{sdat, sparse, sparsechunk, zstd_tools};

use crate::ctx::{distinct, file_name};

pub const ZSTD: &[u8] = &[0x28, 0xB5, 0x2F, 0xFD];
/// f2fs superblock magic 0xF2F52010, little-endian, at offset 1024.
pub const F2FS_MAGIC: &[u8] = &[0x10, 0x20, 0xF5, 0xF2];
/// liblp geometry magic 0x616C4467, little-endian, at offset 4096.
pub const SUPER_MAGIC: &[u8] = &[0x67, 0x44, 0x6C, 0x61];

pub fn bytes_at(path: &Path, off: u64, len: usize) -> io::Result<Vec<u8>> {
    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(off))?;
    let mut b = Vec::new();
    f.take(len as u64).read_to_end(&mut b)?;
    Ok(b)
}

pub fn has_magic(path: &Path, off: u64, magic: &[u8]) -> io::Result<bool> {
    Ok(bytes_at(path, off, magic.len())?.as_slice() == magic)
}

/// `super.img` for `super.img.3`; None when the name does not end in `.<digits>`.
pub fn chunk_base(name: &str) -> Option<&str> {
    let (base, idx) = name.rsplit_once('.')?;
    (!base.is_empty() && !idx.is_empty() && idx.bytes().all(|b| b.is_ascii_digit())).then_some(base)
}

/// `system` for `system.new.dat.br`, `system.dat` or `system.new.dat`.
pub fn sdat_prefix(name: &str) -> Option<&str> {
    let stem = name.strip_suffix(".br").unwrap_or(name).strip_suffix(".dat")?;
    let prefix = stem.strip_suffix(".new").unwrap_or(stem);
    (!prefix.is_empty()).then_some(prefix)
}

/// `x.img` for `x.img.zst`; a name without the suffix gets `.out` appended.
pub fn zstd_out_name(name: &str) -> String {
    match name.strip_suffix(".zst").or_else(|| name.strip_suffix(".zstd")) {
        Some(stem) if !stem.is_empty() => stem.to_string(),
        _ => format!("{name}.out"),
    }
}

/// Returns a raw image for `input`. Sparse, sparsechunk, zstd and sdat inputs are converted into
/// `out_dir` first. A raw input is returned unchanged.
pub fn ensure_raw(input: &Path, out_dir: &Path, p: &mut dyn Progress) -> io::Result<PathBuf> {
    let name = file_name(input)?;
    let dir = input.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(out_dir)?;

    if let Some(base) = chunk_base(&name) {
        if sparse::is_sparse(input)? {
            let mut parts = Vec::new();
            loop {
                let piece = dir.join(format!("{base}.{}", parts.len()));
                if !piece.is_file() {
                    break;
                }
                parts.push(piece);
            }
            let out = out_dir.join(base);
            distinct(input, &out)?;
            sparsechunk::chunks_to_raw(&parts, &out, p)?;
            return Ok(out);
        }
    }

    if let Some(prefix) = sdat_prefix(&name) {
        let list = dir.join(format!("{prefix}.transfer.list"));
        if !list.is_file() {
            return Err(io::Error::new(ErrorKind::NotFound, format!("transfer list not found: {}", list.display())));
        }
        let out = out_dir.join(format!("{prefix}.img"));
        distinct(input, &out)?;
        sdat::sdat_to_raw(&list, input, &out, p)?;
        return Ok(out);
    }

    if has_magic(input, 0, ZSTD)? {
        let out = out_dir.join(zstd_out_name(&name));
        distinct(input, &out)?;
        zstd_tools::decompress(input, &out, p)?;
        return Ok(out);
    }

    if sparse::is_sparse(input)? {
        let out = out_dir.join(&name);
        distinct(input, &out)?;
        sparse::sparse_to_raw(input, &out, p)?;
        return Ok(out);
    }

    Ok(input.to_path_buf())
}
