//! ext4 image reader + extractor (replaces upstream imgextractor.py / ext4.py).
//! Raw images only: Android sparse images (magic 0xED26FF3A) must be unsparsed first.
//! Files/dirs go to `out_dir`; owners, modes, capabilities, SELinux contexts, symlinks and
//! special files go to `config_dir` through `crate::fsmeta`.

pub(crate) mod sink;

pub use sink::ExtractReport;
use sink::{bad, le, read_at, unsupported, Meta, Sink};
use std::cell::Cell;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::Path;

const EXTENTS_FL: u32 = 0x80000;
const INLINE_DATA_FL: u32 = 0x1000_0000;
const INCOMPAT_FILETYPE: u32 = 0x2;
const INCOMPAT_META_BG: u32 = 0x10;
const INCOMPAT_64BIT: u32 = 0x80;
/// Dirs/symlinks are read whole into memory; anything bigger is a corrupt image.
const MAX_META_READ: u64 = 256 << 20;
/// Directory nesting cap: deep enough for any real image, shallow enough for a debug-build stack.
pub(crate) const MAX_DEPTH: usize = 384;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ext4Info {
    pub block_size: u32,
    pub blocks_count: u64,
    pub free_blocks: u64,
    pub inodes: u32,
    pub volume_name: String,
    pub has_journal: bool,
}

pub fn is_ext4(img: &Path) -> bool {
    let Ok(f) = File::open(img) else { return false };
    let mut m = [0u8; 2];
    read_at(&f, 0x438, &mut m).is_ok() && u16::from_le_bytes(m) == 0xEF53
}

pub fn info(img: &Path) -> io::Result<Ext4Info> {
    let fs = Fs::open(img)?;
    let sb = &fs.sb;
    let hi = |o| if fs.is64 { le(sb, o, 4).unwrap_or(0) << 32 } else { 0 };
    let name = &sb[0x78..0x88];
    let end = name.iter().position(|&b| b == 0).unwrap_or(16);
    Ok(Ext4Info {
        block_size: fs.bs as u32,
        blocks_count: le(sb, 0x4, 4)? | hi(0x150),
        free_blocks: le(sb, 0xC, 4)? | hi(0x158),
        inodes: le(sb, 0, 4)? as u32,
        volume_name: String::from_utf8_lossy(&name[..end]).into_owned(),
        has_journal: le(sb, 0x5C, 4)? & 0x4 != 0,
    })
}

pub fn extract(
    img: &Path,
    part_name: &str,
    out_dir: &Path,
    config_dir: &Path,
    p: &mut dyn crate::progress::Progress,
) -> io::Result<ExtractReport> {
    let fs = Fs::open(img)?;
    let total = le(&fs.sb, 0, 4)?.saturating_sub(le(&fs.sb, 0x10, 4)?);
    sink::run(out_dir, p, total, |sink| {
        let root = fs.inode(2)?;
        sink.add("/".into(), &fs.meta(&root)?, None);
        let mut seen = HashSet::from([2u32]);
        let disk = sink.root();
        fs.walk(&root, "/", &disk, sink, &mut seen, 0)?;
        sink.finish(config_dir, part_name)
    })
}

struct Fs {
    f: File,
    /// Image length: no read, size or allocation may go past it.
    len: u64,
    sb: Vec<u8>,
    bs: u64,
    ipg: u64,
    isz: u64,
    dsz: u64,
    gdt: u64,
    filetype: bool,
    is64: bool,
}

struct Inode {
    mode: u16,
    uid: u32,
    gid: u32,
    size: u64,
    flags: u32,
    blk: [u8; 60],
    acl: u64,
    raw: Vec<u8>,
}

/// (logical block, physical block, block count)
type Run = (u64, u64, u64);

