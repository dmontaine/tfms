// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! Names stage 2 part B (rows 90-94, 104-105, 111, 116-118, 120-121 of cleanroom/shared/basic-2b2-names.md): the refusals of the old
//! file, lock, date and test forms - each an error on its line that names the new form - and the converter's rewrite of each.

use basic_check::convert::convert_source;
use basic_check::{check_source, Diagnostic, Options};
use basic_syntax::codes::Severity;

fn errs(src: &str) -> Vec<Diagnostic> {
    check_source("t.bas", src, &Options::default()).into_iter().filter(|d| d.severity == Severity::Error).collect()
}

fn says(src: &str, code: &str, line: u32, words: &[&str]) {
    let e = errs(src);
    let d = e.iter().find(|d| d.code == code && d.line == line).unwrap_or_else(|| panic!("{:?}: no {} on line {} in {:?}", src, code, line, e.iter().map(|d| format!("{}@{}: {}", d.code, d.line, d.message)).collect::<Vec<_>>()));
    for w in words {
        assert!(d.message.contains(w), "{:?}: {} does not say {:?}: {}", src, code, w, d.message);
    }
}

fn convert(src: &str) -> (String, Vec<String>) {
    let r = convert_source("t.bas", src, &Options::default(), None);
    (r.text, r.reports.iter().map(|x| format!("{} line {}: {}", x.code, x.line, x.why)).collect())
}

fn clean(text: &str) {
    let e = errs(text);
    assert!(e.is_empty(), "{:?}\n{}", e.iter().map(|d| format!("{}@{}: {}", d.code, d.line, d.message)).collect::<Vec<_>>(), text);
}

#[test]
fn row_90_open_is_refused_naming_read_and_dropped_by_the_converter() {
    says("open 'orders' to f then null else null\n", "B0258", 1, &["OPEN", "read("]);
    // the file variable becomes the file's name wherever it stood
    let (t, reports) = convert("open 'orders' to f then null else stop 'no file'\nwrite 'a' to f, '1'\nselect f\nprint exists(f, '1')\n");
    assert!(!t.contains("open") && t.contains("write 'a' to orders, '1'") && t.contains("select orders") && t.contains("has(orders, '1')"), "{}", t);
    assert!(reports.is_empty(), "{:?}\n{}", reports, t);
    clean(&t);
    // an OPEN that does something else with the file is left for a person, with the reason
    let (t, reports) = convert("open 'orders' to f then null else stop 'no file'\nx = f\nprint x\n");
    assert!(t.contains("open 'orders'"), "{}", t);
    assert!(reports.iter().any(|r| r.contains("B0258") && r.contains("used as a value")), "{:?}", reports);
    let (_, reports) = convert("name = 'orders'\nopen name to f then null else null\nprint 1\n");
    assert!(reports.iter().any(|r| r.contains("B0258")), "{:?}", reports);
}

#[test]
fn row_91_exists_is_refused_naming_has() {
    says("if exists(orders, 'A1') then print 1\n", "B0259", 1, &["EXISTS", "has"]);
    let (t, reports) = convert("if exists(orders, 'A1') then print 1\n");
    assert!(t.contains("if has(orders, 'A1') then"), "{}", t);
    assert!(reports.is_empty(), "{:?}", reports);
}

