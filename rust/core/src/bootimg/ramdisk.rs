//! Ramdisk: compression detect + codecs, newc cpio parse/write, extract to a tree with
//! manifests and rebuild from them.
//!
//! On disk, part `P` becomes `P.img` (raw bytes as stored in the image), `P/` (files and dirs),
//! and `config/P_fs_config|_file_contexts|_symlinks` (fsmeta) plus `config/P_cpio_list`
//! (entry order, entry type, device numbers; nodes are never created on disk).

use super::{align, bad};
use crate::fsmeta;
use crate::progress::Capped;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const LZ4_LEGACY_MAGIC: u32 = 0x184C_2102;
const LZ4_LEGACY_BLOCK: usize = 8 << 20;
/// Decompressed ramdisk cap (real ones are tens of MiB); stops decompression bombs.
const MAX_RAMDISK: usize = 512 << 20;

const S_IFMT: u32 = 0o170000;
const S_IFDIR: u32 = 0o040000;
const S_IFREG: u32 = 0o100000;
const S_IFLNK: u32 = 0o120000;
const S_IFCHR: u32 = 0o020000;
const S_IFBLK: u32 = 0o060000;
const S_IFIFO: u32 = 0o010000;
const S_IFSOCK: u32 = 0o140000;

fn err(e: impl std::fmt::Debug) -> io::Error {
    bad(format!("{e:?}"))
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn detect(b: &[u8]) -> &'static str {
    match b {
        [0x1f, 0x8b, ..] => "gzip",
        [0x02, 0x21, 0x4c, 0x18, ..] => "lz4_legacy",
        [0x04, 0x22, 0x4d, 0x18, ..] => "lz4",
        [0xfd, b'7', b'z', b'X', b'Z', 0, ..] => "xz",
        [0x5d, 0, 0, ..] => "lzma",
        [b'B', b'Z', b'h', ..] => "bzip2",
        [0x28, 0xb5, 0x2f, 0xfd, ..] => "zstd",
        [b'0', b'7', b'0', b'7', b'0', b'1' | b'2', ..] => "none",
        _ => "unknown",
    }
}

pub fn decompress(b: &[u8], comp: &str) -> io::Result<Vec<u8>> {
    decompress_capped(b, comp, MAX_RAMDISK)
}

fn decompress_capped(b: &[u8], comp: &str, cap: usize) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut w = Capped { out: &mut out, cap };
    match comp {
        "gzip" => {
            // Several members may be concatenated; zero padding may follow the last one.
            let mut rest = b;
            while rest.starts_with(&[0x1f, 0x8b]) {
                let mut d = flate2::bufread::GzDecoder::new(rest);
                io::copy(&mut d, &mut w)?;
                rest = d.into_inner();
            }
        }
        "lz4_legacy" => {
            let mut block = vec![0u8; LZ4_LEGACY_BLOCK];
            let mut pos = 4;
            while pos + 4 <= b.len() {
                let n = u32::from_le_bytes(b[pos..pos + 4].try_into().unwrap());
                pos += 4;
                if n == LZ4_LEGACY_MAGIC {
                    continue; // next concatenated stream
                }
                // 0, or a size running past the end, is the trailer some tools append.
                let end = pos.checked_add(n as usize).unwrap_or(usize::MAX);
                let Some(chunk) = b.get(pos..end).filter(|_| n != 0) else { break };
                let got = lz4_flex::block::decompress_into(chunk, &mut block).map_err(err)?;
                w.write_all(&block[..got])?;
                pos = end;
            }
        }
        "lz4" => {
            io::copy(&mut lz4_flex::frame::FrameDecoder::new(b), &mut w)?;
        }
        "xz" => lzma_rs::xz_decompress(&mut &b[..], &mut w).map_err(err)?,
        "lzma" => lzma_rs::lzma_decompress(&mut &b[..], &mut w).map_err(err)?,
        "bzip2" => {
            io::copy(&mut bzip2::read::BzDecoder::new(b), &mut w)?;
        }
        "zstd" => {
            io::copy(&mut ruzstd::decoding::StreamingDecoder::new(b).map_err(err)?, &mut w)?;
        }
        "none" => w.write_all(b)?,
        _ => return Err(bad(format!("unsupported ramdisk compression {comp}"))),
    }
    Ok(out)
}

