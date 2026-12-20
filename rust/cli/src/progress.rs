//! One updating progress line on stderr, redrawn at most about 10 times a second.
//! Ctrl+C is not caught: std has no signal hook on Windows and the ctrlc crate is not a dependency.

use std::io::{self, Write};
use std::time::{Duration, Instant};

use romtools_core::progress::Progress;

const REDRAW: Duration = Duration::from_millis(100);

pub struct Bar {
    started: Instant,
    last_draw: Option<Instant>,
    prev_done: u64,
    drawn: bool,
}

impl Bar {
    fn new() -> Self {
        Self { started: Instant::now(), last_draw: None, prev_done: 0, drawn: false }
    }

    /// Ends the progress line so the next message starts on its own row.
    fn finish(&mut self) {
        if self.drawn {
            eprintln!();
            self.drawn = false;
        }
    }
}

impl Progress for Bar {
    fn step(&mut self, label: &str, done: u64, total: u64) -> bool {
        let now = Instant::now();
        if done < self.prev_done {
            // A new operation started, so its speed is measured from here.
            self.started = now;
            self.last_draw = None;
        }
        self.prev_done = done;
        let finished = done >= total;
        if !finished && self.last_draw.is_some_and(|t| now.duration_since(t) < REDRAW) {
            return true;
        }
        self.last_draw = Some(now);
        let secs = now.duration_since(self.started).as_secs_f64().max(1e-3);
        let pct = if total == 0 { 100.0 } else { done as f64 * 100.0 / total as f64 };
        let mib_s = done as f64 / (1u64 << 20) as f64 / secs;
        let mut err = io::stderr().lock();
        let _ = write!(err, "\r{label:<14} {pct:6.2}%  {mib_s:9.2} MiB/s");
        let _ = err.flush();
        self.drawn = true;
        true
    }
}

/// Runs one core operation with a progress line, and ends the line afterwards even on error.
pub fn with_bar<T>(f: impl FnOnce(&mut Bar) -> io::Result<T>) -> io::Result<T> {
    let mut bar = Bar::new();
    let r = f(&mut bar);
    bar.finish();
    r
}