impl Fs {
    fn open(img: &Path) -> io::Result<Fs> {
        let f = File::open(img)?;
        let mut sb = vec![0u8; 1024];
        read_at(&f, 1024, &mut sb)?;
        if le(&sb, 0x38, 2)? != 0xEF53 {
            return Err(bad("not a raw ext4 image (sparse images must be converted to raw first)"));
        }
        let log = le(&sb, 0x18, 4)?;
        if log > 6 {
            return Err(bad("ext4: bad block size"));
        }
        let bs = 1024u64 << log;
        let incompat = le(&sb, 0x60, 4)? as u32;
        if incompat & INCOMPAT_META_BG != 0 {
            return Err(unsupported("ext4: META_BG layout is not supported"));
        }
        let is64 = incompat & INCOMPAT_64BIT != 0;
        let isz = if le(&sb, 0x4C, 4)? == 0 { 128 } else { le(&sb, 0x58, 2)? };
        let dsz = if is64 { le(&sb, 0xFE, 2)?.max(32) } else { 32 };
        let ipg = le(&sb, 0x28, 4)?;
        if isz < 128 || isz > bs || ipg == 0 {
            return Err(bad("ext4: bad superblock"));
        }
        let gdt = (le(&sb, 0x14, 4)? + 1) * bs;
        let len = f.metadata()?.len();
        Ok(Fs { f, len, sb, bs, ipg, isz, dsz, gdt, filetype: incompat & INCOMPAT_FILETYPE != 0, is64 })
    }

    /// Byte offset of block `blk` (`+ extra`), InvalidData on overflow.
    fn off(&self, blk: u64, extra: u64) -> io::Result<u64> {
        blk.checked_mul(self.bs).and_then(|o| o.checked_add(extra)).ok_or_else(|| bad("ext4: block number overflows"))
    }

    fn read(&self, off: u64, len: usize) -> io::Result<Vec<u8>> {
        if off.checked_add(len as u64).is_none_or(|end| end > self.len) {
            return Err(bad("ext4: read past the end of the image"));
        }
        let mut v = vec![0u8; len];
        read_at(&self.f, off, &mut v)?;
        Ok(v)
    }

    fn inode(&self, ino: u32) -> io::Result<Inode> {
        if ino == 0 {
            return Err(bad("ext4: inode 0"));
        }
        let (g, idx) = ((ino as u64 - 1) / self.ipg, (ino as u64 - 1) % self.ipg);
        let d = self.read(self.gdt + g * self.dsz, self.dsz as usize)?;
        let mut tbl = le(&d, 8, 4)?;
        if self.dsz >= 64 {
            tbl |= le(&d, 0x28, 4)? << 32;
        }
        let raw = self.read(self.off(tbl, idx * self.isz)?, self.isz as usize)?;
        Ok(Inode {
            mode: le(&raw, 0, 2)? as u16,
            uid: (le(&raw, 2, 2)? | le(&raw, 0x78, 2)? << 16) as u32,
            gid: (le(&raw, 0x18, 2)? | le(&raw, 0x7A, 2)? << 16) as u32,
            size: le(&raw, 4, 4)? | le(&raw, 0x6C, 4)? << 32,
            flags: le(&raw, 0x20, 4)? as u32,
            blk: raw[0x28..0x64].try_into().unwrap(),
            acl: le(&raw, 0x68, 4)? | le(&raw, 0x76, 2)? << 32,
            raw,
        })
    }

    /// (name index, name, value) from the in-inode area and the xattr block.
    fn xattrs(&self, ino: &Inode) -> io::Result<Vec<(u8, Vec<u8>, Vec<u8>)>> {
        let mut out = Vec::new();
        if ino.raw.len() > 0x82 {
            let start = 128 + le(&ino.raw, 0x80, 2)? as usize;
            if le(&ino.raw, start, 4).ok() == Some(0xEA02_0000) {
                let area = &ino.raw[start + 4..];
                parse_xattrs(area, area, &mut out);
            }
        }
        if ino.acl != 0 {
            let b = self.read(self.off(ino.acl, 0)?, self.bs as usize)?;
            if le(&b, 0, 4)? == 0xEA02_0000 {
                parse_xattrs(&b[32..], &b, &mut out);
            }
        }
        Ok(out)
    }