pub fn compress(b: &[u8], comp: &str) -> io::Result<Vec<u8>> {
    Ok(match comp {
        "gzip" => {
            let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
            e.write_all(b)?;
            e.finish()?
        }
        "lz4_legacy" => {
            let mut out = LZ4_LEGACY_MAGIC.to_le_bytes().to_vec();
            for c in b.chunks(LZ4_LEGACY_BLOCK) {
                let z = lz4_flex::block::compress(c);
                out.extend_from_slice(&(z.len() as u32).to_le_bytes());
                out.extend_from_slice(&z);
            }
            out
        }
        "lz4" => {
            let mut e = lz4_flex::frame::FrameEncoder::new(Vec::new());
            e.write_all(b)?;
            e.finish().map_err(err)?
        }
        // shortcut: lzma-rs xz output is stored (no compression), lzma is weak; only hit when an
        // xz/lzma ramdisk was edited. Swap in a real LZMA encoder if images outgrow partitions.
        "xz" => {
            let mut o = Vec::new();
            lzma_rs::xz_compress(&mut &b[..], &mut o)?;
            o
        }
        "lzma" => {
            let mut o = Vec::new();
            lzma_rs::lzma_compress(&mut &b[..], &mut o)?;
            o
        }
        "bzip2" => {
            let mut e = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::best());
            e.write_all(b)?;
            e.finish()?
        }
        "zstd" => ruzstd::encoding::compress_to_vec(b, ruzstd::encoding::CompressionLevel::Fastest),
        "none" => b.to_vec(),
        _ => return Err(bad(format!("unsupported ramdisk compression {comp}"))),
    })
}

/// One cpio entry. `path` is `/`-rooted (`/` = the archive root `.`); `mode` keeps type bits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub rmaj: u32,
    pub rmin: u32,
    pub data: Vec<u8>,
}

/// Archive names come from an untrusted image: refuse anything that could escape the tree.
fn norm(name: &str) -> io::Result<String> {
    let mut out = String::new();
    for c in name.split('/') {
        match c {
            "" | "." => {}
            ".." => return Err(bad(format!("cpio name escapes the ramdisk: {name}"))),
            c if c.contains(['\\', ':']) || c.contains(char::is_control) => {
                return Err(bad(format!("cpio name not portable: {name:?}")))
            }
            c => {
                out.push('/');
                out.push_str(c);
            }
        }
    }
    Ok(if out.is_empty() { "/".into() } else { out })
}

/// newc / crc cpio; concatenated archives (with zero padding between) are merged.
pub fn parse(b: &[u8]) -> io::Result<Vec<Entry>> {
    let mut v = Vec::new();
    let mut pos = 0;
    let mut trailer = false;
    loop {
        while pos < b.len() && b[pos] == 0 {
            pos += 1;
        }
        if pos >= b.len() {
            break;
        }
        let h = match b.get(pos..pos + 110) {
            Some(h) if h.starts_with(b"070701") || h.starts_with(b"070702") => h,
            _ if trailer => break, // junk after a complete archive
            _ => return Err(bad("bad cpio header")),
        };
        let f = |i: usize| {
            std::str::from_utf8(&h[6 + i * 8..14 + i * 8])
                .ok()
                .and_then(|s| u32::from_str_radix(s, 16).ok())
                .ok_or_else(|| bad("bad cpio header field"))
        };
        let (mode, uid, gid, size, rmaj, rmin, nsize) =
            (f(1)?, f(2)?, f(3)?, f(6)? as usize, f(9)?, f(10)?, f(11)? as usize);
        let name_end = (pos + 110).checked_add(nsize).ok_or_else(|| bad("cpio name truncated"))?;
        let name = b.get(pos + 110..name_end.max(pos + 111) - 1).ok_or_else(|| bad("cpio name truncated"))?;
        let data_start = align(name_end, 4);
        let data_end = data_start.checked_add(size).ok_or_else(|| bad("cpio data truncated"))?;
        let data = b.get(data_start..data_end).ok_or_else(|| bad("cpio data truncated"))?;
        pos = align(data_end, 4);
        let name = String::from_utf8_lossy(name);
        if name == "TRAILER!!!" {
            trailer = true;
            continue;
        }
        v.push(Entry { path: norm(&name)?, mode, uid, gid, rmaj, rmin, data: data.to_vec() });
    }
    Ok(v)
}

fn put(o: &mut Vec<u8>, ino: u32, e: &Entry, name: &str) {
    let f = [ino, e.mode, e.uid, e.gid, 1, 0, e.data.len() as u32, 0, 0, e.rmaj, e.rmin, name.len() as u32 + 1, 0];
    o.extend_from_slice(b"070701");
    for x in f {
        o.extend_from_slice(format!("{x:08x}").as_bytes());
    }
    o.extend_from_slice(name.as_bytes());
    o.push(0);
    o.resize(align(o.len(), 4), 0);
    o.extend_from_slice(&e.data);
    o.resize(align(o.len(), 4), 0);
}

