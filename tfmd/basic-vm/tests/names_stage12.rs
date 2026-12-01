// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! Names stages 1-2 at run time: record values read and written by name, groups and lists, refs followed, collections by
//! the dot, `..` and the function form, Invalid tests, the ETag.  The programs are in the NEW language and are compiled as
//! they are written (no conversion).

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
    cat.add_shaped("customers", vec![f("name", FieldType::Text, false)], vec![sh(false, None, None)]);
    cat.add_shaped(
        "orders",
        vec![
            f("odate", FieldType::Date, false),
            f("amount", FieldType::Number { scale: 2 }, false),
            f("status", FieldType::Text, false),
            f("customer", FieldType::Text, false),
            f("product", FieldType::Text, false),
            f("qty", FieldType::Text, false),
            f("tags", FieldType::Text, false),
            f("limit_amt", FieldType::Number { scale: 2 }, true),
        ],
        vec![
            sh(false, None, None),
            sh(false, None, None),
            sh(false, None, None),
            sh(false, None, Some("customers")),
            sh(true, Some("lines"), None),
            sh(true, Some("lines"), None),
            sh(true, None, None),
            sh(false, None, None),
        ],
    );
    cat.add("scratch", vec![]);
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

/// Compile as written (the new language) and run against `d`.
fn go(src: &str, d: &MemDb) -> Run {
    go_with(src, d, false)
}