    fn meta(&self, ino: &Inode) -> io::Result<Meta> {
        let mut m = Meta { uid: ino.uid, gid: ino.gid, mode: ino.mode as u32, ..Default::default() };
        for (i, n, v) in self.xattrs(ino)? {
            m.xattr(i, &n, &v);
        }
        Ok(m)
    }

    /// Block runs of `ino`. Every tree entry examined costs one unit of a budget sized from the
    /// real image length (never from i_size), so forged fan-out trees cannot loop for ages.
    fn runs(&self, ino: &Inode) -> io::Result<Vec<Run>> {
        let mut v = Vec::new();
        let budget = Cell::new(2 * (self.len / self.bs) + 16);
        if ino.flags & EXTENTS_FL != 0 {
            self.extents(&ino.blk, None, &budget, &mut v)?;
        } else {
            let nblocks = ino.size.div_ceil(self.bs);
            for i in 0..12u64 {
                let p = le(&ino.blk, i as usize * 4, 4)?;
                if p != 0 && i < nblocks {
                    v.push((i, p, 1));
                }
            }
            let per = self.bs / 4;
            let mut start = 12;
            for level in 1..=3u32 {
                let p = le(&ino.blk, (11 + level as usize) * 4, 4)?;
                if p != 0 {
                    self.indirect(p, level, start, nblocks, &budget, &mut v)?;
                }
                start += per.pow(level);
            }
            // coalesce contiguous blocks into runs
            v.dedup_by(|b, a| {
                let join = a.0 + a.2 == b.0 && a.1 + a.2 == b.1;
                if join {
                    a.2 += b.2;
                }
                join
            });
        }
        Ok(v)
    }

    fn indirect(&self, blk: u64, level: u32, lstart: u64, nblocks: u64, budget: &Cell<u64>, v: &mut Vec<Run>) -> io::Result<()> {
        let b = self.read(self.off(blk, 0)?, self.bs as usize)?;
        let per = self.bs / 4;
        let span = per.pow(level - 1);
        for j in 0..per {
            let lb = lstart + j * span;
            if lb >= nblocks {
                break;
            }
            spend(budget)?;
            let p = le(&b, j as usize * 4, 4)?;
            if p == 0 {
                continue;
            }
            if level == 1 { v.push((lb, p, 1)) } else { self.indirect(p, level - 1, lb, nblocks, budget, v)? }
        }
        Ok(())
    }

    /// `want` = depth the parent index promised (None at the root); it must strictly decrease.
    fn extents(&self, node: &[u8], want: Option<u64>, budget: &Cell<u64>, v: &mut Vec<Run>) -> io::Result<()> {
        let (n, depth) = (le(node, 2, 2)? as usize, le(node, 6, 2)?);
        if le(node, 0, 2)? != 0xF30A || depth > 5 || want.is_some_and(|w| w != depth) {
            return Err(bad("ext4: bad extent tree"));
        }
        for i in 0..n {
            spend(budget)?;
            let e = 12 + i * 12;
            if depth == 0 {
                let len = le(node, e + 4, 2)?;
                if len <= 32768 {
                    // len > 32768 = uninitialized extent, reads as zeros
                    v.push((le(node, e, 4)?, le(node, e + 6, 2)? << 32 | le(node, e + 8, 4)?, len));
                }
            } else {
                let leaf = le(node, e + 4, 4)? | le(node, e + 8, 2)? << 32;
                self.extents(&self.read(self.off(leaf, 0)?, self.bs as usize)?, Some(depth - 1), budget, v)?;
            }
        }
        Ok(())
    }

    /// i_block plus the "system.data" xattr continuation.
    fn inline(&self, ino: &Inode) -> io::Result<(Vec<u8>, Vec<u8>)> {
        let extra = self.xattrs(ino)?.into_iter().find(|(i, n, _)| *i == 7 && n == b"data");
        Ok((ino.blk.to_vec(), extra.map(|x| x.2).unwrap_or_default()))
    }

