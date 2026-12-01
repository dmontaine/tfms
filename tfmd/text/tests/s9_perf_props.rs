// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The quadratic guard (design section 9) and property tests over mixed scripts, with a small
//! random generator of our own.  The timing assertions are meant for `--release`.

use std::time::Instant;
use text::chars::*;
use text::darray::*;
use text::decimal::Decimal;
use text::encode::*;
use text::json::*;
use text::locate::{locate, At};
use text::multi;
use text::regex::Regex;
use text::{FM, SM, VM};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Pieces from many scripts: Latin, accents, sharp s, Greek, Cyrillic, Han, Arabic, Hebrew,
/// Devanagari, emoji, a combining mark, a zero-width joiner, spaces and punctuation.
const ALPHABET: &[&str] = &[
    "a", "Z", "q", "é", "ß", "ñ", "Σ", "ς", "я", "Ж", "漢", "字", "日", "ع", "ب", "ש", "अ", "😀", "👍🏽", "\u{301}", "\u{200d}", " ",
    ".", ",", "1", "0", "-", "€", "ﬁ", "İ", "'", "\"", "\\", "\t", "{T}", "{I}",
];

fn rand_text(r: &mut Rng, max: usize) -> String {
    let n = r.below(max + 1);
    let mut s = String::new();
    for _ in 0..n {
        let p = ALPHABET[r.below(ALPHABET.len())];
        s.push_str(&p.replace("{T}", "\u{1a}").replace("{I}", "\u{1c}"));
    }
    s
}

/// An element: text with no field, value or subvalue mark.
fn rand_elem(r: &mut Rng) -> String {
    rand_text(r, 6)
}

fn rand_array(r: &mut Rng) -> String {
    let mut s = String::new();
    let nf = 1 + r.below(4);
    for f in 0..nf {
        if f > 0 {
            s.push(FM as char);
        }
        let nv = 1 + r.below(3);
        for v in 0..nv {
            if v > 0 {
                s.push(VM as char);
            }
            let ns = 1 + r.below(3);
            for k in 0..ns {
                if k > 0 {
                    s.push(SM as char);
                }
                s.push_str(&rand_elem(r));
            }
        }
    }
    s
}

#[test]
fn s9_quadratic_guard_one_megabyte_scan() {
    // 1 MB of non-ASCII text: 2-byte, 3-byte and 4-byte characters
    let unit = "é€😀ab";
    let reps = 1_000_000 / unit.len();
    let s = unit.repeat(reps);
    let t = TStr::new(s.clone());
    let n = t.char_len();
    assert_eq!(n, reps * 5);
    let start = Instant::now();
    let mut checksum = 0usize;
    for i in 1..=n as i64 {
        checksum += t.sub(i, 1).len();
    }
    assert_eq!(checksum, s.len());
    let e = start.elapsed();
    assert!(e.as_secs_f64() < 1.0, "forward scan took {e:?}");
    // and a backward scan
    let start = Instant::now();
    let mut checksum = 0usize;
    for i in (1..=n as i64).rev() {
        checksum += t.sub(i, 1).len();
    }
    assert_eq!(checksum, s.len());
    assert!(start.elapsed().as_secs_f64() < 1.0, "backward scan took {:?}", start.elapsed());
    // and a window slid along
    let start = Instant::now();
    let mut total = 0;
    for i in 1..=(n as i64 - 10) {
        total += t.sub(i, 10).chars().count();
    }
    assert_eq!(total, (n - 10) * 10);
    assert!(start.elapsed().as_secs_f64() < 1.0);
}

#[test]
fn s9_ascii_strings_index_bytes_directly() {
    let t = TStr::new("x".repeat(1_000_000));
    assert!(t.is_ascii());
    let start = Instant::now();
    let mut c = 0;
    for i in (1..=1_000_000i64).rev().step_by(7) {
        c += t.sub(i, 1).len();
    }
    assert_eq!(c, (1..=1_000_000i64).step_by(7).count());
    assert!(start.elapsed().as_secs_f64() < 1.0);
    // random access on a non-ASCII string stays correct whatever the order
    let u = "é".repeat(1000) + "x";
    let t = TStr::new(u);
    for i in [1000, 1, 500, 1001, 2, 999, 1001, 1] {
        let want = if i == 1001 { "x" } else { "é" };
        assert_eq!(t.sub(i, 1), want, "{i}");
    }
}

#[test]
fn s9_property_substring_matches_a_reference() {
    let mut r = Rng(0x1234_5678_9ABC_DEF1);
    for _ in 0..3000 {
        let s = rand_text(&mut r, 40);
        let chars: Vec<char> = s.chars().collect();
        let t = TStr::new(s.clone());
        assert_eq!(t.char_len(), chars.len());
        assert_eq!(char_len(&s), chars.len());
        for _ in 0..6 {
            let start = r.below(chars.len() + 6) as i64 - 3;
            let len = r.below(chars.len() + 6) as i64 - 2;
            let st = (start.max(1) - 1) as usize;
            let want: String = if len <= 0 { String::new() } else { chars.iter().skip(st).take(len as usize).collect() };
            assert_eq!(t.sub(start, len), want, "{s:?}[{start},{len}]");
            assert_eq!(substr(&s, start, len), want);
        }
        let n = r.below(chars.len() + 3) as i64 - 1;
        let want: String = if n <= 0 { String::new() } else { chars[chars.len().saturating_sub(n as usize)..].iter().collect() };
        assert_eq!(t.last(n), want);
    }
}