/// Deterministic newc (mkbootfs style: ino from 300000, mtime 0).
pub fn write(entries: &[Entry]) -> Vec<u8> {
    let mut o = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        let name = if e.path == "/" { "." } else { &e.path[1..] };
        put(&mut o, 300_000 + i as u32, e, name);
    }
    put(&mut o, 0, &Entry::default(), "TRAILER!!!");
    o
}

fn kind(mode: u32) -> io::Result<char> {
    Ok(match mode & S_IFMT {
        S_IFDIR => 'd',
        S_IFREG => 'f',
        S_IFLNK => 'l',
        S_IFCHR => 'c',
        S_IFBLK => 'b',
        S_IFIFO => 'p',
        S_IFSOCK => 's',
        _ => return Err(bad(format!("unknown cpio entry type {mode:o}"))),
    })
}

fn list_path(cfg: &Path, part: &str) -> PathBuf {
    cfg.join(format!("{part}_cpio_list"))
}

fn read_opt(p: &Path) -> io::Result<String> {
    match std::fs::read_to_string(p) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        r => r,
    }
}

/// Decompress + extract. Inner `Err` = not extractable (reason); the caller keeps the raw blob.
pub fn unpack(raw: &[u8], dir: &Path, part: &str) -> io::Result<Result<(&'static str, String), String>> {
    let comp = detect(raw);
    let entries = match comp {
        _ if raw.is_empty() => return Ok(Err("empty".into())),
        "unknown" => return Ok(Err("unrecognised ramdisk format".into())),
        _ => match decompress(raw, comp).and_then(|c| parse(&c)) {
            Ok(e) => e,
            Err(e) => return Ok(Err(format!("{comp}: {e}"))),
        },
    };
    // symlink targets with newlines or " -> " cannot go into the manifest: keep the raw blob
    let bad_link = entries.iter().find(|e| {
        e.mode & S_IFMT == S_IFLNK && {
            let t = String::from_utf8_lossy(&e.data);
            t.contains(char::is_control) || t.contains(" -> ") || e.path.contains(" -> ")
        }
    });
    if let Some(e) = bad_link {
        return Ok(Err(format!("{comp}: unsafe symlink target at {}", e.path)));
    }
    let tree = dir.join(part);
    std::fs::create_dir_all(&tree)?;
    let mut meta = Vec::with_capacity(entries.len());
    let mut list = String::new();
    for e in &entries {
        let k = kind(e.mode)?;
        let disk = tree.join(&e.path[1..]);
        match k {
            'd' => std::fs::create_dir_all(&disk)?,
            'f' => {
                if let Some(parent) = disk.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&disk, &e.data)?;
            }
            _ => {}
        }
        list += &match k {
            'c' | 'b' => format!("{k} {} {} {}\n", e.rmaj, e.rmin, e.path),
            _ => format!("{k} {}\n", e.path),
        };
        meta.push(fsmeta::Entry {
            path: e.path.clone(),
            uid: e.uid,
            gid: e.gid,
            mode: e.mode & 0o7777,
            capabilities: None,
            context: None,
            symlink: (k == 'l').then(|| String::from_utf8_lossy(&e.data).into_owned()),
        });
    }
    let cfg = dir.join("config");
    fsmeta::write(&cfg, part, &meta)?;
    std::fs::write(list_path(&cfg, part), list)?;
    // Case-insensitive or name-mangling storage (NTFS, Android shared storage) can merge
    // entries; if the tree cannot reproduce the archive, keep only the raw blob.
    let cpio = build(dir, part)?;
    let mut first: HashMap<&str, &Entry> = HashMap::new();
    let mut expect = Vec::new();
    let mut lossless = true;
    for e in &entries {
        match first.get(e.path.as_str()) {
            Some(f) => lossless &= *f == e,
            None => {
                first.insert(&e.path, e);
                expect.push(e.clone());
            }
        }
    }
    if !lossless || parse(&cpio)? != expect {
        std::fs::remove_dir_all(&tree)?;
        return Ok(Err(format!("{comp}: this storage cannot hold the ramdisk tree losslessly (case-only name clash?)")));
    }
    Ok(Ok((comp, hex(&Sha256::digest(&cpio)))))
}

fn walk(dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf, bool)>) -> io::Result<()> {
    let mut items = std::fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    items.sort_by_key(|e| e.file_name());
    for e in items {
        let p = format!("{rel}/{}", e.file_name().to_string_lossy());
        let ft = e.file_type()?;
        if ft.is_dir() {
            out.push((p.clone(), e.path(), true));
            walk(&e.path(), &p, out)?;
        } else if ft.is_file() {
            out.push((p, e.path(), false));
        }
    }
    Ok(())
}

