//! boot / recovery / init_boot (header v0-v4, "ANDROID!") and vendor_boot (v3/v4, "VNDRBOOT").
//! Byte layout follows AOSP mkbootimg.py. Replaces cfig's bbootimg.jar unpack/pack.
//!
//! `unpack` writes into `out_dir`: `kernel`, `second`, `recovery_dtbo`, `dtb`, `dt` (old qcom
//! dt.img), `bootconfig`, `boot_signature` (only the sections present), each ramdisk raw as
//! `<part>.img` plus extracted to `<part>/` (see `ramdisk`), and `bootinfo.txt` holding every
//! header field `repack` needs. Ramdisk parts: `ramdisk` (boot), `vendor_ramdisk` (vendor v3),
//! `vendor_ramdiskNN` (vendor v4 table entries).

mod ramdisk;
#[cfg(test)]
mod tests;

use crate::progress::{cancelled, Progress};
use std::collections::HashMap;
use std::io;
use std::path::Path;

pub const INFO_FILE: &str = "bootinfo.txt";
const VENDOR_ENTRY_SIZE: usize = 108;
/// Largest boot/vendor_boot image we load into memory.
const MAX_IMAGE: u64 = 512 << 20;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BootInfo {
    pub vendor_boot: bool,
    pub header_version: u32,
    pub page_size: u32,
    /// (part name, compression) per ramdisk in image order. "unknown" = kept raw, not extracted.
    pub ramdisks: Vec<(String, String)>,
    /// The image ended in an AVB footer.
    pub avb_footer: bool,
    /// Repack only: the AVB footer was not rebuilt; the image is zero-padded to the original
    /// partition size and must be re-signed (Tier B) before flashing on a locked/verified device.
    pub avb_footer_dropped: bool,
}

fn bad(m: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, m.into())
}

fn step(p: &mut dyn Progress, label: &str, done: u64, total: u64) -> io::Result<()> {
    if p.step(label, done, total) { Ok(()) } else { Err(cancelled()) }
}

fn align(n: usize, page: usize) -> usize {
    n.div_ceil(page) * page
}

fn rd32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn rd64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}
fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}
fn hex32(v: u64) -> String {
    format!("0x{v:08x}")
}

/// Cursor over the image body; every section starts on a page boundary.
struct Body<'a> {
    img: &'a [u8],
    off: usize,
    page: usize,
}
impl<'a> Body<'a> {
    fn take(&mut self, size: u32) -> io::Result<&'a [u8]> {
        if size == 0 {
            return Ok(&[]);
        }
        let end = self.off.checked_add(size as usize).ok_or_else(|| bad("section runs past the end of the image"))?;
        let s = self.img.get(self.off..end).ok_or_else(|| bad("section runs past the end of the image"))?;
        self.off = align(end, self.page);
        Ok(s)
    }
}

fn check_page(page: u64) -> io::Result<usize> {
    if page.is_power_of_two() && (2048..=1 << 20).contains(&page) {
        Ok(page as usize)
    } else {
        Err(bad(format!("unsupported page size {page}")))
    }
}

/// SHA-1 for the v0-v2 header id (sha2 has no SHA-1; not used for security).
struct Sha1 {
    h: [u32; 5],
    buf: Vec<u8>,
    len: u64,
}
impl Sha1 {
    fn new() -> Self {
        Sha1 { h: [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0], buf: Vec::new(), len: 0 }
    }
    fn block(&mut self, b: &[u8]) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = self.h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
        }
        for (h, v) in self.h.iter_mut().zip([a, b, c, d, e]) {
            *h = h.wrapping_add(v);
        }
    }
    fn update(&mut self, mut d: &[u8]) {
        self.len += d.len() as u64;
        if !self.buf.is_empty() {
            let n = (64 - self.buf.len()).min(d.len());
            self.buf.extend_from_slice(&d[..n]);
            d = &d[n..];
            if self.buf.len() == 64 {
                let b = std::mem::take(&mut self.buf);
                self.block(&b);
            }
        }
        while d.len() >= 64 {
            self.block(&d[..64]);
            d = &d[64..];
        }
        self.buf.extend_from_slice(d);
    }
    fn finish(mut self) -> [u8; 20] {
        let bits = self.len * 8;
        self.update(&[0x80]);
        while self.buf.len() != 56 {
            self.update(&[0]);
        }
        self.update(&bits.to_be_bytes());
        let mut out = [0u8; 20];
        for (o, h) in out.chunks_mut(4).zip(self.h) {
            o.copy_from_slice(&h.to_be_bytes());
        }
        out
    }
}

