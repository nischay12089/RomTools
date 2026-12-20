//! Workspace and project resolution plus the path rules every command shares.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::thread;

use romtools_core::project::{Project, Workspace};

pub struct Ctx {
    pub ws: Workspace,
    /// `-p` value: a project name, or `auto` for the last opened project.
    pub spec: String,
}

impl Ctx {
    pub fn project(&self) -> io::Result<Project> {
        if self.spec == "auto" {
            return self.ws.last()?.ok_or_else(|| {
                io::Error::new(ErrorKind::NotFound, "no project opened yet: run `romtools project new <name>`")
            });
        }
        self.ws.open_project(&self.spec)
    }

    /// `allocated_threads` from romtools.conf, else every core.
    pub fn threads(&self) -> usize {
        self.ws
            .get("allocated_threads")
            .ok()
            .flatten()
            .and_then(|v| v.parse().ok())
            .filter(|&n| n > 0)
            .unwrap_or_else(|| thread::available_parallelism().map_or(1, |n| n.get()))
    }
}

/// Default workspace: `ROMTOOLS_WORKSPACE`, else `workspace` beside the executable.
pub fn default_workspace() -> io::Result<PathBuf> {
    if let Some(v) = std::env::var_os("ROMTOOLS_WORKSPACE").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(v));
    }
    let exe = std::env::current_exe()?;
    Ok(exe.parent().unwrap_or(Path::new(".")).join("workspace"))
}

pub fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, msg.into())
}

/// Relative input paths resolve inside the project's input/ folder; absolute paths are used as given.
pub fn in_path(proj: &Project, arg: &Path) -> PathBuf {
    if arg.is_absolute() {
        arg.to_path_buf()
    } else {
        proj.input().join(arg)
    }
}

/// Relative output paths resolve inside the project's output/ folder; `default` when none is given.
pub fn out_path(proj: &Project, arg: Option<&Path>, default: &str) -> PathBuf {
    match arg {
        Some(a) if a.is_absolute() => a.to_path_buf(),
        Some(a) => proj.output().join(a),
        None => proj.output().join(default),
    }
}

pub fn need(path: &Path) -> io::Result<()> {
    if path.exists() {
        Ok(())
    } else {
        Err(io::Error::new(ErrorKind::NotFound, format!("no such file or folder: {}", path.display())))
    }
}

/// Refuses to write over the file being read.
pub fn distinct(src: &Path, dst: &Path) -> io::Result<()> {
    if src == dst {
        Err(invalid(format!("output would overwrite its input: {}", src.display())))
    } else {
        Ok(())
    }
}

pub fn file_name(path: &Path) -> io::Result<String> {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(str::to_string)
        .ok_or_else(|| invalid(format!("not a file name: {}", path.display())))
}

/// `system` for `system.img`, and `super` for `super.img.0`: the part before the first dot.
pub fn partition_name(file: &str) -> String {
    file.split('.').next().unwrap_or(file).to_string()
}

/// Folder for an extracted partition. Names that clash with the project's own folders are refused.
pub fn part_dir(proj: &Project, part: &str) -> io::Result<PathBuf> {
    if matches!(part, "input" | "output" | "config") {
        return Err(invalid(format!("'{part}' is a reserved project folder name")));
    }
    proj.partition_dir(part)
}
