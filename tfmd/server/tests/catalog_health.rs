// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! W6a: the data health of the catalog - `GET /dbs/{db}/catalog/health` (rows and bytes per group, growth in the audit
//! window, stale writes, levels from the seven system settings, sampling, invalid counts, rights; counts only), and the MCP tool
//! `get_catalog_health` that is the same route.

mod common;

use auth::jx::Get;
use auth::Level;
use common::*;
use text::json::Json;

const DB: &str = "/api/v1/dbs/main";

fn change(c: &Client, body: &str) {
    let r = c.post(&format!("{}/catalog/changes", DB), body);
    assert_eq!(r.status, 200, "{}: {}", body, r.text());
}

/// A file ORDERS with a name, a number and a group LINES of two columns.
fn orders(dev: &Client) {
    assert_eq!(make_file(dev, "ORDERS", "").status, 201);
    change(dev, r#"{"op":"define_field","file":"ORDERS","name":"NAME","pos":1,"type":"text"}"#);
    change(dev, r#"{"op":"define_field","file":"ORDERS","name":"AMOUNT","pos":2,"type":"integer"}"#);
    change(dev, r#"{"op":"define_field","file":"ORDERS","name":"ITEM","pos":3,"type":"text","shape":"multi","group":"LINES"}"#);
    change(dev, r#"{"op":"define_field","file":"ORDERS","name":"QTY","pos":4,"type":"integer","shape":"multi","group":"LINES"}"#);
}

/// A record of `rows` rows of the group.
fn lines(rows: usize) -> String {
    let r: Vec<String> = (0..rows).map(|i| format!(r#"{{"ITEM":"item{}","QTY":"{}"}}"#, i, i + 1)).collect();
    format!(r#"{{"fields":{{"NAME":"n","AMOUNT":"1","LINES":[{}]}}}}"#, r.join(","))
}

fn put(dev: &Client, id: &str, body: &str) -> Resp {
    dev.put(&format!("{}/files/ORDERS/records/{}", DB, id), &[("If-None-Match", "*")], body)
}

fn health(c: &Client) -> Json {
    let r = c.get(&format!("{}/catalog/health", DB));
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

fn file_of(h: &Json, name: &str) -> Json {
    match h.get("files") {
        Some(Json::Arr(a)) => a.iter().find(|f| f.str("name") == Some(name)).cloned().unwrap_or_else(|| panic!("no file {} in {}", name, h.to_text())),
        _ => panic!("no files in {}", h.to_text()),
    }
}

fn group_of(f: &Json, name: &str) -> Json {
    match f.get("groups") {
        Some(Json::Arr(a)) => a.iter().find(|g| g.str("name") == Some(name)).cloned().unwrap_or_else(|| panic!("no group {} in {}", name, f.to_text())),
        _ => panic!("no groups in {}", f.to_text()),
    }
}

fn n(j: &Json, path: &[&str]) -> u64 {
    let mut cur = j.clone();
    for p in &path[..path.len() - 1] {
        cur = cur.get(p).cloned().unwrap_or_else(|| panic!("no {} in {}", p, cur.to_text()));
    }
    cur.num(path[path.len() - 1]).unwrap_or_else(|| panic!("no number {:?} in {}", path, j.to_text()))
}

fn set(env: &Env, name: &str, value: &str) {
    env.sys().set_system_setting(name, value, "test", "local").unwrap_or_else(|e| panic!("{}: {}", name, e));
}

#[test]
fn rows_bytes_and_the_levels_at_their_edges() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    orders(&dev);
    set(&env, "group_notice_rows", "5");
    set(&env, "group_warning_rows", "10");
    // 5 rows: ok; 6: notice; 10: notice; 11: warning
    for (id, rows) in [("o5", 5), ("o6", 6), ("o10", 10), ("o11", 11)] {
        assert_eq!(put(&dev, id, &lines(rows)).status, 201);
        let g = group_of(&file_of(&health(&dev), "ORDERS"), "LINES");
        let want = match rows {
            5 => "ok",
            6 | 10 => "notice",
            _ => "warning",
        };
        assert_eq!(g.str("level"), Some(want), "{} rows: {}", rows, g.to_text());
        if want == "ok" {
            assert!(g.get("reason").is_none() && g.get("fix").is_none(), "{}", g.to_text());
        } else {
            assert_eq!(g.str("fix"), Some("move_group_to_file"), "{}", g.to_text());
            assert!(g.str("reason").unwrap_or("").contains(&rows.to_string()), "the reason gives the number: {}", g.to_text());
        }
    }
    let f = file_of(&health(&dev), "ORDERS");
    assert_eq!(n(&f, &["records"]), 4);
    assert!(f.get("sampled").is_none(), "a file read whole has no sampled: {}", f.to_text());
    let g = group_of(&f, "LINES");
    assert_eq!((n(&g, &["rows", "median"]), n(&g, &["rows", "p95"]), n(&g, &["rows", "max"])), (6, 11, 11));
    assert_eq!(g.get("rows").and_then(|r| r.str("max_id")), Some("o11"));
    assert!(n(&g, &["bytes", "max"]) >= n(&g, &["bytes", "median"]) && n(&g, &["bytes", "median"]) > 0, "{}", g.to_text());
    assert_eq!(n(&g, &["growth", "window_days"]), 30);
    // bytes: a big value takes the group past the byte levels
    set(&env, "group_notice_rows", "1000");
    set(&env, "group_warning_rows", "2000");
    set(&env, "group_notice_bytes", "1024");
    set(&env, "group_warning_bytes", "4096");
    let big = format!(r#"{{"fields":{{"NAME":"n","LINES":[{{"ITEM":"{}","QTY":"1"}}]}}}}"#, "x".repeat(2000));
    assert_eq!(put(&dev, "big", &big).status, 201);
    let g = group_of(&file_of(&health(&dev), "ORDERS"), "LINES");
    assert_eq!(g.str("level"), Some("notice"), "{}", g.to_text());
    assert_eq!(g.get("rows").and_then(|r| r.str("max_id")).is_some(), true);
    // the serious share of the record limit
    set(&env, "group_serious_share", "1");
    set(&env, "http_max_body", "4096");
    let g = group_of(&file_of(&health(&dev), "ORDERS"), "LINES");
    assert_eq!(g.str("level"), Some("serious"), "{}", g.to_text());
}

#[test]
fn a_group_that_only_grows_and_the_writes_refused_as_stale() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    orders(&dev);
    let rewrite = |id: &str, rows: usize| {
        let etag = dev.get(&format!("{}/files/ORDERS/records/{}", DB, id)).json().str("etag").unwrap().to_string();
        let r: Vec<String> = (0..rows).map(|i| format!(r#"{{"ITEM":"i{}","QTY":"{}"}}"#, i, i + 1)).collect();
        let res = dev.patch(&format!("{}/files/ORDERS/records/{}", DB, id), &[("If-Match", &etag)], &format!(r#"{{"fields":{{"LINES":[{}]}}}}"#, r.join(",")));
        assert_eq!(res.status, 200, "{}", res.text());
    };
    // a fresh database: ten records created and never rewritten say nothing about growth
    for i in 0..10 {
        assert_eq!(put(&dev, &format!("r{}", i), &lines(2)).status, 201);
    }
    let g = group_of(&file_of(&health(&dev), "ORDERS"), "LINES");
    assert_eq!(g.get("growth").and_then(|x| x.boolean("always_growing")), Some(false), "{}", g.to_text());
    assert_eq!((n(&g, &["growth", "judged"]), n(&g, &["growth", "rows_added"])), (0, 20), "creation counts as rows added, not as growth: {}", g.to_text());
    assert_eq!(g.str("level"), Some("ok"), "{}", g.to_text());
    // a true log: each record gains rows on a later write; fewer than ten judged records are not enough
    for i in 0..9 {
        rewrite(&format!("r{}", i), 3);
    }
    let g = group_of(&file_of(&health(&dev), "ORDERS"), "LINES");
    assert_eq!((n(&g, &["growth", "judged"]), g.get("growth").and_then(|x| x.boolean("always_growing"))), (9, Some(false)), "{}", g.to_text());
    rewrite("r9", 3);
    let g = group_of(&file_of(&health(&dev), "ORDERS"), "LINES");
    assert_eq!((n(&g, &["growth", "judged"]), g.get("growth").and_then(|x| x.boolean("always_growing"))), (10, Some(true)), "{}", g.to_text());
    assert_eq!(n(&g, &["growth", "rows_added"]), 30);
    assert_eq!(g.str("level"), Some("warning"), "only ever growing is a warning: {}", g.to_text());
    // one of the ten loses a row on a later write: 9 of 10 is exactly 90 percent, which is not enough
    rewrite("r0", 1);
    let g = group_of(&file_of(&health(&dev), "ORDERS"), "LINES");
    assert_eq!(n(&g, &["growth", "rows_removed"]), 2, "{}", g.to_text());
    assert_eq!(g.get("growth").and_then(|x| x.boolean("always_growing")), Some(false), "{}", g.to_text());
    assert_eq!(g.str("level"), Some("ok"), "{}", g.to_text());
    // a stale write is counted
    assert_eq!(n(&g, &["stale_writes"]), 0);
    let stale = dev.patch(&format!("{}/files/ORDERS/records/r1", DB), &[("If-Match", "\"not-the-tag\"")], r#"{"fields":{"NAME":"x"}}"#);
    assert_eq!(stale.status, 412, "{}", stale.text());
    let g = group_of(&file_of(&health(&dev), "ORDERS"), "LINES");
    assert_eq!(n(&g, &["stale_writes"]), 1, "{}", g.to_text());
}

#[test]
fn a_large_file_is_sampled_and_says_so_and_invalid_values_are_counted() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    orders(&dev);
    // the API refuses a value that does not fit, so the values are stored as text and the field is retyped by an administrator
    change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"CODE","pos":5,"type":"text"}"#);
    set(&env, "health_sample", "100");
    for i in 0..150 {
        let code = if i % 10 == 0 { "oops" } else { "7" };
        let b = format!(r#"{{"fields":{{"NAME":"n","CODE":"{}","LINES":[{{"ITEM":"a","QTY":"1"}}]}}}}"#, code);
        let r = put(&dev, &format!("s{:03}", i), &b);
        assert_eq!(r.status, 201, "{}", r.text());
    }
    let admin = env.elevated("admin1");
    let r = admin.post(&format!("{}/catalog/changes", DB), r#"{"op":"retype_field","file":"ORDERS","name":"CODE","type":"integer","apply":true}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    let f = file_of(&health(&dev), "ORDERS");
    assert_eq!((n(&f, &["records"]), n(&f, &["sampled"]), n(&f, &["of"])), (150, 100, 150), "{}", f.to_text());
    assert_eq!(n(&group_of(&f, "LINES"), &["sampled"]), 100);
    let invalid = match f.get("fields") {
        Some(Json::Arr(a)) => a.iter().find(|x| x.str("name") == Some("CODE")).and_then(|x| x.num("invalid")).unwrap(),
        _ => panic!("{}", f.to_text()),
    };
    assert!(invalid > 0 && invalid <= 15, "the invalid count is of the records read: {}", f.to_text());
    // the same file, only that file
    let one = dev.get(&format!("{}/catalog/health?file=ORDERS", DB));
    assert_eq!(one.status, 200);
    let files = match one.json().get("files") {
        Some(Json::Arr(a)) => a.len(),
        _ => 0,
    };
    assert_eq!(files, 1);
    assert_eq!(dev.get(&format!("{}/catalog/health?file=NOPE", DB)).status, 404);
}

#[test]
fn rights_a_user_is_refused_a_read_token_may_read_and_a_sensitive_file_names_no_id() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    orders(&dev);
    assert_eq!(put(&dev, "secretid", &lines(3)).status, 201);
    let user = env.token_client("user1", Level::User);
    let r = user.get(&format!("{}/catalog/health", DB));
    assert_eq!(r.status, 403, "{}", r.text());
    let read_only = env.token_client_scoped("dev1", "main", Level::Developer, &["read".to_string()]);
    assert_eq!(read_only.get(&format!("{}/catalog/health", DB)).status, 200);
    // counts only: no value of any record is in the answer
    let text = health(&dev).to_text();
    assert!(!text.contains("item0") && !text.contains("\"n\""), "{}", text);
    // a file marked sensitive shows its counts and never an id
    let admin = env.elevated("admin1");
    let r = admin.send("PATCH", &format!("{}/files/ORDERS", DB), &[], Some(r#"{"sensitive":true}"#));
    assert_eq!(r.status, 200, "{}", r.text());
    let g = group_of(&file_of(&health(&dev), "ORDERS"), "LINES");
    assert_eq!(n(&g, &["rows", "max"]), 3);
    assert!(matches!(g.get("rows").and_then(|r| r.get("max_id")), None | Some(Json::Null)), "{}", g.to_text());
}

