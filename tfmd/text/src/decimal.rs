// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The exact decimal type and the one numeric rule (design section 6).
//!
//! Representation: sign, a magnitude of up to 38 decimal digits held in a `u128` (the 128-bit
//! coefficient), a scale of 0 to 28 decimal places, and an `inexact` flag.  Values are kept
//! normalised (no trailing zeros after the point, no negative zero), so equality is value
//! equality.  `+ - *` are exact; a result needing more than 38 digits is an error.  The only
//! rounding in `+ - *` is the cut of a product to 28 decimal places.  Division and the scientific
//! functions round to 28 places, half away from zero, and set `inexact`; an inexact value prints
//! with PRECISION decimals, an exact one with exactly the decimals it has.

use crate::error::{Error, Result};
use std::cmp::Ordering;
use std::fmt;

const fn make_pow10() -> [u128; 39] {
    let mut a = [1u128; 39];
    let mut i = 1;
    while i < 39 {
        a[i] = a[i - 1] * 10;
        i += 1;
    }
    a
}
const POW10: [u128; 39] = make_pow10();
/// 10^38: every magnitude is below it.
pub const LIMIT: u128 = POW10[38];
/// The largest scale.
pub const MAX_SCALE: u8 = limits::NUMBER_PLACES as u8;
/// The default PRECISION for printing inexact values.
pub const DEFAULT_PRECISION: u8 = 4;
/// The ONE display precision of BASIC and of queries (batch 2c): a computed number (a quotient, a root, an average) is
/// SHOWN with this many decimals; arithmetic and comparison keep the full decimal.  BASIC's `PRECISION n` changes it for
/// a run.  6 is what query AVERAGE already gave; BASIC gave 4 and rounded every step.
pub const DISPLAY_PRECISION: u8 = limits::DISPLAY_PLACES as u8;
/// Decimals beyond this many mark a number as COMPUTED (a quotient or a root: typed numbers and money never have so many).
/// A sum, difference or product that has such a number in it is settled to this many places, so `(1 / 3) * 3` is 1.
pub const SETTLE_PLACES: u8 = limits::SETTLE_PLACES as u8;
const HALF_U128: u128 = 1u128 << 127;

/// An exact decimal number.
#[derive(Clone, Copy, Debug)]
pub struct Decimal {
    neg: bool,
    mag: u128,
    scale: u8,
    inexact: bool,
}

fn mul_wide(a: u128, b: u128) -> (u128, u128) {
    let m = u64::MAX as u128;
    let (a1, a0) = (a >> 64, a & m);
    let (b1, b0) = (b >> 64, b & m);
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let (mid, c1) = p01.overflowing_add(p10);
    let (lo, c2) = p00.overflowing_add(mid << 64);
    let hi = p11 + (mid >> 64) + ((c1 as u128) << 64) + (c2 as u128);
    (hi, lo)
}

/// 256-bit by 128-bit division (d must be below 2^127): (quotient high, quotient low, remainder).
fn div_wide(hi: u128, lo: u128, d: u128) -> (u128, u128, u128) {
    if hi == 0 {
        return (0, lo / d, lo % d);
    }
    let (mut qh, mut ql, mut r) = (0u128, 0u128, 0u128);
    for i in (0..256).rev() {
        let bit = if i >= 128 { (hi >> (i - 128)) & 1 } else { (lo >> i) & 1 };
        r = (r << 1) | bit;
        let qb = if r >= d {
            r -= d;
            1
        } else {
            0
        };
        if i >= 128 {
            qh |= qb << (i - 128);
        } else {
            ql |= qb << i;
        }
    }
    (qh, ql, r)
}

/// Divide and round half away from zero: (quotient high, quotient low, remainder was not zero).
fn round_div(hi: u128, lo: u128, d: u128) -> (u128, u128, bool) {
    let (mut qh, mut ql, r) = div_wide(hi, lo, d);
    if r != 0 && r >= d - r {
        let (n, c) = ql.overflowing_add(1);
        ql = n;
        if c {
            qh += 1;
        }
    }
    (qh, ql, r != 0)
}

fn norm(neg: bool, mut mag: u128, mut scale: u32, inexact: bool) -> Decimal {
    while scale > 0 && mag % 10 == 0 {
        mag /= 10;
        scale -= 1;
    }
    if mag == 0 {
        return Decimal { neg: false, mag: 0, scale: 0, inexact };
    }
    Decimal { neg, mag, scale: scale as u8, inexact }
}