    /// Whole content of a small object (dir, symlink).
    fn read_small(&self, ino: &Inode) -> io::Result<Vec<u8>> {
        if ino.size > MAX_META_READ.min(self.len) {
            return Err(bad("ext4: directory/symlink too large"));
        }
        let size = ino.size as usize;
        if ino.flags & INLINE_DATA_FL != 0 {
            let (mut a, b) = self.inline(ino)?;
            a.extend(b);
            a.truncate(size);
            return Ok(a);
        }
        let mut out = vec![0u8; size];
        for (lb, pb, n) in self.runs(ino)? {
            let start = lb * self.bs;
            if start >= ino.size {
                continue;
            }
            let len = (n * self.bs).min(ino.size - start) as usize;
            read_at(&self.f, self.off(pb, 0)?, &mut out[start as usize..start as usize + len])?;
        }
        Ok(out)
    }

    fn copy_file(&self, ino: &Inode, dst: &Path, sink: &mut Sink) -> io::Result<()> {
        let out = File::create(dst)?;
        crate::progress::remove_on_err(dst, self.copy_into(ino, out, sink))
    }

    fn copy_into(&self, ino: &Inode, mut out: File, sink: &mut Sink) -> io::Result<()> {
        if ino.flags & INLINE_DATA_FL != 0 {
            out.write_all(&self.read_small(ino)?)?;
            return Ok(());
        }
        // shortcut: sparse files larger than the image are refused; Android images never have them.
        if ino.size > self.len {
            return Err(bad(format!("ext4: file size {} exceeds the image size", ino.size)));
        }
        out.set_len(ino.size)?;
        let mut buf = vec![0u8; 1 << 20];
        for (lb, pb, n) in self.runs(ino)? {
            let start = lb * self.bs;
            if start >= ino.size {
                continue;
            }
            let (mut rem, mut src) = ((n * self.bs).min(ino.size - start), self.off(pb, 0)?);
            out.seek(SeekFrom::Start(start))?;
            while rem > 0 {
                let k = rem.min(buf.len() as u64) as usize;
                read_at(&self.f, src, &mut buf[..k])?;
                out.write_all(&buf[..k])?;
                src += k as u64;
                rem -= k as u64;
                sink.check()?;
            }
        }
        Ok(())
    }

    fn list_dir(&self, ino: &Inode) -> io::Result<Vec<(Vec<u8>, u32)>> {
        let mut out = Vec::new();
        if ino.flags & INLINE_DATA_FL != 0 {
            // first 4 bytes of i_block = parent inode, then dirents; system.data holds more dirents
            let (a, b) = self.inline(ino)?;
            parse_dirents(&a[4..], self.filetype, &mut out)?;
            parse_dirents(&b, self.filetype, &mut out)?;
        } else {
            // htree interior blocks look like empty dirents, so a linear scan sees every leaf
            for blk in self.read_small(ino)?.chunks(self.bs as usize) {
                parse_dirents(blk, self.filetype, &mut out)?;
            }
        }
        Ok(out)
    }

    fn walk(&self, dir: &Inode, path: &str, disk: &Path, sink: &mut Sink, seen: &mut HashSet<u32>, depth: usize) -> io::Result<()> {
        if depth > MAX_DEPTH {
            return Err(bad("ext4: directories nested too deep"));
        }
        for (raw, child) in self.list_dir(dir)? {
            if raw == b"." || raw == b".." {
                continue;
            }
            let name = sink::name(&raw)?;
            let cpath = if path == "/" { format!("/{name}") } else { format!("{path}/{name}") };
            sink.tick(&cpath)?;
            let c = self.inode(child)?;
            let m = self.meta(&c)?;
            match c.mode & 0xF000 {
                0x4000 => {
                    let d = sink.place(disk, &cpath, &name);
                    std::fs::create_dir_all(&d)?;
                    sink.add(cpath.clone(), &m, None);
                    if seen.insert(child) {
                        self.walk(&c, &cpath, &d, sink, seen, depth + 1)?;
                    }
                }
                0x8000 => {
                    let d = sink.place(disk, &cpath, &name);
                    self.copy_file(&c, &d, sink)?;
                    sink.add(cpath, &m, None);
                }
                0xA000 => {
                    let fast = c.size < 60 && c.flags & (EXTENTS_FL | INLINE_DATA_FL) == 0;
                    let t = if fast { c.blk[..c.size as usize].to_vec() } else { self.read_small(&c)? };
                    sink.add(cpath, &m, Some(String::from_utf8_lossy(&t).into_owned()));
                }
                _ => sink.add(cpath, &m, None),
            }
        }
        Ok(())
    }
}