#[test]
fn row_92_read_from_is_refused_naming_read_and_has() {
    says("read x from orders, 'A1' else stop\n", "B0258", 1, &["read(", "has"]);
    says("read x from orders, 'A1' then print x else print 'no'\n", "B0258", 1, &["read(", "has", "try"]);
    // both clauses
    let (t, reports) = convert("open 'orders' to f then null else stop 'x'\nread r from f, 'A1' then print 'found' else print 'missing'\nprint r\n");
    assert!(reports.is_empty(), "{:?}\n{}", reports, t);
    assert!(t.contains("if has(orders, 'A1') then") && t.contains("r = read(orders, 'A1')") && t.contains("r = ''") && t.contains("print 'missing'") && t.contains("end if"), "{}", t);
    clean(&t);
    // an ELSE that leaves is a guard
    let (t, _) = convert("read r from orders, 'A1' else stop 'gone'\nprint r\n");
    assert!(t.contains("if not has(orders, 'A1') then") && t.contains("stop 'gone'") && t.contains("r = read(orders, 'A1')"), "{}", t);
    // a THEN only: the variable is empty when the record is not there
    let (t, _) = convert("read r from orders, 'A1' then print r\n");
    assert!(t.starts_with("r = ''\nif has(orders, 'A1') then\n   r = read(orders, 'A1')\n   print r\nend if"), "{}", t);
    // an id worked out by a call is not written twice: left for a person
    let (_, reports) = convert("read r from orders, nextid() else stop\nprint r\n");
    assert!(reports.iter().any(|r| r.contains("B0258") && r.contains("worked out")), "{:?}", reports);
}

#[test]
fn row_93_delete_else_and_write_on_error_are_refused_naming_try() {
    says("delete orders, 'A1' else print 'none'\n", "B0258", 1, &["try", "catch"]);
    says("write 'x' to orders, 'A1' on error print 'no'\n", "B0258", 1, &["try", "catch"]);
    let (t, reports) = convert("delete orders, 'A1' else print 'none'\n");
    assert!(reports.is_empty(), "{:?}", reports);
    assert!(t.starts_with("try\n   delete orders, 'A1'\ncatch 'record.missing'\n   print 'none'\nend try"), "{}", t);
    clean(&t);
    // the write's error: which errors the clause meant is for a person
    let (_, reports) = convert("write 'x' to orders, 'A1' on error print 'no'\n");
    assert!(reports.iter().any(|r| r.contains("B0258") && r.contains("catch")), "{:?}", reports);
}

#[test]
fn row_94_a_locked_clause_names_transaction() {
    says("read x from orders, 'A1' locked print 'busy'\n", "B0260", 1, &["transaction"]);
    says("readu x from orders, 'A1' locked print 'busy' then print x\n", "B0260", 1, &["transaction"]);
    // the converter does not guess what a lock held by another meant
    let (_, reports) = convert("readu x from orders, 'A1' locked print 'busy' then print x\n");
    assert!(reports.iter().any(|r| r.contains("B0260") && r.contains("LOCKED")), "{:?}", reports);
}

#[test]
fn rows_104_and_105_the_old_date_functions_and_conversions_name_the_new_ones() {
    says("x = date_add('2026-11-23', 30)\n", "B0261", 1, &["add_days"]);
    says("x = date_diff('2026-12-23', '2026-11-23')\n", "B0261", 1, &["days_between"]);
    says("x = date_format('2026-11-23', 'yyyy')\n", "B0261", 1, &["format"]);
    says("x = oconv(y, 'D4/')\n", "B0198", 1, &["format"]);
    says("x = iconv(y, 'D')\n", "B0198", 1, &["parse"]);
    let (t, reports) = convert("a = date_add('2026-11-23', 30)\nb = date_add('2026-11-23', 2, 'M')\nc = date_add('2026-11-23', 1, 'Y')\nd = date_diff(a, b)\ne = date_format(a, 'yyyy-mm-dd')\n");
    assert!(reports.is_empty(), "{:?}", reports);
    assert!(
        t.contains("a = add_days('2026-11-23', 30)") && t.contains("b = add_months('2026-11-23', 2)") && t.contains("c = add_months('2026-11-23', 1 * 12)") && t.contains("d = days_between(a, b)") && t.contains("e = format(a, 'yyyy-mm-dd')"),
        "{}",
        t
    );
    clean(&t);
    // a unit that is not a literal is for a person
    let (_, reports) = convert("u = 'M'\nx = date_add('2026-11-23', 2, u)\n");
    assert!(reports.iter().any(|r| r.contains("B0261") && r.contains("unit")), "{:?}", reports);
}

