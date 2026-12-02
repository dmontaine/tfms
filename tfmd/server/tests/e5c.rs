// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! E5c over HTTP: deploy, API subroutines (types, OUT parameters, problem documents, the run
//! right, limits), definer rights before and after trust and after a change, a computed field
//! calling a deployed function, and jobs (scheduled, run, output, audit).

mod common;

use auth::jx::Get;
use auth::{Grant, Level, Right, Rights};
use common::*;
use std::time::{Duration, Instant};
use text::json::{self, Json};

const DB: &str = "/api/v1/dbs/main";

fn esc(s: &str) -> String {
    let mut o = String::new();
    json::write_string(&mut o, s);
    o
}

fn bundle(programs: &[(&str, &str)]) -> String {
    let items: Vec<String> = programs.iter().map(|(n, s)| format!("{}:{}", esc(n), esc(s))).collect();
    format!("{{\"programs\":{{{}}}}}", items.join(","))
}

fn deploy(c: &Client, programs: &[(&str, &str)]) -> Resp {
    c.post(&format!("{}/deployments", DB), &bundle(programs))
}

/// Deploys (a candidate) and makes it live as developer dev1 (the environment has developers_promote on).
fn deploy_ok(c: &Client, programs: &[(&str, &str)]) -> Json {
    let r = deploy(c, programs);
    assert_eq!(r.status, 201, "{}", r.text());
    assert!(r.header("location").is_some_and(|l| l.contains("/api/v1/dbs/main/deployments/")), "a deployment names where it is: {:?}", r.headers);
    let j = r.json();
    assert_eq!(j.str("state"), Some("candidate"), "a deploy makes a candidate: {}", r.text());
    let v = j.num("version").unwrap();
    let p = c.promote_as_dev1("main", v);
    assert_eq!(p.status, 200, "{}", p.text());
    j
}

fn call(c: &Client, name: &str, body: &str) -> Resp {
    c.post(&format!("{}/call/{}", DB, name), body)
}

const PRICE: &str = "subroutine price_order(order_id as text, qty as integer, price as number, total as number out, note as text out) api\n   total = qty * price\n   note = 'order ':order_id\n   print 'priced ':order_id\n   return\nend\n";
const DIV: &str = "subroutine bad_div(a as integer, r as number out) api\n   r = 10 / a\n   return\nend\n";
const SPIN: &str = "subroutine spin(n as integer) api\n   loop\n      n = n + 1\n   repeat\n   return\nend\n";
const NOISY: &str = "subroutine noisy(n as integer) api\n   for i = 1 to n\n      print 'xxxxxxxxxxxxxxxxxxxx'\n   next i\n   return\nend\n";
const TYPES: &str = "subroutine types(d as date, k as integer, flag as boolean, items as json, doc as json, later as date out, msg as text out, back as json out, echo as json out) api\n   later = add_days(d, k)\n   if flag then msg = 'yes' else msg = 'no'\n   back = items\n   echo = doc\n   return\nend\n";

fn api_env() -> (Env, Client) {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    deploy_ok(&dev, &[("price_order", PRICE), ("bad_div", DIV), ("spin", SPIN), ("noisy", NOISY), ("types", TYPES)]);
    (env, dev)
}

