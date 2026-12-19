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
