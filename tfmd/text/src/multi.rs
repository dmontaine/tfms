// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Whole-array operations (design section 3): the pairing rules shared by the `*S` functions
//! and array arithmetic, REUSE, SUM, RAISE, LOWER, CROP and the MAPMUL family.
//!
//! **Pairing.**  Each operand is split into elements at any of the five marks.  The marks rank
//! text < subvalue < value < field < item, and the end of the string outranks them all.  Each
//! step combines one element of every operand (or the operand's default, or with REUSE its last
//! element, when it is held), writes the result followed by the LOWEST of the operands'
//! terminating marks, and advances exactly the operands that ended at that lowest mark.  The
//! others are held at their own mark until the lowest reaches it.  This reproduces
//! `(1]2]3) * 2 = 2]0]0` and `(1]2^3) + (10^20) = 11]2^23`.

use crate::chars::char_len;
use crate::compare::{cmp_values, is_true};
use crate::decimal::{Decimal, DEFAULT_PRECISION};
use crate::error::{Error, Result};
use crate::fields;
use crate::textfn;
use crate::{FM, IM, SM, TM, VM};
use std::cmp::Ordering;

const END: u8 = 9;

fn rank(b: u8) -> u8 {
    match b {
        TM => 1,
        SM => 2,
        VM => 3,
        FM => 4,
        IM => 5,
        _ => 0,
    }
}

fn rank_byte(r: u8) -> u8 {
    match r {
        1 => TM,
        2 => SM,
        3 => VM,
        4 => FM,
        _ => IM,
    }
}

/// An operand of a whole-array operation, optionally wrapped in REUSE.
#[derive(Clone, Copy, Debug)]
pub struct Arr<'a> {
    pub s: &'a str,
    pub reuse: bool,
}

impl<'a> From<&'a str> for Arr<'a> {
    fn from(s: &'a str) -> Arr<'a> {
        Arr { s, reuse: false }
    }
}
impl<'a> From<&'a String> for Arr<'a> {
    fn from(s: &'a String) -> Arr<'a> {
        Arr { s, reuse: false }
    }
}

/// `REUSE(x)`: the operand repeats its last element instead of contributing the default.
pub fn reuse(s: &str) -> Arr<'_> {
    Arr { s, reuse: true }
}

fn split_ranked(s: &str) -> Vec<(&str, u8)> {
    let mut v = Vec::new();
    let mut start = 0;
    for (i, &b) in s.as_bytes().iter().enumerate() {
        let r = rank(b);
        if r != 0 {
            v.push((&s[start..i], r));
            start = i + 1;
        }
    }
    v.push((&s[start..], END));
    v
}

/// The pairing engine for any number of operands.
pub fn pair_n<F>(ops: &[Arr<'_>], defaults: &[&str], mut f: F) -> Result<String>
where
    F: FnMut(&[&str]) -> Result<String>,
{
    let n = ops.len();
    let parts: Vec<Vec<(&str, u8)>> = ops.iter().map(|a| split_ranked(a.s)).collect();
    let mut idx = vec![0usize; n];
    let mut held = vec![false; n];
    let mut args: Vec<&str> = vec![""; n];
    let mut out = String::new();
    loop {
        for k in 0..n {
            args[k] = if held[k] {
                if ops[k].reuse {
                    parts[k][idx[k]].0
                } else {
                    defaults[k]
                }
            } else {
                parts[k][idx[k]].0
            };
        }
        out.push_str(&f(&args)?);
        let min = (0..n).map(|k| parts[k][idx[k]].1).min().unwrap_or(END);
        if min == END {
            break;
        }
        out.push(rank_byte(min) as char);
        for k in 0..n {
            if parts[k][idx[k]].1 == min {
                idx[k] += 1;
                held[k] = false;
            } else {
                held[k] = true;
            }
        }
    }
    Ok(out)
}

fn map1<'a>(a: impl Into<Arr<'a>>, mut f: impl FnMut(&str) -> Result<String>) -> Result<String> {
    pair_n(&[a.into()], &[""], |x| f(x[0]))
}

fn map2<'a>(
    a: impl Into<Arr<'a>>,
    b: impl Into<Arr<'a>>,
    mut f: impl FnMut(&str, &str) -> Result<String>,
) -> Result<String> {
    pair_n(&[a.into(), b.into()], &["", ""], |x| f(x[0], x[1]))
}

/// A parameter operand (a count, a start, a delimiter): a scalar applies to every element, so
/// it repeats instead of falling back to the default; an array still pairs element by element.
fn param<'a>(p: impl Into<Arr<'a>>) -> Arr<'a> {
    Arr { reuse: true, ..p.into() }
}

