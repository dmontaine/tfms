// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! LOCATE (describe section 4) and the whole-array operations (describe section 6).

use text::locate::{locate, locate_fn, At};
use text::multi::*;
use text::{marks as m, Error};

fn vals(s: &str) -> String {
    m(s)
}

fn lv(item: &str, list: &str, order: &str) -> (bool, usize) {
    let r = locate(item, &vals(list), At::Values { field: 1, start: 1 }, order).unwrap();
    (r.found, r.pos)
}

#[test]
fn s4_locate_unordered() {
    let l = "apple]cherry]damson";
    assert_eq!(lv("cherry", l, ""), (true, 2));
    assert_eq!(lv("banana", l, ""), (false, 4));
    assert_eq!(lv("apple", l, ""), (true, 1));
}

#[test]
fn s4_locate_start_position() {
    let l = vals("apple]cherry]damson");
    let at = |start| At::Values { field: 1, start };
    let r = locate("apple", &l, at(2), "").unwrap();
    assert_eq!((r.found, r.pos), (false, 4));
    let r = locate("x", &l, at(9), "").unwrap();
    assert_eq!((r.found, r.pos), (false, 9));
    let r = locate("x", "", At::Values { field: 2, start: 3 }, "").unwrap();
    assert_eq!((r.found, r.pos), (false, 3));
}

#[test]
fn s4_locate_levels_by_the_at_argument() {
    let s = m(r"a^b1]b2\b3^c");
    let r = locate("b2", &s, At::Values { field: 2, start: 1 }, "").unwrap();
    assert!(!r.found, "value 2 is b2 SM b3");
    let r = locate("b2", &s, At::Subvalues { field: 2, value: 2, start: 1 }, "").unwrap();
    assert_eq!((r.found, r.pos), (true, 1));
    let r = locate("b1", &s, At::Fields { start: 1 }, "").unwrap();
    assert!(!r.found, "a field search does not look inside values");
    let r = locate("c", &s, At::Fields { start: 1 }, "").unwrap();
    assert_eq!((r.found, r.pos), (true, 3));
}

#[test]
fn s4_locate_null_search_string() {
    let r = locate("", &m("a]]b"), At::Values { field: 1, start: 1 }, "").unwrap();
    assert_eq!((r.found, r.pos), (true, 2));
    let r = locate("", "", At::Fields { start: 1 }, "").unwrap();
    assert_eq!((r.found, r.pos), (true, 1));
    // an empty container: not found at 1, but the null string is found at 1
    let s = m("abc^^def");
    let r = locate("x", &s, At::Values { field: 2, start: 1 }, "").unwrap();
    assert_eq!((r.found, r.pos), (false, 1));
    let r = locate("", &s, At::Values { field: 2, start: 1 }, "").unwrap();
    assert_eq!((r.found, r.pos), (true, 1));
}

#[test]
fn s4_locate_left_ordered() {
    let l = "apple]cherry]damson";
    assert_eq!(lv("aardvark", l, "AL"), (false, 1));
    assert_eq!(lv("banana", l, "AL"), (false, 2));
    assert_eq!(lv("cherry", l, "AL"), (true, 2));
    assert_eq!(lv("zebra", l, "AL"), (false, 4));
    assert_eq!(lv("Banana", l, "AL"), (false, 1));
    let d = "damson]cherry]apple";
    assert_eq!(lv("banana", d, "DL"), (false, 3));
    assert_eq!(lv("zebra", d, "DL"), (false, 1));
    assert_eq!(lv("a", d, "DL"), (false, 4));
}

#[test]
fn s4_locate_right_ordered_is_numeric_by_value() {
    assert_eq!(lv("9", "2]10]30", "AR"), (false, 2));
    assert_eq!(lv("9", "30]10]2", "DR"), (false, 3));
    assert_eq!(lv("-2", "-5]-1]3", "AR"), (false, 2));
    assert_eq!(lv("010", "2]10]30", "AR"), (true, 2));
    // decimals are numbers (SD treated them as text)
    assert_eq!(lv("9", "2.5]10]30", "AR"), (false, 2));
    assert_eq!(lv("9.5", "2]10]30", "AR"), (false, 2));
    assert_eq!(lv("2.50", "2]2.5]30", "AR"), (true, 2));
}

