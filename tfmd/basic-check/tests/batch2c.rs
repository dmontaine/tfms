// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! BASIC batch 2c, the checker and the converter: the old two-argument `count`, `rem`, backslash strings, one spelling
//! for a name, `true` and `false` as constants (and as parameter defaults), and the reports for code whose meaning changed.

use basic_check::convert::convert_source;
use basic_check::*;
use basic_syntax::codes::Severity;

fn errors(src: &str) -> Vec<Diagnostic> {
    check_source("t.bas", src, &Options::default()).into_iter().filter(|d| d.severity == Severity::Error).collect()
}

fn codes(src: &str) -> Vec<&'static str> {
    errors(src).iter().map(|d| d.code).collect()
}

fn convert(src: &str) -> (String, basic_check::convert::FileResult) {
    let r = convert_source("t.bas", src, &Options::default(), None);
    (r.text.clone(), r)
}

#[test]
fn the_two_argument_count_is_an_error_naming_occurrences_and_the_converter_rewrites_it() {
    assert!(codes("x = count('a,b,c', ',')\nprint x\n").contains(&"B0208"));
    // the new form: the second argument is a mark constant
    assert!(errors("x = 'a' : vm : 'b'\nprint count(x, vm)\nprint count(x)\n").is_empty());
    // an old program: count(rec<2>, @vm) was the number of marks; occurrences(...) is exactly that
    let (t, r) = convert("x = 'a' : @vm : 'b'\nprint count(x, @vm)\nprint count('banana', 'a')\n");
    assert!(t.contains("print occurrences(x, vm)") && t.contains("print occurrences('banana', 'a')"), "{}", t);
    assert!(errors(&t).is_empty(), "{:?}", codes(&t));
    assert!(r.edits.iter().filter(|e| e.code == "B0208").count() == 2, "{:?}", r.edits);
    // converting again changes nothing: the new count(x, vm) is not rewritten
    let (t2, _) = convert("x = 'a' : vm : 'b'\nprint count(x, vm)\n");
    assert!(t2.contains("print count(x, vm)"), "{}", t2);
}

#[test]
fn rem_is_removed_and_the_converter_lists_a_negative_operand() {
    assert!(codes("print rem(7, 3)\n").contains(&"B0189"));
    let (t, r) = convert("print rem(7, 3)\nprint mod(-7, 3)\nx = 5\nprint mod(x, 3)\n");
    assert!(t.contains("print mod(7, 3)"), "{}", t);
    let signs: Vec<_> = r.reports.iter().filter(|x| x.kind == "mod / rem sign").collect();
    assert_eq!(signs.len(), 1, "{:?}", r.reports);
    assert!(signs[0].why.contains("sign of the divisor"));
}

#[test]
fn a_string_in_backslashes_is_an_error_and_is_rewritten_with_quotes() {
    assert!(codes("x = \\abc\\\nprint x\n").contains(&"B0210"));
    let (t, _) = convert("x = \\abc\\\ny = \\it's\\\nz = \\say 'a' \"b\"\\\nprint x : y : z\n");
    assert!(t.contains("x = 'abc'"), "{}", t);
    assert!(t.contains("y = \"it's\""), "{}", t);
    assert!(t.contains("z = 'say ''a'' \"b\"'"), "{}", t);
    assert!(errors(&t).is_empty(), "{:?}", codes(&t));
    // a doubled quote is fine and means one quote
    assert!(errors("x = 'O''Brien'\nprint x\n").is_empty());
}

#[test]
fn a_name_written_two_ways_is_an_error_and_is_rewritten_to_lower_case() {
    assert!(codes("total = 1\nTotal = total + 1\nprint TOTAL\n").contains(&"B0209"));
    // one spelling, whatever its case, is fine (the formatter writes lower case)
    assert!(!codes("TOTAL = 1\nprint TOTAL\n").contains(&"B0209"));
    let (t, r) = convert("Total = 1\ntotal = Total + 1\nprint TOTAL\n");
    assert!(t.contains("total = 1") && t.contains("print total"), "{}", t);
    assert!(r.edits.iter().any(|e| e.code == "B0209"));
    // a keyword in two cases is not a name of the program
    assert!(!codes("PRINT 1\nprint 2\n").contains(&"B0209"));
}

#[test]
fn true_and_false_are_constants_and_the_at_forms_are_rewritten() {
    // false is a legal parameter default (it was B0166)
    assert!(errors("subroutine ship(id, insured = false, express = true)\nprint id\nreturn\nend\n").is_empty());
    assert!(codes("subroutine ship(id, insured = @false)\nprint id\nreturn\nend\n").contains(&"B0203"));
    let (t, _) = convert("ok = @true\nno = @false\nprint ok : no\n");
    // (`no` is a word of the language now: the converter writes `no_` as it writes the constant)
    assert!(t.contains("ok = true") && t.contains("no_ = false"), "{}", t);
    // they cannot be assigned
    assert!(codes("true = 1\nprint true\n").contains(&"B0206"));
}

#[test]
fn old_code_whose_meaning_changed_is_listed_not_rewritten() {
    let (t, r) = convert("precision 2\nx = 22 / 7\nif 'apple' > 'Zebra' then print 1\nc = collection { userName: 1 }\nprint c{'username'}\n");
    assert!(t.contains("precision 2") && t.contains("userName: 1"), "{}", t);
    let kinds: Vec<&str> = r.reports.iter().map(|x| x.kind.as_str()).collect();
    assert!(kinds.contains(&"PRECISION"), "{:?}", kinds);
    assert!(kinds.contains(&"text order"), "{:?}", kinds);
    assert!(kinds.contains(&"collection key case"), "{:?}", kinds);
}
