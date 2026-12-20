//! fs_config / file_contexts / symlink manifests written next to an extracted partition.
//! Host filesystems (NTFS, Android shared storage) cannot keep uid/gid/mode/xattrs/symlinks,
//! so extractors record them here and repackers read them back. File names match upstream:
//! `config/<part>_fs_config`, `config/<part>_file_contexts`, plus `config/<part>_symlinks`.

use std::io::{self, BufRead, BufWriter, Write};
use std::path::{Path, PathBuf};

/// One filesystem object. `path` is partition-relative with a leading `/` (e.g. `/bin/sh`),
/// and the root directory is `/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub uid: u32,
    pub gid: u32,
    /// Permission bits only (e.g. 0o755), no file-type bits.
    pub mode: u32,
    pub capabilities: Option<u64>,
    pub context: Option<String>,
    pub symlink: Option<String>,
}

pub fn fs_config_path(config_dir: &Path, part: &str) -> PathBuf {
    config_dir.join(format!("{part}_fs_config"))
}
pub fn file_contexts_path(config_dir: &Path, part: &str) -> PathBuf {
    config_dir.join(format!("{part}_file_contexts"))
}
pub fn symlinks_path(config_dir: &Path, part: &str) -> PathBuf {
    config_dir.join(format!("{part}_symlinks"))
}

/// Upstream fs_config lines are `<part>/<path> uid gid mode`, root line is `/ 0 0 0755`
/// and `<part> 0 0 0755`. We keep that shape so repack tools accept it unchanged.
fn cfg_name(part: &str, path: &str) -> String {
    if path == "/" { part.to_string() } else { format!("{part}{path}") }
}

/// SELinux file_contexts is a regex list; literal paths need regex metachars escaped.
fn escape_regex(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if ".+*?^$()[]{}|\\".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Reject entries whose fields would inject or garble manifest lines: control characters
/// anywhere, and ` -> ` in a symlink path (read_symlinks splits at the first one) or target.
pub(crate) fn check(e: &Entry) -> io::Result<()> {
    let ctl = |s: &str| s.chars().any(char::is_control);
    let bad_link = e.symlink.as_deref().is_some_and(|t| ctl(t) || t.contains(" -> ") || e.path.contains(" -> "));
    if ctl(&e.path) || e.context.as_deref().is_some_and(ctl) || bad_link {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("unsafe name, context or symlink target for {:?}", e.path)));
    }
    Ok(())
}

pub fn write(config_dir: &Path, part: &str, entries: &[Entry]) -> io::Result<()> {
    entries.iter().try_for_each(check)?;
    std::fs::create_dir_all(config_dir)?;
    let mut fc = BufWriter::new(std::fs::File::create(fs_config_path(config_dir, part))?);
    let mut ctx = BufWriter::new(std::fs::File::create(file_contexts_path(config_dir, part))?);
    let mut sl = BufWriter::new(std::fs::File::create(symlinks_path(config_dir, part))?);
    for e in entries {
        write!(fc, "{} {} {} {:04o}", cfg_name(part, &e.path), e.uid, e.gid, e.mode)?;
        if let Some(c) = e.capabilities {
            write!(fc, " capabilities=0x{c:x}")?;
        }
        writeln!(fc)?;
        if let Some(c) = &e.context {
            let p = if e.path == "/" { format!("/{part}") } else { format!("/{part}{}", e.path) };
            writeln!(ctx, "{} {}", escape_regex(&p), c)?;
        }
        if let Some(t) = &e.symlink {
            writeln!(sl, "{} -> {}", e.path, t)?;
        }
    }
    fc.flush()?;
    ctx.flush()?;
    sl.flush()
}

