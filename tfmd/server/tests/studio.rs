// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The studio API, first round, over HTTP (`cleanroom/shared/studio-api.md` sections 0 to 3): the
//! side doors closed to users, deployments as candidates and the live version, promotion (who may,
//! atomically, rollback, retention), the project formats checked against the catalog, forms frozen
//! at deploy time, a catalog change that would break the live version refused, and the checking
//! routes.

mod common;

use auth::jx::Get;
use auth::{Grant, Level, Right, Rights};
use common::*;
use std::time::Duration;
use text::json::{self, Json};

const DB: &str = "/api/v1/dbs/main";

fn esc(s: &str) -> String {
    let mut o = String::new();
    json::write_string(&mut o, s);
    o
}

/// `{"programs": {...}, "files": {...}}`
fn bundle(programs: &[(&str, &str)], files: &[(&str, &str)]) -> String {
    let p: Vec<String> = programs.iter().map(|(n, s)| format!("{}:{}", esc(n), esc(s))).collect();
    let f: Vec<String> = files.iter().map(|(n, s)| format!("{}:{}", esc(n), esc(s))).collect();
    format!("{{\"programs\":{{{}}},\"files\":{{{}}}}}", p.join(","), f.join(","))
}

/// A bundle as the one check route takes it: `{"kind": "project", "programs": ..., "files": ...}`.
fn check_bundle(programs: &[(&str, &str)], files: &[(&str, &str)]) -> String {
    format!("{{\"kind\":\"project\",{}", &bundle(programs, files)[1..])
}

fn mkfile(c: &Client, name: &str) -> Resp {
    c.post(&format!("{}/files", DB), &format!("{{\"name\":\"{}\"}}", name))
}

fn deploy(c: &Client, programs: &[(&str, &str)], files: &[(&str, &str)]) -> Resp {
    c.post(&format!("{}/deployments", DB), &bundle(programs, files))
}

fn deploy_ok(c: &Client, programs: &[(&str, &str)], files: &[(&str, &str)]) -> u64 {
    let r = deploy(c, programs, files);
    assert_eq!(r.status, 201, "{}", r.text());
    assert!(r.header("location").unwrap_or("").contains("/deployments/"), "a new candidate has its Location");
    assert_eq!(r.json().str("state"), Some("candidate"), "{}", r.text());
    r.json().num("version").unwrap()
}

fn promote(c: &Client, v: u64) -> Resp {
    c.post(&format!("{}/deployments/{}/promote", DB, v), "{}")
}

