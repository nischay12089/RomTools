//! sdat: `<name>.new.dat[.br]` + `<name>.transfer.list` <-> raw image (sdat2img.py / img2sdat.py).

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::str::FromStr;

use crate::progress::{cancelled, remove_on_err, Progress};
use crate::sparse::{bad_data, BLOCK};

/// One transfer-list range in blocks, half-open: (is_new_data, begin, end).
type Range = (bool, u64, u64);

/// Expands `new.dat` (or `new.dat.br`, chosen by extension) into a raw image using `transfer_list`.
/// Supports transfer list versions 1-4 with new/zero/erase commands. Diff-based commands need the
/// source image and are rejected.
pub fn sdat_to_raw(transfer_list: &Path, dat_or_br: &Path, dst: &Path, p: &mut dyn Progress) -> io::Result<()> {
    let ranges = parse_list(transfer_list)?;
    // parse_list bounded every end and the new-block total, so this math cannot overflow
    let new_bytes: u64 = ranges.iter().filter(|r| r.0).map(|r| (r.2 - r.1) * BLOCK as u64).sum();
    let end_bytes = ranges.iter().map(|r| r.2).max().unwrap_or(0) * BLOCK as u64;

    let f = BufReader::new(File::open(dat_or_br)?);
    let mut src: Box<dyn Read> = if dat_or_br.extension().map_or(false, |e| e == "br") {
        Box::new(brotli::Decompressor::new(f, BLOCK))
    } else {
        Box::new(f)
    };
    let mut out = BufWriter::new(File::create(dst)?);
    let res = (|| {
        let mut done = 0u64;
        for &(is_new, begin, end) in &ranges {
            if !is_new {
                continue; // zero/erase: left as holes, the final set_len makes them zeros
            }
            let n = (end - begin) * BLOCK as u64;
            out.seek(SeekFrom::Start(begin * BLOCK as u64))?;
            let mut part = (&mut src).take(n);
            if io::copy(&mut part, &mut out)? != n {
                return Err(bad_data("new data is shorter than the transfer list expects"));
            }
            done += n;
            if !p.step("sdat", done, new_bytes) {
                return Err(cancelled());
            }
        }
        out.flush()?;
        out.get_ref().set_len(end_bytes)
    })();
    drop(out);
    remove_on_err(dst, res)
}

/// Writes `<name>.new.dat[.br]`, `<name>.transfer.list` and an empty `<name>.patch.dat` from a raw image.
/// Non-zero blocks go into one `new` command, zero blocks into `zero` commands of at most 1024 blocks.
pub fn raw_to_sdat(
    src: &Path,
    out_dir: &Path,
    name: &str,
    version: u32,
    brotli_level: Option<u32>,
    p: &mut dyn Progress,
) -> io::Result<()> {
    if !(1..=4).contains(&version) {
        return Err(bad_data(format!("unsupported transfer list version {version}")));
    }
    let len = fs::metadata(src)?.len();
    if len % BLOCK as u64 != 0 {
        return Err(bad_data(format!("{} is {len} bytes, not a multiple of {BLOCK}", src.display())));
    }
    let total = len / BLOCK as u64;
    fs::create_dir_all(out_dir)?;
    let dat = out_dir.join(match brotli_level {
        Some(_) => format!("{name}.new.dat.br"),
        None => format!("{name}.new.dat"),
    });
    let mut r = BufReader::new(File::open(src)?);
    let (zero, new) = match brotli_level {
        Some(q) => {
            let mut enc = brotli::CompressorWriter::new(BufWriter::new(File::create(&dat)?), BLOCK, q.min(11), 22);
            let runs = scan(&mut r, total, &mut enc, p)?;
            let mut inner = enc.into_inner();
            inner.flush()?;
            runs
        }
        None => {
            let mut w = BufWriter::new(File::create(&dat)?);
            let runs = scan(&mut r, total, &mut w, p)?;
            w.flush()?;
            runs
        }
    };

    let mut tl = BufWriter::new(File::create(out_dir.join(format!("{name}.transfer.list")))?);
    writeln!(tl, "{version}")?;
    writeln!(tl, "{total}")?;
    if version >= 2 {
        writeln!(tl, "0")?; // stash slots needed
        writeln!(tl, "0")?; // max stashed blocks
    }
    for &(b, e) in &zero {
        let mut s = b;
        while s < e {
            let t = e.min(s + 1024);
            writeln!(tl, "zero 2,{s},{t}")?;
            s = t;
        }
    }
    if !new.is_empty() {
        let nums: Vec<String> = new.iter().flat_map(|&(b, e)| [b.to_string(), e.to_string()]).collect();
        writeln!(tl, "new {},{}", nums.len(), nums.join(","))?;
    }
    tl.flush()?;
    File::create(out_dir.join(format!("{name}.patch.dat")))?;
    Ok(())
}

/// Reads every block once, writes non-zero blocks to `out`, and returns the zero and non-zero runs.
fn scan<R: Read, W: Write>(
    r: &mut R,
    total: u64,
    out: &mut W,
    p: &mut dyn Progress,
) -> io::Result<(Vec<(u64, u64)>, Vec<(u64, u64)>)> {
    let (mut zero, mut new): (Vec<(u64, u64)>, Vec<(u64, u64)>) = (Vec::new(), Vec::new());
    let mut buf = [0u8; BLOCK];
    for i in 0..total {
        r.read_exact(&mut buf)?;
        let runs = if buf.iter().all(|&b| b == 0) {
            &mut zero
        } else {
            out.write_all(&buf)?;
            &mut new
        };
        match runs.last_mut() {
            Some(last) if last.1 == i => last.1 = i + 1,
            _ => runs.push((i, i + 1)),
        }
        if !p.step("img2sdat", (i + 1) * BLOCK as u64, total * BLOCK as u64) {
            return Err(cancelled());
        }
    }
    Ok((zero, new))
}

