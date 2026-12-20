/// Progress sink every long-running core op takes. `done`/`total` in bytes (or items).
/// Return `false` to cancel; the op then returns `Err` with kind `Interrupted`.
pub trait Progress: Send {
    fn step(&mut self, label: &str, done: u64, total: u64) -> bool;
}

/// No-op sink for CLI/tests.
pub struct Silent;
impl Progress for Silent {
    fn step(&mut self, _: &str, _: u64, _: u64) -> bool {
        true
    }
}

pub fn cancelled() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Interrupted, "cancelled")
}

/// Remove `path` when `r` is an error (incl. cancel), so no truncated output is left behind.
/// Call only after this op created/truncated `path`, never for a file it did not write.
pub(crate) fn remove_on_err<T>(path: &std::path::Path, r: std::io::Result<T>) -> std::io::Result<T> {
    if r.is_err() {
        let _ = std::fs::remove_file(path);
    }
    r
}

/// Decompression sink that refuses to grow past `cap` bytes (decompression-bomb guard).
pub(crate) struct Capped<'a> {
    pub out: &'a mut Vec<u8>,
    pub cap: usize,
}

impl std::io::Write for Capped<'_> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if self.out.len().saturating_add(b.len()) > self.cap {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("decompressed data exceeds {} bytes", self.cap)));
        }
        self.out.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
