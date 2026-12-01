// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! E2b conformance against the Unicode 17.0.0 files pinned in the repository
//! (`thirdparty/unicode/ucd-17.0.0`): every line of `NormalizationTest.txt` (columns NFC and
//! NFD), every line of `auxiliary/GraphemeBreakTest.txt`, and the case folding and collation data
//! files checked against the generated tables code point by code point.  The tests FAIL, not
//! skip, when a file is missing.

use text::casefold::fold;
use text::collate::sortkey;
use text::grapheme::graphemes;
use text::normalize::{nfc, nfd};

const UCD: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../thirdparty/unicode/ucd-17.0.0");

fn read(rel: &str) -> String {
    let p = format!("{UCD}/{rel}");
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("the pinned Unicode data is needed: {p}: {e}"))
}

fn from_hex_list(s: &str) -> String {
    s.split_whitespace()
        .map(|h| char::from_u32(u32::from_str_radix(h, 16).unwrap()).expect("scalar value"))
        .collect()
}

#[test]
fn normalization_test_txt_every_line_nfc_and_nfd() {
    let text = read("NormalizationTest.txt");
    let mut lines = 0;
    let mut part1_singles = std::collections::BTreeSet::new();
    let mut part = 0;
    for line in text.lines() {
        if line.starts_with("@Part") {
            part = line[5..6].parse().unwrap();
            continue;
        }
        let body = line.split('#').next().unwrap().trim();
        if body.is_empty() {
            continue;
        }
        let c: Vec<String> = body.split(';').take(5).map(from_hex_list).collect();
        assert_eq!(c.len(), 5, "{line}");
        lines += 1;
        if part == 1 && c[0].chars().count() == 1 {
            part1_singles.insert(c[0].chars().next().unwrap());
        }
        // NFC: c2 == toNFC(c1) == toNFC(c2) == toNFC(c3); c4 == toNFC(c4) == toNFC(c5)
        assert_eq!(c[1], nfc(&c[0]), "NFC(c1) {line}");
        assert_eq!(c[1], nfc(&c[1]), "NFC(c2) {line}");
        assert_eq!(c[1], nfc(&c[2]), "NFC(c3) {line}");
        assert_eq!(c[3], nfc(&c[3]), "NFC(c4) {line}");
        assert_eq!(c[3], nfc(&c[4]), "NFC(c5) {line}");
        // NFD: c3 == toNFD(c1) == toNFD(c2) == toNFD(c3); c5 == toNFD(c4) == toNFD(c5)
        assert_eq!(c[2], nfd(&c[0]), "NFD(c1) {line}");
        assert_eq!(c[2], nfd(&c[1]), "NFD(c2) {line}");
        assert_eq!(c[2], nfd(&c[2]), "NFD(c3) {line}");
        assert_eq!(c[4], nfd(&c[3]), "NFD(c4) {line}");
        assert_eq!(c[4], nfd(&c[4]), "NFD(c5) {line}");
    }
    // every character not listed on its own in Part 1 is unchanged by both forms
    let mut unlisted = 0;
    for cp in 0..=0x10FFFFu32 {
        if let Some(ch) = char::from_u32(cp) {
            if !part1_singles.contains(&ch) {
                let s = ch.to_string();
                assert_eq!(nfc(&s), s, "NFC of unlisted U+{cp:04X}");
                assert_eq!(nfd(&s), s, "NFD of unlisted U+{cp:04X}");
                unlisted += 1;
            }
        }
    }
    println!("NormalizationTest.txt: {lines} lines passed (NFC and NFD); {unlisted} unlisted characters unchanged");
    assert!(lines > 19_000, "only {lines} lines read");
}