fn field<T: FromStr>(line: Option<io::Result<String>>) -> io::Result<T> {
    let s = line.transpose()?.ok_or_else(|| bad_data("transfer list is truncated"))?;
    s.trim().parse().map_err(|_| bad_data(format!("transfer list: expected a number, got {s:?}")))
}

/// shortcut: range ends above this (1 TiB of blocks) are refused as forged; no real system
/// image comes close. Raise it if one ever does.
const MAX_END_BLOCKS: u64 = (1 << 40) / BLOCK as u64;

fn parse_list(path: &Path) -> io::Result<Vec<Range>> {
    let mut lines = BufReader::new(File::open(path)?).lines();
    let version: u32 = field(lines.next())?;
    if !(1..=4).contains(&version) {
        return Err(bad_data(format!("unsupported transfer list version {version}")));
    }
    // Line 2 is the number of blocks written (new data for a full OTA), not the image size.
    let written: u64 = field(lines.next())?;
    if version >= 2 {
        let _stash_slots: u64 = field(lines.next())?;
        let _stash_max: u64 = field(lines.next())?;
    }
    let mut ranges = Vec::new();
    for line in lines {
        let line = line?;
        let mut parts = line.split_whitespace();
        let cmd = match parts.next() {
            Some(c) => c,
            None => continue,
        };
        if cmd.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let writes = match cmd {
            "new" => true,
            "zero" | "erase" => false,
            _ => {
                return Err(bad_data(format!(
                    "unsupported transfer command '{cmd}' (diff-based commands need the source image)"
                )))
            }
        };
        let spec = parts.next().ok_or_else(|| bad_data(format!("'{cmd}' has no range set")))?;
        let nums: Vec<u64> = spec
            .split(',')
            .map(u64::from_str)
            .collect::<Result<_, _>>()
            .map_err(|_| bad_data(format!("bad range set '{spec}'")))?;
        // Format: "<count>,<begin>,<end>,..." where count is the number of values that follow.
        let ok = matches!(nums.first(), Some(&n) if n % 2 == 0 && n.checked_add(1) == Some(nums.len() as u64));
        if !ok {
            return Err(bad_data(format!("bad range set '{spec}'")));
        }
        for pair in nums[1..].chunks_exact(2) {
            if pair[1] < pair[0] || pair[1] > MAX_END_BLOCKS {
                return Err(bad_data(format!("bad range set '{spec}'")));
            }
            ranges.push((writes, pair[0], pair[1]));
        }
    }
    let new_blocks: u64 = ranges.iter().filter(|r| r.0).map(|r| r.2 - r.1).sum();
    if new_blocks > written {
        return Err(bad_data(format!("transfer list writes {new_blocks} new blocks, header says {written}")));
    }
    Ok(ranges)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progress::Silent;
    use crate::sparse::tests::sample_image;

    fn round_trip(version: u32, brotli_level: Option<u32>) {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("system.img");
        let img = sample_image(40);
        fs::write(&raw, &img).unwrap();

        let out = dir.path().join("out");
        raw_to_sdat(&raw, &out, "system", version, brotli_level, &mut Silent).unwrap();
        assert!(out.join("system.patch.dat").exists());
        let dat = out.join(if brotli_level.is_some() { "system.new.dat.br" } else { "system.new.dat" });

        let back = dir.path().join("back.img");
        sdat_to_raw(&out.join("system.transfer.list"), &dat, &back, &mut Silent).unwrap();
        assert_eq!(fs::read(&back).unwrap(), img, "version {version}, brotli {brotli_level:?}");
    }

    #[test]
    fn round_trip_plain_all_versions() {
        for v in 1..=4 {
            round_trip(v, None);
        }
    }

    #[test]
    fn round_trip_brotli() {
        round_trip(4, Some(5));
    }

    #[test]
    fn rejects_forged_ranges() {
        let dir = tempfile::tempdir().unwrap();
        let list = dir.path().join("system.transfer.list");
        let dat = dir.path().join("system.new.dat");
        fs::write(&dat, [1u8; BLOCK]).unwrap();
        let out = dir.path().join("out.img");
        for tl in ["4\n1\n0\n0\nnew 2,0,2\n", "4\n1\n0\n0\nzero 2,0,18446744073709551615\n"] {
            fs::write(&list, tl).unwrap();
            let err = sdat_to_raw(&list, &dat, &out, &mut Silent).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{tl}");
            assert!(!out.exists());
        }
    }

    #[test]
    fn rejects_diff_commands() {
        let dir = tempfile::tempdir().unwrap();
        let list = dir.path().join("system.transfer.list");
        fs::write(&list, "4\n1\n0\n0\nmove 2,0,1 2,0,1\n").unwrap();
        let dat = dir.path().join("system.new.dat");
        fs::write(&dat, b"").unwrap();
        let err = sdat_to_raw(&list, &dat, &dir.path().join("out.img"), &mut Silent).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }
}