/// Rebuild the cpio from `dir/part/` + manifests: recorded entries first in original order
/// (dropped if deleted from disk / the symlink manifest), then new files, then new symlinks.
pub fn build(dir: &Path, part: &str) -> io::Result<Vec<u8>> {
    let tree = dir.join(part);
    let cfg = dir.join("config");
    let mut perms: HashMap<String, (u32, u32, u32)> = HashMap::new();
    for line in read_opt(&fsmeta::fs_config_path(&cfg, part))?.lines() {
        let line = line.split(" capabilities=").next().unwrap_or("");
        let mut it = line.rsplitn(4, ' ');
        let (Some(m), Some(g), Some(u), Some(name)) = (it.next(), it.next(), it.next(), it.next()) else { continue };
        let path = if name == part {
            "/".to_string()
        } else {
            match name.strip_prefix(part).filter(|r| r.starts_with('/')) {
                Some(r) => r.to_string(),
                None => continue,
            }
        };
        if let (Ok(u), Ok(g), Ok(m)) = (u.parse(), g.parse(), u32::from_str_radix(m, 8)) {
            perms.insert(path, (u, g, m & 0o7777));
        }
    }
    let links = match fsmeta::read_symlinks(&cfg, part) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        r => r?,
    };
    let link_map: HashMap<&str, &str> = links.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
    let mk = |path: &str, ty: u32, def: u32, data: Vec<u8>, rmaj: u32, rmin: u32| {
        let (uid, gid, m) = perms.get(path).copied().unwrap_or((0, 0, def));
        Entry { path: path.into(), mode: ty | m, uid, gid, rmaj, rmin, data }
    };

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for line in read_opt(&list_path(&cfg, part))?.lines() {
        let Some((k, rest)) = line.split_once(' ') else { continue };
        let (path, rmaj, rmin) = if k == "c" || k == "b" {
            let mut it = rest.splitn(3, ' ');
            let (Some(a), Some(b), Some(p)) = (it.next(), it.next(), it.next()) else { continue };
            (p, a.parse().unwrap_or(0), b.parse().unwrap_or(0))
        } else {
            (rest, 0, 0)
        };
        if seen.contains(path) || !path.starts_with('/') {
            continue;
        }
        let disk = tree.join(&path[1..]);
        let e = match k {
            "d" if disk.is_dir() => mk(path, S_IFDIR, 0o755, vec![], 0, 0),
            "f" if disk.is_file() => mk(path, S_IFREG, 0o644, std::fs::read(&disk)?, 0, 0),
            "l" => match link_map.get(path) {
                Some(t) => mk(path, S_IFLNK, 0o777, t.as_bytes().to_vec(), 0, 0),
                None => continue,
            },
            "c" => mk(path, S_IFCHR, 0o600, vec![], rmaj, rmin),
            "b" => mk(path, S_IFBLK, 0o600, vec![], rmaj, rmin),
            "p" => mk(path, S_IFIFO, 0o644, vec![], 0, 0),
            "s" => mk(path, S_IFSOCK, 0o644, vec![], 0, 0),
            _ => continue,
        };
        seen.insert(path.to_string());
        out.push(e);
    }
    let mut walked = Vec::new();
    walk(&tree, "", &mut walked)?;
    for (path, disk, is_dir) in walked {
        if seen.insert(path.clone()) {
            out.push(if is_dir {
                mk(&path, S_IFDIR, 0o755, vec![], 0, 0)
            } else {
                mk(&path, S_IFREG, 0o644, std::fs::read(&disk)?, 0, 0)
            });
        }
    }
    for (path, target) in &links {
        if seen.insert(path.clone()) {
            out.push(mk(path, S_IFLNK, 0o777, target.as_bytes().to_vec(), 0, 0));
        }
    }
    Ok(write(&out))
}

/// Bytes to place in the image: the original blob if the tree is unchanged (keeps the
/// original compressor's output byte for byte), else the rebuilt cpio recompressed.
pub fn pack(dir: &Path, part: &str, comp: &str, sha: &str) -> io::Result<Vec<u8>> {
    let raw = std::fs::read(dir.join(format!("{part}.img")))?;
    if comp == "unknown" || !dir.join(part).is_dir() {
        return Ok(raw);
    }
    let cpio = build(dir, part)?;
    if hex(&Sha256::digest(&cpio)) == sha {
        return Ok(raw);
    }
    compress(&cpio, comp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decompression_bomb_is_capped() {
        let bomb = vec![0u8; 1 << 20];
        for comp in ["gzip", "lz4_legacy", "lz4", "xz", "lzma", "bzip2", "zstd", "none"] {
            let z = compress(&bomb, comp).unwrap();
            let e = decompress_capped(&z, comp, 64 << 10).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{comp}: {e}");
            assert_eq!(decompress_capped(&z, comp, 1 << 20).unwrap().len(), 1 << 20, "{comp}");
        }
    }
}
