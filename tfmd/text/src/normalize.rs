// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Unicode normalisation forms NFD and NFC (UAX #15) from the pinned tables: full canonical
//! decomposition (Hangul by arithmetic), canonical ordering by combining class, and
//! composition with the exclusions already left out of the table.

use crate::tables::normalization::{CCC, COMPOSE, DECOMP_INDEX, DECOMP_POOL};

const S_BASE: u32 = 0xAC00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11A7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const N_COUNT: u32 = V_COUNT * T_COUNT;
const S_COUNT: u32 = L_COUNT * N_COUNT;

/// The canonical combining class of a character (0 for a starter).
pub fn ccc(c: char) -> u8 {
    let cp = c as u32;
    if cp < 0x300 {
        return 0;
    }
    let i = CCC.partition_point(|r| r.1 < cp);
    if i < CCC.len() && CCC[i].0 <= cp {
        CCC[i].2
    } else {
        0
    }
}

/// Append the full canonical decomposition of `c`.
fn decompose_char(c: char, out: &mut Vec<char>) {
    let cp = c as u32;
    if cp < 0xC0 {
        out.push(c);
        return;
    }
    if (S_BASE..S_BASE + S_COUNT).contains(&cp) {
        let s = cp - S_BASE;
        out.push(char::from_u32(L_BASE + s / N_COUNT).unwrap_or(c));
        out.push(char::from_u32(V_BASE + (s % N_COUNT) / T_COUNT).unwrap_or(c));
        let t = s % T_COUNT;
        if t != 0 {
            out.push(char::from_u32(T_BASE + t).unwrap_or(c));
        }
        return;
    }
    let i = DECOMP_INDEX.partition_point(|e| e.0 < c);
    if i < DECOMP_INDEX.len() && DECOMP_INDEX[i].0 == c {
        let (_, off, len) = DECOMP_INDEX[i];
        out.extend_from_slice(&DECOMP_POOL[off as usize..off as usize + len as usize]);
    } else {
        out.push(c);
    }
}

/// The characters of `s` in NFD (decomposed, canonically ordered).
pub fn nfd_chars(s: &str) -> Vec<char> {
    let mut out = Vec::with_capacity(s.len());
    for c in s.chars() {
        decompose_char(c, &mut out);
    }
    // canonical ordering: a stable sort of every run of non-starters by combining class
    let mut i = 0;
    while i < out.len() {
        if ccc(out[i]) == 0 {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < out.len() && ccc(out[j]) != 0 {
            j += 1;
        }
        if j - i > 1 {
            out[i..j].sort_by_key(|&c| ccc(c));
        }
        i = j;
    }
    out
}

/// NFD.
pub fn nfd(s: &str) -> String {
    if s.is_ascii() {
        return s.to_string();
    }
    nfd_chars(s).into_iter().collect()
}

/// The primary composite of `a` followed by `b`, if there is one.
fn compose_pair(a: char, b: char) -> Option<char> {
    let (x, y) = (a as u32, b as u32);
    if (L_BASE..L_BASE + L_COUNT).contains(&x) && (V_BASE..V_BASE + V_COUNT).contains(&y) {
        return char::from_u32(S_BASE + ((x - L_BASE) * V_COUNT + (y - V_BASE)) * T_COUNT);
    }
    if (S_BASE..S_BASE + S_COUNT).contains(&x)
        && (x - S_BASE) % T_COUNT == 0
        && (T_BASE + 1..T_BASE + T_COUNT).contains(&y)
    {
        return char::from_u32(x + (y - T_BASE));
    }
    let i = COMPOSE.partition_point(|e| (e.0, e.1) < (a, b));
    if i < COMPOSE.len() && COMPOSE[i].0 == a && COMPOSE[i].1 == b {
        Some(COMPOSE[i].2)
    } else {
        None
    }
}

/// NFC.
pub fn nfc(s: &str) -> String {
    // every character below U+0300 is its own composition: nothing before U+0300 composes
    if s.chars().all(|c| (c as u32) < 0x300) {
        return s.to_string();
    }
    let d = nfd_chars(s);
    let mut out: Vec<char> = Vec::with_capacity(d.len());
    let mut starter: Option<usize> = None;
    let mut last_cc: u8 = 0;
    for ch in d {
        let cc = ccc(ch);
        if let Some(si) = starter {
            let between = out.len() > si + 1;
            if !between || last_cc < cc {
                if let Some(p) = compose_pair(out[si], ch) {
                    out[si] = p;
                    continue;
                }
            }
        }
        if cc == 0 {
            starter = Some(out.len());
            last_cc = 0;
        } else {
            last_cc = cc;
        }
        out.push(ch);
    }
    out.into_iter().collect()
}
