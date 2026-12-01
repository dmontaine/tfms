// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Collation: the Unicode Collation Algorithm (UTS #10) with the root table (DUCET, Unicode
//! 17.0.0) behind ONE function, [`sortkey`] (design section 5).
//!
//! The key is a byte string whose plain byte order is the collation order.  Layout, with every
//! weight a 16-bit big-endian number and `0000` as the separator between levels:
//!
//! ```text
//! primaries 0000 secondaries 0000 tertiaries            (non-ignorable, the default)
//! primaries 0000 secondaries 0000 tertiaries 0000 quaternaries   (shifted)
//! ```
//!
//! Zero weights (ignorable at that level) are left out, so a level never contains `0000`, and a
//! shorter level sorts before a longer one that starts with it.  Levels run forwards (no French
//! secondary order); the tertiary weights put lower case before upper case of the same letter
//! (`a` < `A`), as the DUCET does.
//!
//! ## Variable weighting: non-ignorable (the default)
//!
//! Spaces, punctuation and symbols keep a primary weight lower than digits and letters, so every
//! character counts at the first level: `a b` sorts before `ab`, `O'Brien` before `OBrien`.  For
//! business data (names, part numbers, ids with dashes) this is the least surprising: two
//! different strings never compare equal because of punctuation, a range such as
//! `WITH NAME >= "M"` behaves like a plain alphabet, and the key of a prefix is a prefix of the
//! key.  It is also CLDR's root default.  [`Variable::Shifted`] (punctuation ignored at levels
//! one to three, compared last) is available for a catalog that asks for it.

use crate::normalize::{ccc, nfd_chars};
use crate::tables::collation::{
    CE_CONTRACTIONS, CE_POOL, CE_RUNS, CE_SINGLE, CORE_HAN_BLOCKS, IMPLICIT_RANGES, UNIFIED_IDEOGRAPH,
};
use crate::tables::in_ranges;

/// How variable collation elements (spaces, punctuation, symbols) are weighted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variable {
    /// Variable elements are ordinary primaries (the default).
    NonIgnorable,
    /// Variable elements are ignored at levels one to three and compared at level four.
    Shifted,
}

/// The weighting `sortkey` uses.
pub const DEFAULT_VARIABLE: Variable = Variable::NonIgnorable;

fn ce_primary(ce: u32) -> u32 {
    ce >> 16
}
fn ce_secondary(ce: u32) -> u32 {
    (ce >> 7) & 0x1FF
}
fn ce_tertiary(ce: u32) -> u32 {
    (ce >> 1) & 0x3F
}
fn ce_variable(ce: u32) -> bool {
    ce & 1 != 0
}
fn pack(p: u32, s: u32, t: u32) -> u32 {
    (p << 16) | (s << 7) | (t << 1)
}

fn push_pool(packed: u32, out: &mut Vec<u32>) {
    let (start, len) = ((packed >> 8) as usize, (packed & 0xFF) as usize);
    out.extend_from_slice(&CE_POOL[start..start + len]);
}

/// The elements of a single code point, if the table has it.
fn single(cp: u32, out: &mut Vec<u32>) -> bool {
    let i = CE_RUNS.partition_point(|r| r.1 < cp);
    if i < CE_RUNS.len() && CE_RUNS[i].0 <= cp {
        out.push(CE_RUNS[i].2 + ((cp - CE_RUNS[i].0) << 16));
        return true;
    }
    let i = CE_SINGLE.partition_point(|e| e.0 < cp);
    if i < CE_SINGLE.len() && CE_SINGLE[i].0 == cp {
        push_pool(CE_SINGLE[i].1, out);
        return true;
    }
    false
}

/// The elements of a contraction of two (`c` = 0) or three code points.
fn contraction(a: u32, b: u32, c: u32, out: &mut Vec<u32>) -> bool {
    let i = CE_CONTRACTIONS.partition_point(|e| (e.0, e.1, e.2) < (a, b, c));
    if i < CE_CONTRACTIONS.len() && (CE_CONTRACTIONS[i].0, CE_CONTRACTIONS[i].1, CE_CONTRACTIONS[i].2) == (a, b, c) {
        push_pool(CE_CONTRACTIONS[i].3, out);
        return true;
    }
    false
}

