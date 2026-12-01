// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! Names stage 3 at run time: `for each` over a file (with `where` and `by`), a list and a group, `select(...)`, `count(...)`, the
//! value shape (`sum`, `any`, `every`, `no` ... `for ... in ...`), the quantifier prefix, `like` and `matches regex`.  The
//! programs are in the NEW language and are compiled as they are written.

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
            f("price", FieldType::Number { scale: 2 }, false),
            f("tags", FieldType::Text, false),
        ],
        vec![
            sh(false, None, None),
            sh(false, None, None),
            sh(false, None, None),
            sh(false, None, Some("customers")),
            sh(true, Some("lines"), None),
            sh(true, Some("lines"), None),
            sh(true, Some("lines"), None),
            sh(true, None, None),
        ],
    );
    cat.add("scratch", vec![]);
    MemDb::new(cat)
}

fn ks(d: &MemDb, name: &str) -> u32 {
    d.catalog.file(name).unwrap().keyspace
}

fn put(d: &MemDb, name: &str, id: &str, rec: &str) {
    let mut s = d.session();
    s.write(ks(d, name), id.as_bytes(), rec.as_bytes()).unwrap();
}

fn go(src: &str, d: &MemDb) -> Run {
    let co = CompileOptions::default();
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

/// One order: date, amount, status, customer, the lines (product, qty, price) and the tags.
fn order(d: &MemDb, id: &str, date: &str, amount: &str, status: &str, cust: &str, lines: &[(&str, &str, &str)], tags: &[&str]) {
    let col = |i: usize| lines.iter().map(|l| [l.0, l.1, l.2][i]).collect::<Vec<_>>().join(&VM.to_string());
    let rec = format!("{date}{FM}{amount}{FM}{status}{FM}{cust}{FM}{}{FM}{}{FM}{}{FM}{}", col(0), col(1), col(2), tags.join(&VM.to_string()));
    put(d, "orders", id, &rec);
}

fn seeded() -> MemDb {
    let d = db();
    put(&d, "customers", "C1", "Acme");
    put(&d, "customers", "C2", "Beta");
    order(&d, "O1", "20261101", "100.00", "OPEN", "C1", &[("pen", "2", "1.50"), ("ink", "5", "4.00")], &["red", "blue"]);
    order(&d, "O2", "20261115", "250.50", "SHIPPED", "C2", &[("pad", "10", "2.00")], &["blue"]);
    order(&d, "O3", "20261120", "75.00", "OPEN", "C1", &[("pen", "1", "1.50"), ("cap", "4", "0.50")], &["red"]);
    order(&d, "O4", "20261001", "10.00", "CANCELLED", "C2", &[], &[]);
    d
}

#[test]
fn for_each_over_a_file_walks_the_rows_in_id_order() {
    let d = seeded();
    assert_eq!(ok("for each order in orders\n   print order.id\nnext order\n", &d), "O1\nO2\nO3\nO4\n");
}

#[test]
fn where_keeps_the_rows_that_pass_and_a_bare_name_is_the_programs_variable() {
    let d = seeded();
    let src = "limit = 80\nfor each order in orders where order.amount > limit\n   print order.id\nnext order\n";
    assert_eq!(ok(src, &d), "O1\nO2\n");
    let src = "for each order in orders where order.status = 'OPEN' and order.amount > 80\n   print order.id\nnext order\n";
    assert_eq!(ok(src, &d), "O1\n");
}

#[test]
fn by_orders_the_rows_and_desc_reverses_it() {
    let d = seeded();
    assert_eq!(ok("for each order in orders by order.odate\n   print order.id\nnext order\n", &d), "O4\nO1\nO2\nO3\n");
    assert_eq!(ok("for each order in orders by order.odate desc\n   print order.id\nnext order\n", &d), "O3\nO2\nO1\nO4\n");
    // numbers order as numbers, and a second key breaks a tie
    assert_eq!(ok("for each order in orders by order.amount desc\n   print order.id\nnext order\n", &d), "O2\nO1\nO3\nO4\n");
    assert_eq!(ok("for each order in orders by order.status, order.amount desc\n   print order.id\nnext order\n", &d), "O4\nO1\nO3\nO2\n");
}

#[test]
fn where_and_by_together() {
    let d = seeded();
    let src = "for each order in orders where order.status = 'OPEN' by order.amount desc\n   print order.id\nnext order\n";
    assert_eq!(ok(src, &d), "O1\nO3\n");
}

#[test]
fn the_condition_is_taken_before_the_loop_so_the_body_cannot_change_it() {
    let d = seeded();
    let src = "limit = 80\nfor each order in orders where order.amount > limit\n   limit = 1000\n   print order.id\nnext order\n";
    assert_eq!(ok(src, &d), "O1\nO2\n");
}

#[test]
fn exit_and_continue_work_in_a_loop_over_a_file() {
    let d = seeded();
    let src = "for each order in orders\n   if order.id = 'O2' then continue\n   if order.id = 'O4' then exit for\n   print order.id\nnext order\n";
    assert_eq!(ok(src, &d), "O1\nO3\n");
}

#[test]
fn a_loop_over_a_file_that_is_empty_runs_no_times() {
    let d = seeded();
    assert_eq!(ok("n = 0\nfor each s in scratch\n   n = n + 1\nnext s\nprint n\n", &d), "0\n");
}

#[test]
fn for_each_over_a_group_gives_the_row_and_over_a_list_field_the_tag() {
    let d = seeded();
    let src = "order = read(orders, 'O1')\nfor each line in order.lines\n   print line.product : ' ' : line.qty\nnext line\nfor each tag in order.tags\n   print tag\nnext tag\n";
    assert_eq!(ok(src, &d), "pen 2\nink 5\nred\nblue\n");
}

#[test]
fn for_each_over_a_group_with_where_and_by() {
    let d = seeded();
    let src = "order = read(orders, 'O1')\nfor each line in order.lines where line.qty > 1 by line.product\n   print line.product\nnext line\n";
    assert_eq!(ok(src, &d), "ink\npen\n");
}

#[test]
fn select_gives_a_list_of_ids() {
    let d = seeded();
    let src = "ids = select(order in orders where order.status = 'OPEN')\nprint count(ids)\nfor each id in ids\n   print id\nnext id\nprint join(ids, ',')\n";
    assert_eq!(ok(src, &d), "2\nO1\nO3\nO1,O3\n");
    assert_eq!(ok("ids = select(order in orders where order.status = 'NOPE')\nprint count(ids)\n", &d), "0\n");
}

#[test]
fn count_over_a_group_and_over_a_file() {
    let d = seeded();
    let src = "o = read(orders, 'O1')\nprint count(line in o.lines where line.qty > 3)\nprint count(line in o.lines)\nprint count(order in orders where order.amount > 80)\n";
    assert_eq!(ok(src, &d), "1\n2\n2\n");
    assert_eq!(ok("o = read(orders, 'O4')\nprint count(line in o.lines where line.qty > 3)\n", &d), "0\n");
}

#[test]
fn sum_over_rows_with_a_value_and_a_filter() {
    let d = seeded();
    let src = "o = read(orders, 'O1')\nprint sum(line.qty * line.price for line in o.lines)\nprint sum(line.qty * line.price for line in o.lines where line.qty > 2)\nprint sum(line.qty for line in o.lines where line.qty > 100)\n";
    assert_eq!(ok(src, &d), "23\n20\n0\n");
}

#[test]
fn any_every_no_over_rows() {
    let d = seeded();
    let src = "o = read(orders, 'O1')\nprint any(line.qty > 4 for line in o.lines)\nprint any(line.qty > 9 for line in o.lines)\nprint every(line.qty > 0 for line in o.lines)\nprint every(line.qty > 2 for line in o.lines)\nprint no(line.price = 0 for line in o.lines)\nprint no(line.qty = 5 for line in o.lines)\n";
    assert_eq!(ok(src, &d), "1\n0\n1\n0\n1\n0\n");
}

#[test]
fn over_no_rows_every_is_false_any_is_false_no_is_true() {
    let d = seeded();
    let src = "o = read(orders, 'O4')\nprint every(line.qty > 0 for line in o.lines)\nprint any(line.qty > 0 for line in o.lines)\nprint no(line.qty > 0 for line in o.lines)\nprint count(line in o.lines)\nprint sum(line.qty for line in o.lines)\n";
    assert_eq!(ok(src, &d), "0\n0\n1\n0\n0\n");
}

#[test]
fn every_and_any_with_a_filter() {
    let d = seeded();
    let src = "o = read(orders, 'O1')\nprint every(line.qty > 4 for line in o.lines where line.product = 'ink')\nprint any(line.qty > 4 for line in o.lines where line.product = 'pen')\n";
    assert_eq!(ok(src, &d), "1\n0\n");
}

#[test]
fn a_quantifier_in_front_of_one_comparison_of_a_list_or_a_column() {
    let d = seeded();
    let src = "o = read(orders, 'O1')\nif any o.tags = 'red' then print 'red'\nif every o.lines.qty > 0 then print 'all positive'\nif no o.lines.qty > 9 then print 'none big'\nif any o.tags = 'green' then print 'green'\n";
    assert_eq!(ok(src, &d), "red\nall positive\nnone big\n");
}

#[test]
fn a_quantifier_in_a_where() {
    let d = seeded();
    let src = "for each order in orders where any order.tags = 'red'\n   print order.id\nnext order\nfor each order in orders where every order.lines.qty > 3\n   print order.id\nnext order\n";
    // every over no rows is false: O4 has no lines
    assert_eq!(ok(src, &d), "O1\nO3\nO2\n");
}

#[test]
fn like_and_matches_regex() {
    let d = seeded();
    let src = "for each order in orders where order.status like 'O%'\n   print order.id\nnext order\nfor each order in orders where order.status not like '%EN'\n   print order.id\nnext order\nprint ('abc123' matches regex '[a-z]+[0-9]+')\nprint ('abc' matches regex '^[0-9]+$')\nprint ('A_C' like 'A\\_C')\nprint ('ABC' like 'A_C')\n";
    assert_eq!(ok(src, &d), "O1\nO3\nO2\nO4\n1\n0\n1\n1\n");
}

#[test]
fn matches_regex_finds_the_pattern_anywhere_unless_it_is_anchored() {
    let d = seeded();
    assert_eq!(ok("print ('xabcx' matches regex 'abc')\nprint ('xabcx' matches regex '^abc$')\nprint ('' like '%')\nprint ('a' like '')\n", &d), "1\n0\n1\n0\n");
    // an Invalid value matches no test, `not` included
    let src = "x = parse('nope', 'number(2)')\nprint (x like '%')\nprint (x not like '%')\n";
    assert_eq!(ok(src, &d), "0\n0\n");
}

#[test]
fn starts_with_in_a_where() {
    let d = seeded();
    let src = "for each order in orders where starts_with(order.status, 'SH')\n   print order.id\nnext order\n";
    assert_eq!(ok(src, &d), "O2\n");
}

#[test]
fn is_empty_in_a_where() {
    let d = seeded();
    let src = "for each order in orders where order.tags is empty\n   print order.id\nnext order\n";
    assert_eq!(ok(src, &d), "O4\n");
}

#[test]
fn a_ref_is_followed_in_a_where() {
    let d = seeded();
    let src = "for each order in orders where order.customer.name = 'Beta'\n   print order.id\nnext order\n";
    assert_eq!(ok(src, &d), "O2\nO4\n");
}

#[test]
fn sum_join_and_count_over_a_list_and_a_column() {
    let d = seeded();
    let src = "o = read(orders, 'O1')\nprint sum(o.lines.qty)\nprint join(o.lines.product, ',')\nprint count(o.tags)\nprint o.lines..count\nprint o.lines.qty..count\n";
    assert_eq!(ok(src, &d), "7\npen,ink\n2\n2\n2\n");
}

#[test]
fn a_file_can_be_walked_inside_a_routine_and_loops_nest() {
    let d = seeded();
    let src = "for each c in customers\n   n = count(order in orders where order.customer = c.id)\n   print c.name : ' ' : n\nnext c\n";
    assert_eq!(ok(src, &d), "Acme 2\nBeta 2\n");
}

#[test]
fn the_body_may_write_the_rows_it_walks() {
    let d = seeded();
    let src = "for each order in orders where order.status = 'OPEN'\n   order.status = 'DONE'\n   write order\nnext order\nprint count(o in orders where o.status = 'DONE')\n";
    assert_eq!(ok(src, &d), "2\n");
}

#[test]
fn a_walk_skips_a_row_deleted_while_it_runs() {
    let d = seeded();
    let src = "for each order in orders\n   if order.id = 'O1' then delete orders, 'O2'\n   print order.id\nnext order\n";
    assert_eq!(ok(src, &d), "O1\nO3\nO4\n");
}

#[test]
fn an_unknown_file_names_the_nearest() {
    let d = seeded();
    let e = code("for each o in ordres\n   print o.id\nnext o\n", &d);
    assert!(e.code.starts_with("file.unknown") && e.message.contains("orders"), "{:?}", e);
}

#[test]
fn an_unknown_field_in_a_where_stops_naming_the_nearest() {
    let d = seeded();
    let e = code("for each order in orders where order.statuss = 'OPEN'\n   print order.id\nnext order\n", &d);
    assert!(e.code == "field.unknown" && e.message.contains("status"), "{:?}", e);
}

#[test]
fn the_old_for_each_over_a_list_or_a_text_still_works() {
    let d = seeded();
    assert_eq!(ok("for each x in ['a', 'b']\n   print x\nnext x\nfor each y in 'p' : fm : 'q'\n   print y\nnext y\n", &d), "a\nb\np\nq\n");
}

#[test]
fn a_bare_comparison_of_a_list_stops_naming_the_quantifiers() {
    let d = seeded();
    let e = code("o = read(orders, 'O1')\nif o.tags = 'red' then print 1\n", &d);
    assert!(e.code == "value.wrong_kind" && e.message.contains("any") && e.message.contains("every"), "{:?}", e);
    let e = code("o = read(orders, 'O1')\nprint (o.lines.qty > 3)\n", &d);
    assert_eq!(e.code, "value.wrong_kind");
    // a bare `catch` takes it (the data's error, not the program's)
    let src = "o = read(orders, 'O1')\ntry\n   if o.tags = 'red' then print 1\ncatch as err\n   print 'caught ':err.code\nend try\n";
    assert_eq!(ok(src, &d), "caught value.wrong_kind\n");
}

#[test]
fn the_name_of_a_loop_may_be_bound_again_once_the_loop_is_over() {
    let d = seeded();
    let src = "for each order in orders where order.status = 'OPEN'\n   print order.id\nnext order\nids = select(order in orders where order.status = 'SHIPPED')\nprint join(ids, ',')\nfor each order in orders where order.id = 'O4'\n   print order.status\nnext order\n";
    assert_eq!(ok(src, &d), "O1\nO3\nO2\nCANCELLED\n");
}

#[test]
fn a_safe_function_of_the_program_may_be_called_in_a_where() {
    let d = seeded();
    let src = "for each order in orders where big(order.amount)\n   print order.id\nnext order\nsafe function big(x)\n   return x > 100\nend function\n";
    // (the routines of a program stand after its main part)
    assert_eq!(ok(src, &d), "O2\n");
}

#[test]
fn a_loop_inside_a_loop_walks_the_rows_of_each() {
    let d = seeded();
    let src = "for each c in customers\n   for each order in orders where order.customer = c.id by order.amount desc\n      print c.name : ' ' : order.id\n   next order\nnext c\n";
    assert_eq!(ok(src, &d), "Acme O1\nAcme O3\nBeta O2\nBeta O4\n");
}

#[test]
fn a_loop_over_the_ids_of_select_reads_each_row() {
    let d = seeded();
    let src = "ids = select(x in orders where x.amount > 80)\nfor each id in ids\n   order = read(orders, id)\n   print id : ' ' : order.status\nnext id\n";
    assert_eq!(ok(src, &d), "O1 OPEN\nO2 SHIPPED\n");
}

#[test]
fn the_rows_of_a_loop_with_where_are_fixed_before_the_body_runs() {
    let d = seeded();
    // the body deletes a row that matched: the walk still skips it, and the rows it creates are not visited
    let src = "n = 0\nfor each order in orders where order.status = 'OPEN'\n   n = n + 1\n   if order.id = 'O1' then delete orders, 'O3'\n   x = new(orders)\n   x.status = 'OPEN'\n   write x to 'Z' : n\nnext order\nprint n\n";
    assert_eq!(ok(src, &d), "1\n");
}

#[test]
fn a_list_of_numbers_is_walked_with_where_and_by() {
    let d = seeded();
    let src = "for each n in [5, 3, 9, 1] where n > 2 by n desc\n   print n\nnext n\n";
    assert_eq!(ok(src, &d), "9\n5\n3\n");
}
