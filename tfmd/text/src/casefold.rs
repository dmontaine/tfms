// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Unicode full case folding (`CaseFolding.txt`, statuses C and F), used by every
//! case-insensitive operation (design section 5): the `N` code of LOCATE, `~=`, COMPARE `I`.
//! The Turkic mappings (status T) are not used: one folding for everyone.

use crate::tables::casefold::{FOLD_C, FOLD_F};

/// Append the full case folding of `c` to `out`.
pub fn fold_char_into(c: char, out: &mut String) {
    if c.is_ascii() {
        out.push(c.to_ascii_lowercase());
        return;
    }
    let i = FOLD_F.partition_point(|e| e.0 < c);
    if i < FOLD_F.len() && FOLD_F[i].0 == c {
        out.push_str(FOLD_F[i].1);
        return;
    }
    let cp = c as u32;
    let i = FOLD_C.partition_point(|r| r.1 < cp);
    if i < FOLD_C.len() {
        let (lo, _hi, step, delta) = FOLD_C[i];
        if lo <= cp && (cp - lo) % step == 0 {
            if let Some(f) = char::from_u32((cp as i64 + delta as i64) as u32) {
                out.push(f);
                return;
            }
        }
    }
    out.push(c);
}

/// The full case folding of `s`.
pub fn fold(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        fold_char_into(c, &mut out);
    }
    out
}
