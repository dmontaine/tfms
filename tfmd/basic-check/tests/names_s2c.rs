// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! BASIC 2b part 2, the current language for EVERY program (30 Nov 2026): a program the checker is given is read in the current
//! language whatever forms it happens to contain.  Each program here is three to ten lines, checked against the catalog, and none
//! shows a "new form" that would have made the old reading let go (no `end if`, no `..`).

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
   {"name":"tags","position":8,"type":"text","shape":"multi"}],
  "relationships":[{"name":"customer"}],"groups":[{"name":"lines","members":["product","qty"]}],"reverse_relationships":[]},
 {"name":"scratch","fields":[],"relationships":[],"groups":[],"reverse_relationships":[]}]}"#;

fn catalog() -> Catalog {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("tfmd-s2c-{}-{}", std::process::id(), n));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("catalog.json");
    std::fs::write(&p, CATALOG).unwrap();
    let c = Catalog::load(&p).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    c
}

fn all(src: &str) -> Vec<Diagnostic> {
    let o = Options { catalog: Some(catalog()), ..Default::default() };
    check_source("t.bas", src, &o)
}

fn show(v: &[Diagnostic]) -> Vec<String> {
    v.iter().map(|d| format!("{} {:?}: {}", d.code, d.severity, d.message)).collect()
}

/// The program is refused (an error) and some message holds every word.
fn refused(src: &str, words: &[&str]) {
    let v = all(src);
    let errs: Vec<String> = show(&v.iter().filter(|d| d.severity == Severity::Error).cloned().collect::<Vec<_>>());
    assert!(!errs.is_empty(), "no error for {:?}: {:?}", src, show(&v));
    for w in words {
        assert!(errs.iter().any(|m| m.contains(w)), "{:?}: no error holds {:?}: {:?}", src, w, errs);
    }
}

/// No finding at all (any severity) except those of the codes in `except`.
fn silent(src: &str) {
    let v = all(src);
    assert!(v.is_empty(), "{:?} should be silent: {:?}", src, show(&v));
}

#[test]
fn no_final_end_is_asked_of_a_current_program() {
    silent("print 'hello'\n");
    silent("x = 1\nprint x\n");
}

#[test]
fn row_2_write_of_a_new_record_needs_an_id() {
    refused("order = new(orders)\norder.status = 'OPEN'\nwrite order\n", &["write order to"]);
}

#[test]
fn row_3_removing_a_row_inside_its_own_walk() {
    refused("order = read(orders, 'O1')\nfor each line in order.lines\n  remove order.lines[1]\nnext line\nwrite order\n", &["select"]);
}

#[test]
fn row_4_the_for_each_variable_is_not_assigned() {
    refused("order = read(orders, 'O1')\nfor each line in order.lines\n  line = 5\nnext line\n", &["LINE", "for each"]);
}

#[test]
fn row_6_rollback_outside_a_transaction() {
    refused("print 1\nrollback\n", &["transaction"]);
}

#[test]
fn row_7_every_bare_end_names_what_it_closes() {
    refused("x = 1\nif x = 1 then\n  print x\nend\n", &["end if"]);
    refused("x = 1\nbegin case\n  case x = 1\n    print x\nend\n", &["end case"]);
    refused("x = 1\nif x = 1 then\n  print x\nelse\n  print 2\nend\n", &["end if"]);
    refused("try\n  print 1\ncatch\n  print 2\nend\n", &["end try"]);
}

#[test]
fn row_8_a_sentence_built_into_a_variable_first() {
    let src = "f = 'orders'\ns = $'LIST {f}'\nexecute s\n";
    let o = Options { catalog: Some(catalog()), api_reachable: true, ..Default::default() };
    let v = check_source("t.bas", src, &o);
    assert!(v.iter().any(|d| d.code == "B0141" && d.message.contains("built-up text")), "{:?}", show(&v));
}

#[test]
fn row_9_add_and_remove_are_statements() {
    silent("parts = ['bar']\nadd parts, 'saddle'\nprint parts..count\n");
    silent("order = read(orders, 'O1')\nremove order.lines[1]\nadd order.tags, 'red'\nwrite order\n");
    silent("parts = []\nadd parts, 'saddle'\nprint parts..count\n");
}

#[test]
fn row_10_a_field_and_a_function_of_one_name_need_no_warning() {
    silent("order = read(orders, 'O1')\nprint order.status\n");
    silent("function status(o)\n  return o.status\nend function\norder = read(orders, 'O1')\nprint order..status\n");
}

#[test]
fn row_11_a_subroutine_closed_the_old_way() {
    refused("subroutine show_it(x)\n  print x\n  return\nend\ncall show_it(1)\n", &["end subroutine"]);
}

#[test]
fn row_12_a_list_position_in_braces() {
    refused("l = ['a', 'b']\nprint l{2}\n", &["l[2]"]);
    // a record's computed name stays
    silent("order = read(orders, 'O1')\nf = 'status'\nprint order{f}\n");
}

#[test]
fn row_13_legacy_forms_is_refused() {
    refused("$legacy_forms\nprint 1\n", &["LEGACY_FORMS"]);
}