#[test]
fn s4_locate_right_ordered_non_numeric_sorts_after_numbers() {
    // AR: text after every number; among themselves left aligned
    assert_eq!(lv("x", "1]2", "AR"), (false, 3));
    assert_eq!(lv("5", "1]x", "AR"), (false, 2));
    assert_eq!(lv("b", "1]a]c", "AR"), (false, 3));
    assert_eq!(lv("c", "1]a]c", "AR"), (true, 3));
    // DR: text before every number
    assert_eq!(lv("5", "x]y]9]1", "DR"), (false, 4));
    assert_eq!(lv("x", "y]x]9]1", "DR"), (true, 2));
    assert_eq!(lv("z", "y]x]9]1", "DR"), (false, 1));
}

#[test]
fn s4_locate_ordered_on_unsorted_list_stops_early() {
    assert_eq!(lv("3", "1]2]3]4", "DL"), (false, 1));
}

#[test]
fn s4_locate_nocase_and_case_codes() {
    assert_eq!(lv("CHERRY", "apple]cherry]damson", "N"), (true, 2));
    assert_eq!(lv("CHERRY", "apple]cherry]damson", "C"), (false, 4));
    assert_eq!(lv("CHERRY", "apple]cherry]damson", "ALN"), (true, 2));
    assert_eq!(lv("straSSe", "a]strasse]z", "N"), (true, 2));
}

#[test]
fn s4_locate_order_code_u_is_collation_order_since_e2b() {
    let r = locate("a", "a", At::Fields { start: 1 }, "AU").unwrap();
    assert!(r.found);
    assert_eq!(r.pos, 1);
}

#[test]
fn s4_locate_one_grammar_strict_order_codes() {
    for bad in ["ALNCX", "AD", "X", "LL", "L", "R", "AA", "CN", "ALR"] {
        let e = locate("a", "a", At::Fields { start: 1 }, bad).unwrap_err();
        assert!(matches!(e, Error::BadOrder(_)), "{bad}: {e:?}");
    }
    // lower case is accepted; no length limit on the order string beyond the grammar
    assert!(locate("a", "a", At::Fields { start: 1 }, "aln").is_ok());
}

#[test]
fn s4_locate_function_form() {
    let v = m("apple]cherry]damson");
    assert_eq!(locate_fn("cherry", &v, At::Values { field: 1, start: 1 }, "").unwrap(), 2);
    assert_eq!(locate_fn("nope", &v, At::Values { field: 1, start: 1 }, "").unwrap(), 0);
    assert_eq!(locate_fn("cherry", &v, At::Fields { start: 1 }, "").unwrap(), 0);
}

#[test]
fn s4_locate_characters_not_bytes() {
    // non-ASCII elements compare by code point
    assert_eq!(lv("é", "a]z", "AL"), (false, 3));
    assert_eq!(lv("b", "a]é", "AL"), (false, 2));
}

// ---- whole-array operations ----

fn a(s: &str) -> String {
    m(s)
}

