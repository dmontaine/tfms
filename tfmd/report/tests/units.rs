// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The small parts of the report writer on their own: formulas, display formats, interpolation, parameters.

use report::expr::{self, Env, V};
use report::fmt::{self, Family, Spec};
use report::interp::{self, Part, Ref};
use report::model::{FormatOpts, Func, ParamDecl};
use text::json::Json;
use text::Decimal;

fn d(s: &str) -> Option<Decimal> {
    Some(Decimal::parse(s).unwrap())
}

struct Row;

impl Env for Row {
    fn name(&self, n: &str) -> Option<V> {
        match n.to_ascii_uppercase().as_str() {
            "QTY" => Some(V::L(vec![d("2"), d("1"), d("3")])),
            "PRICE" => Some(V::L(vec![d("25.00"), d("50.00")])),
            "N" => Some(V::S(d("4"))),
            "GAP" => Some(V::S(None)),
            _ => None,
        }
    }
    fn param(&self, n: &str) -> Option<V> {
        (n == "rate").then(|| V::S(d("0.5")))
    }
}

fn ev(src: &str) -> V {
    expr::eval(&expr::parse(src).unwrap_or_else(|e| panic!("{}: {}", src, e)), &Row).unwrap_or_else(|e| panic!("{}: {}", src, e))
}

fn text_of(v: &V) -> String {
    match v {
        V::S(x) => x.map(|d| d.to_string_precision(28)).unwrap_or_else(|| "-".into()),
        V::L(l) => l.iter().map(|x| x.map(|d| d.to_string_precision(28)).unwrap_or_else(|| "-".into())).collect::<Vec<_>>().join(","),
    }
}

#[test]
fn formulas_are_exact_arithmetic_over_numbers_and_lists() {
    assert_eq!(text_of(&ev("2 + 3 * 4")), "14");
    assert_eq!(text_of(&ev("(2 + 3) * 4")), "20");
    assert_eq!(text_of(&ev("-5 + 2")), "-3");
    assert_eq!(text_of(&ev("10 / 4")), "2.5");
    assert_eq!(text_of(&ev("0.1 + 0.2")), "0.3", "decimals are exact, not floats");
    assert_eq!(text_of(&ev("round(2.345, 2)")), "2.35");
    assert_eq!(text_of(&ev("round(10 / 3, 2)")), "3.33");
    assert_eq!(text_of(&ev("abs(0 - 3.5)")), "3.5");
    assert_eq!(text_of(&ev("n * :rate")), "2", "a result is shown without trailing zeros; a format or `decimals` fixes the places");
    // a division by zero and a missing value give nothing, never a wrong number
    assert_eq!(text_of(&ev("1 / 0")), "-");
    assert_eq!(text_of(&ev("gap + 1")), "-");
    // a list works element by element; a number beside a list is used with each; the shorter list is missing
    assert_eq!(text_of(&ev("QTY * 2")), "4,2,6");
    assert_eq!(text_of(&ev("QTY * PRICE")), "50,50,-");
    assert_eq!(text_of(&ev("1 - QTY")), "-1,0,-2");
    assert_eq!(text_of(&ev("Qty")), "2,1,3", "names fold case");
}

#[test]
fn a_formula_that_is_not_one_says_what_is_wrong() {
    for (src, why) in [
        ("2 +", "ends where a value was expected"),
        ("", "empty"),
        ("2 $ 3", "not part of a formula"),
        ("(2 + 3", "not closed"),
        ("2 3", "does not belong"),
        ("sqrt(4)", "not a function"),
        ("round(1)", "takes 2 argument"),
        ("abs(1, 2)", "takes 1 argument"),
        (":", "parameter"),
    ] {
        let e = expr::parse(src).unwrap_err();
        assert!(e.contains(why), "{:?}: {}", src, e);
    }
    let e = expr::eval(&expr::parse("nope + 1").unwrap(), &Row).unwrap_err();
    assert!(e.contains("no column nope"));
    let e = expr::eval(&expr::parse("round(1, 99)").unwrap(), &Row).unwrap_err();
    assert!(e.contains("0 to 28"));
    let (mut names, mut ps) = (vec![], vec![]);
    expr::parse("QTY * (PRICE + :rate) - N").unwrap().uses(&mut names, &mut ps);
    assert_eq!((names, ps), (vec!["QTY".to_string(), "PRICE".into(), "N".into()], vec!["rate".to_string()]));
}

