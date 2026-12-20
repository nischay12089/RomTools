//! Shared extraction sink for ext4 and erofs: name checks, case-collision renaming,
//! file/dir creation, fs_config/file_contexts/symlink collection, progress and cancel.

use crate::fsmeta::{self, Entry};
use crate::progress::{cancelled, Progress};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ExtractReport {
    pub files: u64,
    pub dirs: u64,
    pub symlinks: u64,
    /// Device nodes, fifos, sockets: recorded in fs_config only, never created.
    pub specials: u64,
    /// `"<image path> -> <path on disk>"` for every entry stored under another name
    /// (case collision `.__case_N`, or Windows-invalid characters replaced by `_`).
    /// fs_config/file_contexts keep the image path.
    pub case_collisions: Vec<String>,
}

/// Owner, permissions (incl. file-type bits) and security xattrs of one inode.
#[derive(Debug, Default, Clone)]
pub(crate) struct Meta {
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
    pub caps: Option<u64>,
    pub ctx: Option<String>,
}

impl Meta {
    /// Feed one xattr (name index 6 = "security."), same index in ext4 and erofs.
    pub fn xattr(&mut self, index: u8, name: &[u8], value: &[u8]) {
        if index != 6 {
            return;
        }
        match name {
            b"selinux" => {
                let end = value.iter().position(|&b| b == 0).unwrap_or(value.len());
                self.ctx = Some(String::from_utf8_lossy(&value[..end]).into_owned());
            }
            b"capability" => self.caps = parse_caps(value),
            _ => {}
        }
    }
}

/// vfs_cap_data: magic_etc, then {permitted, inheritable} x1 (rev1, 12 bytes) or x2 (rev2/3).
/// fs_config wants the 64-bit permitted set.
fn parse_caps(v: &[u8]) -> Option<u64> {
    let rd = |o: usize| v.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as u64);
    let rev = rd(0)? & 0xFF00_0000;
    let lo = rd(4)?;
    let hi = if rev == 0x0100_0000 { 0 } else { rd(12).unwrap_or(0) };
    Some(lo | hi << 32)
}

pub(crate) fn read_at(f: &File, off: u64, buf: &mut [u8]) -> io::Result<()> {
    let mut r = f;
    r.seek(SeekFrom::Start(off))?;
    r.read_exact(buf)
}

pub(crate) fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

pub(crate) fn unsupported(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, msg.into())
}

/// Bounds-checked little-endian read of `n` (1..=8) bytes; corrupt offsets give InvalidData.
pub(crate) fn le(b: &[u8], o: usize, n: usize) -> io::Result<u64> {
    let s = b.get(o..o + n).ok_or_else(|| bad("truncated on-disk structure"))?;
    Ok(s.iter().rev().fold(0u64, |a, &x| a << 8 | x as u64))
}

/// Validate an on-disk name. Names that could escape the output dir are corrupt images.
pub(crate) fn name(raw: &[u8]) -> io::Result<String> {
    // control chars (\n etc.) would inject lines into fs_config/file_contexts
    if raw.is_empty() || raw == b"." || raw == b".." || raw.iter().any(|&b| b == b'/' || b < 0x20 || b == 0x7f) {
        return Err(bad(format!("invalid file name {:?}", String::from_utf8_lossy(raw))));
    }
    Ok(String::from_utf8_lossy(raw).into_owned())
}

/// Name as stored on the host. Windows can't hold `\ : * ? " < > |`, control chars,
/// trailing dots/spaces or device names, so those become `_`.
fn host_name(n: &str) -> String {
    if !cfg!(windows) {
        return n.to_string();
    }
    let mut s: String =
        n.chars().map(|c| if "\\:*?\"<>|".contains(c) || (c as u32) < 32 { '_' } else { c }).collect();
    if s.ends_with('.') || s.ends_with(' ') {
        s.push('_');
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let dev = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if dev {
        s.insert(0, '_');
    }
    s
}

pub(crate) struct Sink<'a> {
    root: PathBuf,
    entries: Vec<Entry>,
    taken: HashMap<PathBuf, HashSet<String>>,
    pub report: ExtractReport,
    p: &'a mut dyn Progress,
    done: u64,
    total: u64,
}