fn spend(budget: &Cell<u64>) -> io::Result<()> {
    let left = budget.get().checked_sub(1).ok_or_else(|| bad("ext4: extent/block map larger than the image"))?;
    budget.set(left);
    Ok(())
}

/// Entries start at `entries`; value offsets are relative to `values`.
fn parse_xattrs(entries: &[u8], values: &[u8], out: &mut Vec<(u8, Vec<u8>, Vec<u8>)>) {
    let mut o = 0;
    while let (Ok(nl), Ok(first)) = (le(entries, o, 1), le(entries, o, 4)) {
        if first == 0 {
            break;
        }
        let nl = nl as usize;
        let (idx, voff, vinum, vsz) = (entries[o + 1], le(entries, o + 2, 2), le(entries, o + 4, 4), le(entries, o + 8, 4));
        let (Ok(voff), Ok(vinum), Ok(vsz)) = (voff, vinum, vsz) else { break };
        let Some(name) = entries.get(o + 16..o + 16 + nl) else { break };
        // values stored in a separate EA inode (vinum != 0) are not security xattrs on Android
        if vinum == 0 {
            if let Some(v) = values.get(voff as usize..(voff + vsz) as usize) {
                out.push((idx, name.to_vec(), v.to_vec()));
            }
        }
        o += (16 + nl + 3) & !3;
    }
}

