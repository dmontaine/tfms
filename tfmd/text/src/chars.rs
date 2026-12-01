// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Character positions on UTF-8 (design sections 1, 4 and 9).
//!
//! Every position and length counts characters (Unicode scalar values).  [`TStr`] makes
//! character indexing cheap: an all-ASCII string indexes bytes directly, any other string keeps
//! the last (character, byte) position so a forward scan `s[i,1]` costs O(1) per step.

use std::cell::Cell;

const UNKNOWN: usize = usize::MAX;

fn width(lead: u8) -> usize {
    if lead < 0x80 {
        1
    } else if lead < 0xE0 {
        2
    } else if lead < 0xF0 {
        3
    } else {
        4
    }
}

/// An owned string with a cached character position.
#[derive(Debug, Clone)]
pub struct TStr {
    s: String,
    ascii: bool,
    nchars: Cell<usize>,
    cache: Cell<(usize, usize)>,
}

impl TStr {
    pub fn new(s: impl Into<String>) -> TStr {
        let s: String = s.into();
        let ascii = s.is_ascii();
        let n = if ascii { s.len() } else { UNKNOWN };
        TStr { s, ascii, nchars: Cell::new(n), cache: Cell::new((0, 0)) }
    }
    pub fn as_str(&self) -> &str {
        &self.s
    }
    pub fn into_string(self) -> String {
        self.s
    }
    pub fn is_ascii(&self) -> bool {
        self.ascii
    }
    /// Length in characters.
    pub fn char_len(&self) -> usize {
        let n = self.nchars.get();
        if n != UNKNOWN {
            return n;
        }
        let n = self.s.as_bytes().iter().filter(|&&b| b & 0xC0 != 0x80).count();
        self.nchars.set(n);
        n
    }
    /// Byte offset of character index `ci` (0-based); the length of the string when past the end.
    pub fn byte_offset(&self, ci: usize) -> usize {
        let len = self.s.len();
        if self.ascii {
            return ci.min(len);
        }
        let n = self.nchars.get();
        if n != UNKNOWN && ci >= n {
            return len;
        }
        let bytes = self.s.as_bytes();
        let (mut c, mut b) = self.cache.get();
        if ci < c && ci < c - ci {
            c = 0;
            b = 0;
        }
        while c > ci {
            b -= 1;
            while bytes[b] & 0xC0 == 0x80 {
                b -= 1;
            }
            c -= 1;
        }
        while c < ci && b < len {
            b += width(bytes[b]);
            c += 1;
        }
        if b == len {
            self.nchars.set(c);
        }
        self.cache.set((c, b));
        b
    }
    /// `x[start, length]` with SD's rules: start below 1 is 1; a length of 0 or less gives the
    /// null string; a range past the end is cut; a start past the end gives the null string.
    pub fn sub(&self, start: i64, length: i64) -> &str {
        if length <= 0 {
            return "";
        }
        let st = if start < 1 { 0 } else { (start - 1) as usize };
        let b0 = self.byte_offset(st);
        if b0 >= self.s.len() {
            return "";
        }
        let b1 = self.byte_offset(st.saturating_add(length as usize));
        &self.s[b0..b1]
    }
    /// `x[n]`: the last n characters (n of 0 or less: null; past the length: everything).
    pub fn last(&self, n: i64) -> &str {
        if n <= 0 {
            return "";
        }
        let total = self.char_len();
        if n as usize >= total {
            return &self.s;
        }
        &self.s[self.byte_offset(total - n as usize)..]
    }
    /// The character at 1-based position `pos`.
    pub fn char_at(&self, pos: i64) -> Option<char> {
        self.sub(pos, 1).chars().next()
    }
}

/// Length in characters.
pub fn char_len(s: &str) -> usize {
    if s.is_ascii() {
        s.len()
    } else {
        s.as_bytes().iter().filter(|&&b| b & 0xC0 != 0x80).count()
    }
}

/// Byte offset of 0-based character index `ci`; the length when past the end.
pub fn byte_of_char(s: &str, ci: usize) -> usize {
    if s.is_ascii() {
        return ci.min(s.len());
    }
    s.char_indices().nth(ci).map(|(i, _)| i).unwrap_or(s.len())
}

/// Number of characters before byte offset `b` (which must be on a boundary).
pub fn chars_before(s: &str, b: usize) -> usize {
    char_len(&s[..b])
}

/// `x[start, length]` for one-off use (O(n)); loops use [`TStr`].
pub fn substr(s: &str, start: i64, length: i64) -> &str {
    if length <= 0 {
        return "";
    }
    let st = if start < 1 { 0 } else { (start - 1) as usize };
    let b0 = byte_of_char(s, st);
    if b0 >= s.len() {
        return "";
    }
    let rest = &s[b0..];
    let b1 = byte_of_char(rest, length as usize);
    &rest[..b1]
}

/// `x[n]`: the last n characters.
pub fn last_chars(s: &str, n: i64) -> &str {
    if n <= 0 {
        return "";
    }
    let total = char_len(s);
    if n as usize >= total {
        return s;
    }
    &s[byte_of_char(s, total - n as usize)..]
}

/// Substring assignment `x[start, length] = new` with SD's overlay (design section 4, W13 kept):
/// the length of `x` in characters never changes; the stretch is overwritten by `new` cut or
/// padded with spaces to exactly `length` characters (start below 1 is 1; a stretch running
/// past the end is cut at the end; a start past the end, a length of 0 or less, or an empty
/// target: no change).
pub fn overlay(s: &str, start: i64, length: i64, new: &str) -> String {
    let n = char_len(s);
    if n == 0 || length <= 0 {
        return s.to_string();
    }
    let st = if start < 1 { 0 } else { (start - 1) as usize };
    if st >= n {
        return s.to_string();
    }
    let l = (length as usize).min(n - st);
    let b0 = byte_of_char(s, st);
    let b1 = b0 + byte_of_char(&s[b0..], l);
    let mut out = String::with_capacity(s.len() + new.len());
    out.push_str(&s[..b0]);
    let mut count = 0;
    for c in new.chars().take(l) {
        out.push(c);
        count += 1;
    }
    for _ in count..l {
        out.push(' ');
    }
    out.push_str(&s[b1..]);
    out
}

/// `x[n] = new`: replaces the last n characters (n below 1 is 1, above the length is the length).
pub fn overlay_last(s: &str, n: i64, new: &str) -> String {
    let total = char_len(s);
    if total == 0 {
        return s.to_string();
    }
    let n = (n.max(1) as usize).min(total);
    overlay(s, (total - n + 1) as i64, n as i64, new)
}

/// `SPLICE(x, start, length, new)`: `x` with those characters replaced by `new`; the length
/// changes.  Start below 1 is 1 and past the end is the end; a negative length is 0 (a pure
/// insertion); a range running past the end is cut.
pub fn splice(s: &str, start: i64, length: i64, new: &str) -> String {
    let n = char_len(s);
    let st = if start < 1 { 0 } else { ((start - 1) as usize).min(n) };
    let l = if length < 0 { 0 } else { (length as usize).min(n - st) };
    let b0 = byte_of_char(s, st);
    let b1 = b0 + byte_of_char(&s[b0..], l);
    let mut out = String::with_capacity(s.len() + new.len());
    out.push_str(&s[..b0]);
    out.push_str(new);
    out.push_str(&s[b1..]);
    out
}
