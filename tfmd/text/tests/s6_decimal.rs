// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The numeric rule and the exact decimal type (design section 6).

use text::compare::{cmp_values, is_true};
use text::decimal::{is_numeric, Decimal};
use text::Error;

fn d(s: &str) -> Decimal {
    Decimal::parse(s).unwrap_or_else(|e| panic!("{s:?}: {e}"))
}

fn show(x: Decimal) -> String {
    x.to_string()
}

#[test]
fn s6_numeric_rule_accepts() {
    for s in ["", "0", "1", "+1", "-1.5", "1.", ".5", "-2.50", "007", "-0", "123456789012345678901234567890"] {
        assert!(is_numeric(s), "{s:?}");
        assert!(Decimal::parse(s).is_ok(), "{s:?}");
    }
}

#[test]
fn s6_numeric_rule_refuses() {
    for s in [" 1", "1 ", "  -2.50  ", "-", "+", ".", "- 1", "1 2", "1,000", "1e3", "1E3", "0x10", "--1", "1-", "\t1", "a", "1.2.3", " ", "١٢٣", "１２"] {
        assert!(!is_numeric(s), "{s:?}");
        assert_eq!(Decimal::parse(s).unwrap_err(), Error::NonNumeric, "{s:?}");
    }
}

#[test]
fn s6_1e3_is_text_and_never_equals_1000() {
    assert!(!is_numeric("1E3"));
    assert_ne!(cmp_values("1E3", "1000"), std::cmp::Ordering::Equal);
    assert_ne!(cmp_values("1e3", "1000"), std::cmp::Ordering::Equal);
    assert!(is_true("1E3"));
}

#[test]
fn s6_canonical_string_form() {
    let cases = [
        ("-0", "0"),
        ("+1", "1"),
        ("007", "7"),
        ("1.", "1"),
        (".5", "0.5"),
        ("1.50", "1.5"),
        ("0.0", "0"),
        ("-0.000", "0"),
        ("10", "10"),
        ("100.00", "100"),
        ("0.00001", "0.00001"),
        ("-12.5", "-12.5"),
    ];
    for (i, o) in cases {
        assert_eq!(show(d(i)), o, "{i:?}");
    }
    assert_eq!(show(Decimal::ZERO), "0");
}

#[test]
fn s6_addition_is_exact() {
    assert_eq!(show(d("0.1").add(&d("0.2")).unwrap()), "0.3");
    assert!(d("0.1").add(&d("0.2")).unwrap() == d("0.3"));
    assert_eq!(show(d("0.10").add(&d("0.20")).unwrap()), "0.3");
    assert_eq!(show(d("1").sub(&d("0.9")).unwrap()), "0.1");
    assert_eq!(show(d("123456789.123456789").add(&d("0.000000001")).unwrap()), "123456789.12345679");
    assert_eq!(show(d("-5").add(&d("3")).unwrap()), "-2");
    assert_eq!(show(d("5").add(&d("-5")).unwrap()), "0");
}

#[test]
fn s6_multiplication_is_exact() {
    assert_eq!(show(d("1.1").mul(&d("1.1")).unwrap()), "1.21");
    assert_eq!(show(d("0.1").mul(&d("0.1")).unwrap()), "0.01");
    assert_eq!(show(d("-3").mul(&d("0.5")).unwrap()), "-1.5");
    assert_eq!(show(d("123456789012345678").mul(&d("2")).unwrap()), "246913578024691356");
    assert_eq!(show(d("0").mul(&d("5")).unwrap()), "0");
    // 1e18 * 1e18 = 1e36: exact in 38 digits
    assert_eq!(
        show(d("1000000000000000000").mul(&d("1000000000000000000")).unwrap()),
        "1000000000000000000000000000000000000"
    );
}