fn num(s: &str) -> Result<Decimal> {
    Decimal::parse(s)
}

fn int(s: &str) -> Result<i64> {
    num(s)?.to_i64().ok_or(Error::Overflow)
}

/// The binary operators of array arithmetic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
}

/// `a op b` over arrays with SD's pairing (missing elements are 0, or 1 as a divisor).
/// An element that is not a number is an error.  Results print with `precision` decimals
/// when inexact.
pub fn arith<'a>(op: Op, a: impl Into<Arr<'a>>, b: impl Into<Arr<'a>>, precision: u8) -> Result<String> {
    let defaults: [&str; 2] = if op == Op::Div { ["0", "1"] } else { ["0", "0"] };
    pair_n(&[a.into(), b.into()], &defaults, |x| {
        let (p, q) = (num(x[0])?, num(x[1])?);
        let r = match op {
            Op::Add => p.add(&q)?,
            Op::Sub => p.sub(&q)?,
            Op::Mul => p.mul(&q)?,
            Op::Div => p.div(&q)?,
        };
        Ok(r.to_string_precision(precision))
    })
}

pub fn add<'a>(a: impl Into<Arr<'a>>, b: impl Into<Arr<'a>>) -> Result<String> {
    arith(Op::Add, a, b, DEFAULT_PRECISION)
}
pub fn sub<'a>(a: impl Into<Arr<'a>>, b: impl Into<Arr<'a>>) -> Result<String> {
    arith(Op::Sub, a, b, DEFAULT_PRECISION)
}
pub fn mul<'a>(a: impl Into<Arr<'a>>, b: impl Into<Arr<'a>>) -> Result<String> {
    arith(Op::Mul, a, b, DEFAULT_PRECISION)
}
pub fn div<'a>(a: impl Into<Arr<'a>>, b: impl Into<Arr<'a>>) -> Result<String> {
    arith(Op::Div, a, b, DEFAULT_PRECISION)
}

/// `MODS`: remainder per element; a zero divisor returns the dividend (as `MOD(3, 0)` is 3).
pub fn mods<'a>(a: impl Into<Arr<'a>>, b: impl Into<Arr<'a>>) -> Result<String> {
    map2(a, b, |x, y| {
        let (p, q) = (num(x)?, num(y)?);
        let r = if q.is_zero() { p } else { p.rem(&q)? };
        Ok(r.to_string_precision(DEFAULT_PRECISION))
    })
}

/// Unary minus over an array.
pub fn negs<'a>(a: impl Into<Arr<'a>>) -> Result<String> {
    map1(a, |x| Ok(num(x)?.neg().to_string_precision(DEFAULT_PRECISION)))
}

/// `ABSS`.
pub fn abss<'a>(a: impl Into<Arr<'a>>) -> Result<String> {
    map1(a, |x| Ok(num(x)?.abs().to_string_precision(DEFAULT_PRECISION)))
}

pub fn cats<'a>(a: impl Into<Arr<'a>>, b: impl Into<Arr<'a>>) -> Result<String> {
    map2(a, b, |x, y| Ok(format!("{x}{y}")))
}

fn rel<'a>(a: impl Into<Arr<'a>>, b: impl Into<Arr<'a>>, ok: fn(Ordering) -> bool) -> Result<String> {
    map2(a, b, |x, y| Ok(if ok(cmp_values(x, y)) { "1" } else { "0" }.to_string()))
}
pub fn eqs<'a>(a: impl Into<Arr<'a>>, b: impl Into<Arr<'a>>) -> Result<String> {
    rel(a, b, |o| o == Ordering::Equal)
}
pub fn nes<'a>(a: impl Into<Arr<'a>>, b: impl Into<Arr<'a>>) -> Result<String> {
    rel(a, b, |o| o != Ordering::Equal)
}
pub fn lts<'a>(a: impl Into<Arr<'a>>, b: impl Into<Arr<'a>>) -> Result<String> {
    rel(a, b, |o| o == Ordering::Less)
}
pub fn les<'a>(a: impl Into<Arr<'a>>, b: impl Into<Arr<'a>>) -> Result<String> {
    rel(a, b, |o| o != Ordering::Greater)
}
pub fn gts<'a>(a: impl Into<Arr<'a>>, b: impl Into<Arr<'a>>) -> Result<String> {
    rel(a, b, |o| o == Ordering::Greater)
}
pub fn ges<'a>(a: impl Into<Arr<'a>>, b: impl Into<Arr<'a>>) -> Result<String> {
    rel(a, b, |o| o != Ordering::Less)
}

