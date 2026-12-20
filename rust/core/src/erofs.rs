//! erofs image reader + extractor (replaces upstream extract.erofs).
//! Layouts: FLAT_PLAIN, FLAT_INLINE, CHUNK_BASED, COMPRESSED_FULL/COMPACT (lz4, microlzma,
//! deflate, zstd; big pcluster, HEAD2, ztailpacking, interlaced plain pclusters).
//! Not supported (clear error): fragments/packed inode, 48-bit layout, metabox, multi-device,
//! extent-metadata compressed inodes. Metadata goes through `crate::fsmeta`, as in ext4.

use crate::ext4::sink::{self, bad, le, read_at, unsupported, Meta, Sink};
pub use crate::ext4::ExtractReport;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::path::Path;

const MAGIC: u64 = 0xE0F5_E1E2;
const NULL_ADDR: u64 = 0xFFFF_FFFF;
const NONHEAD: u8 = 2;
const CBLKCNT: u64 = 1 << 11;
const MAX_META_READ: u64 = 256 << 20;
/// Largest decompressed extent we accept (real pclusters are a few MiB at most).
const MAX_EXTENT: u64 = 64 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErofsInfo {
    pub block_size: u32,
    pub blocks: u64,
    pub inos: u64,
    pub volume_name: String,
    pub feature_incompat: u32,
}

pub fn is_erofs(img: &Path) -> bool {
    let Ok(f) = File::open(img) else { return false };
    let mut m = [0u8; 4];
    read_at(&f, 1024, &mut m).is_ok() && u32::from_le_bytes(m) as u64 == MAGIC
}

