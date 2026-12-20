//! super.img (AOSP liblp dynamic-partition metadata): read, list, unpack (lpunpack) and
//! repack (lpmake, as upstream `super_r` drives it). Works on RAW super images only;
//! sparse / sparsechunk / zstd / dat.br inputs are converted by the caller first.
//!
//! On-disk layout (system/core/fs_mgr/liblp/include/liblp/metadata_format.h):
//! 0..4096 reserved | primary geometry @4096 | backup geometry @8192 |
//! primary metadata x slots | backup metadata x slots | partition data (aligned).

use crate::progress::{cancelled, remove_on_err, Progress};
use crate::project::safe_name;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::collections::HashSet;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const SECTOR: u64 = 512;
const RESERVED: u64 = 4096; // LP_PARTITION_RESERVED_BYTES
const GEOMETRY_SIZE: u64 = 4096; // LP_METADATA_GEOMETRY_SIZE
const GEOMETRY_MAGIC: u32 = 0x616c_4467;
const GEOMETRY_STRUCT: usize = 52;
const HEADER_MAGIC: u32 = 0x414c_5030;
const MAJOR: u16 = 10;
const HEADER_V1_0: usize = 128;
const HEADER_V1_2: usize = 256;
const PART_SZ: usize = 52;
const EXTENT_SZ: usize = 24;
const GROUP_SZ: usize = 48;
const BDEV_SZ: usize = 64;
const NAME_LEN: usize = 36;
const BLOCK: u64 = 4096; // logical block size lpmake uses
const ALIGN: u64 = 1 << 20; // kDefaultPartitionAlignment; upstream passes first_sector*512 = 1 MiB
const BUF: usize = 1 << 20;
/// The geometry checksum is unkeyed, so a forged metadata_max_size must not drive allocation.
/// lpmake's default is 65536.
const MAX_METADATA: u32 = 1 << 20;

pub const TARGET_LINEAR: u32 = 0;
pub const TARGET_ZERO: u32 = 1;
pub const ATTR_READONLY: u32 = 1;
pub const FLAG_VIRTUAL_AB: u32 = 1; // LP_HEADER_FLAG_VIRTUAL_AB_DEVICE

