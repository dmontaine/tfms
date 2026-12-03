// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Same-key sets through the API (round C-SK, `cleanroom/shared/csk-same-key-names.md`): the catalog changes and their codes (K1-K3, K5),
//! `GET /catalog` (`same_key_sets`, K6), the suggestion (K7, Q8), a query through a member and its `--explain` step (K10, K13, Q9), the rights
//! rule (Q7: an unreadable member is 403 whatever the use), the set write (K20, K21: one transaction, each member's etag and rights) and the
//! general rule that a write body's unknown members are refused.

mod common;

use auth::jx::Get;
use auth::{Grant, Level, Right, Rights};
use common::*;
use text::json::Json;

const DB: &str = "/api/v1/dbs/main";
const FILES: &str = "/api/v1/dbs/main/files";

fn jstr(s: &str) -> String {
    Json::Str(s.to_string()).to_text()
}

fn change(d: &Client, body: &str) -> Resp {
    d.post(&format!("{}/catalog/changes", DB), body)
}

fn must(r: Resp) -> Resp {
    assert_eq!(r.status, 200, "{}", r.text());
    r
}

const SET: &str = r#"{"op":"define_same_key","set":"CUST","members":[{"file":"CUSTOMERS"},{"file":"CUSTOMER_CREDIT","as":"CREDIT"},{"file":"CUSTOMER_PREFS","field":"CUST","as":"PREFS"}]}"#;

