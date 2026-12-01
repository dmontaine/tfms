// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! BASIC 2b part 2, the current language for EVERY program (30 Nov 2026), at run time: small programs (three to ten lines, none
//! showing a closer or a form that once told the old reading to let go) are compiled as written and behave as the current
//! language says.

mod common;
use basic_compile::{compile, CompileOptions, Deployment};
use basic_vm::harness::*;
use basic_vm::*;
use common::*;
use std::sync::Arc;

fn db() -> MemDb {
    let mut cat = SimpleCatalog::default();
    let f = |n: &str, t: FieldType, c: bool| FieldInfo { name: n.into(), ty: t, checked: c };
    let sh = |list: bool, group: Option<&str>, refto: Option<&str>| FieldShape { list, group: group.map(String::from), refto: refto.map(String::from) };
    cat.add_shaped(
        "orders",
        vec![
            f("odate", FieldType::Date, false),
            f("amount", FieldType::Number { scale: 2 }, false),
            f("status", FieldType::Text, false),
            f("product", FieldType::Text, false),
            f("qty", FieldType::Text, false),
            f("tags", FieldType::Text, false),
        ],
        vec![sh(false, None, None), sh(false, None, None), sh(false, None, None), sh(true, Some("lines"), None), sh(true, Some("lines"), None), sh(true, None, None)],
    );
    MemDb::new(cat)
}

fn ks(d: &MemDb, name: &str) -> u32 {
    d.catalog.file(name).unwrap().keyspace
}

fn stored(d: &MemDb, name: &str, id: &str) -> Option<String> {
    let mut s = d.session();
    s.read(ks(d, name), id.as_bytes()).unwrap().map(|b| String::from_utf8(b).unwrap())
}

fn put(d: &MemDb, name: &str, id: &str, rec: &str) {
    let mut s = d.session();
    s.write(ks(d, name), id.as_bytes(), rec.as_bytes()).unwrap();
}

fn go(src: &str, d: &MemDb) -> Run {
    let prog = match compile("t.bas", src, &CompileOptions::default()) {
        Ok(c) => Arc::new(c.program),
        Err(ds) => panic!("compile failed:\n{}", ds.iter().map(|x| x.text()).collect::<Vec<_>>().join("\n")),
    };
    let mut vm = Vm::new(cfg(), Arc::new(Deployment::new()), prog, vec![]);
    let buf = SharedBuffer::new();
    vm.set_output(Box::new(buf.clone()));
    vm.set_input(Box::new(Scripted::new(&[])));
    vm.set_db(d.context());
    let result = vm.run();
    Run { result, out: buf.text(), vm }
}

fn ok(src: &str, d: &MemDb) -> String {
    let r = go(src, d);
    match r.result {
        Ok(Outcome::Finished) => r.out,
        o => panic!("{:?} (output {:?})", o, r.out),
    }
}

fn refused(src: &str) -> Vec<String> {
    match compile("t.bas", src, &CompileOptions::default()) {
        Ok(_) => panic!("{:?} should not compile", src),
        Err(ds) => ds.iter().map(|x| x.text()).collect(),
    }
}

const FM: char = '\u{1d}';
const VM: char = '\u{1e}';

fn seeded() -> MemDb {
    let d = db();
    put(&d, "orders", "O1", &format!("20261123{FM}100.00{FM}OPEN{FM}pen{VM}ink{FM}2{VM}5{FM}red{VM}blue"));
    d
}

#[test]
fn row_1_a_row_read_into_a_variable_is_a_copy_and_the_for_each_variable_is_the_row() {
    let d = seeded();
    let out = ok("order = read(orders, 'O1')\nrow = order.lines[2]\nrow.qty = 99\nprint order.lines[2].qty\nprint row.qty\n", &d);
    assert_eq!(out, "5\n99\n");
    let out = ok("order = read(orders, 'O1')\nfor each line in order.lines\n  line.qty = 7\nnext line\nprint order.lines[1].qty:' ':order.lines[2].qty\n", &d);
    assert_eq!(out, "7 7\n");
}