impl<'a> Sink<'a> {
    pub fn new(out_dir: &Path, p: &'a mut dyn Progress, total: u64) -> io::Result<Self> {
        std::fs::create_dir_all(out_dir)?;
        Ok(Sink {
            root: out_dir.to_path_buf(),
            entries: Vec::new(),
            taken: HashMap::new(),
            report: ExtractReport::default(),
            p,
            done: 0,
            total,
        })
    }

    pub fn root(&self) -> PathBuf {
        self.root.clone()
    }

    /// Count one entry and report progress; Err on cancel.
    pub fn tick(&mut self, label: &str) -> io::Result<()> {
        self.done += 1;
        if self.p.step(label, self.done, self.total.max(self.done)) { Ok(()) } else { Err(cancelled()) }
    }

    /// Cancel check inside long copies (no count change).
    pub fn check(&mut self) -> io::Result<()> {
        if self.p.step("", self.done, self.total.max(self.done)) { Ok(()) } else { Err(cancelled()) }
    }

    /// Host path for `name` inside `parent`, renamed on case collision.
    pub fn place(&mut self, parent: &Path, img_path: &str, name: &str) -> PathBuf {
        let host = host_name(name);
        let set = self.taken.entry(parent.to_path_buf()).or_default();
        let (mut cand, mut n) = (host.clone(), 0);
        while !set.insert(cand.to_lowercase()) {
            n += 1;
            cand = format!("{host}.__case_{n}");
        }
        let disk = parent.join(&cand);
        if n > 0 || host != name {
            let rel = disk.strip_prefix(&self.root).unwrap_or(&disk).to_string_lossy().replace('\\', "/");
            self.report.case_collisions.push(format!("{img_path} -> /{rel}"));
        }
        disk
    }

    pub fn add(&mut self, path: String, m: &Meta, symlink: Option<String>) {
        match m.mode & 0o170000 {
            0o040000 => self.report.dirs += 1,
            0o100000 => self.report.files += 1,
            0o120000 => self.report.symlinks += 1,
            _ => self.report.specials += 1,
        }
        self.entries.push(Entry {
            path,
            uid: m.uid,
            gid: m.gid,
            mode: m.mode & 0o7777,
            capabilities: m.caps,
            context: m.ctx.clone(),
            symlink,
        });
    }

    pub fn finish(&mut self, config_dir: &Path, part: &str) -> io::Result<ExtractReport> {
        self.entries.sort_by(|a, b| a.path.cmp(&b.path));
        fsmeta::write(config_dir, part, &self.entries)?;
        Ok(std::mem::take(&mut self.report))
    }
}

/// Run one extraction into `out_dir`. On any error (incl. cancel) an `out_dir` this call
/// created is removed again; a pre-existing one is kept (only the partial file is dropped).
pub(crate) fn run<T>(
    out_dir: &Path,
    p: &mut dyn Progress,
    total: u64,
    f: impl FnOnce(&mut Sink<'_>) -> io::Result<T>,
) -> io::Result<T> {
    let fresh = !out_dir.exists();
    let r = Sink::new(out_dir, p, total).and_then(|mut s| f(&mut s));
    if r.is_err() && fresh {
        let _ = std::fs::remove_dir_all(out_dir);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_revisions() {
        let mut v2 = vec![0u8; 20];
        v2[3] = 2; // rev2
        v2[4..8].copy_from_slice(&0x1000u32.to_le_bytes());
        v2[12..16].copy_from_slice(&0x3u32.to_le_bytes());
        assert_eq!(parse_caps(&v2), Some(0x3_0000_1000));
        let mut v1 = vec![0u8; 12];
        v1[3] = 1;
        v1[4] = 0x40;
        assert_eq!(parse_caps(&v1), Some(0x40));
        assert_eq!(parse_caps(&[1, 2]), None);
    }

    #[test]
    fn names_and_collisions() {
        assert!(name(b"..").is_err() && name(b"a/b").is_err() && name(b"").is_err() && name(b"a\nb").is_err());
        let d = tempfile::tempdir().unwrap();
        let mut p = crate::progress::Silent;
        let mut s = Sink::new(d.path(), &mut p, 0).unwrap();
        let a = s.place(d.path(), "/Foo", "Foo");
        let b = s.place(d.path(), "/foo", "foo");
        assert_eq!(a, d.path().join("Foo"));
        assert_eq!(b, d.path().join("foo.__case_1"));
        assert_eq!(s.report.case_collisions, vec!["/foo -> /foo.__case_1".to_string()]);
    }
}
