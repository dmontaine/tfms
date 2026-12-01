// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Dynamic arrays exactly as SD defines them (design section 3): read, replace, insert, delete,
//! `<-1>`, DCOUNT, COUNT, REMOVE, GETREM / SETREM, FIND and FINDSTR.
//!
//! A subscript of 0 means "the whole of the level above" exactly as in SD; the functions take
//! all three subscripts, with 0 for the ones a program leaves out.  Marks 0x1C (item) and 0x1A
//! (text) are data here.  All marks are single ASCII bytes, so every cut is on a character
//! boundary and character counts never matter inside this module.

use crate::chars::{byte_of_char, char_len, chars_before};
use crate::error::{Error, Result};
use crate::{FM, IM, MAX_STRING_BYTES, SM, TM, VM};

/// Range of the n-th (1-based) piece of `b[lo..hi]` split at `mark`; None past the end.
fn nth_piece(b: &[u8], lo: usize, hi: usize, mark: u8, n: usize) -> Option<(usize, usize)> {
    let mut start = lo;
    let mut k = 1;
    for (i, &c) in b[lo..hi].iter().enumerate() {
        if c == mark {
            if k == n {
                return Some((start, lo + i));
            }
            k += 1;
            start = lo + i + 1;
        }
    }
    if k == n {
        Some((start, hi))
    } else {
        None
    }
}

fn count_pieces(b: &[u8], lo: usize, hi: usize, mark: u8) -> usize {
    1 + b[lo..hi].iter().filter(|&&c| c == mark).count()
}

/// `x<f,v,s>`: read (design/describe 1).  Pass 0 for a subscript that is left out.
pub fn extract(s: &str, f: i64, v: i64, sv: i64) -> &str {
    let b = s.as_bytes();
    if f <= 0 {
        return "";
    }
    let Some((fs, fe)) = nth_piece(b, 0, b.len(), FM, f as usize) else { return "" };
    if v == 0 {
        return &s[fs..fe];
    }
    if v < 0 {
        return "";
    }
    let Some((vs, ve)) = nth_piece(b, fs, fe, VM, v as usize) else { return "" };
    if sv == 0 {
        return &s[vs..ve];
    }
    if sv < 0 {
        return "";
    }
    match nth_piece(b, vs, ve, SM, sv as usize) {
        Some((a, z)) => &s[a..z],
        None => "",
    }
}

/// Reach the container piece `idx` (negative: append), adding marks as needed.  Returns its range.
fn descend(s: &mut String, lo: usize, mut hi: usize, mark: u8, idx: i64) -> Result<(usize, usize)> {
    if idx < 0 {
        if hi > lo {
            s.insert(hi, mark as char);
            hi += 1;
        }
        return Ok((hi, hi));
    }
    let idx = idx.max(1) as usize;
    let n = count_pieces(s.as_bytes(), lo, hi, mark);
    if idx > n {
        let pad = idx - n;
        if s.len().saturating_add(pad) > MAX_STRING_BYTES {
            return Err(Error::TooLarge);
        }
        let marks = (mark as char).to_string().repeat(pad);
        s.insert_str(hi, &marks);
        hi += pad;
    }
    Ok(nth_piece(s.as_bytes(), lo, hi, mark, idx).unwrap_or((hi, hi)))
}

/// Level (1 field, 2 value, 3 subvalue) and range of the target of a replace or insert, adding
/// the marks that reaching it needs.  Any negative subscript means append (-1).
fn position(s: &mut String, f: i64, v: i64, sv: i64) -> Result<(u8, usize, usize)> {
    let level = if v == 0 {
        1
    } else if sv == 0 {
        2
    } else {
        3
    };
    let fi = if f < 0 { -1 } else { f.max(1) };
    let len = s.len();
    let (fs, fe) = descend(s, 0, len, FM, fi)?;
    if level == 1 {
        return Ok((1, fs, fe));
    }
    let vi = if v < 0 { -1 } else { v };
    let (vs, ve) = descend(s, fs, fe, VM, vi)?;
    if level == 2 {
        return Ok((2, vs, ve));
    }
    let si = if sv < 0 { -1 } else { sv };
    let (a, z) = descend(s, vs, ve, SM, si)?;
    Ok((3, a, z))
}