/// CUSTOMERS c1 c2 c3; CUSTOMER_CREDIT (by id) c1; CUSTOMER_PREFS (by its unique CUST) p1 for c1; the set CUST (not yet declared).
fn shop(d: &Client) {
    make_described(d, "CUSTOMERS", &[("NAME", "text"), ("STATE", "text")]);
    make_described(d, "CUSTOMER_CREDIT", &[("CEILING", "number(2)"), ("RATING", "text")]);
    make_described(d, "CUSTOMER_PREFS", &[("CUST", "text"), ("LANGUAGE", "text")]);
    must(change(d, r#"{"op":"alter_field","file":"CUSTOMER_PREFS","name":"CUST","unique":true}"#));
    for (id, name, state) in [("c1", "Ann", "CA"), ("c2", "Bob", "NY"), ("c3", "Cy", "CA")] {
        assert_eq!(d.put(&format!("{}/CUSTOMERS/records/{}", FILES, id), &[("If-None-Match", "*")], &recn(&[("NAME", name), ("STATE", state)])).status, 201);
    }
    assert_eq!(d.put(&format!("{}/CUSTOMER_CREDIT/records/c1", FILES), &[("If-None-Match", "*")], &recn(&[("CEILING", "1000.00"), ("RATING", "A")])).status, 201);
    assert_eq!(d.put(&format!("{}/CUSTOMER_PREFS/records/p1", FILES), &[("If-None-Match", "*")], &recn(&[("CUST", "c1"), ("LANGUAGE", "en")])).status, 201);
}

fn etag(d: &Client, file: &str, id: &str) -> String {
    d.get(&format!("{}/{}/records/{}", FILES, file, id)).header("etag").expect("an etag").to_string()
}

fn field(r: &Resp, name: &str) -> String {
    r.json().get("fields").and_then(|f| f.str(name)).unwrap_or("<none>").to_string()
}

fn rows(r: &Resp) -> Vec<Vec<String>> {
    r.json()
        .arr("rows")
        .map(|rs| {
            rs.iter()
                .map(|row| match row {
                    Json::Arr(cells) => cells.iter().map(|c| if let Json::Str(s) = c { s.clone() } else if let Json::Null = c { String::new() } else { c.to_text() }).collect(),
                    _ => vec![],
                })
                .collect()
        })
        .unwrap_or_default()
}

fn query(c: &Client, sentence: &str) -> Resp {
    c.post(&format!("{}/query", DB), &format!("{{\"sentence\":{}}}", jstr(sentence)))
}

#[test]
fn k1_k3_the_catalog_change_declares_a_set_and_refuses_what_cannot_be_one() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    shop(&d);
    // a non-unique joining field is a one-to-many: its own code
    let r = change(&d, r#"{"op":"define_same_key","set":"X","members":[{"file":"CUSTOMERS"},{"file":"CUSTOMER_CREDIT","field":"RATING"}]}"#);
    assert_eq!((r.status, r.code()), (422, "catalog.same_key_not_unique".to_string()), "{}", r.text());
    assert!(r.text().contains("RATING"), "{}", r.text());
    // a member name that is a field of another member
    let r = change(&d, r#"{"op":"define_same_key","set":"X","members":[{"file":"CUSTOMERS"},{"file":"CUSTOMER_CREDIT","as":"NAME"}]}"#);
    assert_eq!((r.status, r.code()), (422, "catalog.name_clash".to_string()), "{}", r.text());
    // declared: the answer lists its members, each with how it joins
    let r = must(change(&d, SET));
    assert_eq!(r.json().str("set"), Some("CUST"));
    let again = change(&d, SET);
    assert_eq!((again.status, again.code()), (409, "catalog.exists".to_string()));
    // K6: GET /catalog tells it (Q2: by is "id" or the field)
    let doc = must(d.get(&format!("{}/catalog", DB))).json();
    let sets = doc.arr("same_key_sets").expect("same_key_sets");
    assert_eq!(sets.len(), 1);
    let members: Vec<(String, String, String)> = sets[0].arr("members").unwrap().iter().map(|m| (m.str("file").unwrap().into(), m.str("as").unwrap().into(), m.str("by").unwrap().into())).collect();
    assert_eq!(
        members,
        vec![("CUSTOMERS".into(), "CUSTOMERS".into(), "id".into()), ("CUSTOMER_CREDIT".into(), "CREDIT".into(), "id".into()), ("CUSTOMER_PREFS".into(), "PREFS".into(), "CUST".into())]
    );
    // the joining field is held: it cannot be dropped while the set uses it
    let r = must_not(change(&d, r#"{"op":"alter_field","file":"CUSTOMER_PREFS","name":"CUST","unique":false}"#));
    assert!(r.text().contains("same-key set"), "{}", r.text());
    // a member can go, then the set
    must(change(&d, r#"{"op":"drop_same_key_member","set":"CUST","member":"PREFS"}"#));
    must(change(&d, r#"{"op":"drop_same_key","set":"CUST"}"#));
    assert_eq!(d.get(&format!("{}/catalog", DB)).json().arr("same_key_sets").map(|a| a.len()), Some(0));
}

fn must_not(r: Resp) -> Resp {
    assert!(r.status >= 400, "{}", r.text());
    r
}

#[test]
fn the_system_setting_same_key_members_bounds_a_set() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    shop(&d);
    env.sys().set_system_setting("same_key_members", "2", "test", "local").unwrap();
    let r = change(&d, SET);
    assert_eq!((r.status, r.code()), (422, "catalog.invalid".to_string()), "{}", r.text());
    assert!(r.text().contains("same_key_members"), "{}", r.text());
    env.sys().set_system_setting("same_key_members", "3", "test", "local").unwrap();
    must(change(&d, SET));
}

#[test]
fn k7_the_suggestion_is_a_kind_of_its_own_and_is_never_applied() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    shop(&d);
    for id in ["c1", "c2", "c3"] {
        if id != "c1" {
            assert_eq!(d.put(&format!("{}/CUSTOMER_CREDIT/records/{}", FILES, id), &[("If-None-Match", "*")], &recn(&[("CEILING", "10.00")])).status, 201);
        }
    }
    let r = must(d.get(&format!("{}/catalog/suggest", DB)));
    let items = r.json().arr("items").unwrap().to_vec();
    let sk: Vec<&Json> = items.iter().filter(|i| i.str("kind") == Some("same_key")).collect();
    assert_eq!(sk.len(), 1, "{}", r.text());
    assert_eq!(sk[0].arr("files").unwrap().len(), 2);
    assert!(sk[0].str("match_rate").is_some() || sk[0].get("match_rate").is_some());
    assert!(sk[0].str("command").unwrap().starts_with("wmv catalog same-key "));
    assert!(sk[0].arr("samples").is_some() && sk[0].arr("by").is_some());
    assert_eq!(d.get(&format!("{}/catalog", DB)).json().arr("same_key_sets").map(|a| a.len()), Some(0), "nothing applied");
}

#[test]
fn k10_k13_a_query_goes_through_a_member_and_explain_shows_the_step() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    shop(&d);
    must(change(&d, SET));
    let r = must(query(&d, "LIST CUSTOMERS NAME CREDIT.CEILING PREFS.LANGUAGE BY ID"));
    assert_eq!(rows(&r), vec![vec!["c1", "Ann", "1000.00", "en"], vec!["c2", "Bob", "", ""], vec!["c3", "Cy", "", ""]]);
    assert_eq!(rows(&must(query(&d, "LIST CUSTOMERS NAME WHERE CREDIT IS EMPTY BY ID"))).len(), 2);
    let r = must(d.post(&format!("{}/query/explain", DB), &format!("{{\"sentence\":{}}}", jstr("LIST CUSTOMERS NAME CREDIT.CEILING PREFS.LANGUAGE"))));
    let steps = r.json().get("plan").and_then(|p| p.arr("steps")).expect("steps").to_vec();
    let find = |m: &str| steps.iter().find(|s| s.str("member") == Some(m)).cloned().unwrap_or_else(|| panic!("no step {}: {}", m, r.text()));
    assert_eq!((find("CREDIT").str("kind"), find("CREDIT").str("file"), find("CREDIT").str("read")), (Some("same_key"), Some("CUSTOMER_CREDIT"), Some("key")));
    assert_eq!(find("PREFS").str("read"), Some("index"));
}

#[test]
fn q7_a_person_who_may_not_read_a_member_may_not_use_it_in_any_way() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    shop(&d);
    must(change(&d, SET));
    // user1 reads CUSTOMERS and CUSTOMER_PREFS, not CUSTOMER_CREDIT
    let mut g = Grant::new(Level::Developer);
    g.files.insert("CUSTOMERS".into(), Rights::of(&[Right::Read]));
    g.files.insert("CUSTOMER_PREFS".into(), Rights::of(&[Right::Read]));
    env.sys().set_grant("user1", "main", Some(g), "test").unwrap();
    let u = env.token_client("user1", Level::Developer);
    for s in [
        "LIST CUSTOMERS NAME CREDIT.CEILING",
        "LIST CUSTOMERS NAME WHERE CREDIT IS EMPTY",
        "LIST CUSTOMERS NAME WHERE CREDIT.RATING = \"A\"",
        "LIST CUSTOMERS NAME BY CREDIT.CEILING",
        "COUNT CUSTOMERS PER CREDIT.RATING",
    ] {
        let r = query(&u, s);
        assert_denied(&r, "grant", s);
        assert!(r.json().get("rows").is_none(), "nothing partial: {}", r.text());
    }
    // the members the person may read work
    assert_eq!(query(&u, "LIST CUSTOMERS NAME PREFS.LANGUAGE").status, 200);
    // and the catalog does not tell them of the set
    assert_eq!(u.get(&format!("{}/catalog", DB)).json().arr("same_key_sets").map(|a| a.len()), Some(0));
}

#[test]
fn k20_a_set_write_changes_the_record_and_its_partners_in_one_transaction() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    shop(&d);
    must(change(&d, SET));
    let p = format!("{}/CUSTOMERS/records/c1", FILES);
    let (e_main, e_credit, e_prefs) = (etag(&d, "CUSTOMERS", "c1"), etag(&d, "CUSTOMER_CREDIT", "c1"), etag(&d, "CUSTOMER_PREFS", "p1"));
    let body = |credit_etag: &str, prefs_etag: &str| {
        format!(
            "{{\"fields\":{{\"NAME\":\"Ann B\"}},\"same_key\":{{\"CREDIT\":{{\"fields\":{{\"CEILING\":\"1200.00\"}},\"etag\":{}}},\"PREFS\":{{\"fields\":{{\"LANGUAGE\":\"fr\"}},\"etag\":{}}}}}}}",
            jstr(credit_etag),
            jstr(prefs_etag)
        )
    };
    // a member part for an existing partner with no etag is refused as the main record is without one, and nothing changes
    let r = d.patch(&p, &[("If-Match", &e_main)], "{\"fields\":{\"NAME\":\"Ann B\"},\"same_key\":{\"CREDIT\":{\"fields\":{\"CEILING\":\"1200.00\"}}}}");
    assert_eq!((r.status, r.code()), (428, "precondition.required".to_string()), "{}", r.text());
    assert_eq!(field(&d.get(&p), "NAME"), "Ann");
    // a stale etag on one member refuses the whole write (the answer says which one), nothing changed anywhere
    let r = d.patch(&p, &[("If-Match", &e_main)], &body(&e_credit, "\"stale\""));
    assert_eq!((r.status, r.code()), (412, "record.conflict".to_string()), "{}", r.text());
    assert_eq!(r.json().str("member"), Some("PREFS"));
    assert_eq!(field(&d.get(&p), "NAME"), "Ann");
    assert_eq!(field(&d.get(&format!("{}/CUSTOMER_CREDIT/records/c1", FILES)), "CEILING"), "1000.00");
    assert_eq!(field(&d.get(&format!("{}/CUSTOMER_PREFS/records/p1", FILES)), "LANGUAGE"), "en");
    // the main record's etag is checked too
    let r = d.patch(&p, &[("If-Match", "\"stale\"")], &body(&e_credit, &e_prefs));
    assert_eq!((r.status, r.code()), (412, "record.conflict".to_string()));
    // all three right: one answer, every part new, each with its etag
    let r = d.patch(&p, &[("If-Match", &e_main)], &body(&e_credit, &e_prefs));
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(field(&r, "NAME"), "Ann B");
    let parts = r.json().get("same_key").expect("same_key in the answer").clone();
    assert_eq!(parts.get("CREDIT").and_then(|c| c.get("fields")).and_then(|f| f.str("CEILING")), Some("1200.00"));
    assert_eq!(parts.get("PREFS").and_then(|c| c.get("fields")).and_then(|f| f.str("LANGUAGE")), Some("fr"));
    assert!(parts.get("CREDIT").and_then(|c| c.str("etag")).is_some());
    assert_eq!(field(&d.get(&format!("{}/CUSTOMER_CREDIT/records/c1", FILES)), "CEILING"), "1200.00");
    // the part of a member the file does not have is refused naming it
    let r = d.patch(&p, &[("If-Match", &etag(&d, "CUSTOMERS", "c1"))], "{\"fields\":{},\"same_key\":{\"NOPE\":{\"fields\":{}}}}");
    assert_eq!((r.status, r.code()), (400, "request.invalid".to_string()), "{}", r.text());
    assert!(r.text().contains("NOPE"));
}

#[test]
fn k21_a_member_part_with_no_partner_creates_one_under_the_shared_key() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    shop(&d);
    must(change(&d, SET));
    let p = format!("{}/CUSTOMERS/records/c2", FILES);
    let r = d.patch(
        &p,
        &[("If-Match", &etag(&d, "CUSTOMERS", "c2"))],
        "{\"fields\":{\"STATE\":\"WA\"},\"same_key\":{\"CREDIT\":{\"fields\":{\"CEILING\":\"50.00\"}},\"PREFS\":{\"fields\":{\"LANGUAGE\":\"de\"}}}}",
    );
    assert_eq!(r.status, 200, "{}", r.text());
    // a member that joins by id: the partner's id is the shared key
    let c = d.get(&format!("{}/CUSTOMER_CREDIT/records/c2", FILES));
    assert_eq!((c.status, field(&c, "CEILING")), (200, "50.00".to_string()), "{}", c.text());
    // one that joins by a field: made under the key, holding the key in its field
    let q = d.get(&format!("{}/CUSTOMER_PREFS/records/c2", FILES));
    assert_eq!((q.status, field(&q, "CUST"), field(&q, "LANGUAGE")), (200, "c2".to_string(), "de".to_string()), "{}", q.text());
    // and the query finds them both through the set
    let r = must(query(&d, "LIST CUSTOMERS STATE CREDIT.CEILING PREFS.LANGUAGE WHERE ID = \"c2\""));
    assert_eq!(rows(&r), vec![vec!["c2", "WA", "50.00", "de"]]);
    // a joining value that is not the shared key is refused, nothing written
    let r = d.patch(
        &format!("{}/CUSTOMERS/records/c3", FILES),
        &[("If-Match", &etag(&d, "CUSTOMERS", "c3"))],
        "{\"fields\":{\"STATE\":\"OR\"},\"same_key\":{\"PREFS\":{\"fields\":{\"CUST\":\"zz\",\"LANGUAGE\":\"it\"}}}}",
    );
    assert_eq!(r.status, 422, "{}", r.text());
    assert_eq!(field(&d.get(&format!("{}/CUSTOMERS/records/c3", FILES)), "STATE"), "CA");
}

#[test]
fn k20_each_member_part_needs_the_right_on_its_own_file_and_one_part_refused_refuses_the_whole() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    shop(&d);
    must(change(&d, SET));
    // user1: everything on CUSTOMERS and CUSTOMER_PREFS; on CUSTOMER_CREDIT it may read and update but not create
    let mut g = Grant::new(Level::Developer);
    g.files.insert("CUSTOMERS".into(), Rights::ALL);
    g.files.insert("CUSTOMER_PREFS".into(), Rights::ALL);
    g.files.insert("CUSTOMER_CREDIT".into(), Rights::of(&[Right::Read, Right::Update]));
    env.sys().set_grant("user1", "main", Some(g), "test").unwrap();
    let u = env.token_client("user1", Level::Developer);
    // c3 has no credit partner: creating one is not allowed (and so the write to CUSTOMERS goes with it)
    let r = u.patch(
        &format!("{}/CUSTOMERS/records/c3", FILES),
        &[("If-Match", &etag(&u, "CUSTOMERS", "c3"))],
        "{\"fields\":{\"STATE\":\"OR\"},\"same_key\":{\"PREFS\":{\"fields\":{\"LANGUAGE\":\"it\"}},\"CREDIT\":{\"fields\":{\"CEILING\":\"9.00\"}}}}",
    );
    assert_denied(&r, "grant", "create in CUSTOMER_CREDIT");
    assert_eq!(r.json().str("member"), Some("CREDIT"), "{}", r.text());
    assert_eq!(field(&d.get(&format!("{}/CUSTOMERS/records/c3", FILES)), "STATE"), "CA", "nothing was written");
    assert_eq!(d.get(&format!("{}/CUSTOMER_PREFS/records/c3", FILES)).status, 404, "nor the partner that was allowed");
    // the existing partner may be updated
    let r = u.patch(
        &format!("{}/CUSTOMERS/records/c1", FILES),
        &[("If-Match", &etag(&u, "CUSTOMERS", "c1"))],
        &format!("{{\"fields\":{{}},\"same_key\":{{\"CREDIT\":{{\"fields\":{{\"CEILING\":\"5.00\"}},\"etag\":{}}}}}}}", jstr(&etag(&d, "CUSTOMER_CREDIT", "c1"))),
    );
    assert_eq!(r.status, 200, "{}", r.text());
    // a person who may read but not update a member's file is refused
    let mut g = Grant::new(Level::Developer);
    g.files.insert("CUSTOMERS".into(), Rights::ALL);
    g.files.insert("CUSTOMER_CREDIT".into(), Rights::of(&[Right::Read]));
    env.sys().set_grant("user1", "main", Some(g), "test").unwrap();
    let r = u.patch(
        &format!("{}/CUSTOMERS/records/c1", FILES),
        &[("If-Match", &etag(&u, "CUSTOMERS", "c1"))],
        &format!("{{\"fields\":{{}},\"same_key\":{{\"CREDIT\":{{\"fields\":{{\"CEILING\":\"6.00\"}},\"etag\":{}}}}}}}", jstr(&etag(&d, "CUSTOMER_CREDIT", "c1"))),
    );
    assert_denied(&r, "grant", "update in CUSTOMER_CREDIT");
    assert_eq!(r.json().str("member"), Some("CREDIT"));
}

#[test]
fn a_write_body_with_a_member_it_does_not_know_is_refused_and_nothing_is_written() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    shop(&d);
    let one = format!("{}/CUSTOMERS/records/c1", FILES);
    let e = etag(&d, "CUSTOMERS", "c1");
    // PATCH, PUT (replace and create), POST: a misspelt `fields` used to write nothing and say nothing
    let r = d.patch(&one, &[("If-Match", &e)], "{\"fields\":{\"NAME\":\"X\"},\"feilds\":{}}");
    assert_eq!((r.status, r.code()), (400, "request.invalid".to_string()), "{}", r.text());
    assert!(r.text().contains("feilds"), "{}", r.text());
    assert_eq!(r.json().str("member"), Some("feilds"));
    let r = d.patch(&one, &[("If-Match", &e)], "{\"field\":{\"NAME\":\"X\"},\"fields\":{}}");
    assert_eq!(r.code(), "request.invalid");
    let r = d.put(&one, &[("If-Match", &e)], "{\"fields\":{\"NAME\":\"X\"},\"extra\":1}");
    assert_eq!((r.status, r.code()), (400, "request.invalid".to_string()), "{}", r.text());
    let r = d.put(&format!("{}/CUSTOMERS/records/new1", FILES), &[("If-None-Match", "*")], "{\"fields\":{\"NAME\":\"X\"},\"note\":\"hi\"}");
    assert_eq!((r.status, r.code()), (400, "request.invalid".to_string()), "{}", r.text());
    assert_eq!(d.get(&format!("{}/CUSTOMERS/records/new1", FILES)).status, 404);
    let r = d.post(&format!("{}/CUSTOMERS/records", FILES), "{\"fields\":{\"NAME\":\"X\"},\"bogus\":true}");
    assert_eq!((r.status, r.code()), (400, "request.invalid".to_string()), "{}", r.text());
    // same_key is a member of a PATCH only
    let r = d.put(&one, &[("If-Match", &e)], "{\"fields\":{},\"same_key\":{}}");
    assert_eq!((r.status, r.code()), (400, "request.invalid".to_string()), "{}", r.text());
    // an item of a transaction
    let r = d.post(&format!("{}/batch", DB), "{\"items\":[{\"op\":\"put\",\"file\":\"CUSTOMERS\",\"id\":\"t1\",\"fields\":{\"NAME\":\"T\"},\"if_none_match\":\"*\",\"surprise\":1}]}");
    assert_eq!((r.status, r.code()), (400, "request.invalid".to_string()), "{}", r.text());
    assert_eq!(d.get(&format!("{}/CUSTOMERS/records/t1", FILES)).status, 404);
    // the record itself is as it was
    assert_eq!(field(&d.get(&one), "NAME"), "Ann");
    // and a body with only the members it knows still works
    assert_eq!(d.patch(&one, &[("If-Match", &e)], "{\"id\":\"c1\",\"fields\":{\"NAME\":\"Ann C\"}}").status, 200);
}

#[test]
fn k5_a_set_the_live_version_uses_cannot_be_dropped_and_one_it_does_not_use_can() {
    let env = Env::promoting();
    let d = env.token_client("dev1", Level::Developer);
    shop(&d);
    must(change(&d, SET));
    // a saved query of a version that is live reads CREDIT
    let query = r#"{"webmv":1,"title":"Credit","sentence":"LIST CUSTOMERS NAME CREDIT.CEILING"}"#;
    let bundle = format!("{{\"programs\":{{}},\"files\":{{\"queries/credit.query.json\":{}}}}}", jstr(query));
    let r = d.post(&format!("{}/deployments", DB), &bundle);
    assert_eq!(r.status, 201, "{}", r.text());
    let v = r.json().num("version").unwrap();
    assert_eq!(d.promote_as_dev1("main", v).status, 200);
    for op in [r#"{"op":"drop_same_key","set":"CUST"}"#, r#"{"op":"drop_same_key_member","set":"CUST","member":"CREDIT"}"#] {
        let r = change(&d, op);
        assert_eq!((r.status, r.code()), (409, "catalog.breaks_live".to_string()), "{}: {}", op, r.text());
        assert!(r.text().contains("query credit"), "{}", r.text());
    }
    assert_eq!(d.get(&format!("{}/catalog", DB)).json().arr("same_key_sets").map(|a| a[0].arr("members").unwrap().len()), Some(3), "nothing changed");
    // a member the live query does not use may go
    must(change(&d, r#"{"op":"drop_same_key_member","set":"CUST","member":"PREFS"}"#));
}

#[test]
fn a_drop_tells_what_it_would_break_whole_the_live_queries_and_the_formulas_before_any_rule_of_its_own() {
    basic_vm::computed::install_default();
    let env = Env::promoting();
    let d = env.token_client("dev1", Level::Developer);
    shop(&d);
    // a set of two, a formula that follows its member, and a live saved query that does too
    must(change(&d, r#"{"op":"define_same_key","set":"TWO","members":[{"file":"CUSTOMERS"},{"file":"CUSTOMER_CREDIT","as":"CREDIT"}]}"#));
    must(change(&d, r#"{"op":"define_field","file":"CUSTOMERS","name":"DOUBLE","type":"number(2)","computed":{"expr":"credit.ceiling * 2","mode":"virtual"}}"#));
    let bundle = format!("{{\"programs\":{{}},\"files\":{{\"queries/ceilings.query.json\":{}}}}}", jstr(r#"{"webmv":1,"title":"Ceilings","sentence":"LIST CUSTOMERS NAME CREDIT.CEILING"}"#));
    let r = d.post(&format!("{}/deployments", DB), &bundle);
    assert_eq!(r.status, 201, "{}", r.text());
    assert_eq!(d.promote_as_dev1("main", r.json().num("version").unwrap()).status, 200);
    for op in [r#"{"op":"drop_same_key_member","set":"TWO","member":"CREDIT"}"#, r#"{"op":"drop_same_key","set":"TWO"}"#] {
        let r = change(&d, op);
        // 409 breaks_live, not "a set keeps two members": the person learns what would break first
        assert_eq!((r.status, r.code()), (409, "catalog.breaks_live".to_string()), "{}: {}", op, r.text());
        assert!(r.text().contains("query ceilings") && r.text().contains("formula CUSTOMERS.DOUBLE"), "both are named: {}", r.text());
    }
    assert_eq!(d.get(&format!("{}/catalog", DB)).json().arr("same_key_sets").map(|a| a.len()), Some(1), "nothing changed");
}

#[test]
fn a_live_query_alone_refuses_the_drop_naming_it_and_the_two_member_rule_comes_after() {
    let env = Env::promoting();
    let d = env.token_client("dev1", Level::Developer);
    shop(&d);
    must(change(&d, r#"{"op":"define_same_key","set":"TWO","members":[{"file":"CUSTOMERS"},{"file":"CUSTOMER_CREDIT","as":"CREDIT"}]}"#));
    // with nothing live, the rule of the change is what is told
    let r = change(&d, r#"{"op":"drop_same_key_member","set":"TWO","member":"CREDIT"}"#);
    assert_eq!((r.status, r.code()), (422, "catalog.invalid".to_string()), "{}", r.text());
    assert!(r.text().contains("two members"), "{}", r.text());
    let bundle = format!("{{\"programs\":{{}},\"files\":{{\"queries/ceilings.query.json\":{}}}}}", jstr(r#"{"webmv":1,"title":"Ceilings","sentence":"LIST CUSTOMERS NAME CREDIT.CEILING"}"#));
    let r = d.post(&format!("{}/deployments", DB), &bundle);
    assert_eq!(d.promote_as_dev1("main", r.json().num("version").unwrap()).status, 200);
    let r = change(&d, r#"{"op":"drop_same_key_member","set":"TWO","member":"CREDIT"}"#);
    assert_eq!((r.status, r.code()), (409, "catalog.breaks_live".to_string()), "{}", r.text());
    assert!(r.text().contains("query ceilings") && !r.text().contains("two members"), "{}", r.text());
}

#[test]
fn every_place_that_checks_a_project_knows_the_member_names() {
    basic_vm::computed::install_default();
    let env = Env::promoting();
    let d = env.token_client("dev1", Level::Developer);
    shop(&d);
    must(change(&d, SET));
    let files = [
        ("queries/ceilings.query.json", r#"{"webmv":1,"title":"Ceilings","sentence":"LIST CUSTOMERS NAME CREDIT.CEILING"}"#),
        ("reports/ceilings.report.json", r#"{"webmv":1,"title":"Ceilings","data":{"query":"ceilings"},"detail":[{"field":"NAME","width":20},{"field":"CREDIT.CEILING","width":16}]}"#),
        (
            "dashboards/board.dashboard.json",
            r#"{"webmv":1,"title":"Board","tiles":[{"title":"Total","query":"ceilings","figure":{"column":"CREDIT.CEILING","aggregate":"sum"},"width":1}]}"#,
        ),
    ];
    let f: Vec<String> = files.iter().map(|(n, s)| format!("{}:{}", jstr(n), jstr(s))).collect();
    let bundle = format!("{{\"programs\":{{}},\"files\":{{{}}}}}", f.join(","));
    let c = d.post(&format!("{}/check", DB), &format!("{{\"kind\":\"project\",{}", &bundle[1..]));
    assert_eq!(c.json().boolean("ok"), Some(true), "{}", c.text());
    let r = d.post(&format!("{}/deployments", DB), &bundle);
    assert_eq!(r.status, 201, "{}", r.text());
    assert_eq!(d.promote_as_dev1("main", r.json().num("version").unwrap()).status, 200);
    // the live query, report, dashboard and formula all use CREDIT: the drop is refused, naming them
    let r = change(&d, r#"{"op":"drop_same_key_member","set":"CUST","member":"CREDIT"}"#);
    assert_eq!((r.status, r.code()), (409, "catalog.breaks_live".to_string()), "{}", r.text());
    assert!(r.text().contains("query ceilings"), "{}", r.text());
}
