// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The generator: SHA-256 vectors, the table-building helpers, and the claim that matters -
//! a re-run produces byte-identical tables, equal to the ones checked in under
//! `text/src/tables/`.  Reads the Unicode 17.0.0 data pinned in `thirdparty/unicode/ucd-17.0.0`.

use unicode_gen::gen::fold_runs;
use unicode_gen::sha256::sha256_hex;
use unicode_gen::ucd::{cp_range, fields, merge, runs};

#[test]
fn sha256_known_vectors() {
    assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(
        sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    // a message spanning several blocks
    let million_a = vec![b'a'; 1_000_000];
    assert_eq!(sha256_hex(&million_a), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
}

#[test]
fn line_and_range_helpers() {
    assert_eq!(fields("0041 ; Lu # comment").unwrap(), vec!["0041", "Lu"]);
    assert!(fields("# only a comment").is_none());
    assert!(fields("   ").is_none());
    assert_eq!(cp_range("0041").unwrap(), (0x41, 0x41));
    assert_eq!(cp_range("0041..005A").unwrap(), (0x41, 0x5A));
    assert!(cp_range("0050..0041").is_err());
    assert!(cp_range("110000").is_err());
    assert_eq!(merge(vec![(5, 6), (1, 2), (3, 4), (10, 12), (11, 11)]), vec![(1, 6), (10, 12)]);
    let mut v = vec![0u8; 12];
    v[2] = 7;
    v[3] = 7;
    v[4] = 8;
    v[9] = 7;
    assert_eq!(runs(&v), vec![(2, 3, 7), (4, 4, 8), (9, 9, 7)]);
}

#[test]
fn fold_runs_expand_back_to_the_input() {
    let input: Vec<(u32, u32)> = vec![
        (0x41, 0x61),
        (0x42, 0x62),
        (0x43, 0x63),
        (0x100, 0x101),
        (0x102, 0x103),
        (0x104, 0x105),
        (0x200, 0x300),
        (0x300, 0x400),
        (0x1000, 0x1010),
    ];
    let r = fold_runs(&input);
    let mut back = Vec::new();
    for (lo, hi, step, delta) in r {
        let mut cp = lo;
        while cp <= hi {
            back.push((cp, (cp as i64 + delta) as u32));
            cp += step;
        }
    }
    assert_eq!(back, input);
}

#[test]
fn pinned_files_match_their_sha256sums() {
    let dir = unicode_gen::pinned_ucd_dir();
    let list_path = dir.join("SHA256SUMS");
    let list = std::fs::read_to_string(&list_path).unwrap_or_else(|e| panic!("{}: {e}", list_path.display()));
    let mut n = 0;
    for line in list.lines().filter(|l| !l.trim().is_empty()) {
        let (hex, rel) = line.split_once("  ").unwrap_or_else(|| panic!("bad SHA256SUMS line {line:?}"));
        let path = dir.join(rel.trim());
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(sha256_hex(&bytes), hex.trim(), "{rel}: the pinned file differs from SHA256SUMS");
        n += 1;
    }
    assert!(n >= 13, "SHA256SUMS lists only {n} files");
}

fn tables_dir() -> std::path::PathBuf {
    unicode_gen::default_out_dir()
}

#[test]
fn rerun_is_byte_identical_and_equals_the_checked_in_tables() {
    let ucd = unicode_gen::pinned_ucd_dir();
    let first = unicode_gen::generate(&ucd).expect("generate (needs the pinned data in thirdparty/unicode/ucd-17.0.0)");
    let second = unicode_gen::generate(&ucd).expect("generate again");
    // six tables, and the seventh: `assigned.rs` (backups stage 6, the assigned code points a kit passphrase may hold)
    assert_eq!(first.len(), 7);
    for (a, b) in first.iter().zip(&second) {
        assert_eq!(a.name, b.name);
        assert_eq!(a.render(), b.render(), "{} differs between two runs", a.name);
    }
    for o in &first {
        let path = tables_dir().join(&o.name);
        let on_disk = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(on_disk, o.render(), "{} is not what the generator writes: re-run unicode-gen", o.name);
    }
}

#[test]
fn every_generated_file_names_the_version_the_sources_and_the_licence() {
    let outs = unicode_gen::generate(&unicode_gen::pinned_ucd_dir()).unwrap();
    for o in &outs {
        let t = o.render();
        assert!(t.starts_with("// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.\n"), "{}", o.name);
        assert!(t.contains("Unicode 17.0.0"), "{}", o.name);
        assert!(t.contains("UNICODE, INC. LICENSE AGREEMENT"), "{}", o.name);
        assert!(t.contains("Permission is hereby granted"), "{}", o.name);
        // the licence is the package's exact text, line for line
        let lic_path = unicode_gen::pinned_ucd_dir().join(unicode_gen::ucd::PINNED_LICENCE);
        let pkg = std::fs::read_to_string(&lic_path).unwrap_or_else(|e| panic!("{}: {e}", lic_path.display()));
        assert!(t.contains(unicode_gen::ucd::LICENCE_LABEL), "{}: licence label missing", o.name);
        let begin = t.find(unicode_gen::ucd::LICENCE_BEGIN).expect("licence begin marker") + unicode_gen::ucd::LICENCE_BEGIN.len() + 1;
        let end = t.find(unicode_gen::ucd::LICENCE_END).expect("licence end marker");
        let rebuilt: String = t[begin..end]
            .lines()
            .map(|l| format!("{}\n", l.strip_prefix("// ").unwrap_or(l.strip_prefix("//").unwrap_or(l))))
            .collect();
        let want: String = pkg.lines().map(|l| format!("{l}\n")).collect();
        assert_eq!(rebuilt, want, "{}: the licence text differs from the package's", o.name);
        assert!(t.contains(&unicode_gen::sha256::sha256_hex(pkg.as_bytes())), "{}: licence hash missing", o.name);
        assert!(t.contains("Sources (SHA-256):"), "{}", o.name);
        // every source line carries a 64-digit hash
        let n = t
            .lines()
            .filter(|l| l.starts_with("//   ") && l.len() > 70 && l[5..69].chars().all(|c| c.is_ascii_hexdigit()))
            .count();
        assert!(n >= 1, "{}: no hashed source lines", o.name);
    }
}
