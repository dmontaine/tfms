// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A computed field is read with the rights of whoever reads its answer: a formula that follows a ref (or a same-key member) to a
//! file the caller may not read is refused, in a query, in a record read and through MCP, with the reason a direct ref gives (round
//! C-SK, the Q7 rule).  A control: the person who may read the file sees the value.  A stored formula cannot follow a ref at all.

mod common;

use auth::jx::Get;
use auth::{Grant, Level, Rights};
use common::*;

const DB: &str = "/api/v1/dbs/main";
const FILES: &str = "/api/v1/dbs/main/files";
const META: &str = r#"{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"tester","version":"1.2"},"io.modelcontextprotocol/clientCapabilities":{}}"#;

fn change(c: &Client, body: &str) -> Resp {
    c.post(&format!("{}/catalog/changes", DB), body)
}

fn tool(c: &Client, name: &str, args: &str) -> Resp {
    let b = format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{{\"name\":\"{}\",\"arguments\":{},\"_meta\":{}}}}}", name, args, META);
    c.send("POST", "/mcp", &[("Accept", "application/json, text/event-stream"), ("MCP-Protocol-Version", "2026-07-28"), ("Mcp-Method", "tools/call"), ("Mcp-Name", name)], Some(&b))
}

fn mcp_text(r: &Resp) -> String {
    r.json().get("result").and_then(|x| x.arr("content")).and_then(|c| c.first().and_then(|t| t.str("text").map(str::to_string))).unwrap_or_else(|| r.text())
}

/// CUSTOMERS (NAME, VAT) and ORDERS (CUSTOMER ref, AMOUNT, and the virtual formula CUSTNAME = customer.name).
fn shop(d: &Client) {
    make_described(d, "CUSTOMERS", &[("NAME", "text"), ("VAT", "text")]);
    make_described(d, "ORDERS", &[("AMOUNT", "text")]);
    assert_eq!(change(d, r#"{"op":"define_field","file":"ORDERS","name":"CUSTOMER","pos":2,"type":"ref","ref":{"file":"CUSTOMERS","reverse":"ORDERS_PLACED"}}"#).status, 200);
    let r = change(d, r#"{"op":"define_field","file":"ORDERS","name":"CUSTNAME","type":"text","computed":{"expr":"customer.name","mode":"virtual"}}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(d.put(&format!("{}/CUSTOMERS/records/c1", FILES), &[("If-None-Match", "*")], &recn(&[("NAME", "Ann"), ("VAT", "19")])).status, 201);
    assert_eq!(d.put(&format!("{}/ORDERS/records/o1", FILES), &[("If-None-Match", "*")], &recn(&[("AMOUNT", "5"), ("CUSTOMER", "c1")])).status, 201);
}

#[test]
fn a_formula_through_a_ref_to_a_file_the_caller_may_not_read_is_refused_everywhere_and_shown_to_one_who_may() {
    basic_vm::computed::install_default();
    let env = Env::new();
    env.sys().set_ai("dev2", true, "test").unwrap();
    env.sys().set_ai_enabled("main", true, "test", "local").unwrap();
    let d = env.token_client("dev1", Level::Developer);
    shop(&d);
    // the control: the developer reads CUSTOMERS, and sees the value in a query, a record read and MCP
    let q = |c: &Client, s: &str| c.post(&format!("{}/query", DB), &format!("{{\"sentence\":\"{}\"}}", s));
    let r = q(&d, "LIST ORDERS CUSTNAME");
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.text().contains("Ann"), "{}", r.text());
    assert_eq!(d.get(&format!("{}/ORDERS/records/o1", FILES)).json().get("fields").and_then(|f| f.str("CUSTNAME")), Some("Ann"));
    // dev2 may read ORDERS and not CUSTOMERS
    let mut g = Grant::new(Level::Developer);
    g.files.insert("ORDERS".into(), Rights::ALL);
    g.files.insert("CUSTOMERS".into(), Rights::NONE);
    env.sys().set_grant("dev2", "main", Some(g), "test").unwrap();
    let u = env.token_client_scoped("dev2", "main", Level::Developer, &[]);
    // a query that names the field is refused whole, as a ref to the file is
    let r = q(&u, "LIST ORDERS CUSTNAME");
    assert_denied(&r, "grant", "a query that names the formula");
    assert!(!r.text().contains("Ann"), "nothing leaks: {}", r.text());
    let direct = q(&u, "LIST ORDERS CUSTOMER.NAME");
    assert_denied(&direct, "grant", "the direct ref");
    // a query that names other fields of the file is fine; the columns nobody asked for leave the formula out, and say so
    let r = q(&u, "LIST ORDERS AMOUNT");
    assert_eq!(r.status, 200, "{}", r.text());
    let r = q(&u, "LIST ORDERS");
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(!r.text().contains("Ann") && r.text().contains("left out of the columns"), "{}", r.text());
    // the record read, one and listed, is refused
    let r = u.get(&format!("{}/ORDERS/records/o1", FILES));
    assert_denied(&r, "grant", "GET of a record");
    assert!(!r.text().contains("Ann"), "{}", r.text());
    assert_denied(&u.get(&format!("{}/ORDERS/records", FILES)), "grant", "a list of records");
    // MCP is the same answer
    let t = mcp_text(&tool(&u, "get_record", r#"{"db":"main","file":"ORDERS","id":"o1"}"#));
    assert!(t.contains("permission.denied") && !t.contains("Ann"), "{}", t);
    let t = mcp_text(&tool(&u, "run_query", r#"{"db":"main","sentence":"LIST ORDERS CUSTNAME"}"#));
    assert!(t.contains("permission.denied") && !t.contains("Ann"), "{}", t);
    // the right to read the target is all it takes
    let mut g = Grant::new(Level::Developer);
    g.files.insert("ORDERS".into(), Rights::ALL);
    g.files.insert("CUSTOMERS".into(), Rights::of(&[auth::Right::Read]));
    env.sys().set_grant("dev2", "main", Some(g), "test").unwrap();
    let r = q(&u, "LIST ORDERS CUSTNAME");
    assert!(r.status == 200 && r.text().contains("Ann"), "{}", r.text());
    assert_eq!(u.get(&format!("{}/ORDERS/records/o1", FILES)).status, 200);
}

#[test]
fn a_stored_formula_cannot_follow_a_ref_so_what_it_holds_is_always_of_the_file_it_is_in() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    shop(&d);
    let r = change(&d, r#"{"op":"define_field","file":"ORDERS","name":"STORED_NAME","type":"text","computed":{"expr":"customer.name","mode":"stored"}}"#);
    assert_eq!(r.status, 422, "{}", r.text());
    assert!(r.text().contains("stored"), "{}", r.text());
}