/// Make a result fit 38 digits by dropping zero decimals; overflow if it still does not.
fn fit(neg: bool, mut mag: u128, mut scale: u32, inexact: bool) -> Result<Decimal> {
    while mag >= LIMIT && scale > 0 && mag % 10 == 0 {
        mag /= 10;
        scale -= 1;
    }
    if mag >= LIMIT {
        return Err(Error::Overflow);
    }
    Ok(norm(neg, mag, scale, inexact))
}

/// Does `s` follow the numeric rule: optional sign, digits with at most one
/// point and at least one digit?  No spaces, no exponent.  The empty string is numeric.
pub fn is_numeric(s: &str) -> bool {
    if s.is_empty() {
        return true;
    }
    let b = s.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let mut digits = 0;
    let mut dot = false;
    while i < b.len() {
        match b[i] {
            b'0'..=b'9' => digits += 1,
            b'.' if !dot => dot = true,
            _ => return false,
        }
        i += 1;
    }
    digits > 0
}

impl Decimal {
    pub const ZERO: Decimal = Decimal { neg: false, mag: 0, scale: 0, inexact: false };

    pub fn from_i64(n: i64) -> Decimal {
        Decimal { neg: n < 0, mag: n.unsigned_abs() as u128, scale: 0, inexact: false }
    }