#[test]
fn number_formats() {
    // the options are BASIC's: decimals, thousands, negative, currency, fill (with chars, its width)
    let o = |decimals: Option<u8>, thousands: Option<bool>| Spec { name: None, opts: FormatOpts { decimals, thousands, ..FormatOpts::default() }, align: None };
    let n = |s: &Spec, v: &str| fmt::apply_spec(s, v, Family::Number);
    assert_eq!(n(&o(Some(2), Some(true)), "1234567.891"), "1,234,567.89");
    assert_eq!(n(&o(Some(2), Some(true)), "-1234.5"), "-1,234.50");
    assert_eq!(n(&o(Some(2), Some(true)), "0"), "0.00");
    assert_eq!(n(&o(Some(0), Some(true)), "999.5"), "1,000");
    assert_eq!(n(&o(Some(2), None), "1234.5"), "1234.50", "no grouping unless thousands is asked for");
    assert_eq!(n(&o(Some(2), Some(true)), "abc"), "abc", "a value the format cannot take is shown as it is");
    assert_eq!(n(&o(Some(2), Some(true)), ""), "");
    assert_eq!(fmt::apply("money", "1500", Family::Number), "$1,500.00");
    assert_eq!(fmt::apply("number", "1500.5", Family::Number), "1,500.5");
    assert_eq!(fmt::apply("percent", "0.255", Family::Number), "25.5%");
    let parens = Spec { name: Some("money".into()), opts: FormatOpts { negative: Some("parentheses".into()), ..FormatOpts::default() }, align: None };
    assert_eq!(n(&parens, "-12.5"), "($12.50)");
    let cur = Spec { name: None, opts: FormatOpts { decimals: Some(0), thousands: Some(true), currency: Some(true), ..FormatOpts::default() }, align: None };
    assert_eq!(n(&cur, "1234567"), "$1,234,567");
    let zeros = Spec { name: None, opts: FormatOpts { chars: Some(3), fill: Some("0".into()), ..FormatOpts::default() }, align: None };
    assert_eq!(n(&zeros, "7"), "007");
    assert_eq!(fmt::fixed(&Decimal::parse("2.5").unwrap(), 3), "2.500");
    // the pipe of a text: a named format and/or option=value words
    assert_eq!(Spec::from_pipe("money").unwrap(), Spec::named("money"));
    assert_eq!(Spec::from_pipe("number decimals=2 thousands=true").unwrap(), Spec { name: Some("number".into()), opts: FormatOpts { decimals: Some(2), thousands: Some(true), ..FormatOpts::default() }, align: None });
    assert_eq!(Spec::from_pipe("decimals=1").unwrap().name, None);
    assert_eq!(Spec::from_pipe("dd mmm yyyy").unwrap().name.as_deref(), Some("dd mmm yyyy"));
    assert!(Spec::from_pipe("decimals=x").is_err() && Spec::from_pipe("zzz=1").is_err());
    for good in ["money", "number", "percent"] {
        assert!(fmt::check(good, Family::Number).is_ok(), "{:?}", good);
    }
    assert!(fmt::check_spec(&o(Some(2), Some(true)), Family::Number).is_ok());
    for bad in ["abc", "date.short", "dd mmm yyyy", "kg"] {
        let e = fmt::check(bad, Family::Number).unwrap_err();
        assert!(!e.contains("mask string"), "{:?}: {}", bad, e);
    }
    // options for numbers are not for a date; a fill needs chars
    assert!(fmt::check_spec(&o(Some(2), None), Family::Date).is_err());
    assert!(fmt::check_spec(&Spec { name: None, opts: FormatOpts { fill: Some("0".into()), ..FormatOpts::default() }, align: None }, Family::Number).is_err());
    assert!(fmt::check_spec(&Spec { name: None, opts: FormatOpts { negative: Some("brackets".into()), ..FormatOpts::default() }, align: None }, Family::Number).is_err());
}