#[test]
fn s6_1_arithmetic_pairing_table() {
    let cases: &[(&str, char, &str, &str)] = &[
        ("1]2]3", '+', "10", "11]2]3"),
        ("10", '+', "1]2]3", "11]2]3"),
        ("1]2]3", '*', "2", "2]0]0"),
        ("1]2]3", '-', "1", "0]2]3"),
        ("1", '-', "1]2]3", "0]-2]-3"),
        ("1]2]3", '/', "2", "0.5]2]3"),
        ("2", '/', "1]2]3", "2]0]0"),
        ("1]2", '+', "10]20]30", "11]22]30"),
        ("1]]3", '+', "0", "1]0]3"),
        ("1^", '+', "1", "2^0"),
        ("1]2^3", '+', "10^20", "11]2^23"),
        (r"1]2", '+', r"1\2", r"2\2]2"),
        ("1{T}2", '+', "1", "2{T}2"),
        ("1{I}2", '+', "1", "2{I}2"),
        ("1^2", '+', "10]20", "11]20^2"),
    ];
    for &(x, op, y, want) in cases {
        let (x, y) = (a(x), a(y));
        let op = match op {
            '+' => Op::Add,
            '-' => Op::Sub,
            '*' => Op::Mul,
            _ => Op::Div,
        };
        assert_eq!(arith(op, &x, &y, 4).unwrap(), a(want), "{x:?} {op:?} {y:?}");
    }
}

#[test]
fn s6_1_reuse() {
    let (x, ten) = (a("1]2]3"), "10");
    assert_eq!(arith(Op::Add, &x, reuse(ten), 4).unwrap(), a("11]12]13"));
    assert_eq!(arith(Op::Mul, &x, reuse("2"), 4).unwrap(), a("2]4]6"));
    assert_eq!(arith(Op::Add, reuse(&a("1]2")), &a("10]20]30]40"), 4).unwrap(), a("11]22]32]42"));
    assert_eq!(cats(&a("a]b"), reuse("x")).unwrap(), a("ax]bx"));
}

#[test]
fn s6_1_non_numeric_element_is_an_error() {
    assert_eq!(add(&a("a]2"), "1").unwrap_err(), Error::NonNumeric);
}

#[test]
fn s6_1_star_s_functions() {
    assert_eq!(cats(&a("a]b^c"), &a("1^2]3")).unwrap(), a("a1]b^c2]3"));
    assert_eq!(cats(&a("a]b"), &a("1]2]3")).unwrap(), a("a1]b2]3"));
    assert_eq!(cats(&a("a]b"), "x").unwrap(), a("ax]b"));
    assert_eq!(mods(&a("1]2]3"), &a("10]20")).unwrap(), a("1]2]3"));
    assert_eq!(eqs(&a("1]2"), &a("01]2")).unwrap(), a("1]1"));
    assert_eq!(eqs(&a("1]2]3"), &a("1]2")).unwrap(), a("1]1]0"));
    assert_eq!(lens(&a("ab]c^d")).unwrap(), a("2]1^1"));
    assert_eq!(lens(&a("a{T}b{I}c")).unwrap(), a("1{T}1{I}1"));
    assert_eq!(spaces(&a("2]1")).unwrap(), a("  ]"). to_string() + " ");
    assert_eq!(strs(&a("a]b"), "2").unwrap(), a("aa]bb"));
    assert_eq!(ifs(&a("1]0"), &a("y]y"), &a("n]n")).unwrap(), a("y]n"));
    assert_eq!(nots(&a("1]0]")).unwrap(), a("0]1]1"));
    assert_eq!(negs(&a("1]2")).unwrap(), a("-1]-2"));
    assert_eq!(abss(&a("-1]2")).unwrap(), a("1]2"));
    assert_eq!(ands(&a("1]1]0"), &a("1]0]1")).unwrap(), a("1]0]0"));
    assert_eq!(ors(&a("1]0]0"), &a("0]0]1")).unwrap(), a("1]0]1"));
    assert_eq!(lts(&a("1]10"), &a("2]9")).unwrap(), a("1]0"));
    assert_eq!(gts(&a("b]a"), &a("a]b")).unwrap(), a("1]0"));
    assert_eq!(les(&a("1]2"), &a("1]1")).unwrap(), a("1]0"));
    assert_eq!(ges(&a("1]2"), &a("2]2")).unwrap(), a("0]1"));
    assert_eq!(nes(&a("1]2"), &a("1]3")).unwrap(), a("0]1"));
    assert_eq!(counts(&a("aa]bab"), "a").unwrap(), a("2]1"));
    assert_eq!(trims(&a(" x ]  y  ")).unwrap(), a("x]y"));
    assert_eq!(substrings(&a("abcd]efgh"), "2", "3").unwrap(), a("bcd]fgh"));
    assert_eq!(splice_arrays(&a("a]b"), "-", &a("1]2")).unwrap(), a("a-1]b-2"));
    assert_eq!(indexs(&a("banana]xan"), "an", "1").unwrap(), a("2]2"));
    assert_eq!(fieldss(&a("a,b]c,d"), ",", "2").unwrap(), a("b]d"));
}

