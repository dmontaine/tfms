// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Interface step V3, round 2 (the verifier's defects D1 to D22; interface-step.md 13a).

mod common;

use auth::jx::Get;
use auth::Level;
use common::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use text::json::Json;

const DB: &str = "/api/v1/dbs/main";

fn doc(env: &Env) -> Json {
    env.client().get("/api/v1/openapi.json").json()
}

fn op_of<'a>(doc: &'a Json, path: &str, method: &str) -> &'a Json {
    doc.get("paths").unwrap().get(path).unwrap_or_else(|| panic!("no path {}", path)).get(method).unwrap_or_else(|| panic!("no {} {}", method, path))
}

fn wait_state(c: &Client, loc: &str, states: &[&str]) -> Json {
    let t0 = Instant::now();
    loop {
        let j = c.get(loc).json();
        if states.contains(&j.str("state").unwrap_or("")) {
            return j;
        }
        assert!(t0.elapsed() < Duration::from_secs(20), "stayed {:?}", j.str("state"));
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn items(dev: &Client, n: usize) {
    assert_eq!(dev.post(&format!("{}/files", DB), r#"{"name":"ITEMS"}"#).status, 201);
    for (i, (f, t)) in [("STATUS", "text"), ("QTY", "integer")].iter().enumerate() {
        let r = dev.post(&format!("{}/catalog/changes", DB), &format!(r#"{{"op":"define_field","file":"ITEMS","name":"{}","pos":{},"type":"{}"}}"#, f, i + 1, t));
        assert_eq!(r.status, 200, "{}", r.text());
    }
    for i in 0..n {
        let r = dev.put(&format!("{}/files/ITEMS/records/I{}", DB, i), &[("If-None-Match", "*")], &recn(&[("STATUS", "open"), ("QTY", "1")]));
        assert_eq!(r.status, 201, "{}", r.text());
    }
}

fn plan_token(dev: &Client) -> String {
    let r = dev.post(&format!("{}/bulk/plan", DB), r#"{"file":"ITEMS","where":"STATUS = 'open'","set":[{"field":"STATUS","value":"closed"}]}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    r.json().str("plan").unwrap().to_string()
}

fn async_post(c: &Client, path: &str, body: &str) -> Resp {
    c.send("POST", path, &[("Prefer", "respond-async"), ("Content-Type", "application/json")], Some(body))
}

// ---- D1 ----

#[test]
fn d1_the_feed_counts_record_changes_not_journal_entries() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    make_described(&d, "f", &[("A", "text")]);
    env.sys().set_db_setting("main", "changes_keep", "10", "test", "local").unwrap();
    for i in 0..6 {
        assert_eq!(d.put(&format!("{}/files/f/records/r{}", DB, i), &[("If-None-Match", "*")], &recn(&[("A", "v")])).status, 201);
    }
    let r = d.get(&format!("{}/changes?since=0", DB));
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().arr("items").unwrap().len(), 6, "since=0 lists from the first change when nothing was dropped");
    assert_eq!(d.get(&format!("{}/changes", DB)).json().arr("items").unwrap().len(), 6);
    let s = Sse::open(&d, &format!("{}/changes?since=0", DB), None);
    assert_eq!(s.status, 200);
    // more record changes than are kept: the oldest are dropped and a gap is told
    for i in 6..16 {
        d.put(&format!("{}/files/f/records/r{}", DB, i), &[("If-None-Match", "*")], &recn(&[("A", "v")]));
    }
    assert_eq!(d.get(&format!("{}/changes?since=0", DB)).code(), "changes.gap");
    assert_eq!(d.get(&format!("{}/changes", DB)).json().arr("items").unwrap().len(), 10, "with no since it starts at the oldest change kept");
}

/// Round 3, R1: records made with POST (each also writes the id counter, so the journal's numbers run well ahead of the record
/// changes) and a keep smaller than those numbers: nothing was dropped, so every `since` lists all six.
#[test]
fn r1_a_small_keep_is_no_gap_when_no_record_change_was_dropped() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    make_described(&d, "f", &[("A", "text")]);
    env.sys().set_db_setting("main", "changes_keep", "10", "test", "local").unwrap();
    for _ in 0..6 {
        assert_eq!(d.post(&format!("{}/files/f/records", DB), &recn(&[("A", "v")])).status, 201);
    }
    let items = d.get(&format!("{}/changes", DB)).json();
    let seq = items.arr("items").unwrap().last().unwrap().num("seq").unwrap();
    assert!(seq > 10, "the journal's numbers ({}) are past the keep", seq);
    for since in [0, 1, 5] {
        let r = d.get(&format!("{}/changes?since={}", DB, since));
        assert_eq!(r.status, 200, "since={}: {}", since, r.text());
        assert_eq!(r.json().arr("items").unwrap().len(), 6, "since={}", since);
    }
}

/// Round 3, R2: every `since` of the document is an integer, minimum 0 (the event stream's too); `cursor` stays a string.
#[test]
fn r2_since_is_an_integer_everywhere_in_the_document() {
    let env = Env::new();
    let d = doc(&env);
    for p in ["/dbs/{db}/changes", "/dbs/{db}/events"] {
        let since = op_of(&d, p, "get").arr("parameters").unwrap().iter().find(|x| x.str("name") == Some("since")).unwrap().clone();
        assert_eq!(since.get("schema").unwrap().str("type"), Some("integer"), "{}", p);
        assert_eq!(since.get("schema").unwrap().num("minimum"), Some(0));
    }
    assert_eq!(d.get("components").unwrap().get("parameters").unwrap().get("Cursor").unwrap().get("schema").unwrap().str("type"), Some("string"));
}

// ---- D2, D3, D7, D8 ----

#[test]
fn d2_d3_d7_kind_names_the_list_and_the_progress_of_a_bulk_run() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    items(&dev, 3);
    let token = plan_token(&dev);
    let r = async_post(&dev, &format!("{}/bulk/{}/run", DB, token), "{}");
    assert_eq!(r.status, 202, "{}", r.text());
    assert_eq!(r.json().str("kind"), Some("bulk_run"));
    let loc = r.header("Location").unwrap().to_string();
    let done = wait_state(&dev, &loc, &["succeeded", "failed"]);
    assert_eq!(done.str("state"), Some("succeeded"), "{}", done.to_text());
    let p = done.get("progress").unwrap();
    assert_eq!((p.num("done"), p.num("total")), (Some(3), Some(3)), "a bulk run of three records ends at 3 of 3");
    // a deployment is `deploy`
    let r = async_post(&dev, &format!("{}/deployments", DB), r#"{"programs":{},"files":{}}"#);
    assert_eq!(r.status, 202, "{}", r.text());
    assert_eq!(r.json().str("kind"), Some("deploy"));
    // the list: the caller's, newest first, paged
    let all = dev.get(&format!("{}/operations", DB));
    assert_eq!(all.status, 200, "{}", all.text());
    let kinds: Vec<String> = all.json().arr("items").unwrap().iter().map(|o| o.str("kind").unwrap().to_string()).collect();
    assert_eq!(kinds, vec!["deploy", "bulk_run"]);
    let page = dev.get(&format!("{}/operations?page_size=1", DB));
    assert_eq!(page.json().arr("items").unwrap().len(), 1);
    assert!(page.json().str("next").is_some() && page.header("link").is_some());
    let u = env.token_client("user1", Level::User);
    assert_eq!(u.get(&format!("{}/operations", DB)).status, 403);
    assert_eq!(env.client().get(&format!("{}/operations", DB)).status, 401);
}

#[test]
fn d8_finished_operations_survive_a_restart_and_a_running_one_is_interrupted() {
    let mut env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    let token = dev.bearer.clone().unwrap();
    let r = async_post(&dev, &format!("{}/deployments", DB), r#"{"programs":{},"files":{}}"#);
    let first = r.json().str("id").unwrap().to_string();
    wait_state(&dev, r.header("Location").unwrap(), &["succeeded"]);
    // an operation the server was running when it stopped (written as the server keeps it, state running)
    let second = "00aa00aa00aa00aa00aa00aa".to_string();
    let record = format!(
        "{{\"kind\":\"operation/1\",\"id\":\"{}\",\"op_kind\":\"deploy\",\"route\":\"createDeployment\",\"owner\":\"dev1\",\"db\":\"main\",\"target\":\"\",\"state\":\"running\",\"done\":0,\"total\":null,\"created\":{},\"started\":{},\"finished\":null,\"result\":null,\"problem\":null}}",
        second,
        auth_now(),
        auth_now()
    );
    let mut b = store::Batch::new();
    b.put(store::ks::OPERATIONS, format!("ops/{}", second).as_bytes(), record.as_bytes());
    env.sys().database().commit(b, &[]).unwrap();
    env.restart();
    let mut again = env.client();
    again.bearer = Some(token);
    let a = again.get(&format!("{}/operations/{}", DB, first));
    assert_eq!(a.status, 200, "{}", a.text());
    assert_eq!(a.json().str("state"), Some("succeeded"));
    let b = again.get(&format!("{}/operations/{}", DB, second)).json();
    assert_eq!(b.str("state"), Some("failed"), "{}", b.to_text());
    assert_eq!(b.get("problem").unwrap().str("code"), Some("operation.interrupted"));
    assert_eq!(b.get("problem").unwrap().num("status"), Some(500));
}

// ---- D4, D5, D6 ----

#[test]
fn d4_a_request_wrong_in_itself_is_refused_at_once() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    items(&dev, 2);
    let token = plan_token(&dev);
    assert_eq!(dev.post(&format!("{}/bulk/{}/run", DB, token), "{}").status, 200);
    let r = async_post(&dev, &format!("{}/bulk/{}/run", DB, token), "{}");
    assert_eq!((r.status, r.code()), (409, "bulk.plan_used".to_string()), "{}", r.text());
    let r = async_post(&dev, &format!("{}/deployments", DB), r#"{"programs":"not an object"}"#);
    assert_eq!(r.status / 100, 4, "{}", r.text());
    assert!(dev.get(&format!("{}/operations", DB)).json().arr("items").unwrap().is_empty(), "a refused request left no operation behind");
}

#[test]
fn d5_scope_is_checked_before_the_state_of_the_operation() {
    let env = Env::new();
    let dep = env.token_client_scoped("dev1", "main", Level::Developer, &["read".to_string(), "deploy".to_string()]);
    let r = async_post(&dep, &format!("{}/deployments", DB), r#"{"programs":{},"files":{}}"#);
    assert_eq!(r.status, 202, "{}", r.text());
    let loc = r.header("Location").unwrap().to_string();
    wait_state(&dep, &loc, &["succeeded"]);
    // the same person's read-only token
    let ro = env.token_client_scoped("dev1", "main", Level::Developer, &["read".to_string()]);
    let c = ro.post(&format!("{}/cancel", loc), "{}");
    assert_denied(&c, "scope", "a read token cancelling a finished deployment");
    assert_eq!(dep.post(&format!("{}/cancel", loc), "{}").code(), "operation.finished");
}

#[test]
fn d6_cancel_stops_the_work_at_its_next_safe_point_and_the_result_says_how_far_it_got() {
    let release = Arc::new(AtomicBool::new(false));
    let hold = release.clone();
    let env = Env::with(Opts {
        cfg: Box::new(move |c| {
            let h = hold.clone();
            c.api.test_hook = Some(Arc::new(move |what: &str| {
                if what == "bulk.before_write" {
                    let t0 = Instant::now();
                    while !h.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(20) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
            }));
        }),
        ..Opts::default()
    });
    let dev = env.token_client("dev1", Level::Developer);
    items(&dev, 4);
    let token = plan_token(&dev);
    let r = async_post(&dev, &format!("{}/bulk/{}/run", DB, token), "{}");
    assert_eq!(r.status, 202, "{}", r.text());
    let loc = r.header("Location").unwrap().to_string();
    wait_state(&dev, &loc, &["running"]);
    assert_eq!(dev.post(&format!("{}/cancel", loc), "{}").json().str("state"), Some("cancelled"));
    release.store(true, Ordering::SeqCst);
    let t0 = Instant::now();
    let after = loop {
        let j = dev.get(&loc).json();
        if j.get("result").is_some() || t0.elapsed() > Duration::from_secs(10) {
            break j;
        }
        std::thread::sleep(Duration::from_millis(30));
    };
    assert_eq!(after.str("state"), Some("cancelled"));
    let res = after.get("result").expect("the result says how far it got");
    assert_eq!((res.num("changed"), res.get("cancelled")), (Some(0), Some(&Json::Bool(true))), "{}", after.to_text());
    for i in 0..4 {
        assert!(dev.get(&format!("{}/files/ITEMS/records/I{}", DB, i)).text().contains("open"), "nothing was written after the cancel");
    }
}

// ---- D9, D10 ----

#[test]
fn d9_d10_the_root_links_only_what_exists_and_a_session_has_no_token_scopes() {
    let env = Env::new();
    let c = env.client();
    let root = c.get("/api/v1/").json();
    let Some(Json::Obj(links)) = root.get("links") else { panic!("no links") };
    assert!(links.iter().all(|(_, v)| v != &Json::Str("/api/v1/dbs/{db}".into())));
    assert!(links.iter().any(|(k, _)| k == "files"));
    let mut s = env.client();
    s.sign_in_fully("dev1");
    let w = s.get("/api/v1/whoami?db=main").json();
    assert_eq!(w.get("scopes"), Some(&auth::jx::arr_s(Vec::<&str>::new())));
    assert!(w.arr("rights").unwrap().len() >= 4, "rights carries what the session may do");
}

// ---- D11 to D22 ----

#[test]
fn d11_to_d21_the_published_description() {
    let env = Env::new();
    let d = doc(&env);
    // D11: tags
    let tags: Vec<String> = d.arr("tags").unwrap().iter().map(|t| t.str("name").unwrap().to_string()).collect();
    assert!((5..=40).contains(&tags.len()), "{} tags", tags.len());
    assert!(d.arr("tags").unwrap().iter().all(|t| t.str("description").is_some_and(|x| !x.is_empty())));
    let Some(Json::Obj(paths)) = d.get("paths") else { panic!() };
    for (p, ops) in paths {
        let Json::Obj(ops) = ops else { continue };
        for (m, op) in ops {
            if m == "servers" {
                continue;
            }
            let t = op.arr("tags").unwrap_or_else(|| panic!("{} {} has no tags", m, p));
            assert_eq!(t.len(), 1);
            assert!(tags.contains(&t[0].to_text().trim_matches('"').to_string()), "{} {}: undeclared tag {}", m, p, t[0].to_text());
        }
    }
    // D12: codes on the agent door too
    assert!(op_of(&d, "/llms.txt", "get").arr("x-tfmd-codes").is_some());
    assert!(op_of(&d, "/mcp", "post").arr("x-tfmd-codes").is_some());
    // D13: since is an integer
    let since = op_of(&d, &"/dbs/{db}/changes", "get").arr("parameters").unwrap().iter().find(|p| p.str("name") == Some("since")).unwrap().clone();
    assert_eq!(since.get("schema").unwrap().str("type"), Some("integer"));
    assert_eq!(since.get("schema").unwrap().num("minimum"), Some(0));
    // D14: the unions
    let schemas = d.get("components").unwrap().get("schemas").unwrap();
    for (name, prop) in [("Problem", "code"), ("BatchItem", "op"), ("CatalogChange", "op"), ("Session", "state")] {
        assert_eq!(schemas.get(name).unwrap().get("discriminator").unwrap().str("propertyName"), Some(prop), "{}", name);
    }
    // D15: RateLimit on every 2xx of a signed-in route
    for (p, m) in [("/whoami", "get"), ("/system/session", "get"), ("/system/session", "delete")] {
        let op = op_of(&d, p, m);
        let Some(Json::Obj(rs)) = op.get("responses") else { panic!() };
        for (st, r) in rs {
            if st.starts_with('2') {
                assert!(r.get("headers").unwrap().get("RateLimit").is_some() && r.get("headers").unwrap().get("RateLimit-Policy").is_some(), "{} {} {}", m, p, st);
            }
        }
    }
    // D16: an example on the answers of the doorway
    for p in ["/health", "/health/ready", "/", "/version"] {
        let ex = op_of(&d, p, "get").get("responses").unwrap().get("200").unwrap().get("content").unwrap().get("application/json").unwrap().get("example");
        assert!(ex.is_some(), "{} has no example", p);
    }
    // D17: the jobs' routes are scope run
    for (p, m) in [("/dbs/{db}/jobs", "get"), ("/dbs/{db}/jobs/{id}", "get"), ("/dbs/{db}/jobs/{id}/runs", "get")] {
        assert_eq!(op_of(&d, p, m).str("x-tfmd-scope"), Some("run"), "{} {}", m, p);
    }
    // D18
    assert_eq!(schemas.get("RecordsGet").unwrap().get("properties").unwrap().get("ids").unwrap().num("maxItems"), Some(1000));
    // D19: only the cookie
    assert_eq!(op_of(&d, "/system/tokens", "post").get("security").unwrap().to_text(), "[{\"cookieAuth\":[]}]");
    // D20: the feed's 410 and event stream, the list's csv and ndjson
    let changes = op_of(&d, "/dbs/{db}/changes", "get");
    assert!(changes.get("responses").unwrap().get("410").is_some());
    assert!(changes.get("responses").unwrap().get("200").unwrap().get("content").unwrap().get("text/event-stream").is_some());
    let list = op_of(&d, "/dbs/{db}/files/{file}/records", "get").get("responses").unwrap().get("200").unwrap().get("content").unwrap().clone();
    assert!(list.get("text/csv").is_some() && list.get("application/x-ndjson").is_some());
    // D21
    assert!(op_of(&d, "/health/ready", "get").get("responses").unwrap().get("503").is_some());
}

#[test]
fn d19_a_token_never_makes_a_token() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    let r = d.post("/api/v1/system/tokens", r#"{"db":"main","role":"user","name":"x","days":1}"#);
    assert_denied(&r, "role", "a token making a token");
}

#[test]
fn d22_a_406_has_its_own_code_naming_the_media_types() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    make_described(&d, "f", &[("A", "text")]);
    let r = d.send("GET", &format!("{}/files/f/records", DB), &[("Accept", "application/xml")], None);
    assert_eq!((r.status, r.code()), (406, "request.not_acceptable".to_string()), "{}", r.text());
    assert!(r.text().contains("text/csv"));
    let probs = env.client().get("/api/v1/problems").json();
    let codes: Vec<&str> = probs.arr("items").unwrap().iter().map(|p| p.str("code").unwrap()).collect();
    assert!(codes.contains(&"request.not_acceptable") && codes.contains(&"operation.interrupted"));
}
