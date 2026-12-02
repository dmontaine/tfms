// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Names stage 6 (formulas), end to end against a real database: the formula language as a computed field's text, its values
//! through queries, the row formulas, refs followed, Invalid, `stored`, `EVAL`, the `safe` functions of a module, the step budget,
//! the drop guard, and BASIC reading a computed member of a record.
mod common;

use basic_compile::Deployment;
use basic_vm::*;
use crypto::SecretKey;
use query::{Engine, Input, OpenHost, Output, Params, QueryError, ResultSet, RunCtx};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use text::json;

static N: AtomicU32 = AtomicU32::new(0);
/// One evaluator per process: the tests take turns installing theirs.
static GATE: Mutex<()> = Mutex::new(());

struct Env {
    dir: PathBuf,
    db: db::Database,
    eng: Engine,
    _g: std::sync::MutexGuard<'static, ()>,
}

fn rec(fields: &[&str]) -> Vec<u8> {
    fields.join("\u{1d}").into_bytes()
}

const MODULE: &str = "safe function fee_for(n) as number\n   if n > 10 then return 0\n   return 2.5\nend function\n\nfunction not_safe(n)\n   return n\nend function\n";

impl Env {
    fn new() -> Env {
        let g = GATE.lock().unwrap_or_else(|e| e.into_inner());
        let mut dep = Deployment::new();
        dep.set_sources(Arc::new(BTreeMap::from([("formulas".to_string(), MODULE.to_string())])));
        basic_vm::computed::install(dep);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir = PathBuf::from(format!("/tmp/tfmd-s6-{}-{}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = db::Database::create(&dir.join("t"), &SecretKey::generate()).unwrap();
        let e = Env { dir, db, eng: Engine::new(), _g: g };
        e.op(r#"{"op":"create_file","file":"customers"}"#);
        e.op(r#"{"op":"define_field","file":"customers","name":"name","pos":1,"type":"text"}"#);
        e.op(r#"{"op":"define_field","file":"customers","name":"vat_rate","pos":2,"type":"number(2)"}"#);
        e.op(r#"{"op":"create_file","file":"orders"}"#);
        e.op(r#"{"op":"define_field","file":"orders","name":"odate","pos":1,"type":"date"}"#);
        e.op(r#"{"op":"define_field","file":"orders","name":"amount","pos":2,"type":"number(2)"}"#);
        e.op(r#"{"op":"define_field","file":"orders","name":"status","pos":3,"type":"text"}"#);
        e.op(r#"{"op":"define_field","file":"orders","name":"customer","pos":4,"type":"ref","ref":{"file":"customers","reverse":"orders_placed"}}"#);
        e.op(r#"{"op":"define_field","file":"orders","name":"product","pos":5,"type":"text","list":true,"group":"lines"}"#);
        e.op(r#"{"op":"define_field","file":"orders","name":"qty","pos":6,"type":"integer","list":true,"group":"lines"}"#);
        e.op(r#"{"op":"define_field","file":"orders","name":"price","pos":7,"type":"number(2)","list":true,"group":"lines"}"#);
        e.put("customers", "C1", rec(&["Ann", "0.20"]));
        e.put("orders", "O1", rec(&["20261123", "100.00", "OPEN", "C1", "pen\u{1e}ink", "2\u{1e}5", "3.50\u{1e}1.25"]));
        e.put("orders", "O2", rec(&["20261124", "abc", "OPEN", "", "pad", "4", "2.00"]));
        e
    }

    fn try_op(&self, j: &str) -> Result<json::Json, catalog::Error> {
        self.db.catalog().apply("tester", "local", &json::parse(j).unwrap())
    }

    fn op(&self, j: &str) {
        self.try_op(j).unwrap_or_else(|e| panic!("{} failed: {}", j, e));
    }

    /// A formula as a computed field.
    fn formula(&self, file: &str, name: &str, ty: &str, text: &str, extra: &str) -> Result<json::Json, catalog::Error> {
        let j = format!(
            r#"{{"op":"define_field","file":"{}","name":"{}","type":"{}","computed":{{"expr":{},"mode":"{}"}}{}}}"#,
            file,
            name,
            ty,
            json::Json::Str(text.to_string()).to_text(),
            if extra.contains("stored") { "stored" } else { "virtual" },
            extra.replace("stored", "")
        );
        self.try_op(&j)
    }

    fn ks(&self, file: &str) -> u32 {
        self.db.catalog().state().files[file].row.ks
    }

    fn put(&self, file: &str, id: &str, data: Vec<u8>) {
        let mut s = self.db.session();
        s.write(self.ks(file), id.as_bytes(), &data).unwrap();
    }

    fn run(&self, sentence: &str) -> Result<Output, QueryError> {
        let st = self.db.catalog().state();
        let snap = self.db.store().snapshot().unwrap();
        let mut ctx = RunCtx::default();
        self.eng.run(&snap.as_ref(), &st, &OpenHost, "tester", Input::Sentence(sentence), &Params::new(), &mut ctx)
    }

    fn q(&self, sentence: &str) -> Output {
        self.run(sentence).unwrap_or_else(|e| panic!("{}: {}", sentence, e))
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn col(rs: &ResultSet, name: &str) -> Vec<String> {
    let i = rs.columns.iter().position(|c| c.name.eq_ignore_ascii_case(name)).unwrap_or_else(|| panic!("no column {}", name));
    rs.rows
        .iter()
        .map(|r| {
            let mut v = Vec::new();
            r[i].flat(&mut v);
            v.join(";")
        })
        .collect()
}

fn basic(e: &Env, src: &str) -> String {
    let mut vm = common::build_vm(src);
    vm.set_db(DbContext { db: e.db.txn().clone(), session: e.db.session(), catalog: e.db.catalog().clone() });
    let buf = SharedBuffer::new();
    vm.set_output(Box::new(buf.clone()));
    match vm.run() {
        Ok(Outcome::Finished) => buf.text(),
        other => panic!("the program did not finish: {:?} {}", other, buf.text()),
    }
}

#[test]
fn rows_195_198_a_formula_body_with_a_row_formula_a_ref_and_a_case() {
    let e = Env::new();
    e.formula("orders", "cost", "number(2)", "qty * price", r#","group":"lines","list":true"#).expect("a row formula");
    e.formula("orders", "order_total", "number(2)", "subtotal = sum(lines.cost)\ntax = round(subtotal * customer.vat_rate, 2)\nreturn subtotal + tax", "").expect("a body");
    e.formula("orders", "size", "text", "begin case\n   case amount >= 100\n      return 'medium'\n   case else\n      return 'small'\nend case", "").expect("a case");
    e.formula("orders", "n_big", "integer", "n = 0\nfor each line in lines\n   if line.qty > 3 then n += 1\nnext line\nreturn n", "").expect("for each");
    e.formula("orders", "has_pen", "boolean", "return any(line.product = 'pen' for line in lines)", "").expect("any ... for");
    e.formula("orders", "label", "text", "return '#' : id : ' ' : status", "").expect("concatenation");
    let out = e.q("LIST orders cost order_total size n_big label BY ID");
    // row 219: one parallel list per record
    assert_eq!(col(&out.result, "cost"), vec!["7.00;6.25", "8.00"]);
    // 13.25 and the tax of 20% over it; the second order has no customer: no tax
    assert_eq!(col(&out.result, "order_total"), vec!["15.90", "8.00"]);
    assert_eq!(col(&out.result, "size")[0], "medium");
    assert_eq!(col(&out.result, "n_big"), vec!["1", "1"]);
    assert_eq!(col(&out.result, "label"), vec!["#O1 OPEN", "#O2 OPEN"]);
    // row 218: by name in WHERE, BY and TOTAL
    let out = e.q(r#"LIST orders size WHERE size = "medium""#);
    assert_eq!(col(&out.result, "ID"), vec!["O1"]);
    let out = e.q("LIST orders order_total BY order_total DESC");
    assert_eq!(col(&out.result, "ID"), vec!["O1", "O2"]);
    let out = e.q("SUM orders order_total");
    let first = out.result.columns[0].name.clone();
    assert_eq!(col(&out.result, &first), vec!["23.90"]);
}

#[test]
fn row_217_arithmetic_over_an_invalid_value_is_invalid_and_a_case_over_it_goes_to_else() {
    let e = Env::new();
    e.formula("orders", "amount_x2", "number(2)", "amount * 2", "").unwrap();
    e.formula("orders", "kind", "text", "begin case\n   case amount > 50\n      return 'big'\n   case else\n      return 'other'\nend case", "").unwrap();
    // O2 holds the text `abc` as its amount
    let out = e.q("LIST orders amount_x2 WHERE amount_x2 IS INVALID");
    assert_eq!(col(&out.result, "ID"), vec!["O2"]);
    let out = e.q("LIST orders kind BY ID");
    assert_eq!(col(&out.result, "kind"), vec!["big", "other"]);
}

#[test]
fn rows_214_216_stored_is_recomputed_in_the_commit_and_never_reads_the_clock_or_a_ref() {
    let e = Env::new();
    e.formula("orders", "amount_x2s", "number(2)", "amount * 2", "stored").expect("stored over the record's own fields");
    e.op(r#"{"op":"alter_field","file":"orders","name":"amount_x2s","indexed":true}"#);
    let out = e.q("LIST orders amount_x2s WHERE amount_x2s = 200");
    assert_eq!(col(&out.result, "ID"), vec!["O1"]);
    assert!(out.indexes_used.iter().any(|i| i.to_lowercase().contains("amount_x2s")), "{:?}", out.indexes_used);
    // a write recomputes it
    e.put("orders", "O3", rec(&["20261125", "7.00", "OPEN"]));
    let out = e.q("LIST orders amount_x2s WHERE ID = \"O3\"");
    assert_eq!(col(&out.result, "amount_x2s"), vec!["14.00"]);
    // refused: the clock, a ref, a function of yours
    let r = e.formula("orders", "t1", "date", "today()", "stored").unwrap_err().to_string();
    assert!(r.contains("clock") || r.contains("volatile") || r.contains("today"), "{}", r);
    let r = e.formula("orders", "t2", "text", "customer.name", "stored").unwrap_err().to_string();
    assert!(r.contains("ref") || r.contains("virtual") || r.contains("follow"), "{}", r);
    let r = e.formula("orders", "t3", "number(2)", "amount + fee_for(1)", "stored").unwrap_err().to_string();
    assert!(r.contains("virtual"), "{}", r);
    // virtual: computed when read, and the catalog says which
    e.formula("orders", "today_f", "date", "today()", "").expect("virtual over the clock");
    let shown = e.db.catalog().state();
    let st = shown.files["orders"].def.as_ref().unwrap();
    assert!(st.field("today_f").unwrap().is_virtual());
    let desc = catalog::schema::describe(&shown, &|_| true).to_text();
    assert!(desc.contains(r#""volatile":true"#) && desc.contains(r#""stored":true"#) && desc.contains(r#""heavy":false"#), "{}", desc);
}

#[test]
fn rows_201_212_a_formula_calls_the_safe_functions_of_a_module_and_no_other() {
    let e = Env::new();
    e.formula("orders", "quote", "number(2)", "amount + fee_for(count(lines))", "").expect("a safe function");
    let out = e.q("LIST orders quote BY ID");
    assert_eq!(col(&out.result, "quote")[0], "102.50");
    let r = e.formula("orders", "bad", "number(2)", "amount + not_safe(1)", "").unwrap_err().to_string();
    assert!(r.contains("safe"), "{}", r);
    let r = e.formula("orders", "bad", "number(2)", "amount + nobody(1)", "").unwrap_err().to_string();
    assert!(r.contains("safe"), "{}", r);
}

#[test]
fn row_220_eval_is_an_ad_hoc_column_in_the_same_language() {
    let e = Env::new();
    // (a formula of several lines, written in the sentence's quotes)
    let out = e.q("LIST orders EVAL \"qty_total = sum(lines.qty)\nreturn qty_total * 2\" BY ID");
    let v = col(&out.result, "eval");
    assert_eq!(v, vec!["14", "8"]);
    let out = e.q(r#"LIST orders status EVAL "amount * 2" WHERE ID = "O1""#);
    assert!(col(&out.result, "eval").iter().any(|c| c.starts_with("200")), "{:?}", out.result.columns);
    // an unsafe EVAL is refused as a formula is
    let err = e.run("LIST orders EVAL \"o = read(orders, 'O1')\nreturn 1\"").err().expect("refused");
    assert!(err.to_string().contains("safe") || err.to_string().contains("not allowed"), "{}", err);
}

#[test]
fn rows_225_basic_reads_a_computed_member_and_never_assigns_it() {
    let e = Env::new();
    e.formula("orders", "cost", "number(2)", "qty * price", r#","group":"lines","list":true"#).unwrap();
    e.formula("orders", "order_total", "number(2)", "return sum(lines.cost)", "").unwrap();
    let out = basic(&e, "order = read(orders, 'O1')\nprint order.order_total\nprint order.lines[2].cost\nprint order.lines.cost[1]\n");
    assert_eq!(out, "13.25\n6.25\n7.00\n");
    // assigning is a run-time refusal naming `computed` (and a compile error when the catalog is known: see the checker's test)
    let mut vm = common::build_vm("order = read(orders, 'O1')\norder.order_total = 5\n");
    vm.set_db(DbContext { db: e.db.txn().clone(), session: e.db.session(), catalog: e.db.catalog().clone() });
    match vm.run() {
        Err(err) => assert!(err.to_string().contains("computed"), "{}", err),
        Ok(o) => panic!("assigned a computed member: {:?}", o),
    }
}

#[test]
fn rows_224_230_the_drop_guard_names_the_reader_and_heavy_is_a_mark_a_person_gives() {
    let e = Env::new();
    e.formula("orders", "order_total", "number(2)", "return amount + customer.vat_rate", "").unwrap();
    let r = e.try_op(r#"{"op":"drop_field","file":"orders","name":"amount"}"#).unwrap_err().to_string();
    assert!(r.contains("order_total"), "{}", r);
    // a field of another file that a path follows
    let r = e.try_op(r#"{"op":"drop_field","file":"customers","name":"vat_rate"}"#).unwrap_err().to_string();
    assert!(r.contains("orders.order_total"), "{}", r);
    // the heavy mark is carried by the catalog document
    e.op(r#"{"op":"alter_field","file":"orders","name":"order_total","computed":{"heavy":true}}"#);
    let d = catalog::schema::describe(&e.db.catalog().state(), &|_| true).to_text();
    let i = d.find(r#""name":"order_total""#).expect("the field");
    assert!(d[i..].contains(r#""heavy":true"#), "{}", &d[i..i + 600.min(d.len() - i)]);
}

#[test]
fn formula_limits_are_enforced() {
    for id in ["files.formula_steps", "files.formula_ref_hops"] {
        assert!(limits::ALL.iter().any(|l| l.id == id), "{} is a row of the registry", id);
    }
    let e = Env::new();
    // a formula that turns for ever stops at the budget, as an Invalid-free refusal naming formula_steps
    e.formula("orders", "spin", "integer", "n = 0\nfor i = 1 to 100000000\n   n += 1\nnext i\nreturn n", "").expect("a loop with an end is a formula");
    let r = e.run("LIST orders spin").err().expect("stopped");
    assert!(r.to_string().contains("formula_steps"), "{}", r);
}

// ---------------------------------------------------------------- fix round 1 (30 Nov 2026)

impl Env {
    /// A second customer, a `tags` list and three more orders: O3 and O4 of the customer C2 (Zurich Bikes), O5 of C1.
    fn more(&self) {
        self.op(r#"{"op":"define_field","file":"orders","name":"tags","pos":8,"type":"text","list":true}"#);
        self.put("customers", "C2", rec(&["Zurich Bikes", "0.10"]));
        self.put("orders", "O3", rec(&["20261125", "30.00", "OPEN", "C2", "bell", "9", "1.00", "red\u{1e}blue"]));
        self.put("orders", "O4", rec(&["20261126", "40.00", "SHIPPED", "C2", "lamp", "1", "4.00", "blue"]));
        self.put("orders", "O5", rec(&["20261127", "50.00", "OPEN", "C1", "seat", "1", "9.00"]));
    }
}

#[test]
fn row_200_the_quantifier_prefix_and_the_value_shape_in_a_formula_and_a_query() {
    let e = Env::new();
    e.more();
    e.formula("orders", "big_any", "boolean", "any lines.qty > 4", "").expect("the prefix form in a one-line formula");
    e.formula("orders", "all_pos", "boolean", "return every lines.qty > 1", "").expect("every, with a return");
    e.formula("orders", "none_big", "boolean", "no lines.qty > 4", "").expect("no");
    e.formula("orders", "is_red", "boolean", "any tags = 'red'", "").expect("a list field");
    e.formula("orders", "big_for", "boolean", "any(line.qty > 4 for line in lines)", "").expect("the value shape");
    let out = e.q("LIST orders big_any big_for none_big all_pos is_red BY ID");
    // O1 (qty 2, 5) and O3 (9) have a quantity above 4; the others none
    let truth = |name: &str| -> Vec<bool> { col(&out.result, name).iter().map(|s| s == "1" || s.eq_ignore_ascii_case("true")).collect() };
    assert_eq!(truth("big_any"), vec![true, false, true, false, false], "{:?}", col(&out.result, "big_any"));
    assert_eq!(truth("big_for"), truth("big_any"), "the two shapes agree");
    assert_eq!(truth("none_big"), vec![false, true, false, true, true]);
    assert_eq!(truth("all_pos"), vec![true, true, true, false, false]);
    assert_eq!(truth("is_red"), vec![false, false, true, false, false]);
    // in a query: both shapes pick the same rows
    let a = e.q("LIST orders WHERE any lines.qty > 4 BY ID");
    assert_eq!(col(&a.result, "ID"), vec!["O1", "O3"]);
    let b = e.q("LIST orders WHERE any(line.qty > 4 for line in lines) BY ID");
    assert_eq!(col(&b.result, "ID"), vec!["O1", "O3"]);
    let c = e.q("LIST orders WHERE any tags = \"red\" BY ID");
    assert_eq!(col(&c.result, "ID"), vec!["O3"]);
    let d = e.q("LIST orders WHERE every lines.qty > 1 BY ID");
    assert_eq!(col(&d.result, "ID"), vec!["O1", "O2", "O3"]);
}

#[test]
fn row_200_first_of_a_group_and_its_member() {
    let e = Env::new();
    e.more();
    e.formula("orders", "first_product", "text", "first(lines).product", "").expect("first(lines).product");
    e.formula("orders", "first_qty", "integer", "return first(lines).qty", "").expect("first with a return");
    let out = e.q("LIST orders first_product first_qty BY ID");
    assert_eq!(col(&out.result, "first_product"), vec!["pen", "pad", "bell", "lamp", "seat"]);
    assert_eq!(col(&out.result, "first_qty"), vec!["2", "4", "9", "1", "1"]);
}

#[test]
fn row_200_first_and_last_of_an_empty_group_are_empty_and_never_stop_a_query() {
    let e = Env::new();
    e.more();
    // O6 has no rows in its group and no tags at all
    e.put("orders", "O6", rec(&["20261128", "60.00", "OPEN", "C1"]));
    e.formula("orders", "first_product", "text", "first(lines).product", "").unwrap();
    e.formula("orders", "last_product", "text", "return last(lines).product", "").unwrap();
    e.formula("orders", "first_qty", "integer", "first(lines).qty", "").unwrap();
    e.formula("orders", "first_tag", "text", "first(tags)", "").unwrap();
    e.formula("orders", "last_tag", "text", "last(tags)", "").unwrap();
    // a LIST with no columns lists every field, computed ones included, and completes
    let out = e.q("LIST orders BY ID");
    assert_eq!(col(&out.result, "ID").len(), 6);
    let out = e.q("LIST orders first_product last_product first_qty first_tag last_tag BY ID");
    assert_eq!(col(&out.result, "first_product"), vec!["pen", "pad", "bell", "lamp", "seat", ""]);
    assert_eq!(col(&out.result, "last_product"), vec!["ink", "pad", "bell", "lamp", "seat", ""]);
    assert_eq!(col(&out.result, "first_qty")[5], "");
    assert_eq!(col(&out.result, "first_tag"), vec!["", "", "red", "blue", "", ""]);
    assert_eq!(col(&out.result, "last_tag"), vec!["", "", "blue", "blue", "", ""]);
    // through the record as the API shows it
    let st = e.db.catalog().state();
    let f = st.files["orders"].def.as_ref().unwrap().field("first_product").unwrap().clone();
    let a = catalog::computed::compute_answer(&st, "orders", &f, b"O6", &rec(&["20261128", "60.00", "OPEN", "C1"]), std::time::Duration::from_secs(5), 0).expect("an empty group is no error");
    assert_eq!(a.text, "");
}

#[test]
fn rows_80_94_95_a_formula_past_the_light_memory_is_an_error_naming_the_limit_and_heavy_and_a_field_marked_heavy_runs() {
    let e = Env::new();
    e.more();
    e.formula("orders", "big", "integer", "b = space(33554432) : '1'\nreturn len(b)", "").unwrap();
    let st = e.db.catalog().state();
    let f = st.files["orders"].def.as_ref().unwrap().field("big").unwrap().clone();
    let r = rec(&["20261128", "60.00", "OPEN", "C1"]);
    let err = catalog::computed::compute_answer(&st, "orders", &f, b"O6", &r, std::time::Duration::from_secs(5), 0).expect_err("32 MiB and a character is past the light limit: never an empty answer");
    assert!(err.contains("sys.limit.memory") && err.contains("run.light_memory") && err.contains("heavy"), "{}", err);
    // a query that needs it is refused too (never an empty column)
    assert!(e.run("LIST orders big BY ID").is_err());
    // declared heavy it has the memory of a run
    e.op(r#"{"op":"alter_field","file":"orders","name":"big","computed":{"heavy":true}}"#);
    let st = e.db.catalog().state();
    let f = st.files["orders"].def.as_ref().unwrap().field("big").unwrap().clone();
    let a = catalog::computed::compute_answer(&st, "orders", &f, b"O6", &r, std::time::Duration::from_secs(5), 0).expect("a heavy-marked field has the full memory");
    assert_eq!(a.text, "33554433");
    // and a formula that stays under the light limit needs no mark
    e.formula("orders", "small", "integer", "b = space(1000000) : '1'\nreturn len(b)", "").unwrap();
    let st = e.db.catalog().state();
    let f = st.files["orders"].def.as_ref().unwrap().field("small").unwrap().clone();
    assert_eq!(catalog::computed::compute_answer(&st, "orders", &f, b"O6", &r, std::time::Duration::from_secs(5), 0).unwrap().text, "1000001");
}

#[test]
fn rows_214_216_230_heavy_and_volatile_are_read_from_the_formula() {
    let e = Env::new();
    e.formula("orders", "amount_x2", "number(2)", "amount * 2", "").unwrap();
    e.formula("orders", "cost", "number(2)", "qty * price", r#","group":"lines","list":true"#).unwrap();
    e.formula("orders", "order_total", "number(2)", "return sum(lines.cost)", "").unwrap();
    e.formula("orders", "cust_name", "text", "customer.name", "").unwrap();
    e.formula("orders", "today_f", "date", "today()", "").unwrap();
    let doc = json::parse(&catalog::schema::describe(&e.db.catalog().state(), &|_| true).to_text()).unwrap();
    let entry = |name: &str| -> json::Json {
        fn find(j: &json::Json, name: &str) -> Option<json::Json> {
            match j {
                json::Json::Obj(v) => {
                    if v.iter().any(|(k, x)| k == "name" && matches!(x, json::Json::Str(s) if s == name)) && v.iter().any(|(k, _)| k == "stored") {
                        return Some(j.clone());
                    }
                    v.iter().find_map(|(_, x)| find(x, name))
                }
                json::Json::Arr(a) => a.iter().find_map(|x| find(x, name)),
                _ => None,
            }
        }
        find(&doc, name).unwrap_or_else(|| panic!("no entry {}", name))
    };
    let flag = |name: &str, k: &str| match entry(name) {
        json::Json::Obj(v) => v.iter().find(|(m, _)| m == k).map(|(_, x)| matches!(x, json::Json::Bool(true))).unwrap_or_else(|| panic!("{} has no {}", name, k)),
        _ => unreachable!(),
    };
    // by the formula's own text - no flag was given
    // (N5, 1 Dec 2026: `heavy` is the declared mark only; the inference from the text is `heavy_suggested`)
    assert!(!flag("amount_x2", "heavy_suggested"), "a formula over the record's own scalars is not heavy");
    assert!(flag("order_total", "heavy_suggested"), "a formula that walks a group is heavy");
    assert!(flag("cust_name", "heavy_suggested"), "a formula that follows a ref is heavy");
    assert!(!flag("order_total", "heavy") && !flag("cust_name", "heavy"), "nothing was declared heavy");
    assert!(!flag("amount_x2", "volatile") && !flag("order_total", "volatile"));
    assert!(flag("today_f", "volatile"), "a formula that reads the clock is volatile");
    assert!(!flag("today_f", "heavy_suggested"));
}

#[test]
fn decision_10_a_formula_never_reads_a_sensitive_or_encrypted_field_and_says_so() {
    let e = Env::new();
    // defined over a field that is already sensitive: refused naming the field and why, with a safe word
    e.op(r#"{"op":"alter_field","file":"orders","name":"status","sensitive":true}"#);
    let r = e.formula("orders", "st", "text", "status", "").unwrap_err().to_string();
    assert!(r.contains("status") && r.contains("sensitive") && (r.contains("not allowed") || r.contains("may not")), "{}", r);
    e.op(r#"{"op":"alter_field","file":"orders","name":"status","sensitive":false}"#);
    // a ref into a file that is sensitive
    e.op(r#"{"op":"set_sensitive","file":"customers","sensitive":true}"#);
    let r = e.formula("orders", "cn", "text", "customer.name", "").unwrap_err().to_string();
    assert!(r.contains("customers") && r.contains("sensitive") && (r.contains("not allowed") || r.contains("may not")), "{}", r);
    e.op(r#"{"op":"set_sensitive","file":"customers","sensitive":false}"#);
    // defined while the file was open to formulas; the file is marked sensitive afterwards: the run says so - Invalid, not empty
    e.formula("orders", "cn", "text", "customer.name", "").expect("customers is not sensitive now");
    e.formula("orders", "vr", "number(2)", "customer.vat_rate", "").expect("customers is not sensitive now");
    let out = e.q("LIST orders cn vr WHERE ID = \"O1\"");
    assert_eq!(col(&out.result, "cn"), vec!["Ann"]);
    assert_eq!(col(&out.result, "vr"), vec!["0.20"]);
    e.op(r#"{"op":"set_sensitive","file":"customers","sensitive":true}"#);
    let out = e.q("LIST orders vr WHERE vr IS INVALID");
    assert_eq!(col(&out.result, "ID"), vec!["O1"], "the value is Invalid where the ref leads into a sensitive file");
    // ... and it says why, never an empty value
    let out = e.q("LIST orders cn WHERE ID = \"O1\"");
    let v = col(&out.result, "cn");
    assert!(v[0].contains("sensitive") && v[0].contains("may not"), "{:?}", v);
}

#[test]
fn row_218_a_ref_followed_with_the_dot_in_where_filters() {
    let e = Env::new();
    e.more();
    // through the index of the related file as well
    e.op(r#"{"op":"alter_field","file":"customers","name":"name","indexed":true}"#);
    let out = e.q(r#"LIST orders WHERE customer.name = "Zurich Bikes" BY ID"#);
    assert_eq!(col(&out.result, "ID"), vec!["O3", "O4"]);
    let out = e.q(r#"LIST orders WHERE customer.name = "Zurich Bikes" BY ID"#);
    assert_eq!(col(&out.result, "ID"), vec!["O3", "O4"]);
    let out = e.q(r#"LIST orders WHERE customer.name = "Ann" BY ID"#);
    assert_eq!(col(&out.result, "ID"), vec!["O1", "O5"]);
    let out = e.q(r#"LIST orders WHERE customer.name <> "Zurich Bikes" BY ID"#);
    assert!(!col(&out.result, "ID").contains(&"O3".to_string()), "{:?}", col(&out.result, "ID"));
}
