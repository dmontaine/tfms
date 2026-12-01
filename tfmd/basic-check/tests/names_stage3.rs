// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! Names stage 3 (rows 122-143 of cleanroom/shared/basic-2b2-names.md): loops over data, the two shapes over rows, the quantifiers,
//! what a `where` may hold and the refusals that say what to write instead.

use basic_check::{check_source, Catalog, Diagnostic, Options};
use basic_syntax::codes::Severity;

const CATALOG: &str = r#"{"time_zone":"UTC","files":[
 {"name":"customers","fields":[{"name":"name","position":1,"type":"text","shape":"single"}],"relationships":[],"groups":[],"reverse_relationships":[]},
 {"name":"orders","fields":[
   {"name":"odate","position":1,"type":"date","shape":"single"},
   {"name":"amount","position":2,"type":"number(2)","shape":"single"},
   {"name":"status","position":3,"type":"text","shape":"single"},
   {"name":"customer","position":4,"type":"ref","shape":"single","ref":{"file":"customers"}},
   {"name":"product","position":5,"type":"text","shape":"multi","group":"lines"},
   {"name":"qty","position":6,"type":"integer","shape":"multi","group":"lines"},
   {"name":"price","position":7,"type":"number(2)","shape":"multi","group":"lines"},
   {"name":"tags","position":8,"type":"text","shape":"multi"}],
  "relationships":[{"name":"customer"}],"groups":[{"name":"lines","members":["product","qty","price"]}],"reverse_relationships":[]}]}"#;

fn catalog() -> Catalog {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("tfmd-names3-{}-{}", std::process::id(), n));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("catalog.json");
    std::fs::write(&p, CATALOG).unwrap();
    let c = Catalog::load(&p).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    c
}

fn errs(src: &str) -> Vec<Diagnostic> {
    let o = Options { catalog: Some(catalog()), ..Default::default() };
    check_source("t.bas", src, &o).into_iter().filter(|d| d.severity == Severity::Error).collect()
}

fn errs_no_catalog(src: &str) -> Vec<Diagnostic> {
    check_source("t.bas", src, &Options::default()).into_iter().filter(|d| d.severity == Severity::Error).collect()
}

fn texts(e: &[Diagnostic]) -> Vec<String> {
    e.iter().map(|d| format!("{}: {}", d.code, d.message)).collect()
}

fn said(src: &str, words: &[&str]) {
    let e = errs(src);
    let all = texts(&e);
    assert!(!e.is_empty(), "no error for {:?}", src);
    for w in words {
        assert!(all.iter().any(|m| m.contains(w)), "{:?}: no message holds {:?}: {:?}", src, w, all);
    }
}

fn clean(src: &str) {
    let e = errs(src);
    assert!(e.is_empty(), "{:?} should be clean: {:?}", src, texts(&e));
}

#[test]
fn the_programs_of_the_names_table_are_clean() {
    clean("limit = 80\nfor each order in orders where order.amount > limit by order.odate desc\n   print order.id\nnext order\nend\n");
    clean("ids = select(order in orders where order.status = 'OPEN')\nfor each id in ids\n   print id\nnext id\nend\n");
    clean("o = read(orders, 'O1')\nprint count(line in o.lines where line.qty > 3)\nprint sum(line.qty * line.price for line in o.lines where line.qty > 1)\nend\n");
    clean("o = read(orders, 'O1')\nprint any(line.qty > 9 for line in o.lines)\nprint every(line.qty > 0 for line in o.lines)\nprint no(line.qty = 0 for line in o.lines)\nend\n");
    clean("o = read(orders, 'O1')\nif any o.tags = 'red' then print 'red'\nif every o.lines.qty > 0 then print 'ok'\nif no o.lines.qty > 9 then print 'small'\nend\n");
    clean("o = read(orders, 'O1')\nfor each tag in o.tags\n   print tag\nnext tag\nfor each line in o.lines\n   print line.qty\nnext line\nend\n");
    clean("for each order in orders where order.status like 'O%' and order.status matches regex '^[A-Z]+$' and starts_with(order.status, 'O') and order.tags is empty\n   print order.id\nnext order\nend\n");
}