#[test]
fn a_mask_string_is_refused_and_the_options_are_named() {
    for (mask, fam, rewrite) in [
        ("#,##0.00", Family::Number, "\"decimals\": 2, \"thousands\": true"),
        ("$#,##0", Family::Number, "\"decimals\": 0, \"thousands\": true, \"currency\": true"),
        ("0.0", Family::Number, "\"decimals\": 1"),
        ("000", Family::Number, "\"chars\": 3, \"fill\": \"0\""),
        ("DD MMM YYYY", Family::Date, "\"format\": \"dd mmm yyyy\""),
        ("YYYY-MM-DD", Family::Date, "\"format\": \"date.iso\""),
        ("YYYY-MM-DD HH:mm", Family::DateTime, "\"format\": \"yyyy-mm-dd hh:mm\""),
        ("D/M/YY", Family::Date, "\"format\": \"d/m/yy\""),
    ] {
        let r = fmt::check_spec(&Spec::named(mask), fam).unwrap_err();
        assert_eq!(r.code, "report.mask_string", "{:?}", mask);
        for opt in ["decimals", "thousands", "negative", "currency", "fill", "chars"] {
            assert!(r.message.contains(opt), "{:?}: {}", mask, r.message);
        }
        assert!(r.message.contains("date.long") && r.message.contains("money"), "{}", r.message);
        let fix = r.fix.unwrap_or_else(|| panic!("{:?}: no rewrite", mask));
        assert!(fix.contains(rewrite), "{:?}: {} should hold {}", mask, fix, rewrite);
    }
    // named formats and lower-case patterns are not masks
    for ok in ["money", "date.long", "dd mmm yyyy", "yyyy-mm-dd hh:mm", "upper"] {
        assert!(!fmt::is_mask(ok, Family::Date), "{:?}", ok);
    }
    assert!(!fmt::is_mask("Yes/No", Family::Boolean));
}

#[test]
fn date_time_text_and_boolean_formats() {
    assert_eq!(fmt::apply("dd mmm yyyy", "20260409", Family::Date), "09 Apr 2026");
    assert_eq!(fmt::apply("d mmmm yy", "20260409", Family::Date), "9 April 26");
    assert_eq!(fmt::apply("date.short", "20260409", Family::Date), "04/09/2026");
    assert_eq!(fmt::apply("date.long", "20260409", Family::Date), "April 9, 2026");
    assert_eq!(fmt::apply("date.iso", "20260409", Family::Date), "2026-04-09");
    assert_eq!(fmt::apply("dddd d mmmm yyyy", "20260409", Family::Date), "Thursday 9 April 2026");
    assert_eq!(fmt::apply("yyyy-mm-dd hh:mm", "2026040913055900", Family::DateTime), "2026-04-09 13:05");
    assert_eq!(fmt::apply("datetime.iso", "2026040913055900", Family::DateTime), "2026-04-09T13:05:59");
    assert_eq!(fmt::apply("hh:mm", "13055900", Family::Time), "13:05");
    assert_eq!(fmt::apply("time.short", "13055900", Family::Time), "1:05 PM");
    assert_eq!(fmt::apply("dd mmm yyyy", "bad-date", Family::Date), "bad-date");
    assert_eq!(fmt::apply("dd mmm yyyy", "20261309", Family::Date), "20261309", "an impossible month is left as it is");
    assert!(fmt::check("hh:mm", Family::Date).is_err());
    assert!(fmt::check("yyyy", Family::Time).is_err());
    assert!(fmt::check("qq", Family::Date).is_err(), "no date or time word");
    assert!(fmt::check("time.short", Family::Date).is_err());
    assert!(fmt::check("date.short", Family::DateTime).is_ok());
    assert!(fmt::check("dd.mm.yyyy hh:mm:ss", Family::DateTime).is_ok());
    assert_eq!(fmt::apply("upper", "abc", Family::Text), "ABC");
    assert_eq!(fmt::apply("lower", "AbC", Family::Text), "abc");
    assert!(fmt::check("title", Family::Text).is_err());
    assert_eq!(fmt::apply("Yes/No", "1", Family::Boolean), "Yes");
    assert_eq!(fmt::apply("Yes/No", "false", Family::Boolean), "No");
    assert!(fmt::check("Yes", Family::Boolean).is_err());
    assert_eq!(fmt::plain("1", Family::Boolean, false), "true");
    // a stored date shows as ISO to a person and as digits to a file
    assert_eq!(fmt::plain("20260409", Family::Date, false), "2026-04-09");
    assert_eq!(fmt::plain("20260409", Family::Date, true), "20260409");
    assert_eq!(Family::of("number(2)"), Family::Number);
    assert_eq!(Family::of("integer"), Family::Number);
    assert_eq!(Family::of("ref"), Family::Text);
}

