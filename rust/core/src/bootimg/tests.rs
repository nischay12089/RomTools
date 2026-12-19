//! Images are built here byte by byte at the offsets from mkbootimg.py (not with `repack`),
//! and the cpio with an independent writer, so a shared layout bug can't pass unnoticed.

use super::*;
use crate::fsmeta;
use crate::progress::Silent;
use std::fs;
use std::io::Write;

fn pad(out: &mut Vec<u8>, d: &[u8], page: usize) {
    out.extend_from_slice(d);
    out.resize(align(out.len(), page), 0);
}

/// GNU-cpio-like newc: uppercase hex, real-looking mtimes, trailer padded to 512.
fn newc(entries: &[(&str, u32, u32, u32, &[u8], u32, u32)]) -> Vec<u8> {
    let mut o = Vec::new();
    let put = |o: &mut Vec<u8>, ino: u32, name: &str, mode: u32, uid: u32, gid: u32, data: &[u8], ma: u32, mi: u32| {
        let f = [ino, mode, uid, gid, 1, 1_600_000_000, data.len() as u32, 3, 1, ma, mi, name.len() as u32 + 1, 0];
        o.extend_from_slice(b"070701");
        for x in f {
            o.extend_from_slice(format!("{x:08X}").as_bytes());
        }
        o.extend_from_slice(name.as_bytes());
        o.push(0);
        while o.len() % 4 != 0 {
            o.push(0);
        }
        o.extend_from_slice(data);
        while o.len() % 4 != 0 {
            o.push(0);
        }
    };
    for (i, (name, mode, uid, gid, data, ma, mi)) in entries.iter().enumerate() {
        put(&mut o, 1 + i as u32, name, *mode, *uid, *gid, data, *ma, *mi);
    }
    put(&mut o, 0, "TRAILER!!!", 0, 0, 0, b"", 0, 0);
    o.resize(o.len().div_ceil(512) * 512, 0);
    o
}

fn boot_cpio() -> Vec<u8> {
    newc(&[
        ("init", 0o100750, 0, 2000, b"#!init", 0, 0),
        ("sbin", 0o040750, 0, 0, b"", 0, 0),
        ("sbin/adbd", 0o104755, 0, 0, b"adbd-bin", 0, 0),
        ("bin", 0o120777, 0, 0, b"sbin", 0, 0),
        ("dev", 0o040755, 0, 0, b"", 0, 0),
        ("dev/console", 0o020600, 0, 5, b"", 5, 1),
    ])
}

fn gzip(d: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    e.write_all(d).unwrap();
    e.finish().unwrap()
}

fn lz4_legacy(d: &[u8]) -> Vec<u8> {
    let z = lz4_flex::block::compress(d);
    let mut o = 0x184C_2102u32.to_le_bytes().to_vec();
    o.extend_from_slice(&(z.len() as u32).to_le_bytes());
    o.extend_from_slice(&z);
    o
}

fn w(b: &mut [u8], o: usize, d: &[u8]) {
    b[o..o + d.len()].copy_from_slice(d);
}

const KERNEL: [u8; 3000] = [0xAA; 3000];

fn v2_image() -> Vec<u8> {
    let page = 2048;
    let (rd, rdtbo, dtb) = (gzip(&boot_cpio()), vec![0xBBu8; 100], vec![0xCCu8; 200]);
    let mut h = vec![0u8; page];
    w(&mut h, 0, b"ANDROID!");
    let fields = [
        (8, KERNEL.len() as u32), (12, 0x1000_8000), (16, rd.len() as u32), (20, 0x1100_0000), (24, 0), (28, 0),
        (32, 0x1000_0100), (36, 2048), (40, 2), (44, ((11 << 14) << 11) | (21 << 4 | 5)),
        (1632, rdtbo.len() as u32), (1644, 1660), (1648, dtb.len() as u32),
    ];
    for (o, v) in fields {
        w(&mut h, o, &v.to_le_bytes());
    }
    w(&mut h, 48, b"board1");
    w(&mut h, 64, b"console=ttyS0 androidboot.x=1");
    w(&mut h, 608, b"extra=1");
    w(&mut h, 576, &image_id(&[&KERNEL[..], &rd[..], &[], &rdtbo[..], &dtb[..]]));
    let rdtbo_off = page + align(KERNEL.len(), page) + align(rd.len(), page);
    w(&mut h, 1636, &(rdtbo_off as u64).to_le_bytes());
    w(&mut h, 1652, &0x11f0_0000u64.to_le_bytes());
    let mut img = h;
    for d in [&KERNEL[..], &rd[..], &rdtbo[..], &dtb[..]] {
        pad(&mut img, d, page);
    }
    img
}