fn bit(b: bool) -> String {
    if b { "1" } else { "0" }.to_string()
}
pub fn ands<'a>(a: impl Into<Arr<'a>>, b: impl Into<Arr<'a>>) -> Result<String> {
    map2(a, b, |x, y| Ok(bit(is_true(x) && is_true(y))))
}
pub fn ors<'a>(a: impl Into<Arr<'a>>, b: impl Into<Arr<'a>>) -> Result<String> {
    map2(a, b, |x, y| Ok(bit(is_true(x) || is_true(y))))
}
pub fn nots<'a>(a: impl Into<Arr<'a>>) -> Result<String> {
    map1(a, |x| Ok(bit(!is_true(x))))
}
/// `IFS(cond, then, else)`.
pub fn ifs<'a>(c: impl Into<Arr<'a>>, t: impl Into<Arr<'a>>, e: impl Into<Arr<'a>>) -> Result<String> {
    pair_n(&[c.into(), t.into(), e.into()], &["", "", ""], |x| {
        Ok(if is_true(x[0]) { x[1] } else { x[2] }.to_string())
    })
}

pub fn lens<'a>(a: impl Into<Arr<'a>>) -> Result<String> {
    map1(a, |x| Ok(char_len(x).to_string()))
}
pub fn counts<'a>(a: impl Into<Arr<'a>>, sub: impl Into<Arr<'a>>) -> Result<String> {
    map2(a, param(sub), |x, y| Ok(crate::darray::count(x, y).to_string()))
}
pub fn trims<'a>(a: impl Into<Arr<'a>>) -> Result<String> {
    map1(a, |x| Ok(textfn::trim(x)))
}
pub fn indexs<'a>(a: impl Into<Arr<'a>>, sub: impl Into<Arr<'a>>, occ: impl Into<Arr<'a>>) -> Result<String> {
    pair_n(&[a.into(), param(sub), param(occ)], &["", "", "1"], |x| {
        Ok(textfn::index(x[0], x[1], int(x[2])?).to_string())
    })
}
pub fn fieldss<'a>(a: impl Into<Arr<'a>>, delim: impl Into<Arr<'a>>, occ: impl Into<Arr<'a>>) -> Result<String> {
    pair_n(&[a.into(), param(delim), param(occ)], &["", "", "1"], |x| {
        Ok(fields::field(x[0], x[1], int(x[2])?, fields::Count::N(1)).text)
    })
}
pub fn spaces<'a>(a: impl Into<Arr<'a>>) -> Result<String> {
    map1(a, |x| textfn::space(int(x)?))
}
pub fn strs<'a>(a: impl Into<Arr<'a>>, n: impl Into<Arr<'a>>) -> Result<String> {
    map2(a, param(n), |x, y| textfn::str_repeat(x, int(y)?))
}
pub fn substrings<'a>(a: impl Into<Arr<'a>>, start: impl Into<Arr<'a>>, len: impl Into<Arr<'a>>) -> Result<String> {
    pair_n(&[a.into(), param(start), param(len)], &["", "1", "0"], |x| {
        Ok(crate::chars::substr(x[0], int(x[1])?, int(x[2])?).to_string())
    })
}
/// The multivalue `SPLICE(a, sep, b)`: each element of a, then sep, then the paired element of b.
pub fn splice_arrays<'a>(a: impl Into<Arr<'a>>, sep: &str, b: impl Into<Arr<'a>>) -> Result<String> {
    map2(a, b, |x, y| Ok(format!("{x}{sep}{y}")))
}