#[derive(Debug, Clone, PartialEq)]
pub struct Geometry {
    pub metadata_max_size: u32,
    pub metadata_slot_count: u32,
    pub logical_block_size: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Partition {
    pub name: String,
    pub attrs: u32,
    pub first_extent: u32,
    pub num_extents: u32,
    pub group: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Extent {
    pub num_sectors: u64,
    pub target_type: u32,
    pub target_data: u64,
    pub target_source: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub name: String,
    pub flags: u32,
    pub max_size: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlockDevice {
    pub first_logical_sector: u64,
    pub alignment: u32,
    pub alignment_offset: u32,
    pub size: u64,
    pub name: String,
    pub flags: u32,
}

/// Parsed, checksum-verified metadata of one slot.
#[derive(Debug, Clone, PartialEq)]
pub struct LpMetadata {
    pub geometry: Geometry,
    pub major: u16,
    pub minor: u16,
    pub flags: u32,
    pub partitions: Vec<Partition>,
    pub extents: Vec<Extent>,
    pub groups: Vec<Group>,
    pub block_devices: Vec<BlockDevice>,
}

impl LpMetadata {
    pub fn partition_size(&self, p: &Partition) -> u64 {
        // parse_metadata checked each extent; saturate the sum anyway (public, no Result)
        self.part_extents(p).iter().fold(0u64, |a, e| a.saturating_add(e.num_sectors.saturating_mul(SECTOR)))
    }
    fn part_extents(&self, p: &Partition) -> &[Extent] {
        let a = p.first_extent as usize;
        &self.extents[a..a + p.num_extents as usize]
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PartInfo {
    pub name: String,
    pub group: String,
    pub size: u64,
    pub attrs: u32,
}

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}
fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes(b[o..o + 2].try_into().unwrap())
}
fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}
fn name_at(b: &[u8], o: usize) -> String {
    let n = &b[o..o + NAME_LEN];
    let end = n.iter().position(|&c| c == 0).unwrap_or(NAME_LEN);
    String::from_utf8_lossy(&n[..end]).into_owned()
}
fn sha(b: &[u8]) -> [u8; 32] {
    Sha256::digest(b).into()
}
fn read_at(f: &mut File, off: u64, len: usize) -> io::Result<Vec<u8>> {
    let mut b = vec![0u8; len];
    f.seek(SeekFrom::Start(off))?;
    f.read_exact(&mut b)?;
    Ok(b)
}

fn parse_geometry(b: &[u8]) -> io::Result<Geometry> {
    if u32_at(b, 0) != GEOMETRY_MAGIC {
        return Err(bad("lp: bad geometry magic (not a raw super image?)"));
    }
    if u32_at(b, 4) as usize != GEOMETRY_STRUCT {
        return Err(bad("lp: bad geometry struct size"));
    }
    let mut c = b[..GEOMETRY_STRUCT].to_vec();
    c[8..40].fill(0);
    if sha(&c) != b[8..40] {
        return Err(bad("lp: geometry checksum mismatch"));
    }
    let g = Geometry {
        metadata_max_size: u32_at(b, 40),
        metadata_slot_count: u32_at(b, 44),
        logical_block_size: u32_at(b, 48),
    };
    if g.metadata_max_size == 0
        || g.metadata_max_size > MAX_METADATA
        || g.metadata_max_size as u64 % SECTOR != 0
        || g.metadata_slot_count == 0
    {
        return Err(bad("lp: invalid geometry values"));
    }
    Ok(g)
}

fn read_geometry(f: &mut File) -> io::Result<Geometry> {
    let primary = parse_geometry(&read_at(f, RESERVED, GEOMETRY_SIZE as usize)?);
    primary.or_else(|e| parse_geometry(&read_at(f, RESERVED + GEOMETRY_SIZE, GEOMETRY_SIZE as usize)?).map_err(|_| e))
}

fn primary_offset(g: &Geometry, slot: u32) -> u64 {
    RESERVED + GEOMETRY_SIZE * 2 + g.metadata_max_size as u64 * slot as u64
}
fn backup_offset(g: &Geometry, slot: u32) -> u64 {
    primary_offset(g, g.metadata_slot_count) + g.metadata_max_size as u64 * slot as u64
}

/// Parse one metadata copy (`b` = metadata_max_size bytes), verifying both sha256 checksums.
fn parse_metadata(b: &[u8], geometry: &Geometry) -> io::Result<LpMetadata> {
    if u32_at(b, 0) != HEADER_MAGIC {
        return Err(bad("lp: bad metadata header magic"));
    }
    let (major, minor) = (u16_at(b, 4), u16_at(b, 6));
    if major != MAJOR || minor > 2 {
        return Err(bad(format!("lp: unsupported metadata version {major}.{minor}")));
    }
    let hsize = u32_at(b, 8) as usize;
    if hsize != if minor < 2 { HEADER_V1_0 } else { HEADER_V1_2 } {
        return Err(bad("lp: bad metadata header size"));
    }
    let mut h = b[..hsize].to_vec();
    h[12..44].fill(0);
    if sha(&h) != b[12..44] {
        return Err(bad("lp: metadata header checksum mismatch"));
    }
    let tsize = u32_at(b, 44) as usize;
    if hsize + tsize > b.len() {
        return Err(bad("lp: metadata tables exceed metadata max size"));
    }
    let t = &b[hsize..hsize + tsize];
    if sha(t) != b[48..80] {
        return Err(bad("lp: metadata tables checksum mismatch"));
    }
    // Each table descriptor: offset, num_entries, entry_size (all relative to the tables blob).
    let table = |d: usize, esz: usize| -> io::Result<Vec<&[u8]>> {
        let (off, n, sz) = (u32_at(b, d) as usize, u32_at(b, d + 4) as usize, u32_at(b, d + 8) as usize);
        if sz != esz || off.checked_add(n.checked_mul(sz).unwrap_or(usize::MAX)).map_or(true, |e| e > tsize) {
            return Err(bad("lp: metadata table descriptor out of bounds"));
        }
        Ok((0..n).map(|i| &t[off + i * sz..off + (i + 1) * sz]).collect())
    };
    let partitions: Vec<Partition> = table(80, PART_SZ)?
        .iter()
        .map(|e| Partition {
            name: name_at(e, 0),
            attrs: u32_at(e, 36),
            first_extent: u32_at(e, 40),
            num_extents: u32_at(e, 44),
            group: u32_at(e, 48),
        })
        .collect();
    let extents: Vec<Extent> = table(92, EXTENT_SZ)?
        .iter()
        .map(|e| Extent {
            num_sectors: u64_at(e, 0),
            target_type: u32_at(e, 8),
            target_data: u64_at(e, 12),
            target_source: u32_at(e, 20),
        })
        .collect();
    let groups: Vec<Group> = table(104, GROUP_SZ)?
        .iter()
        .map(|e| Group { name: name_at(e, 0), flags: u32_at(e, 36), max_size: u64_at(e, 40) })
        .collect();
    let block_devices: Vec<BlockDevice> = table(116, BDEV_SZ)?
        .iter()
        .map(|e| BlockDevice {
            first_logical_sector: u64_at(e, 0),
            alignment: u32_at(e, 8),
            alignment_offset: u32_at(e, 12),
            size: u64_at(e, 16),
            name: name_at(e, 24),
            flags: u32_at(e, 60),
        })
        .collect();
    for e in &extents {
        if e.target_data.checked_add(e.num_sectors).and_then(|s| s.checked_mul(SECTOR)).is_none() {
            return Err(bad("lp: extent size overflows"));
        }
    }
    for p in &partitions {
        if p.first_extent as u64 + p.num_extents as u64 > extents.len() as u64 || p.group as usize >= groups.len() {
            return Err(bad(format!("lp: partition {} has invalid extent/group index", p.name)));
        }
    }
    Ok(LpMetadata {
        geometry: geometry.clone(),
        major,
        minor,
        flags: if minor >= 2 { u32_at(b, 128) } else { 0 },
        partitions,
        extents,
        groups,
        block_devices,
    })
}

/// Read and verify the metadata of `slot`, falling back to the backup copy like liblp.
pub fn read_metadata(super_img: &Path, slot: u32) -> io::Result<LpMetadata> {
    let mut f = File::open(super_img)?;
    let g = read_geometry(&mut f)?;
    if slot >= g.metadata_slot_count {
        return Err(bad(format!("lp: slot {slot} out of range (image has {})", g.metadata_slot_count)));
    }
    let len = g.metadata_max_size as usize;
    let primary = read_at(&mut f, primary_offset(&g, slot), len).and_then(|b| parse_metadata(&b, &g));
    primary.or_else(|e| {
        read_at(&mut f, backup_offset(&g, slot), len).and_then(|b| parse_metadata(&b, &g)).map_err(|_| e)
    })
}

pub fn list_partitions(super_img: &Path) -> io::Result<Vec<PartInfo>> {
    let m = read_metadata(super_img, 0)?;
    Ok(m.partitions
        .iter()
        .map(|p| PartInfo {
            name: p.name.clone(),
            group: m.groups[p.group as usize].name.clone(),
            size: m.partition_size(p),
            attrs: p.attrs,
        })
        .collect())
}

/// lpunpack: write `<name>.img` for every non-empty partition of slot 0 (or only those in `only`).
pub fn unpack(super_img: &Path, out_dir: &Path, only: Option<&[String]>, p: &mut dyn Progress) -> io::Result<Vec<PathBuf>> {
    let m = read_metadata(super_img, 0)?;
    let parts: Vec<&Partition> = m
        .partitions
        .iter()
        .filter(|x| x.num_extents > 0 && only.map_or(true, |o| o.iter().any(|n| *n == x.name)))
        .collect();
    // Untrusted names become file names: validate (and dedup) everything before writing.
    let super_len = fs::metadata(super_img)?.len();
    let mut names = HashSet::new();
    for x in &parts {
        if !names.insert(safe_name(&x.name)?) {
            return Err(bad(format!("lp: partition {} appears twice", x.name)));
        }
        if m.partition_size(x) > super_len {
            return Err(bad(format!("lp: partition {} is larger than the super image", x.name)));
        }
    }
    let total: u64 = parts.iter().fold(0u64, |a, x| a.saturating_add(m.partition_size(x)));
    fs::create_dir_all(out_dir)?;
    let mut src = File::open(super_img)?;
    let mut buf = vec![0u8; BUF];
    let (mut done, mut out) = (0u64, Vec::new());
    for part in parts {
        let path = out_dir.join(format!("{}.img", part.name));
        let dst = File::create(&path)?;
        remove_on_err(&path, unpack_one(&m, part, &mut src, dst, &mut buf, &mut done, total, p))?;
        out.push(path);
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn unpack_one(
    m: &LpMetadata,
    part: &Partition,
    src: &mut File,
    mut dst: File,
    buf: &mut [u8],
    done: &mut u64,
    total: u64,
    p: &mut dyn Progress,
) -> io::Result<()> {
    {
        for e in m.part_extents(part) {
            let zero = match e.target_type {
                TARGET_LINEAR if e.target_source == 0 => false,
                TARGET_ZERO => true,
                _ => return Err(io::Error::new(io::ErrorKind::Unsupported, format!("lp: {}: unsupported extent (type {}, source {})", part.name, e.target_type, e.target_source))),
            };
            if !zero {
                src.seek(SeekFrom::Start(e.target_data * SECTOR))?;
            }
            let mut left = e.num_sectors * SECTOR;
            while left > 0 {
                let n = left.min(BUF as u64) as usize;
                if zero {
                    buf[..n].fill(0);
                } else {
                    src.read_exact(&mut buf[..n])?;
                }
                dst.write_all(&buf[..n])?;
                left -= n as u64;
                *done += n as u64;
                if !p.step(&part.name, *done, total) {
                    return Err(cancelled());
                }
            }
        }
    }
    Ok(())
}

/// lpmake inputs, as upstream `super_r` builds them from the original super's lpdump.
#[derive(Debug, Clone)]
pub struct RepackSpec {
    pub super_size: u64,
    /// lpmake --metadata-size (65536 typical).
    pub metadata_size: u32,
    /// 2 for A-only, 3 for (virtual) A/B.
    pub metadata_slots: u32,
    /// Base group name, e.g. `qti_dynamic_partitions` (`_a`/`_b` is appended when `active_slot` is set).
    pub group_name: String,
    /// Group maximum size; 0 = unlimited.
    pub group_size: u64,
    /// Some('a'|'b'): partitions become `<name>_<slot>` in `<group>_<slot>`, and empty
    /// `<name>_<other>` partitions go in `<group>_<other>` (same max size), like super_r.
    pub active_slot: Option<char>,
    /// Header flag LP_HEADER_FLAG_VIRTUAL_AB_DEVICE (lpmake --virtual-ab); copy from the original super.
    pub virtual_ab: bool,
    /// super_r passes `none` (false); stock supers usually carry `readonly` (true).
    pub readonly: bool,
    /// (name, image). Names may already carry the active slot suffix.
    pub partitions: Vec<(String, PathBuf)>,
}

fn align_up(v: u64, a: u64) -> u64 {
    v.div_ceil(a) * a
}
fn put_name(b: &mut Vec<u8>, name: &str) {
    let mut n = [0u8; NAME_LEN];
    n[..name.len()].copy_from_slice(name.as_bytes());
    b.extend_from_slice(&n);
}

/// Serialized LpMetadataGeometry, padded to 4096 bytes.
fn geometry_blob(g: &Geometry) -> Vec<u8> {
    let mut b = Vec::with_capacity(GEOMETRY_SIZE as usize);
    b.extend_from_slice(&GEOMETRY_MAGIC.to_le_bytes());
    b.extend_from_slice(&(GEOMETRY_STRUCT as u32).to_le_bytes());
    b.extend_from_slice(&[0u8; 32]);
    for v in [g.metadata_max_size, g.metadata_slot_count, g.logical_block_size] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    let c = sha(&b);
    b[8..40].copy_from_slice(&c);
    b.resize(GEOMETRY_SIZE as usize, 0);
    b
}

/// writer.cpp SerializeMetadata: header + partitions, extents, groups, block_devices tables.
fn metadata_blob(m: &LpMetadata) -> Vec<u8> {
    let mut t = Vec::new();
    for p in &m.partitions {
        put_name(&mut t, &p.name);
        for v in [p.attrs, p.first_extent, p.num_extents, p.group] {
            t.extend_from_slice(&v.to_le_bytes());
        }
    }
    for e in &m.extents {
        t.extend_from_slice(&e.num_sectors.to_le_bytes());
        t.extend_from_slice(&e.target_type.to_le_bytes());
        t.extend_from_slice(&e.target_data.to_le_bytes());
        t.extend_from_slice(&e.target_source.to_le_bytes());
    }
    for g in &m.groups {
        put_name(&mut t, &g.name);
        t.extend_from_slice(&g.flags.to_le_bytes());
        t.extend_from_slice(&g.max_size.to_le_bytes());
    }
    for d in &m.block_devices {
        t.extend_from_slice(&d.first_logical_sector.to_le_bytes());
        t.extend_from_slice(&d.alignment.to_le_bytes());
        t.extend_from_slice(&d.alignment_offset.to_le_bytes());
        t.extend_from_slice(&d.size.to_le_bytes());
        put_name(&mut t, &d.name);
        t.extend_from_slice(&d.flags.to_le_bytes());
    }
    let hsize = if m.minor >= 2 { HEADER_V1_2 } else { HEADER_V1_0 };
    let mut h = Vec::with_capacity(hsize);
    h.extend_from_slice(&HEADER_MAGIC.to_le_bytes());
    h.extend_from_slice(&m.major.to_le_bytes());
    h.extend_from_slice(&m.minor.to_le_bytes());
    h.extend_from_slice(&(hsize as u32).to_le_bytes());
    h.extend_from_slice(&[0u8; 32]);
    h.extend_from_slice(&(t.len() as u32).to_le_bytes());
    h.extend_from_slice(&sha(&t));
    let mut off = 0u32;
    for (n, sz) in [
        (m.partitions.len(), PART_SZ),
        (m.extents.len(), EXTENT_SZ),
        (m.groups.len(), GROUP_SZ),
        (m.block_devices.len(), BDEV_SZ),
    ] {
        for v in [off, n as u32, sz as u32] {
            h.extend_from_slice(&v.to_le_bytes());
        }
        off += (n * sz) as u32;
    }
    if hsize == HEADER_V1_2 {
        h.extend_from_slice(&m.flags.to_le_bytes());
    }
    h.resize(hsize, 0);
    let c = sha(&h);
    h[12..44].copy_from_slice(&c);
    h.extend_from_slice(&t);
    h
}

/// Lay out the metadata exactly as lpmake's MetadataBuilder would; returns it with each
/// partition's (image path, image size, byte offset in super).
fn layout(spec: &RepackSpec) -> io::Result<(LpMetadata, Vec<(PathBuf, u64, u64)>)> {
    let inval = |m: String| io::Error::new(io::ErrorKind::InvalidInput, m);
    if spec.metadata_size == 0 || spec.metadata_size as u64 % SECTOR != 0 || spec.metadata_slots == 0 {
        return Err(inval("lp: metadata size must be a non-zero multiple of 512 and slots >= 1".into()));
    }
    let geometry = Geometry {
        metadata_max_size: spec.metadata_size,
        metadata_slot_count: spec.metadata_slots,
        logical_block_size: BLOCK as u32,
    };
    let reserved = RESERVED + (GEOMETRY_SIZE + spec.metadata_size as u64 * spec.metadata_slots as u64) * 2;
    let first_sector = align_up(reserved, ALIGN) / SECTOR;
    let last_sector = spec.super_size / SECTOR;

    let mut groups = vec![Group { name: "default".into(), flags: 0, max_size: 0 }];
    let (suffix, other) = match spec.active_slot {
        Some(s @ ('a' | 'b')) => (format!("_{s}"), Some(if s == 'a' { "_b" } else { "_a" })),
        Some(s) => return Err(inval(format!("lp: active slot must be 'a' or 'b', got {s:?}"))),
        None => (String::new(), None),
    };
    let base = match other {
        Some(_) => spec.group_name.strip_suffix("_a").or(spec.group_name.strip_suffix("_b")).unwrap_or(&spec.group_name),
        None => &spec.group_name,
    };
    groups.push(Group { name: format!("{base}{suffix}"), flags: 0, max_size: spec.group_size });
    if let Some(o) = other {
        groups.push(Group { name: format!("{base}{o}"), flags: 0, max_size: spec.group_size });
    }

    let attrs = if spec.readonly { ATTR_READONLY } else { 0 };
    let (mut partitions, mut extents, mut data) = (Vec::new(), Vec::new(), Vec::new());
    let (mut cursor, mut group_used) = (first_sector, 0u64);
    let mut bases = Vec::new();
    for (name, path) in &spec.partitions {
        let base = name.strip_suffix(suffix.as_str()).filter(|_| !suffix.is_empty()).unwrap_or(name);
        let size = fs::metadata(path)?.len();
        let alloc = align_up(size, BLOCK);
        let first_extent = extents.len() as u32;
        if alloc > 0 {
            let start = align_up(cursor * SECTOR, ALIGN) / SECTOR;
            cursor = start + alloc / SECTOR;
            if cursor > last_sector {
                return Err(inval(format!("lp: partitions do not fit: {} needs super > {} bytes, super size is {}", name, cursor * SECTOR, spec.super_size)));
            }
            extents.push(Extent { num_sectors: alloc / SECTOR, target_type: TARGET_LINEAR, target_data: start, target_source: 0 });
            data.push((path.clone(), size, start * SECTOR));
        }
        group_used += alloc;
        partitions.push(Partition { name: format!("{base}{suffix}"), attrs, first_extent, num_extents: (alloc > 0) as u32, group: 1 });
        bases.push(base.to_string());
    }
    if spec.group_size > 0 && group_used > spec.group_size {
        return Err(inval(format!("lp: partitions total {group_used} bytes, exceeds group {} max size {}", groups[1].name, spec.group_size)));
    }
    if let Some(o) = other {
        for b in &bases {
            partitions.push(Partition { name: format!("{b}{o}"), attrs, first_extent: extents.len() as u32, num_extents: 0, group: 2 });
        }
    }
    for (i, p) in partitions.iter().enumerate() {
        if safe_name(&p.name).is_err() || p.name.len() > NAME_LEN || partitions[..i].iter().any(|q| q.name == p.name) {
            return Err(inval(format!("lp: invalid or duplicate partition name {:?}", p.name)));
        }
    }
    if base.len() + suffix.len() > NAME_LEN {
        return Err(inval(format!("lp: group name {base:?} too long")));
    }
    let m = LpMetadata {
        geometry,
        major: MAJOR,
        minor: if spec.virtual_ab { 2 } else { 0 }, // RequireExpandedMetadataHeader()
        flags: if spec.virtual_ab { FLAG_VIRTUAL_AB } else { 0 },
        partitions,
        extents,
        groups,
        block_devices: vec![BlockDevice {
            first_logical_sector: first_sector,
            alignment: ALIGN as u32,
            alignment_offset: 0,
            size: spec.super_size,
            name: "super".into(),
            flags: 0,
        }],
    };
    Ok((m, data))
}

/// lpmake: build a RAW super image (geometry + every metadata slot, primary and backup).
pub fn repack(spec: &RepackSpec, out_img: &Path, p: &mut dyn Progress) -> io::Result<()> {
    let (m, data) = layout(spec)?;
    let meta = metadata_blob(&m);
    if meta.len() > spec.metadata_size as usize {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("lp: metadata ({} bytes) exceeds metadata size {}", meta.len(), spec.metadata_size)));
    }
    let mut write = || -> io::Result<()> {
        let mut out = File::create(out_img)?;
        out.set_len(spec.super_size)?;
        let geo = geometry_blob(&m.geometry);
        for off in [RESERVED, RESERVED + GEOMETRY_SIZE] {
            out.seek(SeekFrom::Start(off))?;
            out.write_all(&geo)?;
        }
        for slot in 0..spec.metadata_slots {
            for off in [primary_offset(&m.geometry, slot), backup_offset(&m.geometry, slot)] {
                out.seek(SeekFrom::Start(off))?;
                out.write_all(&meta)?;
            }
        }
        let total: u64 = data.iter().map(|d| d.1).sum();
        let mut done = 0u64;
        let mut buf = vec![0u8; BUF];
        for (path, size, off) in &data {
            let label = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut src = File::open(path)?;
            out.seek(SeekFrom::Start(*off))?;
            let mut left = *size;
            while left > 0 {
                let n = left.min(BUF as u64) as usize;
                src.read_exact(&mut buf[..n])?;
                out.write_all(&buf[..n])?;
                left -= n as u64;
                done += n as u64;
                if !p.step(&label, done, total) {
                    return Err(cancelled());
                }
            }
        }
        out.sync_all()
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(out_img); // never leave a half-written super behind
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progress::Silent;

    fn img(dir: &Path, name: &str, len: usize, seed: u8) -> PathBuf {
        let path = dir.join(format!("{name}.src"));
        let data: Vec<u8> = (0..len).map(|i| (i as u32).wrapping_mul(2654435761).to_le_bytes()[seed as usize % 4] ^ seed).collect();
        fs::write(&path, data).unwrap();
        path
    }

    fn spec(dir: &Path, slot: Option<char>) -> RepackSpec {
        RepackSpec {
            super_size: 16 << 20,
            metadata_size: 65536,
            metadata_slots: if slot.is_some() { 3 } else { 2 },
            group_name: "qti_dynamic_partitions".into(),
            group_size: 12 << 20,
            active_slot: slot,
            virtual_ab: slot.is_some(),
            readonly: true,
            partitions: vec![
                ("system".into(), img(dir, "system", 3 << 20, 1)),
                ("vendor".into(), img(dir, "vendor", 4096 * 5, 2)),
                ("odm".into(), img(dir, "odm", 0, 3)),
            ],
        }
    }

    #[test]
    fn roundtrip_a_only() {
        let d = tempfile::tempdir().unwrap();
        let s = spec(d.path(), None);
        let sup = d.path().join("super.img");
        repack(&s, &sup, &mut Silent).unwrap();
        assert_eq!(fs::metadata(&sup).unwrap().len(), 16 << 20);
        for slot in 0..2 {
            let m = read_metadata(&sup, slot).unwrap();
            assert_eq!((m.major, m.minor, m.flags), (10, 0, 0));
            assert_eq!(m.block_devices[0].first_logical_sector, 2048);
            assert_eq!(m.extents[0].target_data, 2048);
            assert_eq!(m.extents[1].target_data % 2048, 0); // 1 MiB aligned
        }
        let l = list_partitions(&sup).unwrap();
        let names: Vec<_> = l.iter().map(|p| (p.name.as_str(), p.group.as_str(), p.size, p.attrs)).collect();
        assert_eq!(names, [("system", "qti_dynamic_partitions", 3 << 20, 1), ("vendor", "qti_dynamic_partitions", 4096 * 5, 1), ("odm", "qti_dynamic_partitions", 0, 1)]);
        let out = d.path().join("out");
        let files = unpack(&sup, &out, None, &mut Silent).unwrap();
        assert_eq!(files.len(), 2); // odm is empty -> skipped like lpunpack
        for (name, src) in &s.partitions[..2] {
            assert_eq!(fs::read(out.join(format!("{name}.img"))).unwrap(), fs::read(src).unwrap());
        }
        let only = ["vendor".to_string()];
        assert_eq!(unpack(&sup, &d.path().join("o2"), Some(&only), &mut Silent).unwrap().len(), 1);
    }

    #[test]
    fn virtual_ab_slot_b() {
        let d = tempfile::tempdir().unwrap();
        let mut s = spec(d.path(), Some('b'));
        s.partitions[0].0 = "system_b".into(); // already-suffixed names are accepted
        let sup = d.path().join("super.img");
        repack(&s, &sup, &mut Silent).unwrap();
        let m = read_metadata(&sup, 2).unwrap();
        assert_eq!((m.minor, m.flags, m.geometry.metadata_slot_count), (2, FLAG_VIRTUAL_AB, 3));
        let g: Vec<_> = m.groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(g, ["default", "qti_dynamic_partitions_b", "qti_dynamic_partitions_a"]);
        let l = list_partitions(&sup).unwrap();
        let n: Vec<_> = l.iter().map(|p| (p.name.as_str(), p.size)).collect();
        assert_eq!(n, [("system_b", 3 << 20), ("vendor_b", 20480), ("odm_b", 0), ("system_a", 0), ("vendor_a", 0), ("odm_a", 0)]);
        assert_eq!(l[3].group, "qti_dynamic_partitions_a");
        let out = d.path().join("out");
        unpack(&sup, &out, None, &mut Silent).unwrap();
        assert_eq!(fs::read(out.join("system_b.img")).unwrap(), fs::read(&s.partitions[0].1).unwrap());
    }

    #[test]
    fn corrupt_checksums_rejected() {
        let d = tempfile::tempdir().unwrap();
        let sup = d.path().join("super.img");
        repack(&spec(d.path(), None), &sup, &mut Silent).unwrap();
        let flip = |off: u64| {
            let mut f = fs::OpenOptions::new().read(true).write(true).open(&sup).unwrap();
            let mut b = [0u8];
            f.seek(SeekFrom::Start(off)).unwrap();
            f.read_exact(&mut b).unwrap();
            f.seek(SeekFrom::Start(off)).unwrap();
            f.write_all(&[b[0] ^ 0xff]).unwrap();
        };
        let tables = 12288 + 128 + 10; // inside slot 0's partition table
        flip(tables);
        read_metadata(&sup, 0).unwrap(); // primary bad -> backup used
        flip(12288 + 2 * 65536 + 128 + 10); // backup of slot 0 too
        assert!(read_metadata(&sup, 0).unwrap_err().to_string().contains("checksum"));
        read_metadata(&sup, 1).unwrap();
        flip(4096 + 40); // primary geometry field
        read_metadata(&sup, 1).unwrap();
        flip(8192 + 40);
        assert!(read_metadata(&sup, 1).unwrap_err().to_string().contains("geometry checksum"));
    }

    /// Rewrite slot 0 (primary + backup) of `sup` with `m`.
    fn forge(sup: &Path, m: &LpMetadata) {
        let blob = metadata_blob(m);
        let mut f = fs::OpenOptions::new().write(true).open(sup).unwrap();
        for off in [primary_offset(&m.geometry, 0), backup_offset(&m.geometry, 0)] {
            f.seek(SeekFrom::Start(off)).unwrap();
            f.write_all(&blob).unwrap();
        }
    }

    #[test]
    fn unpack_rejects_escaping_and_duplicate_names() {
        let d = tempfile::tempdir().unwrap();
        let sup = d.path().join("super.img");
        let s = spec(d.path(), None);
        let mut bad = s.clone();
        bad.partitions[0].0 = "../../LPESCAPE".into();
        assert_eq!(repack(&bad, &sup, &mut Silent).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        repack(&s, &sup, &mut Silent).unwrap();
        let mut m = read_metadata(&sup, 0).unwrap();
        m.partitions[0].name = "../ESC".into();
        forge(&sup, &m);
        let out = d.path().join("a/out");
        assert_eq!(unpack(&sup, &out, None, &mut Silent).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(!d.path().join("ESC.img").exists() && !out.exists());
        m.partitions[0].name = "vendor".into();
        forge(&sup, &m);
        assert!(unpack(&sup, &out, None, &mut Silent).unwrap_err().to_string().contains("twice"));
        m.extents[0].num_sectors = u64::MAX / 256;
        forge(&sup, &m);
        assert!(read_metadata(&sup, 0).unwrap_err().to_string().contains("overflow"));
    }

    #[test]
    fn too_big_fails_cleanly() {
        let d = tempfile::tempdir().unwrap();
        let mut s = spec(d.path(), None);
        s.super_size = 3 << 20;
        let sup = d.path().join("super.img");
        assert!(repack(&s, &sup, &mut Silent).unwrap_err().to_string().contains("do not fit"));
        assert!(!sup.exists());
        let mut s = spec(d.path(), None);
        s.group_size = 2 << 20;
        assert!(repack(&s, &sup, &mut Silent).unwrap_err().to_string().contains("exceeds group"));
    }
}