fn kv(dir: &Path) -> HashMap<String, String> {
    fs::read_to_string(dir.join(INFO_FILE))
        .unwrap()
        .lines()
        .filter(|l| !l.contains("_sha256="))
        .filter_map(|l| l.split_once('=').map(|(a, b)| (a.into(), b.into())))
        .collect()
}

#[test]
fn sha1_vectors() {
    let mut s = Sha1::new();
    s.update(b"abc");
    assert_eq!(ramdisk::hex(&s.finish()), "a9993e364706816aba3e25717850c26c9cd0d89d");
    let mut s = Sha1::new();
    for _ in 0..1000 {
        s.update(&[b'a'; 1000][..999]);
        s.update(b"a");
    }
    assert_eq!(ramdisk::hex(&s.finish()), "34aa973cd4c4daa4f61eeb2bdbad27316534016f");
}

#[test]
fn codecs_roundtrip() {
    let data = boot_cpio().repeat(50);
    for comp in ["gzip", "lz4_legacy", "lz4", "xz", "lzma", "bzip2", "zstd", "none"] {
        let c = ramdisk::compress(&data, comp).unwrap();
        assert_eq!(ramdisk::detect(&c), if comp == "none" { "none" } else { comp });
        assert_eq!(ramdisk::decompress(&c, comp).unwrap(), data, "{comp}");
        // shortcut: lzma-rs encoders barely compress (xz stores, lzma ~1/6); swap encoder if edited xz/lzma ramdisks outgrow partitions.
        if !["xz", "lzma", "none"].contains(&comp) {
            assert!(c.len() < data.len() / 4, "{comp} does not compress");
        }
    }
    // two gzip members + zero padding
    let mut two = gzip(b"hello ");
    two.extend(gzip(b"world"));
    two.extend([0u8; 16]);
    assert_eq!(ramdisk::decompress(&two, "gzip").unwrap(), b"hello world");
}

#[test]
fn rejects_path_escape() {
    let evil = newc(&[("../evil", 0o100644, 0, 0, b"x", 0, 0)]);
    assert!(ramdisk::parse(&evil).is_err());
}

#[test]
fn boot_v2_unpack_repack() {
    let t = tempfile::tempdir().unwrap();
    let img = v2_image();
    let ip = t.path().join("boot.img");
    fs::write(&ip, &img).unwrap();
    let u = t.path().join("u");
    let info = unpack(&ip, &u, &mut Silent).unwrap();
    assert_eq!((info.header_version, info.page_size, info.vendor_boot), (2, 2048, false));
    assert_eq!(info.ramdisks, vec![("ramdisk".to_string(), "gzip".to_string())]);
    assert_eq!(fs::read(u.join("kernel")).unwrap(), KERNEL);
    assert_eq!(fs::read(u.join("recovery_dtbo")).unwrap(), vec![0xBB; 100]);
    assert_eq!(fs::read(u.join("dtb")).unwrap(), vec![0xCC; 200]);
    assert_eq!(fs::read(u.join("ramdisk/init")).unwrap(), b"#!init");
    assert_eq!(fs::read(u.join("ramdisk/sbin/adbd")).unwrap(), b"adbd-bin");
    assert!(u.join("ramdisk/dev").is_dir() && !u.join("ramdisk/dev/console").exists());
    assert!(!u.join("ramdisk/bin").exists());
    let k = kv(&u);
    assert_eq!(k["cmdline"], "console=ttyS0 androidboot.x=1");
    assert_eq!((k["extra_cmdline"].as_str(), k["board"].as_str()), ("extra=1", "board1"));
    assert_eq!(k["# os_version"], "11.0.0 patch_level=2021-05");

    // untouched: byte-identical
    let re = t.path().join("re.img");
    repack(&u, &re, &mut Silent).unwrap();
    assert_eq!(fs::read(&re).unwrap(), img);

    // edited: cpio rebuilt and recompressed, metadata kept
    fs::write(u.join("ramdisk/init"), b"#!init2").unwrap();
    fs::write(u.join("ramdisk/sbin/new.rc"), b"on boot").unwrap();
    repack(&u, &re, &mut Silent).unwrap();
    let u2 = t.path().join("u2");
    let info2 = unpack(&re, &u2, &mut Silent).unwrap();
    assert_eq!(info2, info);
    assert_eq!(kv(&u2), k);
    assert_eq!(fs::read(u2.join("ramdisk/init")).unwrap(), b"#!init2");
    assert_eq!(fs::read(u2.join("ramdisk/sbin/new.rc")).unwrap(), b"on boot");
    assert_eq!(fs::read(u2.join("kernel")).unwrap(), KERNEL);
    let cfg = u2.join("config");
    let fc = fs::read_to_string(cfg.join("ramdisk_fs_config")).unwrap();
    for line in ["ramdisk/init 0 2000 0750", "ramdisk/sbin/adbd 0 0 4755", "ramdisk/sbin 0 0 0750", "ramdisk/dev/console 0 5 0600", "ramdisk/sbin/new.rc 0 0 0644"] {
        assert!(fc.lines().any(|l| l == line), "{line} missing in\n{fc}");
    }
    assert_eq!(fsmeta::read_symlinks(&cfg, "ramdisk").unwrap(), vec![("/bin".to_string(), "sbin".to_string())]);
    let list = fs::read_to_string(cfg.join("ramdisk_cpio_list")).unwrap();
    assert!(list.starts_with("f /init\nd /sbin\nf /sbin/adbd\nl /bin\nd /dev\nc 5 1 /dev/console\nf /sbin/new.rc\n"), "{list}");
}

