// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Display width in terminal columns (design section 8).
//!
//! * East Asian Wide and Fullwidth characters: 2.  Ambiguous and everything else: 1.
//! * General category Mn, Me, Cf, Cc and Default_Ignorable_Code_Point: 0 (zero wins over wide).
//!   The five marks (0x1A and 0x1C-0x1F) are the exception: they print as one column, as FMT
//!   always counted them.
//! * A grapheme cluster takes the width of its widest character, so a Hangul syllable written
//!   as jamo, a base with a spacing mark, or a prepended sign is one cell.  An emoji
//!   presentation sequence is 2: a cluster that starts with an Emoji_Presentation character
//!   (flags, ZWJ sequences included), or with an Emoji character followed by U+FE0F.  U+FE0E
//!   (text presentation) makes an Emoji base 1.

use crate::grapheme::graphemes;
use crate::tables::in_ranges;
use crate::tables::width::{EMOJI, EMOJI_PRESENTATION, WIDE, ZERO};

/// The width of one character on its own: 0, 1 or 2.
pub fn char_width(c: char) -> usize {
    let cp = c as u32;
    if cp < 0x7F {
        return if cp >= 0x20 || crate::is_mark(cp as u8) { 1 } else { 0 };
    }
    if in_ranges(&ZERO, cp) {
        0
    } else if in_ranges(&WIDE, cp) {
        2
    } else {
        1
    }
}

/// The width of one grapheme cluster.
pub fn cluster_width(cluster: &str) -> usize {
    let mut it = cluster.chars();
    let Some(first) = it.next() else { return 0 };
    let mut w = char_width(first);
    let mut fe0f = false;
    let mut fe0e = false;
    let mut rest = false;
    for c in it {
        rest = true;
        w = w.max(char_width(c));
        match c {
            '\u{FE0F}' => fe0f = true,
            '\u{FE0E}' => fe0e = true,
            _ => {}
        }
    }
    if !rest && !fe0f && !fe0e && (first as u32) < 0x300 {
        return w;
    }
    let f = first as u32;
    if in_ranges(&EMOJI, f) {
        if fe0f {
            return 2;
        }
        if fe0e {
            return 1;
        }
    }
    if in_ranges(&EMOJI_PRESENTATION, f) {
        return 2;
    }
    w
}

/// The display columns of `s`.
pub fn display_width(s: &str) -> usize {
    if s.is_ascii() {
        return s.bytes().filter(|&b| b >= 0x20 && b < 0x7F || crate::is_mark(b)).count();
    }
    graphemes(s).map(cluster_width).sum()
}