#[test]
fn s9_property_length_of_a_concatenation_is_the_sum() {
    let mut r = Rng(42);
    for _ in 0..3000 {
        let a = rand_text(&mut r, 30);
        let b = rand_text(&mut r, 30);
        let c = format!("{a}{b}");
        assert_eq!(char_len(&c), char_len(&a) + char_len(&b));
        assert_eq!(text::textfn::len(&c), text::textfn::len(&a) + text::textfn::len(&b));
        assert_eq!(text::textfn::bytelen(&c), a.len() + b.len());
        // overlay never changes the length in characters
        let o = overlay(&c, r.below(40) as i64 - 3, r.below(10) as i64, &rand_text(&mut r, 5));
        assert_eq!(char_len(&o), char_len(&c));
        // splice length is predictable
        let nw = rand_text(&mut r, 5);
        let st = 1 + r.below(char_len(&c) + 2) as i64;
        let ln = r.below(6) as i64;
        let sp = splice(&c, st, ln, &nw);
        let removed = (ln as usize).min(char_len(&c).saturating_sub((st - 1) as usize));
        assert_eq!(char_len(&sp), char_len(&c) - removed + char_len(&nw));
    }
}

#[test]
fn s9_property_extract_after_replace_returns_what_was_written() {
    let mut r = Rng(7);
    for _ in 0..4000 {
        let da = rand_array(&mut r);
        let (f, v, s) = (1 + r.below(5) as i64, r.below(5) as i64, r.below(4) as i64);
        let new = rand_elem(&mut r);
        let out = replace(&da, f, v, s, &new).unwrap();
        assert_eq!(extract(&out, f, v, s), new, "{da:?} <{f},{v},{s}> = {new:?}");
        // the other fields before f are untouched
        for g in 1..f {
            assert_eq!(extract(&out, g, 0, 0), extract(&da, g, 0, 0));
        }
    }
}

#[test]
fn s9_property_insert_puts_the_element_in_and_shifts_the_rest() {
    let mut r = Rng(99);
    for _ in 0..3000 {
        let da = rand_array(&mut r);
        let nf = dcount(&da, "\u{1d}");
        let f = 1 + r.below(nf + 1) as i64;
        let new = rand_elem(&mut r);
        let out = insert(&da, f, 0, 0, &new).unwrap();
        assert_eq!(extract(&out, f, 0, 0), new);
        if (f as usize) <= nf {
            // the old field f is now field f + 1, unless the insertion replaced an empty last one
            let old = extract(&da, f, 0, 0);
            let shifted = extract(&out, f + 1, 0, 0);
            let replaced_empty_last = f as usize == nf && old.is_empty();
            assert!(shifted == old || replaced_empty_last, "{da:?} {f} {new:?}");
        }
    }
}

#[test]
fn s9_property_delete_removes_one_field() {
    let mut r = Rng(5);
    for _ in 0..3000 {
        let da = rand_array(&mut r);
        let nf = dcount(&da, "\u{1d}") as i64;
        let f = 1 + r.below(nf as usize + 2) as i64;
        let out = delete(&da, f, 0, 0);
        if f <= nf {
            // an empty result counts 0 (DCOUNT of the null string)
            assert!(dcount(&out, "\u{1d}") as i64 == nf - 1 || out.is_empty(), "{da:?} {f}");
            for g in 1..f {
                assert_eq!(extract(&out, g, 0, 0), extract(&da, g, 0, 0));
            }
            for g in f..nf {
                assert_eq!(extract(&out, g, 0, 0), extract(&da, g + 1, 0, 0));
            }
        } else {
            assert_eq!(out, da);
        }
    }
}

#[test]
fn s9_property_json_round_trip() {
    let mut r = Rng(31337);
    for _ in 0..3000 {
        let da = rand_array(&mut r);
        let j = to_json_fields(&da);
        assert_eq!(from_json_fields(&j).unwrap(), da, "{j}");
        // the canonical text is itself valid JSON
        assert!(parse(&j).is_ok());
        assert!(j.is_ascii() || !j.chars().any(|c| (c as u32) < 0x20 || c as u32 == 0x7F));
    }
}

#[test]
fn s9_property_base64_round_trip() {
    let mut r = Rng(2024);
    for _ in 0..3000 {
        let n = r.below(100);
        let bytes: Vec<u8> = (0..n).map(|_| r.below(256) as u8).collect();
        assert_eq!(base64_decode(&base64_encode(&bytes)).unwrap(), bytes);
        assert_eq!(base64url_decode(&base64url_encode(&bytes)).unwrap(), bytes);
    }
    for _ in 0..1000 {
        let s = rand_text(&mut r, 20);
        assert_eq!(url_decode(&url_encode(&s)).unwrap(), s);
        assert_eq!(html_unescape(&html_escape(&s)), s);
    }
}

