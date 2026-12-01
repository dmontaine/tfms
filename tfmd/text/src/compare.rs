// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Comparison (design sections 5 and 6): code-point order, the numeric rule, truth, COMPARE.
//!
//! Relational operators compare code points (the same as UTF-8 byte order); two strings that
//! both follow the numeric rule compare as numbers.  The marks 0x1A-0x1F sort before printable
//! text.  Case-insensitive operations use [`fold_full`], Unicode full case folding from
//! `CaseFolding.txt` (statuses C and F; E2b): ß folds to ss, final sigma to sigma.

use crate::chars::char_len;
use crate::decimal::Decimal;
use std::cmp::Ordering;

/// Case folding for case-insensitive comparison: Unicode full case folding (C + F).
pub fn fold_full(s: &str) -> String {
    crate::casefold::fold(s)
}

/// Equality ignoring case (`~=`).
pub fn eq_nocase(a: &str, b: &str) -> bool {
    fold_full(a) == fold_full(b)
}

/// Truth: false for the empty string and for a number equal to zero, true otherwise.
pub fn is_true(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    match Decimal::parse(s) {
        Ok(d) => !d.is_zero(),
        Err(_) => true,
    }
}

/// The relational comparison of two values held as strings.
pub fn cmp_values(a: &str, b: &str) -> Ordering {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Less,
        (false, true) => return Ordering::Greater,
        _ => {}
    }
    if let (Ok(x), Ok(y)) = (Decimal::parse(a), Decimal::parse(b)) {
        return x.cmp(&y);
    }
    a.cmp(b)
}

/// COMPARE(a, b, just): -1, 0, 1 by code points.  `just` starts with `R` for right alignment
/// (the shorter string is padded with leading spaces); a second character `I` or `i` ignores
/// case.  Anything else is left aligned, case sensitive; a lower-case `r` is NOT right (as SD).
pub fn compare(a: &str, b: &str, just: &str) -> i32 {
    let mut it = just.chars();
    let right = it.next() == Some('R');
    let nocase = matches!(it.next(), Some('I') | Some('i'));
    let (mut x, mut y) = (a.to_string(), b.to_string());
    if nocase {
        x = fold_full(&x);
        y = fold_full(&y);
    }
    if right {
        let (lx, ly) = (char_len(&x), char_len(&y));
        if lx < ly {
            x = " ".repeat(ly - lx) + &x;
        } else if ly < lx {
            y = " ".repeat(lx - ly) + &y;
        }
    }
    match x.cmp(&y) {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}
