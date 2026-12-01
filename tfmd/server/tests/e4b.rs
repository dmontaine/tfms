// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! E4b over HTTP: computed fields visible in the catalog and in query answers, discovery,
//! saved select lists, and the verification of the system database's audit.

mod common;

use auth::jx::Get;
use auth::Level;
use common::*;
use text::json::{self, Json};

const DB: &str = "/api/v1/dbs/main";

fn esc(s: &str) -> String {
    let mut o = String::new();
    json::write_string(&mut o, s);
    o
}

fn change(c: &Client, body: &str) -> Resp {
    c.post(&format!("{}/catalog/changes", DB), body)
}

fn ok_change(c: &Client, body: &str) {
    let r = change(c, body);
    assert_eq!(r.status, 200, "{} -> {} {}", body, r.status, r.text());
}

fn q(c: &Client, sentence: &str) -> Resp {
    c.post(&format!("{}/query", DB), &format!("{{\"sentence\":{}}}", esc(sentence)))
}

fn put_new(c: &Client, file: &str, id: &str, fields: &[(&str, &str)]) -> Resp {
    c.put(&format!("{}/files/{}/records/{}", DB, file, id), &[("If-None-Match", "*")], &recn(fields))
}

fn rows(j: &Json) -> Vec<Vec<Json>> {
    match j.get("rows") {
        Some(Json::Arr(r)) => r.iter().map(|x| if let Json::Arr(c) = x { c.clone() } else { panic!("row") }).collect(),
        _ => panic!("no rows in {}", j.to_text()),
    }
}

