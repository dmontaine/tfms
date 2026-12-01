// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! BASIC batch 2c at run time: one comparison, the full decimal, names and quotes, counting, empty and null, `mod`, and
//! the boolean constants.  Expected outputs are written by hand.
mod common;
use common::*;

#[test]
fn one_comparison_orders_text_by_the_collation_for_every_operator() {
    // 'apple' < 'Zebra' by the collation, and between agrees with the operators (they used to disagree)
    let src = "print 'apple' < 'Zebra'\nprint 'apple' > 'Zebra'\nprint 'apple' between 'M' and 'Z'\nprint 'Nancy' between 'M' and 'Z'\n\
               print 'a' < 'B'\nprint 'a' < 'A'\nprint 'b' in ('a', 'b')\n";
    assert_eq!(out(src), "1\n0\n0\n1\n1\n1\n1\n");
}

#[test]
fn text_is_compared_in_nfc_and_numbers_as_numbers() {
    // an e with an accent as one character and as two is the same text everywhere
    let src = "a = 'caf\u{e9}'\nb = 'cafe\u{301}'\nprint a = b\nprint a <> b\nprint a in (b, 'x')\nprint a between b and b\n\
               l = 'x' : fm : a\nprint find(l, b)\nbegin case b\n   case 'caf\u{e9}'\n      print 'case same'\n   case else\n      print 'case differs'\nend case\n\
               print '10' < '9'\nprint 10 = '10.0'\nprint 'x' : fm : 'y' = 'xy'\n";
    assert_eq!(out(src), "1\n0\n1\n1\n2\ncase same\n0\n1\n0\n");
}

#[test]
fn find_splits_a_dynamic_array_as_in_does() {
    let src = "l = 'a' : fm : 'B' : vm : 'c'\nprint find(l, 'c')\nprint find(l, 'B')\nprint find(l, 'z')\nprint 'c' in l\n\
               print find('p' : vm : 'q', 'q', vm)\nprint find('p' : fm : 'q', 'q', vm)\nprint find(['x', 'y'], 'y')\n";
    assert_eq!(out(src), "3\n2\n0\n1\n2\n0\n2\n");
}

#[test]
fn sorting_by_text_uses_the_same_collation() {
    assert_eq!(out("l = sort('b' : fm : 'B' : fm : 'a' : fm : 'A')\nprint replace(l, fm, ',')\n"), "a,A,b,B\n");
}

#[test]
fn arithmetic_keeps_the_full_decimal_and_precision_is_for_showing() {
    let src = "print (1 / 3) * 3\nprint 22 / 7 * 7\nprint 22 / 7\nprint (1 / 3) = 0.333333\nx = 1 / 3\ny = x * 3\nprint y = 1\nprint x\n\
               print 1 / 3 + 1 / 3 + 1 / 3\nprint 0.1 + 0.2 = 0.3\nprint 'x=' : (2 / 3)\nprint round(2 / 3, 2)\nprint format(1 / 3, decimals = 2)\n\
               c = collection { v: 1 / 3 }\nprint c{'v'}\nprint 10 / 4\nprint 1 / 3 > 0.3333\n";
    assert_eq!(out(src), "1\n22\n3.142857\n0\n1\n0.333333\n1\n1\nx=0.666667\n0.67\n0.33\n0.333333\n2.5\n1\n");
}

#[test]
fn precision_sets_the_places_shown_not_the_places_kept() {
    let src = "precision 2\nprint 1 / 3\nprint (1 / 3) * 3\nprint 2 / 3 : ' ' : 1 / 7\nprecision 8\nprint 1 / 3\n";
    assert_eq!(out(src), "0.33\n1\n0.67 0.14\n0.33333333\n");
}

#[test]
fn a_doubled_quote_is_a_quote_and_a_bare_key_keeps_its_case() {
    assert_eq!(out("print 'O''Brien'\nprint \"say \"\"hi\"\"\"\nprint len('''')\n"), "O'Brien\nsay \"hi\"\n1\n");
    let src = "c = collection { userName: 1, plain: 2 }\nprint c{'userName'}\nprint has(c, 'userName')\nprint has(c, 'username')\nprint c{'plain'}\n";
    assert_eq!(out(src), "1\n1\n0\n2\n");
}

#[test]
fn case_twins_are_refused_when_the_program_is_compiled() {
    let e = compile_err("total = 1\nTotal = 2\nprint total\n");
    assert!(e.iter().any(|m| m.starts_with("B0209")), "{:?}", e);
}