#[test]
fn s6_overflow_is_an_error() {
    let max = d("99999999999999999999999999999999999999"); // 38 nines
    assert_eq!(max.add(&d("1")).unwrap_err(), Error::Overflow);
    assert_eq!(max.mul(&d("10")).unwrap_err(), Error::Overflow);
    assert_eq!(d("10000000000000000000").mul(&d("10000000000000000000")).unwrap_err(), Error::Overflow);
    assert_eq!(d("99999999999999999999").mul(&d("99999999999999999999")).unwrap_err(), Error::Overflow);
    assert_eq!(max.neg().sub(&d("1")).unwrap_err(), Error::Overflow);
    assert_eq!(Decimal::parse("1000000000000000000000000000000000000000").unwrap_err(), Error::Overflow);
    assert!(max.add(&d("0")).is_ok());
    assert_eq!(show(max.sub(&d("1")).unwrap()), "99999999999999999999999999999999999998");
}

#[test]
fn s6_scale_is_at_most_28() {
    assert!(Decimal::parse("0.0000000000000000000000000001").is_ok()); // 28 places
    assert_eq!(Decimal::parse("0.00000000000000000000000000001").unwrap_err(), Error::TooManyDecimals);
    // trailing zeros beyond 28 places are not digits that matter
    assert!(Decimal::parse("1.00000000000000000000000000000").is_ok());
}

#[test]
fn s6_division_rounds_to_28_places_half_away() {
    let third = d("1").div(&d("3")).unwrap();
    assert!(third.is_inexact());
    assert_eq!(third.to_string_precision(28), "0.3333333333333333333333333333");
    let two_thirds = d("2").div(&d("3")).unwrap();
    assert_eq!(two_thirds.to_string_precision(28), "0.6666666666666666666666666667");
    assert_eq!(d("-2").div(&d("3")).unwrap().to_string_precision(28), "-0.6666666666666666666666666667");
}

#[test]
fn s6_precision_applies_to_inexact_results_only() {
    let third = d("1").div(&d("3")).unwrap();
    assert_eq!(show(third), "0.3333");
    assert_eq!(third.to_string_precision(2), "0.33");
    assert_eq!(third.to_string_precision(0), "0");
    assert_eq!(d("2").div(&d("3")).unwrap().to_string_precision(14), "0.66666666666667");
    assert_eq!(show(d("2").div(&d("3")).unwrap()), "0.6667");
    // exact division prints every decimal it has
    assert_eq!(show(d("10").div(&d("4")).unwrap()), "2.5");
    assert_eq!(show(d("1").div(&d("8")).unwrap()), "0.125");
    assert_eq!(show(d("1").div(&d("100000")).unwrap()), "0.00001");
    assert!(!d("10").div(&d("4")).unwrap().is_inexact());
    // 0.00005 as an inexact value rounds half away
    let x = d("1").div(&d("3")).unwrap().mul(&d("0.00015")).unwrap();
    assert!(x.is_inexact());
    assert_eq!(x.to_string_precision(4), "0.0001");
    let y = d("-1").div(&d("3")).unwrap().mul(&d("0.00015")).unwrap();
    assert_eq!(y.to_string_precision(4), "-0.0001");
    // a result that rounds to zero loses its sign
    let z = d("-1").div(&d("3")).unwrap().mul(&d("0.00001")).unwrap();
    assert_eq!(z.to_string_precision(4), "0");
}

#[test]
fn s6_third_times_three_prints_one_but_is_not_one() {
    let x = d("1").div(&d("3")).unwrap().mul(&d("3")).unwrap();
    assert_eq!(show(x), "1");
    assert!(x != d("1"));
    assert_eq!(x.to_string_precision(28), "0.9999999999999999999999999999");
}

#[test]
fn s6_division_by_zero_and_large_quotients() {
    assert_eq!(d("1").div(&d("0")).unwrap_err(), Error::DivideByZero);
    assert_eq!(show(d("0").div(&d("7")).unwrap()), "0");
    // a large integer part leaves fewer decimals, never an error
    let big = d("12345678901234567890").div(&d("7")).unwrap();
    assert!(big.is_inexact());
    assert_eq!(big.to_string_precision(0), "1763668414462081127");
    assert_eq!(show(d("100").div(&d("3")).unwrap()), "33.3333");
    assert_eq!(show(d("1000000").div(&d("0.001")).unwrap()), "1000000000");
    assert_eq!(show(d("0.001").div(&d("1000000")).unwrap()), "0.000000001");
    assert_eq!(d("99999999999999999999999999999999999999").div(&d("0.0001")).unwrap_err(), Error::Overflow);
}

