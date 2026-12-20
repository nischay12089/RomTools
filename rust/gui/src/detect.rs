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
    /// Short type shown in the file list (copy.md §4 "Badge").
    pub fn short(self, name: &str) -> &'static str {
        match self {
            Kind::Zip => "OTA zip",
            Kind::Payload => "payload",
            Kind::Super | Kind::SparseSuper => "super",
            Kind::Sparse | Kind::SparseFs => "sparse",
            Kind::Ext4 => "ext4",
            Kind::Erofs => "erofs",
            Kind::F2fs => "f2fs",
            Kind::DatBr if name.ends_with(".br") => "dat.br",
            Kind::DatBr => "dat",
            Kind::TransferList => "list",
            Kind::Chunk => "chunk",
            Kind::Zstd => "zst",
            Kind::Boot => boot_flavour(name).0,
            Kind::PartDir => "folder",
            Kind::BootDir => "boot folder",
            Kind::Unknown => "unrecognized",
        }
    }
    /// Long type for the detail panel.
    pub fn long(self, name: &str) -> String {
        let base = name.split('.').next().unwrap_or(name);
        match self {
            Kind::Zip => "OTA package".into(),
            Kind::Payload => "Payload (payload.bin)".into(),
            Kind::Super => "Super image".into(),
            Kind::SparseSuper => "Super image (sparse)".into(),
            Kind::Sparse | Kind::SparseFs => "Sparse image".into(),
            Kind::Ext4 => "ext4 partition image".into(),
            Kind::Erofs => "EROFS partition image".into(),
            Kind::F2fs => "F2FS partition image".into(),
            Kind::DatBr if name.ends_with(".br") => format!("Brotli dat image ({base}.new.dat.br)"),
            Kind::DatBr => format!("dat image ({base}.new.dat)"),
            Kind::TransferList => "Transfer list".into(),
            Kind::Chunk => format!("Sparse chunk {} of a set", name.rsplit('.').next().unwrap_or("0")),
            Kind::Zstd => "Zstandard-compressed file".into(),
            Kind::Boot => boot_flavour(name).1.into(),
            Kind::PartDir => "Unpacked partition folder".into(),
            Kind::BootDir => "Unpacked boot image".into(),
            Kind::Unknown => "Unrecognized file".into(),
        }
    }
    /// One-line note under the type, or empty.
    pub fn note(self, name: &str) -> String {
        let base = name.split('.').next().unwrap_or(name);
        match self {
            Kind::Zip => "Contains payload.bin.".into(),
            Kind::Super => "Holds system, vendor, product and the other dynamic partitions.".into(),
            Kind::Sparse | Kind::SparseFs => "Convert to a normal image to unpack or edit it.".into(),
            Kind::Erofs => "Read-only by design. Unpack to edit, then repack.".into(),
            Kind::DatBr => format!("Needs {base}.transfer.list next to it."),
            Kind::TransferList => format!("Goes with {base}.new.dat.br. Select that file instead."),
            Kind::Chunk => "Select chunk .0 to join the whole set.".into(),
            Kind::PartDir => "Edit files here, then repack.".into(),
            Kind::BootDir => "Kernel, ramdisk and dtb. Edit, then repack.".into(),
            Kind::Unknown => "RomTools can't tell what this is. You can still compress it with zstd.".into(),
            _ => String::new(),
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

fn boot_flavour(name: &str) -> (&'static str, &'static str) {
    let n = name.to_ascii_lowercase();
    if n.contains("vendor_boot") {
        ("vendor_boot", "Vendor boot image")
    } else if n.contains("init_boot") {
        ("init_boot", "Init boot image")
    } else if n.contains("recovery") {
        ("recovery", "Recovery image")
    } else {
        ("boot", "Boot image")
    }
}

/// Human size: 1 decimal, ".0" dropped, KB/MB/GB (1024 steps): "64 KB", "1.2 GB".
pub fn human(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    let s = format!("{v:.1}");
    format!("{} {}", s.strip_suffix(".0").unwrap_or(&s), U[i])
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
pub fn file_info(path: &Path, kind: Kind) -> String {
    let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut lines = vec![];
    if !matches!(kind, Kind::PartDir | Kind::BootDir) {
        lines.push(bytes_exact(len));
    }
    match kind {
        Kind::Payload => match payload::open(path) {
            Ok(p) => {
                let parts = p.partitions();
                let total: u64 = parts.iter().map(|x| x.size).sum();
                lines.push(format!("{} partitions · {} unpacked", parts.len(), human(total)));
                lines.push(parts.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(" "));
            }
            Err(e) => lines.push(format!("cannot read payload: {e}")),
        },
        Kind::Zip => lines.push("Partitions are listed when you pick partitions".into()),
        Kind::Super => match lp::list_partitions(path) {
            Ok(parts) => {
                let total: u64 = parts.iter().map(|x| x.size).sum();
                lines.push(format!("{} partitions · {} used", parts.len(), human(total)));
                for p in parts {
                    lines.push(format!("{:<20} {:>12}  {}", p.name, human(p.size), p.group));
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
                lines.push(format!("Android sparse · {} raw · {} chunks", human(raw), u32le(&h, 20)));
            }
            if kind == Kind::SparseFs {
                lines.push("Filesystem inside: expand first, then unpack".into());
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
        Kind::PartDir => lines.push("Permissions and SELinux labels are in config/".into()),
        Kind::Unknown => {
            let mut h = [0u8; 16];
            let n = File::open(path).and_then(|mut f| f.read(&mut h)).unwrap_or(0);
            lines.push(format!(
                "Header bytes {}",
                h[..n].iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
            ));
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
        assert_eq!(human(512), "512 B");
        assert_eq!(human(64 * 1024), "64 KB");
        assert_eq!(human(3 * 1024 * 1024 * 1024 + 450 * 1024 * 1024), "3.4 GB");
        assert_eq!(bytes_exact(3671851008), "3\u{2009}671\u{2009}851\u{2009}008 B");
        assert_eq!(chunk_base("super.img_sparsechunk.12"), Some("super.img_sparsechunk"));
        assert_eq!(chunk_base("super.img"), None);
    }
}
