// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Natural numeric order (names table `natural-sort-names.md`, rows 1-5 and 7): the runs of decimal
//! digits inside text compare by their VALUE, so `file2` comes before `file10`.
//!
//! * [`natural_compare`] is the order; [`natural_key`] is a byte string whose plain byte order is
//!   exactly that order (up to texts the collation itself does not tell apart, which share a key as
//!   they share a [`crate::collate::sortkey`]).
//! * A **digit run** is a maximal run of Unicode decimal digits (general category Nd) of ONE digit
//!   block ([`DIGIT_ZEROS`]: every Nd block is ten consecutive code points starting at the zero).
//!   Everything else is a **text run**.  A digit run's value is compared by the count of its
//!   significant digits, then digit by digit, so a run of any length compares exactly.
//! * A text run compares by the collation's first two levels (letters, then accents); the third
//!   level (case, variants) is left to the tie-break, so `a2, A2, a10` is in that order.
//! * A digit run against a text run: the digit run sits where the digit zero sits in the
//!   collation (after spaces, punctuation and symbols, before letters).  A text run equal to that
//!   place comes first.
//! * Ties (equal runs, so equal but for leading zeros and case): fewer leading zeros first, run by
//!   run; then the collation of the whole text; then (the comparison only) the code points of the
//!   NFC form.  With `ci` the texts are case-folded first and everything is on the folded forms.
//!
//! ## The key
//!
//! ```text
//! ( 01 ESC(levels 1-2 of the run) 00 00 )                      a text run
//! ( 01 ESC(levels 1-2 of "0")     00 00  [2+n] count(n bytes) digit values )   a digit run
//! 00                                                            the end of the runs
//! ( [n] leading zeros (n bytes) )*  ESC(sortkey of the whole text) 00 00       the tie-break
//! ```
//!
//! `ESC` writes a `00` byte as `00 01`; `00 00` ends the run's collation key, so a key that is a
//! prefix of another sorts first.  The count of significant digits and of leading zeros are
//! written as a length byte and the number in big-endian, which keeps their order.

use crate::collate::sortkey;
use crate::compare::fold_full;
use crate::normalize::nfc;
use std::cmp::Ordering;
use std::sync::OnceLock;

/// The code point of the digit zero of every Unicode 17.0.0 decimal-digit (Nd) block, ascending.
/// Each block is ten consecutive code points.  Source: `UnicodeData.txt` of Unicode 17.0.0 (the
/// lines with general category Nd and decimal digit value 0); 77 blocks, 770 characters.
pub const DIGIT_ZEROS: [u32; 77] = [
    0x0030, 0x0660, 0x06F0, 0x07C0, 0x0966, 0x09E6, 0x0A66, 0x0AE6, 0x0B66, 0x0BE6, 0x0C66, 0x0CE6, 0x0D66, 0x0DE6, 0x0E50, 0x0ED0, 0x0F20, 0x1040, 0x1090, 0x17E0,
    0x1810, 0x1946, 0x19D0, 0x1A80, 0x1A90, 0x1B50, 0x1BB0, 0x1C40, 0x1C50, 0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0, 0xFF10, 0x104A0, 0x10D30, 0x10D40,
    0x11066, 0x110F0, 0x11136, 0x111D0, 0x112F0, 0x11450, 0x114D0, 0x11650, 0x116C0, 0x116D0, 0x116DA, 0x11730, 0x118E0, 0x11950, 0x11BF0, 0x11C50, 0x11D50, 0x11DA0,
    0x11DE0, 0x11F50, 0x16130, 0x16A60, 0x16AC0, 0x16B50, 0x16D70, 0x1CCF0, 0x1D7CE, 0x1D7D8, 0x1D7E2, 0x1D7EC, 0x1D7F6, 0x1E140, 0x1E2F0, 0x1E4F0, 0x1E5F1, 0x1E950,
    0x1FBF0,
];

/// The block (index into [`DIGIT_ZEROS`]) and value 0-9 of a decimal digit; None for any other character.
pub fn digit_of(c: char) -> Option<(usize, u8)> {
    let cp = c as u32;
    if cp < 0x80 {
        return if c.is_ascii_digit() { Some((0, (cp - 0x30) as u8)) } else { None };
    }
    let i = DIGIT_ZEROS.partition_point(|&z| z <= cp);
    if i == 0 {
        return None;
    }
    let off = cp - DIGIT_ZEROS[i - 1];
    if off < 10 {
        Some((i - 1, off as u8))
    } else {
        None
    }
}

enum Run<'a> {
    Text(&'a str),
    /// Leading zeros, then the significant digits' values (each 0-9).
    Digits(usize, Vec<u8>),
}

