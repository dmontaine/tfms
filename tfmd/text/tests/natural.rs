// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Natural numeric order (names table `natural-sort-names.md`, rows 1-5 and 7): the comparison, the
//! index key with the same order, the digit table against the pinned Unicode 17.0.0 data.

use std::cmp::Ordering;
use text::natural::{digit_of, natural_compare, natural_key, DIGIT_ZEROS};

/// The row-5 known answers, each in the expected order.
const LISTS: &[&[&str]] = &[
    &["file1", "file2", "file10", "file20", "file100"],
    &["Room 9", "Room 10", "Room 10a", "Room 10b", "Room 11"],
    &["v1.2", "v1.9", "v1.10", "v2.0"],
    &["x7", "x07", "x007", "x8"],
    &["a2", "A2", "a10"],
    &["item\u{663}", "item10"],
    &["IMG_0009", "IMG_0010", "IMG_0100"],
];

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
}

fn shuffled(list: &[&str], seed: u64) -> Vec<String> {
    let mut v: Vec<String> = list.iter().map(|s| s.to_string()).collect();
    let mut r = Lcg(seed);
    for i in (1..v.len()).rev() {
        let j = (r.next() % (i as u64 + 1)) as usize;
        v.swap(i, j);
    }
    v
}

#[test]
fn row5_lists_sort_into_the_known_answers() {
    for (n, want) in LISTS.iter().enumerate() {
        for seed in 1..6u64 {
            let mut v = shuffled(want, seed * 7919 + n as u64);
            v.sort_by(|a, b| natural_compare(a, b, false));
            assert_eq!(v, want.to_vec(), "compare, list {n}, seed {seed}");
            let mut w = shuffled(want, seed * 104729 + n as u64);
            w.sort_by_key(|s| natural_key(s, false));
            assert_eq!(w, want.to_vec(), "key, list {n}, seed {seed}");
        }
    }
}

#[test]
fn the_key_order_is_the_compare_order_for_every_row5_pair() {
    for want in LISTS {
        for (i, a) in want.iter().enumerate() {
            for (j, b) in want.iter().enumerate() {
                let o = i.cmp(&j);
                assert_eq!(natural_compare(a, b, false), o, "{a} {b}");
                assert_eq!(natural_key(a, false).cmp(&natural_key(b, false)), o, "key {a} {b}");
            }
        }
    }
}

#[test]
fn a_digit_run_has_no_length_limit() {
    let d39 = "9".repeat(39);
    let d40 = format!("1{}", "0".repeat(39));
    let (a, b) = (format!("serial{d39}"), format!("serial{d40}"));
    assert_eq!(natural_compare(&a, &b, false), Ordering::Less);
    assert!(natural_key(&a, false) < natural_key(&b, false));
    // 40 digits against 39 digits, the longer one smaller in text order but larger in value
    let (c, d) = (format!("n{}", "1".repeat(40)), format!("n{}", "9".repeat(39)));
    assert_eq!(natural_compare(&c, &d, false), Ordering::Greater);
    assert!(natural_key(&c, false) > natural_key(&d, false));
    // equal values written with a different count of leading zeros
    let (e, f) = (format!("n{}5", "0".repeat(50)), "n5".to_string());
    assert_eq!(natural_compare(&e, &f, false), Ordering::Greater);
    assert!(natural_key(&e, false) > natural_key(&f, false));
    // a 300-digit run (the count itself is not a machine-width digit string)
    let (g, h) = ("9".repeat(300), format!("1{}", "0".repeat(300)));
    assert_eq!(natural_compare(&g, &h, false), Ordering::Less);
    assert!(natural_key(&g, false) < natural_key(&h, false));
}

#[test]
fn signs_points_and_separators_are_text() {
    assert_eq!(natural_compare("1.9", "1.10", false), Ordering::Less);
    assert_eq!(natural_compare("-5", "-10", false), Ordering::Less, "text - then 5 against 10");
    assert_eq!(natural_compare("1,000", "1,50", false), Ordering::Less, "the comma is text: 1, then 000 (0) against 50");
    assert_eq!(natural_compare("2e3", "10", false), Ordering::Less, "2 against 10, the e is no exponent");
}

#[test]
fn ties_are_ordered_and_total() {
    // fewer leading zeros first
    assert_eq!(natural_compare("7", "07", false), Ordering::Less);
    assert_eq!(natural_compare("07", "007", false), Ordering::Less);
    assert_eq!(natural_compare("007", "7", false), Ordering::Greater);
    // case: the plain collation of the whole text (a before A)
    assert_eq!(natural_compare("a1", "A1", false), Ordering::Less);
    assert_eq!(natural_compare("a1", "a1", false), Ordering::Equal);
    // ci folds case first: the same text
    assert_eq!(natural_compare("a1", "A1", true), Ordering::Equal);
    assert_eq!(natural_key("a1", true), natural_key("A1", true));
    assert_ne!(natural_key("a1", false), natural_key("A1", false));
    assert_eq!(natural_compare("File2", "file10", true), Ordering::Less);
    // run by run: the first digit run with fewer zeros decides
    assert_eq!(natural_compare("a07b1", "a7b01", false), Ordering::Greater);
    assert!(natural_key("a07b1", false) > natural_key("a7b01", false));
}

#[test]
fn digits_come_before_letters_and_after_punctuation() {
    assert_eq!(natural_compare("1", "a", false), Ordering::Less);
    assert_eq!(natural_compare("-", "1", false), Ordering::Less);
    assert_eq!(natural_compare("a 1", "ab", false), Ordering::Less);
    assert_eq!(natural_compare("a1", "ab", false), Ordering::Less);
    assert_eq!(natural_compare("", "a", false), Ordering::Less);
    assert_eq!(natural_compare("", "", false), Ordering::Equal);
    assert_eq!(natural_compare("a", "a1", false), Ordering::Less, "a shorter run list first");
}

