// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! End to end on a real database file with the real `catalog`: legacy forms, new-form tags, `tfmd basic run`.
mod common;
use basic_vm::harness::run_basic_cmd;
use basic_vm::*;
use common::*;
use std::path::PathBuf;
use std::sync::Arc;
use text::json::{parse, Json};

struct Env {
    dir: PathBuf,
    base: PathBuf,
    d: Arc<db::Database>,
}

fn setup(tag: &str) -> Env {
    let dir = std::env::temp_dir().join(format!("tfmd-e2e-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let base = dir.join("shop");
    let key = db::master::generate(&db::master::next_to(&base)).unwrap();
    let d = Arc::new(db::Database::create(&base, &key).unwrap());
    let c = d.catalog();
    let op = |j: &str| -> Json { parse(j).unwrap() };
    c.apply("t", "t", &op(r#"{"op":"create_file","file":"orders"}"#)).unwrap();
    c.apply("t", "t", &op(r#"{"op":"define_field","file":"orders","name":"ORDER_DATE","pos":1,"type":"date"}"#)).unwrap();
    c.apply("t", "t", &op(r#"{"op":"define_field","file":"orders","name":"AMOUNT","pos":2,"type":"number(2)"}"#)).unwrap();
    c.apply("t", "t", &op(r#"{"op":"define_field","file":"orders","name":"CUSTOMER","pos":3,"type":"text"}"#)).unwrap();
    let ks = c.state().file("orders").unwrap().unwrap().row.ks;
    let mut s = d.session();
    s.write(ks, b"O1", "20261123\u{1d}12.00\u{1d}ACME".as_bytes()).unwrap();
    Env { dir, base, d }
}

fn stored(e: &Env, id: &str) -> Option<String> {
    let ks = e.d.catalog().state().file("orders").unwrap().unwrap().row.ks;
    e.d.session().read(ks, id.as_bytes()).unwrap().map(|b| String::from_utf8(b).unwrap())
}

fn go(e: &Env, src: &str) -> Run {
    let prog = build(src);
    let mut vm = Vm::new(cfg(), Arc::new(Default::default()), prog, vec![]);
    let buf = SharedBuffer::new();
    vm.set_output(Box::new(buf.clone()));
    vm.set_db(DbContext { db: e.d.txn().clone(), session: e.d.session(), catalog: e.d.catalog().clone() });
    let result = vm.run();
    Run { result, out: buf.text(), vm }
}

const PRE: &str = "open 'orders' to f then null else stop 'no file'\nread r from f, 'O1' then null else stop 'no record'\n";

#[test]
fn legacy_forms_reads_day_numbers_and_scaled_integers_and_writes_them_back() {
    let e = setup("legacy");
    // (`$legacy_forms` is refused since names stage 2 part B, row 120; the same program in the current language reads the stored forms and
    // adds a day count and an amount by name)
    let src = "r = read(orders, 'O1')\nprint r<1>:' ':r<2>\nprint format(r<1>, 'date.short'):' ':format(r<2>)\nr<1> = add_days(r<1>, 30)\nr<2> = r<2> + 2.5\nwrite r to orders, 'O2'\n";
    let r = go(&e, src);
    assert!(r.result.is_ok(), "{:?}", r.result);
    assert_eq!(r.out, "20261123 12.00\n11/23/2026 12.00\n");
    assert_eq!(stored(&e, "O2").unwrap(), "20261223\u{1d}14.50\u{1d}ACME");
    let _ = std::fs::remove_dir_all(&e.dir);
}

#[test]
fn legacy_forms_converts_every_value_of_a_multivalue_field_not_only_the_field() {
    let e = setup("legacymv");
    let op = |j: &str| -> Json { parse(j).unwrap() };
    e.d.catalog().apply("t", "t", &op(r#"{"op":"define_field","file":"orders","name":"LINE_PRICE","pos":4,"type":"number(2)","shape":"multi","group":"LINES"}"#)).unwrap();
    e.d.catalog().apply("t", "t", &op(r#"{"op":"define_field","file":"orders","name":"LINE_DAY","pos":5,"type":"date","shape":"multi","group":"LINES"}"#)).unwrap();
    let ks = e.d.catalog().state().file("orders").unwrap().unwrap().row.ks;
    e.d.session().write(ks, b"M1", "20261123\u{1d}12.00\u{1d}ACME\u{1d}1.50\u{1e}2.25\u{1e}10.00\u{1d}20261123\u{1e}20261124".as_bytes()).unwrap();
    // (names stage 2 part B, row 120: no `$legacy_forms`; each value of a multivalued field is read in its own stored form)
    let src = "r = read(orders, 'M1')\nprint r<4, 1>:' ':r<4, 2>:' ':r<4, 3>\nprint r<5, 2>\nr<4, 2> = format(r<4, 2> + 0.05, decimals = 2)\nwrite r to orders, 'M2'\n";
    let r = go(&e, src);
    assert!(r.result.is_ok(), "{:?}", r.result);
    assert_eq!(r.out, "1.50 2.25 10.00\n20261124\n", "{:?}", r.result);
    assert_eq!(stored(&e, "M2").unwrap(), "20261123\u{1d}12.00\u{1d}ACME\u{1d}1.50\u{1e}2.30\u{1e}10.00\u{1d}20261123\u{1e}20261124");
    let _ = std::fs::remove_dir_all(&e.dir);
}

#[test]
fn nfc_gives_the_composed_form_of_a_text() {
    let e = setup("nfc");
    let r = go(&e, "a = 'cafe\u{301}'\nb = nfc(a)\nprint len(a):' ':len(b):' ':(b = 'caf\u{e9}')\n");
    assert!(r.result.is_ok(), "{:?}", r.result);
    assert_eq!(r.out, "5 4 1\n");
    let _ = std::fs::remove_dir_all(&e.dir);
}

#[test]
fn rec_file_field_says_when_it_comes_and_what_to_write_meanwhile() {
    let e = setup("recff");
    let r = go(&e, "rec = ''\nx = rec<orders::amount>\nprint x\n");
    let err = r.result.unwrap_err();
    assert_eq!(err.code, "sys.feature.not_yet_available");
    assert!(err.message.contains("fields-by-name") && err.message.contains("batch 2b") && err.message.contains("position"), "{}", err.message);
    assert!(!err.message.contains("catalog crate"), "{}", err.message);
    let _ = std::fs::remove_dir_all(&e.dir);
}

#[test]
fn write_refuses_an_id_with_a_tab_or_a_leading_or_trailing_space() {
    let e = setup("badid");
    for id in ["'a':char(9):'b'", "' lead'", "'trail '"] {
        let r = go(&e, &format!("open 'orders' to f then null else stop 'x'\nwrite 'v' to f, {}\n", id));
        let err = r.result.unwrap_err();
        assert_eq!(err.code, "sys.file.illegal_id", "{} -> {} {}", id, err.code, err.message);
    }
    let r = go(&e, "open 'orders' to f then null else stop 'x'\nwrite 'v' to f, 'an ok id'\n");
    assert!(r.result.is_ok(), "{:?}", r.result);
    let _ = std::fs::remove_dir_all(&e.dir);
}

#[test]
fn a_new_program_sees_stored_dates_and_decimals_and_never_a_day_number() {
    let e = setup("new");
    let r = go(&e, &format!("{}print r<1>:' ':r<2>:' ':r<3>\nx = r<2> * 2\nprint x\n", PRE));
    assert_eq!(r.out, "20261123 12.00 ACME\n24\n", "{:?}", r.result);
    let _ = std::fs::remove_dir_all(&e.dir);
}

fn tag_err(e: &Env, body: &str) -> RunError {
    let r = go(e, &format!("{}{}", PRE, body));
    let err = r.result.unwrap_err();
    assert_eq!(err.code, "value.wrong_kind", "{} -> {} {}", body, err.code, err.message);
    err
}

#[test]
fn every_tag_rule_of_the_design_is_enforced_and_tags_survive_assignment() {
    let e = setup("tags");
    // comparing a tagged date with a plain number, directly, after assignment, through a matrix, through READV
    tag_err(&e, "if r<1> > 20000 then print 'x'\n");
    tag_err(&e, "d = r<1>\nif d > 20000 then print 'x'\n");
    tag_err(&e, "d = r<1>\ne = d\nif 20000 < e then print 'x'\n");
    tag_err(&e, "read m from f, 'O1' then null else null\nif m<1> = 21512 then print 'x'\n");
    tag_err(&e, "readv d from f, 'O1', 1 then null else null\nif d = date() then print 'x'\n");
    // arithmetic points to DATE.ADD, never "non-numeric"
    let err = tag_err(&e, "d = r<1>\nx = d + 30\n");
    assert!(err.message.contains("add_days"), "{}", err.message);
    for body in ["x = r<1> - 1\n", "x = r<1> * 2\n", "x = abs(r<1>)\n", "x = int(r<1>)\n", "x = -r<1>\n", "for i = 1 to r<1>\nnext i\n"] {
        tag_err(&e, body);
    }
    // MD / MR / D / MT conversions of a tagged value, OCONV of an ISO date, ICONV of a tag
    // (OCONV of a date value is what the converter rewrites to iso.date(...), which wants a day number)
    for body in ["x = oconv(r<1>, 'D4/')\n", "d = r<1>\nx = oconv(d, 'D')\n"] {
        tag_err(&e, body);
    }
    // a day number written into the unchecked date field is data, not a mistake of the program: stored as written, counted
    let r = go(&e, "open 'orders' to f then null else stop 'x'\nrec = ''\nrec<1> = 21512\nwrite rec to f, 'N1'\n");
    assert!(r.result.is_ok(), "{:?}", r.result);
    assert_eq!(stored(&e, "N1").as_deref(), Some("21512"));
    assert_eq!(r.vm.invalid_counts().written, 1);
    // and what is allowed
    let r = go(&e, &format!("{}d = r<1>\nprint (d = today()):' ':date.diff(d, '2026-11-01'):' ':date.add(d, 30):' ':day.number(d)\n", PRE));
    assert_eq!(r.out, "1 22 20261223 21512\n", "{:?}", r.result);
    let _ = std::fs::remove_dir_all(&e.dir);
}

#[test]
fn tfmd_basic_run_applies_the_catalog_to_legacy_and_new_programs() {
    let e = setup("cli");
    // each program checks its own result and ABORTs when the forms are wrong: exit code 0 means they were right
    let legacy = e.dir.join("legacy.bas");
    std::fs::write(&legacy, "$legacy_forms\nr = read(orders, 'O1')\nif r<1> <> 21512 then throw 'date is not a day number'\n").unwrap();
    let new = e.dir.join("new.bas");
    std::fs::write(&new, "r = read(orders, 'O1')\nif r<1> <> '20261123' then throw 'not the digits'\nif r<2> <> '12.00' then throw 'not 12.00'\nif r<1> > 20000 then throw 'unreachable'\n").unwrap();
    let base = e.base.clone();
    let d = e.d.clone();
    drop(e.d);
    drop(d);
    let a = |p: &PathBuf| vec![b"run".to_vec(), p.to_string_lossy().as_bytes().to_vec(), b"--db".to_vec(), base.to_string_lossy().as_bytes().to_vec()];
    // (names stage 2 part B, row 120: the directive is a compile error, so the run does not start)
    assert_eq!(run_basic_cmd(&a(&legacy)), 1, "$legacy_forms is refused in tfmd basic run");
    // the new program is stopped by the tag rule at the comparison with a plain number: exit 1
    assert_eq!(run_basic_cmd(&a(&new)), 1, "tags apply in tfmd basic run");
    let _ = std::fs::remove_dir_all(&e.dir);
}

#[test]
fn tfmd_test_defines_typed_fields_in_the_real_catalog() {
    use basic_vm::harness::{load_spec, run_test_program};
    let dir = std::env::temp_dir().join(format!("tfmd-e2e-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.json"), r#"{"files":{"orders":{"fields":[{"name":"order_date","type":"date"},{"name":"amount","type":"number(2)"}]}},"fixtures":[{"file":"orders","id":"1","fields":["2026-11-23","12.00"]}]}"#).unwrap();
    // (`$legacy_forms` is refused since names stage 2 part B, row 120: the fields are read as the forms they are stored in)
    let e = compile_err("test 'a'\n$legacy_forms\nassert 1 = 1\n");
    assert!(e.iter().any(|m| m.starts_with("B0263")), "{:?}", e);
    let legacy = build("test 'a'\nr = read(orders, '1')\nassert r<1> = '2026-11-23'\nassert r<2> = 12\n");
    let spec = load_spec(&dir.join("t.json")).unwrap();
    let res = run_test_program(legacy, Arc::new(Default::default()), spec, "t");
    assert_eq!(res.status, "passed", "{} {:?}", res.message, res.error);
    let newp = build("test 'b'\nr = read(orders, '1')\nassert r<1> = '2026-11-23'\nassert r<1> > 5\n");
    let spec = load_spec(&dir.join("t.json")).unwrap();
    let res = run_test_program(newp, Arc::new(Default::default()), spec, "t");
    assert_eq!(res.status, "error");
    assert_eq!(res.error.unwrap().code, "value.wrong_kind");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_cli_command_is_named_by_one_constant() {
    let t = basic_check::describe::explain("B0120").unwrap();
    assert!(!t.contains("tfmd lint") && !t.contains("{CLI}"), "{}", t);
    assert!(t.contains(&format!("{} lint --fix", basic_check::codes::CLI)));
    let f = basic_check::describe::explain("B2001").unwrap();
    assert!(f.contains(&format!("`{} lint --fix`", basic_check::codes::CLI)), "{}", f);
    assert!(!basic_check::describe::describe_json().pretty().contains("tfmd lint"));
}