#[test]
fn an_api_subroutine_is_called_with_json_and_returns_its_out_parameters() {
    let (env, dev) = api_env();
    // (calling code is the developer role's now; a user reaches it through a published app)
    let user = env.token_client("dev2", Level::Developer);
    let r = call(&user, "price_order", r#"{"args":{"ORDER_ID":"A1","QTY":3,"PRICE":2.5}}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    let out = j.get("out").unwrap();
    assert_eq!(out.get("TOTAL"), Some(&Json::Num("7.5".into())), "{}", r.text());
    assert_eq!(out.str("NOTE"), Some("order A1"));
    assert_eq!(j.str("output"), Some("priced A1\n"));
    // names are not case sensitive, a number may be sent as a string
    let r = call(&user, "PRICE_ORDER", r#"{"args":{"order_id":"B","qty":"2","price":"0.10"}}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().get("out").unwrap().get("TOTAL"), Some(&Json::Num("0.2".into())));
    // the deployment lists it, with its signature
    let programs = dev.get(&format!("{}/programs", DB)).json();
    let p = match programs.get("items") {
        Some(Json::Arr(a)) => a.iter().find(|x| x.str("name") == Some("price_order")).cloned().unwrap(),
        _ => panic!("no programs"),
    };
    assert_eq!((p.str("kind"), p.boolean("api")), (Some("subroutine"), Some(true)));
    assert!(p.to_text().contains("\"name\":\"TOTAL\",\"type\":\"number\",\"direction\":\"out\""), "{}", p.to_text());

    // arguments are checked against the declared types: nothing runs on a bad request
    for (body, status, code) in [
        (r#"{"args":{"ORDER_ID":"A1","QTY":3}}"#, 422, "call.missing_argument"),
        (r#"{"args":{"ORDER_ID":"A1","QTY":"three","PRICE":1}}"#, 422, "call.invalid_argument"),
        (r#"{"args":{"ORDER_ID":"A1","QTY":1.5,"PRICE":1}}"#, 422, "call.invalid_argument"),
        (r#"{"args":{"ORDER_ID":7,"QTY":1,"PRICE":1}}"#, 422, "call.invalid_argument"),
        (r#"{"args":{"ORDER_ID":"A1","QTY":1,"PRICE":1,"NOSUCH":1}}"#, 422, "call.unknown_argument"),
        (r#"{"args":{"ORDER_ID":"A1","QTY":1,"PRICE":1,"TOTAL":1}}"#, 422, "call.invalid_argument"),
        (r#"{"args":[1]}"#, 400, "request.invalid"),
    ] {
        let r = call(&user, "price_order", body);
        assert_eq!((r.status, r.code().as_str()), (status, code), "{} -> {}", body, r.text());
    }
    // a subroutine that is not API, or not there, is not found
    assert_eq!(call(&user, "nosuch", "{}").status, 404);
    // dates, booleans, lists and JSON keep their meaning both ways
    let r = call(
        &user,
        "types",
        r#"{"args":{"D":"2026-11-23","K":10,"FLAG":true,"ITEMS":[[["a"],["b1","b2"]],[["c"]]],"DOC":{"x":[1,2],"y":null}}}"#,
    );
    assert_eq!(r.status, 200, "{}", r.text());
    let out = r.json().get("out").cloned().unwrap();
    assert_eq!(out.str("LATER"), Some("2026-12-03"), "{}", r.text());
    assert_eq!(out.str("MSG"), Some("yes"));
    assert_eq!(out.get("BACK").map(|b| b.to_text()), Some(r#"[[["a"],["b1","b2"]],[["c"]]]"#.to_string()));
    assert_eq!(out.get("ECHO").map(|b| b.to_text()), Some(r#"{"x":[1,2],"y":null}"#.to_string()));
    // a day number in place of an ISO date is refused: the type is the date, not a count of days
    let r = call(&user, "types", r#"{"args":{"D":20000,"K":1,"FLAG":false,"ITEMS":[],"DOC":1}}"#);
    assert_eq!((r.status, r.code().as_str()), (422, "call.invalid_argument"), "{}", r.text());
}

#[test]
fn a_run_time_error_is_a_problem_document_with_its_code_line_and_stack() {
    let (env, _dev) = api_env();
    let user = env.token_client("dev2", Level::Developer);
    let r = call(&user, "bad_div", r#"{"args":{"A":0}}"#);
    assert_eq!(r.status, 422, "{}", r.text());
    assert_eq!(r.header("content-type"), Some("application/problem+json"));
    let j = r.json();
    assert_eq!(j.str("code"), Some("sys.program.div_zero"));
    assert_eq!(j.str("program"), Some("bad_div"));
    assert_eq!(j.num("line"), Some(2));
    assert!(matches!(j.get("stack"), Some(Json::Arr(s)) if !s.is_empty()), "{}", r.text());
    assert!(!r.text().contains("/tmp") && !r.text().contains(".bas"), "no operating-system path or file name: {}", r.text());
    // and the same program works with another argument: errors do not stick
    assert_eq!(call(&user, "bad_div", r#"{"args":{"A":4}}"#).json().get("out").unwrap().get("R"), Some(&Json::Num("2.5".into())));
}

#[test]
fn the_run_grant_decides_who_may_call_and_limits_apply_to_every_call() {
    let (env, _dev) = api_env();
    // a developer whose grant leaves out `run` for this subroutine has no run right
    let mut g = Grant::new(Level::Developer);
    g.files.insert("price_order".into(), Rights::of(&[Right::Read]));
    env.sys().set_grant("dev2", "main", Some(g), "test").unwrap();
    let user = env.token_client("dev2", Level::Developer);
    let r = call(&user, "price_order", r#"{"args":{"ORDER_ID":"A1","QTY":3,"PRICE":2.5}}"#);
    assert_eq!((r.status, r.code().as_str()), (403, "permission.denied"), "{}", r.text());
    assert_eq!(call(&user, "bad_div", r#"{"args":{"A":2}}"#).status, 200, "the narrowing is for that one subroutine");
    // time: a request may lower the server's limit; the loop is stopped, loudly
    let t0 = Instant::now();
    let r = call(&user, "spin", r#"{"args":{"N":0},"limits":{"time_seconds":0.2}}"#);
    assert_eq!((r.status, r.code().as_str()), (422, "sys.limit.time"), "{}", r.text());
    // the old member is refused, naming the new one
    let r = call(&user, "spin", r#"{"args":{"N":0},"limits":{"time_ms":200}}"#);
    assert_eq!((r.status, r.code().as_str()), (400, "request.invalid"), "{}", r.text());
    assert!(r.text().contains("time_seconds"), "{}", r.text());
    assert!(t0.elapsed() < Duration::from_secs(10), "{:?}", t0.elapsed());
    // output
    let r = call(&user, "noisy", r#"{"args":{"N":100000},"limits":{"output_bytes":100}}"#);
    assert_eq!((r.status, r.code().as_str()), (422, "sys.limit.output"), "{}", r.text());
    // a request cannot RAISE a limit past the server's, and an unknown limit is refused
    assert_eq!(call(&user, "noisy", r#"{"args":{"N":3},"limits":{"output_bytes":999999999999}}"#).status, 200);
    assert_eq!(call(&user, "noisy", r#"{"args":{"N":3},"limits":{"banana":1}}"#).status, 400);
    // the OpenAPI document of the database lists the subroutines with their typed signatures
    let doc = user.get(&format!("{}/openapi.json", DB));
    assert_eq!(doc.status, 200, "{}", doc.text());
    let d = doc.json();
    assert_eq!(d.str("openapi"), Some("3.1.0"));
    let paths = d.get("paths").unwrap();
    let op = paths.get("/dbs/main/call/PRICE_ORDER").expect("the deployed API subroutine is in the document").get("post").unwrap();
    let text = op.to_text();
    assert!(text.contains("\"TOTAL\"") && text.contains("\"QTY\":{\"type\":\"integer\"}") && text.contains("\"required\":[\"ORDER_ID\",\"QTY\",\"PRICE\"]"), "{}", text);
    assert!(paths.get("/dbs/main/call/BAD_DIV").is_some() && paths.get("/dbs/main/call/TYPES").is_some());
    assert!(paths.get("/dbs/{db}/files").is_some(), "the generic API is still there");
}

#[test]
fn a_deploy_with_a_compile_error_is_refused_with_every_diagnostic_and_changes_nothing() {
    let (env, dev) = api_env();
    let v0 = dev.get(&format!("{}/programs", DB)).json().num("version").unwrap();
    let r = deploy(&dev, &[("price_order", PRICE), ("broken", "print never.assigned\n"), ("broken2", "subroutine broken2(a as blob) api\n   return\nend\n")]);
    assert_eq!((r.status, r.code().as_str()), (422, "deploy.compile_errors"), "{}", r.text());
    let diags = match r.json().get("diagnostics") {
        Some(Json::Arr(a)) => a.clone(),
        _ => panic!("no diagnostics: {}", r.text()),
    };
    let files: Vec<&str> = diags.iter().filter_map(|d| d.str("file")).collect();
    assert!(files.contains(&"broken.bas") && files.contains(&"broken2.bas"), "{:?}", files);
    assert!(diags.iter().all(|d| d.str("code").is_some() && d.num("line").is_some()));
    assert_eq!(dev.get(&format!("{}/programs", DB)).json().num("version"), Some(v0));
    // the previous deployment still runs
    assert_eq!(call(&dev, "price_order", r#"{"args":{"ORDER_ID":"A1","QTY":1,"PRICE":1}}"#).status, 200);
    // a user cannot deploy, and cannot call either: code is reached through a published app only
    let user = env.token_client("user1", Level::User);
    assert_denied(&deploy(&user, &[("x", "print 1\n")]), "role", "a user deploys");
    assert_denied(&call(&user, "price_order", r#"{"args":{"ORDER_ID":"A1","QTY":1,"PRICE":1}}"#), "role", "a user calls");
}

// By name (2 Dec 2026, names decision 18): `secrets` is described, so a deploy now refuses `read_or_new(secrets, id)<1>` (B0222).
const SECRETS_PEEK: &str = "subroutine peek(id as text, v as text out) api runs as developer\n   v = read_or_new(secrets, id).TEXT\n   return\nend\n";

/// Trust: a program's definer rights, by the digest of its source (an admin in admin mode).
fn trust(admin: &Client, name: &str, body: &str) -> Resp {
    admin.put(&format!("{}/programs/{}/trust", DB, name), &[], body)
}

fn digest_of(c: &Client, name: &str) -> String {
    let j = c.get(&format!("{}/programs", DB)).json();
    match j.get("items") {
        Some(Json::Arr(a)) => a.iter().find(|x| x.str("name") == Some(name)).and_then(|x| x.str("digest")).unwrap().to_string(),
        _ => panic!("no programs"),
    }
}

#[test]
fn definer_rights_work_only_after_an_administrator_trusts_that_source() {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    make_described(&dev, "secrets", &[("TEXT", "text")]);
    assert_eq!(dev.put(&format!("{}/files/secrets/records/k1", DB), &[("If-None-Match", "*")], &recn(&[("TEXT", "the combination")])).status, 201);
    // dev2 may run things but has no right on `secrets`
    let mut g = Grant::new(Level::Developer);
    g.files.insert("secrets".into(), Rights::NONE);
    env.sys().set_grant("dev2", "main", Some(g), "test").unwrap();
    let user = env.token_client("dev2", Level::Developer);
    let admin = env.elevated("admin1");
    deploy_ok(&dev, &[("peek", SECRETS_PEEK)]);
    // before trust the declaration does nothing: the caller's own grants apply, and refuse (the one 403, the program's code in basic_code)
    let r = call(&user, "peek", r#"{"args":{"ID":"k1"}}"#);
    assert_denied(&r, "grant", "before trust");
    assert_eq!(r.json().str("basic_code"), Some("sys.permission.denied"), "{}", r.text());
    // the trust names the source it covers; the wrong digest is refused, a developer may not trust
    let d1 = digest_of(&dev, "peek");
    let r = trust(&admin, "peek", r#"{"digest":"0000","definer":true}"#);
    assert_eq!((r.status, r.code().as_str()), (422, "trust.invalid"), "{}", r.text());
    // the old members are refused, naming the new ones
    let r = trust(&admin, "peek", &format!("{{\"hash\":\"{}\",\"definer\":true}}", d1));
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(r.text().contains("digest"), "{}", r.text());
    assert_denied(&trust(&dev, "peek", &format!("{{\"digest\":\"{}\",\"definer\":true}}", d1)), "role", "a developer trusts");
    let r = trust(&admin, "peek", &format!("{{\"digest\":\"{}\",\"definer\":true}}", d1));
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!((r.json().str("digest"), r.json().boolean("definer"), r.json().boolean("current")), (Some(d1.as_str()), Some(true), Some(true)), "{}", r.text());
    assert!(http::timefmt::parse_iso8601(r.json().str("trusted_at").unwrap_or("")).is_some(), "{}", r.text());
    // after approval the run-only user reads the record through the subroutine, and only through it
    let r = call(&user, "peek", r#"{"args":{"ID":"k1"}}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().get("out").unwrap().str("V"), Some("the combination"));
    assert_eq!(user.get(&format!("{}/files/secrets/records/k1", DB)).status, 403, "the direct read is still refused");
    // a change to the program is a different source: the trust no longer covers it
    let changed = format!("{}\n* a harmless-looking change\n", SECRETS_PEEK.trim_end_matches("end\n")) + "end\n";
    deploy_ok(&dev, &[("peek", &changed)]);
    let d2 = digest_of(&dev, "peek");
    assert_ne!(d1, d2);
    let r = call(&user, "peek", r#"{"args":{"ID":"k1"}}"#);
    assert_denied(&r, "grant", "after a change");
    let listed = admin.get(&format!("{}/trust", DB)).json();
    assert!(listed.to_text().contains("\"current\":false"), "{}", listed.to_text());
    assert!(listed.arr("items").is_some_and(|a| a.len() == 1), "{}", listed.to_text());
    // trusting the new source works again; withdrawing the trust ends the rights
    assert_eq!(trust(&admin, "peek", &format!("{{\"digest\":\"{}\",\"definer\":true}}", d2)).status, 200);
    assert_eq!(call(&user, "peek", r#"{"args":{"ID":"k1"}}"#).status, 200);
    assert_eq!(admin.delete(&format!("{}/programs/peek/trust", DB), &[]).status, 204);
    assert_eq!(admin.delete(&format!("{}/programs/peek/trust", DB), &[]).code(), "trust.not_found");
    assert_denied(&call(&user, "peek", r#"{"args":{"ID":"k1"}}"#), "grant", "after the trust is withdrawn");
    // every trust and withdrawal, and every call of a definer-rights program, is on the audit trail
    let audit = admin.get(&format!("{}/audit?page_size=1000", DB)).text();
    assert!(audit.contains("trust peek") && audit.contains("withdraw trust peek") && audit.contains("call peek"), "{}", audit);
}

#[test]
fn a_definer_role_is_one_of_the_two_roles_and_nothing_else() {
    // RUNS AS names a per-database role (developer or user); the retired role names are refused at deploy time
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    let admin = env.elevated("admin1");
    assert_eq!(make_file(&dev, "things", "").status, 201);
    for old in ["reader", "owner", "admin"] {
        let src = format!("subroutine put_thing(id as text) api runs as {}\n   return\nend\n", old);
        let r = deploy(&dev, &[("put_thing", &src)]);
        assert_eq!((r.status, r.code().as_str()), (422, "deploy.compile_errors"), "{}: {}", old, r.text());
        assert!(r.text().contains("developer") && r.text().contains("user") && r.text().contains("admin"), "{}: {}", old, r.text());
    }
    let src = "subroutine put_thing(id as text) api runs as user\n   write 'x' to things, id\n   return\nend\n";
    deploy_ok(&dev, &[("put_thing", src)]);
    // a program that does not declare RUNS AS has no definer rights to trust
    deploy_ok(&dev, &[("plain", "subroutine plain() api\n   return\nend\n")]);
    let d = digest_of(&dev, "plain");
    assert_eq!(trust(&admin, "plain", &format!("{{\"digest\":\"{}\",\"definer\":true}}", d)).status, 422);
    // a RUNS AS role that does not exist is a compile-time refusal
    let r = deploy(&dev, &[("bad", "subroutine bad() api runs as emperor\n   return\nend\n")]);
    assert_eq!((r.status, r.code().as_str()), (422, "deploy.compile_errors"), "{}", r.text());
}

#[test]
fn a_computed_field_calls_a_deployed_function() {
    basic_vm::computed::install_default();
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    assert_eq!(make_file(&dev, "LINES", "").status, 201);
    let change = |body: &str| {
        let r = dev.post(&format!("{}/catalog/changes", DB), body);
        assert_eq!(r.status, 200, "{} -> {}", body, r.text());
    };
    change(r#"{"op":"define_field","file":"LINES","name":"PRICE","pos":1,"type":"number(2)"}"#);
    assert_eq!(dev.put(&format!("{}/files/LINES/records/l1", DB), &[("If-None-Match", "*")], &recn(&[("PRICE", "10.00")])).status, 201);
    let q = |s: &str| dev.post(&format!("{}/query", DB), &format!("{{\"sentence\":{}}}", esc(s)));
    // not deployed yet: a formula calls a `safe function` of a deployed module, and there is none: the definition is refused naming `safe`
    let r = dev.post(&format!("{}/catalog/changes", DB), r#"{"op":"define_field","file":"LINES","name":"TAXED","type":"number(2)","computed":{"expr":"TAX(PRICE)"}}"#);
    assert_eq!(r.status, 422, "{}", r.text());
    assert!(r.text().contains("safe"), "{}", r.text());
    // deployed: the function is called from the computed field, by the deployment of THIS database
    deploy_ok(&dev, &[("fns", "safe function tax(p)\n   return p * 1.2\nend function\n")]);
    change(r#"{"op":"define_field","file":"LINES","name":"TAXED","type":"number(2)","computed":{"expr":"TAX(PRICE)"}}"#);
    let r = q("LIST LINES TAXED");
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.text().contains("12.00"), "{}", r.text());
    // a new deployment is what the next query sees
    deploy_ok(&dev, &[("fns", "safe function tax(p)\n   return p * 2\nend function\n")]);
    let r = q("LIST LINES TAXED");
    assert!(r.text().contains("20.00"), "{}", r.text());
    // a `safe` function cannot reach the operating system or the database: the deployment that says it can is refused (B0274)
    let r = deploy(&dev, &[("fns", "safe function tax(p)\n   openseq '/etc/passwd' to f then null else null\n   return p\nend function\n")]);
    assert_eq!((r.status, r.code().as_str()), (422, "deploy.compile_errors"), "{}", r.text());
    assert!(r.text().contains("safe"), "{}", r.text());
    // and a function that is not marked safe is not one a formula may call
    deploy_ok(&dev, &[("fns", "function tax(p)\n   return p\nend function\n")]);
    let r = dev.post(&format!("{}/catalog/changes", DB), r#"{"op":"define_field","file":"LINES","name":"T2","type":"number(2)","computed":{"expr":"TAX(PRICE)"}}"#);
    assert_eq!(r.status, 422, "{}", r.text());
    assert!(r.text().contains("safe"), "{}", r.text());
}

fn wait_for(what: &str, f: impl Fn() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(t0.elapsed() < Duration::from_secs(20), "timed out waiting for {}", what);
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn jobs_run_on_demand_and_on_a_schedule_with_output_captured_and_every_run_audited() {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    let admin = env.elevated("admin1");
    assert_eq!(make_file(&dev, "counters", "").status, 201);
    // a job program that counts how often it has run, and prints
    let src = "n = 0\nif has(counters, 'ticks') then n = read(counters, 'ticks')<1>\nn += 1\nwrite n to counters, 'ticks'\nprint 'tick number ':n\nstop\n";
    deploy_ok(&dev, &[("tick", src), ("boom", "x = 1 / 0\nstop\n")]);
    let jobs = format!("{}/jobs", DB);
    // definition errors
    assert_eq!(dev.post(&jobs, r#"{"id":"j","program":"nosuch"}"#).status, 422);
    assert_eq!(dev.post(&jobs, r#"{"id":"j","program":"tick","schedule":{"daily":"25:00"}}"#).status, 422);
    assert_denied(&env.token_client("user1", Level::User).post(&jobs, r#"{"id":"j","program":"tick"}"#), "role", "a user defines a job");
    // the old members are refused, naming the new ones
    let r = dev.post(&jobs, r#"{"id":"j","program":"tick","time_ms":5000}"#);
    assert_eq!((r.status, r.code().as_str()), (422, "job.invalid"), "{}", r.text());
    assert!(r.text().contains("time_seconds"), "{}", r.text());
    // on demand: defined with no schedule, run when asked, the run returned and kept
    let r = dev.post(&jobs, r#"{"id":"manual","program":"tick"}"#);
    assert_eq!(r.status, 201, "{}", r.text());
    assert_eq!(r.json().get("next_at"), Some(&Json::Null));
    assert!(r.json().get("next").is_none() && r.json().get("created").is_none(), "{}", r.text());
    assert!(http::timefmt::parse_iso8601(r.json().str("created_at").unwrap_or("")).is_some(), "{}", r.text());
    let r = dev.post(&format!("{}/manual/run", jobs), "{}");
    assert_eq!(r.status, 200, "{}", r.text());
    let run = r.json();
    assert_eq!((run.str("status"), run.str("output")), (Some("ok"), Some("tick number 1\n")));
    assert_eq!(run.str("trigger"), Some("manual by dev1"));
    // a failing run is recorded as a failure, with the error as a problem document
    assert_eq!(dev.post(&jobs, r#"{"id":"fails","program":"boom"}"#).status, 201);
    let r = dev.post(&format!("{}/fails/run", jobs), "{}");
    assert_eq!(r.status, 200);
    let run = r.json();
    assert_eq!(run.str("status"), Some("error"));
    assert_eq!(run.get("error").unwrap().str("code"), Some("sys.program.div_zero"), "{}", r.text());
    // a daily job is due within a day, in the database's time zone
    let r = dev.post(&jobs, r#"{"id":"nightly","program":"tick","schedule":{"daily":"03:30"}}"#);
    assert_eq!(r.status, 201, "{}", r.text());
    let next = http::timefmt::parse_iso8601(r.json().str("next_at").unwrap()).unwrap();
    let runs_next = r.json().arr("next_runs").unwrap().clone();
    assert!(!runs_next.is_empty() && runs_next[0].str("at") == r.json().str("next_at"), "{}", r.text());
    assert!(runs_next[0].str("local").unwrap().ends_with("03:30"), "the local time is the database zone's: {}", r.text());
    let now = http::timefmt::now_ms();
    assert!(next > now && next <= now + 24 * 3600 * 1000 + 3_600_000, "next {} now {}", next, now);
    // an interval job really runs by itself, more than once, each run recorded
    assert_eq!(dev.post(&jobs, r#"{"id":"often","program":"tick","schedule":{"every_seconds":1},"time_seconds":5}"#).status, 201);
    let runs_path = format!("{}/often/runs", jobs);
    wait_for("two scheduled runs", || matches!(dev.get(&runs_path).json().get("items"), Some(Json::Arr(a)) if a.len() >= 2));
    let runs = dev.get(&runs_path).json();
    let list = match runs.get("items") {
        Some(Json::Arr(a)) => a.clone(),
        _ => panic!(),
    };
    assert!(http::timefmt::parse_iso8601(list[0].str("started_at").unwrap_or("")).is_some(), "a run's started_at is an RFC 3339 time: {}", runs.to_text());
    assert!(list.iter().all(|r| r.str("trigger") == Some("schedule") && r.str("status") == Some("ok")), "{}", runs.to_text());
    assert!(list[0].num("n") > list[1].num("n"), "newest first");
    assert!(list[0].str("output").unwrap().starts_with("tick number "), "{}", runs.to_text());
    // cancelling ends the schedule; the recorded runs stay
    assert_eq!(dev.delete(&format!("{}/often", jobs), &[]).status, 204);
    assert_eq!(dev.delete(&format!("{}/often", jobs), &[]).status, 404);
    std::thread::sleep(Duration::from_millis(1500));
    let n1 = match dev.get(&runs_path).json().get("items") {
        Some(Json::Arr(a)) => a.len(),
        _ => 0,
    };
    std::thread::sleep(Duration::from_millis(1500));
    let n2 = match dev.get(&runs_path).json().get("items") {
        Some(Json::Arr(a)) => a.len(),
        _ => 0,
    };
    assert!(n1 >= 2 && n1 == n2, "no more runs after the cancel: {} then {}", n1, n2);
    // the counter file shows the runs really wrote
    let ticks = dev.get(&format!("{}/files/counters/records/ticks?view=raw", DB)).text();
    assert!(ticks.contains("\"id\":\"ticks\""), "{}", ticks);
    // every run, and every definition and cancel, is an audit entry
    let audit = admin.get(&format!("{}/audit?page_size=1000", DB)).text();
    for want in ["job manual run 1", "job fails run 1", "job often run 1", "job often defined", "job often cancelled"] {
        assert!(audit.contains(want), "audit lacks {:?}", want);
    }
}