#[test]
fn s9_property_regex_literal_search_agrees_with_str_find() {
    let mut r = Rng(777);
    for _ in 0..1500 {
        let hay = rand_text(&mut r, 30);
        let needle: String = rand_text(&mut r, 3).chars().filter(|c| !c.is_control() && *c != '\\').collect();
        // escape every metacharacter so the pattern is a literal
        let pat: String = needle.chars().flat_map(|c| if c.is_ascii_punctuation() { vec!['\\', c] } else { vec![c] }).collect();
        let re = Regex::new(&pat).unwrap();
        let want = hay.find(&needle).map(|b| (b, b + needle.len()));
        assert_eq!(re.find(&hay), want, "{pat:?} in {hay:?}");
    }
}

#[test]
fn s9_property_locate_ordered_agrees_with_binary_position() {
    let mut r = Rng(11);
    for _ in 0..1500 {
        let mut items: Vec<String> = (0..1 + r.below(6)).map(|_| rand_elem(&mut r)).filter(|e| !e.is_empty()).collect();
        if items.is_empty() {
            items.push("m".into());
        }
        items.sort();
        let list = items.join("\u{1e}");
        let probe = rand_elem(&mut r);
        let res = locate(&probe, &list, At::Values { field: 1, start: 1 }, "AL").unwrap();
        let first_ge = items.iter().position(|e| e.as_str() >= probe.as_str());
        match first_ge {
            Some(i) if items[i] == probe => assert_eq!((res.found, res.pos), (true, i + 1)),
            Some(i) => assert_eq!((res.found, res.pos), (false, i + 1)),
            None => assert_eq!((res.found, res.pos), (false, items.len() + 1)),
        }
    }
}

#[test]
fn s9_property_array_addition_is_commutative_and_matches_scalar_math() {
    let mut r = Rng(8);
    for _ in 0..1500 {
        let mk = |r: &mut Rng| -> String {
            let n = 1 + r.below(5);
            (0..n).map(|_| format!("{}", r.below(2000) as i64 - 1000)).collect::<Vec<_>>().join("\u{1e}")
        };
        let (a, b) = (mk(&mut r), mk(&mut r));
        let ab = multi::add(&a, &b).unwrap();
        let ba = multi::add(&b, &a).unwrap();
        assert_eq!(ab, ba);
        for (i, e) in ab.split('\u{1e}').enumerate() {
            let x: i64 = a.split('\u{1e}').nth(i).map_or(0, |v| v.parse().unwrap());
            let y: i64 = b.split('\u{1e}').nth(i).map_or(0, |v| v.parse().unwrap());
            assert_eq!(e, (x + y).to_string());
        }
        // broadcast then sum equals the arithmetic done by hand
        let m = multi::mapmul(&a, "3").unwrap();
        let want: i64 = a.split('\u{1e}').map(|v| v.parse::<i64>().unwrap() * 3).sum();
        assert_eq!(multi::sum(&m, 4).unwrap(), want.to_string());
    }
}

#[test]
fn s9_property_decimal_text_round_trip() {
    let mut r = Rng(606);
    for _ in 0..3000 {
        let int = r.below(1_000_000_000) as u64;
        let frac = r.below(1_000_000) as u64;
        let sc = r.below(7);
        let s = format!("{}{}.{:0width$}", if r.below(2) == 0 { "-" } else { "" }, int, frac % 10u64.pow(sc as u32).max(1), width = sc);
        let s = if sc == 0 { s.trim_end_matches('.').to_string() } else { s };
        let d = Decimal::parse(&s).unwrap();
        assert_eq!(Decimal::parse(&d.to_string()).unwrap(), d, "{s}");
        // canonical: no trailing zeros, no exponent
        let c = d.to_string();
        assert!(!c.contains('e') && !c.contains('E'));
        assert!(!c.contains('.') || !c.ends_with('0'), "{c}");
        assert_ne!(c, "-0");
    }
}

#[test]
fn s9_unicode_entry_points_are_real_since_e2b() {
    use text::unicode_pending as u;
    assert_eq!(u::nfc("x").unwrap(), "x");
    assert_eq!(u::nfd("x").unwrap(), "x");
    assert_eq!(u::normalize_id("x").unwrap(), "x");
    assert!(u::check_id_hygiene("x").is_ok());
    assert_eq!(u::case_fold("X").unwrap(), "x");
    assert!(!u::sortkey("x").unwrap().is_empty());
    assert_eq!(u::display_width("x").unwrap(), 1);
    assert_eq!(u::fmt("x", "5L").unwrap(), "x    ");
    assert_eq!(u::fold("x", 5, None).unwrap(), "x");
    assert_eq!(u::glen("x").unwrap(), 1);
    assert_eq!(u::gtrunc("x", 1).unwrap(), "x");
    assert!(text::tables::AVAILABLE);
}
