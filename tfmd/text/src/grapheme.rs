// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Extended grapheme clusters (UAX #29 rules GB1-GB999, with GB9c for Indic conjuncts) from the
//! pinned tables.  `GLEN` and `GTRUNC` count and cut by user-perceived characters; the base
//! unit of every other function stays the code point (design section 7).

use crate::tables::graphemes::GRAPHEME;

const CR: u8 = 1;
const LF: u8 = 2;
const CONTROL: u8 = 3;
const EXTEND: u8 = 4;
const ZWJ: u8 = 5;
const RI: u8 = 6;
const PREPEND: u8 = 7;
const SPACING_MARK: u8 = 8;
const L: u8 = 9;
const V: u8 = 10;
const T: u8 = 11;
const LV: u8 = 12;
const LVT: u8 = 13;

const EXT_PICT: u8 = 0x10;

/// The packed grapheme properties of a character (break class | Extended_Pictographic | InCB).
pub fn props(c: char) -> u8 {
    let cp = c as u32;
    if cp < 0x80 {
        return match cp {
            0x0D => CR,
            0x0A => LF,
            0..=0x1F | 0x7F => CONTROL,
            _ => 0,
        };
    }
    if (0xAC00..=0xD7A3).contains(&cp) {
        return if (cp - 0xAC00) % 28 == 0 { LV } else { LVT };
    }
    let i = GRAPHEME.partition_point(|r| r.1 < cp);
    if i < GRAPHEME.len() && GRAPHEME[i].0 <= cp {
        GRAPHEME[i].2
    } else {
        0
    }
}

/// The break class (low four bits) of a character, for other modules.
pub fn break_class(c: char) -> u8 {
    props(c) & 0x0F
}

fn incb(p: u8) -> u8 {
    (p >> 5) & 3
}

/// The byte offset where the cluster starting at `start` ends (`start` itself for an empty
/// remainder).  `start` must be a character boundary.
pub fn next_boundary(s: &str, start: usize) -> usize {
    let rest = &s[start..];
    let mut it = rest.char_indices();
    let Some((_, first)) = it.next() else { return start };
    let mut prev = props(first);
    let mut ri_run: u32 = if prev & 0x0F == RI { 1 } else { 0 };
    // 1: ExtPict Extend*   2: ExtPict Extend* ZWJ
    let mut pict: u8 = if prev & EXT_PICT != 0 { 1 } else { 0 };
    // 1: Consonant (Extend|Linker)*   2: ... with a Linker seen
    let mut conj: u8 = if incb(prev) == 2 { 1 } else { 0 };
    for (off, c) in it {
        let cur = props(c);
        let (pg, cg) = (prev & 0x0F, cur & 0x0F);
        let no_break = if pg == CR && cg == LF {
            true
        } else if matches!(pg, CR | LF | CONTROL) || matches!(cg, CR | LF | CONTROL) {
            false
        } else if pg == L && matches!(cg, L | V | LV | LVT) {
            true
        } else if matches!(pg, LV | V) && matches!(cg, V | T) {
            true
        } else if matches!(pg, LVT | T) && cg == T {
            true
        } else if matches!(cg, EXTEND | ZWJ) || cg == SPACING_MARK || pg == PREPEND {
            true
        } else if incb(cur) == 2 && conj == 2 {
            true
        } else if pict == 2 && cur & EXT_PICT != 0 {
            true
        } else {
            pg == RI && cg == RI && ri_run % 2 == 1
        };
        if !no_break {
            return start + off;
        }
        pict = if cur & EXT_PICT != 0 {
            1
        } else if pict == 1 && cg == EXTEND {
            1
        } else if pict == 1 && cg == ZWJ {
            2
        } else {
            0
        };
        conj = match incb(cur) {
            2 => 1,
            1 if conj > 0 => 2,
            3 if conj > 0 => conj,
            _ => 0,
        };
        ri_run = if cg == RI { ri_run + 1 } else { 0 };
        prev = cur;
    }
    s.len()
}

/// An iterator over the grapheme clusters of a string.
pub struct Graphemes<'a> {
    s: &'a str,
    pos: usize,
}

impl<'a> Iterator for Graphemes<'a> {
    type Item = &'a str;
    fn next(&mut self) -> Option<&'a str> {
        if self.pos >= self.s.len() {
            return None;
        }
        let end = next_boundary(self.s, self.pos);
        let g = &self.s[self.pos..end];
        self.pos = end;
        Some(g)
    }
}

/// The grapheme clusters of `s`.
pub fn graphemes(s: &str) -> Graphemes<'_> {
    Graphemes { s, pos: 0 }
}

/// GLEN: the number of grapheme clusters.
pub fn glen(s: &str) -> usize {
    if s.is_ascii() && !s.contains('\r') {
        return s.len();
    }
    graphemes(s).count()
}

/// GTRUNC: the first `n` grapheme clusters.
pub fn gtrunc(s: &str, n: usize) -> &str {
    let mut pos = 0;
    for _ in 0..n {
        if pos >= s.len() {
            break;
        }
        pos = next_boundary(s, pos);
    }
    &s[..pos]
}
