// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A virtual computed field is evaluated once per record per query, however many times the query
//! reads it (a condition, a sort key, a column).  Alone in its test binary: it reads the process's
//! evaluation counter, which other tests' queries would move.

mod common;

use auth::jx::Get;
use auth::Level;
use common::*;
use text::json;

const DB: &str = "/api/v1/dbs/main";

fn esc(s: &str) -> String {
    let mut o = String::new();
    json::write_string(&mut o, s);
    o
}

#[test]
fn a_virtual_computed_field_is_evaluated_once_per_record_per_query() {
    basic_vm::computed::install_default();
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    assert_eq!(dev.post(&format!("{}/files", DB), r#"{"name":"LINES"}"#).status, 201);
    let post = |p: &str, b: &str| dev.post(&format!("{}/{}", DB, p), b);
    assert_eq!(post("catalog/changes", r#"{"op":"define_field","file":"LINES","name":"PRICE","pos":1,"type":"number(2)"}"#).status, 200);
    for i in 1..=20 {
        let r = dev.put(&format!("{}/files/LINES/records/l{}", DB, i), &[("If-None-Match", "*")], &format!("{{\"fields\":{{\"PRICE\":\"{}.00\"}}}}", i));
        assert_eq!(r.status, 201, "{}", r.text());
    }
    // (a formula calls the `safe function`s of a module: it is deployed, and live, before the field that calls it is defined)
    let r = post("deployments", r#"{"programs":{"fns":"safe function tax(p)\n   return p * 2\nend function\n"}}"#);
    assert_eq!(r.status, 201, "{}", r.text());
    // a deploy is a candidate; the computed field uses the LIVE version
    assert_eq!(dev.promote_as_dev1("main", r.json().num("version").unwrap()).status, 200);
    assert_eq!(post("catalog/changes", r#"{"op":"define_field","file":"LINES","name":"TAXED","type":"number(2)","computed":{"expr":"tax(PRICE)"}}"#).status, 200);
    let q = |s: &str| post("query", &format!("{{\"sentence\":{}}}", esc(s)));
    // the value is read three times per record (condition, sort key, column) and computed once
    let before = catalog::computed::evaluations();
    let r = q("LIST LINES TAXED WHERE TAXED > 10 BY TAXED DESC");
    assert_eq!(r.status, 200, "{}", r.text());
    let used = catalog::computed::evaluations() - before;
    assert_eq!(used, 20, "one evaluation per record, not one per read: {}", used);
    assert!(r.text().contains("40.00") && r.text().contains("12.00") && !r.text().contains("\"10.00\""), "{}", r.text());
    // the cache is the query's: the next query evaluates again, with the same answer
    let before = catalog::computed::evaluations();
    let r2 = q("LIST LINES TAXED WHERE TAXED > 10 BY TAXED DESC");
    assert_eq!(catalog::computed::evaluations() - before, 20);
    assert_eq!(r.text(), r2.text());
}