/// Implicit weights for a code point the table does not list (unassigned, CJK, Tangut ...).
fn implicit(cp: u32, out: &mut Vec<u32>) {
    let mut a = 0;
    let mut b = 0;
    for &(lo, hi, base, offset) in IMPLICIT_RANGES.iter() {
        if lo <= cp && cp <= hi {
            a = base;
            b = (cp - offset) | 0x8000;
            break;
        }
    }
    if a == 0 {
        let base = if in_ranges(&UNIFIED_IDEOGRAPH, cp) {
            if in_ranges(&CORE_HAN_BLOCKS, cp) {
                0xFB40
            } else {
                0xFB80
            }
        } else {
            0xFBC0
        };
        a = base + (cp >> 15);
        b = (cp & 0x7FFF) | 0x8000;
    }
    out.push(pack(a, 0x20, 0x02));
    out.push(pack(b, 0, 0));
}

/// The collation elements of a decomposed string: longest contraction first, then the
/// discontiguous contractions of a starter with later non-starters that are not blocked.
fn elements(chars: &mut Vec<char>) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::with_capacity(chars.len() + 4);
    let mut i = 0;
    while i < chars.len() {
        let k0 = chars[i] as u32;
        let mut k1 = 0u32;
        let mut klen = 1usize;
        let mut cur: Vec<u32> = Vec::new();
        let mut found = false;
        if i + 2 < chars.len() && contraction(k0, chars[i + 1] as u32, chars[i + 2] as u32, &mut cur) {
            k1 = chars[i + 1] as u32;
            klen = 3;
            found = true;
        }
        if !found && i + 1 < chars.len() && contraction(k0, chars[i + 1] as u32, 0, &mut cur) {
            k1 = chars[i + 1] as u32;
            klen = 2;
            found = true;
        }
        if !found && single(k0, &mut cur) {
            found = true;
        }
        if !found {
            implicit(k0, &mut cur);
        } else {
            // discontiguous contractions: a later non-starter, not blocked by one between
            let mut j = i + klen;
            let mut max_between = 0u8;
            while j < chars.len() && klen < 3 {
                let cc = ccc(chars[j]);
                if cc == 0 {
                    break;
                }
                if cc > max_between {
                    let cj = chars[j] as u32;
                    let mut e: Vec<u32> = Vec::new();
                    let hit = if klen == 1 {
                        contraction(k0, cj, 0, &mut e)
                    } else {
                        contraction(k0, k1, cj, &mut e)
                    };
                    if hit {
                        cur = e;
                        if klen == 1 {
                            k1 = cj;
                        }
                        klen += 1;
                        chars.remove(j);
                        continue;
                    }
                    max_between = cc;
                }
                j += 1;
            }
        }
        out.extend(cur);
        i += klen;
    }
    out
}

fn push_be(out: &mut Vec<u8>, w: u32) {
    out.push((w >> 8) as u8);
    out.push(w as u8);
}

/// SORTKEY with the default (non-ignorable) variable weighting.
pub fn sortkey(s: &str) -> Vec<u8> {
    sortkey_with(s, DEFAULT_VARIABLE)
}

/// SORTKEY with an explicit variable weighting.
pub fn sortkey_with(s: &str, variable: Variable) -> Vec<u8> {
    let mut chars = nfd_chars(s);
    let ces = elements(&mut chars);
    let mut l1 = Vec::with_capacity(ces.len() * 2);
    let mut l2 = Vec::with_capacity(ces.len() * 2);
    let mut l3 = Vec::with_capacity(ces.len() * 2);
    let mut l4: Vec<u8> = Vec::new();
    match variable {
        Variable::NonIgnorable => {
            for &ce in &ces {
                let (p, s, t) = (ce_primary(ce), ce_secondary(ce), ce_tertiary(ce));
                if p != 0 {
                    push_be(&mut l1, p);
                }
                if s != 0 {
                    push_be(&mut l2, s);
                }
                if t != 0 {
                    push_be(&mut l3, t);
                }
            }
        }
        Variable::Shifted => {
            let mut after_variable = false;
            for &ce in &ces {
                let (p, s, t) = (ce_primary(ce), ce_secondary(ce), ce_tertiary(ce));
                if ce_variable(ce) {
                    push_be(&mut l4, p);
                    after_variable = true;
                } else if p == 0 {
                    // an ignorable after a variable element is ignored altogether
                    if !after_variable {
                        if s != 0 {
                            push_be(&mut l2, s);
                        }
                        if t != 0 {
                            push_be(&mut l3, t);
                        }
                    }
                } else {
                    push_be(&mut l1, p);
                    push_be(&mut l2, s);
                    push_be(&mut l3, t);
                    push_be(&mut l4, 0xFFFF);
                    after_variable = false;
                }
            }
        }
    }
    let mut key = l1;
    key.extend_from_slice(&[0, 0]);
    key.extend(l2);
    key.extend_from_slice(&[0, 0]);
    key.extend(l3);
    if variable == Variable::Shifted {
        key.extend_from_slice(&[0, 0]);
        key.extend(l4);
    }
    key
}