fn runs(s: &str) -> Vec<Run<'_>> {
    let mut out = Vec::new();
    let mut text_start = 0usize;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let Some((block, v)) = digit_of(c) else { continue };
        if i > text_start {
            out.push(Run::Text(&s[text_start..i]));
        }
        let mut vals = vec![v];
        let mut end = i + c.len_utf8();
        while let Some(&(j, d)) = it.peek() {
            match digit_of(d) {
                Some((b2, v2)) if b2 == block => {
                    vals.push(v2);
                    end = j + d.len_utf8();
                    it.next();
                }
                _ => break,
            }
        }
        let zeros = vals.iter().take_while(|&&x| x == 0).count();
        vals.drain(..zeros);
        out.push(Run::Digits(zeros, vals));
        text_start = end;
    }
    if text_start < s.len() {
        out.push(Run::Text(&s[text_start..]));
    }
    out
}

/// The collation key up to (not including) the third level.
fn levels12(sk: &[u8]) -> &[u8] {
    let mut zeros = 0;
    let mut i = 0;
    while i + 1 < sk.len() {
        if sk[i] == 0 && sk[i + 1] == 0 {
            zeros += 1;
            if zeros == 2 {
                return &sk[..i];
            }
        }
        i += 2;
    }
    sk
}

fn text_key(t: &str) -> Vec<u8> {
    let sk = sortkey(t);
    levels12(&sk).to_vec()
}

/// Where a digit run sits among text runs: the digit zero's first two levels.
fn zero_key() -> &'static [u8] {
    static K: OnceLock<Vec<u8>> = OnceLock::new();
    K.get_or_init(|| text_key("0"))
}

fn cmp_digits(az: &[u8], bz: &[u8]) -> Ordering {
    az.len().cmp(&bz.len()).then_with(|| az.cmp(bz))
}

fn cmp_run(x: &Run, y: &Run) -> Ordering {
    match (x, y) {
        (Run::Text(a), Run::Text(b)) => {
            if a == b {
                Ordering::Equal
            } else {
                text_key(a).cmp(&text_key(b))
            }
        }
        (Run::Digits(_, a), Run::Digits(_, b)) => cmp_digits(a, b),
        (Run::Text(t), Run::Digits(..)) => text_key(t).as_slice().cmp(zero_key()).then(Ordering::Less),
        (Run::Digits(..), Run::Text(t)) => zero_key().cmp(text_key(t).as_slice()).then(Ordering::Greater),
    }
}

fn compare_folded(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let (ra, rb) = (runs(a), runs(b));
    for (x, y) in ra.iter().zip(rb.iter()) {
        let o = cmp_run(x, y);
        if o != Ordering::Equal {
            return o;
        }
    }
    let o = ra.len().cmp(&rb.len());
    if o != Ordering::Equal {
        return o;
    }
    for (x, y) in ra.iter().zip(rb.iter()) {
        if let (Run::Digits(za, _), Run::Digits(zb, _)) = (x, y) {
            let o = za.cmp(zb);
            if o != Ordering::Equal {
                return o;
            }
        }
    }
    sortkey(a).cmp(&sortkey(b)).then_with(|| nfc(a).chars().cmp(nfc(b).chars()))
}

/// Natural order of two texts (module header).  `ci` folds case first, as the field's own order does.
pub fn natural_compare(a: &str, b: &str, ci: bool) -> Ordering {
    if ci {
        compare_folded(&fold_full(a), &fold_full(b))
    } else {
        compare_folded(a, b)
    }
}

fn push_escaped(out: &mut Vec<u8>, bytes: &[u8]) {
    for &b in bytes {
        out.push(b);
        if b == 0 {
            out.push(1);
        }
    }
    out.extend_from_slice(&[0, 0]);
}

fn push_number(out: &mut Vec<u8>, n: usize, first_extra: u8) {
    let be = (n as u64).to_be_bytes();
    let skip = be.iter().take_while(|&&x| x == 0).count();
    out.push(first_extra + (8 - skip) as u8);
    out.extend_from_slice(&be[skip..]);
}

fn key_folded(s: &str) -> Vec<u8> {
    let rs = runs(s);
    let mut out = Vec::with_capacity(s.len() * 4 + 16);
    for r in &rs {
        out.push(1);
        match r {
            Run::Text(t) => push_escaped(&mut out, &text_key(t)),
            Run::Digits(_, d) => {
                push_escaped(&mut out, zero_key());
                push_number(&mut out, d.len(), 2);
                out.extend_from_slice(d);
            }
        }
    }
    out.push(0);
    for r in &rs {
        if let Run::Digits(z, _) = r {
            push_number(&mut out, *z, 0);
        }
    }
    push_escaped(&mut out, &sortkey(s));
    out
}

/// The index key of natural order: its byte order is [`natural_compare`]'s order (module header).
pub fn natural_key(s: &str, ci: bool) -> Vec<u8> {
    if ci {
        key_folded(&fold_full(s))
    } else {
        key_folded(s)
    }
}
