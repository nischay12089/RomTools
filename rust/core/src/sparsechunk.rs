//! Motorola-style sparsechunk: `<base>.0`, `<base>.1`, ... each a sparse image covering part of one raw image.
//! Every chunk header declares the full image size; leading and trailing DONT_CARE place it, as img2simg -S does.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::io;
use std::path::{Path, PathBuf};

use crate::progress::{cancelled, remove_on_err, Progress};
use crate::sparse::{bad_data, decode, Encoder, BLOCK};

/// Splits `src` into `out_dir/<base_name>.N` chunks. A chunk closes once its sparse size reaches
/// `max_chunk_bytes`, so it can run one block over, as img2simg -S does.
pub fn raw_to_chunks(
    src: &Path,
    out_dir: &Path,
    base_name: &str,
    max_chunk_bytes: u64,
    p: &mut dyn Progress,
) -> io::Result<Vec<PathBuf>> {
    let len = fs::metadata(src)?.len();
    if len % BLOCK as u64 != 0 {
        return Err(bad_data(format!("{} is {len} bytes, not a multiple of {BLOCK}", src.display())));
    }
    let total = u32::try_from(len / BLOCK as u64).map_err(|_| bad_data("image too large for sparse format"))?;
    fs::create_dir_all(out_dir)?;
    let mut r = BufReader::new(File::open(src)?);
    let mut buf = [0u8; BLOCK];
    let mut paths = Vec::new();
    let mut pos = 0u32;
    while pos < total {
        let path = out_dir.join(format!("{base_name}.{}", paths.len()));
        let mut enc = Encoder::new(BufWriter::new(File::create(&path)?))?;
        enc.dont_care(pos)?;
        loop {
            r.read_exact(&mut buf)?;
            enc.block(&buf)?;
            pos = enc.pos();
            if !p.step("sparsechunk", pos as u64 * BLOCK as u64, len) {
                return Err(cancelled());
            }
            if pos >= total || enc.written() >= max_chunk_bytes {
                break;
            }
        }
        enc.finish(total)?;
        paths.push(path);
    }
    Ok(paths)
}

/// Merges sparsechunk files, in the order given, into one raw image at `dst`.
pub fn chunks_to_raw(chunks: &[PathBuf], dst: &Path, p: &mut dyn Progress) -> io::Result<()> {
    if chunks.is_empty() {
        return Err(bad_data("no sparsechunk files given"));
    }
    let mut w = BufWriter::new(File::create(dst)?);
    let res = (|| {
        let mut total: Option<u64> = None;
        for c in chunks {
            let t = decode(&mut BufReader::new(File::open(c)?), &mut w, p)?;
            match total {
                None => total = Some(t),
                Some(prev) if prev != t => {
                    return Err(bad_data(format!("{} declares {t} bytes, expected {prev}", c.display())));
                }
                Some(_) => {}
            }
        }
        w.flush()?;
        w.get_ref().set_len(total.unwrap_or(0))
    })();
    drop(w);
    remove_on_err(dst, res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progress::Silent;
    use crate::sparse::tests::sample_image;

    #[test]
    fn split_then_merge_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("super.img");
        let img = sample_image(64);
        fs::write(&raw, &img).unwrap();

        let out = dir.path().join("chunks");
        let chunks = raw_to_chunks(&raw, &out, "super.img_sparsechunk", 64 * 1024, &mut Silent).unwrap();
        assert!(chunks.len() > 1, "expected several chunks, got {}", chunks.len());
        assert_eq!(chunks[0].file_name().unwrap().to_str().unwrap(), "super.img_sparsechunk.0");

        let back = dir.path().join("back.img");
        chunks_to_raw(&chunks, &back, &mut Silent).unwrap();
        assert_eq!(fs::read(&back).unwrap(), img);
    }

    #[test]
    fn merge_rejects_empty_list() {
        let dir = tempfile::tempdir().unwrap();
        let err = chunks_to_raw(&[], &dir.path().join("out.img"), &mut Silent).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }
}