pub fn info(img: &Path) -> io::Result<ErofsInfo> {
    let fs = Fs::open(img)?;
    Ok(ErofsInfo {
        block_size: fs.bs as u32,
        blocks: le(&fs.sb, 36, 4)?,
        inos: le(&fs.sb, 16, 8)?,
        volume_name: {
            let n = &fs.sb[64..80];
            String::from_utf8_lossy(&n[..n.iter().position(|&b| b == 0).unwrap_or(16)]).into_owned()
        },
        feature_incompat: fs.incompat,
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
    sink::run(out_dir, p, le(&fs.sb, 16, 8)?, |sink| {
        let root_nid = le(&fs.sb, 14, 2)?;
        let root = fs.inode(root_nid)?;
        sink.add("/".into(), &fs.meta(&root)?, None);
        let mut seen = HashSet::from([root_nid]);
        let disk = sink.root();
        fs.walk(&root, "/", &disk, sink, &mut seen, 0)?;
        sink.finish(config_dir, part_name)
    })
}

struct Fs {
    f: File,
    /// Image length: no read or allocation may go past it.
    len: u64,
    sb: Vec<u8>,
    bits: u32,
    bs: u64,
    meta: u64,
    xattr: u64,
    incompat: u32,
}

struct Inode {
    pos: u64,
    isz: u64,
    xsz: u64,
    layout: u8,
    mode: u16,
    uid: u32,
    gid: u32,
    size: u64,
    iu: u64,
}

impl Inode {
    fn data_start(&self) -> u64 {
        self.pos + self.isz + self.xsz
    }
}

/// One decoded lcluster index.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Lc {
    ty: u8,
    ofs: u64,
    blk: u64,
    cblk: Option<u64>,
    hole: bool,
}

type Chk<'a> = &'a mut dyn FnMut() -> io::Result<()>;

impl Fs {
    fn open(img: &Path) -> io::Result<Fs> {
        let f = File::open(img)?;
        let mut sb = vec![0u8; 128];
        read_at(&f, 1024, &mut sb)?;
        if le(&sb, 0, 4)? != MAGIC {
            return Err(bad("not an erofs image"));
        }
        let bits = sb[12] as u32;
        if !(9..=16).contains(&bits) {
            return Err(bad("erofs: bad block size"));
        }
        let incompat = le(&sb, 80, 4)? as u32;
        if incompat & 0x180 != 0 {
            return Err(unsupported("erofs: 48-bit / metabox layout is not supported"));
        }
        if le(&sb, 86, 2)? != 0 {
            return Err(unsupported("erofs: multi-device images are not supported"));
        }
        let bs = 1u64 << bits;
        let len = f.metadata()?.len();
        Ok(Fs { meta: le(&sb, 40, 4)? * bs, xattr: le(&sb, 44, 4)? * bs, f, len, sb, bits, bs, incompat })
    }

    fn read(&self, off: u64, len: usize) -> io::Result<Vec<u8>> {
        if off.checked_add(len as u64).is_none_or(|end| end > self.len) {
            return Err(bad("erofs: read past the end of the image"));
        }
        let mut v = vec![0u8; len];
        read_at(&self.f, off, &mut v)?;
        Ok(v)
    }

    fn inode(&self, nid: u64) -> io::Result<Inode> {
        let pos = nid.checked_mul(32).and_then(|o| o.checked_add(self.meta)).ok_or_else(|| bad("erofs: bad nid"))?;
        let mut b = self.read(pos, 32)?;
        let ext = b[0] & 1 == 1;
        if ext {
            b = self.read(pos, 64)?;
        }
        let icount = le(&b, 2, 2)?;
        let (size, uid, gid) = if ext {
            (le(&b, 8, 8)?, le(&b, 24, 4)?, le(&b, 28, 4)?)
        } else {
            (le(&b, 8, 4)?, le(&b, 24, 2)?, le(&b, 26, 2)?)
        };
        Ok(Inode {
            pos,
            isz: if ext { 64 } else { 32 },
            xsz: if icount == 0 { 0 } else { 12 + (icount - 1) * 4 },
            layout: (b[0] >> 1) & 7,
            mode: le(&b, 4, 2)? as u16,
            uid: uid as u32,
            gid: gid as u32,
            size,
            iu: le(&b, 16, 4)?,
        })
    }

    fn meta(&self, ino: &Inode) -> io::Result<Meta> {
        let mut m = Meta { uid: ino.uid, gid: ino.gid, mode: ino.mode as u32, ..Default::default() };
        if ino.xsz == 0 {
            return Ok(m);
        }
        let b = self.read(ino.pos + ino.isz, ino.xsz as usize)?;
        let shared = b[4] as usize;
        for k in 0..shared {
            let at = self.xattr + le(&b, 12 + 4 * k, 4)? * 4;
            let h = self.read(at, 4)?;
            let (nl, vs) = (h[0] as usize, le(&h, 2, 2)? as usize);
            let nv = self.read(at + 4, nl + vs)?;
            m.xattr(h[1], &nv[..nl], &nv[nl..]);
        }
        let mut o = 12 + shared * 4;
        while o + 4 <= b.len() {
            let (nl, idx, vs) = (b[o] as usize, b[o + 1], le(&b, o + 2, 2)? as usize);
            let nv = b.get(o + 4..o + 4 + nl + vs).ok_or_else(|| bad("erofs: corrupt xattr"))?;
            // idx & 0x80 = long-prefix name, never security.*; Meta::xattr ignores it
            m.xattr(idx, &nv[..nl], &nv[nl..]);
            o += (4 + nl + vs + 3) & !3;
        }
        Ok(m)
    }

    fn raw(&self, off: u64, mut len: u64, out: &mut dyn Write, chk: Chk) -> io::Result<()> {
        let mut buf = vec![0u8; len.min(1 << 20) as usize];
        let mut off = off;
        while len > 0 {
            let k = len.min(buf.len() as u64) as usize;
            read_at(&self.f, off, &mut buf[..k])?;
            out.write_all(&buf[..k])?;
            off += k as u64;
            len -= k as u64;
            chk()?;
        }
        Ok(())
    }

    /// Stream the whole content of `ino` into `out`.
    fn read_data(&self, ino: &Inode, out: &mut dyn Write, chk: Chk) -> io::Result<()> {
        match ino.layout {
            0 => self.raw(ino.iu * self.bs, ino.size, out, chk),
            2 => {
                let head = ino.size.div_ceil(self.bs).saturating_sub(1) * self.bs;
                if head > 0 {
                    self.raw(ino.iu * self.bs, head, out, chk)?;
                }
                self.raw(ino.data_start(), ino.size - head, out, chk)
            }
            4 => self.read_chunks(ino, out, chk),
            1 | 3 => self.read_compressed(ino, out, chk),
            l => Err(unsupported(format!("erofs: unknown data layout {l}"))),
        }
    }

    fn read_small(&self, ino: &Inode) -> io::Result<Vec<u8>> {
        if ino.size > MAX_META_READ {
            return Err(bad("erofs: directory/symlink too large"));
        }
        let mut v = Vec::with_capacity(ino.size.min(self.len) as usize);
        self.read_data(ino, &mut v, &mut || Ok(()))?;
        Ok(v)
    }

    fn read_chunks(&self, ino: &Inode, out: &mut dyn Write, chk: Chk) -> io::Result<()> {
        let fmt = ino.iu & 0xFFFF;
        if fmt & 0x40 != 0 {
            return Err(unsupported("erofs: 48-bit chunk indexes"));
        }
        let csz = self.bs << (fmt & 0x1F);
        let n = ino.size.div_ceil(csz);
        let (esz, alo) = if fmt & 0x20 != 0 { (8u64, 4) } else { (4u64, 0) };
        let tsz = n.checked_mul(esz).filter(|&t| t <= self.len).ok_or_else(|| bad("erofs: chunk index larger than the image"))?;
        let tbl = self.read(ino.data_start().next_multiple_of(esz), tsz as usize)?;
        for k in 0..n {
            let addr = le(&tbl, (k * esz) as usize + alo, 4)?;
            let len = csz.min(ino.size - k * csz);
            if addr == NULL_ADDR { zeros(len, out)? } else { self.raw(addr * self.bs, len, out, chk)? }
        }
        Ok(())
    }

    fn read_compressed(&self, ino: &Inode, out: &mut dyn Write, chk: Chk) -> io::Result<()> {
        if ino.size == 0 {
            return Ok(());
        }
        let hpos = ino.data_start().next_multiple_of(8);
        let h = self.read(hpos, 8)?;
        let (advise, algs, cbits) = (le(&h, 4, 2)?, h[6], h[7]);
        if cbits & 0x80 != 0 || advise & 0x20 != 0 {
            return Err(unsupported("erofs: fragments (packed inode) are not supported"));
        }
        if ino.layout == 1 && advise & 1 != 0 {
            return Err(unsupported("erofs: extent-metadata compressed inodes are not supported"));
        }
        let lbits = self.bits + (cbits & 15) as u32;
        if lbits > 30 {
            return Err(bad("erofs: bad lcluster size"));
        }
        let total = ino.size.div_ceil(1 << lbits);
        // every lcluster has at least 2 index bytes in the image (compact 2B); bound before allocating
        if total.checked_mul(2).is_none_or(|b| b > self.len) {
            return Err(bad("erofs: compressed index larger than the image"));
        }
        let total = total as usize;
        let (lcs, idata_off) = if ino.layout == 1 {
            self.full_index(hpos + 16, total, advise)?
        } else {
            self.compact_index(hpos + 8, total, lbits, advise)?
        };
        let heads: Vec<(usize, u64)> = (0..total)
            .filter(|&i| lcs[i].ty != NONHEAD)
            .map(|i| (i, ((i as u64) << lbits) + lcs[i].ofs))
            .take_while(|&(_, la)| la < ino.size)
            .collect();
        if heads.first().map(|h| h.1) != Some(0) {
            return Err(bad("erofs: compressed file does not start with a head lcluster"));
        }
        let zero_pad = self.incompat & 1 != 0;
        for (k, &(lcn, la)) in heads.iter().enumerate() {
            let end = heads.get(k + 1).map_or(ino.size, |h| h.1);
            let llen = end - la;
            let lc = lcs[lcn];
            let inline = advise & 8 != 0 && end == ino.size;
            let src = if inline {
                self.read(idata_off, le(&h, 2, 2)? as usize)?
            } else {
                let big = advise & match lc.ty { 1 => 2, 3 => 4, _ => 6 } != 0;
                let nb = match lcs.get(lcn + 1) {
                    Some(n) if big && n.ty == NONHEAD => {
                        n.cblk.ok_or_else(|| bad("erofs: big pcluster without block count"))?
                    }
                    _ => 1,
                };
                if lc.hole || nb == 0 {
                    zeros(llen, out)?;
                    continue;
                }
                self.read(lc.blk * self.bs, (nb * self.bs) as usize)?
            };
            if llen > MAX_EXTENT {
                return Err(bad("erofs: extent too large"));
            }
            let data = match lc.ty {
                0 => plain(&src, la, llen as usize, advise & 0x10 != 0 && !inline, self.bs as usize)?,
                t => {
                    let alg = if t == 3 { algs >> 4 } else { algs & 15 };
                    decompress(alg, &src, llen as usize, zero_pad, self.bs as usize)?
                }
            };
            out.write_all(&data[..llen as usize])?;
            chk()?;
        }
        Ok(())
    }

    /// Non-compact indexes. Returns lclusters and the ztailpacking inline-data offset.
    fn full_index(&self, base: u64, total: usize, advise: u64) -> io::Result<(Vec<Lc>, u64)> {
        let b = self.read(base, total * 8)?;
        let mut v = Vec::with_capacity(total);
        for i in 0..total {
            let o = i * 8;
            let adv = le(&b, o, 2)?;
            let ty = (adv & 3) as u8;
            let mut lc = Lc { ty, ofs: le(&b, o + 2, 2)?, ..Default::default() };
            if ty == NONHEAD {
                let d0 = le(&b, o + 4, 2)?;
                if d0 & CBLKCNT != 0 && advise & 6 != 0 {
                    lc.cblk = Some(d0 & !CBLKCNT);
                }
            } else {
                lc.blk = le(&b, o + 4, 4)?;
                lc.hole = adv & (1 << 14) != 0;
            }
            v.push(lc);
        }
        Ok((v, base + total as u64 * 8))
    }

    /// Compact 4B/2B indexes (port of the kernel's z_erofs_load_compact_lcluster).
    fn compact_index(&self, ebase: u64, total: usize, lbits: u32, advise: u64) -> io::Result<(Vec<Lc>, u64)> {
        let c = Compact::new(ebase, total as u64, advise);
        // index area ends with the pack holding the last lcluster (kernel's nextpackoff)
        let (last, shift) = c.pos(total as u64 - 1);
        let pack = if shift == 2 { 8 } else { 32 };
        let end = last - last % pack + pack;
        let mut buf = self.read(ebase, (end - ebase) as usize)?;
        buf.extend([0u8; 4]); // unaligned le32 reads past the last pack
        let big = advise & 2 != 0;
        let v = (0..total as u64)
            .map(|lcn| {
                let (pos, shift) = c.pos(lcn);
                compact_lc(&buf, ebase, pos, shift, lbits, big)
            })
            .collect::<io::Result<Vec<_>>>()?;
        Ok((v, end))
    }

    fn list_dir(&self, ino: &Inode) -> io::Result<Vec<(Vec<u8>, u64)>> {
        let data = self.read_small(ino)?;
        let mut out = Vec::new();
        for blk in data.chunks(self.bs as usize) {
            if blk.len() < 12 {
                continue;
            }
            let n = le(blk, 8, 2)? as usize / 12;
            if n == 0 || n * 12 > blk.len() {
                return Err(bad("erofs: corrupt directory block"));
            }
            for i in 0..n {
                let off = le(blk, i * 12 + 8, 2)? as usize;
                let end = if i + 1 < n { le(blk, i * 12 + 20, 2)? as usize } else { blk.len() };
                let mut name = blk.get(off..end).ok_or_else(|| bad("erofs: corrupt directory entry"))?;
                if i + 1 == n {
                    name = &name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())];
                }
                out.push((name.to_vec(), le(blk, i * 12, 8)?));
            }
        }
        Ok(out)
    }

    fn walk(&self, dir: &Inode, path: &str, disk: &Path, sink: &mut Sink, seen: &mut HashSet<u64>, depth: usize) -> io::Result<()> {
        if depth > crate::ext4::MAX_DEPTH {
            return Err(bad("erofs: directories nested too deep"));
        }
        for (raw, nid) in self.list_dir(dir)? {
            if raw == b"." || raw == b".." {
                continue;
            }
            let name = sink::name(&raw)?;
            let cpath = if path == "/" { format!("/{name}") } else { format!("{path}/{name}") };
            sink.tick(&cpath)?;
            let c = self.inode(nid)?;
            let m = self.meta(&c)?;
            match c.mode & 0xF000 {
                0x4000 => {
                    let d = sink.place(disk, &cpath, &name);
                    std::fs::create_dir_all(&d)?;
                    sink.add(cpath.clone(), &m, None);
                    if seen.insert(nid) {
                        self.walk(&c, &cpath, &d, sink, seen, depth + 1)?;
                    }
                }
                0x8000 => {
                    let d = sink.place(disk, &cpath, &name);
                    let mut w = BufWriter::with_capacity(1 << 20, File::create(&d)?);
                    let r = self.read_data(&c, &mut w, &mut || sink.check()).and_then(|_| w.flush());
                    drop(w);
                    crate::progress::remove_on_err(&d, r).map_err(|e| io::Error::new(e.kind(), format!("{cpath}: {e}")))?;
                    sink.add(cpath, &m, None);
                }
                0xA000 => {
                    let t = self.read_small(&c)?;
                    sink.add(cpath, &m, Some(String::from_utf8_lossy(&t).into_owned()));
                }
                _ => sink.add(cpath, &m, None),
            }
        }
        Ok(())
    }
}