#[test]
fn digits_of_other_scripts_compare_by_value() {
    // Arabic-Indic 3, Devanagari 12, fullwidth 7, mathematical bold 40
    assert_eq!(natural_compare("x\u{663}", "x10", false), Ordering::Less);
    assert_eq!(natural_compare("x\u{967}\u{968}", "x3", false), Ordering::Greater);
    assert_eq!(natural_compare("x\u{FF17}", "x8", false), Ordering::Less);
    assert_eq!(natural_compare("x\u{1D7D8}\u{1D7D8}", "x1", false), Ordering::Less, "a run of two zeros of one block is the value 0");
    // a change of digit script ends the run: 1 then (Arabic-Indic) 2 are two runs
    let a = "a1\u{662}";
    let b = "a1";
    assert_eq!(natural_compare(a, b, false), Ordering::Greater);
    assert_eq!(digit_of('5'), Some((0, 5)));
    assert_eq!(digit_of('\u{663}'), Some((1, 3)));
    assert_eq!(digit_of('a'), None);
    assert_eq!(digit_of('\u{B2}'), None, "superscript two is No, not Nd");
}

#[test]
fn random_digit_and_letter_strings_agree_between_compare_and_key() {
    let alphabet: Vec<char> = "0123456789aAbB .-_x\u{663}".chars().collect();
    let mut r = Lcg(12345);
    let mut all: Vec<String> = Vec::new();
    for _ in 0..400 {
        let len = (r.next() % 9) as usize;
        let s: String = (0..len).map(|_| alphabet[(r.next() % alphabet.len() as u64) as usize]).collect();
        all.push(s);
    }
    for ci in [false, true] {
        for a in &all {
            for b in all.iter().take(120) {
                let c = natural_compare(a, b, ci);
                let k = natural_key(a, ci).cmp(&natural_key(b, ci));
                if k == Ordering::Equal {
                    // texts the collation itself cannot tell apart (another script's 3 and 3) share a key;
                    // the comparison alone then orders them by code point
                    let (fa, fb) = if ci { (text::compare::fold_full(a), text::compare::fold_full(b)) } else { (a.clone(), b.clone()) };
                    assert_eq!(text::collate::sortkey(&fa), text::collate::sortkey(&fb), "ci {ci}: {a:?} {b:?}");
                } else {
                    assert_eq!(c, k, "ci {ci}: {a:?} {b:?}");
                }
                assert_eq!(natural_compare(b, a, ci), c.reverse(), "ci {ci}: asymmetric {a:?} {b:?}");
            }
        }
        // a sort by compare is a sort by key
        let mut by_cmp = all.clone();
        by_cmp.sort_by(|a, b| natural_compare(a, b, ci));
        let mut by_key = all.clone();
        by_key.sort_by_key(|s| natural_key(s, ci));
        let kk = |v: &Vec<String>| v.iter().map(|s| natural_key(s, ci)).collect::<Vec<_>>();
        assert_eq!(kk(&by_cmp), kk(&by_key));
    }
}

#[test]
fn transitivity_on_a_sample() {
    let alphabet: Vec<char> = "01a A.9".chars().collect();
    let mut r = Lcg(99);
    let all: Vec<String> = (0..60).map(|_| (0..(r.next() % 6)).map(|_| alphabet[(r.next() % alphabet.len() as u64) as usize]).collect()).collect();
    for a in &all {
        for b in &all {
            for c in &all {
                if natural_compare(a, b, false) != Ordering::Greater && natural_compare(b, c, false) != Ordering::Greater {
                    assert_ne!(natural_compare(a, c, false), Ordering::Greater, "{a:?} {b:?} {c:?}");
                }
            }
        }
    }
}

#[test]
fn a_zero_byte_in_a_collation_key_does_not_break_the_order() {
    // keys hold 00 bytes inside weights; every pair of these keeps its order
    let v = ["a", "b", "z", "\u{e9}", "\u{4e00}", "\u{4e8c}", "a1", "z1", "\u{4e00}1", "\u{4e8c}1"];
    for a in v {
        for b in v {
            assert_eq!(natural_compare(a, b, false), natural_key(a, false).cmp(&natural_key(b, false)), "{a:?} {b:?}");
        }
    }
}

#[test]
fn the_digit_table_is_the_nd_blocks_of_unicode_17() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../thirdparty/unicode/ucd-17.0.0/UnicodeData.txt");
    let data = std::fs::read_to_string(path).expect("the pinned UnicodeData.txt");
    let mut nd: Vec<u32> = Vec::new();
    for line in data.lines() {
        let f: Vec<&str> = line.split(';').collect();
        if f.len() > 6 && f[2] == "Nd" {
            nd.push(u32::from_str_radix(f[0], 16).unwrap());
        }
    }
    assert_eq!(nd.len(), 770);
    let mut mine: Vec<u32> = Vec::new();
    for z in DIGIT_ZEROS {
        for d in 0..10 {
            mine.push(z + d);
        }
    }
    assert_eq!(mine, nd, "the table is exactly the Nd characters");
    for (i, z) in DIGIT_ZEROS.iter().enumerate() {
        for d in 0..10u32 {
            assert_eq!(digit_of(char::from_u32(z + d).unwrap()), Some((i, d as u8)));
        }
    }
}
