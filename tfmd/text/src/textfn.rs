// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Text functions (design section 7): LEN, INDEX, CHANGE, CONVERT, TRIM, SPACE, STR, SWAP, CHAR,
//! SEQ, BYTELEN, UPCASE / DOWNCASE / SWAPCASE, ALPHA.  Everything counts characters.

use crate::chars::{byte_of_char, char_len};
use crate::error::{Error, Result};
use crate::MAX_STRING_BYTES;
use std::collections::HashMap;

/// LEN: characters.
pub fn len(s: &str) -> usize {
    char_len(s)
}

/// BYTELEN: bytes.
pub fn bytelen(s: &str) -> usize {
    s.len()
}

/// INDEX(string, sub, occ): the character position where the occ-th non-overlapping occurrence
/// starts, else 0.  occ of 0 or less gives 0; an empty substring returns occ itself (as SD).
pub fn index(s: &str, sub: &str, occ: i64) -> usize {
    if occ <= 0 {
        return 0;
    }
    if sub.is_empty() {
        return occ as usize;
    }
    match s.match_indices(sub).nth(occ as usize - 1) {
        Some((b, _)) => char_len(&s[..b]) + 1,
        None => 0,
    }
}

/// CHANGE(s, old, new, count, start): replace non-overlapping occurrences left to right.
/// `count` is how many (0 or negative: all), `start` which occurrence to begin at (below 1: 1).
/// An empty `old` returns `s` unchanged.
pub fn change_n(s: &str, old: &str, new: &str, count: i64, start: i64) -> String {
    if old.is_empty() {
        return s.to_string();
    }
    let start = start.max(1) as usize;
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    for (k, (b, _)) in s.match_indices(old).enumerate() {
        let k = k + 1;
        if k < start {
            continue;
        }
        if count > 0 && k >= start.saturating_add(count as usize) {
            break;
        }
        out.push_str(&s[last..b]);
        out.push_str(new);
        last = b + old.len();
    }
    out.push_str(&s[last..]);
    out
}

/// CHANGE(s, old, new): every occurrence.
pub fn change(s: &str, old: &str, new: &str) -> String {
    change_n(s, old, new, 0, 1)
}

/// SWAP: the same as CHANGE of every occurrence.
pub fn swap(s: &str, old: &str, new: &str) -> String {
    change(s, old, new)
}

/// CONVERT(from, to, s): character for character; a `from` character with no counterpart in
/// `to` is deleted; when a character appears twice in `from` the first mapping wins.
pub fn convert(from: &str, to: &str, s: &str) -> String {
    let to: Vec<char> = to.chars().collect();
    let mut map: HashMap<char, Option<char>> = HashMap::new();
    for (i, c) in from.chars().enumerate() {
        map.entry(c).or_insert_with(|| to.get(i).copied());
    }
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match map.get(&c) {
            None => out.push(c),
            Some(Some(r)) => out.push(*r),
            Some(None) => {}
        }
    }
    out
}

/// SPACE(n).
pub fn space(n: i64) -> Result<String> {
    if n <= 0 {
        return Ok(String::new());
    }
    if n as u64 > MAX_STRING_BYTES as u64 {
        return Err(Error::TooLarge);
    }
    Ok(" ".repeat(n as usize))
}

/// STR(s, n): `s` repeated n times; n of 0 or less, or an empty `s`, gives the null string.
pub fn str_repeat(s: &str, n: i64) -> Result<String> {
    if n <= 0 || s.is_empty() {
        return Ok(String::new());
    }
    if (n as u64).saturating_mul(s.len() as u64) > MAX_STRING_BYTES as u64 {
        return Err(Error::TooLarge);
    }
    Ok(s.repeat(n as usize))
}

/// CHAR(n): the character with code point n.
pub fn char_of(n: i64) -> Result<String> {
    u32::try_from(n)
        .ok()
        .and_then(char::from_u32)
        .map(|c| c.to_string())
        .ok_or_else(|| Error::InvalidArgument(format!("CHAR({n}) is not a character")))
}

/// SEQ(c): the code point of the first character; 0 for the null string.
pub fn seq(s: &str) -> u32 {
    s.chars().next().map(|c| c as u32).unwrap_or(0)
}

/// UPCASE: full Unicode case mapping from the standard library (length may change: ß to SS).
pub fn upcase(s: &str) -> String {
    s.to_uppercase()
}

/// DOWNCASE.
pub fn downcase(s: &str) -> String {
    s.to_lowercase()
}