struct Compact {
    ebase: u64,
    c4init: u64,
    c2b: u64,
}

impl Compact {
    fn new(ebase: u64, total: u64, advise: u64) -> Self {
        let c4init = ((32 - ebase % 32) / 4) & 7;
        let c2b = if advise & 1 != 0 && c4init < total { (total - c4init) / 16 * 16 } else { 0 };
        Compact { ebase, c4init, c2b }
    }
    /// (byte position, amortized shift) of lcluster `lcn`.
    fn pos(&self, mut lcn: u64) -> (u64, u32) {
        let (mut pos, mut shift) = (self.ebase, 2);
        if lcn >= self.c4init {
            pos += self.c4init * 4;
            lcn -= self.c4init;
            if lcn < self.c2b {
                shift = 1;
            } else {
                pos += self.c2b * 2;
                lcn -= self.c2b;
            }
        }
        (pos + (lcn << shift), shift)
    }
}

fn compact_lc(buf: &[u8], ebase: u64, pos: u64, shift: u32, lbits: u32, big: bool) -> io::Result<Lc> {
    let vcnt: u64 = if shift == 2 && lbits <= 14 {
        2
    } else if shift == 1 && lbits <= 12 {
        16
    } else {
        return Err(unsupported("erofs: compact index with unsupported lcluster size"));
    };
    let pack = vcnt << shift;
    let lobits = lbits.max(12);
    let encodebits = ((pack - 4) * 8 / vcnt) as usize;
    let bytes = pos % pack;
    let start = (pos - bytes - ebase) as usize;
    let inb = buf.get(start..start + pack as usize + 4).ok_or_else(|| bad("erofs: truncated index"))?;
    let dec = |i: i64| -> io::Result<(u64, u8)> {
        let bit = encodebits * i as usize;
        let v = le(inb, bit / 8, 4)? >> (bit & 7);
        Ok((v & ((1 << lobits) - 1), ((v >> lobits) & 3) as u8))
    };
    let mut i = (bytes >> shift) as i64;
    let (lo, ty) = dec(i)?;
    if ty == NONHEAD {
        let cblk = if lo & CBLKCNT != 0 {
            if !big {
                return Err(bad("erofs: CBLKCNT without big pcluster"));
            }
            Some(lo & !CBLKCNT)
        } else {
            None
        };
        return Ok(Lc { ty, ofs: 0, blk: 0, cblk, hole: false });
    }
    let mut nblk: i64;
    if !big {
        nblk = 1;
        while i > 0 {
            i -= 1;
            let (lo, ty) = dec(i)?;
            if ty == NONHEAD {
                i -= lo as i64;
            }
            if i >= 0 {
                nblk += 1;
            }
        }
    } else {
        nblk = 0;
        while i > 0 {
            i -= 1;
            let (lo, ty) = dec(i)?;
            if ty == NONHEAD {
                if lo & CBLKCNT != 0 {
                    i -= 1;
                    nblk += (lo & !CBLKCNT) as i64;
                    continue;
                }
                if lo <= 1 {
                    return Err(bad("erofs: corrupt compact index"));
                }
                i -= lo as i64 - 2;
                continue;
            }
            nblk += 1;
        }
    }
    let base = le(inb, pack as usize - 4, 4)? as i64;
    Ok(Lc { ty, ofs: lo, blk: (base + nblk) as u64, cblk: None, hole: false })
}

