//! zstd compress/decompress with the pure-Rust `ruzstd` crate (no libzstd, so it builds for Android).

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::Path;

use ruzstd::decoding::StreamingDecoder;
use ruzstd::encoding::{compress as zstd_compress, CompressionLevel};

use crate::progress::{cancelled, remove_on_err, Progress};
use crate::sparse::bad_data;

/// Input side: reports progress and holds the first read or cancel error for `finish`.
/// ruzstd unwraps I/O errors internally, so the error must not escape through `read`.
struct Source<'a> {
    inner: BufReader<File>,
    p: &'a mut dyn Progress,
    done: u64,
    total: u64,
    err: Option<io::Error>,
}

impl Read for Source<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.err.is_some() {
            return Ok(0);
        }
        match self.inner.read(buf) {
            Ok(n) => {
                self.done += n as u64;
                if self.p.step("zstd", self.done, self.total) {
                    Ok(n)
                } else {
                    self.err = Some(cancelled());
                    Ok(0)
                }
            }
            Err(e) => {
                self.err = Some(e);
                Ok(0)
            }
        }
    }
}

impl BufRead for Source<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.err.is_some() {
            return Ok(&[]);
        }
        self.inner.fill_buf()
    }

    fn consume(&mut self, amt: usize) {
        self.inner.consume(amt)
    }
}

impl Source<'_> {
    fn finish(mut self) -> io::Result<()> {
        self.err.take().map_or(Ok(()), Err)
    }
}

/// Output side: holds the first write error for `finish`, for the same reason as `Source`.
struct Sink {
    inner: BufWriter<File>,
    err: Option<io::Error>,
}

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.err.is_none() {
            if let Err(e) = self.inner.write_all(buf) {
                self.err = Some(e);
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Sink {
    fn finish(mut self) -> io::Result<()> {
        match self.err.take() {
            Some(e) => Err(e),
            None => self.inner.flush(),
        }
    }
}

/// Compresses `src` into one zstd frame at `dst`.
/// shortcut: ruzstd only implements its fastest encoder (Default/Better/Best hit unimplemented!),
/// so every requested level maps to Fastest, roughly zstd level 1. Upgrade when ruzstd adds levels.
pub fn compress(src: &Path, dst: &Path, level: i32, p: &mut dyn Progress) -> io::Result<()> {
    let _ = level;
    let total = fs::metadata(src)?.len();
    let mut source = Source {
        inner: BufReader::new(File::open(src)?),
        p,
        done: 0,
        total,
        err: None,
    };
    let mut sink = Sink { inner: BufWriter::new(File::create(dst)?), err: None };
    zstd_compress(&mut source, &mut sink, CompressionLevel::Fastest);
    let res = source.finish().and_then(|_| sink.finish());
    remove_on_err(dst, res)
}

/// Decompresses a zstd file (one or more concatenated frames) at `src` into `dst`.
pub fn decompress(src: &Path, dst: &Path, p: &mut dyn Progress) -> io::Result<()> {
    let total = fs::metadata(src)?.len();
    let mut source = Source {
        inner: BufReader::new(File::open(src)?),
        p,
        done: 0,
        total,
        err: None,
    };
    let mut out = BufWriter::new(File::create(dst)?);
    let res = decode_frames(&mut source, &mut out);
    // cancel or read error takes precedence over the decoder's view of it
    let res = source.finish().and(res).and_then(|_| out.flush());
    drop(out);
    remove_on_err(dst, res)
}

fn decode_frames<W: Write>(src: &mut Source, out: &mut W) -> io::Result<()> {
    loop {
        {
            let mut dec = StreamingDecoder::new(&mut *src)
                .map_err(|e| bad_data(format!("not a zstd stream ({e:?})")))?;
            io::copy(&mut dec, out)?;
        }
        if src.fill_buf()?.is_empty() {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progress::Silent;
    use crate::sparse::tests::sample_image;

    #[test]
    fn round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("system.img");
        let data = sample_image(100);
        fs::write(&raw, &data).unwrap();

        let zst = dir.path().join("system.img.zst");
        compress(&raw, &zst, 3, &mut Silent).unwrap();
        let back = dir.path().join("back.img");
        decompress(&zst, &back, &mut Silent).unwrap();
        assert_eq!(fs::read(&back).unwrap(), data);
    }

    #[test]
    fn rejects_non_zstd_input() {
        let dir = tempfile::tempdir().unwrap();
        let junk = dir.path().join("junk.zst");
        fs::write(&junk, b"definitely not zstd data").unwrap();
        let err = decompress(&junk, &dir.path().join("out.img"), &mut Silent).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(!dir.path().join("out.img").exists());
    }
}