fn parse_dirents(buf: &[u8], filetype: bool, out: &mut Vec<(Vec<u8>, u32)>) -> io::Result<()> {
    let mut o = 0;
    while o + 8 <= buf.len() {
        let ino = le(buf, o, 4)? as u32;
        let rec = le(buf, o + 4, 2)? as usize;
        let nl = if filetype { le(buf, o + 6, 1)? } else { le(buf, o + 6, 2)? } as usize;
        if rec < 8 || o + rec > buf.len() {
            return Err(bad("ext4: corrupt directory entry"));
        }
        if ino != 0 && nl > 0 {
            let n = buf.get(o + 8..o + 8 + nl).ok_or_else(|| bad("ext4: corrupt directory entry"))?;
            out.push((n.to_vec(), ino));
        }
        o += rec;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsmeta;

    const BS: usize = 1024;

    fn put(img: &mut [u8], off: usize, b: &[u8]) {
        img[off..off + b.len()].copy_from_slice(b);
    }
    fn ino_off(i: u32) -> usize {
        5 * BS + (i as usize - 1) * 256
    }
    /// mode, uid, gid, size, flags, i_block
    fn inode(img: &mut [u8], i: u32, mode: u16, uid: u16, gid: u16, size: u32, flags: u32, blk: &[u8]) {
        let o = ino_off(i);
        put(img, o, &mode.to_le_bytes());
        put(img, o + 2, &uid.to_le_bytes());
        put(img, o + 4, &size.to_le_bytes());
        put(img, o + 0x18, &gid.to_le_bytes());
        put(img, o + 0x20, &flags.to_le_bytes());
        put(img, o + 0x28, blk);
        put(img, o + 0x80, &32u16.to_le_bytes());
    }
    fn extents(entries: &[(u32, u16, u32)], depth: u16) -> Vec<u8> {
        let mut v = Vec::new();
        for x in [0xF30Au16, entries.len() as u16, 4, depth] {
            v.extend(x.to_le_bytes());
        }
        v.extend(0u32.to_le_bytes());
        for &(lb, len, pb) in entries {
            v.extend(lb.to_le_bytes());
            if depth == 0 {
                v.extend(len.to_le_bytes());
                v.extend(0u16.to_le_bytes());
                v.extend(pb.to_le_bytes());
            } else {
                v.extend(pb.to_le_bytes());
                v.extend([0u8; 4]);
            }
        }
        v
    }
    fn dirblock(ents: &[(&str, u32, u8)]) -> Vec<u8> {
        let mut v = Vec::new();
        for (k, &(n, ino, t)) in ents.iter().enumerate() {
            let rec = if k + 1 == ents.len() { BS - v.len() } else { (8 + n.len() + 3) & !3 };
            v.extend(ino.to_le_bytes());
            v.extend((rec as u16).to_le_bytes());
            v.push(n.len() as u8);
            v.push(t);
            v.extend(n.as_bytes());
            v.resize(v.len() + rec - 8 - n.len(), 0);
        }
        v
    }
    fn xattr_entry(idx: u8, name: &str, voff: u16, vlen: u32) -> Vec<u8> {
        let mut v = vec![name.len() as u8, idx];
        v.extend(voff.to_le_bytes());
        v.extend(0u32.to_le_bytes());
        v.extend(vlen.to_le_bytes());
        v.extend(0u32.to_le_bytes());
        v.extend(name.as_bytes());
        v.resize((v.len() + 3) & !3, 0);
        v
    }

    /// 1 group, 1024-byte blocks, 16 inodes of 256 bytes at block 5.
    fn build() -> Vec<u8> {
        let mut img = vec![0u8; 64 * BS];
        let sb = 1024;
        put(&mut img, sb, &16u32.to_le_bytes());
        put(&mut img, sb + 4, &64u32.to_le_bytes());
        put(&mut img, sb + 0xC, &20u32.to_le_bytes());
        put(&mut img, sb + 0x10, &6u32.to_le_bytes());
        put(&mut img, sb + 0x14, &1u32.to_le_bytes());
        put(&mut img, sb + 0x20, &8192u32.to_le_bytes());
        put(&mut img, sb + 0x28, &16u32.to_le_bytes());
        put(&mut img, sb + 0x38, &0xEF53u16.to_le_bytes());
        put(&mut img, sb + 0x4C, &1u32.to_le_bytes());
        put(&mut img, sb + 0x58, &256u16.to_le_bytes());
        put(&mut img, sb + 0x5C, &4u32.to_le_bytes());
        put(&mut img, sb + 0x60, &(INCOMPAT_FILETYPE | 0x40).to_le_bytes());
        put(&mut img, sb + 0x78, b"vendor");
        put(&mut img, 2 * BS + 8, &5u32.to_le_bytes()); // inode table

        // root (2): extents -> block 20
        inode(&mut img, 2, 0o40755, 0, 0, BS as u32, EXTENTS_FL, &extents(&[(0, 1, 20)], 0));
        let root = dirblock(&[(".", 2, 2), ("..", 2, 2), ("hello.txt", 11, 1), ("HELLO.txt", 12, 1),
            ("sub", 13, 2), ("link", 14, 7), ("tiny", 16, 1), ("dev", 15, 3)]);
        put(&mut img, 20 * BS, &root);

        // 11: 1500-byte file over two extents (blocks 21, 23), selinux + caps in-inode
        let data: Vec<u8> = (0..1500u32).map(|i| (i * 7 % 251) as u8).collect();
        inode(&mut img, 11, 0o100750, 1000, 2000, 1500, EXTENTS_FL, &extents(&[(0, 1, 21), (1, 1, 23)], 0));
        put(&mut img, 21 * BS, &data[..BS]);
        put(&mut img, 23 * BS, &data[BS..]);
        // in-inode xattrs: 96 bytes after i_extra_isize; offsets relative to first entry
        let ctx = b"u:object_r:a:s0\0";
        let mut cap = vec![0u8; 20];
        cap[3] = 2;
        cap[4..8].copy_from_slice(&0x1000u32.to_le_bytes());
        let mut area = 0xEA02_0000u32.to_le_bytes().to_vec();
        area.extend(xattr_entry(6, "selinux", 56, ctx.len() as u32)); // 24 bytes
        area.extend(xattr_entry(6, "capability", 72, 20)); // 28 bytes
        area.extend([0u8; 4]);
        area.extend(ctx);
        area.extend(&cap);
        assert_eq!(area.len(), 96);
        put(&mut img, ino_off(11) + 160, &area);

        // 12: case twin of 11, legacy block map (block 24)
        let mut bm = [0u8; 60];
        bm[..4].copy_from_slice(&24u32.to_le_bytes());
        inode(&mut img, 12, 0o100644, 0, 0, 3, 0, &bm);
        put(&mut img, 24 * BS, b"abc");

        // 13: dir via depth-1 extent tree (index block 25 -> leaf -> block 26), xattr block 27
        inode(&mut img, 13, 0o40700, 0, 0, BS as u32, EXTENTS_FL, &extents(&[(0, 0, 25)], 1));
        put(&mut img, 25 * BS, &extents(&[(0, 1, 26)], 0));
        put(&mut img, 26 * BS, &dirblock(&[(".", 13, 2), ("..", 2, 2), ("deep.bin", 15, 1)]));
        put(&mut img, ino_off(13) + 0x68, &27u32.to_le_bytes());
        let sctx = b"u:object_r:sub_file:s0\0";
        put(&mut img, 27 * BS, &0xEA02_0000u32.to_le_bytes());
        put(&mut img, 27 * BS + 32, &xattr_entry(6, "selinux", 512, sctx.len() as u32));
        put(&mut img, 27 * BS + 512, sctx);

        // 14: fast symlink
        let mut t = [0u8; 60];
        t[..9].copy_from_slice(b"hello.txt");
        inode(&mut img, 14, 0o120777, 0, 0, 9, 0, &t);

        // 15: hard-linked as /dev and /sub/deep.bin: hole, data block, uninit extent
        inode(&mut img, 15, 0o100600, 0, 0, 3 * BS as u32, EXTENTS_FL,
              &extents(&[(1, 1, 28), (2, 32769, 29)], 0));
        put(&mut img, 28 * BS, &[0xAB; BS]);
        put(&mut img, 29 * BS, &[0xCD; BS]); // uninit: must read as zeros

        // 16: inline-data file
        let mut tb = [0u8; 60];
        tb[..5].copy_from_slice(b"small");
        inode(&mut img, 16, 0o100644, 0, 0, 5, INLINE_DATA_FL, &tb);
        img
    }

    #[test]
    fn extracts_constructed_image() {
        let d = tempfile::tempdir().unwrap();
        let img = d.path().join("vendor.img");
        let mut raw = build();
        std::fs::write(&img, &raw).unwrap();
        assert!(is_ext4(&img));
        let i = info(&img).unwrap();
        assert_eq!((i.block_size, i.blocks_count, i.free_blocks, i.inodes), (1024, 64, 20, 16));
        assert_eq!(i.volume_name, "vendor");
        assert!(i.has_journal);

        let out = d.path().join("vendor");
        let cfg = d.path().join("config");
        let r = extract(&img, "vendor", &out, &cfg, &mut crate::progress::Silent).unwrap();
        assert_eq!((r.files, r.dirs, r.symlinks), (5, 2, 1));
        assert_eq!(r.case_collisions, vec!["/HELLO.txt -> /HELLO.txt.__case_1".to_string()]);

        let data: Vec<u8> = (0..1500u32).map(|i| (i * 7 % 251) as u8).collect();
        assert_eq!(std::fs::read(out.join("hello.txt")).unwrap(), data);
        assert_eq!(std::fs::read(out.join("HELLO.txt.__case_1")).unwrap(), b"abc");
        assert_eq!(std::fs::read(out.join("tiny")).unwrap(), b"small");
        let deep = std::fs::read(out.join("sub/deep.bin")).unwrap();
        assert_eq!(deep.len(), 3 * BS);
        assert!(deep[..BS].iter().all(|&b| b == 0));
        assert!(deep[BS..2 * BS].iter().all(|&b| b == 0xAB));
        assert!(deep[2 * BS..].iter().all(|&b| b == 0));
        assert!(!out.join("link").exists());

        let fc = std::fs::read_to_string(fsmeta::fs_config_path(&cfg, "vendor")).unwrap();
        assert!(fc.starts_with("vendor 0 0 0755\n"), "{fc}");
        assert!(fc.contains("vendor/hello.txt 1000 2000 0750 capabilities=0x1000\n"), "{fc}");
        assert!(fc.contains("vendor/sub 0 0 0700\n"));
        assert!(fc.contains("vendor/link 0 0 0777\n"));
        let ctx = std::fs::read_to_string(fsmeta::file_contexts_path(&cfg, "vendor")).unwrap();
        assert!(ctx.contains("/vendor/hello\\.txt u:object_r:a:s0"), "{ctx}");
        assert!(ctx.contains("/vendor/sub u:object_r:sub_file:s0"), "{ctx}");
        assert_eq!(fsmeta::read_symlinks(&cfg, "vendor").unwrap(), vec![("/link".into(), "hello.txt".into())]);

        // a fifo is recorded, never created
        put(&mut raw, ino_off(15), &0o10644u16.to_le_bytes());
        std::fs::write(&img, &raw).unwrap();
        let r = extract(&img, "vendor", &d.path().join("v2"), &cfg, &mut crate::progress::Silent).unwrap();
        assert_eq!(r.specials, 2);
        assert!(!d.path().join("v2/dev").exists());
    }

    #[test]
    fn extent_fanout_bomb_is_bounded() {
        // depth-4 root whose 4 entries all point at block 30, a depth-4 node pointing at itself:
        // the depth must drop at each level, so this is rejected instead of looping.
        let d = tempfile::tempdir().unwrap();
        let img = d.path().join("x.img");
        let mut raw = build();
        let idx = |depth| extents(&[(0, 0, 30); 4], depth);
        put(&mut raw, ino_off(16), &[0u8; 0x64]);
        inode(&mut raw, 16, 0o100644, 0, 0, BS as u32, EXTENTS_FL, &idx(4));
        let mut node = idx(4);
        node.resize(BS, 0);
        put(&mut raw, 30 * BS, &node);
        std::fs::write(&img, &raw).unwrap();
        let e = extract(&img, "x", &d.path().join("x"), &d.path().join("c"), &mut crate::progress::Silent).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{e}");
        assert!(!d.path().join("x").exists(), "partial output left behind");
        // proper decreasing depths but full fan-out (340^4 leaves) exhaust the budget
        let fan = |depth: u16| {
            let mut v = Vec::new();
            for x in [0xF30Au16, 84, 84, depth] {
                v.extend(x.to_le_bytes());
            }
            v.extend(0u32.to_le_bytes());
            for _ in 0..84 {
                v.extend(0u32.to_le_bytes());
                v.extend((30 + 4 - depth as u32).to_le_bytes());
                v.extend([0u8; 4]);
            }
            v.resize(BS, 0);
            v
        };
        for (k, depth) in [3u16, 2, 1].into_iter().enumerate() {
            put(&mut raw, (30 + k) * BS, &fan(depth));
        }
        put(&mut raw, 33 * BS, &extents(&[(0, 1, 21); 84], 0));
        let mut root = fan(4);
        root.truncate(60);
        root[2..4].copy_from_slice(&4u16.to_le_bytes());
        inode(&mut raw, 16, 0o100644, 0, 0, BS as u32, EXTENTS_FL, &root);
        std::fs::write(&img, &raw).unwrap();
        let e = extract(&img, "x", &d.path().join("y"), &d.path().join("c"), &mut crate::progress::Silent).unwrap_err();
        assert!(e.to_string().contains("larger than the image"), "{e}");
    }

    #[test]
    fn cancel_and_rejects() {
        struct Stop;
        impl crate::progress::Progress for Stop {
            fn step(&mut self, _: &str, _: u64, _: u64) -> bool {
                false
            }
        }
        let d = tempfile::tempdir().unwrap();
        let img = d.path().join("x.img");
        std::fs::write(&img, build()).unwrap();
        let e = extract(&img, "x", &d.path().join("x"), &d.path().join("c"), &mut Stop).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
        std::fs::write(&img, [0u8; 4096]).unwrap();
        assert!(!is_ext4(&img));
        assert!(info(&img).is_err());
    }
}