#[test]
fn avb_footer_keeps_partition_size() {
    let t = tempfile::tempdir().unwrap();
    let base = v2_image();
    let mut img = base.clone();
    img.resize(base.len() + 8192, 0);
    let l = img.len();
    w(&mut img, l - 64, b"AVBf");
    let ip = t.path().join("boot.img");
    fs::write(&ip, &img).unwrap();
    let u = t.path().join("u");
    assert!(unpack(&ip, &u, &mut Silent).unwrap().avb_footer);
    let re = t.path().join("re.img");
    let info = repack(&u, &re, &mut Silent).unwrap();
    assert!(info.avb_footer_dropped);
    let out = fs::read(&re).unwrap();
    assert_eq!(out.len(), l);
    assert_eq!(&out[..base.len()], &base[..]);
}

#[test]
fn boot_v4_no_kernel_with_signature() {
    let t = tempfile::tempdir().unwrap();
    let rd = newc(&[("init", 0o100755, 0, 0, b"x", 0, 0)]);
    let sig = vec![0x5Au8; 300];
    let mut img = vec![0u8; 4096];
    w(&mut img, 0, b"ANDROID!");
    for (o, v) in [(8, 0u32), (12, rd.len() as u32), (16, 0x1234), (20, 1584), (40, 4), (1580, sig.len() as u32)] {
        w(&mut img, o, &v.to_le_bytes());
    }
    w(&mut img, 44, b"init_boot_cmdline");
    pad(&mut img, &rd, 4096);
    pad(&mut img, &sig, 4096);
    let ip = t.path().join("init_boot.img");
    fs::write(&ip, &img).unwrap();
    let u = t.path().join("u");
    let info = unpack(&ip, &u, &mut Silent).unwrap();
    assert_eq!(info.ramdisks, vec![("ramdisk".to_string(), "none".to_string())]);
    assert!(!u.join("kernel").exists());
    assert_eq!(fs::read(u.join("boot_signature")).unwrap(), sig);
    let re = t.path().join("re.img");
    repack(&u, &re, &mut Silent).unwrap();
    assert_eq!(fs::read(&re).unwrap(), img);
}