#[test]
fn row_128_any_and_every_over_a_filter_shape_are_refused_naming_the_value_form() {
    for w in ["any", "every", "no"] {
        said(&format!("o = read(orders, 'O1')\nprint {}(line in o.lines where line.qty > 3)\nend\n", w), &["B0230", "for", w]);
    }
    let e = errs("o = read(orders, 'O1')\nprint any(line in o.lines where line.qty > 3)\nend\n");
    assert!(e.iter().any(|d| d.line == 2 && d.code == "B0230"), "{:?}", texts(&e));
}

#[test]
fn row_128_the_other_shapes_say_theirs() {
    said("o = read(orders, 'O1')\nprint count(line.qty for line in o.lines)\nend\n", &["B0230", "filter shape"]);
    said("o = read(orders, 'O1')\nprint sum(line in o.lines where line.qty > 1)\nend\n", &["B0230", "value shape"]);
}

#[test]
fn row_129_for_each_inside_the_brackets_is_for() {
    let e = errs_no_catalog("o = [1, 2]\nprint sum(x for each x in o)\nend\n");
    let all = texts(&e);
    assert!(all.iter().any(|m| m.starts_with("B0231") && m.contains("for") && m.contains("each")), "{:?}", all);
}

#[test]
fn row_130_a_binding_that_shadows_a_variable_names_it_and_shadow() {
    said("line = 5\no = read(orders, 'O1')\nprint count(line in o.lines)\nend\n", &["B0232", "LINE", "shadow"]);
    // a name the program uses as a loop variable, a parameter, an enclosing binding
    said("o = read(orders, 'O1')\nfor each line in o.lines\n   print count(line in o.lines)\nnext line\nend\n", &["shadow"]);
    said("o = read(orders, 'O1')\nprint any(any(x > 1 for x in o.lines.qty) for x in o.lines)\nend\n", &["shadow"]);
    // two brackets that use the same name one after the other are fine
    clean("o = read(orders, 'O1')\nprint count(line in o.lines)\nprint count(line in o.lines where line.qty > 1)\nend\n");
}

#[test]
fn row_132_a_bare_list_or_column_comparison_names_any() {
    said("o = read(orders, 'O1')\nif o.tags = 'red' then print 1\nend\n", &["any"]);
    said("o = read(orders, 'O1')\nif o.lines.qty > 5 then print 1\nend\n", &["any"]);
    said("for each order in orders where order.tags = 'red'\n   print order.id\nnext order\nend\n", &["any"]);
    said("for each order in orders where order.lines.qty > 5\n   print order.id\nnext order\nend\n", &["any", "every"]);
}

#[test]
fn row_134_a_bare_matches_names_matches_regex() {
    let e = errs_no_catalog("x = 'abc'\nif x matches '3A' then print 1\nend\n");
    let all = texts(&e);
    assert!(all.iter().any(|m| m.starts_with("B0233") && m.contains("matches regex")), "{:?}", all);
    clean("x = 'abc'\nif x matches regex 'a+' then print 1\nend\n");
}

#[test]
fn row_134_the_old_match_spelling_is_two_findings() {
    // (replaces the `match` row of batch2a.rs `REMOVED`: the spelling is still B0177 naming `matches`, and `matches` is B0233)
    let e = errs_no_catalog("s = 'abc'\nif s match '3A' then print 1\nend\n");
    let all = texts(&e);
    assert!(all.iter().any(|m| m.starts_with("B0177") && m.contains("`matches`")), "{:?}", all);
    assert!(all.iter().any(|m| m.starts_with("B0233") && m.contains("matches regex")), "{:?}", all);
}

#[test]
fn row_135_a_bare_name_that_is_a_field_names_the_loops_record() {
    let e = errs("for each order in orders where status = 'OPEN'\n   print order.id\nnext order\nend\n");
    let all = texts(&e);
    assert!(all.iter().any(|m| m.contains("STATUS") && m.contains("order.status")), "{:?}", all);
    // said once
    assert_eq!(e.iter().filter(|d| d.code == "B0111").count(), 1, "{:?}", all);
    // a name that is no field either: the plain unknown-name error
    let e = errs_no_catalog("for each order in orders where nothing = 'OPEN'\n   print order.id\nnext order\nend\n");
    assert!(texts(&e).iter().any(|m| m.contains("NOTHING")), "{:?}", texts(&e));
}