fn too_big(len: usize, add: usize) -> Result<()> {
    if len.saturating_add(add) > MAX_STRING_BYTES {
        Err(Error::TooLarge)
    } else {
        Ok(())
    }
}

/// `x<f,v,s> = new` (describe 2.1).  -1 appends; 0 for field 1 / the whole level above.
pub fn replace(s: &str, f: i64, v: i64, sv: i64, new: &str) -> Result<String> {
    too_big(s.len(), new.len())?;
    let mut out = s.to_string();
    let (_, a, z) = position(&mut out, f, v, sv)?;
    out.replace_range(a..z, new);
    Ok(out)
}

/// `x<-1> = new`.
pub fn append(s: &str, new: &str) -> Result<String> {
    replace(s, -1, 0, 0, new)
}

fn is_higher(byte: u8, level: u8) -> bool {
    match level {
        3 => byte == VM || byte == FM,
        2 => byte == FM,
        _ => false,
    }
}

/// `ins new before x<f,v,s>` (describe 2.2): the element goes in front, followed by a mark of
/// its level, unless the insertion point is the end of the string or a mark of a higher level
/// (the displaced element is an empty last element, which the insertion replaces).
pub fn insert(s: &str, f: i64, v: i64, sv: i64, new: &str) -> Result<String> {
    too_big(s.len(), new.len() + 1)?;
    let mut out = s.to_string();
    let (level, at, _) = position(&mut out, f, v, sv)?;
    let need = at < out.len() && !is_higher(out.as_bytes()[at], level);
    let mark = match level {
        1 => FM,
        2 => VM,
        _ => SM,
    };
    out.insert_str(at, new);
    if need {
        out.insert(at + new.len(), mark as char);
    }
    Ok(out)
}

/// Remove piece `idx` of `s[lo..hi]` with one adjoining mark: the one after it, or for the last
/// of several the one before it.  A container with one piece loses only the piece.
fn remove_piece(s: &mut String, lo: usize, hi: usize, mark: u8, idx: usize) {
    let n = count_pieces(s.as_bytes(), lo, hi, mark);
    let Some((a, z)) = nth_piece(s.as_bytes(), lo, hi, mark, idx) else { return };
    if n == 1 {
        s.replace_range(a..z, "");
    } else if idx < n {
        s.replace_range(a..z + 1, "");
    } else {
        s.replace_range(a - 1..z, "");
    }
}

/// `del x<f,v,s>` (describe 2.3).  A negative subscript or a missing element changes nothing.
pub fn delete(s: &str, f: i64, v: i64, sv: i64) -> String {
    let mut out = s.to_string();
    if f < 0 || v < 0 || (v > 0 && sv < 0) {
        return out;
    }
    let f = f.max(1) as usize;
    let Some((fs, fe)) = nth_piece(out.as_bytes(), 0, out.len(), FM, f) else { return out };
    if v == 0 {
        let len = out.len();
        remove_piece(&mut out, 0, len, FM, f);
        return out;
    }
    let Some((vs, ve)) = nth_piece(out.as_bytes(), fs, fe, VM, v as usize) else { return out };
    if sv == 0 {
        remove_piece(&mut out, fs, fe, VM, v as usize);
        return out;
    }
    remove_piece(&mut out, vs, ve, SM, sv as usize);
    out
}

/// COUNT: non-overlapping occurrences.  An empty substring gives the length in characters.
pub fn count(s: &str, sub: &str) -> usize {
    if sub.is_empty() {
        return char_len(s);
    }
    s.matches(sub).count()
}

/// DCOUNT: the pieces of `s` split at `delim`; an empty string is 0; an empty delimiter gives
/// the length in characters (no +1), as in SD.
pub fn dcount(s: &str, delim: &str) -> usize {
    if s.is_empty() {
        return 0;
    }
    if delim.is_empty() {
        return char_len(s);
    }
    s.matches(delim).count() + 1
}

