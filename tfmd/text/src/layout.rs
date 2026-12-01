// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! FMT and FOLD by display columns (design section 8): padding, justification and breaking
//! count columns and never split a grapheme cluster.  The `C` option of FMT counts characters
//! (code points, one column each) instead, for fixed-width files.
//!
//! Format: `{width}{fill}{just}{options}`.  Fill is a quoted character (`'*'`) or one
//! character written before the justification letter (`5*R`).  Justification `L` `R` `C` `T`
//! `U` in either case (default `L`; `U` is `L`).  Options: `Z` (a numeric zero becomes the null
//! string before padding) and `C` (count characters).  A format that does not parse leaves the
//! value unchanged with status 2.  A value wider than the width is broken into width-sized
//! pieces joined by text marks, every piece padded left aligned; `T` breaks at spaces.

use crate::decimal::Decimal;
use crate::error::{Error, Result};
use crate::grapheme::graphemes;
use crate::width::{cluster_width, display_width};
use crate::{FM, TM, VM};

/// A formatted value and the STATUS() it leaves: 0 done, 2 unreadable format (value unchanged).
pub struct Formatted {
    pub text: String,
    pub status: u8,
}

/// A unit that is never split: a grapheme cluster (or a code point in character mode).
struct Unit<'a> {
    s: &'a str,
    w: usize,
}

fn units(s: &str, chars: bool) -> Vec<Unit<'_>> {
    if chars {
        s.char_indices().map(|(i, c)| Unit { s: &s[i..i + c.len_utf8()], w: 1 }).collect()
    } else {
        graphemes(s).map(|g| Unit { s: g, w: cluster_width(g) }).collect()
    }
}

