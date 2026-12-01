// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! BASIC batch 2a at run time: the new forms with their expected outputs, and an old program converted and run.
mod common;
use common::*;

#[test]
fn left_mid_right_cut_by_characters() {
    let src = "s = 'h\u{e9}llo w\u{f6}rld'\nprint left(s, 3)\nprint mid(s, 7)\nprint mid(s, 2, 3)\nprint right(s, 3)\nprint left(s, 0) : '|'\nprint len(left(s, 99))\n";
    assert_eq!(out(src), "h\u{e9}l\nw\u{f6}rld\n\u{e9}ll\nrld\n|\n11\n");
}

#[test]
fn find_gives_the_position_or_zero() {
    let src = "l = ['a', 'b', 'c']\nprint find(l, 'b')\nprint find(l, 'z')\nd = 'x' : @fm : 'y'\nprint find(d, 'y')\nv = 'p' : @vm : 'q'\nprint find(v, 'q', @vm)\nprint find(d, 'q')\n";
    assert_eq!(out(src), "2\n0\n2\n2\n0\n");
}

#[test]
fn insert_sorted_keeps_the_order_by_name() {
    assert_eq!(out("l = ['b', 'd']\nl = insert.sorted(l, 'c')\nprint l\nl = insert.sorted(l, 'a', 'text')\nprint l\n"), "[\"b\",\"c\",\"d\"]\n[\"a\",\"b\",\"c\",\"d\"]\n");
    assert_eq!(out("l = [10, 5]\nl = insert.sorted(l, 7, 'number.desc')\nprint l\n"), "[10,7,5]\n");
    assert_eq!(out("l = [2, 10]\nl = insert.sorted(l, 3, 'number')\nprint l\n"), "[2,3,10]\n");
    // a dynamic array stays one, and 'code' orders by character code (capitals before lower case)
    assert_eq!(out("d = 'B' : @fm : 'a'\nd = insert.sorted(d, 'C', 'code')\nprint replace(d, @fm, ',')\n"), "B,C,a\n");
    assert_eq!(fails("l = ['a']\nl = insert.sorted(l, 'b', 'nonsense')\n").code, "sys.program.invalid_order");
}

#[test]
fn sort_takes_a_named_order() {
    assert_eq!(out("print sort(['b', 'c', 'a'])\nprint sort(['b', 'c', 'a'], 'text.desc')\nprint sort([10, 9, 100], 'number')\n"), "[\"a\",\"b\",\"c\"]\n[\"c\",\"b\",\"a\"]\n[9,10,100]\n");
}

#[test]
fn insert_at_is_the_place_a_sorted_locate_gave() {
    let d = "d = 'a' : @fm : 'c' : @fm : 'e'\n";
    assert_eq!(out(&format!("{}print insert.at(d, 'd', 'code')\nprint insert.at(d, 'c', 'code')\nprint insert.at(d, 'z', 'code')\nprint insert.at(d, '0', 'code')\n", d)), "3\n2\n4\n1\n");
}

#[test]
fn min_and_max_of_an_array_and_of_numbers() {
    assert_eq!(out("a = 3 : @fm : 1 : @fm : 2\nprint min(a)\nprint max(a)\nprint min(4, 2, 8)\nprint max(4, 2, 8)\n"), "1\n3\n2\n8\n");
}

#[test]
fn replace_at_changes_one_element() {
    assert_eq!(out("d = 'a' : @fm : 'b'\nd = replace.at(d, 2, 0, 0, 'z')\nprint replace(d, @fm, ',')\n"), "a,z\n");
}

#[test]
fn between_is_inclusive_and_compares_by_kind() {
    assert_eq!(out("x = 5\nprint x between 1 and 9\nprint x between 5 and 5\nprint x between 6 and 9\nprint x not between 6 and 9\n"), "1\n1\n0\n1\n");
    // numbers as numbers: 10 is not between 2 and 9, though '10' sorts before '9' as text
    assert_eq!(out("print 10 between 2 and 9\nprint 10 between 9 and 11\n"), "0\n1\n");
    // text by the collation
    assert_eq!(out("print 'b' between 'a' and 'c'\nprint 'd' between 'a' and 'c'\n"), "1\n0\n");
    // a date against text reads the text as an ISO date
    assert_eq!(out("print today() between '2026-01-01' and '2026-12-31'\nprint today() between '2027-01-01' and '2027-12-31'\n"), "1\n0\n");
    // (batch 2c: text that is not a date is data: no test with a date is true, and the run goes on)
    assert_eq!(out("print today() between 'soon' and '2026-12-31'\n"), "0\n");
}

#[test]
fn in_tests_a_list_a_list_value_or_a_dynamic_array() {
    assert_eq!(out("x = 3\nprint x in (1, 2, 3)\nprint x in (4, 5)\nprint x not in (4, 5)\n"), "1\n0\n1\n");
    assert_eq!(out("s = 'OR'\nprint s in ('WA', 'OR')\nprint s in ('CA')\n"), "1\n0\n");
    assert_eq!(out("l = [1, 2, 3]\nprint 2 in l\nprint 9 in l\nprint 9 not in l\n"), "1\n0\n1\n");
    assert_eq!(out("d = 'a' : @fm : 'b'\nprint 'b' in d\nprint 'c' in d\n"), "1\n0\n");
    // numbers compare as numbers
    assert_eq!(out("print '2.0' in (1, 2)\n"), "1\n");
}

#[test]
fn and_or_stop_at_the_first_answer() {
    let src = "n = 0\ny = 0 and bump()\nprint n\nz = 1 or bump()\nprint n\nw = 1 and bump()\nprint n\nprint y : z : w\nend\nlocal function bump()\n   n = n + 1\n   return 1\nend\n";
    assert_eq!(out(src), "0\n0\n1\n011\n");
}

#[test]
fn call_runs_a_local_subroutine() {
    // (`add` was the second routine's name here; names stage 1 row 76 reserves it as a statement word, so it is `plus`)
    let src = "n = 0\ncall bump\ncall bump\ncall plus(n, 5)\nprint n\nend\nlocal subroutine bump\n   n += 1\n   return\nend\nlocal subroutine plus(a, k)\n   a += k\n   return\nend\n";
    assert_eq!(out(src), "7\n");
    assert!(compile_err("call add(1, 2)\nend\nlocal subroutine add(a, k)\n   return\nend\n").iter().any(|m| m.starts_with("B0229") && m.contains("add")));
}

/// The old program, written the old way, is converted and then runs: this is what `tfmd basic convert --write` is for.
#[test]
fn a_converted_old_program_runs_as_the_old_one_did() {
    let old = "k = 2\non k gosub one, two, three\ngosub total\nlocate 'b' in 'a' : @fm : 'b' setting p then crt 'found at ' : p else crt 'absent'\ns = 'abcdef'\ncrt s[2, 3] : ' ' : s[2]\nx = 7 'R#4'\ncrt x\nbegin case\n   case k = 1\n      crt 'k1'\n   case 1\n      crt 'other'\nend case\nstop\none:\n   crt 'one'\n   return\ntwo:\n   crt 'two' ;* the second\n   return\nthree:\n   crt 'three'\n   return\ntotal:\n   crt 'total ' : k\n   return\nend\n";
    assert!(!basic_check::check_source("old.bas", old, &basic_check::Options::default()).is_empty());
    let r = basic_check::convert::convert_source("old.bas", old, &basic_check::Options::default(), None);
    assert!(r.reports.is_empty(), "{:?}", r.reports);
    assert_eq!(out(&r.text), "two\ntotal 2\nfound at 2\nbcd ef\n   7\nother\n");
}
