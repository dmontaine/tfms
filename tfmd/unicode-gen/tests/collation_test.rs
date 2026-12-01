// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Unicode's own UCA conformance file for tfmd's weighting (CollationTest_NON_IGNORABLE.txt,
//! 17.0.0), vendored in `thirdparty/unicode/CollationTest.zip`.  The file's rule: the lines are
//! in non-decreasing collation order, so every consecutive pair must have SORTKEYs in
//! non-decreasing order.  The zip is checked against its pinned SHA-256 first; the member is read
//! with the system `unzip` (the test refuses clearly when it is missing).

use std::path::PathBuf;
use std::process::Command;
use unicode_gen::sha256::sha256_hex;

const ZIP_SHA256: &str = "9ba92cb7627c2d09ba537dc2035d006f44f0cafb4e2198f147897fdd9d71bb10";

fn zip_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../thirdparty/unicode/CollationTest.zip")
}

#[test]
fn every_consecutive_pair_of_collationtest_non_ignorable_sorts_in_order() {
    let zp = zip_path();
    let bytes = std::fs::read(&zp).unwrap_or_else(|e| panic!("cannot read {}: {e}", zp.display()));
    assert_eq!(sha256_hex(&bytes), ZIP_SHA256, "CollationTest.zip is not the pinned 17.0.0 file: refusing to test against it");
    let out = Command::new("unzip")
        .args(["-p"])
        .arg(&zp)
        .arg("CollationTest/CollationTest_NON_IGNORABLE.txt")
        .output()
        .unwrap_or_else(|e| panic!("the system `unzip` is needed for this test and could not be run: {e}"));
    assert!(out.status.success(), "unzip failed: {}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8(out.stdout).expect("the test file is UTF-8");
    let mut prev: Option<(String, Vec<u8>, usize)> = None;
    let (mut pairs, mut fails, mut skipped) = (0usize, Vec::new(), 0usize);
    for (n, line) in text.lines().enumerate() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let cps = line.split(';').next().unwrap();
        let mut s = String::new();
        let mut surrogate = false;
        for h in cps.split_whitespace() {
            let cp = u32::from_str_radix(h, 16).expect("hex code point");
            match char::from_u32(cp) {
                Some(c) => s.push(c),
                // lone surrogates cannot be UTF-8 text: the file's header says to skip those lines
                None => surrogate = true,
            }
        }
        if surrogate {
            skipped += 1;
            continue;
        }
        let key = text::collate::sortkey(&s);
        if let Some((ps, pk, pn)) = &prev {
            pairs += 1;
            if pk > &key && fails.len() < 20 {
                fails.push(format!("line {} ({:?}) sorts after line {} ({:?})", pn, ps, n + 1, cps));
            } else if pk > &key {
                fails.push(String::new());
            }
        }
        prev = Some((cps.to_string(), key, n + 1));
    }
    eprintln!("CollationTest_NON_IGNORABLE: {pairs} consecutive pairs checked, {} out of order, {skipped} surrogate lines skipped", fails.len());
    assert!(pairs > 100_000, "too few pairs read: {pairs}");
    assert!(fails.is_empty(), "{} pairs out of order, first ones:\n{}", fails.len(), fails.iter().filter(|f| !f.is_empty()).cloned().collect::<Vec<_>>().join("\n"));
}