fn deployments(c: &Client) -> Json {
    let r = c.get(&format!("{}/deployments", DB));
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

fn state_of(list: &Json, v: u64) -> String {
    match list.get("items") {
        Some(Json::Arr(a)) => a.iter().find(|x| x.num("version") == Some(v)).and_then(|x| x.str("state")).unwrap_or("absent").to_string(),
        _ => "none".into(),
    }
}

fn change(dev: &Client, body: &str) {
    let r = dev.post(&format!("{}/catalog/changes", DB), body);
    assert_eq!(r.status, 200, "{} -> {}", body, r.text());
}

/// CUSTOMERS(NAME, STATE) and ORDERS(CUSTOMER ref, AMOUNT, STATUS, QTY, PAID, DUE, ITEM + LQTY in the group LINES, TAGS, OWNER, NOTES).
fn make_catalog(dev: &Client) {
    for f in ["CUSTOMERS", "ORDERS"] {
        assert_eq!(mkfile(dev, f).status, 201);
    }
    change(dev, r#"{"op":"define_field","file":"CUSTOMERS","name":"NAME","pos":1,"type":"text"}"#);
    change(dev, r#"{"op":"define_field","file":"CUSTOMERS","name":"STATE","pos":2,"type":"text"}"#);
    change(dev, r#"{"op":"define_field","file":"ORDERS","name":"CUSTOMER","pos":1,"type":"ref","ref":{"file":"CUSTOMERS","reverse":"ORDERS_PLACED"}}"#);
    change(dev, r#"{"op":"define_field","file":"ORDERS","name":"AMOUNT","pos":2,"type":"number(2)"}"#);
    change(dev, r#"{"op":"define_field","file":"ORDERS","name":"STATUS","pos":3,"type":"text"}"#);
    change(dev, r#"{"op":"define_field","file":"ORDERS","name":"QTY","pos":4,"type":"integer"}"#);
    change(dev, r#"{"op":"define_field","file":"ORDERS","name":"PAID","pos":5,"type":"boolean"}"#);
    change(dev, r#"{"op":"define_field","file":"ORDERS","name":"DUE","pos":6,"type":"date"}"#);
    change(dev, r#"{"op":"define_field","file":"ORDERS","name":"ITEM","pos":7,"type":"text","shape":"multi","group":"LINES"}"#);
    change(dev, r#"{"op":"define_field","file":"ORDERS","name":"LQTY","pos":8,"type":"integer","shape":"multi","group":"LINES"}"#);
    change(dev, r#"{"op":"define_field","file":"ORDERS","name":"TAGS","pos":9,"type":"text","shape":"multi"}"#);
    change(dev, r#"{"op":"define_field","file":"ORDERS","name":"OWNER","pos":10,"type":"text"}"#);
    change(dev, r#"{"op":"define_field","file":"ORDERS","name":"NOTES","pos":11,"type":"text"}"#);
}

const SAVE: &str = "subroutine order_save(record as json, result as json out) api\n   result = record\n   return\nend\n";
const LOAD: &str = "subroutine order_load(record as json, result as json out) api\n   result = record\n   return\nend\n";
const ONE_PARAM: &str = "subroutine bad_save(record as json) api\n   return\nend\n";

const OPEN_QUERY: &str = r#"{"webmv":1,"title":"Open orders","sentence":"LIST ORDERS STATUS QTY WHERE STATUS = :status","params":[{"name":"status","type":"text","required":true}]}"#;
const ORDERS_FORM: &str = r#"{
  "webmv": 1,
  "title": "Orders",
  "file": "ORDERS",
  "allow": ["read", "update"],
  "where": "OWNER = :me",
  "list": {"columns": ["status", "qty"], "sort": [{"field": "due"}], "filters": ["status"]},
  "sections": [
    {"title": "Order", "fields": [
      {"field": "status", "label": "State"},
      {"field": "qty", "widget": "number"},
      "paid",
      "due",
      "customer",
      "customer.name",
      {"field": "owner", "hidden": true},
      "notes"
    ]}
  ],
  "defaults": {"status": "open", "qty": 1},
  "rules": [{"when": "paid = TRUE", "then": "readonly", "fields": ["qty", "status"]}, {"when": "status = 'rush' AND qty > 10", "then": "require", "fields": ["notes"]}],
  "handlers": {"load": "order_load", "save": "order_save"}
}"#;
const LINES_FORM: &str = r#"{"webmv":1,"file":"ORDERS","allow":["read","update"],"sections":[{"fields":["status","item","lqty"]}]}"#;
const ALL_FORM: &str = r#"{"webmv":1,"file":"ORDERS"}"#;
const SALES_APP: &str = r#"{"webmv":1,"title":"Sales","menu":[{"label":"Orders","form":"orders"},{"label":"Open","query":"open"}]}"#;

fn good_files() -> Vec<(&'static str, &'static str)> {
    vec![("forms/orders.form.json", ORDERS_FORM), ("forms/lines.form.json", LINES_FORM), ("forms/all.form.json", ALL_FORM), ("queries/open.query.json", OPEN_QUERY), ("apps/sales.app.json", SALES_APP)]
}

fn files_of_good() -> Vec<(&'static str, &'static str)> {
    good_files()
}

fn good_programs() -> Vec<(&'static str, &'static str)> {
    vec![("order_save", SAVE), ("order_load", LOAD)]
}

fn codes(r: &Resp) -> Vec<String> {
    match r.json().get("diagnostics") {
        Some(Json::Arr(a)) => a.iter().filter_map(|d| d.str("code").map(str::to_string)).collect(),
        _ => vec![],
    }
}

// ---- section 0: the side doors --------------------------------------------------------------------

#[test]
fn the_side_doors_refuse_users_even_with_raw_reading_on_and_serve_developers() {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    deploy_and_promote(&dev, &[("hello", "subroutine hello(a as text, b as text out) api\n   b = 'hi ':a\n   return\nend\n")], &[]);
    let mut users = vec![env.token_client("user1", Level::User)];
    let mut c = env.client();
    c.sign_in_fully("user1");
    users.push(c);
    env.sys().set_users_read_raw("main", true, "test", "local").unwrap();
    for u in &users {
        for (m, p, body) in [
            ("POST", format!("{}/call/hello", DB), Some(r#"{"args":{"A":"x"}}"#)),
            ("GET", format!("{}/openapi.json", DB), None),
            ("GET", format!("{}/lists", DB), None),
            ("DELETE", format!("{}/lists/any", DB), None),
        ] {
            let r = u.send(m, &p, &[], body);
            assert_eq!((r.status, r.code()), (403, "permission.denied".to_string()), "{} {} -> {}", m, p, r.text());
        }
    }
    // the developer's doors work
    let r = dev.post(&format!("{}/call/hello", DB), r#"{"args":{"A":"x"}}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(dev.get(&format!("{}/openapi.json", DB)).status, 200);
}

fn deploy_and_promote(dev: &Client, programs: &[(&str, &str)], files: &[(&str, &str)]) -> u64 {
    let v = deploy_ok(dev, programs, files);
    let p = dev.promote_as_dev1("main", v);
    assert_eq!(p.status, 200, "{}", p.text());
    v
}

// ---- section 1: candidates, live, promote ---------------------------------------------------------

#[test]
fn a_deploy_is_a_candidate_that_says_so_and_the_list_makes_the_state_plain() {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    let hello = |n: u32| format!("subroutine hello(b as text out) api\n   b = 'version {}'\n   return\nend\n", n);
    // before anything: nothing is live
    let d = deployments(&dev);
    assert_eq!((d.get("live"), d.num("latest")), (Some(&Json::Null), Some(0)));
    let r = deploy(&dev, &[("hello", &hello(1))], &[]);
    assert_eq!(r.status, 201, "{}", r.text());
    let j = r.json();
    assert_eq!((j.str("state"), j.num("version"), j.get("live")), (Some("candidate"), Some(1), Some(&Json::Null)), "{}", r.text());
    assert!(j.get("promote").unwrap().str("path").unwrap().ends_with("/deployments/1/promote"), "{}", r.text());
    assert!(j.str("digest").unwrap().len() == 64);
    // a candidate changes nothing for anyone else: there is no live program to call
    let r = dev.post(&format!("{}/call/hello", DB), "{}");
    assert_eq!((r.status, r.code().as_str()), (404, "call.not_found"), "{}", r.text());
    assert_eq!(dev.get(&format!("{}/programs", DB)).json().num("version"), Some(0));
    assert_eq!(state_of(&deployments(&dev), 1), "candidate");
    // promoting makes it live
    assert_eq!(dev.promote_as_dev1("main", 1).status, 200);
    let list = deployments(&dev);
    assert_eq!((list.num("live"), state_of(&list, 1)), (Some(1), "live".to_string()));
    assert_eq!(dev.post(&format!("{}/call/hello", DB), "{}").json().get("out").unwrap().str("B"), Some("version 1"));
    // the next deploy is a candidate again, newer than live; live is untouched
    assert_eq!(deploy_ok(&dev, &[("hello", &hello(2))], &[]), 2);
    let list = deployments(&dev);
    assert_eq!((list.num("live"), list.num("latest"), state_of(&list, 1), state_of(&list, 2)), (Some(1), Some(2), "live".to_string(), "candidate".to_string()));
    assert_eq!(dev.post(&format!("{}/call/hello", DB), "{}").json().get("out").unwrap().str("B"), Some("version 1"));
    // a version shows its programs and files; source=1 adds the text
    let one = dev.get(&format!("{}/deployments/2?source=true", DB)).json();
    assert_eq!(one.get("deployment").unwrap().str("state"), Some("candidate"));
    assert!(one.to_text().contains("version 2"), "{}", one.to_text());
    let plain = dev.get(&format!("{}/deployments/2", DB)).text();
    assert!(!plain.contains("version 2'"), "no source without source=true: {}", plain);
    assert_eq!(dev.get(&format!("{}/deployments/9", DB)).status, 404);
    assert_eq!(dev.get(&format!("{}/deployments/x", DB)).status, 404);
    assert_eq!(dev.get(&format!("{}/deployments/2?source=1", DB)).status, 400, "booleans are true or false");
    let v1 = &deployments(&dev);
    assert!(v1.get("items").and_then(|a| if let Json::Arr(a) = a { a.first() } else { None }).and_then(|x| x.str("created_at")).is_some_and(|t| t.ends_with('Z')), "a version has `created_at`, RFC 3339: {}", v1.to_text());
    // promoting the live one again, or one that is not there
    let r = dev.promote_as_dev1("main", 1);
    assert_eq!((r.status, r.code().as_str()), (409, "deployment.already_live"), "{}", r.text());
    assert_eq!(dev.promote_as_dev1("main", 9).status, 404);
}

#[test]
fn promote_is_an_elevated_admins_act_unless_the_database_lets_developers_and_never_a_token() {
    let env = Env::new();
    let dev_token = env.token_client("dev1", Level::Developer);
    let v = deploy_ok(&dev_token, &[("hello", "subroutine hello() api\n   return\nend\n")], &[]);
    // a developer in a session: refused, as delivered
    let mut dev = env.client();
    dev.sign_in_fully("dev1");
    let r = promote(&dev, v);
    assert_eq!((r.status, r.code().as_str()), (403, "permission.denied"), "{}", r.text());
    assert_eq!(r.json().str("reason"), Some("role"));
    assert!(r.text().contains("developers_promote"), "{}", r.text());
    // a token never promotes
    let r = promote(&dev_token, v);
    assert_eq!((r.status, r.code().as_str()), (403, "permission.denied"), "{}", r.text());
    assert_eq!(r.json().str("reason"), Some("role"));
    // a user: refused as a user
    assert_eq!(promote(&env.token_client("user1", Level::User), v).status, 403);
    // an admin who has not entered admin mode is told to
    let mut admin = env.client();
    admin.sign_in_fully("admin1");
    let r = promote(&admin, v);
    assert_eq!((r.status, r.code().as_str()), (403, "permission.denied"), "{}", r.text());
    assert_eq!(r.json().str("reason"), Some("admin_mode"));
    // the setting is an elevated admin's to change, and developers cannot
    let r = dev.send("PATCH", &format!("{}/settings", DB), &[], Some(r#"{"developers_promote":true}"#));
    assert_eq!(r.status, 403);
    assert_eq!(admin.send("PATCH", &format!("{}/settings", DB), &[], Some(r#"{"developers_promote":true}"#)).status, 403, "not elevated");
    // the elevated admin promotes, audited
    let admin = env.elevated("admin2");
    let r = promote(&admin, v);
    // admin2 has no grant in main, but an elevated admin administers every database
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().num("to"), Some(v));
    let audit = env.sys().journals().audit.entries(0, 100_000).unwrap();
    assert!(audit.iter().any(|(_, e)| String::from_utf8_lossy(&e.record_id).contains("promoted") || e.record_id.starts_with(b"promotePD") || String::from_utf8_lossy(&e.record_id).contains("promote")), "the system audit names the elevated request");
    let dbaudit = admin.get(&format!("{}/audit?page_size=1000", DB)).text();
    assert!(dbaudit.contains(&format!("promote v{}", v)) && dbaudit.contains(&format!("deploy v{}", v)), "{}", dbaudit);
    // turn developers_promote on: a developer's session may, a token still may not
    let v2 = deploy_ok(&dev_token, &[("hello", "subroutine hello() api\n   print 'two'\n   return\nend\n")], &[]);
    let r = admin.send("PATCH", &format!("{}/settings", DB), &[], Some(r#"{"developers_promote":true,"apps_enabled":true,"apps_paused":false}"#));
    assert_eq!(r.status, 200, "{}", r.text());
    let s = admin.get(&format!("{}/settings", DB)).json();
    assert_eq!((s.boolean("developers_promote"), s.boolean("apps_enabled"), s.boolean("apps_paused")), (Some(true), Some(true), Some(false)), "{}", s.to_text());
    assert_eq!(promote(&dev_token, v2).status, 403);
    let r = promote(&dev, v2);
    assert_eq!(r.status, 200, "{}", r.text());
    // the settings changes are in the system audit
    let text: String = env.sys().journals().audit.entries(0, 100_000).unwrap().iter().map(|(_, e)| String::from_utf8_lossy(&e.after.clone().unwrap_or_default()).into_owned() + &String::from_utf8_lossy(&e.record_id)).collect::<Vec<_>>().join("\n");
    assert!(text.contains("developers_promote on") && text.contains("apps_enabled on"), "{}", text);
    // a bad value is refused, and the settings are off as delivered
    assert_eq!(admin.send("PATCH", &format!("{}/settings", DB), &[], Some(r#"{"apps_paused":"yes"}"#)).status, 422);
    let fresh = Env::new();
    let a2 = fresh.elevated("admin1");
    let s = a2.get(&format!("{}/settings", DB)).json();
    assert_eq!((s.boolean("developers_promote"), s.boolean("apps_enabled"), s.boolean("apps_paused")), (Some(false), Some(false), Some(false)));
}

#[test]
fn rollback_is_promoting_an_older_version_and_retention_keeps_the_live_one_and_the_last_n() {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    let hello = |n: u32| format!("subroutine hello(b as text out) api\n   b = 'version {}'\n   return\nend\n", n);
    let says = |c: &Client| c.post(&format!("{}/call/hello", DB), "{}").json().get("out").unwrap().str("B").unwrap().to_string();
    for n in 1..=3 {
        deploy_and_promote(&dev, &[("hello", &hello(n))], &[]);
    }
    assert_eq!(says(&dev), "version 3");
    // rollback: version 1 is live again, 2 and 3 are still there
    let r = dev.promote_as_dev1("main", 1);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().num("from"), Some(3));
    assert_eq!(says(&dev), "version 1");
    let list = deployments(&dev);
    assert_eq!((state_of(&list, 1), state_of(&list, 2), state_of(&list, 3)), ("live".into(), "previous".into(), "previous".into()), "{}", list.to_text());
    // retention is a system setting: only an elevated admin changes it
    let admin = env.elevated("admin1");
    assert_eq!(dev.send("PATCH", "/api/v1/system/settings", &[], Some(r#"{"deployments_keep":2}"#)).status, 403);
    assert_eq!(admin.send("PATCH", "/api/v1/system/settings", &[], Some(r#"{"deployments_keep":0}"#)).status, 422);
    let r = admin.send("PATCH", "/api/v1/system/settings", &[], Some(r#"{"deployments_keep":2}"#));
    assert_eq!((r.status, r.json().num("deployments_keep")), (200, Some(2)), "{}", r.text());
    for n in 4..=7 {
        deploy_ok(&dev, &[("hello", &hello(n))], &[]);
    }
    let list = deployments(&dev);
    let kept: Vec<u64> = match list.get("items") {
        Some(Json::Arr(a)) => a.iter().filter_map(|x| x.num("version")).collect(),
        _ => vec![],
    };
    assert_eq!(kept, vec![7, 6, 1], "the last 2 and the live one: {}", list.to_text());
    assert_eq!(says(&dev), "version 1", "pruning never touches what is live");
    assert_eq!(dev.get(&format!("{}/deployments/3", DB)).status, 404, "pruned");
    assert_eq!(dev.promote_as_dev1("main", 3).status, 404);
}

#[test]
fn jobs_and_computed_fields_use_the_live_version_and_switch_when_it_is_promoted() {
    basic_vm::computed::install_default();
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    assert_eq!(mkfile(&dev, "LINES").status, 201);
    change(&dev, r#"{"op":"define_field","file":"LINES","name":"PRICE","pos":1,"type":"number(2)"}"#);
    assert_eq!(dev.put(&format!("{}/files/LINES/records/l1", DB), &[("If-None-Match", "*")], "{\"fields\":{\"PRICE\":\"10.00\"}}").status, 201);
    // (names stage 6: a formula calls a `safe function` of a module that is live; the field is defined once one is)
    let tax = |k: u32| format!("safe function tax(p)\n   return p * {}\nend function\n", k);
    let job = |k: u32| format!("print 'job says {}'\nstop\n", k);
    deploy_and_promote(&dev, &[("fns", &tax(2)), ("report", &job(1))], &[]);
    change(&dev, r#"{"op":"define_field","file":"LINES","name":"TAXED","type":"number(2)","computed":{"expr":"TAX(PRICE)"}}"#);
    let q = || dev.post(&format!("{}/query", DB), r#"{"sentence":"LIST LINES TAXED"}"#).text();
    assert!(q().contains("20.00"));
    assert_eq!(dev.post(&format!("{}/jobs", DB), r#"{"id":"r","program":"report"}"#).status, 201);
    let run = || dev.post(&format!("{}/jobs/r/run", DB), "{}").json().str("output").unwrap_or("?").to_string();
    assert_eq!(run(), "job says 1\n");
    // a candidate: the job and the computed field still use the live version
    let v2 = deploy_ok(&dev, &[("fns", &tax(3)), ("report", &job(2))], &[]);
    assert_eq!(run(), "job says 1\n");
    assert!(q().contains("20.00"), "{}", q());
    // promoted: both switch at once
    assert_eq!(dev.promote_as_dev1("main", v2).status, 200);
    assert_eq!(run(), "job says 2\n");
    assert!(q().contains("30.00"), "{}", q());
    // and back
    assert_eq!(dev.promote_as_dev1("main", 1).status, 200);
    assert_eq!(run(), "job says 1\n");
    assert!(q().contains("20.00"), "{}", q());
}

const PEEK: &str = "subroutine peek(id as text, v as text out) api runs as developer\n   v = read_or_new(secrets, id)<1>\n   return\nend\n";

#[test]
fn a_withdrawn_trust_bites_at_the_next_call_whatever_version_is_live() {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    assert_eq!(mkfile(&dev, "secrets").status, 201);
    assert_eq!(dev.put(&format!("{}/files/secrets/records/k1?view=raw", DB), &[("If-None-Match", "*")], "{\"fields\":[[[\"the combination\"]]]}").status, 201);
    // dev2 may run subroutines but has no right on the file
    let mut g = Grant::new(Level::Developer);
    g.files.insert("secrets".into(), Rights::NONE);
    env.sys().set_grant("dev2", "main", Some(g), "test").unwrap();
    let caller = env.token_client("dev2", Level::Developer);
    let admin = env.elevated("admin1");
    let v1 = deploy_and_promote(&dev, &[("peek", PEEK)], &[]);
    let digest = match dev.get(&format!("{}/programs", DB)).json().get("items") {
        Some(Json::Arr(a)) => a[0].str("digest").unwrap().to_string(),
        _ => panic!(),
    };
    let r = admin.put(&format!("{}/programs/peek/trust", DB), &[], &format!("{{\"digest\":\"{}\",\"definer\":true}}", digest));
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!((r.json().boolean("definer"), r.json().boolean("current")), (Some(true), Some(true)), "{}", r.text());
    assert!(r.json().str("trusted_at").unwrap_or("").ends_with('Z'), "{}", r.text());
    // the old names are refused, naming the new
    let r = admin.put(&format!("{}/programs/peek/trust", DB), &[], &format!("{{\"hash\":\"{}\",\"definer\":true}}", digest));
    assert_eq!((r.status, r.code().as_str()), (400, "request.invalid"), "{}", r.text());
    assert_eq!(admin.get(&format!("{}/trust", DB)).json().arr("items").map(|a| a.len()), Some(1));
    let call = |c: &Client| c.post(&format!("{}/call/peek", DB), r#"{"args":{"ID":"k1"}}"#);
    assert_eq!(call(&caller).status, 200);
    // the same source in a newer version: the approval is by digest, so it still covers it
    let v2 = deploy_and_promote(&dev, &[("peek", PEEK), ("other", "subroutine other() api\n   return\nend\n")], &[]);
    assert_ne!(v1, v2);
    assert_eq!(call(&caller).status, 200, "the approval is of the source, not of the version");
    // the approval is withdrawn: the very next call is refused, in the live version and in a rolled-back one
    assert_eq!(admin.delete(&format!("{}/programs/peek/trust", DB), &[]).status, 204);
    assert_eq!(admin.delete(&format!("{}/programs/peek/trust", DB), &[]).code(), "trust.not_found");
    let r = call(&caller);
    assert_eq!((r.status, r.code().as_str()), (403, "permission.denied"), "{}", r.text());
    assert_eq!((r.json().str("reason"), r.json().str("basic_code")), (Some("grant"), Some("sys.permission.denied")), "{}", r.text());
    assert_eq!(dev.promote_as_dev1("main", v1).status, 200);
    assert_eq!(call(&caller).status, 403, "rolling back does not bring an approval back");
    // and a candidate previewed as a developer is no way around it
    let r = caller.post(&format!("{}/call/peek?version={}", DB, v2), r#"{"args":{"ID":"k1"}}"#);
    assert_eq!(r.status, 403, "{}", r.text());
}

#[test]
fn a_candidate_is_tried_with_version_by_developers_only_with_their_own_rights() {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    let hello = |n: u32| format!("subroutine hello(b as text out) api\n   b = 'version {}'\n   return\nend\n", n);
    deploy_and_promote(&dev, &[("hello", &hello(1))], &[]);
    let v2 = deploy_ok(&dev, &[("hello", &hello(2)), ("extra", "subroutine extra() api\n   return\nend\n")], &[]);
    let b = |r: &Resp| r.json().get("out").and_then(|o| o.str("B")).unwrap_or("?").to_string();
    // the live one by default, the candidate with ?version
    assert_eq!(b(&dev.post(&format!("{}/call/hello", DB), "{}")), "version 1");
    assert_eq!(b(&dev.post(&format!("{}/call/hello?version={}", DB, v2), "{}")), "version 2");
    // the preview lists the candidate's programs and its OpenAPI, and neither is live
    let p = dev.get(&format!("{}/programs?version={}", DB, v2)).json();
    assert_eq!(p.num("version"), Some(v2));
    assert!(dev.get(&format!("{}/openapi.json?version={}", DB, v2)).text().contains("/dbs/main/call/EXTRA"));
    assert!(!dev.get(&format!("{}/openapi.json", DB)).text().contains("/dbs/main/call/EXTRA"));
    assert_eq!(dev.get(&format!("{}/programs", DB)).json().num("version"), Some(1));
    // a version that is not kept, and nonsense
    assert_eq!(dev.post(&format!("{}/call/hello?version=99", DB), "{}").status, 404);
    assert_eq!(dev.post(&format!("{}/call/hello?version=abc", DB), "{}").status, 400);
    // users never preview (they never call): the same refusal with or without ?version
    let user = env.token_client("user1", Level::User);
    for p in [format!("{}/call/hello?version={}", DB, v2), format!("{}/programs?version={}", DB, v2), format!("{}/openapi.json?version={}", DB, v2)] {
        let r = if p.contains("/call/") { user.post(&p, "{}") } else { user.get(&p) };
        assert_eq!((r.status, r.code()), (403, "permission.denied".to_string()), "{}", p);
    }
    // the preview runs with the developer's own rights: a developer without the run right on it is refused
    let mut g = Grant::new(Level::Developer);
    g.files.insert("hello".into(), Rights::of(&[Right::Read]));
    env.sys().set_grant("dev2", "main", Some(g), "test").unwrap();
    let narrow = env.token_client("dev2", Level::Developer);
    assert_eq!(narrow.post(&format!("{}/call/hello?version={}", DB, v2), "{}").status, 403);
}

// ---- section 2 and 3: the formats, checked against the catalog ------------------------------------

#[test]
fn a_good_project_deploys_with_its_forms_frozen_and_the_check_says_the_same_without_storing() {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    make_catalog(&dev);
    let files = good_files();
    // check first: nothing stored
    let r = dev.post(&format!("{}/check", DB), &check_bundle(&good_programs(), &files));
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!((r.json().boolean("ok"), r.json().num("errors")), (Some(true), Some(0)), "{}", r.text());
    assert_eq!(deployments(&dev).num("latest"), Some(0), "a check stores nothing");
    let v = deploy_ok(&dev, &good_programs(), &files);
    let d = dev.get(&format!("{}/deployments/{}", DB, v)).json();
    let forms = match d.get("forms") {
        Some(Json::Arr(a)) => a.clone(),
        _ => panic!("{}", d.to_text()),
    };
    assert_eq!(forms.len(), 3, "three forms are frozen: {}", d.to_text());
    let orders = forms.iter().find(|f| f.str("name") == Some("orders")).unwrap();
    // the resolved field list by stable catalog field id, with types, masking and capabilities
    let f = match orders.get("fields") {
        Some(Json::Arr(a)) => a.clone(),
        _ => panic!(),
    };
    let by = |k: &str| f.iter().find(|x| x.str("key") == Some(k)).unwrap_or_else(|| panic!("no field {}", k)).clone();
    let (status, qty, path) = (by("status"), by("qty"), by("customer.name"));
    assert_eq!((status.num("id"), status.str("type"), status.str("label"), status.boolean("writable")), (Some(3), Some("text"), Some("State"), Some(true)), "{}", status.to_text());
    assert_eq!((qty.str("type"), qty.str("widget"), qty.boolean("masked")), (Some("integer"), Some("number"), Some(false)));
    assert_eq!((path.boolean("readonly"), path.boolean("writable")), (Some(true), Some(false)), "a path is read only: {}", path.to_text());
    assert!(path.to_text().contains("\"path\":[{\"file\":\"ORDERS\""), "{}", path.to_text());
    assert_eq!(by("owner").boolean("hidden"), Some(true));
    assert_eq!(by("customer").str("widget"), Some("lookup"));
    assert_eq!(orders.arr("allow").map(|a| a.len()), Some(2));
    assert_eq!(orders.str("where"), Some("OWNER = :me"));
    assert_eq!(orders.arr("rules").map(|a| a.len()), Some(2));
    assert_eq!(orders.get("handlers").unwrap().str("save"), Some("order_save"));
    assert_eq!(orders.get("defaults").unwrap().str("qty"), Some("1"));
    // the generated form lists every field the catalog has now
    let all = forms.iter().find(|f| f.str("name") == Some("all")).unwrap();
    assert_eq!(all.boolean("generated"), Some(true));
    assert_eq!(all.arr("fields").map(|a| a.len()), Some(11));
    // the digest of the version covers the forms
    assert_eq!(d.get("deployment").unwrap().str("digest").map(str::len), Some(64));
    assert_eq!(dev.promote_as_dev1("main", v).status, 200);
    // a field added to the catalog later is in no live form until a new version is deployed and promoted
    change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"EXTRA","pos":12,"type":"text"}"#);
    let live = dev.get(&format!("{}/deployments/{}", DB, v)).json();
    let all = match live.get("forms") {
        Some(Json::Arr(a)) => a.iter().find(|f| f.str("name") == Some("all")).cloned().unwrap(),
        _ => panic!(),
    };
    assert_eq!(all.arr("fields").map(|a| a.len()), Some(11), "the frozen generated form ignores the later field");
    assert!(!live.to_text().contains("\"EXTRA\""));
    let v2 = deploy_ok(&dev, &good_programs(), &files);
    let d2 = dev.get(&format!("{}/deployments/{}", DB, v2)).json();
    assert!(d2.to_text().contains("\"EXTRA\""), "a new deploy resolves the generated form again");
    // the digest of the same project against a changed catalog differs: the frozen forms are in it
    assert_ne!(d.get("deployment").unwrap().str("digest"), d2.get("deployment").unwrap().str("digest"));
}

#[test]
fn a_rules_when_is_the_query_condition_a_ref_by_the_dot_between_and_a_tree() {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    make_catalog(&dev);
    // `customer.name` is itself one of the form's fields (read only): a rule may read it
    let form = r#"{"webmv":1,"file":"ORDERS","sections":[{"fields":["status","qty","customer","customer.name"]}],"rules":[
        {"when":"customer.name = 'x' OR qty BETWEEN 1 AND 5","then":"hide","fields":["status"]},
        {"when":{"not":{"test":{"quant":"any","expr":{"path":["qty"]},"op":"is_empty"}}},"then":"require","fields":["status"]}]}"#;
    let v = deploy_ok(&dev, &good_programs(), &[("forms/f.form.json", form)]);
    let d = dev.get(&format!("{}/deployments/{}", DB, v)).json();
    let text = d.to_text();
    assert!(text.contains("\"key\":\"customer.name\""), "{}", text);
    // a field the form does not show is refused, naming it; so is a ref path when only the ref is on the form
    for (what, sections, when) in [("a field not on the form", r#""status""#, "qty > 1"), ("a ref path when only the ref is on the form", r#""status","customer""#, "customer.name = 'x'")] {
        let f = format!(r#"{{"webmv":1,"file":"ORDERS","sections":[{{"fields":[{}]}}],"rules":[{{"when":"{}","then":"hide","fields":["status"]}}]}}"#, sections, when);
        let r = deploy(&dev, &good_programs(), &[("forms/g.form.json", f.as_str())]);
        assert_eq!(r.status, 422, "{}: {}", what, r.text());
        assert!(codes(&r).iter().any(|c| c == "rule.unknown_field"), "{}: {}", what, r.text());
        assert!(r.text().contains(when.split_whitespace().next().unwrap()), "names the field: {}", r.text());
    }
    assert!(text.contains("\"tree\":{\"t\":\"or\""), "the browser is given the condition as a tree: {}", text);
}

#[test]
fn a_file_declaration_is_checked_applied_on_promote_and_refused_when_it_would_make_values_invalid() {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    // a bad type and a dotted name are refused at the deploy, naming the file
    for (what, text, code) in [
        ("an unknown type", r#"{"webmv":1,"fields":[{"name":"qty","type":"frobnicate"}]}"#, "file.unknown_type"),
        ("a dotted field name", r#"{"webmv":1,"fields":[{"name":"a.b","type":"text"}]}"#, "file.field_name"),
    ] {
        let r = deploy(&dev, &[], &[("files/ship.file.json", text)]);
        assert_eq!(r.status, 422, "{}: {}", what, r.text());
        assert!(codes(&r).iter().any(|c| c == code), "{}: {}", what, r.text());
        assert!(r.text().contains("files/ship.file.json"), "the diagnostic names the file: {}", r.text());
    }
    // a candidate changes no catalog; promoting applies the declaration
    let v1 = deploy_ok(&dev, &[], &[("files/ship.file.json", r#"{"webmv":1,"description":"Shipments","fields":[{"name":"name","type":"text"},{"name":"qty","type":"integer"},{"name":"sent","type":"date"}]}"#)]);
    assert!(!dev.get(&format!("{}/catalog", DB)).text().contains("ship"), "a candidate changes no catalog");
    let p = dev.promote_as_dev1("main", v1);
    assert_eq!(p.status, 200, "{}", p.text());
    let cat = dev.get(&format!("{}/catalog", DB)).text();
    // names are never folded: the file is `ship`, not `SHIP`, and its fields are as declared
    assert!(cat.contains("\"ship\"") && !cat.contains("\"SHIP\"") && cat.contains("\"sent\""), "{}", cat);
    let r = dev.put(&format!("{}/files/ship/records/s1", DB), &[("If-None-Match", "*")], r#"{"fields":{"name":"Ada","qty":"3"}}"#);
    assert_eq!(r.status, 201, "{}", r.text());
    // retyping a text field that holds "Ada" to integer is refused at the DEPLOY, naming the field and the count: no candidate
    let before = deployments(&dev).num("latest");
    let r = deploy(&dev, &[], &[("files/ship.file.json", r#"{"webmv":1,"fields":[{"name":"name","type":"integer"},{"name":"qty","type":"integer"}]}"#)]);
    assert_eq!(r.status, 422, "{}", r.text());
    let t = r.text();
    assert!(t.contains("name") && t.contains("\"count\":1"), "names the field and the count: {}", t);
    assert_eq!(deployments(&dev).num("latest"), before, "no candidate was made");
    assert_eq!(deployments(&dev).num("live"), Some(v1));
}

#[test]
fn a_program_holding_an_old_query_sentence_is_refused_naming_the_new_words() {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    let old = "program\nexecute 'list orders with status = \"A\" by.dsnd qty'\nend\n";
    let r = deploy(&dev, &[("oldsentence", old)], &[]);
    assert_eq!(r.status, 422, "{}", r.text());
    let t = r.text();
    assert!(t.contains("B0142"), "{}", t);
    assert!(t.contains("WITH is retired: write WHERE") && t.contains("oldsentence.bas") && t.contains("\"line\":2"), "the message names the new word and the line: {}", t);
    assert_eq!(deployments(&dev).num("latest"), Some(0), "nothing was stored");
}

#[test]
fn a_program_name_is_its_file_name_never_folded() {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    let src = "subroutine greet(b as text out) api\n   b = 'hi'\n   return\nend\n";
    let r = deploy(&dev, &[("Greet", src)], &[]);
    assert_eq!(r.status, 422, "{}", r.text());
    assert!(codes(&r).iter().any(|c| c == "project.bad_name"), "{}", r.text());
    assert!(r.text().contains("programs/Greet.bas"), "{}", r.text());
    let c = dev.post(&format!("{}/check", DB), &check_bundle(&[("Greet", src)], &[]));
    assert!(codes(&c).iter().any(|x| x == "project.bad_name"), "{}", c.text());
    // the canonical name is taken
    assert_eq!(deploy(&dev, &[("greet", src)], &[]).status, 201);
}

#[test]
fn deploy_refuses_every_bad_cross_reference_and_stores_nothing() {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    make_catalog(&dev);
    deploy_and_promote(&dev, &good_programs(), &good_files());
    let before = deployments(&dev);
    let form = |sections: &str, extra: &str| format!(r#"{{"webmv":1,"file":"ORDERS"{}{}}}"#, if sections.is_empty() { String::new() } else { format!(r#","sections":[{{"fields":[{}]}}]"#, sections) }, extra);
    type Case = (&'static str, Vec<(&'static str, String)>, Vec<(&'static str, &'static str)>, &'static str);
    let cases: Vec<Case> = vec![
        ("unknown file", vec![("forms/f.form.json", r#"{"webmv":1,"file":"NOSUCH"}"#.into())], vec![], "form.unknown_file"),
        ("unknown field", vec![("forms/f.form.json", form(r#""status","nosuch""#, ""))], vec![], "form.unknown_field"),
        ("a path through a field that is not a ref", vec![("forms/f.form.json", form(r#""status.name""#, ""))], vec![], "form.bad_path"),
        ("a path to a field the target lacks", vec![("forms/f.form.json", form(r#""customer.nosuch""#, ""))], vec![], "form.bad_path"),
        ("a widget that does not fit the type", vec![("forms/f.form.json", form(r#"{"field":"qty","widget":"checkbox"}"#, ""))], vec![], "form.widget_type"),
        ("a select with no allowed values", vec![("forms/f.form.json", form(r#"{"field":"status","widget":"select"}"#, ""))], vec![], "form.select_needs_allowed"),
        ("a writable group without all its columns", vec![("forms/f.form.json", form(r#""item""#, r#","allow":["read","update"]"#))], vec![], "form.group_partial"),
        ("a writable group with a hidden column", vec![("forms/f.form.json", form(r#""item",{"field":"lqty","hidden":true}"#, r#","allow":["read","update"]"#))], vec![], "form.group_partial"),
        ("a path made writable", vec![("forms/f.form.json", form(r#"{"ref":"customer.name","readonly":false}"#, ""))], vec![], "form.path_writable"),
        ("a field listed twice", vec![("forms/f.form.json", form(r#""status","STATUS""#, ""))], vec![], "form.duplicate_field"),
        ("create without read", vec![("forms/f.form.json", form("", r#","allow":["create"]"#))], vec![], "form.allow_needs_read"),
        ("a rule over a field not on the form", vec![("forms/f.form.json", form(r#""status""#, r#","rules":[{"when":"status = 'x'","then":"hide","fields":["qty"]}]"#))], vec![], "rule.unknown_field"),
        ("a rule reading a field not on the form", vec![("forms/f.form.json", form(r#""status""#, r#","rules":[{"when":"qty > 1","then":"hide","fields":["status"]}]"#))], vec![], "rule.unknown_field"),
        ("a rule over a multivalued field", vec![("forms/f.form.json", form(r#""status","tags""#, r#","rules":[{"when":"status = 'x'","then":"hide","fields":["tags"]}]"#))], vec![], "rule.multivalued"),
        ("a rule with a type error", vec![("forms/f.form.json", form(r#""status","qty""#, r#","rules":[{"when":"qty = 'many'","then":"hide","fields":["status"]}]"#))], vec![], "rule.type"),
        ("a rule with a syntax error", vec![("forms/f.form.json", form(r#""status""#, r#","rules":[{"when":"status = ","then":"hide","fields":["status"]}]"#))], vec![], "query."),
        ("a rule with the retired arrow", vec![("forms/f.form.json", form(r#""status","customer""#, r#","rules":[{"when":"customer->name = 'x'","then":"hide","fields":["status"]}]"#))], vec![], "query.removed_keyword"),
        ("a rule with the old parenthesised list", vec![("forms/f.form.json", form(r#""status""#, r#","rules":[{"when":"status IN ('a','b')","then":"hide","fields":["status"]}]"#))], vec![], "query.removed_keyword"),
        ("a rule comparing a list with no ANY", vec![("forms/f.form.json", form(r#""status","tags""#, r#","rules":[{"when":"tags = 'x'","then":"hide","fields":["status"]}]"#))], vec![], "rule.multivalued"),
        ("a rule reading a field the form hides behind a path it does not follow", vec![("forms/f.form.json", form(r#""status""#, r#","rules":[{"when":"customer.name = 'x'","then":"hide","fields":["status"]}]"#))], vec![], "rule.unknown_field"),
        ("a handler that is not in the bundle", vec![("forms/f.form.json", form("", r#","handlers":{"save":"nosuch_save"}"#))], vec![], "form.handler_missing"),
        ("a handler with the wrong signature", vec![("forms/f.form.json", form("", r#","handlers":{"save":"bad_save"}"#))], vec![("bad_save", ONE_PARAM)], "form.handler_signature"),
        ("a default that is not a value of the type", vec![("forms/f.form.json", form(r#""qty""#, r#","defaults":{"qty":"many"}"#))], vec![], "form.default_type"),
        ("a default for a field that is not on the form", vec![("forms/f.form.json", form(r#""status""#, r#","defaults":{"qty":1}"#))], vec![], "form.default_unknown"),
        ("a row scope that does not resolve", vec![("forms/f.form.json", form("", r#","where":"NOSUCH = :me""#))], vec![], "form.where"),
        ("a list column that is not on the form", vec![("forms/f.form.json", form(r#""status""#, r#","list":{"columns":["qty"]}"#))], vec![], "form.list_unknown"),
        ("a natural sort of a number field", vec![("forms/f.form.json", form(r#""status","qty""#, r#","list":{"sort":[{"field":"qty","natural":true}]}"#))], vec![], "form.list_natural"),
        ("SELECT ... TO in a saved query", vec![("queries/q.query.json", r#"{"webmv":1,"title":"t","sentence":"SELECT ORDERS WHERE STATUS = 'open' TO keep"}"#.into())], vec![], "query.select_to"),
        ("a saved query naming a missing field", vec![("queries/q.query.json", r#"{"webmv":1,"title":"t","sentence":"LIST ORDERS NOSUCH"}"#.into())], vec![], "query.invalid"),
        ("a saved query with an undeclared parameter", vec![("queries/q.query.json", r#"{"webmv":1,"title":"t","sentence":"LIST ORDERS WHERE STATUS = :nobody"}"#.into())], vec![], "query.invalid"),
        ("an app naming a form that is not there", vec![("apps/a.app.json", r#"{"webmv":1,"title":"t","menu":[{"label":"x","form":"nosuch"}]}"#.into())], vec![], "app.unknown_form"),
        ("an app naming a query that is not there", vec![("apps/a.app.json", r#"{"webmv":1,"title":"t","menu":[{"label":"x","query":"nosuch"}]}"#.into())], vec![], "app.unknown_query"),
        ("an unknown version", vec![("forms/f.form.json", r#"{"webmv":"form/2","file":"ORDERS"}"#.into())], vec![], "format.unknown_version"),
        ("a name inside the file", vec![("forms/f.form.json", r#"{"webmv":1,"name":"f","file":"ORDERS"}"#.into())], vec![], "format.name_in_file"),
        ("a file in the wrong directory", vec![("apps/f.form.json", r#"{"webmv":1,"file":"ORDERS"}"#.into())], vec![], "project.misplaced"),
        ("a file with a bad name", vec![("forms/Orders.form.json", r#"{"webmv":1,"file":"ORDERS"}"#.into())], vec![], "project.bad_name"),
        ("a program that does not compile", vec![], vec![("broken", "print nothing.assigned\n")], "B"),
    ];
    assert!(cases.len() >= 30);
    for (what, files, programs, code) in &cases {
        let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (*p, t.as_str())).collect();
        let mut progs: Vec<(&str, &str)> = good_programs();
        progs.extend(programs.iter().copied());
        let r = deploy(&dev, &progs, &files);
        assert_eq!(r.status, 422, "{}: {}", what, r.text());
        let cs = codes(&r);
        assert!(cs.iter().any(|c| c.starts_with(code)), "{}: expected {} among {:?}: {}", what, code, cs, r.text());
        // the diagnostics have the compiler's shape: file, line, column, code, severity, message
        match r.json().get("diagnostics") {
            Some(Json::Arr(a)) => assert!(a.iter().all(|d| d.str("file").is_some() && d.num("line").is_some() && d.num("column").is_some() && d.str("severity").is_some() && d.str("message").is_some()), "{}", r.text()),
            _ => panic!("{}", r.text()),
        }
        // the check route says the same and stores nothing either
        let c = dev.post(&format!("{}/check", DB), &check_bundle(&progs, &files));
        assert_eq!((c.status, c.json().boolean("ok")), (200, Some(false)), "{}: {}", what, c.text());
        assert!(codes(&c).iter().any(|x| x.starts_with(code)), "{}: check: {}", what, c.text());
        let after = deployments(&dev);
        assert_eq!(after.to_text(), before.to_text(), "{}: a refused deploy changes nothing", what);
    }
    // a natural sort of a text field is accepted, deploys, and is carried in the frozen form
    let natural_form = form(r#""status","qty""#, r#","list":{"columns":["status","qty"],"sort":[{"field":"status","natural":true},{"field":"qty","desc":true}]}"#);
    let r = dev.post(&format!("{}/check", DB), &format!(r#"{{"kind":"project","file":"forms/f.form.json","text":{}}}"#, esc(&natural_form)));
    assert_eq!((r.status, r.json().boolean("ok")), (200, Some(true)), "natural on a text field: {}", r.text());
    // a code "F.123"-less check of the one-file form
    let r = dev.post(&format!("{}/check", DB), &format!(r#"{{"kind":"project","file":"forms/f.form.json","text":{}}}"#, esc(r#"{"webmv":1,"file":"NOSUCH"}"#)));
    assert!(codes(&r).contains(&"form.unknown_file".to_string()), "{}", r.text());
    let r = dev.post(&format!("{}/check", DB), &format!(r#"{{"kind":"project","file":"programs/x.bas","text":{}}}"#, esc("print nothing_assigned\n")));
    assert_eq!(r.json().boolean("ok"), Some(false), "{}", r.text());
    let r = dev.post(&format!("{}/check", DB), &format!(r#"{{"kind":"project","file":"forms/F.form.json","text":{}}}"#, esc(r#"{"webmv":1,"file":"ORDERS"}"#)));
    assert!(codes(&r).contains(&"project.bad_name".to_string()), "{}", r.text());
    // and a user cannot check
    assert_eq!(env.token_client("user1", Level::User).post(&format!("{}/check", DB), "{\"kind\":\"project\"}").status, 403);
    // a check names its kind
    let r = dev.post(&format!("{}/check", DB), &bundle(&good_programs(), &files_of_good()));
    assert_eq!((r.status, r.code().as_str()), (400, "request.invalid"), "{}", r.text());
    assert_eq!(dev.post(&format!("{}/check", DB), "{\"kind\":\"nonsense\"}").status, 400);
}

#[test]
fn a_catalog_change_that_would_break_the_live_version_is_refused_with_the_list() {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    make_catalog(&dev);
    // nothing live yet: any change is fine
    let admin = env.elevated("admin1");
    change(&admin, r#"{"op":"define_field","file":"ORDERS","name":"SCRATCH","pos":12,"type":"text"}"#);
    change(&admin, r#"{"op":"drop_field","file":"ORDERS","name":"SCRATCH"}"#);
    // a candidate does not count: only the live version is protected
    let v = deploy_ok(&dev, &good_programs(), &[("forms/orders.form.json", ORDERS_FORM), ("forms/lines.form.json", LINES_FORM), ("queries/open.query.json", OPEN_QUERY)]);
    change(&admin, r#"{"op":"define_field","file":"ORDERS","name":"TEMP","pos":13,"type":"text"}"#);
    change(&admin, r#"{"op":"drop_field","file":"ORDERS","name":"TEMP"}"#);
    assert_eq!(dev.promote_as_dev1("main", v).status, 200);
    let refused = |body: &str, what: &str| {
        let r = admin.post(&format!("{}/catalog/changes", DB), body);
        assert_eq!((r.status, r.code().as_str()), (409, "catalog.breaks_live"), "{}: {}", what, r.text());
        assert!(r.text().contains(what), "{} not in {}", what, r.text());
        r
    };
    // a field a live form uses removed
    refused(r#"{"op":"drop_field","file":"ORDERS","name":"QTY"}"#, "QTY");
    // the live saved query reads STATUS
    let r = refused(r#"{"op":"drop_field","file":"ORDERS","name":"STATUS"}"#, "query open");
    assert!(r.text().contains("form orders"), "the list names every user of it: {}", r.text());
    // retyped out of its family
    refused(r#"{"op":"retype_field","file":"ORDERS","name":"QTY","type":"text","apply":true}"#, "was a integer and is now a text");
    // a group changed under a frozen form
    refused(r#"{"op":"alter_field","file":"ORDERS","name":"LQTY","group":""}"#, "group");
    // none of those changed anything
    let cat = dev.get(&format!("{}/catalog", DB)).text();
    assert!(cat.contains("\"QTY\"") && cat.contains("\"STATUS\"") && cat.contains("\"LQTY\""), "the catalog is as it was");
    // what is allowed: a field no live form or query uses, a retype within the family, a new field
    change(&admin, r#"{"op":"drop_field","file":"ORDERS","name":"TAGS"}"#);
    change(&admin, r#"{"op":"retype_field","file":"ORDERS","name":"QTY","type":"number","apply":true}"#);
    change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"LATER","pos":14,"type":"text"}"#);
    // the way out: deploy and promote a version that does not use the field; then it may go
    let no_qty = ORDERS_FORM.replace(r#"{"field": "qty", "widget": "number"},"#, "").replace(r#""list": {"columns": ["status", "qty"], "sort": [{"field": "due"}], "filters": ["status"]},"#, "").replace(r#""defaults": {"status": "open", "qty": 1},"#, "").replace(r#"{"when": "paid = TRUE", "then": "readonly", "fields": ["qty", "status"]}, {"when": "status = 'rush' AND qty > 10", "then": "require", "fields": ["notes"]}"#, "");
    assert!(!no_qty.contains("qty"), "{}", no_qty);
    let open_no_qty = r#"{"webmv":1,"title":"Open orders","sentence":"LIST ORDERS STATUS WHERE STATUS = :status","params":[{"name":"status","type":"text"}]}"#;
    let v2 = deploy_ok(&dev, &good_programs(), &[("forms/orders.form.json", &no_qty), ("forms/lines.form.json", LINES_FORM), ("queries/open.query.json", open_no_qty)]);
    // still refused while the candidate is only a candidate
    refused(r#"{"op":"drop_field","file":"ORDERS","name":"QTY"}"#, "QTY");
    assert_eq!(dev.promote_as_dev1("main", v2).status, 200);
    change(&admin, r#"{"op":"drop_field","file":"ORDERS","name":"QTY"}"#);
    // and an old version that used it can no longer be promoted: it does not fit the catalog (rollback is refused loudly)
    let r = dev.promote_as_dev1("main", v);
    assert_eq!((r.status, r.code().as_str()), (422, "deployment.stale"), "{}", r.text());
    assert!(r.text().contains("QTY"), "{}", r.text());
    assert_eq!(deployments(&dev).num("live"), Some(v2), "the refused promotion changed nothing");
}

#[test]
fn a_promotion_names_what_it_changes_and_every_app_whose_reach_changes() {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    make_catalog(&dev);
    let names = |j: &Json, k: &str| -> Vec<String> {
        match j.get("changes").and_then(|c| c.get(k)) {
            Some(Json::Arr(a)) => a.iter().filter_map(|x| if let Json::Str(s) = x { Some(s.clone()) } else { None }).collect(),
            _ => vec![],
        }
    };
    let apps = |j: &Json| -> Vec<(String, String)> {
        match j.get("changes").and_then(|c| c.get("apps")) {
            Some(Json::Arr(a)) => a.iter().map(|x| (x.str("app").unwrap().to_string(), x.str("change").unwrap().to_string())).collect(),
            _ => vec![],
        }
    };
    let go = |programs: &[(&str, &str)], files: &[(&str, &str)]| {
        let v = deploy_ok(&dev, programs, files);
        let r = dev.promote_as_dev1("main", v);
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()
    };
    // the first promotion: everything is added, and the app is new
    let j = go(&good_programs(), &good_files());
    let added = names(&j, "added");
    for want in ["program/order_save", "form/orders", "frozen/orders", "frozen/all", "app/sales", "query/open"] {
        assert!(added.iter().any(|a| a == want), "{} is not in {:?}", want, added);
    }
    assert_eq!(apps(&j), vec![("sales".to_string(), "added".to_string())]);
    assert_eq!((j.get("from"), j.num("to")), (Some(&Json::Null), Some(1)));
    // a changed saved query changes the app that menus it, and only it
    let open2 = OPEN_QUERY.replace("STATUS QTY", "STATUS QTY DUE");
    let files2: Vec<(&str, &str)> = good_files().into_iter().map(|(p, t)| if p.starts_with("queries/") { (p, open2.as_str()) } else { (p, t) }).collect();
    let j = go(&good_programs(), &files2);
    assert_eq!((names(&j, "changed"), names(&j, "added"), names(&j, "removed")), (vec!["query/open".to_string()], vec![], vec![]), "{}", j.to_text());
    assert_eq!(apps(&j), vec![("sales".to_string(), "changed".to_string())]);
    // a file nothing menus changes no app
    let mut files3 = files2.clone();
    files3.push(("queries/other.query.json", r#"{"webmv":1,"title":"Other","sentence":"LIST ORDERS STATUS"}"#));
    let j = go(&good_programs(), &files3);
    assert_eq!((names(&j, "added"), apps(&j)), (vec!["query/other".to_string()], vec![]), "{}", j.to_text());
    // a handler a form calls changed: the program changed, and the app that reaches it
    let save2 = SAVE.replace("result = record", "result = record\n   print 'saved'");
    let j = go(&[("order_save", &save2), ("order_load", LOAD)], &files3);
    assert_eq!(names(&j, "changed"), vec!["program/order_save".to_string()], "{}", j.to_text());
    assert_eq!(apps(&j), vec![("sales".to_string(), "changed".to_string())]);
    // a file removed, and an app removed
    let files5: Vec<(&str, &str)> = files3.iter().copied().filter(|(p, _)| *p != "apps/sales.app.json").collect();
    let j = go(&[("order_save", &save2), ("order_load", LOAD)], &files5);
    assert_eq!(names(&j, "removed"), vec!["app/sales".to_string()]);
    assert_eq!(apps(&j), vec![("sales".to_string(), "removed".to_string())]);
}

#[test]
fn promoting_never_leaves_the_database_half_switched_while_runs_go_on() {
    // Calls in flight while a promotion happens each see ONE version, never a mixture.
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    // two programs that must always agree: the front calls the back
    let front = |n: u32| format!("subroutine front(r as text out) api\n   call back(x)\n   r = 'front{} ':x\n   return\nend\n", n);
    let back = |n: u32| format!("subroutine back(byref x)\n   x = 'back{}'\n   return\nend\n", n);
    deploy_and_promote(&dev, &[("front", &front(1)), ("back", &back(1))], &[]);
    let v2 = deploy_ok(&dev, &[("front", &front(2)), ("back", &back(2))], &[]);
    let sock = dev.sock.clone();
    let bearer = dev.bearer.clone();
    let workers: Vec<_> = (0..4)
        .map(|_| {
            let (sock, bearer) = (sock.clone(), bearer.clone());
            std::thread::spawn(move || {
                let c = Client { sock, bearer, cookie: None, csrf: None };
                let mut seen = Vec::new();
                for _ in 0..40 {
                    let r = c.post(&format!("{}/call/front", DB), "{}");
                    assert_eq!(r.status, 200, "{}", r.text());
                    seen.push(r.json().get("out").unwrap().str("R").unwrap().to_string());
                }
                seen
            })
        })
        .collect();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(dev.promote_as_dev1("main", v2).status, 200);
    let mut all = Vec::new();
    for w in workers {
        all.extend(w.join().unwrap());
    }
    for s in &all {
        assert!(s == "front1 back1" || s == "front2 back2", "a mixed answer: {}", s);
    }
    assert!(all.iter().any(|s| s == "front2 back2"), "the new version was used after the promotion");
}

// ---- section 3: the checking routes ----------------------------------------------------------------

#[test]
fn basic_check_echoes_seq_caches_by_source_limits_the_text_and_has_its_own_rate_limit() {
    let mut opts = Opts::default();
    opts.cfg = Box::new(|c| c.api.basic_check_per_min = 12);
    let env = Env::with(opts);
    let dev = env.token_client("dev1", Level::Developer);
    let url = format!("{}/check", DB);
    let wrap = |body: &str| format!("{{\"kind\":\"basic\",{}", &body[1..]);
    let post = |body: &str| dev.post(&url, &wrap(body));
    // a good program: no diagnostics, the seq comes back unchanged (a number, a text, anything)
    let r = post(r#"{"source":"print 'hi'\nend\n","seq":17}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    assert_eq!((j.get("seq"), j.boolean("cached"), j.arr("diagnostics").map(|d| d.len())), (Some(&Json::Num("17".into())), Some(false), Some(0)), "{}", r.text());
    assert_eq!(j.str("kind"), Some("basic"));
    let r = post(r#"{"source":"print 'hi'\nend\n","seq":"abc"}"#);
    assert_eq!((r.json().get("seq"), r.json().boolean("cached")), (Some(&Json::Str("abc".into())), Some(true)), "the same text is answered from the cache: {}", r.text());
    // a bad one: diagnostics with line, column and code; cached on the second ask, same answer
    let bad = r#"{"source":"x = 1\nprint nothing_assigned\n","seq":1}"#;
    let (a, b) = (post(bad), post(bad));
    let d = a.json().arr("diagnostics").unwrap().clone();
    let e = d.iter().find(|x| x.str("severity") == Some("error")).unwrap_or_else(|| panic!("{}", a.text()));
    assert!(e.num("line") == Some(2) && e.str("code") == Some("B0111") && e.num("column") == Some(7), "{}", a.text());
    assert_eq!((a.json().boolean("cached"), b.json().boolean("cached")), (Some(false), Some(true)));
    assert_eq!(a.json().get("diagnostics").unwrap().to_text(), b.json().get("diagnostics").unwrap().to_text());
    // a change of one character is a different source: not from the cache
    assert_eq!(post(r#"{"source":"x = 1\nprint nothing_assigned \n","seq":2}"#).json().boolean("cached"), Some(false));
    // the limit: 1 MB is taken, a byte more is refused (413) before it is read for errors
    let at_limit = format!("{{\"source\":{}}}", esc(&format!("* {}\n", "x".repeat(1 << 20).get(..(1 << 20) - 3).unwrap())));
    assert_eq!(at_limit.len() > 1 << 20, true);
    let r = post(&at_limit);
    assert_eq!(r.status, 200, "{}", &r.text()[..r.text().len().min(200)]);
    let big = format!("{{\"source\":{}}}", esc(&"x".repeat((1 << 20) + 1)));
    let r = post(&big);
    assert_eq!((r.status, r.code().as_str()), (413, "basic.too_large"));
    // validation
    assert_eq!(post(r#"{"seq":1}"#).status, 400);
    assert_eq!(post(r#"{"source":5}"#).status, 400);
    // developer role only
    assert_eq!(env.token_client("user1", Level::User).post(&url, &wrap(r#"{"source":"print 1"}"#)).status, 403);
    // its own rate limit (12 a minute here): the ones above used some; keep going until it answers 429, and the rest of the API still answers
    let mut limited = None;
    for i in 0..40 {
        let r = post(&format!("{{\"source\":\"print {}\"}}", i));
        if r.status == 429 {
            limited = Some(r);
            break;
        }
    }
    let r = limited.expect("the route has its own rate limit");
    assert_eq!(r.code(), "rate.limited");
    assert!(r.header("retry-after").is_some());
    assert_eq!(dev.get("/api/v1/dbs").status, 200, "the limit is the route's own");
}

#[test]
fn the_schemas_and_the_language_reference_are_served_without_signing_in() {
    let env = Env::new();
    let anon = env.client();
    for kind in ["query", "form", "app", "report", "file"] {
        let r = anon.get(&format!("/api/v1/schemas/{}-1.json", kind));
        assert_eq!(r.status, 200, "{}", r.text());
        assert!(r.header("content-type").unwrap().starts_with("application/schema+json"));
        let j = r.json();
        assert_eq!(j.str("$schema"), Some("https://json-schema.org/draft/2020-12/schema"));
        assert_eq!(r.text(), studio::formats::schema(kind).unwrap().to_text(), "the served schema is the generated one");
    }
    let r = anon.get("/api/v1/schemas/form-2.json");
    assert_eq!((r.status, r.code().as_str()), (404, "schema.not_found"));
    assert_eq!(anon.get("/api/v1/schemas/nothing").status, 404);
    // the reference: the compiler's, machine readable
    let r = anon.get("/api/v1/basic/reference.json");
    assert_eq!(r.status, 200);
    let j = r.json();
    assert_eq!(j.str("language"), Some("WebMV BASIC"));
    for k in ["statements", "functions", "reserved_words", "diagnostics", "operators", "api_types"] {
        assert!(j.arr(k).is_some(), "{} is missing: {}", k, &r.text()[..200]);
    }
}

#[test]
fn the_openapi_document_has_the_new_routes_and_their_access() {
    let env = Env::new();
    let doc = env.client().get("/api/v1/openapi.json").json();
    let paths = doc.object("paths").unwrap();
    let access = |p: &str, m: &str| paths.iter().find(|(x, _)| x == p).and_then(|(_, v)| v.get(m)).and_then(|o| o.str("x-webmv-access")).unwrap_or_else(|| panic!("{} {}", m, p)).to_string();
    assert!(access("/dbs/{db}/call/{name}", "post").contains("developer"));
    assert!(access("/dbs/{db}/openapi.json", "get").contains("developer"));
    assert!(access("/dbs/{db}/lists", "get").contains("developer"));
    assert!(access("/dbs/{db}/deployments/{version}/promote", "post").contains("developers_promote"));
    assert!(access("/dbs/{db}/check", "post").contains("developer"));
    assert!(access("/dbs/{db}/deployments", "post").contains("developer"));
    assert!(access("/dbs/{db}/programs/{name}/trust", "put").contains("admin"));
    assert!(!doc.to_text().contains("/db/{db}") && !doc.to_text().contains("/api/v0"), "no old path is left in the document");
    assert!(access("/schemas/{schema}", "get").contains("no sign-in"));
    assert!(access("/basic/reference.json", "get").contains("no sign-in"));
    assert!(access("/dbs/{db}/deployments", "get").contains("developer"));
}