/// The terminator codes of REMOVE.
pub const CODE_END: u8 = 0;
pub const CODE_IM: u8 = 1;
pub const CODE_FM: u8 = 2;
pub const CODE_VM: u8 = 3;
pub const CODE_SM: u8 = 4;
pub const CODE_TM: u8 = 5;

fn code_of(b: u8) -> u8 {
    match b {
        IM => CODE_IM,
        FM => CODE_FM,
        VM => CODE_VM,
        SM => CODE_SM,
        TM => CODE_TM,
        _ => CODE_END,
    }
}

/// A REMOVE walk over a string.  The string is never changed; only the pointer moves.
pub struct Remover<'a> {
    s: &'a str,
    pos: usize,
}

impl<'a> Remover<'a> {
    pub fn new(s: &'a str) -> Remover<'a> {
        Remover { s, pos: 0 }
    }
    fn take(&mut self, ends: &[u8]) -> (&'a str, u8) {
        let b = self.s.as_bytes();
        let start = self.pos.min(b.len());
        let mut i = start;
        while i < b.len() && !ends.contains(&b[i]) {
            i += 1;
        }
        let text = &self.s[start..i];
        if i < b.len() {
            self.pos = i + 1;
            (text, code_of(b[i]))
        } else {
            self.pos = b.len();
            (text, CODE_END)
        }
    }
    /// REMOVE: up to the next mark of any of the five kinds.
    pub fn remove(&mut self) -> (&'a str, u8) {
        self.take(&[IM, FM, VM, SM, TM])
    }
    /// RMVD: only field, value and subvalue marks end an element.
    pub fn rmvd(&mut self) -> (&'a str, u8) {
        self.take(&[FM, VM, SM])
    }
    /// REVREMOVE: the element ending at the pointer; the pointer moves back over the mark before it.
    pub fn revremove(&mut self) -> (&'a str, u8) {
        let b = self.s.as_bytes();
        let end = self.pos.min(b.len());
        let mut i = end;
        while i > 0 && !crate::is_mark(b[i - 1]) {
            i -= 1;
        }
        let text = &self.s[i..end];
        if i > 0 {
            self.pos = i - 1;
            (text, code_of(b[i - 1]))
        } else {
            self.pos = 0;
            (text, CODE_END)
        }
    }
    /// GETREM: the pointer as a character offset.
    pub fn getrem(&self) -> usize {
        chars_before(self.s, self.pos.min(self.s.len()))
    }
    /// SETREM: set the pointer to a character offset.
    pub fn setrem(&mut self, chars: usize) {
        self.pos = byte_of_char(self.s, chars);
    }
}

fn find_impl(s: &str, needle: &str, occ: i64, whole: bool) -> Option<(usize, usize, usize)> {
    let occ = occ.max(1) as usize;
    let b = s.as_bytes();
    let (mut f, mut v, mut sv) = (1, 1, 1);
    let mut start = 0;
    let mut seen = 0;
    for i in 0..=b.len() {
        let end = i == b.len();
        if end || b[i] == FM || b[i] == VM || b[i] == SM {
            let el = &s[start..i];
            let hit = if whole { el == needle } else { el.contains(needle) };
            if hit {
                seen += 1;
                if seen == occ {
                    return Some((f, v, sv));
                }
            }
            if !end {
                match b[i] {
                    FM => {
                        f += 1;
                        v = 1;
                        sv = 1;
                    }
                    VM => {
                        v += 1;
                        sv = 1;
                    }
                    _ => sv += 1,
                }
            }
            start = i + 1;
        }
    }
    None
}

/// FIND: the position (field, value, subvalue) of the occ-th element equal to `needle`.
pub fn find(s: &str, needle: &str, occ: i64) -> Option<(usize, usize, usize)> {
    find_impl(s, needle, occ, true)
}

/// FINDSTR: the occ-th element containing `needle`.
pub fn findstr(s: &str, needle: &str, occ: i64) -> Option<(usize, usize, usize)> {
    find_impl(s, needle, occ, false)
}
