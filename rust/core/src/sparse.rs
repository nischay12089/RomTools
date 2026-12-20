//! Android sparse image (simg) <-> raw. Also the block engine behind `sparsechunk`.
//! Layout: 28-byte file header, then chunks of RAW / FILL / DONT_CARE / CRC32.

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::progress::{cancelled, remove_on_err, Progress};

/// Sparse block size in bytes (img2simg's default).
pub const BLOCK: usize = 4096;

const MAGIC: u32 = 0xED26_FF3A;
const FILE_HDR_LEN: u32 = 28;
const CHUNK_HDR_LEN: u32 = 12;
const RAW: u16 = 0xCAC1;
const FILL: u16 = 0xCAC2;
const DONT_CARE: u16 = 0xCAC3;
const CRC32: u16 = 0xCAC4;
/// Cap on buffered RAW data per chunk (256 blocks = 1 MiB) so chunk sizes stay well inside u32.
const MAX_RAW_BLOCKS: u32 = 256;
/// Multiple of 4 so a repeated u32 fill pattern stays aligned across writes.
const FILL_BUF: usize = 64 * 1024;

/// True when the file starts with the sparse magic.
pub fn is_sparse(path: &Path) -> io::Result<bool> {
    let mut magic = [0u8; 4];
    match File::open(path)?.read_exact(&mut magic) {
        Ok(()) => Ok(u32::from_le_bytes(magic) == MAGIC),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e),
    }
}

/// Expands a sparse image into a raw image. DONT_CARE regions become holes or zeros.
pub fn sparse_to_raw(src: &Path, dst: &Path, p: &mut dyn Progress) -> io::Result<()> {
    let mut r = BufReader::new(File::open(src)?);
    let mut w = BufWriter::new(File::create(dst)?);
    let res = (|| {
        let bytes = decode(&mut r, &mut w, p)?;
        w.flush()?;
        w.get_ref().set_len(bytes)
    })();
    drop(w);
    remove_on_err(dst, res)
}

/// Packs a raw image into a sparse image. Zero blocks become DONT_CARE, one repeated u32 becomes FILL.
pub fn raw_to_sparse(src: &Path, dst: &Path, p: &mut dyn Progress) -> io::Result<()> {
    let len = fs::metadata(src)?.len();
    if len % BLOCK as u64 != 0 {
        return Err(bad_data(format!("{} is {len} bytes, not a multiple of {BLOCK}", src.display())));
    }
    let total = u32::try_from(len / BLOCK as u64).map_err(|_| bad_data("image too large for sparse format"))?;
    let mut r = BufReader::new(File::open(src)?);
    let out = File::create(dst)?;
    let res = (|| {
        let mut enc = Encoder::new(BufWriter::new(out))?;
        let mut buf = [0u8; BLOCK];
        for i in 0..total {
            r.read_exact(&mut buf)?;
            enc.block(&buf)?;
            if !p.step("raw->sparse", (i as u64 + 1) * BLOCK as u64, len) {
                return Err(cancelled());
            }
        }
        enc.finish(total)
    })();
    remove_on_err(dst, res)
}

