// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Same-key sets in the query language (round C-SK, `cleanroom/shared/csk-same-key-names.md`): K4 a missing partner reads empty,
//! K10 the dot through a member in columns, conditions, BY, PER and TOTAL (chained through a ref), K11 the partner read by key or by the
//! unique index of the joining field (never a scan), K13 the `--explain` step, and Q7 an unreadable member refuses any use (nothing
//! partial).  Every query runs with and without indexes and must answer the same.

mod common;

use catalog::jx::Get;
use common::*;
use query::{Engine, Host, Input, Params, RunCtx};

/// CUSTOMERS c1..c5; CUSTOMER_CREDIT (by id) c1..c4; CUSTOMER_PREFS (by its unique CUST) for c1, c2, c3 and c5 under its own ids;
/// ORDERS o1..o4 referring to customers.  The set CUST names them CUSTOMERS, CREDIT, PREFS.
fn shop() -> Env {
    let e = Env::empty();
    e.op(r#"{"op":"create_file","file":"CUSTOMERS"}"#);
    e.op(r#"{"op":"define_field","file":"CUSTOMERS","name":"NAME","pos":1,"type":"text"}"#);
    e.op(r#"{"op":"define_field","file":"CUSTOMERS","name":"STATE","pos":2,"type":"text"}"#);
    e.put(
        "CUSTOMERS",
        &[("c1".into(), rec(&["Ann", "CA"])), ("c2".into(), rec(&["Bob", "NY"])), ("c3".into(), rec(&["Cy", "CA"])), ("c4".into(), rec(&["Di", "NY"])), ("c5".into(), rec(&["Ed", "CA"]))],
    );
    e.op(r#"{"op":"create_file","file":"CUSTOMER_CREDIT"}"#);
    e.op(r#"{"op":"define_field","file":"CUSTOMER_CREDIT","name":"CEILING","pos":1,"type":"number(2)"}"#);
    e.op(r#"{"op":"define_field","file":"CUSTOMER_CREDIT","name":"RATING","pos":2,"type":"text"}"#);
    e.put(
        "CUSTOMER_CREDIT",
        &[("c1".into(), rec(&["1000.00", "A"])), ("c2".into(), rec(&["250.50", "B"])), ("c3".into(), rec(&["500.00", "A"])), ("c4".into(), rec(&["", "C"]))],
    );
    e.op(r#"{"op":"create_file","file":"CUSTOMER_PREFS"}"#);
    e.op(r#"{"op":"define_field","file":"CUSTOMER_PREFS","name":"CUST","pos":1,"type":"text","unique":true}"#);
    e.op(r#"{"op":"define_field","file":"CUSTOMER_PREFS","name":"LANGUAGE","pos":2,"type":"text"}"#);
    e.put("CUSTOMER_PREFS", &[("p1".into(), rec(&["c1", "en"])), ("p2".into(), rec(&["c2", "fr"])), ("p3".into(), rec(&["c3", "en"])), ("p5".into(), rec(&["c5", "de"]))]);
    e.op(r#"{"op":"create_file","file":"ORDERS"}"#);
    e.op(r#"{"op":"define_field","file":"ORDERS","name":"CUSTOMER","pos":1,"type":"ref","ref":{"file":"CUSTOMERS","reverse":"ORDERS_PLACED"}}"#);
    e.op(r#"{"op":"define_field","file":"ORDERS","name":"AMOUNT","pos":2,"type":"number(2)"}"#);
    e.put("ORDERS", &[("o1".into(), rec(&["c1", "10.00"])), ("o2".into(), rec(&["c2", "20.00"])), ("o3".into(), rec(&["c5", "30.00"])), ("o4".into(), rec(&["c3", "40.00"]))]);
    e.op(r#"{"op":"define_same_key","set":"CUST","members":[{"file":"CUSTOMERS"},{"file":"CUSTOMER_CREDIT","as":"CREDIT"},{"file":"CUSTOMER_PREFS","field":"CUST","as":"PREFS"}]}"#);
    e
}

fn cells(e: &Env, sentence: &str, column: &str) -> Vec<String> {
    col(&e.q(sentence), column)
}

#[test]
fn k10_the_dot_reaches_a_member_in_columns_by_id_and_by_a_unique_field() {
    let e = shop();
    let r = e.q("LIST CUSTOMERS NAME CREDIT.CEILING PREFS.LANGUAGE BY ID");
    assert_eq!(col(&r, "ID"), vec!["c1", "c2", "c3", "c4", "c5"]);
    assert_eq!(col(&r, "CREDIT.CEILING"), vec!["1000.00", "250.50", "500.00", "", ""]);
    // K4: no partner (c4 has no prefs, c5 no credit record) reads empty, never an error
    assert_eq!(col(&r, "PREFS.LANGUAGE"), vec!["en", "fr", "en", "", "de"]);
    // from the other side too: a member reaches every other, by the names the set gives them
    let r = e.q("LIST CUSTOMER_CREDIT CEILING CUSTOMERS.NAME PREFS.LANGUAGE BY ID");
    assert_eq!(col(&r, "CUSTOMERS.NAME"), vec!["Ann", "Bob", "Cy", "Di"]);
    assert_eq!(col(&r, "PREFS.LANGUAGE"), vec!["en", "fr", "en", ""]);
    let r = e.q("LIST CUSTOMER_PREFS LANGUAGE CUSTOMERS.NAME CREDIT.RATING BY ID");
    assert_eq!(col(&r, "CUSTOMERS.NAME"), vec!["Ann", "Bob", "Cy", "Ed"]);
    assert_eq!(col(&r, "CREDIT.RATING"), vec!["A", "B", "A", ""]);
}

#[test]
fn k4_is_empty_on_the_member_tells_whether_a_partner_exists() {
    let e = shop();
    assert_eq!(ids(&e.q("LIST CUSTOMERS WHERE CREDIT IS EMPTY")), vec!["c5"]);
    assert_eq!(ids(&e.q("LIST CUSTOMERS WHERE CREDIT IS NOT EMPTY")), vec!["c1", "c2", "c3", "c4"]);
    assert_eq!(ids(&e.q("LIST CUSTOMERS WHERE PREFS IS EMPTY")), vec!["c4"]);
    // a field of a partner that has none is empty, and compares as nothing
    assert_eq!(ids(&e.q("LIST CUSTOMERS WHERE CREDIT.CEILING IS EMPTY")), vec!["c4", "c5"]);
    assert_eq!(ids(&e.q("LIST CUSTOMERS WHERE CREDIT.CEILING > 300")), vec!["c1", "c3"]);
    assert_eq!(ids(&e.q("LIST CUSTOMERS WHERE NOT (CREDIT.CEILING > 300)")), vec!["c2", "c4", "c5"]);
}

#[test]
fn k10_conditions_sorting_grouping_and_totals_through_a_member() {
    let e = shop();
    assert_eq!(ids(&e.q("LIST CUSTOMERS WHERE CREDIT.RATING = \"A\" AND PREFS.LANGUAGE = \"en\"")), vec!["c1", "c3"]);
    assert_eq!(ids(&e.q("LIST CUSTOMERS WHERE PREFS.LANGUAGE = \"fr\"")), vec!["c2"]);
    // BY a member's field (the ones with no partner sort first, as an empty value does)
    assert_eq!(ids(&e.q("LIST CUSTOMERS BY CREDIT.CEILING DESC"))[..3], ["c1", "c3", "c2"]);
    assert_eq!(ids(&e.q("LIST CUSTOMERS BY CREDIT.CEILING"))[2..], ["c2", "c3", "c1"]);
    // PER (a group by a member's field) and an aggregate over one
    let r = e.q("COUNT CUSTOMERS PER PREFS.LANGUAGE");
    let mut rows: Vec<(String, String)> = col(&r, "PREFS.LANGUAGE").into_iter().zip(col(&r, "COUNT")).collect();
    rows.sort();
    assert_eq!(rows, vec![("".to_string(), "1".to_string()), ("de".to_string(), "1".to_string()), ("en".to_string(), "2".to_string()), ("fr".to_string(), "1".to_string())]);
    let r = e.q("SUM CUSTOMERS CREDIT.CEILING WHERE STATE = \"CA\"");
    assert_eq!(col(&r, "SUM(CREDIT.CEILING)"), vec!["1500.00"]);
    // TOTAL of a column that is a member's field
    let r = e.q("LIST CUSTOMERS NAME CREDIT.CEILING TOTAL CREDIT.CEILING WHERE CREDIT.CEILING IS NOT EMPTY");
    assert!(format!("{:?}", r.totals).contains("1750.50"), "{:?}", r.totals);
}

#[test]
fn k10_a_member_chains_with_refs_both_ways() {
    let e = shop();
    // an order's customer's credit: through the ref, then the member
    let r = e.q("LIST ORDERS CUSTOMER.CREDIT.CEILING CUSTOMER.PREFS.LANGUAGE BY ID");
    assert_eq!(col(&r, "CUSTOMER.CREDIT.CEILING"), vec!["1000.00", "250.50", "", "500.00"]);
    assert_eq!(col(&r, "CUSTOMER.PREFS.LANGUAGE"), vec!["en", "fr", "de", "en"]);
    assert_eq!(ids(&e.q("LIST ORDERS WHERE CUSTOMER.CREDIT.RATING = \"A\"")), vec!["o1", "o4"]);
    // a member, then a relationship back from the partner's own file
    e.op(r#"{"op":"define_field","file":"CUSTOMER_PREFS","name":"MANAGER","pos":3,"type":"ref","ref":{"file":"CUSTOMERS","reverse":"MANAGED"}}"#);
    e.put("CUSTOMER_PREFS", &[("p1".into(), rec(&["c1", "en", "c2"]))]);
    assert_eq!(cells(&e, "LIST CUSTOMERS PREFS.MANAGER.NAME BY ID", "PREFS.MANAGER.NAME"), vec!["Bob", "", "", "", ""]);
}

#[test]
fn k11_the_partner_is_read_by_key_or_by_the_index_and_explain_says_which() {
    let e = shop();
    let p = e.plan("LIST CUSTOMERS NAME CREDIT.CEILING PREFS.LANGUAGE");
    let steps = match p.get("steps") {
        Some(text::json::Json::Arr(a)) => a.clone(),
        _ => panic!("no steps: {}", p.to_text()),
    };
    let find = |m: &str| steps.iter().find(|s| s.str("member") == Some(m)).unwrap_or_else(|| panic!("no step for {}: {}", m, p.to_text())).clone();
    let credit = find("CREDIT");
    assert_eq!(credit.str("kind"), Some("same_key"));
    assert_eq!(credit.str("file"), Some("CUSTOMER_CREDIT"));
    assert_eq!(credit.str("read"), Some("key"));
    assert_eq!(find("PREFS").str("read"), Some("index"));
    assert!(steps.iter().all(|s| s.str("read") != Some("scan")));
    // a query with no member has no step
    assert!(e.plan("LIST CUSTOMERS NAME").get("steps").is_none());
    // the run used the unique field's index to find each partner (the run without indexes is checked by `q`)
    let (_, out) = e.qp("LIST CUSTOMERS PREFS.LANGUAGE", &Params::new());
    assert!(out.indexes_used.iter().any(|i| i == "CUSTOMER_PREFS.CUST"), "{:?}", out.indexes_used);
    // the same member named in a condition and in a column is one step
    let p = e.plan("LIST CUSTOMERS CREDIT.RATING WHERE CREDIT.CEILING > 1");
    assert!(matches!(p.get("steps"), Some(text::json::Json::Arr(a)) if a.len() == 1), "{}", p.to_text());
}

struct Guarded {
    deny: &'static str,
}

impl Host for Guarded {
    fn may_read(&self, file: &str) -> bool {
        file != self.deny
    }
    fn may_decrypt(&self, _file: &str, _pos: u32) -> bool {
        true
    }
    fn present(&self, _file: &str, _ks: u32, _id: &[u8], stored: &[u8], _encrypted: &[u32]) -> Vec<u8> {
        stored.to_vec()
    }
    fn audit_read(&self, _file: &str, _id: &[u8], _fields: &[u32]) -> bool {
        true
    }
}

fn run_as(e: &Env, deny: &'static str, sentence: &str) -> Result<usize, query::QueryError> {
    let st = e.cat.state();
    let snap = e.db.store().snapshot().unwrap();
    Engine::new().run(&snap.as_ref(), &st, &Guarded { deny }, "tester", Input::Sentence(sentence), &Params::new(), &mut RunCtx::default()).map(|o| o.result.rows.len())
}

#[test]
fn q7_a_member_the_caller_may_not_read_refuses_every_use_and_nothing_partial_comes_out() {
    let e = shop();
    for s in [
        "LIST CUSTOMERS NAME CREDIT.CEILING",
        "LIST CUSTOMERS NAME WHERE CREDIT.CEILING > 1",
        "LIST CUSTOMERS NAME WHERE CREDIT IS EMPTY",
        "LIST CUSTOMERS NAME BY CREDIT.RATING",
        "COUNT CUSTOMERS PER CREDIT.RATING",
        "LIST CUSTOMERS NAME CREDIT.CEILING TOTAL CREDIT.CEILING",
        "LIST ORDERS CUSTOMER.CREDIT.CEILING",
        "LIST ORDERS WHERE CUSTOMER.CREDIT IS EMPTY",
    ] {
        let err = run_as(&e, "CUSTOMER_CREDIT", s).unwrap_err();
        assert_eq!(err.code, "query.permission", "{}: {}", s, err);
        assert!(err.message.contains("CUSTOMER_CREDIT"), "{}", err);
    }
    // the same person may use the members they can read, and the base file
    assert_eq!(run_as(&e, "CUSTOMER_CREDIT", "LIST CUSTOMERS NAME PREFS.LANGUAGE").unwrap(), 5);
    assert_eq!(run_as(&e, "CUSTOMER_PREFS", "LIST CUSTOMERS NAME CREDIT.CEILING").unwrap(), 5);
    // an unreadable BASE file is refused as it always was
    assert!(run_as(&e, "CUSTOMERS", "LIST CUSTOMERS NAME").is_err());
}

#[test]
fn a_member_name_is_not_a_word_a_file_without_the_set_knows() {
    let e = shop();
    // ORDERS belongs to no set: CREDIT is no name there, and the answer offers what is
    let err = e.err("LIST ORDERS CREDIT.CEILING");
    assert_eq!(err.code, "query.unknown_word");
    // a path cannot continue after a member that is last (it is the partner's id)
    assert_eq!(cells(&e, "LIST CUSTOMERS CREDIT BY ID", "CREDIT"), vec!["c1", "c2", "c3", "c4", ""]);
    // dropping the set takes the names with it
    e.op(r#"{"op":"drop_same_key","set":"CUST"}"#);
    assert_eq!(e.err("LIST CUSTOMERS CREDIT.CEILING").code, "query.unknown_word");
}