fn zeros(mut len: u64, out: &mut dyn Write) -> io::Result<()> {
    let z = vec![0u8; len.min(1 << 20) as usize];
    while len > 0 {
        let k = len.min(z.len() as u64) as usize;
        out.write_all(&z[..k])?;
        len -= k as u64;
    }
    Ok(())
}

/// Uncompressed pcluster: shifted (from offset 0) or interlaced (rotated by la % blksz).
fn plain(src: &[u8], la: u64, want: usize, interlaced: bool, bs: usize) -> io::Result<Vec<u8>> {
    if want > src.len() {
        return Err(bad("erofs: plain pcluster shorter than extent"));
    }
    if !interlaced {
        return Ok(src[..want].to_vec());
    }
    let blk = &src[..src.len().min(bs)];
    let skip = (la as usize) % bs;
    let right = (bs - skip).min(want);
    let mut v = blk.get(skip..skip + right).ok_or_else(|| bad("erofs: bad interlaced pcluster"))?.to_vec();
    v.extend(blk.get(..want - right).ok_or_else(|| bad("erofs: bad interlaced pcluster"))?);
    Ok(v)
}

/// Decompress one pcluster into at least `want` bytes.
fn decompress(alg: u8, src: &[u8], want: usize, zero_pad: bool, bs: usize) -> io::Result<Vec<u8>> {
    let mut src = src;
    if zero_pad || alg != 0 {
        // 0PADDING: compressed data is right-aligned; leading zeros sit in the first block
        let lim = src.len().min(bs);
        let n = src[..lim].iter().position(|&b| b != 0).unwrap_or(lim);
        src = &src[n..];
    }
    if src.is_empty() {
        return Err(bad("erofs: empty pcluster"));
    }
    let short = || bad("erofs: pcluster decompressed short");
    let out = match alg {
        0 => lz4_partial(src, want)?,
        1 => {
            // MicroLZMA: first byte is !props, the rest is a raw LZMA1 range-coder stream
            let mut s = vec![!src[0]];
            s.extend((want.max(4096) as u32).to_le_bytes());
            s.push(0);
            s.extend(&src[1..]);
            let mut v = Vec::with_capacity(want);
            let opts = lzma_rs::decompress::Options {
                unpacked_size: lzma_rs::decompress::UnpackedSize::UseProvided(Some(want as u64)),
                ..Default::default()
            };
            lzma_rs::lzma_decompress_with_options(&mut &s[..], &mut v, &opts)
                .map_err(|e| bad(format!("erofs lzma: {e:?}")))?;
            v
        }
        2 => {
            let mut v = Vec::with_capacity(want);
            flate2::read::DeflateDecoder::new(src).take(want as u64).read_to_end(&mut v)?;
            v
        }
        3 => {
            let d = ruzstd::decoding::StreamingDecoder::new(src).map_err(|e| bad(format!("erofs zstd: {e}")))?;
            let mut v = Vec::with_capacity(want);
            d.take(want as u64).read_to_end(&mut v)?;
            v
        }
        a => return Err(unsupported(format!("erofs: compression algorithm {a}"))),
    };
    if out.len() < want {
        return Err(short());
    }
    Ok(out)
}