pub(crate) fn bad_data(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

fn truncated(e: io::Error) -> io::Error {
    if e.kind() == io::ErrorKind::UnexpectedEof {
        bad_data("truncated sparse image")
    } else {
        e
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Raw,
    Fill(u32),
    DontCare,
}

/// Writes a sparse stream one block at a time, merging equal neighbours into one chunk.
pub(crate) struct Encoder<W: Write + Seek> {
    w: W,
    pos: u32,
    chunks: u32,
    flushed: u64,
    kind: Option<Kind>,
    n: u32,
    raw: Vec<u8>,
}

impl<W: Write + Seek> Encoder<W> {
    /// Reserves the file header; `finish` rewrites it.
    pub fn new(mut w: W) -> io::Result<Self> {
        w.write_all(&[0u8; FILE_HDR_LEN as usize])?;
        Ok(Self { w, pos: 0, chunks: 0, flushed: FILE_HDR_LEN as u64, kind: None, n: 0, raw: Vec::new() })
    }

    /// Blocks consumed so far, including leading DONT_CARE.
    pub fn pos(&self) -> u32 {
        self.pos
    }

    /// Approximate output size so far (pending RAW data included, chunk headers not).
    pub fn written(&self) -> u64 {
        self.flushed + self.raw.len() as u64
    }

    /// Adds `n` DONT_CARE blocks, which carry no data.
    pub fn dont_care(&mut self, n: u32) -> io::Result<()> {
        if n == 0 {
            return Ok(());
        }
        self.switch(Kind::DontCare)?;
        self.n += n;
        self.pos += n;
        Ok(())
    }

    /// Adds one block of exactly `BLOCK` bytes.
    pub fn block(&mut self, b: &[u8]) -> io::Result<()> {
        let head = [b[0], b[1], b[2], b[3]];
        if b.iter().all(|&x| x == 0) {
            self.switch(Kind::DontCare)?;
        } else if b.chunks_exact(4).all(|c| c == head) {
            self.switch(Kind::Fill(u32::from_le_bytes(head)))?;
        } else {
            if self.kind != Some(Kind::Raw) || self.n >= MAX_RAW_BLOCKS {
                self.flush_run()?;
                self.kind = Some(Kind::Raw);
            }
            self.raw.extend_from_slice(b);
        }
        self.n += 1;
        self.pos += 1;
        Ok(())
    }

    /// Pads with trailing DONT_CARE up to `total` blocks, then writes the file header.
    pub fn finish(mut self, total: u32) -> io::Result<()> {
        if self.pos > total {
            return Err(bad_data("sparse blocks exceed the image size"));
        }
        self.dont_care(total - self.pos)?;
        self.flush_run()?;
        let mut h = Vec::with_capacity(FILE_HDR_LEN as usize);
        h.extend_from_slice(&MAGIC.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&0u16.to_le_bytes());
        h.extend_from_slice(&(FILE_HDR_LEN as u16).to_le_bytes());
        h.extend_from_slice(&(CHUNK_HDR_LEN as u16).to_le_bytes());
        h.extend_from_slice(&(BLOCK as u32).to_le_bytes());
        h.extend_from_slice(&total.to_le_bytes());
        h.extend_from_slice(&self.chunks.to_le_bytes());
        h.extend_from_slice(&0u32.to_le_bytes());
        self.w.seek(SeekFrom::Start(0))?;
        self.w.write_all(&h)?;
        self.w.flush()
    }

    fn switch(&mut self, kind: Kind) -> io::Result<()> {
        if self.kind != Some(kind) {
            self.flush_run()?;
            self.kind = Some(kind);
        }
        Ok(())
    }

    fn flush_run(&mut self) -> io::Result<()> {
        let kind = match self.kind.take() {
            Some(k) => k,
            None => return Ok(()),
        };
        let n = self.n;
        match kind {
            Kind::Raw => {
                self.header(RAW, n, CHUNK_HDR_LEN + n * BLOCK as u32)?;
                self.w.write_all(&self.raw)?;
                self.flushed += self.raw.len() as u64;
                self.raw.clear();
            }
            Kind::Fill(v) => {
                self.header(FILL, n, CHUNK_HDR_LEN + 4)?;
                self.w.write_all(&v.to_le_bytes())?;
                self.flushed += 4;
            }
            Kind::DontCare => self.header(DONT_CARE, n, CHUNK_HDR_LEN)?,
        }
        self.n = 0;
        Ok(())
    }

    fn header(&mut self, ty: u16, blocks: u32, total_sz: u32) -> io::Result<()> {
        let mut h = [0u8; CHUNK_HDR_LEN as usize];
        h[0..2].copy_from_slice(&ty.to_le_bytes());
        h[4..8].copy_from_slice(&blocks.to_le_bytes());
        h[8..12].copy_from_slice(&total_sz.to_le_bytes());
        self.w.write_all(&h)?;
        self.chunks += 1;
        self.flushed += CHUNK_HDR_LEN as u64;
        Ok(())
    }
}

/// Decodes one sparse stream into `w`, starting at offset 0, and returns the image size in bytes
/// its header declares (block count x the header's block size, which need not be 4096).
pub(crate) fn decode<R: Read, W: Write + Seek>(r: &mut R, w: &mut W, p: &mut dyn Progress) -> io::Result<u64> {
    let mut fh = [0u8; FILE_HDR_LEN as usize];
    r.read_exact(&mut fh).map_err(truncated)?;
    if u32_at(&fh, 0) != MAGIC {
        return Err(bad_data("not an Android sparse image"));
    }
    if u16_at(&fh, 4) != 1 {
        return Err(bad_data("unsupported sparse image major version"));
    }
    let file_hdr = u16_at(&fh, 8) as u64;
    let chunk_hdr = u16_at(&fh, 10) as u64;
    let blk = u32_at(&fh, 12) as u64;
    let total = u32_at(&fh, 16) as u64;
    let nchunks = u32_at(&fh, 20);
    if file_hdr < 28 || chunk_hdr < 12 || blk == 0 || blk % 4 != 0 {
        return Err(bad_data("bad sparse image header"));
    }
    skip(r, file_hdr - 28)?;
    w.seek(SeekFrom::Start(0))?;

    let mut done = 0u64;
    for _ in 0..nchunks {
        let mut ch = [0u8; CHUNK_HDR_LEN as usize];
        r.read_exact(&mut ch).map_err(truncated)?;
        skip(r, chunk_hdr - 12)?;
        let ty = u16_at(&ch, 0);
        let csz = u32_at(&ch, 4) as u64;
        let data_len = (u32_at(&ch, 8) as u64)
            .checked_sub(chunk_hdr)
            .ok_or_else(|| bad_data("bad sparse chunk size"))?;
        if done + csz > total {
            return Err(bad_data("sparse chunks exceed the image size"));
        }
        let bytes = csz * blk;
        match ty {
            RAW => {
                if data_len != bytes {
                    return Err(bad_data("RAW chunk size mismatch"));
                }
                copy_exact(r, w, bytes)?;
            }
            FILL => {
                if data_len != 4 {
                    return Err(bad_data("FILL chunk size mismatch"));
                }
                let mut v = [0u8; 4];
                r.read_exact(&mut v).map_err(truncated)?;
                write_fill(w, &v, bytes)?;
            }
            DONT_CARE => {
                if data_len != 0 {
                    return Err(bad_data("DONT_CARE chunk carries data"));
                }
                let n = i64::try_from(bytes).map_err(|_| bad_data("DONT_CARE chunk too large"))?;
                w.seek(SeekFrom::Current(n))?;
            }
            CRC32 => {
                if data_len != 4 {
                    return Err(bad_data("CRC32 chunk size mismatch"));
                }
                skip(r, 4)?; // not verified
            }
            _ => return Err(bad_data(format!("unknown sparse chunk type 0x{ty:04X}"))),
        }
        done += csz;
        if !p.step("sparse", done * blk, total * blk) {
            return Err(cancelled());
        }
    }
    if done != total {
        return Err(bad_data(format!("sparse chunks cover {done} blocks, header says {total}")));
    }
    Ok(total * blk) // u32 x u32 always fits in u64
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

fn skip<R: Read>(r: &mut R, n: u64) -> io::Result<()> {
    copy_exact(r, &mut io::sink(), n)
}

fn copy_exact<R: Read, W: Write + ?Sized>(r: &mut R, w: &mut W, n: u64) -> io::Result<()> {
    let mut lim = (&mut *r).take(n);
    if io::copy(&mut lim, w)? != n {
        return Err(bad_data("truncated sparse image"));
    }
    Ok(())
}

fn write_fill<W: Write>(w: &mut W, v: &[u8; 4], bytes: u64) -> io::Result<()> {
    let unit: Vec<u8> = v.iter().copied().cycle().take(FILL_BUF).collect();
    let mut left = bytes;
    while left > 0 {
        let n = left.min(FILL_BUF as u64) as usize;
        w.write_all(&unit[..n])?;
        left -= n as u64;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::progress::Silent;

    /// Blocks cycle through zero, repeated-u32 fill and pseudo-random data.
    pub(crate) fn sample_image(blocks: usize) -> Vec<u8> {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut out = Vec::with_capacity(blocks * BLOCK);
        for i in 0..blocks {
            match i % 4 {
                0 => out.extend(std::iter::repeat(0u8).take(BLOCK)),
                1 => out.extend((0..BLOCK / 4).flat_map(|_| 0xDEAD_BEEFu32.to_le_bytes())),
                _ => {
                    for _ in 0..BLOCK {
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        out.push(seed as u8);
                    }
                }
            }
        }
        out
    }

    struct Stop;
    impl Progress for Stop {
        fn step(&mut self, _: &str, _: u64, _: u64) -> bool {
            false
        }
    }

    #[test]
    fn raw_sparse_raw_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("system.img");
        let sparse = dir.path().join("system.sparse.img");
        let back = dir.path().join("back.img");
        let img = sample_image(64);
        fs::write(&raw, &img).unwrap();

        raw_to_sparse(&raw, &sparse, &mut Silent).unwrap();
        assert!(is_sparse(&sparse).unwrap());
        assert!(!is_sparse(&raw).unwrap());
        assert!(fs::metadata(&sparse).unwrap().len() < img.len() as u64);

        sparse_to_raw(&sparse, &back, &mut Silent).unwrap();
        assert_eq!(fs::read(&back).unwrap(), img);
    }

    #[test]
    fn honours_header_block_size() {
        // blk_sz 1024: one RAW block + 2 DONT_CARE blocks = 3072 bytes, not 3 x 4096
        let mut s = Vec::new();
        for v in [MAGIC, 0x0000_0001, 0x000C_001C, 1024, 3, 2, 0] {
            s.extend(v.to_le_bytes());
        }
        for (ty, n, len) in [(RAW, 1u32, 12 + 1024u32), (DONT_CARE, 2, 12)] {
            s.extend((ty as u32).to_le_bytes());
            s.extend(n.to_le_bytes());
            s.extend(len.to_le_bytes());
            if ty == RAW {
                s.extend([7u8; 1024]);
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let (sp, raw) = (dir.path().join("s.img"), dir.path().join("r.img"));
        fs::write(&sp, &s).unwrap();
        sparse_to_raw(&sp, &raw, &mut Silent).unwrap();
        let out = fs::read(&raw).unwrap();
        assert_eq!(out.len(), 3072);
        assert!(out[..1024].iter().all(|&b| b == 7) && out[1024..].iter().all(|&b| b == 0));
        s.truncate(s.len() - 100); // truncated input: the partial output is removed
        fs::write(&sp, &s).unwrap();
        assert!(sparse_to_raw(&sp, &raw, &mut Silent).is_err());
        assert!(!raw.exists());
    }

    #[test]
    fn rejects_size_not_multiple_of_block() {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("odd.img");
        fs::write(&raw, vec![7u8; BLOCK + 1]).unwrap();
        let err = raw_to_sparse(&raw, &dir.path().join("out.img"), &mut Silent).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn rejects_non_sparse_input() {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("raw.img");
        fs::write(&raw, sample_image(4)).unwrap();
        let err = sparse_to_raw(&raw, &dir.path().join("out.img"), &mut Silent).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn cancel_is_reported_as_interrupted() {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("raw.img");
        fs::write(&raw, sample_image(4)).unwrap();
        let err = raw_to_sparse(&raw, &dir.path().join("out.img"), &mut Stop).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    }
}