#[test]
fn row_136_a_function_that_is_not_safe_names_safe() {
    said("for each order in orders where order.odate < today()\n   print order.id\nnext order\nend\n", &["B0234", "safe"]);
    said("for each order in orders where read(orders, 'O1').amount > 1\n   print order.id\nnext order\nend\n", &["safe"]);
    clean("for each order in orders where upcase(order.status) = 'OPEN' and len(order.status) > 2\n   print order.id\nnext order\nend\n");
    // a function of the program that is declared safe may be called
    clean("for each order in orders where big(order.amount)\n   print order.id\nnext order\nend\nsafe function big(x)\n   return x > 100\nend function\n");
    said("for each order in orders where big(order.amount)\n   print order.id\nnext order\nend\nlocal function big(x)\n   return x > 100\nend\n", &["safe"]);
}

#[test]
fn row_137_assigning_the_loop_variable_or_removing_from_what_is_walked_is_refused() {
    let e = errs_no_catalog("for each x in [1, 2]\n   x = 5\nnext x\nend\n");
    assert!(texts(&e).iter().any(|m| m.starts_with("B0235") && m.contains("select first, then remove")), "{:?}", texts(&e));
    let e = errs("o = read(orders, 'O1')\nfor each line in o.lines\n   remove o.lines[1]\nnext line\nend\n");
    assert!(e.iter().any(|d| d.code == "B0235" && d.line == 3 && d.message.contains("select first, then remove")), "{:?}", texts(&e));
    // removing from something else, and assigning another variable, are fine
    clean("o = read(orders, 'O1')\np = read(orders, 'O2')\nfor each line in o.lines\n   remove p.lines[1]\n   n = 1\nnext line\nprint n\nend\n");
}

#[test]
fn rows_138_and_139_numbered_lists_name_for_each_and_a_saved_query() {
    let e = errs_no_catalog("readnext id from 2 else null\nprint id\nend\n");
    assert!(texts(&e).iter().any(|m| m.starts_with("B0236") && m.contains("for each")), "{:?}", texts(&e));
    let e = errs_no_catalog("select f to 2\nend\n");
    assert!(texts(&e).iter().any(|m| m.starts_with("B0236") && m.contains("for each")), "{:?}", texts(&e));
    let e = errs_no_catalog("getlist 'x' to 2 else null\nend\n");
    assert!(texts(&e).iter().any(|m| m.starts_with("B0238") && m.contains("query")), "{:?}", texts(&e));
    let e = errs_no_catalog("savelist 'x' from 2 else null\nend\n");
    assert!(texts(&e).iter().any(|m| m.starts_with("B0238") && m.contains("query")), "{:?}", texts(&e));
}

#[test]
fn a_quantifier_takes_one_comparison() {
    let e = errs_no_catalog("x = ['a']\nif any x then print 1\nend\n");
    assert!(texts(&e).iter().any(|m| m.starts_with("B0237")), "{:?}", texts(&e));
}

#[test]
fn the_file_of_a_loop_must_be_in_the_catalog() {
    said("for each o in ordres\n   print o.id\nnext o\nend\n", &["ordres", "orders"]);
    said("print count(o in ordres where o.id = '1')\nend\n", &["ordres"]);
    // a variable the program gave a value is not looked up in the catalog
    clean("ids = ['a']\nfor each id in ids\n   print id\nnext id\nend\n");
}

#[test]
fn the_loop_variable_is_a_record_of_its_file_so_a_wrong_field_is_found() {
    said("for each order in orders\n   print order.statuss\nnext order\nend\n", &["status"]);
    said("o = read(orders, 'O1')\nfor each line in o.lines\n   print line.qtty\nnext line\nend\n", &["qty"]);
    said("o = read(orders, 'O1')\nprint count(line in o.lines where line.qtty > 1)\nend\n", &["qty"]);
}

#[test]
fn the_new_forms_format_as_written() {
    let src = "for each order in orders where order.amount > 80 by order.odate desc, order.id\n   print order.id\nnext order\nprint sum(line.qty * 2 for line in o.lines where line.qty > 1)\nprint count(line in o.lines)\nif any o.tags = 'red' then print 1\nx = a like 'A%'\nx = a not matches regex 'b'\n";
    let out = basic_check::format_source("t.bas", src).expect("formats");
    assert_eq!(out, src, "{}", out);
    let again = basic_check::format_source("t.bas", &out).expect("formats");
    assert_eq!(again, out);
}