/// LZ4 block decoder that stops once `want` bytes are out (erofs partial decoding;
/// without 0PADDING the stream is followed by junk, so "input exhausted" can't mark the end).
fn lz4_partial(src: &[u8], want: usize) -> io::Result<Vec<u8>> {
    let e = || bad("erofs: corrupt lz4 data");
    let mut out = Vec::with_capacity(want);
    let mut i = 0;
    let len = |i: &mut usize, mut n: usize| -> io::Result<usize> {
        if n == 15 {
            loop {
                let b = *src.get(*i).ok_or_else(e)?;
                *i += 1;
                n += b as usize;
                if b != 255 {
                    break;
                }
            }
        }
        Ok(n)
    };
    while out.len() < want {
        let tok = *src.get(i).ok_or_else(e)?;
        i += 1;
        let lit = len(&mut i, (tok >> 4) as usize)?;
        let take = lit.min(want - out.len());
        out.extend_from_slice(src.get(i..i + take).ok_or_else(e)?);
        i += lit;
        if out.len() >= want || i >= src.len() {
            break;
        }
        let off = le(src, i, 2).map_err(|_| e())? as usize;
        i += 2;
        if off == 0 || off > out.len() {
            return Err(e());
        }
        let ml = len(&mut i, (tok & 15) as usize)? + 4;
        let ml = ml.min(want - out.len());
        let from = out.len() - off;
        if off >= ml {
            out.extend_from_within(from..from + ml);
        } else {
            for k in 0..ml {
                out.push(out[from + k]);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsmeta;

    const BS: usize = 4096;

    /// Minimal erofs writer: compact/extended inodes packed into the meta area (block 1).
    struct B {
        img: Vec<u8>,
        cur: usize,
    }
    impl B {
        fn new() -> B {
            let mut img = vec![0u8; 16 * BS];
            let sb = 1024;
            img[sb..sb + 4].copy_from_slice(&(MAGIC as u32).to_le_bytes());
            img[sb + 12] = 12;
            img[sb + 16..sb + 24].copy_from_slice(&7u64.to_le_bytes());
            img[sb + 36..sb + 40].copy_from_slice(&16u32.to_le_bytes());
            img[sb + 40..sb + 44].copy_from_slice(&1u32.to_le_bytes()); // meta_blkaddr
            img[sb + 44..sb + 48].copy_from_slice(&3u32.to_le_bytes()); // xattr_blkaddr
            img[sb + 64..sb + 69].copy_from_slice(b"odm\0\0");
            img[sb + 80..sb + 84].copy_from_slice(&1u32.to_le_bytes()); // ZERO_PADDING
            B { img, cur: BS }
        }
        fn put(&mut self, off: usize, b: &[u8]) {
            self.img[off..off + b.len()].copy_from_slice(b);
        }
        /// Returns nid. `tail` is written right after inode + xattrs (aligned as given).
        #[allow(clippy::too_many_arguments)]
        fn inode(&mut self, ext: bool, layout: u8, mode: u16, uid: u32, size: u64, iu: u32, xattrs: &[u8], tail: &[u8]) -> u64 {
            self.cur = self.cur.next_multiple_of(32);
            let nid = ((self.cur - BS) / 32) as u64;
            let o = self.cur;
            let icount = if xattrs.is_empty() { 0 } else { (xattrs.len() - 12) / 4 + 1 } as u16;
            self.put(o, &((layout as u16) << 1 | ext as u16).to_le_bytes());
            self.put(o + 2, &icount.to_le_bytes());
            self.put(o + 4, &mode.to_le_bytes());
            self.put(o + 16, &iu.to_le_bytes());
            let isz = if ext {
                self.put(o + 8, &size.to_le_bytes());
                self.put(o + 24, &uid.to_le_bytes());
                self.put(o + 28, &(uid + 1).to_le_bytes());
                64
            } else {
                self.put(o + 8, &(size as u32).to_le_bytes());
                self.put(o + 24, &(uid as u16).to_le_bytes());
                self.put(o + 26, &(uid as u16 + 1).to_le_bytes());
                32
            };
            self.put(o + isz, xattrs);
            self.put(o + isz + xattrs.len(), tail);
            self.cur = o + isz + xattrs.len() + tail.len();
            nid
        }
    }
    fn dir(ents: &[(&str, u64)]) -> Vec<u8> {
        let mut e: Vec<_> = ents.to_vec();
        e.sort_by_key(|x| x.0);
        let mut v = Vec::new();
        let mut names: Vec<u8> = Vec::new();
        for &(n, nid) in &e {
            v.extend(nid.to_le_bytes());
            v.extend(((e.len() * 12 + names.len()) as u16).to_le_bytes());
            v.extend([0u8, 0]);
            names.extend(n.as_bytes());
        }
        v.extend(names);
        v
    }
    fn xentry(idx: u8, name: &str, val: &[u8]) -> Vec<u8> {
        let mut v = vec![name.len() as u8, idx];
        v.extend((val.len() as u16).to_le_bytes());
        v.extend(name.as_bytes());
        v.extend(val);
        v.resize((v.len() + 3) & !3, 0);
        v
    }
    fn lz4_repeat(pat: &[u8], total: usize) -> Vec<u8> {
        // literals = pattern, one overlapping match for the rest
        fn ext(v: &mut Vec<u8>, mut r: usize) {
            while r >= 255 {
                v.push(255);
                r -= 255;
            }
            v.push(r as u8);
        }
        let ml = total - pat.len() - 4;
        let mut v = vec![(pat.len().min(15) as u8) << 4 | 15];
        if pat.len() >= 15 {
            ext(&mut v, pat.len() - 15);
        }
        v.extend(pat);
        v.extend((pat.len() as u16).to_le_bytes());
        ext(&mut v, ml - 15);
        v
    }
    fn noise(n: usize) -> Vec<u8> {
        (0..n as u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect()
    }
    fn pattern(pat: &[u8], n: usize) -> Vec<u8> {
        pat.iter().cycle().take(n).copied().collect()
    }

    fn build() -> Vec<u8> {
        let mut b = B::new();
        // shared xattr #0 at block 3: security.capability (rev2, CAP_SYS_NICE)
        let mut cap = vec![0u8; 20];
        cap[3] = 2;
        cap[4..8].copy_from_slice(&(1u32 << 23).to_le_bytes());
        let sh = xentry(6, "capability", &cap);
        b.put(3 * BS, &sh);

        // file: compact FLAT_INLINE, 4100 bytes = block 5 + 4-byte inline tail, uid 1000
        let data = pattern(b"0123456789", 4100);
        b.put(5 * BS, &data[..BS]);
        let mut xa = vec![0u8; 12];
        xa[4] = 1; // one shared xattr
        xa.extend(0u32.to_le_bytes());
        xa.extend(xentry(6, "selinux", b"u:object_r:system_file:s0\0"));
        let file = b.inode(false, 2, 0o100755, 1000, 4100, 5, &xa, &data[BS..]);
        // ext inode FLAT_PLAIN at block 6, uid 70000 (needs 32-bit)
        b.put(6 * BS, b"plain!");
        let ext = b.inode(true, 0, 0o100600, 70000, 6, 6, &[], &[]);
        let link = b.inode(false, 2, 0o120777, 0, 9, 0, &[], b"file.conf");
        // chunk-based: 2 chunks of 4K, block-map entries: block 7, hole
        b.put(7 * BS, &[0x5A; BS]);
        let mut tbl = 7u32.to_le_bytes().to_vec();
        tbl.extend(u32::MAX.to_le_bytes());
        let chunk = b.inode(false, 4, 0o100644, 0, 2 * BS as u64, 0, &[], &tbl);

        // compressed FULL: lcn0 HEAD1 lz4 @ block 8 covering [0,5096), lcn1 PLAIN interlaced
        // @ block 9 from clusterofs 1000 to 6000
        let lz = lz4_repeat(b"RomTools", 5096);
        b.put(9 * BS - lz.len(), &lz); // right-aligned (0PADDING)
        let tail = pattern(b"xyz", 904);
        for (k, &c) in tail.iter().enumerate() {
            b.img[9 * BS + (1000 + k) % BS] = c;
        }
        let mut idx = vec![0u8; 8]; // map header
        idx[4..6].copy_from_slice(&0x10u16.to_le_bytes()); // INTERLACED
        idx.extend([0u8; 8]);
        for (ty, ofs, blk) in [(1u16, 0u16, 8u32), (0, 1000, 9)] {
            idx.extend(ty.to_le_bytes());
            idx.extend(ofs.to_le_bytes());
            idx.extend(blk.to_le_bytes());
        }
        b.cur = b.cur.next_multiple_of(32); // inode at 32-aligned pos => header 8-aligned right after
        let full = b.inode(false, 1, 0o100644, 0, 6000, 0, &[], &idx);

        // compressed COMPACT 4B, big pcluster: lcn0 HEAD1 @ block 10, lcn1 CBLKCNT=2, lcn2 NONHEAD d0=2
        let lz = lz4_repeat(&noise(4100), 3 * BS); // > 1 block compressed: needs the big pcluster
        b.put(12 * BS - lz.len(), &lz);
        let mut ci = vec![0u8; 8];
        ci[4..6].copy_from_slice(&2u16.to_le_bytes()); // BIG_PCLUSTER_1
        let e = |lo: u32, ty: u32| ((ty << 12) | lo) as u16;
        for (a, bb, base) in [(e(0, 1), e(0x802, 2), 10u32), (e(2, 2), 0, 0)] {
            ci.extend(a.to_le_bytes());
            ci.extend(bb.to_le_bytes());
            ci.extend(base.to_le_bytes());
        }
        b.cur = b.cur.next_multiple_of(32);
        let compact = b.inode(false, 3, 0o100644, 0, 3 * BS as u64, 0, &[], &ci);

        // "." / ".." nids are never followed, so 0 is fine here
        let sub_d = dir(&[(".", 0), ("..", 0), ("plain.bin", ext)]);
        let sub = b.inode(false, 2, 0o40750, 0, sub_d.len() as u64, 0, &[], &sub_d);
        let fifo = b.inode(false, 0, 0o10600, 0, 0, 0, &[], &[]);
        let root_d = dir(&[(".", 0), ("..", 0), ("file.conf", file), ("File.conf", chunk), ("link", link),
            ("sub", sub), ("full.bin", full), ("compact.bin", compact), ("fifo", fifo)]);
        let root = b.inode(false, 2, 0o40755, 0, root_d.len() as u64, 0, &[], &root_d);
        let r = root as u16;
        b.put(1024 + 14, &r.to_le_bytes());
        b.img
    }

    #[test]
    fn extracts_constructed_image() {
        let d = tempfile::tempdir().unwrap();
        let img = d.path().join("odm.img");
        std::fs::write(&img, build()).unwrap();
        assert!(is_erofs(&img));
        let i = info(&img).unwrap();
        assert_eq!((i.block_size, i.blocks, i.inos, i.volume_name.as_str()), (4096, 16, 7, "odm"));

        let out = d.path().join("odm");
        let cfg = d.path().join("config");
        let r = extract(&img, "odm", &out, &cfg, &mut crate::progress::Silent).unwrap();
        assert_eq!((r.files, r.dirs, r.symlinks, r.specials), (5, 2, 1, 1));
        assert_eq!(r.case_collisions, vec!["/file.conf -> /file.conf.__case_1".to_string()]);

        // "File.conf" sorts first, so the lowercase one gets the suffix
        assert_eq!(std::fs::read(out.join("file.conf.__case_1")).unwrap(), pattern(b"0123456789", 4100));
        let ch = std::fs::read(out.join("File.conf")).unwrap();
        assert!(ch[..BS].iter().all(|&b| b == 0x5A) && ch[BS..].iter().all(|&b| b == 0) && ch.len() == 2 * BS);
        assert_eq!(std::fs::read(out.join("sub/plain.bin")).unwrap(), b"plain!");
        let mut want = pattern(b"RomTools", 5096);
        want.extend(pattern(b"xyz", 904));
        assert_eq!(std::fs::read(out.join("full.bin")).unwrap(), want);
        assert_eq!(std::fs::read(out.join("compact.bin")).unwrap(), pattern(&noise(4100), 3 * BS));
        assert!(!out.join("link").exists() && !out.join("fifo").exists());

        let fc = std::fs::read_to_string(fsmeta::fs_config_path(&cfg, "odm")).unwrap();
        assert!(fc.starts_with("odm 0 1 0755\n"), "{fc}");
        assert!(fc.contains("odm/file.conf 1000 1001 0755 capabilities=0x800000\n"), "{fc}");
        assert!(fc.contains("odm/sub/plain.bin 70000 70001 0600\n"), "{fc}");
        assert!(fc.contains("odm/fifo 0 1 0600\n"), "{fc}");
        let ctx = std::fs::read_to_string(fsmeta::file_contexts_path(&cfg, "odm")).unwrap();
        assert!(ctx.contains("/odm/file\\.conf u:object_r:system_file:s0"), "{ctx}");
        assert_eq!(fsmeta::read_symlinks(&cfg, "odm").unwrap(), vec![("/link".into(), "file.conf".into())]);
    }

    #[test]
    fn huge_chunk_inode_is_rejected_without_allocating() {
        // extended inode, CHUNK_BASED, size 2^60: the chunk table would need 2^50 bytes
        let mut b = B::new();
        let nid = b.inode(true, 4, 0o100644, 0, 1 << 60, 0, &[], &[]);
        let d = tempfile::tempdir().unwrap();
        let img = d.path().join("x.img");
        std::fs::write(&img, &b.img).unwrap();
        let fs = Fs::open(&img).unwrap();
        let ino = fs.inode(nid).unwrap();
        let e = fs.read_data(&ino, &mut io::sink(), &mut || Ok(())).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{e}");
        // same for a compressed (full index) inode
        let mut b = B::new();
        b.cur = b.cur.next_multiple_of(32);
        let nid = b.inode(true, 1, 0o100644, 0, 1 << 60, 0, &[], &[0u8; 16]);
        std::fs::write(&img, &b.img).unwrap();
        let fs = Fs::open(&img).unwrap();
        let e = fs.read_data(&fs.inode(nid).unwrap(), &mut io::sink(), &mut || Ok(())).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{e}");
    }

    #[test]
    fn compact_2b_pack_decodes() {
        // 16 x 2B pack: HEAD1, NONHEAD d0=1, HEAD1(ofs 7), NONHEAD d0=1 ..., base=100 (non-big)
        let mut pack = [0u8; 32];
        let mut bits: Vec<(u64, u8)> = Vec::new();
        for k in 0..16 {
            bits.push(if k % 2 == 0 { (if k == 2 { 7 } else { 0 }, 1) } else { (1, 2) });
        }
        // encodebits = (32-4)*8/16 = 14 bits each: lo(12) | type(2); 224 bits = 28 bytes
        let mut full = [0u8; 28];
        for (k, &(lo, ty)) in bits.iter().enumerate() {
            let v = (lo | (ty as u64) << 12) << ((14 * k) % 8);
            let at = 14 * k / 8;
            for j in 0..4 {
                if at + j < 28 {
                    full[at + j] |= (v >> (8 * j)) as u8;
                }
            }
        }
        pack[..28].copy_from_slice(&full);
        pack[28..].copy_from_slice(&100u32.to_le_bytes());
        let mut buf = pack.to_vec();
        buf.extend([0u8; 4]);
        let h0 = compact_lc(&buf, 0, 0, 1, 12, false).unwrap();
        assert_eq!((h0.ty, h0.ofs, h0.blk), (1, 0, 101));
        let h2 = compact_lc(&buf, 0, 4, 1, 12, false).unwrap();
        assert_eq!((h2.ty, h2.ofs, h2.blk), (1, 7, 102));
        assert_eq!(compact_lc(&buf, 0, 2, 1, 12, false).unwrap().ty, NONHEAD);
        let c = Compact::new(8, 40, 1); // ebase%32=8 -> 6 x 4B first, then 32 x 2B, then 4B
        assert_eq!((c.c4init, c.c2b), (6, 32));
        assert_eq!(c.pos(5), (28, 2));
        assert_eq!(c.pos(6), (32, 1));
        assert_eq!(c.pos(38), (32 + 64, 2));
    }

    #[test]
    fn lz4_partial_and_lzma_roundtrip() {
        let lz = lz4_repeat(b"ab", 100);
        assert_eq!(lz4_partial(&lz, 100).unwrap(), pattern(b"ab", 100));
        // partial decode with junk after the stream (no 0PADDING)
        let mut junk = lz.clone();
        junk.extend([0x77; 9]);
        assert_eq!(lz4_partial(&junk, 41).unwrap(), pattern(b"ab", 41));
        assert!(lz4_partial(&lz, 200).is_err());

        let data = pattern(b"microlzma erofs ", 3000);
        let mut enc = Vec::new();
        let o = lzma_rs::compress::Options { unpacked_size: lzma_rs::compress::UnpackedSize::SkipWritingToHeader };
        lzma_rs::lzma_compress_with_options(&mut &data[..], &mut enc, &o).unwrap();
        let mut micro = enc[5..].to_vec();
        micro[0] = !enc[0];
        let mut padded = vec![0u8; 16];
        padded.extend(&micro);
        assert_eq!(decompress(1, &padded, data.len(), true, 4096).unwrap()[..data.len()], data[..]);

        let mut def = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        def.write_all(&data).unwrap();
        assert_eq!(decompress(2, &def.finish().unwrap(), data.len(), true, 4096).unwrap(), data);
        let z = ruzstd::encoding::compress_to_vec(&data[..], ruzstd::encoding::CompressionLevel::Fastest);
        assert_eq!(decompress(3, &z, data.len(), true, 4096).unwrap(), data);
    }

    /// Real images built in WSL from one tree `src/` (mkfs.erofs plain/lz4/lz4hc -C/ztailpacking/
    /// legacy-compress/lzma/deflate/zstd/chunksize, tool/bin/mkfs.erofs, mkfs.ext4 1k/4k/
    /// inline_data/no-extents, src/bin/link -> ../etc/build.prop, src/bin/longlink -> 100 x 'x').
    /// ROMTOOLS_REALIMG=<dir with *.img and src/>; every image must reproduce src/ byte for byte.
    #[test]
    #[ignore]
    fn real_images() {
        let dir = std::path::PathBuf::from(std::env::var("ROMTOOLS_REALIMG").expect("ROMTOOLS_REALIMG"));
        let src = dir.join("src");
        let mut n = 0;
        for e in std::fs::read_dir(&dir).unwrap() {
            let img = e.unwrap().path();
            if img.extension().and_then(|x| x.to_str()) != Some("img") {
                continue;
            }
            let t = tempfile::tempdir().unwrap();
            let out = t.path().join("p");
            let r = if is_erofs(&img) {
                extract(&img, "p", &out, &t.path().join("c"), &mut crate::progress::Silent)
            } else {
                crate::ext4::extract(&img, "p", &out, &t.path().join("c"), &mut crate::progress::Silent)
            }
            .unwrap_or_else(|e| panic!("{}: {e}", img.display()));
            compare(&src, &out, &img);
            let sl = crate::fsmeta::read_symlinks(&t.path().join("c"), "p").unwrap();
            assert!(sl.contains(&("/bin/link".into(), "../etc/build.prop".into())), "{sl:?}");
            assert!(sl.iter().any(|(p, t)| p == "/bin/longlink" && t == &"x".repeat(100)), "{sl:?}");
            eprintln!("{}: ok {r:?}", img.display());
            n += 1;
        }
        assert!(n > 0);
    }

    fn compare(src: &Path, out: &Path, img: &Path) {
        for e in std::fs::read_dir(src).unwrap() {
            let e = e.unwrap();
            let ft = e.file_type().unwrap();
            let o = out.join(e.file_name());
            if ft.is_dir() {
                compare(&e.path(), &o, img);
            } else if ft.is_file() {
                let a = std::fs::read(e.path()).unwrap();
                let b = std::fs::read(&o).unwrap_or_else(|_| panic!("{}: missing {}", img.display(), o.display()));
                assert!(a == b, "{}: content differs {}", img.display(), o.display());
            }
        }
    }
}