    /// Parse by the numeric rule.  The empty string is zero.
    pub fn parse(s: &str) -> Result<Decimal> {
        if s.is_empty() {
            return Ok(Decimal::ZERO);
        }
        let b = s.as_bytes();
        let mut i = 0;
        let mut neg = false;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            neg = b[i] == b'-';
            i += 1;
        }
        let mut digits = 0;
        let mut frac = 0u32;
        let mut dot = false;
        let mut mag: u128 = 0;
        let mut sig = 0;
        while i < b.len() {
            match b[i] {
                c @ b'0'..=b'9' => {
                    digits += 1;
                    if dot {
                        frac += 1;
                    }
                    let d = (c - b'0') as u128;
                    if mag != 0 || d != 0 {
                        sig += 1;
                        if sig > 38 {
                            return Err(Error::Overflow);
                        }
                        mag = mag * 10 + d;
                    }
                }
                b'.' if !dot => dot = true,
                _ => return Err(Error::NonNumeric),
            }
            i += 1;
        }
        if digits == 0 {
            return Err(Error::NonNumeric);
        }
        while frac > MAX_SCALE as u32 && mag % 10 == 0 && mag != 0 {
            mag /= 10;
            frac -= 1;
        }
        if mag == 0 {
            return Ok(Decimal::ZERO);
        }
        if frac > MAX_SCALE as u32 {
            return Err(Error::TooManyDecimals);
        }
        Ok(norm(neg, mag, frac, false))
    }

    pub fn is_zero(&self) -> bool {
        self.mag == 0
    }
    pub fn is_negative(&self) -> bool {
        self.neg
    }
    pub fn is_inexact(&self) -> bool {
        self.inexact
    }
    /// Number of decimal places held.
    pub fn scale(&self) -> u8 {
        self.scale
    }
    pub fn neg(&self) -> Decimal {
        Decimal { neg: !self.neg && self.mag != 0, ..*self }
    }
    pub fn abs(&self) -> Decimal {
        Decimal { neg: false, ..*self }
    }

    pub fn add(&self, o: &Decimal) -> Result<Decimal> {
        let s = self.scale.max(o.scale);
        let a = self.mag.checked_mul(POW10[(s - self.scale) as usize]).ok_or(Error::Overflow)?;
        let b = o.mag.checked_mul(POW10[(s - o.scale) as usize]).ok_or(Error::Overflow)?;
        let inexact = self.inexact || o.inexact;
        let (neg, mag) = if self.neg == o.neg {
            (self.neg, a.checked_add(b).ok_or(Error::Overflow)?)
        } else if a >= b {
            (self.neg, a - b)
        } else {
            (o.neg, b - a)
        };
        fit(neg, mag, s as u32, inexact)
    }

    pub fn sub(&self, o: &Decimal) -> Result<Decimal> {
        self.add(&o.neg())
    }

    pub fn mul(&self, o: &Decimal) -> Result<Decimal> {
        let neg = self.neg != o.neg;
        let (mut hi, mut lo) = mul_wide(self.mag, o.mag);
        let mut s = self.scale as u32 + o.scale as u32;
        let mut inexact = self.inexact || o.inexact;
        if hi == 0 && lo == 0 {
            return Ok(Decimal::ZERO);
        }
        while (s > MAX_SCALE as u32 || hi != 0 || lo >= LIMIT) && s > 0 {
            let (qh, ql, r) = div_wide(hi, lo, 10);
            if r != 0 {
                break;
            }
            hi = qh;
            lo = ql;
            s -= 1;
        }
        if s > MAX_SCALE as u32 {
            let k = (s - MAX_SCALE as u32) as usize;
            let (qh, ql, nz) = round_div(hi, lo, POW10[k]);
            hi = qh;
            lo = ql;
            if nz {
                inexact = true;
            }
            s = MAX_SCALE as u32;
        }
        if hi != 0 || lo >= LIMIT {
            return Err(Error::Overflow);
        }
        Ok(norm(neg, lo, s, inexact))
    }

    /// Division: rounded to 28 places (fewer when the integer part is large), half away from
    /// zero; the result is inexact unless the division came out even.
    pub fn div(&self, o: &Decimal) -> Result<Decimal> {
        if o.mag == 0 {
            return Err(Error::DivideByZero);
        }
        if self.mag == 0 {
            return Ok(Decimal::ZERO);
        }
        let neg = self.neg != o.neg;
        let mut t: i32 = MAX_SCALE as i32;
        loop {
            let e = t + o.scale as i32 - self.scale as i32;
            let (qh, ql, nz, te) = if e >= 0 {
                let ec = e.min(38);
                let (nh, nl) = mul_wide(self.mag, POW10[ec as usize]);
                let (qh, ql, nz) = round_div(nh, nl, o.mag);
                (qh, ql, nz, t - (e - ec))
            } else {
                match o.mag.checked_mul(POW10[(-e) as usize]) {
                    Some(den) if den < HALF_U128 => {
                        let (qh, ql, nz) = round_div(0, self.mag, den);
                        (qh, ql, nz, t)
                    }
                    Some(den) => (0, if self.mag.saturating_mul(2) >= den { 1 } else { 0 }, true, t),
                    None => (0, 0, true, t),
                }
            };
            if qh == 0 && ql < LIMIT && te >= 0 {
                return Ok(norm(neg, ql, te as u32, self.inexact || o.inexact || nz));
            }
            if t == 0 {
                return Err(Error::Overflow);
            }
            t -= 1;
        }
    }

    /// Remainder with the sign of the dividend (`MOD`).
    pub fn rem(&self, o: &Decimal) -> Result<Decimal> {
        if o.mag == 0 {
            return Err(Error::DivideByZero);
        }
        let s = self.scale.max(o.scale);
        let a = self.mag.checked_mul(POW10[(s - self.scale) as usize]).ok_or(Error::Overflow)?;
        let b = o.mag.checked_mul(POW10[(s - o.scale) as usize]).ok_or(Error::Overflow)?;
        Ok(norm(self.neg, a % b, s as u32, self.inexact || o.inexact))
    }

    /// Round to `places` decimals (0 to 28), half away from zero.
    pub fn round(&self, places: u8) -> Decimal {
        let p = places.min(MAX_SCALE);
        if p >= self.scale {
            return *self;
        }
        let k = (self.scale - p) as usize;
        let (_, q, _) = round_div(0, self.mag, POW10[k]);
        norm(self.neg, q, p as u32, self.inexact)
    }

    /// The integer part (toward zero).
    pub fn trunc(&self) -> Decimal {
        if self.scale == 0 {
            return *self;
        }
        norm(self.neg, self.mag / POW10[self.scale as usize], 0, self.inexact)
    }

    /// The integer part as an i64 when it fits.
    pub fn to_i64(&self) -> Option<i64> {
        let t = self.mag / POW10[self.scale as usize];
        if self.neg {
            if t <= i64::MAX as u128 + 1 {
                Some((t as i128).wrapping_neg() as i64)
            } else {
                None
            }
        } else if t <= i64::MAX as u128 {
            Some(t as i64)
        } else {
            None
        }
    }

    pub fn to_f64(&self) -> f64 {
        let v = self.mag as f64 / POW10[self.scale as usize] as f64;
        if self.neg {
            -v
        } else {
            v
        }
    }

    /// A float as a decimal of 15 significant digits (design section 6); the result is inexact.
    pub fn from_f64(x: f64) -> Result<Decimal> {
        if x.is_infinite() {
            return Err(Error::Overflow);
        }
        if x.is_nan() {
            return Err(Error::Domain("a numeric function"));
        }
        if x == 0.0 {
            return Ok(Decimal { inexact: true, ..Decimal::ZERO });
        }
        let txt = format!("{:.14e}", x.abs());
        let (m, e) = txt.split_once('e').ok_or(Error::NonNumeric)?;
        let exp: i32 = e.parse().map_err(|_| Error::NonNumeric)?;
        let digits: String = m.chars().filter(|c| *c != '.').collect();
        let mag: u128 = digits.parse().map_err(|_| Error::NonNumeric)?;
        let neg = x < 0.0;
        let e10 = exp - 14;
        if e10 >= 0 {
            if e10 > 23 {
                return Err(Error::Overflow);
            }
            let m = mag.checked_mul(POW10[e10 as usize]).ok_or(Error::Overflow)?;
            if m >= LIMIT {
                return Err(Error::Overflow);
            }
            return Ok(norm(neg, m, 0, true));
        }
        let scale = (-e10) as u32;
        if scale <= MAX_SCALE as u32 {
            return Ok(norm(neg, mag, scale, true));
        }
        let k = scale - MAX_SCALE as u32;
        if k > 38 {
            return Ok(Decimal { inexact: true, ..Decimal::ZERO });
        }
        let (_, q, _) = round_div(0, mag, POW10[k as usize]);
        Ok(norm(neg, q, MAX_SCALE as u32, true))
    }

    pub fn sqrt(&self) -> Result<Decimal> {
        if self.neg {
            return Err(Error::Domain("SQRT"));
        }
        Decimal::from_f64(self.to_f64().sqrt())
    }
    pub fn ln(&self) -> Result<Decimal> {
        if self.neg || self.mag == 0 {
            return Err(Error::Domain("LN"));
        }
        Decimal::from_f64(self.to_f64().ln())
    }
    pub fn exp(&self) -> Result<Decimal> {
        Decimal::from_f64(self.to_f64().exp())
    }
    pub fn sin(&self) -> Result<Decimal> {
        Decimal::from_f64(self.to_f64().sin())
    }
    pub fn cos(&self) -> Result<Decimal> {
        Decimal::from_f64(self.to_f64().cos())
    }
    pub fn tan(&self) -> Result<Decimal> {
        Decimal::from_f64(self.to_f64().tan())
    }
    pub fn atan(&self) -> Result<Decimal> {
        Decimal::from_f64(self.to_f64().atan())
    }
    /// `self` to the power `p`.
    pub fn pow(&self, p: &Decimal) -> Result<Decimal> {
        let r = self.to_f64().powf(p.to_f64());
        if r.is_nan() {
            return Err(Error::Domain("power"));
        }
        Decimal::from_f64(r)
    }

    /// The canonical string with `precision` decimals for an inexact value (0 to 28).
    pub fn to_string_precision(&self, precision: u8) -> String {
        let d = if self.inexact && self.scale > precision { self.round(precision) } else { *self };
        let mut out = String::new();
        if d.neg {
            out.push('-');
        }
        let digits = d.mag.to_string();
        let sc = d.scale as usize;
        if sc == 0 {
            out.push_str(&digits);
        } else if digits.len() > sc {
            out.push_str(&digits[..digits.len() - sc]);
            out.push('.');
            out.push_str(&digits[digits.len() - sc..]);
        } else {
            out.push_str("0.");
            for _ in digits.len()..sc {
                out.push('0');
            }
            out.push_str(&digits);
        }
        out
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_string_precision(DEFAULT_PRECISION))
    }
}

impl PartialEq for Decimal {
    fn eq(&self, o: &Decimal) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Decimal {}
impl PartialOrd for Decimal {
    fn partial_cmp(&self, o: &Decimal) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Decimal {
    fn cmp(&self, o: &Decimal) -> Ordering {
        if self.mag == 0 && o.mag == 0 {
            return Ordering::Equal;
        }
        if self.neg != o.neg {
            return if self.neg { Ordering::Less } else { Ordering::Greater };
        }
        let mag_order = {
            let s = self.scale.max(o.scale);
            let a = self.mag.checked_mul(POW10[(s - self.scale) as usize]);
            let b = o.mag.checked_mul(POW10[(s - o.scale) as usize]);
            match (a, b) {
                (Some(a), Some(b)) => a.cmp(&b),
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (None, None) => Ordering::Equal, // unreachable: only the smaller scale is scaled up
            }
        };
        if self.neg {
            mag_order.reverse()
        } else {
            mag_order
        }
    }
}

/// Parse an element for arithmetic: empty is 0, a non-number is an error.
pub fn parse_element(s: &str) -> Result<Decimal> {
    Decimal::parse(s)
}