/// Names stage 6, rows 226-229: a record carries its formulas' answers, an Invalid one is `null` with its reason, a write of a computed
/// field is `422 field.computed`, and a stored one is recomputed by the write.
#[test]
fn formulas_through_the_api_record_invalid_and_the_write_of_a_computed_field() {
    basic_vm::computed::install_default();
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    assert_eq!(make_file(&dev, "ORDERS", "").status, 201);
    ok_change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"AMOUNT","pos":1,"type":"number(2)"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"QTY","pos":2,"type":"integer","list":true,"group":"LINES"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"PRICE","pos":3,"type":"number(2)","list":true,"group":"LINES"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"X2","type":"number(2)","computed":{"expr":"amount * 2"}}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"COST","type":"number(2)","list":true,"group":"LINES","computed":{"expr":"qty * price"}}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"GRAND","type":"number(2)","computed":{"expr":"return sum(lines.cost)"}}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"X3","pos":4,"type":"number(2)","computed":{"expr":"amount * 3","mode":"stored"}}"#);
    let body = r#"{"fields":{"AMOUNT":"10.00","LINES":[{"QTY":"2","PRICE":"3.50"},{"QTY":"1","PRICE":"1.25"}]}}"#;
    assert_eq!(dev.put(&format!("{}/files/ORDERS/records/o1", DB), &[("If-None-Match", "*")], body).status, 201);
    let r = dev.get(&format!("{}/files/ORDERS/records/o1", DB));
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    let f = j.get("fields").expect("fields");
    assert_eq!(f.str("X2"), Some("20.00"), "{}", r.text());
    assert_eq!(f.str("GRAND"), Some("8.25"), "{}", r.text());
    assert_eq!(f.str("X3"), Some("30.00"), "the stored one was recomputed by the write: {}", r.text());
    let rows_of = match f.get("LINES") {
        Some(Json::Arr(a)) => a.clone(),
        _ => panic!("{}", r.text()),
    };
    assert_eq!(rows_of.iter().map(|x| x.str("COST").unwrap_or("?").to_string()).collect::<Vec<_>>(), vec!["7.00", "1.25"], "a row formula inside each row: {}", r.text());
    // a write of a computed field, at the top or in a row, is refused
    let etag = j.str("etag").unwrap().to_string();
    let bad = dev.patch(&format!("{}/files/ORDERS/records/o1", DB), &[("If-Match", &etag)], r#"{"fields":{"X2":"1.00"}}"#);
    assert_eq!((bad.status, bad.json().str("code")), (422, Some("field.computed")), "{}", bad.text());
    // a change of AMOUNT recomputes the stored one in the same write
    let etag = j.str("etag").unwrap().to_string();
    let ok = dev.patch(&format!("{}/files/ORDERS/records/o1", DB), &[("If-Match", &etag)], r#"{"fields":{"AMOUNT":"11.00"}}"#);
    assert_eq!(ok.status, 200, "{}", ok.text());
    assert_eq!(dev.get(&format!("{}/files/ORDERS/records/o1", DB)).json().get("fields").and_then(|x| x.str("X3").map(String::from)), Some("33.00".to_string()));
}

#[test]
fn computed_fields_through_the_api_discovery_and_saved_lists() {
    basic_vm::computed::install_default();
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    assert_eq!(make_file(&dev, "CUSTOMERS", "").status, 201);
    assert_eq!(make_file(&dev, "LINES", "").status, 201);
    ok_change(&dev, r#"{"op":"define_field","file":"CUSTOMERS","name":"NAME","pos":1,"type":"text"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"LINES","name":"CUST","pos":1,"type":"text"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"LINES","name":"QTY","pos":2,"type":"integer"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"LINES","name":"PRICE","pos":3,"type":"number(2)"}"#);
    for i in 1..=20 {
        assert_eq!(put_new(&dev, "CUSTOMERS", &format!("c{}", i), &[("NAME", &format!("Cust {}", i))]).status, 201);
    }
    for i in 1..=20 {
        // One line of twenty names a customer that does not exist.
        let cust = if i == 7 { "zz".to_string() } else { format!("c{}", i) };
        assert_eq!(put_new(&dev, "LINES", &format!("l{:02}", i), &[("CUST", &cust), ("QTY", &format!("{}", i % 3 + 1)), ("PRICE", &format!("{}.25", i))]).status, 201);
    }
    // A computed field: a compile error is refused with the diagnostic; a good one is in the catalog and the answers.
    let r = change(&dev, r#"{"op":"define_field","file":"LINES","name":"BAD","type":"number","computed":{"expr":"QTY * NOSUCH"}}"#);
    assert_eq!(r.status, 422, "{}", r.text());
    assert!(r.text().contains("unknown field") && r.text().contains("NOSUCH"), "{}", r.text());
    ok_change(&dev, r#"{"op":"define_field","file":"LINES","name":"TOT","type":"number(2)","computed":{"expr":"QTY * PRICE"}}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"LINES","name":"STOT","pos":4,"type":"number(2)","indexed":true,"computed":{"expr":"QTY * PRICE","mode":"stored"}}"#);
    let cat = dev.get(&format!("{}/catalog", DB)).json();
    assert!(cat.to_text().contains("\"computed\":{\"expr\":\"QTY * PRICE\",\"mode\":\"virtual\""), "{}", cat.to_text());
    let r = q(&dev, "LIST LINES TOT STOT WHERE TOT > 30 BY TOT");
    assert_eq!(r.status, 200, "{}", r.text());
    let got = rows(&r.json());
    assert!(!got.is_empty());
    for row in &got {
        assert_eq!(row[1], row[2], "virtual and stored agree: {:?}", row);
        assert!(row[1].to_text().trim_matches('"').parse::<f64>().unwrap() > 30.0);
    }
    // The stored one was kept by a write through the record API.
    assert_eq!(put_new(&dev, "LINES", "l99", &[("CUST", "c1"), ("QTY", "4"), ("PRICE", "2.50")]).status, 201);
    let r = q(&dev, "LIST LINES STOT WHERE ID = \"l99\"");
    assert_eq!(rows(&r.json())[0][1], Json::Str("10.00".into()), "a number(2) cell is the decimal string at its scale");
    // Discovery: LINES.CUST holds customer ids 95% of the time; it is a suggestion, nothing applied.
    let r = dev.get(&format!("{}/catalog/suggest?file=LINES", DB));
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    let sug = match j.get("items") {
        Some(Json::Arr(a)) => a.clone(),
        _ => panic!("{}", j.to_text()),
    };
    let s = sug.iter().find(|s| s.str("field") == Some("CUST") && s.str("target") == Some("CUSTOMERS")).unwrap_or_else(|| panic!("{}", j.to_text()));
    assert_eq!(s.get("match_rate"), Some(&Json::Num("0.9524".into())), "20 of the 21 lines name a customer");
    assert_eq!(s.boolean("applied"), Some(false));
    assert!(s.str("command").unwrap().contains("catalog ref"));
    assert_eq!(dev.get(&format!("{}/catalog/suggest?file=NOPE", DB)).status, 404);
    // Saved lists: a SELECT holds its list; POST /results/{id}/save keeps it; it is used later; another user does not see it.
    let r = q(&dev, "SELECT LINES WHERE QTY = 2 TO twos");
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json().str("result_id").map(str::to_string).expect("a held result");
    let kept = dev.post(&format!("{}/results/{}/save", DB, id), r#"{"name":"twos"}"#);
    assert_eq!(kept.status, 200, "{}", kept.text());
    let used = q(&dev, "COUNT LINES USING twos");
    let n: usize = (1..=20).filter(|i| i % 3 + 1 == 2).count();
    assert_eq!(rows(&used.json()), vec![vec![Json::Num(n.to_string())]]);
    let other = env.token_client("dev2", Level::Developer);
    assert_eq!(q(&other, "COUNT LINES USING twos").code(), "query.list_missing");
    // the old routes answer route.retired, naming the new one
    assert_eq!(dev.get(&format!("{}/lists", DB)).code(), "route.retired");
}

#[test]
fn held_and_kept_results_are_listed_and_a_kept_one_is_dropped_by_its_id_or_its_name_also_after_a_restart() {
    let mut env = Env::new();
    let kept_id = {
        let dev = env.token_client("dev1", Level::Developer);
        assert_eq!(make_file(&dev, "LINES", "").status, 201);
        ok_change(&dev, r#"{"op":"define_field","file":"LINES","name":"QTY","pos":1,"type":"integer"}"#);
        for i in 1..=6 {
            assert_eq!(put_new(&dev, "LINES", &format!("l{}", i), &[("QTY", &format!("{}", i % 3))]).status, 201);
        }
        // one held result that is kept, one that is only held
        let kept_id = q(&dev, "SELECT LINES WHERE QTY = 2 TO twos").json().str("result_id").map(str::to_string).unwrap();
        let held_id = q(&dev, "SELECT LINES WHERE QTY = 1 TO ones").json().str("result_id").map(str::to_string).unwrap();
        assert_eq!(dev.post(&format!("{}/results/{}/save", DB, kept_id), r#"{"name":"twos"}"#).status, 200);
        let l = dev.get(&format!("{}/results", DB));
        assert_eq!(l.status, 200, "{}", l.text());
        let items = l.json().arr("items").unwrap().clone();
        assert!(l.json().get("next") == Some(&Json::Null));
        let kept = items.iter().find(|i| i.str("id") == Some(&kept_id)).expect("the kept result keeps its id");
        assert_eq!((kept.str("name"), kept.str("file"), kept.num("count"), kept.get("expires_at")), (Some("twos"), Some("LINES"), Some(2), Some(&Json::Null)), "{}", l.text());
        let held = items.iter().find(|i| i.str("id") == Some(&held_id)).expect("the held result");
        assert_eq!((held.get("name"), held.num("count")), (Some(&Json::Null), Some(2)), "{}", l.text());
        assert!(held.str("expires_at").is_some(), "{}", l.text());
        kept_id
    };
    env.restart();
    let dev = env.token_client("dev1", Level::Developer);
    let l = dev.get(&format!("{}/results", DB)).json();
    let items = l.arr("items").unwrap().clone();
    assert_eq!(items.len(), 1, "only the kept result survives a restart: {}", l.to_text());
    assert_eq!((items[0].str("id"), items[0].str("name"), items[0].num("count")), (Some(kept_id.as_str()), Some("twos"), Some(2)));
    assert_eq!(q(&dev, "COUNT LINES USING twos").status, 200);
    // dropped by its id after the restart ...
    assert_eq!(dev.delete(&format!("{}/results/{}", DB, kept_id), &[]).status, 204);
    assert_eq!(q(&dev, "COUNT LINES USING twos").code(), "query.list_missing");
    assert_eq!(dev.delete(&format!("{}/results/{}", DB, kept_id), &[]).status, 404);
    // ... and by its name
    let id2 = q(&dev, "SELECT LINES WHERE QTY = 0 TO zeros").json().str("result_id").map(str::to_string).unwrap();
    assert_eq!(dev.post(&format!("{}/results/{}/save", DB, id2), r#"{"name":"zeros"}"#).status, 200);
    assert_eq!(dev.delete(&format!("{}/results/zeros", DB), &[]).status, 204);
    assert!(dev.get(&format!("{}/results", DB)).json().arr("items").unwrap().is_empty());
}

#[test]
fn the_system_audit_verifies_for_an_admin_in_admin_mode_only() {
    let env = Env::new();
    let owner = env.elevated("admin2");
    let r = owner.get("/api/v1/system/audit/verify");
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    assert_eq!(j.boolean("ok"), Some(true));
    assert!(http::timefmt::parse_iso8601(j.str("verified_at").unwrap_or("")).is_some(), "verified_at is an RFC 3339 time: {}", r.text());
    assert!(j.str("head").is_some_and(|h| h.len() == 64) && j.num("entries").unwrap_or(0) > 0, "{}", r.text());
    let mut admin = env.client();
    admin.sign_in_fully("admin1");
    assert_denied(&admin.get("/api/v1/system/audit/verify"), "admin_mode", "an admin out of admin mode has only their own rights");
    let mut dev = env.client();
    dev.sign_in_fully("dev1");
    assert_denied(&dev.get("/api/v1/system/audit/verify"), "role", "a developer");
    assert_eq!(env.client().get("/api/v1/system/audit/verify").status, 401);
}