/// mkbootimg id: for each section its bytes then its u32 size (absent = size 0 only).
fn image_id(sections: &[&[u8]]) -> [u8; 20] {
    let mut s = Sha1::new();
    for d in sections {
        s.update(d);
        s.update(&(d.len() as u32).to_le_bytes());
    }
    s.finish()
}

fn put(kv: &mut Vec<(String, String)>, k: &str, v: impl ToString) {
    kv.push((k.to_string(), v.to_string()));
}

fn os_comment(kv: &mut Vec<(String, String)>, raw: u32) {
    let (v, pl) = (raw >> 11, raw & 0x7ff);
    let txt = format!("{}.{}.{} patch_level={}-{:02}", v >> 14, (v >> 7) & 0x7f, v & 0x7f, 2000 + (pl >> 4), pl & 0xf);
    put(kv, "# os_version", txt);
}

pub fn unpack(img: &Path, out_dir: &Path, p: &mut dyn Progress) -> io::Result<BootInfo> {
    if out_dir.read_dir().is_ok_and(|mut d| d.next().is_some()) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{} is not empty", out_dir.display())));
    }
    step(p, "Reading boot image", 0, 1)?;
    // Check magic and size before reading: picking a multi-GB image by mistake must not load it.
    let mut magic = [0u8; 8];
    let mut f = std::fs::File::open(img)?;
    let n = io::Read::read(&mut f, &mut magic)?;
    if n < 8 || !(&magic == b"ANDROID!" || &magic == b"VNDRBOOT") {
        return Err(bad("not a boot or vendor_boot image (no ANDROID!/VNDRBOOT magic)"));
    }
    if f.metadata()?.len() > MAX_IMAGE {
        return Err(bad(format!("{} is larger than {} MiB; not a boot image", img.display(), MAX_IMAGE >> 20)));
    }
    drop(f);
    let data = std::fs::read(img)?;
    let mut info = BootInfo::default();
    let mut kv = Vec::new();
    let mut files: Vec<(&str, &[u8])> = Vec::new();
    let mut rds: Vec<(String, &[u8])> = Vec::new();

    if data.starts_with(b"ANDROID!") {
        if data.len() < 2048 {
            return Err(bad("boot image header truncated"));
        }
        put(&mut kv, "type", "boot");
        let raw_ver = rd32(&data, 40);
        if raw_ver == 3 || raw_ver == 4 {
            if data.len() < 4096 {
                return Err(bad("boot image header truncated"));
            }
            info.header_version = raw_ver;
            info.page_size = 4096;
            put(&mut kv, "header_version", raw_ver);
            put(&mut kv, "header_size", rd32(&data, 20));
            put(&mut kv, "os_version", hex32(rd32(&data, 16) as u64));
            os_comment(&mut kv, rd32(&data, 16));
            put(&mut kv, "cmdline", cstr(&data[44..1580]));
            let mut b = Body { img: &data, off: 4096, page: 4096 };
            files.push(("kernel", b.take(rd32(&data, 8))?));
            rds.push(("ramdisk".into(), b.take(rd32(&data, 12))?));
            if raw_ver == 4 {
                files.push(("boot_signature", b.take(rd32(&data, 1580))?));
            }
        } else {
            // v0 images from old qcom mkbootimg keep dt.img's size where the version now lives.
            let (ver, dt_size) = if raw_ver <= 2 { (raw_ver, 0) } else { (0, raw_ver) };
            let page = check_page(rd32(&data, 36) as u64)?;
            info.header_version = ver;
            info.page_size = page as u32;
            put(&mut kv, "header_version", ver);
            put(&mut kv, "page_size", page);
            for (k, o) in [("kernel_addr", 12), ("ramdisk_addr", 20), ("second_addr", 28), ("tags_addr", 32)] {
                put(&mut kv, k, hex32(rd32(&data, o) as u64));
            }
            put(&mut kv, "os_version", hex32(rd32(&data, 44) as u64));
            os_comment(&mut kv, rd32(&data, 44));
            put(&mut kv, "board", cstr(&data[48..64]));
            put(&mut kv, "cmdline", cstr(&data[64..576]));
            put(&mut kv, "extra_cmdline", cstr(&data[608..1632]));
            if ver > 0 {
                put(&mut kv, "header_size", rd32(&data, 1644));
            }
            if ver > 1 {
                put(&mut kv, "dtb_addr", hex32(rd64(&data, 1652)));
            }
            let mut b = Body { img: &data, off: page, page };
            files.push(("kernel", b.take(rd32(&data, 8))?));
            rds.push(("ramdisk".into(), b.take(rd32(&data, 16))?));
            files.push(("second", b.take(rd32(&data, 24))?));
            files.push(("dt", b.take(dt_size)?));
            if ver > 0 {
                files.push(("recovery_dtbo", b.take(rd32(&data, 1632))?));
            }
            if ver > 1 {
                files.push(("dtb", b.take(rd32(&data, 1648))?));
            }
        }
    } else if data.starts_with(b"VNDRBOOT") {
        if data.len() < 2128 {
            return Err(bad("vendor_boot header truncated"));
        }
        let ver = rd32(&data, 8);
        if ver != 3 && ver != 4 {
            return Err(bad(format!("unsupported vendor_boot header version {ver}")));
        }
        let page = check_page(rd32(&data, 12) as u64)?;
        let header_size = rd32(&data, 2096);
        info.vendor_boot = true;
        info.header_version = ver;
        info.page_size = page as u32;
        put(&mut kv, "type", "vendor_boot");
        put(&mut kv, "header_version", ver);
        put(&mut kv, "page_size", page);
        put(&mut kv, "header_size", header_size);
        for (k, o) in [("kernel_addr", 16), ("ramdisk_addr", 20), ("tags_addr", 2076)] {
            put(&mut kv, k, hex32(rd32(&data, o) as u64));
        }
        put(&mut kv, "dtb_addr", hex32(rd64(&data, 2104)));
        put(&mut kv, "board", cstr(&data[2080..2096]));
        put(&mut kv, "cmdline", cstr(&data[28..2076]));
        let mut b = Body { img: &data, off: align((header_size as usize).max(2112), page), page };
        let vr = b.take(rd32(&data, 24))?;
        files.push(("dtb", b.take(rd32(&data, 2100))?));
        if ver == 3 {
            rds.push(("vendor_ramdisk".into(), vr));
        } else {
            let table = b.take(rd32(&data, 2112))?;
            files.push(("bootconfig", b.take(rd32(&data, 2124))?));
            let (n, esz) = (rd32(&data, 2116) as usize, rd32(&data, 2120) as usize);
            if esz < VENDOR_ENTRY_SIZE || n.checked_mul(esz).is_none_or(|t| t > table.len()) {
                return Err(bad("vendor ramdisk table truncated"));
            }
            for i in 0..n {
                let e = &table[i * esz..];
                let (size, off) = (rd32(e, 0) as usize, rd32(e, 4) as usize);
                let part = format!("vendor_ramdisk{i:02}");
                let slice = off
                    .checked_add(size)
                    .and_then(|end| vr.get(off..end))
                    .ok_or_else(|| bad("vendor ramdisk entry out of range"))?;
                put(&mut kv, &format!("{part}_type"), rd32(e, 8));
                put(&mut kv, &format!("{part}_name"), cstr(&e[12..44]));
                let ids: Vec<String> = (0..16).map(|j| hex32(rd32(e, 44 + j * 4) as u64)).collect();
                put(&mut kv, &format!("{part}_board_id"), ids.join(","));
                rds.push((part, slice));
            }
        }
    } else {
        return Err(bad("not a boot or vendor_boot image (no ANDROID!/VNDRBOOT magic)"));
    }

    let len = data.len();
    if len >= 64 && &data[len - 64..len - 60] == b"AVBf" {
        info.avb_footer = true;
        put(&mut kv, "avb_partition_size", len);
    }

    std::fs::create_dir_all(out_dir)?;
    for (name, bytes) in files.iter().filter(|(_, b)| !b.is_empty()) {
        std::fs::write(out_dir.join(name), bytes)?;
    }
    let names: Vec<&str> = rds.iter().map(|(n, _)| n.as_str()).collect();
    put(&mut kv, "ramdisks", names.join(","));
    for (i, (part, raw)) in rds.iter().enumerate() {
        step(p, &format!("Extracting {part}"), i as u64, rds.len() as u64)?;
        std::fs::write(out_dir.join(format!("{part}.img")), raw)?;
        let comp = match ramdisk::unpack(raw, out_dir, part)? {
            Ok((comp, sha)) => {
                put(&mut kv, &format!("{part}_sha256"), sha);
                comp
            }
            Err(why) => {
                put(&mut kv, &format!("# {part}_not_extracted"), why);
                "unknown"
            }
        };
        put(&mut kv, &format!("{part}_compression"), comp);
        info.ramdisks.push((part.clone(), comp.into()));
    }
    let text: String = kv.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    std::fs::write(out_dir.join(INFO_FILE), text)?;
    step(p, "Unpacked", 1, 1)?;
    Ok(info)
}