#[test]
fn count_counts_elements_and_occurrences_counts_parts() {
    let src = "x = 'a' : vm : 'b' : vm : 'c'\nprint count(x, vm)\nprint count(x)\nprint count('', vm)\nprint occurrences(x, vm)\nprint occurrences('banana', 'a')\n\
               print count(['a', 'b'])\nc = collection { a: 1, b: 2, c: 3 }\nprint count(c)\nprint count('a' : fm : 'b' : vm : 'c', fm)\nprint count('one')\n";
    assert_eq!(out(src), "3\n3\n0\n2\n3\n2\n3\n2\n1\n");
    // the old meaning is a compile error that names the replacement
    let e = compile_err("print count('banana', 'a')\n");
    assert!(e.iter().any(|m| m.starts_with("B0208") && m.contains("occurrences")), "{:?}", e);
}

#[test]
fn empty_is_not_zero_and_is_asked_with_is_empty() {
    let src = "print '' = 0\nprint is_empty('')\nprint is_empty('x')\nprint is_empty(0)\nprint num('')\nprint num('0')\nprint '' = ''\nprint '' < 'a'\n";
    assert_eq!(out(src), "0\n1\n0\n0\n0\n1\n1\n1\n");
}

#[test]
fn mod_takes_the_sign_of_the_divisor() {
    let src = "print mod(-7, 3)\nprint mod(7, -3)\nprint mod(-7, -3)\nprint mod(7, 3)\nprint mod(-6, 3)\nprint mod(5.5, 2)\nprint mod(-5.5, 2)\n";
    assert_eq!(out(src), "2\n-2\n-1\n1\n0\n1.5\n0.5\n");
    let e = compile_err("print rem(7, 3)\n");
    assert!(e.iter().any(|m| m.starts_with("B0189")), "{:?}", e);
}

#[test]
fn true_and_false_are_boolean_constants_a_collection_holds_as_json() {
    let src = "c = collection { ok: true, no: false, n: 1 }\nprint c\nx = true\nc{'x'} = x\nc{'y'} = false\nprint c{'x'}\nprint c\nprint x : false\n\
               if x then print 'yes'\nif not false then print 'not false'\nl = [true, 0]\nprint l\nlocal b as boolean = 1\nd = collection {}\nd{'b'} = b\nprint d\n";
    assert_eq!(
        out(src),
        "{\"ok\":true,\"no\":false,\"n\":1}\n1\n{\"ok\":true,\"no\":false,\"n\":1,\"x\":true,\"y\":false}\n10\nyes\nnot false\n[true,0]\n{\"b\":true}\n"
    );
}

#[test]
fn false_is_a_parameter_default_and_the_at_forms_are_gone() {
    let src = "call ship('A1')\ncall ship('A2', insured = true)\nend\nlocal subroutine ship(id, insured = false)\n   print id : ' ' : insured\n   return\nend\n";
    assert_eq!(out(src), "A1 0\nA2 1\n");
    let e = compile_err("x = @true\nprint x\n");
    assert!(e.iter().any(|m| m.starts_with("B0203")), "{:?}", e);
}

#[test]
fn json_null_stays_distinct_from_the_empty_text_through_a_round_trip() {
    let src = "d = jparse('{\"a\":true,\"b\":null,\"c\":\"\"}')\nprint is_null(d{'b'})\nprint is_null(d{'c'})\nprint is_empty(d{'b'})\nprint d{'b'} = ''\n\
               e = collection {}\ne{'a'} = d{'a'}\ne{'b'} = d{'b'}\ne{'c'} = d{'c'}\nprint e\nl = jparse('[null, 1]')\nprint count(l)\n";
    // (a null matches no test, `= ''` included: it is data that is not there)
    assert_eq!(out(src), "1\n0\n1\n0\n{\"a\":true,\"b\":null,\"c\":\"\"}\n2\n");
}

#[test]
fn bad_data_gives_invalid_and_the_run_goes_on() {
    // a null in arithmetic is data: the result is Invalid, original '', and nothing stops
    let src = "c = jparse('{\"a\": null}')\ny = c{'a'} + 1\nprint is_invalid(y)\nprint '[':original(y):']'\nprint y = 1\nz = -c{'a'}\nprint is_invalid(z)\nprint 'went on'\n";
    let r = run(src);
    assert!(matches!(r.result, Ok(basic_vm::Outcome::Finished)), "{:?}", r.result);
    assert_eq!(r.out, "1\n[]\n0\n1\nwent on\n");
    assert_eq!(r.vm.invalid_counts().made, 2);
    // untyped text that is not a date, against a date: every test is false, nothing stops
    let src = "d = parse('2026-04-01', 'date')\nt = 'not a date'\nprint t < d\nprint t = d\nprint t <> d\nprint t >= d\nprint t between d and d\nprint t in (d, d)\nprint find(t : fm : t, d)\n";
    assert_eq!(out(src), "0\n0\n0\n0\n0\n0\n0\n");
    // a plain number against a date is still a mistake of the program
    assert_eq!(fails("d = parse('2026-04-01', 'date')\nprint 5 < d\n").code, "value.wrong_kind");
}
