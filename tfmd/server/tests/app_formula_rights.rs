// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! An app form that shows a computed field whose formula reads a file the person may not read: the field is left out of THAT person's
//! answer (a record and a list), with a `left_out` note naming it, and the rest of the record is shown; a person who may read the file
//! sees the value.  The deploy check warns when the form shows a computed field that reaches a file its own file does not refer to.

mod common;

use auth::jx::Get;
use auth::{Grant, Level, Right, Rights};
use common::*;
use text::json::{self, Json};

const DB: &str = "/api/v1/dbs/main";
const APP: &str = "/api/v1/dbs/main/apps/shop";

fn esc(s: &str) -> String {
    let mut o = String::new();
    json::write_string(&mut o, s);
    o
}

fn change(c: &Client, body: &str) {
    let r = c.post(&format!("{}/catalog/changes", DB), body);
    assert_eq!(r.status, 200, "{} -> {}", body, r.text());
}

#[test]
fn a_computed_field_the_person_may_not_read_through_is_left_out_of_their_answer_and_the_rest_is_shown() {
    basic_vm::computed::install_default();
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    for f in ["CUSTOMERS", "REGIONS", "ORDERS"] {
        assert_eq!(dev.post(&format!("{}/files", DB), &format!("{{\"name\":\"{}\"}}", f)).status, 201);
    }
    change(&dev, r#"{"op":"define_field","file":"REGIONS","name":"TITLE","pos":1,"type":"text"}"#);
    change(&dev, r#"{"op":"define_field","file":"CUSTOMERS","name":"NAME","pos":1,"type":"text"}"#);
    change(&dev, r#"{"op":"define_field","file":"CUSTOMERS","name":"REGION","pos":2,"type":"ref","ref":{"file":"REGIONS","reverse":"CUSTOMERS_IN"}}"#);
    change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"STATUS","pos":1,"type":"text"}"#);
    change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"CUSTOMER","pos":2,"type":"ref","ref":{"file":"CUSTOMERS","reverse":"ORDERS_PLACED"}}"#);
    change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"CUSTNAME","type":"text","computed":{"expr":"customer.name","mode":"virtual"}}"#);
    // a second formula that goes one file further: customer.region.title (REGIONS is no ref of ORDERS)
    change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"REGIONNAME","type":"text","computed":{"expr":"customer.region.title","mode":"virtual"}}"#);
    for (f, id, body) in [
        ("REGIONS", "r1", r#"{"fields":{"TITLE":"North"}}"#),
        ("CUSTOMERS", "c1", r#"{"fields":{"NAME":"Acme","REGION":"r1"}}"#),
        ("ORDERS", "o1", r#"{"fields":{"STATUS":"open","CUSTOMER":"c1"}}"#),
    ] {
        assert_eq!(dev.put(&format!("{}/files/{}/records/{}", DB, f, id), &[("If-None-Match", "*")], body).status, 201);
    }
    let form = r#"{"webmv":1,"file":"ORDERS","allow":["read"],"sections":[{"fields":["status","custname","regionname"]}]}"#;
    let app = r#"{"webmv":1,"title":"Shop","menu":[{"label":"Orders","form":"orders"}]}"#;
    let files = [("forms/orders.form.json", form), ("apps/shop.app.json", app)];
    let f: Vec<String> = files.iter().map(|(n, s)| format!("{}:{}", esc(n), esc(s))).collect();
    // the check warns, and does not refuse: REGIONS is not a ref of ORDERS
    let c = dev.post(&format!("{}/check", DB), &format!("{{\"kind\":\"project\",\"programs\":{{}},\"files\":{{{}}}}}", f.join(",")));
    assert!(c.text().contains("form.computed_reads_file") && c.text().contains("REGIONS"), "{}", c.text());
    assert!(!c.text().contains("\"severity\":\"error\""), "{}", c.text());
    let r = dev.post(&format!("{}/deployments", DB), &format!("{{\"programs\":{{}},\"files\":{{{}}}}}", f.join(",")));
    assert_eq!(r.status, 201, "{}", r.text());
    assert_eq!(dev.promote_as_dev1("main", r.json().num("version").unwrap()).status, 200);
    let admin = env.elevated("admin1");
    assert_eq!(admin.send("PATCH", &format!("{}/settings", DB), &[], Some(r#"{"apps_enabled":true}"#)).status, 200);
    let r = admin.send("PUT", &format!("{}/audience", APP), &[], Some(r#"{"roles":["user"]}"#));
    assert_eq!(r.status, 200, "{}", r.text());
    let rec = |c: &Client| c.get(&format!("{}/forms/orders/records/o1", APP));
    // user1 reads ORDERS and CUSTOMERS, and not REGIONS: custname is shown, regionname is left out
    let mut g = Grant::new(Level::User);
    g.files.insert("ORDERS".into(), Rights::of(&[Right::Read]));
    g.files.insert("CUSTOMERS".into(), Rights::of(&[Right::Read]));
    g.files.insert("REGIONS".into(), Rights::NONE);
    env.sys().set_grant("user1", "main", Some(g), "test").unwrap();
    let u = env.token_client("user1", Level::User);
    let r = rec(&u);
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    let fields = j.get("fields").unwrap();
    assert_eq!(fields.str("status"), Some("open"), "the rest of the record is shown: {}", r.text());
    assert_eq!(fields.str("custname"), Some("Acme"), "{}", r.text());
    assert!(fields.get("regionname").is_none() && !r.text().contains("North"), "{}", r.text());
    assert_eq!(j.arr("left_out").map(|a| a.len()), Some(1), "{}", r.text());
    assert!(r.text().contains("\"left_out\":[\"regionname\"]"), "{}", r.text());
    // the list says the same of every row
    let l = u.get(&format!("{}/forms/orders/records", APP));
    assert_eq!(l.status, 200, "{}", l.text());
    assert!(l.text().contains("left_out") && !l.text().contains("North"), "{}", l.text());
    // no right on CUSTOMERS either: both are left out, the status stays
    let mut g = Grant::new(Level::User);
    g.files.insert("ORDERS".into(), Rights::of(&[Right::Read]));
    env.sys().set_grant("user1", "main", Some(g), "test").unwrap();
    let r = rec(&u);
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.text().contains("\"left_out\":[\"custname\",\"regionname\"]") && !r.text().contains("Acme"), "{}", r.text());
    assert_eq!(r.json().get("fields").and_then(|f| f.str("status")), Some("open"));
    // the control: a person who may read both files sees both values
    let mut g = Grant::new(Level::User);
    for f in ["ORDERS", "CUSTOMERS", "REGIONS"] {
        g.files.insert(f.into(), Rights::of(&[Right::Read]));
    }
    env.sys().set_grant("user1", "main", Some(g), "test").unwrap();
    let r = rec(&u);
    let j = r.json();
    assert_eq!((j.get("fields").and_then(|f| f.str("custname")), j.get("fields").and_then(|f| f.str("regionname"))), (Some("Acme"), Some("North")), "{}", r.text());
    assert!(j.get("left_out").is_none(), "{}", r.text());
    let _ = Json::Null;
}