/// Cut `us` into pieces of at most `w` columns (a unit wider than `w` stands alone).
fn hard_pieces(us: &[Unit<'_>], w: usize) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut cw = 0;
    for u in us {
        if cw > 0 && cw + u.w > w {
            out.push((std::mem::take(&mut cur), cw));
            cw = 0;
        }
        cur.push_str(u.s);
        cw += u.w;
    }
    if !cur.is_empty() {
        out.push((cur, cw));
    }
    out
}

/// Word wrap at spaces; a word longer than `w` is cut hard.
fn word_pieces(us: &[Unit<'_>], w: usize) -> Vec<(String, usize)> {
    let mut words: Vec<Vec<&Unit<'_>>> = Vec::new();
    let mut inword = false;
    for u in us {
        if u.s == " " {
            inword = false;
        } else {
            if !inword {
                words.push(Vec::new());
                inword = true;
            }
            words.last_mut().map(|v| v.push(u));
        }
    }
    let mut out: Vec<(String, usize)> = Vec::new();
    let mut cur = String::new();
    let mut cw = 0usize;
    for word in words {
        let ww: usize = word.iter().map(|u| u.w).sum();
        if cw > 0 && cw + 1 + ww <= w {
            cur.push(' ');
            cw += 1;
        } else if cw > 0 {
            out.push((std::mem::take(&mut cur), cw));
            cw = 0;
        }
        if ww <= w || cw > 0 {
            for u in &word {
                cur.push_str(u.s);
            }
            cw += ww;
        } else {
            let owned: Vec<Unit<'_>> = word.iter().map(|u| Unit { s: u.s, w: u.w }).collect();
            let mut parts = hard_pieces(&owned, w);
            if let Some((last, lw)) = parts.pop() {
                out.extend(parts);
                cur = last;
                cw = lw;
            }
        }
    }
    if !cur.is_empty() || out.is_empty() {
        out.push((cur, cw));
    }
    out
}

fn pad(text: &str, cols: usize, w: usize, fill: char, just: char) -> String {
    let gap = w.saturating_sub(cols);
    let (l, r) = match just {
        'R' => (gap, 0),
        'C' => (gap / 2, gap - gap / 2),
        _ => (0, gap),
    };
    let mut s = String::with_capacity(text.len() + gap);
    s.extend(std::iter::repeat(fill).take(l));
    s.push_str(text);
    s.extend(std::iter::repeat(fill).take(r));
    s
}

struct Spec {
    width: Option<usize>,
    fill: char,
    just: char,
    zero_null: bool,
    chars: bool,
}

fn parse_format(format: &str) -> Option<Spec> {
    let f: Vec<char> = format.chars().collect();
    let is_just = |c: char| matches!(c.to_ascii_uppercase(), 'L' | 'R' | 'C' | 'T' | 'U');
    let mut i = 0;
    let mut width: Option<usize> = None;
    while i < f.len() && f[i].is_ascii_digit() {
        let d = f[i] as usize - '0' as usize;
        let n = width.unwrap_or(0).checked_mul(10)?.checked_add(d)?;
        if n > crate::MAX_STRING_BYTES {
            return None;
        }
        width = Some(n);
        i += 1;
    }
    let mut fill = ' ';
    if i + 2 < f.len() && f[i] == '\'' && f[i + 2] == '\'' {
        fill = f[i + 1];
        i += 3;
    } else if i + 1 < f.len() && !is_just(f[i]) && is_just(f[i + 1]) {
        fill = f[i];
        i += 1;
    }
    let mut just = 'L';
    if i < f.len() && is_just(f[i]) {
        just = f[i].to_ascii_uppercase();
        if just == 'U' {
            just = 'L';
        }
        i += 1;
    }
    let mut zero_null = false;
    let mut chars = false;
    for &c in &f[i..] {
        match c.to_ascii_uppercase() {
            'Z' => zero_null = true,
            'C' => chars = true,
            _ => return None,
        }
    }
    if display_width(&fill.to_string()) != 1 {
        return None;
    }
    Some(Spec { width, fill, just, zero_null, chars })
}

/// FMT with its STATUS.
pub fn fmt_status(value: &str, format: &str) -> Formatted {
    let Some(sp) = parse_format(format) else {
        return Formatted { text: value.to_string(), status: 2 };
    };
    let value = if sp.zero_null && Decimal::parse(value).map(|d| d.is_zero()).unwrap_or(false) { "" } else { value };
    let Some(w) = sp.width else {
        return Formatted { text: value.to_string(), status: 0 };
    };
    if w == 0 {
        return Formatted { text: String::new(), status: 0 };
    }
    let us = units(value, sp.chars);
    let total: usize = us.iter().map(|u| u.w).sum();
    let text = if total <= w {
        pad(value, total, w, sp.fill, if sp.just == 'T' { 'L' } else { sp.just })
    } else {
        let pieces = if sp.just == 'T' { word_pieces(&us, w) } else { hard_pieces(&us, w) };
        let padded: Vec<String> = pieces.iter().map(|(p, c)| pad(p, *c, w, sp.fill, 'L')).collect();
        padded.join(&(TM as char).to_string())
    };
    Formatted { text, status: 0 }
}

/// FMT: the formatted text (the value unchanged when the format is unreadable).
pub fn fmt(value: &str, format: &str) -> String {
    fmt_status(value, format).text
}

/// FOLD: break `s` into pieces of at most `width` columns, at spaces where possible (the space
/// is dropped), hard-breaking long words, never inside a grapheme.  The pieces are joined by a
/// field mark (`delim` None), a value mark (`delim` empty) or the first character of `delim`.
pub fn fold(s: &str, width: usize, delim: Option<&str>) -> Result<String> {
    if width == 0 {
        return Err(Error::InvalidArgument("FOLD width must be at least 1".into()));
    }
    let sep: char = match delim {
        None => FM as char,
        Some(d) => d.chars().next().unwrap_or(VM as char),
    };
    let us = units(s, false);
    let mut out = String::with_capacity(s.len() + s.len() / width + 1);
    let mut i = 0;
    let mut first = true;
    while i < us.len() {
        // the longest run that fits
        let mut j = i;
        let mut cols = 0;
        while j < us.len() && (cols + us[j].w <= width || j == i) {
            cols += us[j].w;
            j += 1;
        }
        let mut cut = j;
        let mut next = j;
        if j < us.len() {
            if us[j].s == " " {
                next = j + 1;
            } else if let Some(k) = (i + 1..j).rev().find(|&k| us[k].s == " ") {
                cut = k;
                next = k + 1;
            }
        }
        if !first {
            out.push(sep);
        }
        first = false;
        for u in &us[i..cut] {
            out.push_str(u.s);
        }
        i = next;
    }
    Ok(out)
}