/// `with_catalog`: the compiler is given the catalog's file names (a parameter `as orders` needs it to know `orders` is a file).
fn go_with(src: &str, d: &MemDb, with_catalog: bool) -> Run {
    let mut co = CompileOptions::default();
    if with_catalog {
        co.check.catalog = Some(basic_check::Catalog::default().with_file("orders", &["status"]).with_file("customers", &["name"]));
    }
    let prog = match compile("t.bas", src, &co) {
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

fn code(src: &str, d: &MemDb) -> RunError {
    let r = go(src, d);
    match r.result {
        Err(e) => e,
        o => panic!("expected an error, got {:?} (output {:?})", o, r.out),
    }
}

const FM: char = '\u{1d}';
const VM: char = '\u{1e}';

fn seeded() -> MemDb {
    let d = db();
    put(&d, "customers", "C1", "Acme");
    put(&d, "orders", "O1", &format!("20261123{FM}100.00{FM}OPEN{FM}C1{FM}pen{VM}ink{FM}2{VM}5{FM}red{VM}blue{FM}"));
    d
}

#[test]
fn a_record_is_read_by_name_with_the_types_of_the_catalog() {
    let d = seeded();
    let out = ok(
        "order = read(orders, 'O1')\nprint order.status\nprint order.amount\nprint order.odate\nprint format(order.odate, 'date.iso')\nprint order.id\nprint order.customer\nprint order.customer.name\nend\n",
        &d,
    );
    assert_eq!(out, "OPEN\n100.00\n20261123\n2026-11-23\nO1\nC1\nAcme\n");
}

#[test]
fn groups_lists_and_columns() {
    let d = seeded();
    let out = ok(
        "order = read(orders, 'O1')\nprint order.lines..count\nprint order.lines[2].product\nprint order.lines[1].qty\nprint order.tags..count\nprint join(order.lines.product, ',')\nprint sum(order.lines.qty)\nend\n",
        &d,
    );
    assert_eq!(out, "2\nink\n2\n2\npen,ink\n7\n");
}

#[test]
fn a_member_is_the_function_in_both_notations() {
    let d = seeded();
    let out = ok(
        "order = read(orders, 'O1')\nd = order.odate\nprint d..year\nprint year(d)\nprint d..add_days(30)\nprint add_days(d, 30)..format('date.iso')\nprint days_between(add_days(d, 30), d)\ns = 'abc'\nprint s..len\nprint s..upcase\nx = -5\nprint -x..abs\nend\n",
        &d,
    );
    assert_eq!(out, "2026\n2026\n20261223\n2026-12-23\n30\n3\nABC\n-5\n");
}

#[test]
fn writing_fields_rows_and_lists_by_name() {
    let d = seeded();
    ok(
        "order = read(orders, 'O1')\norder.status = 'PAID'\norder.amount = 125.5\nadd order.lines, { product: 'cap', qty: 3 }\nadd order.tags, 'green'\norder.lines[1].qty = 9\nremove order.lines[2]\nwrite order\nend\n",
        &d,
    );
    let s = stored(&d, "orders", "O1").unwrap();
    let f: Vec<&str> = s.split(FM).collect();
    assert_eq!(f[2], "PAID");
    assert_eq!(f[1], "125.50");
    assert_eq!(f[4], format!("pen{VM}cap"));
    assert_eq!(f[5], format!("9{VM}3"));
    assert_eq!(f[6], format!("red{VM}blue{VM}green"));
}

#[test]
fn new_write_to_and_the_record_after_it() {
    let d = seeded();
    let out = ok(
        "n = new(orders)\nprint n.id = ''\nn.status = 'NEW'\nwrite n to 'N1'\nprint n.id\nprint has(orders, 'N1'):has(orders, 'ZZ')\nm = read_or_new(orders, 'Q1')\nprint m.status = ''\nprint has(orders, 'Q1')\nm.status = 'Q'\nwrite m\nprint has(orders, 'Q1')\ndelete orders, 'N1'\nprint has(orders, 'N1')\nend\n",
        &d,
    );
    assert_eq!(out, "1\nN1\n10\n1\n0\n1\n0\n");
    assert!(stored(&d, "orders", "Q1").unwrap().contains("Q"));
}

#[test]
fn the_error_codes_of_reading_and_writing() {
    let d = seeded();
    assert_eq!(code("x = read(orders, 'NOPE')\nend\n", &d).code, "record.missing");
    // (a record the compiler sees was made by new(...) is refused where it is written, B0266; one it cannot see - a parameter, a
    // variable of two kinds - is stopped by the run with the same words' code)
    let refused = compile("t.bas", "n = new(orders)\nwrite n\nend\n", &CompileOptions::default());
    assert!(refused.is_err_and(|ds| ds.iter().any(|x| x.code == "B0266" && x.message.to_ascii_lowercase().contains("write n to id"))));
    assert_eq!(code("n = 1\nn = new(orders)\nwrite n\nend\n", &d).code, "record.no_id");
    assert_eq!(code("n = new(orders)\nwrite n to 'O1'\nend\n", &d).code, "record.duplicate");
    assert_eq!(code("delete orders, 'NOPE'\nend\n", &d).code, "record.missing");
    let e = code("order = read(orders, 'O1')\nprint order.amout\nend\n", &d);
    assert_eq!(e.code, "field.unknown");
    assert!(e.message.contains("amount"), "{}", e.message);
    // the id is read-only: the compiler says so where it sees the record, the run says so where it cannot
    let refused = compile("t.bas", "order = read(orders, 'O1')\norder.id = 'X'\nend\n", &CompileOptions::default());
    assert!(refused.is_err_and(|ds| ds.iter().any(|x| x.code == "B0226" && x.message.contains("write"))));
    // restored: the program of the first draft no longer reaches the run, because the compiler now sees `x` is a record (B0226, my
    // change); a variable that holds two kinds has an unknown kind, so the run says it, for a record read and for a new one
    assert_eq!(code("x = 1\nx = read(orders, 'O1')\nx.id = 'X'\nend\n", &d).code, "record.id_readonly");
    assert_eq!(code("x = 1\nx = new(orders)\nx.id = 'X'\nend\n", &d).code, "record.id_readonly");
    assert_eq!(code("x = read(nosuch, 'O1')\nend\n", &d).code, "file.unknown");
}

#[test]
fn two_writes_from_one_read_conflict_and_a_copy_is_a_separate_record() {
    let d = seeded();
    let e = code("a = read(orders, 'O1')\nb = a\na.status = 'A'\nwrite a\nb.status = 'B'\nwrite b\nend\n", &d);
    assert_eq!(e.code, "record.conflict");
    // writing the same variable twice is fine: each write gives the record its new ETag
    ok("a = read(orders, 'O1')\na.status = 'A'\nwrite a\na.status = 'B'\nwrite a\nend\n", &d);
    assert!(stored(&d, "orders", "O1").unwrap().contains("B"));
}

#[test]
fn a_checked_field_refuses_a_wrong_value_and_names_the_field() {
    let d = seeded();
    let e = code("order = read(orders, 'O1')\norder.limit_amt = 'twelve'\nwrite order\nend\n", &d);
    assert_eq!(e.code, "record.invalid");
    assert!(e.message.contains("limit_amt"), "{}", e.message);
}

#[test]
fn invalid_and_empty_tests() {
    let d = seeded();
    let out = ok(
        "order = read(orders, 'O1')\nprint (order.limit_amt is empty)\nprint (order.amount is not empty)\nx = parse('twelve', 'number(2)')\nprint (x is invalid)\nprint (x is not invalid)\nprint x..original\nprint (order.amount is invalid)\nend\n",
        &d,
    );
    assert_eq!(out, "1\n1\n1\n0\ntwelve\n0\n");
}

#[test]
fn collections_by_the_dot_and_by_exact_keys() {
    let d = db();
    let out = ok("cfg = { size: 3, Size: 4 }\nprint cfg.size\nprint cfg.Size\nprint cfg..count\ncfg.extra = 'x'\nprint cfg.extra\nprint cfg..count\nend\n", &d);
    assert_eq!(out, "3\n4\n2\nx\n3\n");
}

#[test]
fn an_undescribed_file_stays_positional() {
    let d = seeded();
    put(&d, "scratch", "S1", &format!("one{FM}two"));
    let out = ok("r = read(scratch, 'S1')\nprint r<1>:' ':r<2>\nr<2> = 'TWO'\nwrite r\nend\n", &d);
    assert_eq!(out, "one two\n");
    assert_eq!(stored(&d, "scratch", "S1").unwrap(), format!("one{FM}TWO"));
}

#[test]
fn a_transaction_commits_at_its_end_and_rollback_undoes_and_leaves() {
    let d = seeded();
    ok("transaction\n   n = new(orders)\n   n.status = 'T1'\n   write n to 'T1'\nend transaction\nend\n", &d);
    assert!(stored(&d, "orders", "T1").is_some(), "the end commits");
    // `rollback` undoes the block's writes and leaves the block
    let out = ok("transaction\n   n = new(orders)\n   write n to 'T2'\n   rollback\n   print 'not reached'\nend transaction\nprint has(orders, 'T2')\nend\n", &d);
    assert_eq!(out, "0\n");
    // an error leaves it undone
    let e = code("transaction\n   n = new(orders)\n   write n to 'T3'\n   x = read(orders, 'NOPE')\nend transaction\nend\n", &d);
    assert_eq!(e.code, "record.missing");
    assert!(stored(&d, "orders", "T3").is_none(), "an error undoes the block");
    // `exit` leaves a loop from inside a block and commits
    ok("for i = 1 to 3\n   transaction\n      n = new(orders)\n      write n to 'L':i\n      if i = 2 then exit\n   end transaction\nnext i\nend\n", &d);
    assert!(stored(&d, "orders", "L1").is_some() && stored(&d, "orders", "L2").is_some(), "exit commits");
    assert!(stored(&d, "orders", "L3").is_none());
    // `return` of a function commits
    let out = ok("print put()\nprint has(orders, 'R1')\nend\nfunction put()\n   transaction\n      n = new(orders)\n      write n to 'R1'\n      return 'back'\n   end transaction\n   return 'no'\nend function\n", &d);
    assert_eq!(out, "back\n1\n");
    // a nested block joins the outer one; a `rollback` in the inner one undoes both and leaves both
    let out = ok(
        "transaction\n   n = new(orders)\n   write n to 'N1'\n   transaction\n      m = new(orders)\n      write m to 'N2'\n      rollback\n   end transaction\n   print 'outer went on'\nend transaction\nprint has(orders, 'N1'):has(orders, 'N2')\nend\n",
        &d,
    );
    assert_eq!(out, "00\n");
    // a nested block that ends normally commits nothing until the outer one ends
    ok("transaction\n   n = new(orders)\n   write n to 'J1'\n   transaction\n      m = new(orders)\n      write m to 'J2'\n   end transaction\nend transaction\nend\n", &d);
    assert!(stored(&d, "orders", "J1").is_some() && stored(&d, "orders", "J2").is_some());
}

#[test]
fn a_parameter_typed_as_a_file_takes_that_files_records_only() {
    let d = seeded();
    let r = go_with("order = read(orders, 'O1')\ncall show_status(order)\nend\nsubroutine show_status(o as orders)\n   print o.status\nend subroutine\n", &d, true);
    assert!(matches!(r.result, Ok(Outcome::Finished)), "{:?}", r.result);
    assert_eq!(r.out, "OPEN\n");
    let r = go_with("c = read(customers, 'C1')\ncall show_status(c)\nend\nsubroutine show_status(o as orders)\n   print o.status\nend subroutine\n", &d, true);
    assert_eq!(r.result.err().map(|e| e.code), Some("value.wrong_kind".to_string()));
}

#[test]
fn a_dot_on_a_plain_value_stops_naming_the_two_dot_form() {
    let d = seeded();
    let e = code("order = read(orders, 'O1')\nprint order.status.nope\nend\n", &d);
    assert_eq!(e.code, "value.wrong_kind");
    assert!(e.message.contains("..nope"), "{}", e.message);
    // where the compiler can see a function after the dot it says so before the run (here a value from a built-in function)
    let refused = compile("t.bas", "s = trim(' x ')\nprint s.upcase\nend\n", &CompileOptions::default());
    assert!(refused.is_err_and(|ds| ds.iter().any(|x| x.code == "B0223" && x.message.contains("s..upcase"))));
}