#[test]
fn row_111_is_empty_and_is_invalid_name_the_words() {
    says("x = ''\nprint is_empty(x)\n", "B0262", 2, &["is empty"]);
    says("x = parse('a', 'date')\nprint is_invalid(x)\n", "B0262", 2, &["is invalid"]);
    says("x = ''\nprint is.empty(x)\n", "B0262", 2, &["is empty"]);
    let (t, reports) = convert("x = ''\nif is_empty(x) then print 1\nprint is_invalid(x + 1)\n");
    assert!(reports.is_empty(), "{:?}", reports);
    assert!(t.contains("if (x is empty) then print 1") && t.contains("print ((x + 1) is invalid)"), "{}", t);
    clean(&t);
}

#[test]
fn row_116_the_old_transaction_and_lock_forms_name_transaction() {
    for (src, line) in [
        ("begin transaction\n   print 1\n   commit\nend transaction\n", 1),
        ("begin transaction\n   print 1\n   commit\nend transaction\n", 3),
        ("readu x from orders, 'A1' else stop\n", 1),
        ("readl x from orders, 'A1' else stop\n", 1),
        ("writeu 'x' to orders, 'A1'\n", 1),
        ("release orders, 'A1'\n", 1),
    ] {
        says(src, "B0260", line, &["transaction"]);
    }
    // a BEGIN TRANSACTION closed by its COMMIT is the block; the COMMIT goes
    let (t, reports) = convert("begin transaction\n   write 'x' to orders, 'A1'\n   commit\nend transaction\n");
    assert!(reports.is_empty(), "{:?}", reports);
    assert_eq!(t, "transaction\n   write 'x' to orders, 'A1'\nend transaction\n");
    // one that ends without a COMMIT rolled back: the converter will not turn that into a commit
    let (t, reports) = convert("begin transaction\n   write 'x' to orders, 'A1'\nend transaction\n");
    assert!(t.contains("begin transaction") && reports.iter().any(|r| r.contains("B0260") && r.contains("without a COMMIT")), "{:?}\n{}", reports, t);
    // a READU ... WRITE pair is a transaction around the pair
    let (t, reports) = convert("open 'orders' to f then null else stop 'x'\nreadu r from f, 'A1' then print r else r = ''\nwrite 'v' to f, 'A1'\nrelease f, 'A1'\nprint 'done'\n");
    assert!(reports.is_empty(), "{:?}\n{}", reports, t);
    assert!(t.contains("transaction\n") && t.contains("end transaction") && !t.contains("readu") && !t.contains("release") && t.contains("r = read(orders, 'A1')"), "{}", t);
    clean(&t);
    // a lock held over other work is for a person
    let (_, reports) = convert("readu r from orders, 'A1' else stop\ninput x\nwrite x to orders, 'A1'\n");
    assert!(reports.iter().any(|r| r.contains("B0260")), "{:?}", reports);
}

#[test]
fn rows_117_and_118_an_unclosed_transaction_and_a_bare_end_name_their_closers() {
    says("x = 1\ntransaction\n   print x\n", "B0006", 2, &["end transaction"]);
    says("x = 1\nif x = 1 then\n   print 1\nend if\nif x = 2 then\n   print 2\nend\n", "B0240", 7, &["end if"]);
}

#[test]
fn row_120_legacy_forms_is_refused_on_its_line_and_dropped() {
    says("print 1\n$legacy_forms\nprint 2\n", "B0263", 2, &["LEGACY_FORMS"]);
    says("$legacy.forms\nprint 2\n", "B0263", 1, &[]);
    let (t, reports) = convert("$legacy_forms\nprint 2\n");
    assert!(!t.to_lowercase().contains("legacy") && reports.is_empty(), "{:?}\n{}", reports, t);
}

#[test]
fn row_121_matread_names_a_list_a_collection_or_a_record_value() {
    says("matread a from orders, 'A1' else stop\n", "B0201", 1, &["record value"]);
    says("dim a(5)\n", "B0201", 1, &["list", "collection", "record value"]);
}
