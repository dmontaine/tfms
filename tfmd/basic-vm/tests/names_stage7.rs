// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! Names stage 7 at run time (rows 233-253): the old program, converted with the catalog, compiles against the catalog and
//! prints what the old program printed (the old text is read as the old language's own meaning: the expected output is the
//! one the old program gave, written here by hand).  The check of the converted text is in `basic-check/tests/names_stage7.rs`.

mod common;
use basic_check::convert::convert_source;
use basic_check::{Catalog, FieldDetail, FileDetail, Options};
use basic_compile::{compile, CompileOptions, Deployment};
use basic_vm::harness::*;
use basic_vm::*;
use common::*;
use std::collections::BTreeMap;
use std::sync::Arc;

fn catalog() -> Catalog {
    let file = |name: &str, fields: &[(&str, &str)]| {
        let mut m = BTreeMap::new();
        for (i, (n, t)) in fields.iter().enumerate() {
            m.insert(n.to_string(), FieldDetail { name: n.to_string(), ty: t.to_string(), pos: i as u32 + 1, ..Default::default() });
        }
        FileDetail { name: name.to_string(), fields: m, ..Default::default() }
    };
    let mut c = Catalog::default().with_file("orders", &["odate", "amount", "status"]).with_file("parts", &["name", "price"]);
    c.detail.insert("orders".into(), file("orders", &[("odate", "date"), ("amount", "number(2)"), ("status", "text")]));
    c.detail.insert("parts".into(), file("parts", &[("name", "text"), ("price", "number(2)")]));
    c
}

fn db() -> MemDb {
    let mut cat = SimpleCatalog::default();
    let f = |n: &str, t: FieldType| FieldInfo { name: n.into(), ty: t, checked: false };
    let sh = || FieldShape { list: false, group: None, refto: None };
    cat.add_shaped("orders", vec![f("odate", FieldType::Date), f("amount", FieldType::Number { scale: 2 }), f("status", FieldType::Text)], vec![sh(), sh(), sh()]);
    cat.add_shaped("parts", vec![f("name", FieldType::Text), f("price", FieldType::Number { scale: 2 })], vec![sh(), sh()]);
    MemDb::new(cat)
}

const FM: char = '\u{1d}';

fn ks(d: &MemDb, name: &str) -> u32 {
    d.catalog.file(name).unwrap().keyspace
}

fn put(d: &MemDb, name: &str, id: &str, rec: &str) {
    let mut s = d.session();
    s.write(ks(d, name), id.as_bytes(), rec.as_bytes()).unwrap();
}

fn stored(d: &MemDb, name: &str, id: &str) -> Option<String> {
    let mut s = d.session();
    s.read(ks(d, name), id.as_bytes()).unwrap().map(|b| String::from_utf8(b).unwrap())
}

fn seeded() -> MemDb {
    let d = db();
    put(&d, "orders", "O1", &format!("20261123{FM}100.00{FM}OPEN"));
    put(&d, "orders", "O2", &format!("20261124{FM}50.00{FM}SHIPPED"));
    put(&d, "parts", "P1", &format!("saddle{FM}12.50"));
    d
}

/// The old program converted with the catalog; it must have no report, and compile against the catalog.
fn converted(old: &str) -> String {
    let o = Options { catalog: Some(catalog()), ..Default::default() };
    let r = convert_source("t.bas", old, &o, None);
    assert!(r.reports.is_empty(), "left for a person: {:?}\n{}", r.reports.iter().map(|x| format!("{} line {}: {}", x.code, x.line, x.why)).collect::<Vec<_>>(), r.text);
    r.text
}

fn run_on(text: &str, d: &MemDb, input: &[&str]) -> (String, Result<Outcome, RunError>) {
    let mut co = CompileOptions::default();
    co.check.catalog = Some(catalog());
    let prog = match compile("t.bas", text, &co) {
        Ok(c) => Arc::new(c.program),
        Err(ds) => panic!("compile failed:\n{}\n{}", ds.iter().map(|x| x.text()).collect::<Vec<_>>().join("\n"), text),
    };
    let mut vm = Vm::new(cfg(), Arc::new(Deployment::new()), prog, vec![]);
    let buf = SharedBuffer::new();
    vm.set_output(Box::new(buf.clone()));
    vm.set_input(Box::new(Scripted::new(input)));
    vm.set_db(d.context());
    let result = vm.run();
    (buf.text(), result)
}

fn prints(old: &str, d: &MemDb) -> String {
    let text = converted(old);
    let (out, res) = run_on(&text, d, &[]);
    assert!(matches!(res, Ok(Outcome::Finished)), "{:?} (output {:?})\n{}", res, out, text);
    out
}

#[test]
fn row_233_the_converted_program_prints_what_the_old_one_printed() {
    let d = seeded();
    assert_eq!(prints("open 'orders' to f else stop 'no orders'\nread r from f, 'O1' else stop 'no O1'\nprint r<2> : ' ' : r<3>\n", &d), "100.00 OPEN\n");
}