#[test]
fn row_9_add_is_a_statement_that_changes_the_list() {
    let d = seeded();
    assert_eq!(ok("parts = ['bar']\nadd parts, 'saddle'\nprint parts..count\nprint parts[2]\n", &d), "2\nsaddle\n");
    assert_eq!(ok("order = read(orders, 'O1')\nadd order.tags, 'green'\nprint order.tags..count\n", &d), "3\n");
}

#[test]
fn row_12_a_list_position_in_braces_is_refused_where_the_kind_is_known_and_when_it_runs() {
    let e = refused("l = ['a', 'b']\nprint l{2}\n");
    assert!(e.iter().any(|m| m.contains("l[2]")), "{:?}", e);
    // where the compiler does not know the kind (a parameter), the run says it
    let d = seeded();
    let r = go("function second(x)\n  return x{2}\nend function\nl = ['a', 'b']\nprint second(l)\n", &d);
    let err = r.result.unwrap_err();
    assert_eq!(err.code, "value.wrong_kind", "{} {}", err.code, err.message);
    assert!(err.message.contains("[2]"), "{}", err.message);
    // the same when a position is ASSIGNED through braces
    let r = go("function put2(x)\n  x{2} = 'z'\n  return x\nend function\nl = ['a', 'b']\nprint put2(l)\n", &d);
    assert_eq!(r.result.unwrap_err().code, "value.wrong_kind");
    // a record's computed name and a collection's key stay
    assert_eq!(ok("order = read(orders, 'O1')\nf = 'status'\nprint order{f}\nc = { size: 3 }\nprint c{'size'}\n", &d), "OPEN\n3\n");
}

#[test]
fn a_position_in_a_list_held_only_in_lists_is_the_element() {
    let d = seeded();
    assert_eq!(ok("l = ['a', 'b']\nprint l[2]\n", &d), "b\n");
    assert_eq!(ok("l = split('x,y,z', ',')\nl[2] = 'Y'\nprint l[2]:l[3]\n", &d), "Yz\n");
    assert_eq!(ok("l = []\nadd l, { k: 1 }\nadd l, 'two'\nprint l[1]{'k'}\nprint l[2]\n", &d), "1\ntwo\n");
    assert_eq!(ok("l = []\nadd l, 'a'\nadd l, 2\nadd l, { k: 1 }\nprint l\nprint count(l):' ':has(l, 2):' ':has(l, 4):' ':keys(l)\nprint l[3]{'k'}\n", &d), "[\"a\",2,{\"k\":1}]\n3 1 0 1\u{1d}2\u{1d}3\n1\n");
}

#[test]
fn row_5_a_value_made_invalid_by_the_program_is_counted_made() {
    let d = seeded();
    let r = go("order = read(orders, 'O1')\norder.amount = parse('x', 'number')\nprint (order.amount is invalid)\n", &d);
    assert!(matches!(r.result, Ok(Outcome::Finished)), "{:?}", r.result);
    assert_eq!(r.out, "1\n");
    assert_eq!(r.vm.invalid_counts().made, 1);
    let _ = stored(&d, "orders", "O1");
}

#[test]
fn row_119_a_value_the_program_computes_from_an_invalid_one_is_counted_made() {
    let d = seeded();
    put(&d, "orders", "O5", &format!("not a date{FM}twelve{FM}OPEN"));
    let src = "order = read(orders, 'O5')\nprint (order.odate is invalid)\nprint ((order.amount + 1) is invalid)\ny = add_days(order.odate, 3)\nprint (y is invalid)\n";
    let r = go(src, &d);
    assert!(matches!(r.result, Ok(Outcome::Finished)), "{:?}", r.result);
    assert_eq!(r.out, "1\n1\n1\n");
    let c = r.vm.invalid_counts();
    // (each producing operation once: the sum and add_days; the assignment of y adds nothing, no write happened)
    assert_eq!((c.read >= 2, c.made, c.written), (true, 2, 0), "{:?}", (c.read, c.made, c.written));
}

#[test]
fn row_13_legacy_forms_reaches_no_program() {
    let e = refused("$legacy_forms\nprint 1\n");
    assert!(e.iter().any(|m| m.contains("B0263")), "{:?}", e);
}
