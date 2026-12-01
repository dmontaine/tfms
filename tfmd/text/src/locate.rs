// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! LOCATE with one grammar (design section 3).
//!
//! The level searched is chosen by [`At`].  The order string holds strict codes: `A` or `D`
//! (the list is ascending / descending), `L` (code-point order, the default), `R` (numeric by
//! value, decimals included) or `U` (collation order: the SORTKEY order), `C` / `N` (case sensitive / not).
//! Unknown letters, both A and D, a repeated code, or L / R / U without A or D are errors.
//! There is no length limit.

use crate::collate::sortkey;
use crate::compare::fold_full;
use crate::decimal::Decimal;
use crate::error::{Error, Result};
use crate::{FM, SM, VM};
use std::cmp::Ordering;

/// Where a LOCATE searches; the numbers are the 1-based start positions.
#[derive(Debug, Clone, Copy)]
pub enum At {
    /// `x<f>`: fields, starting at field `start`.
    Fields { start: i64 },
    /// `x<f,v>`: values of field `field`, starting at value `start`.
    Values { field: i64, start: i64 },
    /// `x<f,v,s>`: subvalues of value (`field`,`value`), starting at `start`.
    Subvalues { field: i64, value: i64, start: i64 },
}

/// The outcome: where it was found, or where it belongs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Located {
    pub found: bool,
    pub pos: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Right,
    Collation,
}

struct Order {
    /// Some(true) ascending, Some(false) descending, None unordered.
    asc: Option<bool>,
    align: Align,
    nocase: bool,
}

fn parse_order(order: &str) -> Result<Order> {
    let mut asc = None;
    let mut align = None;
    let mut case = None;
    for ch in order.chars() {
        let u = ch.to_ascii_uppercase();
        let bad = |why: &str| Err(Error::BadOrder(format!("{order:?}: {why}")));
        match u {
            'A' | 'D' => {
                if asc.is_some() {
                    return bad("A and D given more than once");
                }
                asc = Some(u == 'A');
            }
            'L' | 'R' | 'U' => {
                if align.is_some() {
                    return bad("more than one of L R U");
                }
                align = Some(match u {
                    'L' => Align::Left,
                    'R' => Align::Right,
                    _ => Align::Collation,
                });
            }
            'C' | 'N' => {
                if case.is_some() {
                    return bad("C and N given more than once");
                }
                case = Some(u == 'N');
            }
            _ => return bad("unknown letter"),
        }
    }
    if asc.is_none() && align.is_some() {
        return Err(Error::BadOrder(format!("{order:?}: L, R and U need A or D")));
    }
    let align = align.unwrap_or(Align::Left);
    Ok(Order { asc, align, nocase: case.unwrap_or(false) })
}

fn piece(b: &[u8], lo: usize, hi: usize, mark: u8, n: usize) -> Option<(usize, usize)> {
    let mut start = lo;
    let mut k = 1;
    for i in lo..hi {
        if b[i] == mark {
            if k == n {
                return Some((start, i));
            }
            k += 1;
            start = i + 1;
        }
    }
    if k == n {
        Some((start, hi))
    } else {
        None
    }
}

fn cmp_elem(order: &Order, item: &str, elem: &str, item_num: &Option<Decimal>) -> Result<Ordering> {
    match order.align {
        Align::Right => {
            // numbers by value; non-numbers after every number (either direction), and among
            // themselves as strings, left aligned
            match (Decimal::parse(elem).ok(), item_num.as_ref()) {
                (Some(e), Some(i)) => Ok(e.cmp(i)),
                (Some(_), None) => Ok(Ordering::Less),
                (None, Some(_)) => Ok(Ordering::Greater),
                (None, None) => Ok(elem.cmp(item)),
            }
        }
        Align::Collation => {
            // the SORTKEY order (design section 5); N folds case first
            if order.nocase {
                Ok(sortkey(&fold_full(elem)).cmp(&sortkey(&fold_full(item))))
            } else {
                Ok(sortkey(elem).cmp(&sortkey(item)))
            }
        }
        Align::Left => {
            if order.nocase {
                Ok(fold_full(elem).cmp(&fold_full(item)))
            } else {
                Ok(elem.cmp(item))
            }
        }
    }
}

/// LOCATE `item` in `s` at the level `at` with the order string `order` ("" for unordered).
pub fn locate(item: &str, s: &str, at: At, order: &str) -> Result<Located> {
    let ord = parse_order(order)?;
    let item_num = if ord.align == Align::Right { Decimal::parse(item).ok() } else { None };
    let b = s.as_bytes();
    // The container, the mark that separates its elements, and the start position.
    let (container, mark, start) = match at {
        At::Fields { start } => (Some((0, b.len())), FM, start),
        At::Values { field, start } => {
            let f = field.max(1) as usize;
            (piece(b, 0, b.len(), FM, f), VM, start)
        }
        At::Subvalues { field, value, start } => {
            let f = field.max(1) as usize;
            let c = piece(b, 0, b.len(), FM, f)
                .and_then(|(fs, fe)| piece(b, fs, fe, VM, value.max(1) as usize));
            (c, SM, start)
        }
    };
    let start = start.max(1) as usize;
    let Some((lo, hi)) = container else {
        return Ok(Located { found: false, pos: start });
    };
    if lo == hi {
        // An empty container: only a null search string is found, at 1.
        if item.is_empty() && start <= 1 {
            return Ok(Located { found: true, pos: 1 });
        }
        return Ok(Located { found: false, pos: start });
    }
    let elems: Vec<&str> = s[lo..hi].split(mark as char).collect();
    let n = elems.len();
    if start > n {
        return Ok(Located { found: false, pos: start });
    }
    let item_folded = if ord.nocase { Some(fold_full(item)) } else { None };
    for (i, e) in elems.iter().enumerate().skip(start - 1) {
        match ord.asc {
            None => {
                let eq = match &item_folded {
                    Some(f) => fold_full(e) == *f,
                    None => *e == item,
                };
                if eq {
                    return Ok(Located { found: true, pos: i + 1 });
                }
            }
            Some(asc) => {
                let c = cmp_elem(&ord, item, e, &item_num)?;
                if c == Ordering::Equal {
                    return Ok(Located { found: true, pos: i + 1 });
                }
                if (asc && c == Ordering::Greater) || (!asc && c == Ordering::Less) {
                    return Ok(Located { found: false, pos: i + 1 });
                }
            }
        }
    }
    Ok(Located { found: false, pos: n + 1 })
}

/// The function form: the position if found, else 0.
pub fn locate_fn(item: &str, s: &str, at: At, order: &str) -> Result<usize> {
    let r = locate(item, s, at, order)?;
    Ok(if r.found { r.pos } else { 0 })
}
