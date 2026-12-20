//! Header sniffing for the Workspace list (shape.md A5: header first, names only where no header exists).
use romtools_core::{bootimg, erofs, ext4, lp, payload, sparse};
use std::fs::File;
use std::io::Read;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Zip,
    Payload,
    Super,
    Sparse,      // sparse, inner type unknown
    SparseSuper, // sparse with LP metadata inside
    SparseFs,    // sparse with ext4/erofs inside
    Ext4,
    Erofs,
    F2fs,
    DatBr, // *.new.dat.br or *.new.dat (+ transfer.list)
    TransferList,
    Chunk,
    Zstd,
    Boot,
    PartDir,
    BootDir,
    Unknown,
}

impl Kind {
    pub fn badge(self) -> &'static str {
        match self {
            Kind::Zip => "zip",
            Kind::Payload => "payload",
            Kind::Super => "super",
            Kind::Sparse | Kind::SparseFs => "sparse",
            Kind::SparseSuper => "sparse super",
            Kind::Ext4 => "ext4",
            Kind::Erofs => "erofs",
            Kind::F2fs => "f2fs",
            Kind::DatBr => "dat.br",
            Kind::TransferList => "list",
            Kind::Chunk => "chunk",
            Kind::Zstd => "zst",
            Kind::Boot => "boot",
            Kind::PartDir => "folder",
            Kind::BootDir => "boot dir",
            Kind::Unknown => "unknown",
        }
    }
    /// A plain raw image that byte-level containers can wrap.
    pub fn is_raw_image(self) -> bool {
        matches!(self, Kind::Super | Kind::Ext4 | Kind::Erofs | Kind::F2fs)
    }
}

fn u16le(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]) as u32)
}
fn u32le(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

const LP_GEOMETRY_MAGIC: u32 = 0x616c_4467; // at byte 4096 of a raw super
const F2FS_MAGIC: u32 = 0xF2F5_2010; // at byte 1024
const EXT4_MAGIC_OFF: usize = 0x438;
const EROFS_MAGIC: u32 = 0xE0F5_E1E2;

/// `name.img_sparsechunk.12` / `super_sparsechunk.0`
pub fn chunk_base(name: &str) -> Option<&str> {
    let (base, n) = name.rsplit_once('.')?;
    (base.ends_with("sparsechunk") && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(base)
}

pub fn sniff(path: &Path) -> Kind {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name.ends_with(".new.dat.br") || name.ends_with(".new.dat") {
        return Kind::DatBr;
    }
    if name.ends_with(".transfer.list") {
        return Kind::TransferList;
    }
    if chunk_base(name).is_some() {
        return Kind::Chunk;
    }
    let mut buf = vec![0u8; 8192];
    let n = File::open(path).and_then(|mut f| read_full(&mut f, &mut buf)).unwrap_or(0);
    let b = &buf[..n];
    match b.get(..8) {
        Some(m) if m.starts_with(b"CrAU") => return Kind::Payload,
        Some(m) if m.starts_with(b"PK\x03\x04") => return Kind::Zip,
        Some(m) if m == b"ANDROID!" || m == b"VNDRBOOT" => return Kind::Boot,
        Some(m) if m.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]) => return Kind::Zstd,
        _ => {}
    }
    if sparse::is_sparse(path).unwrap_or(false) {
        // First chunk RAW (0xCAC1) holds the first blocks of the inner image: peek its headers.
        let (fh, ch) = (u16le(b, 8) as usize, u16le(b, 10) as usize);
        if u16le(b, fh) == 0xCAC1 {
            let inner = &b[(fh + ch).min(b.len())..];
            if u32le(inner, 4096) == LP_GEOMETRY_MAGIC {
                return Kind::SparseSuper;
            }
            if u16le(inner, EXT4_MAGIC_OFF) == 0xEF53 || u32le(inner, 1024) == EROFS_MAGIC {
                return Kind::SparseFs;
            }
        }
        return Kind::Sparse;
    }
    if u32le(b, 4096) == LP_GEOMETRY_MAGIC {
        return Kind::Super;
    }
    if ext4::is_ext4(path) {
        return Kind::Ext4;
    }
    if erofs::is_erofs(path) {
        return Kind::Erofs;
    }
    if u32le(b, 1024) == F2FS_MAGIC {
        return Kind::F2fs;
    }
    Kind::Unknown
}

fn read_full(f: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

pub fn size_str(n: u64) -> String {
    const U: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    format!("{v:.2} {}", U[i])
}

/// Exact bytes with thin-space groups: `3 671 851 008 B`.
pub fn bytes_exact(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('\u{2009}');
        }
        out.push(c);
    }
    out + " B"
}

