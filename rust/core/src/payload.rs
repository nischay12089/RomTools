//! payload.bin / OTA.zip extraction (replaces the prebuilt `payload` dumper).
//! Format: AOSP update_engine `update_metadata.proto`, payload v2, full OTAs only.

use crate::progress::{cancelled, Capped, Progress};
use prost::Message;
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc;

// Only the fields we read; prost skips the rest. Tags from update_metadata.proto.
#[derive(Clone, PartialEq, Message)]
struct Extent {
    #[prost(uint64, tag = "1")]
    start_block: u64,
    #[prost(uint64, tag = "2")]
    num_blocks: u64,
}

#[derive(Clone, PartialEq, Message)]
struct InstallOperation {
    // plain int32, not an enum, so unknown types reach the Unsupported branch
    #[prost(int32, tag = "1")]
    r#type: i32,
    #[prost(uint64, tag = "2")]
    data_offset: u64,
    #[prost(uint64, tag = "3")]
    data_length: u64,
    #[prost(message, repeated, tag = "6")]
    dst_extents: Vec<Extent>,
    #[prost(bytes = "vec", tag = "8")]
    data_sha256_hash: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
struct PartitionInfo {
    #[prost(uint64, tag = "1")]
    size: u64,
    #[prost(bytes = "vec", tag = "2")]
    hash: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
struct PartitionUpdate {
    #[prost(string, tag = "1")]
    partition_name: String,
    #[prost(message, optional, tag = "7")]
    new_partition_info: Option<PartitionInfo>,
    #[prost(message, repeated, tag = "8")]
    operations: Vec<InstallOperation>,
}

#[derive(Clone, PartialEq, Message)]
struct DeltaArchiveManifest {
    #[prost(uint32, optional, tag = "3")]
    block_size: Option<u32>,
    #[prost(uint32, tag = "12")]
    minor_version: u32,
    #[prost(message, repeated, tag = "13")]
    partitions: Vec<PartitionUpdate>,
}

const REPLACE: i32 = 0;
const REPLACE_BZ: i32 = 1;
const ZERO: i32 = 6;
const DISCARD: i32 = 7;
const REPLACE_XZ: i32 = 8;
// Newer AOSP only (not in LineageOS 22.1's proto); a wrong guess fails on the zstd magic, not silently.
const REPLACE_ZSTD: i32 = 14;

/// Larger than any real partition; bounds set_len/seek offsets from a forged manifest.
const MAX_PART: u64 = 256 << 30;
/// Largest data one operation may carry or decompress to (full OTAs use 2 MiB chunks).
const MAX_OP: u64 = 256 << 20;

const HEADER_LEN: u64 = 24; // magic + u64 version + u64 manifest_size + u32 metadata_signature_size

#[derive(Debug, Clone, PartialEq)]
pub struct PartInfo {
    pub name: String,
    pub size: u64,
    pub op_count: usize,
}

pub struct Payload {
    file: PathBuf, // payload.bin, the OTA zip itself (stored entry), or a temp extract
    data_base: u64,
    block_size: u64,
    parts: Vec<PartitionUpdate>,
    temp: Option<PathBuf>,
}

impl Drop for Payload {
    fn drop(&mut self) {
        if let Some(t) = &self.temp {
            let _ = fs::remove_file(t);
        }
    }
}

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// Open a payload.bin or an OTA zip containing payload.bin.
pub fn open(path: &Path) -> io::Result<Payload> {
    let mut magic = [0u8; 4];
    File::open(path)?.read_exact(&mut magic)?;
    let (file, base, temp) = match &magic {
        b"CrAU" => (path.to_path_buf(), 0, None),
        b"PK\x03\x04" => from_zip(path)?,
        _ => return Err(bad(format!("{}: not a payload.bin or OTA zip", path.display()))),
    };
    // Build the Payload first so Drop cleans the temp file on a parse error.
    let mut pl = Payload { file, data_base: 0, block_size: 4096, parts: Vec::new(), temp };
    let mut f = File::open(&pl.file)?;
    f.seek(SeekFrom::Start(base))?;
    let mut h = [0u8; HEADER_LEN as usize];
    f.read_exact(&mut h)?;
    if &h[..4] != b"CrAU" {
        return Err(bad("payload.bin: bad magic"));
    }
    let version = u64::from_be_bytes(h[4..12].try_into().unwrap());
    if version != 2 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("payload version {version} not supported (only v2)"),
        ));
    }
    let manifest_size = u64::from_be_bytes(h[12..20].try_into().unwrap());
    let sig_size = u32::from_be_bytes(h[20..24].try_into().unwrap()) as u64;
    if manifest_size > 256 << 20 {
        return Err(bad(format!("payload manifest too large ({manifest_size} bytes)")));
    }
    let mut m = vec![0u8; manifest_size as usize];
    f.read_exact(&mut m)?;
    let man = DeltaArchiveManifest::decode(&m[..]).map_err(|e| bad(format!("payload manifest: {e}")))?;
    pl.block_size = match man.block_size {
        Some(b) if b > 0 => b as u64,
        _ => 4096,
    };
    pl.data_base = base + HEADER_LEN + manifest_size + sig_size;
    pl.parts = man.partitions;
    Ok(pl)
}

