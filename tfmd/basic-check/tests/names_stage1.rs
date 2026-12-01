// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! Names stage 1 (rows 32-78 of cleanroom/shared/basic-2b2-names.md): the dot for data, `..` for a function of a value, the
//! kinds the catalog gives, the refusals that say what to write instead.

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
    // one directory for each call: the tests run side by side
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("tfmd-names1-{}-{}", std::process::id(), n));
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

fn said(src: &str, words: &[&str]) {
    let e = errs(src);
    let all: Vec<String> = e.iter().map(|d| format!("{}: {}", d.code, d.message)).collect();
    assert!(!e.is_empty(), "no error for {:?}", src);
    for w in words {
        assert!(all.iter().any(|m| m.contains(w)), "{:?}: no message holds {:?}: {:?}", src, w, all);
    }
}

fn clean(src: &str) {
    let e = errs(src);
    assert!(e.is_empty(), "{:?} should be clean: {:?}", src, e.iter().map(|d| format!("{}: {}", d.code, d.message)).collect::<Vec<_>>());
}

const HEAD: &str = "order = read(orders, 'O1')\n";

#[test]
fn a_program_of_names_and_members_is_clean() {
    clean(&format!(
        "{}print order.amount\nprint order.customer.name\nprint order.lines..count\nprint order.lines[1].qty\nprint sum(order.lines.qty)\nd = order.odate\nprint d..year\nprint d..add_days(30)..format('date.iso')\nprint add_days(d, 30)\nprint order.tags..count\nprint order.id\nend\n",
        HEAD
    ));
}

#[test]
fn row_38_a_dot_on_a_value_that_holds_no_data_names_the_two_dot_form() {
    said("d = today()\nprint d.year\nend\n", &["d..year"]);
    said(&format!("{}print order.odate.year\nend\n", HEAD), &["order.odate..year"]);
    // the fix writes `..`
    let e = errs("d = today()\nprint d.year\nend\n");
    let f = e[0].fix.as_ref().expect("a fix");
    assert_eq!(f.edits[0].replacement, "..");
}

#[test]
fn row_39_the_two_dots_never_reach_data() {
    said(&format!("{}print order..amount\nend\n", HEAD), &["order.amount"]);
    said(&format!("{}print order..id\nend\n", HEAD), &["order.id"]);
}

#[test]
fn rows_40_41_a_function_after_a_dot() {
    said(&format!("{}print order.lines.count\nend\n", HEAD), &["..count"]);
    said("d = today()\nprint d.add_days(30)\nend\n", &["..add_days"]);
}

#[test]
fn rows_37_42_43_47_the_members() {
    said("s = 'abc'\nprint s..len()\nend\n", &["s..len", "brackets"]);
    said(&format!("{}print order.odate..ad(30)\nend\n", HEAD), &["add_days"]);
    said("parts = ['a']\nparts..add('x')\nend\n", &["add", "statement"]);
    said("print 100..x\nend\n", &["x(100)"]);
}

#[test]
fn row_45_the_member_binds_tighter_than_minus() {
    // `-x..abs` is -(x..abs): the tree has the minus outside
    let p = basic_syntax::parse("x = -5\nprint -x..abs\nend\n");
    assert!(p.errors.is_empty(), "{:?}", p.errors);
    let text = basic_syntax::format_program(&p.program);
    assert!(text.contains("print -x..abs"), "{}", text);
}

#[test]
fn row_48_a_name_with_a_dot_made_by_assignment_is_refused() {
    let e = errs_no_catalog("total.cost = 1\nprint total.cost\nend\n");
    assert!(e.iter().any(|d| d.code == "B0207" && d.message.contains("total_cost")), "{:?}", e.iter().map(|d| &d.message).collect::<Vec<_>>());
    // and a declared one
    let e = errs_no_catalog("const a.b = 1\nprint 1\nend\n");
    assert!(e.iter().any(|d| d.code == "B0207"), "{:?}", e.iter().map(|d| &d.message).collect::<Vec<_>>());
    // a member of a value the program gave a whole value is fine
    assert!(errs_no_catalog("cfg = { size: 3 }\nprint cfg.size\nend\n").is_empty());
    assert!(errs_no_catalog("print session.user\nend\n").is_empty());
}