/// SWAPCASE: lower case letters to upper case and upper case to lower.
pub fn swapcase(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_lowercase() {
            out.extend(c.to_uppercase());
        } else if c.is_uppercase() {
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// ALPHA: every character is a Unicode letter and the string is not empty.
pub fn alpha(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_alphabetic())
}

fn squeeze(s: &str, is_pad: impl Fn(char) -> bool, replacement: char, lead: bool, trail: bool, inner: bool) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut start = 0;
    let mut end = chars.len();
    if lead {
        while start < end && is_pad(chars[start]) {
            start += 1;
        }
    }
    if trail {
        while end > start && is_pad(chars[end - 1]) {
            end -= 1;
        }
    }
    let mut out = String::new();
    let mut prev_pad = false;
    for &c in &chars[start..end] {
        if is_pad(c) {
            if inner && prev_pad {
                continue;
            }
            out.push(replacement);
            prev_pad = true;
        } else {
            out.push(c);
            prev_pad = false;
        }
    }
    out
}

/// TRIM: leading and trailing spaces removed, inner runs of spaces made one.
pub fn trim(s: &str) -> String {
    squeeze(s, |c| c == ' ', ' ', true, true, true)
}
/// TRIMB: trailing spaces removed.
pub fn trimb(s: &str) -> String {
    squeeze(s, |c| c == ' ', ' ', false, true, false)
}
/// TRIMF: leading spaces removed.
pub fn trimf(s: &str) -> String {
    squeeze(s, |c| c == ' ', ' ', true, false, false)
}
/// TRIMW: runs of white space (space, tab, LF, CR, FF, VT) become one space; the ends go.
pub fn trimw(s: &str) -> String {
    squeeze(s, |c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c' | '\x0b'), ' ', true, true, true)
}

/// TRIM(s, char, mode).  The mode letter may be either case.  `A` all removed, `B` both ends,
/// `C` runs compressed, `L` leading, `T` trailing, `R` or none: ends removed and runs
/// compressed; `D`, `E`, `F` act as TRIM, TRIMB, TRIMF on spaces and ignore `ch`.  An empty
/// `ch` with any other mode, or an unknown mode, is an error.
pub fn trim_mode(s: &str, ch: &str, mode: Option<char>) -> Result<String> {
    let m = mode.map(|c| c.to_ascii_uppercase());
    match m {
        Some('D') => return Ok(trim(s)),
        Some('E') => return Ok(trimb(s)),
        Some('F') => return Ok(trimf(s)),
        Some('A') | Some('B') | Some('C') | Some('L') | Some('T') | Some('R') | None => {}
        Some(_) => return Err(Error::IllegalMode(mode.unwrap_or(' '))),
    }
    let c = ch.chars().next().ok_or(Error::NullArgument("TRIM"))?;
    let is = move |x: char| x == c;
    Ok(match m {
        Some('A') => s.chars().filter(|&x| x != c).collect(),
        Some('B') => squeeze(s, is, c, true, true, false),
        Some('C') => squeeze(s, is, c, false, false, true),
        Some('L') => squeeze(s, is, c, true, false, false),
        Some('T') => squeeze(s, is, c, false, true, false),
        _ => squeeze(s, is, c, true, true, true),
    })
}

/// SOUNDEX: the American Soundex code of the ASCII letters of `s` (other characters are
/// skipped): the first letter and three digits; `0000` when there is no letter.
pub fn soundex(s: &str) -> String {
    let code = |c: char| match c.to_ascii_uppercase() {
        'B' | 'F' | 'P' | 'V' => '1',
        'C' | 'G' | 'J' | 'K' | 'Q' | 'S' | 'X' | 'Z' => '2',
        'D' | 'T' => '3',
        'L' => '4',
        'M' | 'N' => '5',
        'R' => '6',
        _ => '0',
    };
    let mut letters = s.chars().filter(|c| c.is_ascii_alphabetic());
    let Some(first) = letters.next() else { return "0000".to_string() };
    let mut out = String::new();
    out.push(first.to_ascii_uppercase());
    let mut prev = code(first);
    for c in letters {
        let cd = code(c);
        if cd == '0' {
            // a vowel separates equal codes; H and W do not
            if !matches!(c.to_ascii_uppercase(), 'H' | 'W') {
                prev = '0';
            }
        } else {
            if cd != prev && out.len() < 4 {
                out.push(cd);
            }
            prev = cd;
        }
    }
    while out.len() < 4 {
        out.push('0');
    }
    out
}

/// The characters of `s` from 1-based `start` for `len`, a convenience for callers holding
/// only a `&str`.
pub fn mid(s: &str, start: usize, len: usize) -> &str {
    let b0 = byte_of_char(s, start.saturating_sub(1));
    let rest = &s[b0..];
    &rest[..byte_of_char(rest, len)]
}