fn pad_into(out: &mut Vec<u8>, d: &[u8], page: usize) {
    out.extend_from_slice(d);
    out.resize(align(out.len(), page), 0);
}

fn len32(d: &[u8]) -> io::Result<u32> {
    u32::try_from(d.len()).map_err(|_| bad("section larger than 4 GiB"))
}

fn w32(h: &mut [u8], o: usize, v: u32) {
    h[o..o + 4].copy_from_slice(&v.to_le_bytes());
}
fn w64(h: &mut [u8], o: usize, v: u64) {
    h[o..o + 8].copy_from_slice(&v.to_le_bytes());
}
fn wstr(h: &mut [u8], o: usize, size: usize, s: &str) -> io::Result<()> {
    if s.len() > size {
        return Err(bad(format!("{INFO_FILE}: value longer than {size} bytes: {s}")));
    }
    h[o..o + s.len()].copy_from_slice(s.as_bytes());
    Ok(())
}

fn parse_num(v: &str) -> Option<u64> {
    match v.strip_prefix("0x") {
        Some(h) => u64::from_str_radix(h, 16).ok(),
        None => v.parse().ok(),
    }
}

pub fn repack(unpacked_dir: &Path, out_img: &Path, p: &mut dyn Progress) -> io::Result<BootInfo> {
    let dir = unpacked_dir;
    let text = std::fs::read_to_string(dir.join(INFO_FILE))?;
    let kv: HashMap<&str, &str> =
        text.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('=')).collect();
    let s = |k: &str| kv.get(k).copied().ok_or_else(|| bad(format!("{INFO_FILE}: missing {k}")));
    let n = |k: &str| s(k).and_then(|v| parse_num(v).ok_or_else(|| bad(format!("{INFO_FILE}: bad number {k}={v}"))));
    let n32 = |k: &str| n(k).and_then(|v| u32::try_from(v).map_err(|_| bad(format!("{INFO_FILE}: {k} too large"))));
    let f = |name: &str| match std::fs::read(dir.join(name)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        r => r,
    };

    let mut info = BootInfo { header_version: n32("header_version")?, ..Default::default() };
    let parts: Vec<&str> = s("ramdisks")?.split(',').filter(|x| !x.is_empty()).collect();
    let mut rds = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        step(p, &format!("Packing {part}"), i as u64, parts.len() as u64)?;
        let comp = s(&format!("{part}_compression"))?;
        let sha = kv.get(format!("{part}_sha256").as_str()).copied().unwrap_or("");
        rds.push(ramdisk::pack(dir, part, comp, sha)?);
        info.ramdisks.push((part.to_string(), comp.to_string()));
    }
    step(p, "Writing image", 0, 1)?;
    let ver = info.header_version;
    let mut out;
    match s("type")? {
        "boot" if ver == 3 || ver == 4 => {
            info.page_size = 4096;
            let (kernel, sig) = (f("kernel")?, f("boot_signature")?);
            let ramdisk = rds.concat();
            out = vec![0u8; 4096];
            out[..8].copy_from_slice(b"ANDROID!");
            w32(&mut out, 8, len32(&kernel)?);
            w32(&mut out, 12, len32(&ramdisk)?);
            w32(&mut out, 16, n32("os_version")?);
            w32(&mut out, 20, n32("header_size")?);
            w32(&mut out, 40, ver);
            wstr(&mut out, 44, 1536, s("cmdline")?)?;
            if ver == 4 {
                w32(&mut out, 1580, len32(&sig)?);
            }
            pad_into(&mut out, &kernel, 4096);
            pad_into(&mut out, &ramdisk, 4096);
            if ver == 4 {
                pad_into(&mut out, &sig, 4096);
            }
        }
        "boot" if ver <= 2 => {
            let page = check_page(n("page_size")?)?;
            info.page_size = page as u32;
            let [kernel, second, dt, rdtbo, dtb] = ["kernel", "second", "dt", "recovery_dtbo", "dtb"].map(f);
            let (kernel, second, dt, rdtbo, dtb) = (kernel?, second?, dt?, rdtbo?, dtb?);
            let ramdisk = rds.concat();
            out = vec![0u8; page];
            out[..8].copy_from_slice(b"ANDROID!");
            w32(&mut out, 8, len32(&kernel)?);
            w32(&mut out, 12, n32("kernel_addr")?);
            w32(&mut out, 16, len32(&ramdisk)?);
            w32(&mut out, 20, n32("ramdisk_addr")?);
            w32(&mut out, 24, len32(&second)?);
            w32(&mut out, 28, n32("second_addr")?);
            w32(&mut out, 32, n32("tags_addr")?);
            w32(&mut out, 36, page as u32);
            w32(&mut out, 40, if ver == 0 && !dt.is_empty() { len32(&dt)? } else { ver });
            w32(&mut out, 44, n32("os_version")?);
            wstr(&mut out, 48, 16, s("board")?)?;
            wstr(&mut out, 64, 512, s("cmdline")?)?;
            let mut id: Vec<&[u8]> = vec![&kernel, &ramdisk, &second];
            if !dt.is_empty() {
                id.push(&dt);
            }
            if ver > 0 {
                id.push(&rdtbo);
            }
            if ver > 1 {
                id.push(&dtb);
            }
            out[576..596].copy_from_slice(&image_id(&id));
            wstr(&mut out, 608, 1024, s("extra_cmdline")?)?;
            if ver > 0 {
                let pages = |d: &[u8]| align(d.len(), page);
                let off = if rdtbo.is_empty() { 0 } else { page + pages(&kernel) + pages(&ramdisk) + pages(&second) };
                w32(&mut out, 1632, len32(&rdtbo)?);
                w64(&mut out, 1636, off as u64);
                w32(&mut out, 1644, n32("header_size")?);
            }
            if ver > 1 {
                w32(&mut out, 1648, len32(&dtb)?);
                w64(&mut out, 1652, n("dtb_addr")?);
            }
            for d in [&kernel, &ramdisk, &second, &dt] {
                pad_into(&mut out, d, page);
            }
            if ver > 0 {
                pad_into(&mut out, &rdtbo, page);
            }
            if ver > 1 {
                pad_into(&mut out, &dtb, page);
            }
        }
        "vendor_boot" if ver == 3 || ver == 4 => {
            info.vendor_boot = true;
            let page = check_page(n("page_size")?)?;
            info.page_size = page as u32;
            let header_size = n32("header_size")?;
            let (dtb, bootconfig) = (f("dtb")?, f("bootconfig")?);
            let all = rds.concat();
            out = vec![0u8; align((header_size as usize).max(2128), page)];
            out[..8].copy_from_slice(b"VNDRBOOT");
            w32(&mut out, 8, ver);
            w32(&mut out, 12, page as u32);
            w32(&mut out, 16, n32("kernel_addr")?);
            w32(&mut out, 20, n32("ramdisk_addr")?);
            w32(&mut out, 24, len32(&all)?);
            wstr(&mut out, 28, 2048, s("cmdline")?)?;
            w32(&mut out, 2076, n32("tags_addr")?);
            wstr(&mut out, 2080, 16, s("board")?)?;
            w32(&mut out, 2096, header_size);
            w32(&mut out, 2100, len32(&dtb)?);
            w64(&mut out, 2104, n("dtb_addr")?);
            let mut table = Vec::new();
            if ver == 4 {
                let mut off = 0u32;
                for (part, rd) in parts.iter().zip(&rds) {
                    let mut e = [0u8; VENDOR_ENTRY_SIZE];
                    w32(&mut e, 0, len32(rd)?);
                    w32(&mut e, 4, off);
                    w32(&mut e, 8, n32(&format!("{part}_type"))?);
                    wstr(&mut e, 12, 32, s(&format!("{part}_name"))?)?;
                    for (j, id) in s(&format!("{part}_board_id"))?.split(',').take(16).enumerate() {
                        w32(&mut e, 44 + j * 4, parse_num(id).unwrap_or(0) as u32);
                    }
                    table.extend_from_slice(&e);
                    off += len32(rd)?;
                }
                w32(&mut out, 2112, len32(&table)?);
                w32(&mut out, 2116, parts.len() as u32);
                w32(&mut out, 2120, VENDOR_ENTRY_SIZE as u32);
                w32(&mut out, 2124, len32(&bootconfig)?);
            }
            pad_into(&mut out, &all, page);
            pad_into(&mut out, &dtb, page);
            if ver == 4 {
                pad_into(&mut out, &table, page);
                pad_into(&mut out, &bootconfig, page);
            }
        }
        t => return Err(bad(format!("{INFO_FILE}: cannot build type={t} header_version={ver}"))),
    }

    if let Some(size) = kv.get("avb_partition_size").and_then(|v| parse_num(v)) {
        let size = size as usize;
        if out.len() > size {
            return Err(bad(format!("repacked image ({} bytes) exceeds the partition size {size}", out.len())));
        }
        out.resize(size, 0);
        info.avb_footer_dropped = true;
    }
    std::fs::write(out_img, &out)?;
    step(p, "Repacked", 1, 1)?;
    Ok(info)
}