#[test]
fn rows_54_55_the_catalog_names_are_checked_with_the_nearest() {
    said("order = read(ordrs, 'O1')\nprint order.id\nend\n", &["orders"]);
    said(&format!("{}print order.amout\nend\n", HEAD), &["amount"]);
    said(&format!("{}order.statsu = 'x'\nend\n", HEAD), &["status"]);
    said(&format!("{}print order.customer.nme\nend\n", HEAD), &["name"]);
    // ignoring case
    clean("order = read(ORDERS, 'O1')\nprint order.AMOUNT\nprint ORDER.Status\nend\n");
}

#[test]
fn row_56_a_described_file_is_read_by_name_not_by_number() {
    said(&format!("{}print order<3>\nend\n", HEAD), &["status"]);
    // an undescribed file stays positional
    clean("r = read(scratch, 'S1')\nprint r<1>:' ':r<2>\nend\n");
}

#[test]
fn rows_58_59_60_61_kinds_that_do_not_mix() {
    said(&format!("{}print order.odate + 30\nend\n", HEAD), &["add_days"]);
    said(&format!("{}if order.odate > 20000 then print 1\nend\n", HEAD), &["date", "literal"]);
    said(&format!("{}if order.status in [1, 2] then print 1\nend\n", HEAD), &["in", "kind"]);
    said(&format!("{}if order.amount between 'a' and 'z' then print 1\nend\n", HEAD), &["between", "kind"]);
    said(&format!("{}print order.status[1]\nend\n", HEAD), &["group"]);
}

#[test]
fn rows_62_63_64_65_columns_values_and_ids() {
    said(&format!("{}if order.lines.qty > 5 then print 1\nend\n", HEAD), &["any"]);
    said(&format!("{}if order.tags = 'red' then print 1\nend\n", HEAD), &["any"]);
    said(&format!("{}order.amount = 'abc'\nend\n", HEAD), &["number", "text"]);
    said(&format!("{}order.lines.qty[2] = 5\nend\n", HEAD), &["lines[2].qty"]);
    said(&format!("{}order.id = 'X'\nend\n", HEAD), &["write", "to"]);
}

#[test]
fn row_69_a_position_starts_at_one() {
    said(&format!("{}print order.lines[0].qty\nend\n", HEAD), &["1"]);
    clean(&format!("{}i = 1\nprint order.lines[i].qty\nend\n", HEAD));
}

#[test]
fn row_53_a_name_taken_by_a_file_is_refused_with_a_catalog() {
    said("orders = 5\nprint orders\nend\n", &["orders", "catalog"]);
    said("const orders = 5\nprint 1\nend\n", &["orders", "catalog"]);
    // no catalog: nothing to compare with
    assert!(errs_no_catalog("orders = 5\nprint orders\nend\n").is_empty());
}

#[test]
fn row_76_reserved_program_names() {
    for w in ["session", "term", "form", "catalog", "transaction", "any", "every", "no", "by"] {
        let e = errs_no_catalog(&format!("{} = 1\nprint 1\nend\n", w));
        assert!(e.iter().any(|d| d.code == "B0229" && d.message.contains(w)), "{}: {:?}", w, e.iter().map(|d| &d.message).collect::<Vec<_>>());
    }
}

#[test]
fn row_77_a_variable_may_take_a_function_name() {
    assert!(errs_no_catalog("count = 0\nprint count\nprint count(['a', 'b'])\nend\n").is_empty());
}

#[test]
fn the_arrow_is_gone() {
    let e = errs_no_catalog("x = a->b\nend\n");
    assert!(e.iter().any(|d| d.code == "B0221" && d.message.contains("..")), "{:?}", e.iter().map(|d| &d.message).collect::<Vec<_>>());
}

#[test]
fn both_notations_format_as_written() {
    let src = "d = today()\nprint add_days(d, 1)\nprint d..add_days(1)\nend\n";
    let p = basic_syntax::parse(src);
    assert!(p.errors.is_empty());
    let t = basic_syntax::format_program(&p.program);
    assert!(t.contains("print add_days(d, 1)") && t.contains("print d..add_days(1)"), "{}", t);
}

#[test]
fn every_new_code_is_described_and_explained() {
    for c in ["B0221", "B0222", "B0223", "B0224", "B0225", "B0226", "B0227", "B0228", "B0229"] {
        assert!(basic_check::codes::lookup(c).is_some(), "{}", c);
    }
}