#[test]
fn interpolation() {
    let p = interp::parse("a {X} b {{c}} {sum(AMOUNT)|money} {:p} {page}/{pages} {count} {title} {today}").unwrap();
    let want = vec![
        Part::Lit("a ".into()),
        Part::Ref { r: Ref::Col("X".into()), format: None },
        Part::Lit(" b {c} ".into()),
        Part::Ref { r: Ref::Agg(Func::Sum, "AMOUNT".into()), format: Some("money".into()) },
        Part::Lit(" ".into()),
        Part::Ref { r: Ref::Param("p".into()), format: None },
        Part::Lit(" ".into()),
        Part::Ref { r: Ref::Page, format: None },
        Part::Lit("/".into()),
        Part::Ref { r: Ref::Pages, format: None },
        Part::Lit(" ".into()),
        Part::Ref { r: Ref::Count, format: None },
        Part::Lit(" ".into()),
        Part::Ref { r: Ref::Title, format: None },
        Part::Lit(" ".into()),
        Part::Ref { r: Ref::Today, format: None },
    ];
    assert_eq!(p, want);
    assert_eq!(interp::parse("CUSTOMER.NAME is {CUSTOMER.NAME}").unwrap()[1], Part::Ref { r: Ref::Col("CUSTOMER.NAME".into()), format: None });
    for (bad, why) in [("{x", "not closed"), ("x}", "no {"), ("{}", "empty"), ("{:}", "no parameter"), ("{sum()}", "no column"), ("{a{b}}", "inside")] {
        let e = interp::parse(bad).unwrap_err();
        assert!(e.contains(why), "{:?}: {}", bad, e);
    }
}

#[test]
fn parameters_are_typed_by_their_declaration() {
    let decl = |name: &str, ty: &str, required: bool, default: Option<Json>| ParamDecl { name: name.into(), ty: ty.into(), label: None, required, default };
    let ds = vec![decl("n", "number", false, None), decl("i", "integer", false, None), decl("b", "boolean", false, Some(Json::Bool(false))), decl("d", "date", true, None), decl("s", "text", false, None)];
    let g = |v: &[(&str, &str)]| v.iter().map(|(k, x)| (k.to_string(), x.to_string())).collect::<Vec<_>>();
    let p = report::params::typed(&ds, &g(&[("n", "12.50"), ("i", "7"), ("d", "2026-04-09"), ("s", "O'Brien \"x\"")])).unwrap();
    assert_eq!(p["n"], Json::Num("12.50".into()));
    assert_eq!(p["i"], Json::Num("7".into()));
    assert_eq!(p["b"], Json::Bool(false), "the default");
    assert_eq!(p["d"], Json::Str("2026-04-09".into()));
    assert_eq!(p["s"], Json::Str("O'Brien \"x\"".into()), "text is a value, never part of the query");
    for (k, v, why) in [("n", "x", "not a number"), ("i", "1.5", "not a whole number"), ("d", "09/04/2026", "not a date"), ("d", "2026-13-01", "not a date")] {
        let e = report::params::typed(&ds, &g(&[("d", "2026-01-01"), (k, v)])).unwrap_err();
        assert!(e.contains(why) && e.contains(&format!("parameter {}", k)), "{}", e);
    }
    assert!(report::params::typed(&ds, &g(&[])).unwrap_err().contains("parameter d is required"));
    assert!(report::params::typed(&ds, &g(&[("d", "2026-01-01"), ("zz", "1")])).unwrap_err().contains("no parameter zz"));
    assert_eq!(report::params::typed_value("t", "time", "12:30:00").unwrap(), Json::Str("12:30:00".into()));
    assert!(report::params::typed_value("t", "time", "1230").is_err());
    assert_eq!(report::params::typed_value("t", "datetime", "2026-04-09T12:30:00Z").unwrap(), Json::Str("2026-04-09T12:30:00Z".into()));
    assert_eq!(report::params::typed_value("b", "boolean", "YES").unwrap(), Json::Bool(true));
}