#[test]
fn s6_rem_round_trunc() {
    assert_eq!(show(d("7").rem(&d("3")).unwrap()), "1");
    assert_eq!(show(d("-7").rem(&d("3")).unwrap()), "-1");
    assert_eq!(show(d("5.5").rem(&d("2")).unwrap()), "1.5");
    assert_eq!(d("1").rem(&d("0")).unwrap_err(), Error::DivideByZero);
    assert_eq!(show(d("2.5").round(0)), "3");
    assert_eq!(show(d("-2.5").round(0)), "-3");
    assert_eq!(show(d("0.00005").round(4)), "0.0001");
    assert_eq!(show(d("-0.00005").round(4)), "-0.0001");
    assert_eq!(show(d("0.00004").round(4)), "0");
    assert_eq!(show(d("2.675").round(2)), "2.68");
    assert_eq!(show(d("-7.9").trunc()), "-7");
    assert_eq!(d("-7.9").to_i64(), Some(-7));
    assert_eq!(d("12345678901234567890").to_i64(), None);
    assert_eq!(Decimal::from_i64(i64::MIN).to_i64(), Some(i64::MIN));
}

#[test]
fn s6_ordering() {
    assert!(d("2") < d("10"));
    assert!(d("-2") > d("-10"));
    assert!(d("-1") < d("0"));
    assert!(d("0.5") > d("0.49999"));
    assert!(d("1.0") == d("1"));
    assert!(d("-0") == d("0"));
    assert!(d("99999999999999999999999999999999999999") > d("0.0000000000000000000000000001"));
}

#[test]
fn s6_comparison_uses_the_numeric_rule_for_two_numbers() {
    use std::cmp::Ordering::*;
    assert_eq!(cmp_values("1", "01"), Equal);
    assert_eq!(cmp_values("1.0", "1"), Equal);
    assert_eq!(cmp_values(".5", "0.5"), Equal);
    assert_eq!(cmp_values("-0", "0"), Equal);
    assert_eq!(cmp_values("+1", "1"), Equal);
    assert_eq!(cmp_values(" 1", "1"), Less, "a space makes it text");
    assert_eq!(cmp_values("10", "9"), Greater);
    assert_eq!(cmp_values("10", "9a"), Less);
    assert_eq!(cmp_values("", ""), Equal);
    assert_eq!(cmp_values("", "0"), Less);
    assert_eq!(cmp_values("0", ""), Greater);
    assert_eq!(cmp_values("a", "ab"), Less);
    assert_eq!(cmp_values("B", "a"), Less);
    // marks sort before printable text
    assert_eq!(cmp_values("a\u{1d}", "a!"), Less);
    assert_eq!(cmp_values("a\u{1d}", "a\u{1e}"), Less);
    // code points, not bytes of some other order
    assert_eq!(cmp_values("é", "z"), Greater);
    assert_eq!(cmp_values("😀", "\u{ffff}"), Greater);
}

#[test]
fn s6_truth() {
    for s in ["", "0", "0.0", "-0", "00", ".0"] {
        assert!(!is_true(s), "{s:?}");
    }
    for s in ["1", "a", " ", " 0 ", "0.0000000000001", "-1", "1E3", "0a"] {
        assert!(is_true(s), "{s:?}");
    }
}

#[test]
fn s6_scientific_functions_are_15_significant_digits() {
    assert_eq!(d("2").sqrt().unwrap().to_string_precision(14), "1.4142135623731");
    assert_eq!(show(d("2").sqrt().unwrap()), "1.4142");
    assert_eq!(show(d("4").sqrt().unwrap()), "2");
    assert_eq!(d("1").exp().unwrap().to_string_precision(14), "2.71828182845905");
    assert_eq!(show(d("0").sin().unwrap()), "0");
    assert_eq!(show(d("0").cos().unwrap()), "1");
    assert_eq!(show(d("1").atan().unwrap().mul(&d("4")).unwrap()), "3.1416");
    assert_eq!(show(d("1").ln().unwrap()), "0");
    assert_eq!(d("2").pow(&d("10")).unwrap().to_string_precision(0), "1024");
    assert!(matches!(d("-1").sqrt(), Err(Error::Domain(_))));
    assert!(matches!(d("0").ln(), Err(Error::Domain(_))));
    assert!(matches!(d("1000").exp(), Err(Error::Overflow)));
    assert!(d("1").tan().is_ok());
}