#[test]
fn s6_1_plain_concatenation_is_not_elementwise() {
    let x = a("a]b");
    let y = a("1]2");
    assert_eq!(format!("{x}{y}"), a("a]b1]2"));
}

#[test]
fn s6_2_sum() {
    assert_eq!(sum(&a("1]2]3"), 4).unwrap(), "6");
    assert_eq!(sum(&a("1]2^3]4"), 4).unwrap(), a("3^7"));
    assert_eq!(sum(&a(r"1\2]3^4"), 4).unwrap(), a("3]3^4"));
    assert_eq!(sum("", 4).unwrap(), "0");
    assert_eq!(sum(&a("1]a"), 4).unwrap(), "1");
    assert_eq!(sum(&a("1]"), 4).unwrap(), "1");
    assert_eq!(sum("0.1", 4).unwrap(), "0.1");
    assert_eq!(sum(&a("0.1]0.2"), 4).unwrap(), "0.3");
    assert_eq!(maximum(&a("3]10]2")), "10");
    assert_eq!(minimum(&a("3]10]2")), "2");
    assert_eq!(maximum(&a("3]a]2")), "3");
    assert_eq!(maximum("a]b"), "");
}

#[test]
fn s6_3_raise_lower() {
    assert_eq!(raise(&a(r"a]b\c^d")), a("a^b]c{I}d"));
    assert_eq!(lower(&a(r"a^b]c\d")), a(r"a]b\c{T}d"));
    assert_eq!(raise(&a("a{T}b")), a(r"a\b"));
    assert_eq!(lower(&a(r"a\b{T}c")), a("a{T}b{T}c"));
}

#[test]
fn s6_3_crop_and_substitute() {
    assert_eq!(crop(&a("a]b]]^^")), a("a]b"));
    assert_eq!(crop(&a(r"a\]^b")), a("a^b"));
    assert_eq!(crop(&a("a]]b")), a("a]]b"));
    assert_eq!(crop(&a("^^")), "");
    assert_eq!(substitute(&a("a]b]c"), "b", "Z"), a("a]Z]c"));
    assert_eq!(substitute(&a("a]bb]c"), "b", "Z"), a("a]bb]c"));
}

#[test]
fn s3_mapmul_family_broadcasts_explicitly() {
    assert_eq!(mapmul(&a("1]2]3"), "2").unwrap(), a("2]4]6"));
    assert_eq!(mapadd(&a("1]2^3"), "10").unwrap(), a("11]12^13"));
    assert_eq!(mapsub(&a("10]20"), "1").unwrap(), a("9]19"));
    assert_eq!(mapdiv(&a("1]2"), "4").unwrap(), a("0.25]0.5"));
    assert_eq!(map_arith(MapOp::RSub, &a("1]2"), "10", 4).unwrap(), a("9]8"));
    assert_eq!(map_arith(MapOp::RDiv, &a("2]4"), "8", 4).unwrap(), a("4]2"));
    assert_eq!(mapmul("5", "2").unwrap(), "10");
    assert_eq!(mapdiv("1", "0").unwrap_err(), Error::DivideByZero);
    assert_eq!(mapmul(&a("1]x"), "2").unwrap_err(), Error::NonNumeric);
}

#[test]
fn s6_arithmetic_is_exact_in_arrays() {
    assert_eq!(add(&a("0.1]0.2"), &a("0.2]0.1")).unwrap(), a("0.3]0.3"));
}