/// Detail-pane facts. Cheap reads only: payload zips are not opened here (a deflated payload.bin would be extracted).
pub fn facts(path: &Path, kind: Kind) -> String {
    let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut lines = vec![path.display().to_string()];
    if !matches!(kind, Kind::PartDir | Kind::BootDir) {
        lines.push(format!("{} · {}", size_str(len), bytes_exact(len)));
    }
    match kind {
        Kind::Payload => match payload::open(path) {
            Ok(p) => {
                let parts = p.partitions();
                let total: u64 = parts.iter().map(|x| x.size).sum();
                lines.push(format!("{} partitions · {} unpacked", parts.len(), size_str(total)));
                lines.push(parts.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(" "));
            }
            Err(e) => lines.push(format!("cannot read payload: {e}")),
        },
        Kind::Zip => lines.push("OTA zip · partitions are listed when you open Unpack selected".into()),
        Kind::Super => match lp::list_partitions(path) {
            Ok(parts) => {
                let total: u64 = parts.iter().map(|x| x.size).sum();
                lines.push(format!("{} partitions · {} used", parts.len(), size_str(total)));
                for p in parts {
                    lines.push(format!("{:<20} {:>12}  {}", p.name, size_str(p.size), p.group));
                }
            }
            Err(e) => lines.push(format!("cannot read LP metadata: {e}")),
        },
        Kind::Ext4 => {
            if let Ok(i) = ext4::info(path) {
                lines.push(format!(
                    "ext4 · block {} · {} blocks ({} free) · {} inodes · journal {}",
                    i.block_size,
                    i.blocks_count,
                    i.free_blocks,
                    i.inodes,
                    if i.has_journal { "yes" } else { "no" }
                ));
                if !i.volume_name.is_empty() {
                    lines.push(format!("volume {}", i.volume_name));
                }
            }
        }
        Kind::Erofs => {
            if let Ok(i) = erofs::info(path) {
                lines.push(format!("erofs · block {} · {} blocks · {} inodes", i.block_size, i.blocks, i.inos));
                if !i.volume_name.is_empty() {
                    lines.push(format!("volume {}", i.volume_name));
                }
            }
        }
        Kind::Sparse | Kind::SparseSuper | Kind::SparseFs => {
            let mut h = [0u8; 28];
            if File::open(path).and_then(|mut f| f.read_exact(&mut h)).is_ok() {
                let raw = u32le(&h, 12) as u64 * u32le(&h, 16) as u64;
                lines.push(format!("Android sparse · {} raw · {} chunks", size_str(raw), u32le(&h, 20)));
            }
            if kind == Kind::SparseFs {
                lines.push("Filesystem inside: convert to raw first, then unpack".into());
            }
        }
        Kind::Boot => {
            let mut h = [0u8; 48];
            if File::open(path).and_then(|mut f| f.read_exact(&mut h)).is_ok() {
                if &h[..8] == b"VNDRBOOT" {
                    lines.push(format!("vendor_boot · header v{} · page {}", u32le(&h, 8), u32le(&h, 12)));
                } else {
                    let v = u32le(&h, 40);
                    let page = if v >= 3 { 4096 } else { u32le(&h, 36) };
                    lines.push(format!("boot · header v{v} · page {page}"));
                }
            }
        }
        Kind::BootDir => {
            if let Ok(t) = std::fs::read_to_string(path.join(bootimg::INFO_FILE)) {
                lines.extend(t.lines().take(8).map(str::to_string));
            }
        }
        Kind::PartDir => lines.push("Extracted partition folder · metadata in config/".into()),
        Kind::Unknown => {
            let mut h = [0u8; 16];
            let n = File::open(path).and_then(|mut f| f.read(&mut h)).unwrap_or(0);
            lines.push(format!(
                "Unknown type · header {}",
                h[..n].iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
            ));
            lines.push("Choose an operation manually from the tool pages.".into());
        }
        _ => {}
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formats() {
        assert_eq!(size_str(512), "512 B");
        assert_eq!(size_str(3 * 1024 * 1024 * 1024 + 450 * 1024 * 1024), "3.44 GiB");
        assert_eq!(bytes_exact(3671851008), "3\u{2009}671\u{2009}851\u{2009}008 B");
        assert_eq!(chunk_base("super.img_sparsechunk.12"), Some("super.img_sparsechunk"));
        assert_eq!(chunk_base("super.img"), None);
    }
}