#[test]
fn row_234_both_clauses_of_a_read_still_print() {
    let d = seeded();
    let old = "open 'orders' to f else stop 'no orders'\nread r from f, 'O1' then\n   print 'found ' : r<3>\nend else\n   print 'missing'\nend\nread q from f, 'NOPE' then\n   print 'found'\nend else\n   print 'missing'\nend\nread s from f, 'O2' else stop 'no O2'\nprint s<3>\n";
    assert_eq!(prints(old, &d), "found OPEN\nmissing\nSHIPPED\n");
    // the else that stops
    let text = converted("open 'orders' to f else stop 'no orders'\nread r from f, 'NOPE' else stop 'no NOPE'\nprint 'not reached'\n");
    let (out, res) = run_on(&text, &d, &[]);
    assert_eq!(out, "no NOPE\n", "{:?}", res);
}

#[test]
fn row_235_the_converted_readu_write_pair_really_writes() {
    let d = seeded();
    let old = "open 'orders' to f else stop 'no orders'\nreadu r from f, 'O1' else stop 'no O1'\nr<3> = 'DONE'\nwrite r to f, 'O1'\nprint 'ok'\n";
    assert_eq!(prints(old, &d), "ok\n");
    assert_eq!(stored(&d, "orders", "O1").unwrap(), format!("20261123{FM}100.00{FM}DONE"));
}

#[test]
fn row_239_the_old_spellings_still_print_the_same() {
    let d = seeded();
    let old = "* the old comment\nif exists(orders, 'O1') then print 'y'\nx = ''\nif is_empty(x) then print 'e'\nif is_invalid(x) then print 'i'\nd = date_add(today(), 3)\nn = date_diff(d, today())\nprint n\n";
    let text = converted(old);
    let (out, res) = run_on(&text, &d, &[]);
    // (what the old program printed: `y`, `e`, no `i`, and the days between the two dates)
    assert!(matches!(res, Ok(Outcome::Finished)), "{:?} {:?}\n{}", res, out, text);
    assert_eq!(out, "y\ne\n3\n", "{}", text);
}

#[test]
fn row_243_a_variable_named_like_a_new_word_prints_the_same() {
    let d = seeded();
    assert_eq!(prints("no = 3\nprint no\n", &d), "3\n");
    assert_eq!(prints("by = 1\nany = 2\nevery = 3\nto = 4\nin = 5\nwhere = 6\nfor = 7\nis = 8\nprint by + any + every + to + in + where + for + is\nfor i = 1 to 2\n   print i\nnext i\n", &d), "36\n1\n2\n");
}

#[test]
fn row_244_a_variable_named_like_a_file_is_read_by_name() {
    let d = seeded();
    let old = "open 'parts' to pf else stop 'no parts'\nread parts from pf, 'P1' else stop 'no P1'\nprint parts<2>\nprint parts<1>\n";
    let text = converted_with_reports(old);
    let (out, res) = run_on(&text, &d, &[]);
    assert!(matches!(res, Ok(Outcome::Finished)), "{:?} {:?}\n{}", res, out, text);
    assert_eq!(out, "12.50\nsaddle\n", "{}", text);
}

/// (the rename is reported, once, on purpose: this is the one report a converted program may carry)
fn converted_with_reports(old: &str) -> String {
    let o = Options { catalog: Some(catalog()), ..Default::default() };
    let r = convert_source("t.bas", old, &o, None);
    assert!(r.reports.iter().all(|x| x.code == "B0228"), "{:?}", r.reports);
    r.text
}

#[test]
fn row_251_dcount_runs_as_count() {
    let d = seeded();
    assert_eq!(prints("x = 'a' : @vm : 'b' : @vm : 'c'\nprint dcount(x, @vm)\nprint dcount('a:b', ':')\n", &d), "3\n2\n");
}

#[test]
fn row_252_a_numbered_select_list_walked_at_once_visits_the_same_ids() {
    let d = seeded();
    assert_eq!(prints("select orders to 2\nloop\n   readnext id from 2 else exit\n   print id\nrepeat\nprint 'end'\n", &d), "O1\nO2\nend\n");
}

#[test]
fn parity_b_the_fall_through_runs_the_block_once_more_and_ends() {
    let d = seeded();
    // the old program: the gosub runs the block, the code below it runs on into the block and RETURN ends the program
    assert_eq!(prints("total = 0\ngosub bump\nprint total\ntotal = total + 100\n\nbump:\n   total = total + 1\n   return\n", &d), "1\n");
    let text = converted("total = 0\ngosub bump\nprint total\ntotal = total + 100\nprint total\n\nbump:\n   total = total + 1\n   print total\n   return\n");
    let (out, _) = run_on(&text, &d, &[]);
    assert_eq!(out, "1\n1\n101\n102\n", "{}", text);
}

#[test]
fn parity_a_a_block_that_returns_on_both_sides_of_an_if() {
    let d = seeded();
    let old = "x = 1\ngosub check\nprint 'done'\nstop\n\ncheck:\n   if x = 1 then\n      print 'one'\n      return\n   else\n      print 'other'\n      return\n   end\n";
    assert_eq!(prints(old, &d), "one\ndone\n");
}