/// SELinux type label for a path that has no recorded context (a file the user added after
/// extracting). `part` is the partition (e.g. "vendor"), `path` is partition-relative with a
/// leading '/'. `bin_default` comes from romtools.conf: `vendor_odm_bin_contexts_def` for
/// vendor/odm, `other_bin_contexts_def` otherwise. Returns the type only, e.g. "vendor_file";
/// the caller wraps it as `u:object_r:<type>:s0`.
pub fn default_context(part: &str, path: &str, bin_default: &str) -> String {
    // Executables: system-as-root puts them under /system/bin inside the `system` image.
    let p = path.strip_prefix("/system").filter(|_| part == "system").unwrap_or(path);
    if p.starts_with("/bin/") || p.starts_with("/xbin/") {
        return bin_default.to_string();
    }
    // Broad labels on purpose: a too-specific guess missing from the device policy fails repack.
    match part {
        "vendor" | "odm" | "vendor_dlkm" | "odm_dlkm" => "vendor_file",
        _ => "system_file",
    }
    .to_string()
}

/// Read back the symlink manifest as (path, target) pairs.
pub fn read_symlinks(config_dir: &Path, part: &str) -> io::Result<Vec<(String, String)>> {
    let f = std::io::BufReader::new(std::fs::File::open(symlinks_path(config_dir, part))?);
    let mut out = Vec::new();
    for line in f.lines() {
        let line = line?;
        if let Some((p, t)) = line.split_once(" -> ") {
            out.push((p.to_string(), t.to_string()));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_contexts() {
        assert_eq!(default_context("vendor", "/bin/foo", "vendor_qti_init_shell_exec"), "vendor_qti_init_shell_exec");
        assert_eq!(default_context("system", "/system/bin/sh", "system_file"), "system_file");
        assert_eq!(default_context("system", "/system/xbin/su", "x_exec"), "x_exec");
        assert_eq!(default_context("odm", "/etc/a.xml", "x"), "vendor_file");
        assert_eq!(default_context("product", "/app/A.apk", "x"), "system_file");
        assert_eq!(default_context("vendor", "/binary.txt", "x"), "vendor_file");
    }

    #[test]
    fn writes_upstream_shapes() {
        let d = tempfile::tempdir().unwrap();
        let e = vec![
            Entry { path: "/".into(), uid: 0, gid: 0, mode: 0o755, capabilities: None,
                    context: Some("u:object_r:vendor_file:s0".into()), symlink: None },
            Entry { path: "/bin/a.b".into(), uid: 0, gid: 2000, mode: 0o755, capabilities: Some(0x1000),
                    context: Some("u:object_r:vendor_file:s0".into()), symlink: None },
            Entry { path: "/lib".into(), uid: 0, gid: 0, mode: 0o777, capabilities: None,
                    context: None, symlink: Some("/system/lib".into()) },
        ];
        write(d.path(), "vendor", &e).unwrap();
        let fc = std::fs::read_to_string(fs_config_path(d.path(), "vendor")).unwrap();
        assert_eq!(fc, "vendor 0 0 0755\nvendor/bin/a.b 0 2000 0755 capabilities=0x1000\nvendor/lib 0 0 0777\n");
        let ctx = std::fs::read_to_string(file_contexts_path(d.path(), "vendor")).unwrap();
        assert!(ctx.contains("/vendor/bin/a\\.b u:object_r:vendor_file:s0"));
        assert_eq!(read_symlinks(d.path(), "vendor").unwrap(), vec![("/lib".into(), "/system/lib".into())]);
    }

    #[test]
    fn rejects_line_injection() {
        let d = tempfile::tempdir().unwrap();
        let ok = Entry { path: "/a".into(), uid: 0, gid: 0, mode: 0o644, capabilities: None, context: None, symlink: None };
        let cases = [
            Entry { path: "/a\n/b 0 0 0777".into(), ..ok.clone() },
            Entry { context: Some("u:r:x:s0\n/evil u:r:y:s0".into()), ..ok.clone() },
            Entry { symlink: Some("x -> y".into()), ..ok.clone() },
            Entry { path: "/a -> b".into(), symlink: Some("t".into()), ..ok.clone() },
        ];
        for e in cases {
            assert_eq!(write(d.path(), "p", &[e.clone()]).unwrap_err().kind(), io::ErrorKind::InvalidData, "{e:?}");
        }
        write(d.path(), "p", &[ok]).unwrap();
    }
}