/// OTA zips store payload.bin uncompressed: read it in place. Deflated → extract beside the zip.
fn from_zip(path: &Path) -> io::Result<(PathBuf, u64, Option<PathBuf>)> {
    let mut z = zip::ZipArchive::new(File::open(path)?).map_err(|e| bad(format!("{}: {e}", path.display())))?;
    let mut e = z.by_name("payload.bin").map_err(|e| {
        io::Error::new(io::ErrorKind::NotFound, format!("payload.bin in {}: {e}", path.display()))
    })?;
    if e.compression() == zip::CompressionMethod::Stored {
        return Ok((path.to_path_buf(), e.data_start(), None));
    }
    // Unique name + create_new: never truncate (or later delete) a file we did not create.
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let (mut out, tmp) = loop {
        let tmp = path.with_extension(format!("payload-{}-{}.tmp", std::process::id(), SEQ.fetch_add(1, Relaxed)));
        match OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(f) => break (f, tmp),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    if let Err(err) = io::copy(&mut e, &mut out) {
        drop(out);
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok((tmp.clone(), 0, Some(tmp)))
}

fn op_supported(t: i32) -> bool {
    matches!(t, REPLACE | REPLACE_BZ | REPLACE_XZ | REPLACE_ZSTD | ZERO | DISCARD)
}

/// Decompress into `out`, failing as soon as the output would exceed `want` bytes.
fn decompress(t: i32, blob: &[u8], want: usize, out: &mut Vec<u8>) -> io::Result<()> {
    let mut w = Capped { out, cap: want };
    match t {
        REPLACE_BZ => {
            io::copy(&mut bzip2::read::MultiBzDecoder::new(blob), &mut w)?;
        }
        REPLACE_XZ => lzma_rs::xz_decompress(&mut &blob[..], &mut w).map_err(|e| bad(format!("xz: {e:?}")))?,
        REPLACE_ZSTD => {
            // StreamingDecoder stops after one frame; loop for concatenated frames
            let mut s = blob;
            while !s.is_empty() {
                let mut d = ruzstd::decoding::StreamingDecoder::new(&mut s).map_err(|e| bad(format!("zstd: {e}")))?;
                io::copy(&mut d, &mut w)?;
            }
        }
        _ => unreachable!("checked by op_supported"),
    }
    Ok(())
}

/// Byte offset just past extent `e`, or None on overflow.
fn ext_end(e: &Extent, bs: u64) -> Option<u64> {
    e.start_block.checked_add(e.num_blocks)?.checked_mul(bs)
}

fn write_extents(out: &mut File, ext: &[Extent], bs: u64, mut data: &[u8]) -> io::Result<()> {
    let want: u64 = ext.iter().map(|e| e.num_blocks * bs).sum();
    // full OTAs are block-aligned; a mismatch means a truncated/corrupt blob, never silently zero-fill
    if data.len() as u64 != want {
        return Err(bad(format!("operation data is {} bytes, destination extents need {want}", data.len())));
    }
    for e in ext {
        let n = (e.num_blocks * bs) as usize;
        out.seek(SeekFrom::Start(e.start_block * bs))?;
        out.write_all(&data[..n])?;
        data = &data[n..];
    }
    Ok(())
}

impl Payload {
    fn part_size(&self, u: &PartitionUpdate) -> u64 {
        match &u.new_partition_info {
            Some(i) if i.size > 0 => i.size,
            _ => u.operations.iter().flat_map(|o| &o.dst_extents).map(|e| ext_end(e, self.block_size).unwrap_or(u64::MAX)).max().unwrap_or(0),
        }
    }

    pub fn partitions(&self) -> Vec<PartInfo> {
        self.parts
            .iter()
            .map(|u| PartInfo { name: u.partition_name.clone(), size: self.part_size(u), op_count: u.operations.len() })
            .collect()
    }

    /// Extract `only` (or all) partitions to `<out_dir>/<name>.img` with `threads` workers.
    pub fn extract(
        &self,
        out_dir: &Path,
        only: Option<&[String]>,
        threads: usize,
        verify: bool,
        p: &mut dyn Progress,
    ) -> io::Result<Vec<PathBuf>> {
        let sel: Vec<&PartitionUpdate> = match only {
            None => self.parts.iter().collect(),
            Some(names) => names
                .iter()
                .map(|n| {
                    self.parts.iter().find(|u| &u.partition_name == n).ok_or_else(|| {
                        io::Error::new(io::ErrorKind::NotFound, format!("partition {n} not in payload"))
                    })
                })
                .collect::<io::Result<_>>()?,
        };
        // Check everything before writing anything, so no half-written images are left.
        let file_len = fs::metadata(&self.file)?.len();
        let mut names = HashSet::new();
        for u in &sel {
            if let Some(o) = u.operations.iter().find(|o| !op_supported(o.r#type)) {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!("{}: incremental OTA not supported (operation type {})", u.partition_name, o.r#type),
                ));
            }
            let name = crate::project::safe_name(&u.partition_name)?;
            if !names.insert(name) {
                return Err(bad(format!("partition {name} appears twice")));
            }
            self.check_ops(u, file_len)?;
        }
        fs::create_dir_all(out_dir)?;
        let total: u64 = sel.iter().map(|u| self.part_size(u)).sum();
        let next = AtomicUsize::new(0);
        let stop = AtomicBool::new(false);
        let mut user_cancel = false;
        let (tx, rx) = mpsc::channel::<(usize, u64)>();

        let results: Vec<io::Result<Vec<(usize, PathBuf)>>> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..threads.clamp(1, sel.len().max(1)))
                .map(|_| {
                    let (tx, next, stop, sel) = (tx.clone(), &next, &stop, &sel);
                    s.spawn(move || {
                        let mut done = Vec::new();
                        loop {
                            let i = next.fetch_add(1, Relaxed);
                            if i >= sel.len() {
                                return Ok(done);
                            }
                            match self.extract_one(sel[i], out_dir, verify, stop, &|n| {
                                let _ = tx.send((i, n));
                            }) {
                                Ok(path) => done.push((i, path)),
                                Err(e) => {
                                    stop.store(true, Relaxed);
                                    return Err(e);
                                }
                            }
                        }
                    })
                })
                .collect();
            drop(tx); // else the receive loop below never ends
            let mut done = 0u64;
            for (i, n) in rx {
                done += n;
                if !user_cancel && !p.step(&sel[i].partition_name, done, total) {
                    user_cancel = true;
                    stop.store(true, Relaxed);
                }
            }
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err(io::Error::other("payload worker panicked"))))
                .collect()
        });

        let mut out = Vec::new();
        let mut first_err: Option<io::Error> = None;
        for r in results {
            match r {
                Ok(v) => out.extend(v),
                // a real error beats the "cancelled" its siblings return after it
                Err(e) if first_err.as_ref().is_none_or(|f| f.kind() == io::ErrorKind::Interrupted) => first_err = Some(e),
                Err(_) => {}
            }
        }
        if let Some(e) = first_err {
            return Err(e);
        }
        if user_cancel {
            return Err(cancelled());
        }
        out.sort_by_key(|(i, _)| *i);
        Ok(out.into_iter().map(|(_, p)| p).collect())
    }

    /// Untrusted manifest: every extent inside the partition, every blob inside the file,
    /// every operation's data size bounded, all with checked math.
    fn check_ops(&self, u: &PartitionUpdate, file_len: u64) -> io::Result<()> {
        let (name, bs, size) = (&u.partition_name, self.block_size, self.part_size(u));
        if size > MAX_PART {
            return Err(bad(format!("{name}: partition size {size} is not plausible")));
        }
        let limit = size.next_multiple_of(bs); // tolerate a final partial block, as before
        for (idx, o) in u.operations.iter().enumerate() {
            let mut want = 0u64;
            for e in &o.dst_extents {
                let end = ext_end(e, bs).filter(|&end| end <= limit);
                want = end
                    .and_then(|end| want.checked_add(end - e.start_block * bs))
                    .ok_or_else(|| bad(format!("{name}: operation {idx} writes outside the partition")))?;
            }
            if o.r#type == ZERO || o.r#type == DISCARD {
                continue;
            }
            let end = self.data_base.checked_add(o.data_offset).and_then(|x| x.checked_add(o.data_length));
            if end.is_none_or(|end| end > file_len) {
                return Err(bad(format!("{name}: operation {idx} data lies outside the payload")));
            }
            if want > MAX_OP || o.data_length > MAX_OP || (o.r#type == REPLACE && o.data_length != want) {
                return Err(bad(format!("{name}: operation {idx} has a bad data size")));
            }
        }
        Ok(())
    }

    fn extract_one(
        &self,
        u: &PartitionUpdate,
        out_dir: &Path,
        verify: bool,
        stop: &AtomicBool,
        report: &dyn Fn(u64),
    ) -> io::Result<PathBuf> {
        let name = &u.partition_name;
        let path = out_dir.join(format!("{name}.img"));
        let bs = self.block_size;
        let size = self.part_size(u);
        let r = (|| {
            let mut src = File::open(&self.file)?;
            let mut out = OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&path)?;
            out.set_len(size)?; // zero-filled, so ZERO/DISCARD need no writes
            let (mut blob, mut data) = (Vec::new(), Vec::new());
            for (idx, op) in u.operations.iter().enumerate() {
                if stop.load(Relaxed) {
                    return Err(cancelled());
                }
                if op.r#type != ZERO && op.r#type != DISCARD {
                    blob.resize(op.data_length as usize, 0);
                    src.seek(SeekFrom::Start(self.data_base + op.data_offset))?;
                    src.read_exact(&mut blob)?;
                    // data_sha256_hash covers the blob as stored, before decompression
                    if verify && !op.data_sha256_hash.is_empty() && Sha256::digest(&blob)[..] != op.data_sha256_hash[..] {
                        return Err(bad(format!("{name}: operation {idx} data hash mismatch")));
                    }
                    let bytes: &[u8] = if op.r#type == REPLACE {
                        &blob
                    } else {
                        data.clear();
                        let want = op.dst_extents.iter().map(|e| e.num_blocks * bs).sum::<u64>() as usize; // bounded by check_ops
                        decompress(op.r#type, &blob, want, &mut data).map_err(|e| bad(format!("{name}: operation {idx}: {e}")))?;
                        &data
                    };
                    write_extents(&mut out, &op.dst_extents, bs, bytes)?;
                }
                report(op.dst_extents.iter().map(|e| e.num_blocks * bs).sum());
            }
            if let Some(info) = u.new_partition_info.as_ref().filter(|i| verify && !i.hash.is_empty()) {
                out.seek(SeekFrom::Start(0))?;
                let mut h = Sha256::new();
                io::copy(&mut io::BufReader::with_capacity(1 << 20, (&out).take(size)), &mut h)?;
                if h.finalize()[..] != info.hash[..] {
                    return Err(bad(format!("{name}: partition hash mismatch")));
                }
            }
            out.flush()
        })();
        if r.is_err() {
            let _ = fs::remove_file(&path);
        }
        r.map(|_| path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progress::Silent;

    const BS: usize = 4096;

    fn sha(b: &[u8]) -> Vec<u8> {
        Sha256::digest(b).to_vec()
    }
    fn op(t: i32, ext: &[(u64, u64)]) -> InstallOperation {
        InstallOperation {
            r#type: t,
            dst_extents: ext.iter().map(|&(s, n)| Extent { start_block: s, num_blocks: n }).collect(),
            ..Default::default()
        }
    }
    fn pattern(seed: u8, len: usize) -> Vec<u8> {
        (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
    }
    fn bz(d: &[u8]) -> Vec<u8> {
        let mut e = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::best());
        e.write_all(d).unwrap();
        e.finish().unwrap()
    }
    fn xz(d: &[u8]) -> Vec<u8> {
        let mut o = Vec::new();
        lzma_rs::xz_compress(&mut &d[..], &mut o).unwrap();
        o
    }

    type Part = (&'static str, Vec<(InstallOperation, Vec<u8>)>, Vec<u8>);

    fn build(parts: Vec<Part>) -> Vec<u8> {
        let mut data = Vec::new();
        let mut pus = Vec::new();
        for (name, ops, img) in parts {
            let mut operations = Vec::new();
            for (mut o, blob) in ops {
                if !blob.is_empty() {
                    o.data_offset = data.len() as u64;
                    o.data_length = blob.len() as u64;
                    o.data_sha256_hash = sha(&blob);
                    data.extend(blob);
                }
                operations.push(o);
            }
            pus.push(PartitionUpdate {
                partition_name: name.into(),
                new_partition_info: Some(PartitionInfo { size: img.len() as u64, hash: sha(&img) }),
                operations,
            });
        }
        let m = DeltaArchiveManifest { block_size: Some(BS as u32), minor_version: 0, partitions: pus }.encode_to_vec();
        let sig = [0xAAu8; 7]; // fake metadata signature, must be skipped
        let mut f = b"CrAU".to_vec();
        f.extend(2u64.to_be_bytes());
        f.extend((m.len() as u64).to_be_bytes());
        f.extend((sig.len() as u32).to_be_bytes());
        f.extend(m);
        f.extend(sig);
        f.extend(data);
        f
    }

    /// system: [A A | 0 | B]  (REPLACE, ZERO, REPLACE_XZ)
    /// vendor: [C2 | 0 | C1]  (REPLACE_BZ over two non-contiguous extents, DISCARD)
    fn sample() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let a = pattern(1, 2 * BS);
        let b = pattern(2, BS);
        let c = pattern(3, 2 * BS);
        let mut sys = a.clone();
        sys.extend(vec![0; BS]);
        sys.extend(&b);
        let mut ven = c[BS..].to_vec();
        ven.extend(vec![0; BS]);
        ven.extend(&c[..BS]);
        let pl = build(vec![
            (
                "system",
                vec![(op(REPLACE, &[(0, 2)]), a), (op(ZERO, &[(2, 1)]), vec![]), (op(REPLACE_XZ, &[(3, 1)]), xz(&b))],
                sys.clone(),
            ),
            ("vendor", vec![(op(REPLACE_BZ, &[(2, 1), (0, 1)]), bz(&c)), (op(DISCARD, &[(1, 1)]), vec![])], ven.clone()),
        ]);
        (pl, sys, ven)
    }

    #[test]
    fn manifest_tags_match_proto() {
        // block_size = field 3 varint → 0x18; partitions = field 13 len-delimited → 0x6a
        let m = DeltaArchiveManifest {
            block_size: Some(4096),
            minor_version: 0,
            partitions: vec![PartitionUpdate { partition_name: "a".into(), ..Default::default() }],
        };
        assert_eq!(m.encode_to_vec(), [0x18, 0x80, 0x20, 0x6a, 0x03, 0x0a, 0x01, b'a']);
        let o = InstallOperation { r#type: 8, data_offset: 1, data_length: 2, dst_extents: vec![Extent { start_block: 3, num_blocks: 4 }], data_sha256_hash: vec![9] };
        assert_eq!(o.encode_to_vec(), [0x08, 8, 0x10, 1, 0x18, 2, 0x32, 4, 0x08, 3, 0x10, 4, 0x42, 1, 9]);
        let i = PartitionInfo { size: 5, hash: vec![7] };
        assert_eq!(i.encode_to_vec(), [0x08, 5, 0x12, 1, 7]);
        // new_partition_info = 7 (0x3a), operations = 8 (0x42)
        let u = PartitionUpdate { partition_name: String::new(), new_partition_info: Some(PartitionInfo::default()), operations: vec![InstallOperation::default()] };
        assert_eq!(u.encode_to_vec(), [0x3a, 0, 0x42, 0]);
    }

    #[test]
    fn extract_raw_payload() {
        let d = tempfile::tempdir().unwrap();
        let (pl, sys, ven) = sample();
        let pb = d.path().join("payload.bin");
        fs::write(&pb, &pl).unwrap();
        let p = open(&pb).unwrap();
        assert_eq!(
            p.partitions(),
            vec![
                PartInfo { name: "system".into(), size: 4 * BS as u64, op_count: 3 },
                PartInfo { name: "vendor".into(), size: 3 * BS as u64, op_count: 2 },
            ]
        );
        let out = d.path().join("out");
        let files = p.extract(&out, None, 2, true, &mut Silent).unwrap();
        assert_eq!(files, vec![out.join("system.img"), out.join("vendor.img")]);
        assert_eq!(fs::read(out.join("system.img")).unwrap(), sys);
        assert_eq!(fs::read(out.join("vendor.img")).unwrap(), ven);

        let out2 = d.path().join("out2");
        let files = p.extract(&out2, Some(&["vendor".into()]), 4, false, &mut Silent).unwrap();
        assert_eq!(files, vec![out2.join("vendor.img")]);
        assert!(!out2.join("system.img").exists());
        assert_eq!(p.extract(&out2, Some(&["nope".into()]), 1, false, &mut Silent).unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn extract_from_zip_stored_and_deflated() {
        let (pl, sys, ven) = sample();
        let raw_dir = tempfile::tempdir().unwrap();
        fs::write(raw_dir.path().join("payload.bin"), &pl).unwrap();
        let meta_len = open(&raw_dir.path().join("payload.bin")).unwrap().data_base; // header+manifest+sig
        use zip::CompressionMethod::{Deflated, Stored};
        // (method, zip64) — real multi-GB OTAs carry a zip64 local extra field
        for (method, z64) in [(Stored, false), (Stored, true), (Deflated, false)] {
            let d = tempfile::tempdir().unwrap();
            let zp = d.path().join("ota.zip");
            let mut z = zip::ZipWriter::new(File::create(&zp).unwrap());
            let opts = zip::write::SimpleFileOptions::default().compression_method(method).large_file(z64);
            z.start_file("META-INF/com/android/metadata", opts).unwrap();
            z.write_all(b"ota-type=AB\n").unwrap();
            z.start_file("payload.bin", opts).unwrap();
            z.write_all(&pl).unwrap();
            z.finish().unwrap();

            let p = open(&zp).unwrap();
            if method == Stored {
                // read in place: the recorded offset must point at the real payload
                assert!(p.temp.is_none());
                let mut f = File::open(&zp).unwrap();
                f.seek(SeekFrom::Start(p.data_base - meta_len)).unwrap();
                let mut m = [0u8; 4];
                f.read_exact(&mut m).unwrap();
                assert_eq!(&m, b"CrAU");
                assert!(p.data_base > meta_len, "payload should not be at zip offset 0");
            }
            let out = d.path().join("out");
            p.extract(&out, None, 2, true, &mut Silent).unwrap();
            assert_eq!(fs::read(out.join("system.img")).unwrap(), sys);
            assert_eq!(fs::read(out.join("vendor.img")).unwrap(), ven);
            let temp = p.temp.clone();
            drop(p);
            assert!(temp.is_none_or(|t| !t.exists()), "temp payload left behind");
        }
    }

    #[test]
    fn incremental_is_rejected_before_writing() {
        let d = tempfile::tempdir().unwrap();
        let pl = build(vec![("odm", vec![(op(4 /* SOURCE_COPY */, &[(0, 1)]), vec![])], vec![0; BS])]);
        let pb = d.path().join("payload.bin");
        fs::write(&pb, pl).unwrap();
        let e = open(&pb).unwrap().extract(d.path(), None, 1, false, &mut Silent).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Unsupported);
        assert!(e.to_string().contains("odm") && e.to_string().contains("incremental"), "{e}");
        assert!(!d.path().join("odm.img").exists());
    }

    fn extract_err(pl: Vec<u8>, out: &Path) -> io::Error {
        let pb = out.parent().unwrap().join("payload.bin");
        fs::create_dir_all(out.parent().unwrap()).unwrap();
        fs::write(&pb, pl).unwrap();
        open(&pb).unwrap().extract(out, None, 2, false, &mut Silent).unwrap_err()
    }

    #[test]
    fn rejects_path_escape_and_duplicate_names() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("a/b/out");
        let one = || vec![(op(REPLACE, &[(0, 1)]), pattern(9, BS))];
        let e = extract_err(build(vec![("../ESC", one(), vec![0; BS])]), &out);
        assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{e}");
        assert!(!d.path().join("a/b/ESC.img").exists() && !out.exists());
        let e = extract_err(build(vec![("sys", one(), vec![0; BS]), ("sys", one(), vec![0; BS])]), &out);
        assert!(e.to_string().contains("twice"), "{e}");
    }

    #[test]
    fn rejects_huge_data_length_without_allocating() {
        let d = tempfile::tempdir().unwrap();
        let mut o = op(REPLACE, &[(0, 1)]);
        o.data_length = 1 << 60; // blob-less, so `build` keeps the forged length
        let e = extract_err(build(vec![("system", vec![(o, vec![])], vec![0; BS])]), &d.path().join("o/out"));
        assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{e}");
        // decompression bomb: 64 blocks of bzip2 for a 1-block extent
        let e = extract_err(build(vec![("system", vec![(op(REPLACE_BZ, &[(0, 1)]), bz(&vec![0; 64 * BS]))], vec![0; BS])]), &d.path().join("p/out"));
        assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{e}");
    }

    #[test]
    fn rejects_overflowing_or_outside_extents() {
        let d = tempfile::tempdir().unwrap();
        for (k, ext) in [(u64::MAX / 2, 4), (1, 1)].into_iter().enumerate() {
            let pl = build(vec![("system", vec![(op(ZERO, &[ext]), vec![])], vec![0; BS])]);
            let e = extract_err(pl, &d.path().join(format!("{k}/out")));
            assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{e}");
        }
    }

    #[test]
    fn verify_catches_corruption_and_cancel_works() {
        let d = tempfile::tempdir().unwrap();
        let (mut pl, _, _) = sample();
        *pl.last_mut().unwrap() ^= 0xFF; // corrupt the last blob (vendor's bz2)
        let pb = d.path().join("payload.bin");
        fs::write(&pb, &pl).unwrap();
        let p = open(&pb).unwrap();
        let e = p.extract(&d.path().join("o"), Some(&["vendor".into()]), 1, true, &mut Silent).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        assert!(!d.path().join("o/vendor.img").exists(), "partial image left behind");

        struct Stop;
        impl Progress for Stop {
            fn step(&mut self, _: &str, _: u64, _: u64) -> bool {
                false
            }
        }
        let e = p.extract(&d.path().join("c"), Some(&["system".into()]), 1, false, &mut Stop).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
    }
}