#[test]
fn s6_from_f64_edges() {
    assert_eq!(Decimal::from_f64(0.5).unwrap().to_string_precision(4), "0.5");
    assert_eq!(Decimal::from_f64(1e-5).unwrap().to_string_precision(14), "0.00001");
    assert_eq!(Decimal::from_f64(1e-300).unwrap().to_string_precision(4), "0");
    assert_eq!(Decimal::from_f64(123456789012345.0).unwrap().to_string_precision(0), "123456789012345");
    assert!(Decimal::from_f64(1e39).is_err());
    assert!(Decimal::from_f64(f64::NAN).is_err());
    assert!(Decimal::from_f64(f64::INFINITY).is_err());
}

// A small generator of our own.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn rand_dec(r: &mut Rng) -> (i128, u32, Decimal) {
    let scale = r.below(7) as u32;
    let mag = (r.below(2_000_000_000) as i128) * if r.below(2) == 0 { 1 } else { -1 };
    let mut s = String::new();
    let neg = mag < 0;
    let digits = mag.unsigned_abs().to_string();
    let padded = format!("{:0>width$}", digits, width = scale as usize + 1);
    if neg {
        s.push('-');
    }
    s.push_str(&padded[..padded.len() - scale as usize]);
    if scale > 0 {
        s.push('.');
        s.push_str(&padded[padded.len() - scale as usize..]);
    }
    (mag, scale, Decimal::parse(&s).unwrap())
}

#[test]
fn s6_property_arithmetic_matches_i128_reference() {
    let mut r = Rng(0x9E3779B97F4A7C15);
    for _ in 0..3000 {
        let (ma, sa, a) = rand_dec(&mut r);
        let (mb, sb, b) = rand_dec(&mut r);
        let s = sa.max(sb);
        let ra = ma * 10i128.pow(s - sa);
        let rb = mb * 10i128.pow(s - sb);
        let sum = a.add(&b).unwrap();
        let want_sum = Decimal::parse(&fmt_scaled(ra + rb, s)).unwrap();
        assert_eq!(sum, want_sum);
        assert_eq!(a.sub(&b).unwrap(), Decimal::parse(&fmt_scaled(ra - rb, s)).unwrap());
        assert_eq!(a.mul(&b).unwrap(), Decimal::parse(&fmt_scaled(ma * mb, sa + sb)).unwrap());
        // the canonical string reads back as the same value
        assert_eq!(Decimal::parse(&sum.to_string()).unwrap(), sum);
        // subtraction undoes addition
        assert_eq!(sum.sub(&b).unwrap(), a);
        assert_eq!(a.cmp(&b), (ma * 10i128.pow(s - sa)).cmp(&(mb * 10i128.pow(s - sb))));
    }
}

fn fmt_scaled(v: i128, scale: u32) -> String {
    let neg = v < 0;
    let digits = v.unsigned_abs().to_string();
    let padded = format!("{:0>width$}", digits, width = scale as usize + 1);
    let mut s = String::new();
    if neg {
        s.push('-');
    }
    s.push_str(&padded[..padded.len() - scale as usize]);
    if scale > 0 {
        s.push('.');
        s.push_str(&padded[padded.len() - scale as usize..]);
    }
    s
}

#[test]
fn s6_property_division_then_multiplication_is_close() {
    let mut r = Rng(12345);
    for _ in 0..500 {
        let (_, _, a) = rand_dec(&mut r);
        let (mb, _, b) = rand_dec(&mut r);
        if mb == 0 {
            continue;
        }
        let q = a.div(&b).unwrap();
        let back = q.mul(&b).unwrap();
        let diff = back.sub(&a).unwrap().abs();
        assert!(diff <= d("0.000000001"), "{a} / {b} * {b} = {back}");
    }
}