/// `SUM`: adds the elements of the LOWEST level present and returns them one level up.
/// Non-numeric elements are skipped; empty ones count as 0.
pub fn sum(s: &str, precision: u8) -> Result<String> {
    let total = |chunk: &str, mark: u8| -> Result<Decimal> {
        let mut t = Decimal::ZERO;
        for e in chunk.split(mark as char) {
            match Decimal::parse(e) {
                Ok(d) => t = t.add(&d)?,
                Err(Error::NonNumeric) | Err(Error::TooManyDecimals) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(t)
    };
    let fmt = |d: Decimal| d.to_string_precision(precision);
    if s.is_empty() {
        return Ok("0".to_string());
    }
    if s.as_bytes().contains(&SM) {
        let mut fs = Vec::new();
        for f in s.split(FM as char) {
            let mut vs = Vec::new();
            for v in f.split(VM as char) {
                vs.push(fmt(total(v, SM)?));
            }
            fs.push(vs.join(&(VM as char).to_string()));
        }
        Ok(fs.join(&(FM as char).to_string()))
    } else if s.as_bytes().contains(&VM) {
        let mut fs = Vec::new();
        for f in s.split(FM as char) {
            fs.push(fmt(total(f, VM)?));
        }
        Ok(fs.join(&(FM as char).to_string()))
    } else {
        Ok(fmt(total(s, FM)?))
    }
}

fn numeric_elements(s: &str) -> Vec<Decimal> {
    split_ranked(s)
        .into_iter()
        .filter(|(e, _)| !e.is_empty())
        .filter_map(|(e, _)| Decimal::parse(e).ok())
        .collect()
}

/// `MAXIMUM`: the largest numeric element, or the null string when there is none.
pub fn maximum(s: &str) -> String {
    numeric_elements(s).into_iter().max().map(|d| d.to_string()).unwrap_or_default()
}
/// `MINIMUM`.
pub fn minimum(s: &str) -> String {
    numeric_elements(s).into_iter().min().map(|d| d.to_string()).unwrap_or_default()
}

/// `RAISE`: every mark one level up (text to subvalue, subvalue to value, value to field,
/// field to item; an item mark stays).
pub fn raise(s: &str) -> String {
    s.chars()
        .map(|c| match c as u32 {
            0x1A => '\u{1f}',
            0x1F => '\u{1e}',
            0x1E => '\u{1d}',
            0x1D => '\u{1c}',
            _ => c,
        })
        .collect()
}

/// `LOWER`: every mark one level down (item to field, field to value, value to subvalue,
/// subvalue to text; a text mark stays).
pub fn lower(s: &str) -> String {
    s.chars()
        .map(|c| match c as u32 {
            0x1C => '\u{1d}',
            0x1D => '\u{1e}',
            0x1E => '\u{1f}',
            0x1F => '\u{1a}',
            _ => c,
        })
        .collect()
}

fn crop_level(s: &str, level: usize) -> String {
    const MARKS: [char; 3] = ['\u{1d}', '\u{1e}', '\u{1f}'];
    if level == 3 {
        return s.to_string();
    }
    let mut parts: Vec<String> = s.split(MARKS[level]).map(|p| crop_level(p, level + 1)).collect();
    while parts.last().is_some_and(|p| p.is_empty()) {
        parts.pop();
    }
    parts.join(&MARKS[level].to_string())
}

/// `CROP`: trailing empty elements removed at every level; inner empties stay.
pub fn crop(s: &str) -> String {
    crop_level(s, 0)
}

/// `SUBSTITUTE`: whole elements (between field, value and subvalue marks) equal to `old` become `new`.
pub fn substitute(s: &str, old: &str, new: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut start = 0;
    let b = s.as_bytes();
    for i in 0..=b.len() {
        if i == b.len() || b[i] == FM || b[i] == VM || b[i] == SM {
            let e = &s[start..i];
            out.push_str(if e == old { new } else { e });
            if i < b.len() {
                out.push(b[i] as char);
            }
            start = i + 1;
        }
    }
    out
}

/// The MAPMUL family: a scalar applied to every element of an array, marks kept.  Unlike the
/// operators, this broadcasts - explicitly (design section 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapOp {
    /// element + n
    Add,
    /// element - n
    Sub,
    /// n - element
    RSub,
    /// element * n
    Mul,
    /// element / n
    Div,
    /// n / element
    RDiv,
}

pub fn map_arith(op: MapOp, arr: &str, n: &str, precision: u8) -> Result<String> {
    let n = num(n)?;
    let mut out = String::with_capacity(arr.len());
    for (e, r) in split_ranked(arr) {
        let x = num(e)?;
        let v = match op {
            MapOp::Add => x.add(&n)?,
            MapOp::Sub => x.sub(&n)?,
            MapOp::RSub => n.sub(&x)?,
            MapOp::Mul => x.mul(&n)?,
            MapOp::Div => x.div(&n)?,
            MapOp::RDiv => n.div(&x)?,
        };
        out.push_str(&v.to_string_precision(precision));
        if r != END {
            out.push(rank_byte(r) as char);
        }
    }
    Ok(out)
}

pub fn mapadd(arr: &str, n: &str) -> Result<String> {
    map_arith(MapOp::Add, arr, n, DEFAULT_PRECISION)
}
pub fn mapsub(arr: &str, n: &str) -> Result<String> {
    map_arith(MapOp::Sub, arr, n, DEFAULT_PRECISION)
}
pub fn mapmul(arr: &str, n: &str) -> Result<String> {
    map_arith(MapOp::Mul, arr, n, DEFAULT_PRECISION)
}
pub fn mapdiv(arr: &str, n: &str) -> Result<String> {
    map_arith(MapOp::Div, arr, n, DEFAULT_PRECISION)
}
