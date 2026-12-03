// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Same-key sets in formulas and in BASIC (round C-SK, K12 and K14), end to end against a real database: a formula follows a member
//! with the dot as it follows a ref (one hop toward `formula_ref_hops`), a stored formula may not, a change that would break a formula
//! is refused, and `partner(record, 'MEMBER')` gives the partner record (readable by name; empty, equal to '', when there is none).
mod common;

use basic_compile::Deployment;
use basic_vm::*;
use crypto::SecretKey;
use query::{Engine, Input, OpenHost, Output, Params, QueryError, ResultSet, RunCtx};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use store::Reader;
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

impl Env {
    fn new() -> Env {
        let g = GATE.lock().unwrap_or_else(|e| e.into_inner());
        basic_vm::computed::install(Deployment::new());
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir = PathBuf::from(format!("/home/don/vs/sk-vm-{}-{}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = db::Database::create(&dir.join("t"), &SecretKey::generate()).unwrap();
        let e = Env { dir, db, eng: Engine::new(), _g: g };
        e.op(r#"{"op":"create_file","file":"customers"}"#);
        e.op(r#"{"op":"define_field","file":"customers","name":"name","pos":1,"type":"text"}"#);
        e.op(r#"{"op":"create_file","file":"cust_credit"}"#);
        e.op(r#"{"op":"define_field","file":"cust_credit","name":"ceiling","pos":1,"type":"number(2)"}"#);
        e.op(r#"{"op":"create_file","file":"cust_prefs"}"#);
        e.op(r#"{"op":"define_field","file":"cust_prefs","name":"cust","pos":1,"type":"text","unique":true}"#);
        e.op(r#"{"op":"define_field","file":"cust_prefs","name":"language","pos":2,"type":"text"}"#);
        e.op(r#"{"op":"create_file","file":"orders"}"#);
        e.op(r#"{"op":"define_field","file":"orders","name":"customer","pos":1,"type":"ref","ref":{"file":"customers","reverse":"orders_placed"}}"#);
        e.op(r#"{"op":"define_field","file":"orders","name":"amount","pos":2,"type":"number(2)"}"#);
        e.put("customers", "C1", rec(&["Ann"]));
        e.put("customers", "C2", rec(&["Bob"]));
        e.put("customers", "C3", rec(&["Cy"]));
        e.put("cust_credit", "C1", rec(&["1000.00"]));
        e.put("cust_credit", "C2", rec(&["250.50"]));
        e.put("cust_prefs", "P1", rec(&["C1", "en"]));
        e.put("cust_prefs", "P2", rec(&["C2", "fr"]));
        e.put("orders", "O1", rec(&["C1", "10.00"]));
        e.put("orders", "O2", rec(&["C3", "20.00"]));
        e.op(r#"{"op":"define_same_key","set":"cust","members":[{"file":"customers"},{"file":"cust_credit","as":"credit"},{"file":"cust_prefs","field":"cust","as":"prefs"}]}"#);
        e
    }

    fn try_op(&self, j: &str) -> Result<json::Json, catalog::Error> {
        self.db.catalog().apply("tester", "local", &json::parse(j).unwrap())
    }

    fn op(&self, j: &str) {
        self.try_op(j).unwrap_or_else(|e| panic!("{} failed: {}", j, e));
    }

    fn formula(&self, file: &str, name: &str, ty: &str, text: &str, mode: &str) -> Result<json::Json, catalog::Error> {
        let j = format!(r#"{{"op":"define_field","file":"{}","name":"{}","type":"{}","computed":{{"expr":{},"mode":"{}"}}}}"#, file, name, ty, json::Json::Str(text.to_string()).to_text(), mode);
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
        self.eng.run(&snap.as_ref(), &st, &OpenHost, "tester", Input::Sentence(sentence), &Params::new(), &mut RunCtx::default())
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

fn basic_error(e: &Env, src: &str) -> String {
    let mut vm = common::build_vm(src);
    vm.set_db(DbContext { db: e.db.txn().clone(), session: e.db.session(), catalog: e.db.catalog().clone() });
    let buf = SharedBuffer::new();
    vm.set_output(Box::new(buf.clone()));
    match vm.run() {
        Ok(Outcome::Finished) => panic!("the program finished: {}", buf.text()),
        other => format!("{:?}", other),
    }
}

#[test]
fn k12_a_formula_follows_a_member_with_the_dot_by_id_and_by_a_unique_field() {
    let e = Env::new();
    e.formula("customers", "double_ceiling", "number(2)", "credit.ceiling * 2", "virtual").expect("a member read by its id");
    e.formula("customers", "language", "text", "prefs.language", "virtual").expect("a member read by a unique field");
    let r = e.q("LIST customers name double_ceiling language BY ID");
    assert_eq!(col(&r.result, "double_ceiling")[..2], ["2000.00", "501.00"]);
    // no partner: the formula reads empty, as a ref to nothing does
    assert_eq!(col(&r.result, "language"), vec!["en", "fr", ""]);
    // from the other side
    e.formula("cust_credit", "owner", "text", "customers.name", "virtual").expect("a member back");
    assert_eq!(col(&e.q("LIST cust_credit owner BY ID").result, "owner"), vec!["Ann", "Bob"]);
    // through a ref and then a member: orders -> customer -> credit
    e.formula("orders", "ceiling_of_customer", "number(2)", "customer.credit.ceiling", "virtual").expect("a ref then a member");
    assert_eq!(col(&e.q("LIST orders ceiling_of_customer BY ID").result, "ceiling_of_customer")[0], "1000.00");
}

#[test]
fn k12_a_member_path_counts_as_one_ref_hop_and_a_stored_formula_may_not_follow_one() {
    let e = Env::new();
    // customer(1) credit(2) customers(3) credit(4) is four hops, the most; one more is refused naming the limit
    e.formula("orders", "four", "number(2)", "customer.credit.customers.credit.ceiling", "virtual").expect("four hops");
    let err = e.formula("orders", "five", "number(2)", "customer.credit.customers.credit.customers.credit.ceiling", "virtual").unwrap_err().to_string();
    assert!(err.contains("formula_ref_hops"), "{}", err);
    let err = e.formula("customers", "stored_credit", "number(2)", "credit.ceiling", "stored").unwrap_err().to_string();
    assert!(err.contains("stored"), "{}", err);
}

#[test]
fn k5_what_a_formula_reads_cannot_be_taken_away() {
    let e = Env::new();
    e.formula("customers", "double_ceiling", "number(2)", "credit.ceiling * 2", "virtual").unwrap();
    // the set cannot be dropped, nor the member, while a formula follows it: the answer is the one a live deployment gets
    for op in [r#"{"op":"drop_same_key","set":"cust"}"#, r#"{"op":"drop_same_key_member","set":"cust","member":"credit"}"#] {
        match e.try_op(op) {
            Err(catalog::Error::Refused(m)) => assert!(m.contains("double_ceiling"), "{}", m),
            other => panic!("{} gave {:?}", op, other.map(|j| j.to_text())),
        }
    }
    assert_eq!(e.db.catalog().state().same_key["cust"].members.len(), 3, "nothing was changed");
    // a field a formula reads through the member cannot be dropped either
    let err = e.try_op(r#"{"op":"drop_field","file":"cust_credit","name":"ceiling"}"#).unwrap_err().to_string();
    assert!(err.contains("double_ceiling"), "{}", err);
    // a member the formula does not read can go
    e.op(r#"{"op":"drop_same_key_member","set":"cust","member":"prefs"}"#);
}

#[test]
fn k14_partner_gives_the_record_of_the_member_and_an_empty_one_when_there_is_none() {
    let e = Env::new();
    let src = "c = read(customers, 'C1')\np = partner(c, 'credit')\nprint p.ceiling\nq = partner(c, 'prefs')\nprint q.language\nprint q.cust\n";
    assert_eq!(basic(&e, src), "1000.00\nen\nC1\n");
    // by the member's name, ignoring case; from the other side the key is the partner's id
    let src = "x = read(cust_prefs, 'P2')\ny = partner(x, 'customers')\nprint y.name\nz = partner(x, 'CREDIT')\nprint z.ceiling\n";
    assert_eq!(basic(&e, src), "Bob\n250.50\n");
    // no partner: an empty record, equal to ''
    let src = "c = read(customers, 'C3')\np = partner(c, 'credit')\nprint p = ''\nprint p.ceiling = ''\nq = partner(c, 'prefs')\nif q = '' then print 'none'\n";
    assert_eq!(basic(&e, src), "1\n1\nnone\n");
    // a name that is no member of a set the file belongs to is field.unknown, naming the members
    let r = basic_error(&e, "c = read(customers, 'C1')\np = partner(c, 'orders')\n");
    assert!(r.contains("field.unknown") && r.contains("credit"), "{}", r);
    // an empty partner may be filled and written: it takes the shared key as its id
    let src = "c = read(customers, 'C3')\np = partner(c, 'credit')\np.ceiling = 75.00\nwrite p\n";
    basic(&e, src);
    let st = e.db.catalog().state();
    assert!(e.db.store().get(st.files["cust_credit"].row.ks, b"C3").unwrap().is_some());
}