#[test]
fn grapheme_break_test_txt_every_line() {
    let text = read("auxiliary/GraphemeBreakTest.txt");
    let mut lines = 0;
    for line in text.lines() {
        let body = line.split('#').next().unwrap().trim();
        if body.is_empty() {
            continue;
        }
        let mut s = String::new();
        let mut expected: Vec<usize> = Vec::new(); // byte offsets of the boundaries after the first
        for tok in body.split_whitespace() {
            match tok {
                "\u{00F7}" => {
                    if !s.is_empty() {
                        expected.push(s.len());
                    }
                }
                "\u{00D7}" => {}
                h => s.push(char::from_u32(u32::from_str_radix(h, 16).unwrap()).unwrap()),
            }
        }
        let mut got = Vec::new();
        let mut pos = 0;
        for g in graphemes(&s) {
            pos += g.len();
            got.push(pos);
        }
        assert_eq!(got, expected, "{line}");
        lines += 1;
    }
    println!("GraphemeBreakTest.txt: {lines} lines passed");
    assert!(lines > 700, "only {lines} lines read");
}

#[test]
fn case_folding_txt_every_code_point() {
    let text = read("CaseFolding.txt");
    let mut want: std::collections::BTreeMap<u32, String> = std::collections::BTreeMap::new();
    for line in text.lines() {
        let body = line.split('#').next().unwrap();
        let f: Vec<&str> = body.split(';').map(|x| x.trim()).collect();
        if f.len() < 3 || !(f[1] == "C" || f[1] == "F") {
            continue;
        }
        want.insert(u32::from_str_radix(f[0], 16).unwrap(), from_hex_list(f[2]));
    }
    let mut n = 0;
    for cp in 0..=0x10FFFFu32 {
        let Some(ch) = char::from_u32(cp) else { continue };
        let s = ch.to_string();
        let expect = want.get(&cp).cloned().unwrap_or_else(|| s.clone());
        assert_eq!(fold(&s), expect, "fold U+{cp:04X}");
        n += 1;
    }
    println!("CaseFolding.txt: {} C+F mappings and {} code points checked", want.len(), n);
}

/// One data line of allkeys.txt: the key and its elements as (primary, secondary, tertiary).
fn allkeys_lines() -> Vec<(Vec<char>, Vec<(u32, u32, u32)>)> {
    let text = read("allkeys.txt");
    let mut out = Vec::new();
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') || line.starts_with('@') {
            continue;
        }
        let body = line.split('#').next().unwrap();
        let (k, v) = body.split_once(';').unwrap();
        let key: Vec<char> = k.split_whitespace().map(|h| char::from_u32(u32::from_str_radix(h, 16).unwrap()).unwrap()).collect();
        let mut ces = Vec::new();
        for part in v.split('[').skip(1) {
            let part = part.split(']').next().unwrap();
            let w: Vec<u32> = part[1..].split('.').map(|x| u32::from_str_radix(x, 16).unwrap()).collect();
            ces.push((w[0], w[1], w[2]));
        }
        out.push((key, ces));
    }
    out
}

fn key_from_ces(ces: &[(u32, u32, u32)]) -> Vec<u8> {
    let mut l = [Vec::new(), Vec::new(), Vec::new()];
    for &(p, s, t) in ces {
        for (i, w) in [p, s, t].into_iter().enumerate() {
            if w != 0 {
                l[i].extend_from_slice(&(w as u16).to_be_bytes());
            }
        }
    }
    let mut k = l[0].clone();
    k.extend_from_slice(&[0, 0]);
    k.extend(&l[1]);
    k.extend_from_slice(&[0, 0]);
    k.extend(&l[2]);
    k
}

#[test]
fn allkeys_txt_every_reachable_entry_gives_its_key() {
    let mut checked = 0;
    let mut skipped_unreachable = 0;
    for (key, ces) in allkeys_lines() {
        let s: String = key.iter().collect();
        if nfd(&s) != s {
            // a character with a canonical decomposition is never looked up: the string is
            // decomposed first (the table leaves these entries out)
            skipped_unreachable += 1;
            continue;
        }
        assert_eq!(sortkey(&s), key_from_ces(&ces), "allkeys entry for {:?}", key.iter().map(|c| format!("{:04X}", *c as u32)).collect::<Vec<_>>());
        checked += 1;
    }
    println!("allkeys.txt: {checked} entries reproduced exactly; {skipped_unreachable} skipped (decomposable, unreachable after NFD)");
    assert!(checked > 30_000);
}
