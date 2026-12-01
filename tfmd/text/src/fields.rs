// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Delimited substrings (design section 4): FIELD, COL1 / COL2, FIELDSTORE, GROUPSTORE.
//! The delimiter is a whole string (SD cut a multi-byte delimiter to its first byte).

use crate::chars::{char_len, chars_before};
use crate::error::{Error, Result};

/// The count argument of FIELD: a number of pieces, or `*` for "to the end".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Count {
    N(i64),
    ToEnd,
}

/// What FIELD returns, with the COL1 / COL2 values it leaves behind (character positions of the
/// delimiter before and after the piece: 0 before the first piece, length + 1 after the last).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldResult {
    pub text: String,
    pub col1: usize,
    pub col2: usize,
}

/// `FIELD(string, delim, occ {, count})`.
pub fn field(s: &str, delim: &str, occ: i64, count: Count) -> FieldResult {
    if delim.is_empty() {
        return FieldResult { text: s.to_string(), col1: 0, col2: char_len(s) + 1 };
    }
    let occ = occ.max(1) as usize;
    let count = match count {
        Count::N(c) => Some(c.max(1) as usize),
        Count::ToEnd => None,
    };
    let cuts: Vec<usize> = s.match_indices(delim).map(|(i, _)| i).collect();
    let npieces = cuts.len() + 1;
    if occ > npieces {
        return FieldResult { text: String::new(), col1: 0, col2: 0 };
    }
    let last = match count {
        Some(c) => (occ - 1).saturating_add(c - 1).min(npieces - 1),
        None => npieces - 1,
    };
    let start = if occ == 1 { 0 } else { cuts[occ - 2] + delim.len() };
    let end = if last == npieces - 1 { s.len() } else { cuts[last] };
    let col1 = if occ == 1 { 0 } else { chars_before(s, cuts[occ - 2]) + 1 };
    let col2 = if last == npieces - 1 { char_len(s) + 1 } else { chars_before(s, cuts[last]) + 1 };
    FieldResult { text: s[start..end].to_string(), col1, col2 }
}

/// `FIELDSTORE(string, delim, start, n, new)`.  n > 0 replaces n pieces by the pieces of `new`
/// (padded with empty pieces or cut to n); n = 0 inserts `new`; n < 0 deletes |n| pieces and
/// inserts the whole of `new`.  Missing pieces before `start` are padded with delimiters.
pub fn fieldstore(s: &str, delim: &str, start: i64, n: i64, new: &str) -> Result<String> {
    if delim.is_empty() {
        return Ok(s.to_string());
    }
    let mut p: Vec<String> = s.split(delim).map(String::from).collect();
    let start = start.max(1) as usize;
    // padding adds one delimiter per missing piece: refuse what would exceed the largest string
    if start.saturating_mul(delim.len()) > crate::MAX_STRING_BYTES {
        return Err(Error::TooLarge);
    }
    while p.len() < start - 1 {
        p.push(String::new());
    }
    let idx = start - 1;
    let np: Vec<String> = new.split(delim).map(String::from).collect();
    if n > 0 {
        let n = n as usize;
        let mut rep: Vec<String> = np.into_iter().take(n).collect();
        while rep.len() < n {
            rep.push(String::new());
        }
        let end = idx.saturating_add(n).min(p.len());
        p.splice(idx..end, rep);
    } else if n == 0 {
        p.splice(idx..idx, np);
    } else {
        let m = n.unsigned_abs() as usize;
        let end = idx.saturating_add(m).min(p.len());
        p.splice(idx..end, np);
    }
    Ok(p.join(delim))
}

/// `GROUPSTORE new IN s USING i, n {, delim}` as a function: the same as FIELDSTORE with the
/// statement's argument order.
pub fn groupstore(new: &str, s: &str, start: i64, n: i64, delim: &str) -> Result<String> {
    fieldstore(s, delim, start, n, new)
}