#[test]
fn vendor_boot_v4_unpack_repack() {
    let t = tempfile::tempdir().unwrap();
    let page = 4096;
    let rd0 = lz4_legacy(&boot_cpio());
    let rd1 = gzip(&newc(&[("lib", 0o040755, 0, 0, b"", 0, 0), ("lib/a.ko", 0o100644, 0, 0, b"ko", 0, 0)]));
    let dtb = vec![0xDDu8; 500];
    let bootconfig = b"androidboot.hardware=foo\n".to_vec();
    let mut img = vec![0u8; page];
    w(&mut img, 0, b"VNDRBOOT");
    let fields = [
        (8, 4u32), (12, page as u32), (16, 0x1000_8000), (20, 0x1100_0000), (24, (rd0.len() + rd1.len()) as u32),
        (2076, 0x1000_0100), (2096, 2128), (2100, dtb.len() as u32), (2112, 2 * 108), (2116, 2), (2120, 108),
        (2124, bootconfig.len() as u32),
    ];
    for (o, v) in fields {
        w(&mut img, o, &v.to_le_bytes());
    }
    w(&mut img, 28, b"vendor=1");
    w(&mut img, 2080, b"vboard");
    w(&mut img, 2104, &0x11f0_0000u64.to_le_bytes());
    let mut table = vec![0u8; 216];
    for (i, (size, off, ty, name, bid)) in [(rd0.len(), 0, 1u32, &b""[..], 0u32), (rd1.len(), rd0.len(), 3, &b"dlkm"[..], 0x1234)].into_iter().enumerate() {
        let e = &mut table[i * 108..];
        w(e, 0, &(size as u32).to_le_bytes());
        w(e, 4, &(off as u32).to_le_bytes());
        w(e, 8, &ty.to_le_bytes());
        w(e, 12, name);
        w(e, 44, &bid.to_le_bytes());
    }
    let mut both = rd0.clone();
    both.extend_from_slice(&rd1);
    for d in [&both, &dtb, &table, &bootconfig] {
        pad(&mut img, d, page);
    }
    let ip = t.path().join("vendor_boot.img");
    fs::write(&ip, &img).unwrap();

    let u = t.path().join("u");
    let info = unpack(&ip, &u, &mut Silent).unwrap();
    assert!(info.vendor_boot);
    assert_eq!(info.header_version, 4);
    assert_eq!(
        info.ramdisks,
        vec![("vendor_ramdisk00".to_string(), "lz4_legacy".to_string()), ("vendor_ramdisk01".to_string(), "gzip".to_string())]
    );
    assert_eq!(fs::read(u.join("vendor_ramdisk01/lib/a.ko")).unwrap(), b"ko");
    assert_eq!(fs::read(u.join("bootconfig")).unwrap(), bootconfig);
    assert_eq!(fs::read(u.join("dtb")).unwrap(), dtb);
    let k = kv(&u);
    assert_eq!((k["vendor_ramdisk01_name"].as_str(), k["vendor_ramdisk01_type"].as_str()), ("dlkm", "3"));
    assert!(k["vendor_ramdisk01_board_id"].starts_with("0x00001234,0x00000000"));
    assert_eq!((k["cmdline"].as_str(), k["board"].as_str()), ("vendor=1", "vboard"));

    let re = t.path().join("re.img");
    repack(&u, &re, &mut Silent).unwrap();
    assert_eq!(fs::read(&re).unwrap(), img);

    fs::write(u.join("vendor_ramdisk00/init"), b"#!vendor-init").unwrap();
    repack(&u, &re, &mut Silent).unwrap();
    let u2 = t.path().join("u2");
    assert_eq!(unpack(&re, &u2, &mut Silent).unwrap(), info);
    assert_eq!(kv(&u2), k);
    assert_eq!(fs::read(u2.join("vendor_ramdisk00/init")).unwrap(), b"#!vendor-init");
    assert_eq!(fs::read(u2.join("vendor_ramdisk01.img")).unwrap(), rd1);
    assert_eq!(
        fsmeta::read_symlinks(&u2.join("config"), "vendor_ramdisk00").unwrap(),
        vec![("/bin".to_string(), "sbin".to_string())]
    );
}

#[test]
fn case_clash_never_loses_data() {
    let t = tempfile::tempdir().unwrap();
    let rd = gzip(&newc(&[("m", 0o040755, 0, 0, b"", 0, 0), ("m/X.ko", 0o100644, 0, 0, b"upper", 0, 0), ("m/x.ko", 0o100644, 0, 0, b"lower", 0, 0)]));
    let mut img = vec![0u8; 4096];
    w(&mut img, 0, b"ANDROID!");
    for (o, v) in [(12, rd.len() as u32), (20, 1584), (40, 4)] {
        w(&mut img, o, &v.to_le_bytes());
    }
    pad(&mut img, &rd, 4096);
    let ip = t.path().join("boot.img");
    fs::write(&ip, &img).unwrap();
    let u = t.path().join("u");
    let info = unpack(&ip, &u, &mut Silent).unwrap();
    if info.ramdisks[0].1 != "unknown" {
        assert_eq!(fs::read(u.join("ramdisk/m/X.ko")).unwrap(), b"upper");
        assert_eq!(fs::read(u.join("ramdisk/m/x.ko")).unwrap(), b"lower");
    } else {
        assert!(!u.join("ramdisk").exists());
    }
    let re = t.path().join("re.img");
    repack(&u, &re, &mut Silent).unwrap();
    assert_eq!(fs::read(&re).unwrap(), img);
    assert!(unpack(&ip, &u, &mut Silent).is_err(), "non-empty out_dir must be refused");
}

#[test]
fn rejects_garbage() {
    let t = tempfile::tempdir().unwrap();
    let ip = t.path().join("x.img");
    fs::write(&ip, vec![0u8; 8192]).unwrap();
    assert!(unpack(&ip, &t.path().join("u"), &mut Silent).is_err());
    let mut img = v2_image();
    img.truncate(4096); // header claims more than is there
    fs::write(&ip, &img).unwrap();
    assert!(unpack(&ip, &t.path().join("u"), &mut Silent).is_err());
}
