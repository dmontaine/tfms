// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The catalog and query endpoints against a real server: catalog changes, integrity at commit
//! through the record API, queries by sentence, by tree and with parameters, EXPLAIN, held
//! results paged, select lists, permissions and masking, the catalog as JSON Schema.

mod common;

use auth::jx::Get;
use auth::{Grant, Level, Rights};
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

fn ok_change(c: &Client, body: &str) -> Json {
    let r = change(c, body);
    assert_eq!(r.status, 200, "{} -> {} {}", body, r.status, r.text());
    r.json()
}

fn q(c: &Client, sentence: &str) -> Resp {
    c.post(&format!("{}/query", DB), &format!("{{\"sentence\":{}}}", esc(sentence)))
}

fn qj(c: &Client, sentence: &str) -> Json {
    let r = q(c, sentence);
    assert_eq!(r.status, 200, "{} -> {} {}", sentence, r.status, r.text());
    r.json()
}

fn rows(j: &Json) -> Vec<Vec<Json>> {
    match j.get("rows") {
        Some(Json::Arr(r)) => r.iter().map(|x| if let Json::Arr(c) = x { c.clone() } else { panic!("row") }).collect(),
        _ => panic!("no rows in {}", j.to_text()),
    }
}

/// A record by field name: `{"fields": {NAME: "value"}}`.
fn named(pairs: &[(&str, &str)]) -> String {
    let f: Vec<String> = pairs.iter().map(|(k, v)| format!("{}:{}", esc(k), esc(v))).collect();
    format!("{{\"fields\":{{{}}}}}", f.join(","))
}

fn put_new(c: &Client, file: &str, id: &str, pairs: &[(&str, &str)]) -> Resp {
    c.put(&format!("{}/files/{}/records/{}", DB, file, id), &[("If-None-Match", "*")], &named(pairs))
}

/// A write in the positional form (`?view=raw`), a developer's, for a file nothing describes yet.
fn put_raw(c: &Client, file: &str, id: &str, fields: &[&[&str]]) -> Resp {
    let f: Vec<String> = fields.iter().map(|vals| format!("[{}]", vals.iter().map(|v| format!("[{}]", esc(v))).collect::<Vec<_>>().join(","))).collect();
    c.put(&format!("{}/files/{}/records/{}?view=raw", DB, file, id), &[("If-None-Match", "*")], &format!("{{\"fields\":[{}]}}", f.join(",")))
}

fn mkfile(c: &Client, name: &str, extra: &str) -> Resp {
    let body = if extra.is_empty() { format!("{{\"name\":\"{}\"}}", name) } else { format!("{{\"name\":\"{}\",{}}}", name, extra) };
    c.post(&format!("{}/files", DB), &body)
}

fn reason(r: &Resp) -> String {
    r.json().str("reason").unwrap_or("").to_string()
}

/// customers and orders, made through the catalog and record endpoints.
fn shop(dev: &Client) {
    // A file made by the file endpoint, described by the catalog endpoint.
    assert_eq!(mkfile(dev, "CUSTOMERS", "").status, 201);
    ok_change(dev, r#"{"op":"define_field","file":"CUSTOMERS","name":"NAME","pos":1,"type":"text"}"#);
    ok_change(dev, r#"{"op":"define_field","file":"CUSTOMERS","name":"STATE","pos":2,"type":"text","indexed":true}"#);
    ok_change(dev, r#"{"op":"create_file","file":"ORDERS"}"#);
    ok_change(dev, r#"{"op":"define_field","file":"ORDERS","name":"CUSTOMER","pos":1,"type":"ref","ref":{"file":"CUSTOMERS","reverse":"ORDERS_PLACED"}}"#);
    ok_change(dev, r#"{"op":"define_field","file":"ORDERS","name":"AMOUNT","pos":2,"type":"number(2)","indexed":true}"#);
    ok_change(dev, r#"{"op":"define_field","file":"ORDERS","name":"STATUS","pos":3,"type":"text","indexed":true}"#);
    for i in 1..=6 {
        let st = ["CA", "NY"][i % 2];
        assert_eq!(put_new(dev, "CUSTOMERS", &format!("c{}", i), &[("NAME", &format!("Cust {}", i)), ("STATE", st)]).status, 201);
    }
    for i in 1..=30 {
        let amount = format!("{}.50", i * 10);
        let r = put_new(dev, "ORDERS", &format!("o{:02}", i), &[("CUSTOMER", &format!("c{}", i % 6 + 1)), ("AMOUNT", &amount), ("STATUS", ["OPEN", "SHIPPED", "CLOSED"][i % 3])]);
        assert_eq!(r.status, 201, "{}", r.text());
    }
}

#[test]
fn queries_by_sentence_tree_and_parameters() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    shop(&dev);
    // A sentence.
    let j = qj(&dev, "LIST ORDERS AMOUNT CUSTOMER.NAME WHERE AMOUNT > 250 AND STATUS = \"OPEN\" BY AMOUNT DESC");
    let names: Vec<&str> = match j.get("columns") {
        Some(Json::Arr(c)) => c.iter().map(|x| x.str("name").unwrap()).collect(),
        _ => panic!(),
    };
    assert_eq!(names, vec!["ID", "AMOUNT", "CUSTOMER.NAME"]);
    let r = rows(&j);
    let want: Vec<usize> = (1..=30usize).filter(|i| i * 10 > 245 && i % 3 == 0).rev().collect();
    assert_eq!(r.len(), want.len());
    assert_eq!(r[0][0], Json::Str(format!("o{:02}", want[0])));
    assert_eq!(r[0][1], Json::Str(format!("{}.50", want[0] * 10)), "a number(2) cell is the decimal string at its scale");
    assert_eq!(r[0][2], Json::Str(format!("Cust {}", want[0] % 6 + 1)));
    // The canonical tree comes back, and running the tree gives the same answer.
    let tree = j.get("tree").unwrap().to_text();
    let r2 = dev.post(&format!("{}/query", DB), &format!("{{\"tree\":{}}}", tree));
    assert_eq!(r2.status, 200, "{}", r2.text());
    assert_eq!(r2.json().get("rows").unwrap().to_text(), j.get("rows").unwrap().to_text());
    // Parameters are values, never text: an injection attempt matches nothing.
    let body = format!("{{\"sentence\":{},\"params\":{{\"s\":{}}}}}", esc("COUNT ORDERS WHERE STATUS = :s"), esc("OPEN\" OR STATUS = \"CLOSED"));
    let r = dev.post(&format!("{}/query", DB), &body);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(rows(&r.json()), vec![vec![Json::Num("0".into())]]);
    let body = format!("{{\"sentence\":{},\"params\":{{\"s\":\"OPEN\",\"min\":100}}}}", esc("COUNT ORDERS WHERE STATUS = :s AND AMOUNT > :min"));
    let r = dev.post(&format!("{}/query", DB), &body);
    assert_eq!(rows(&r.json()), vec![vec![Json::Num((1..=30usize).filter(|i| i % 3 == 0 && i * 10 > 99).count().to_string())]]);
    // Aggregates and groups.
    let j = qj(&dev, "SUM ORDERS AMOUNT PER CUSTOMER.STATE");
    assert_eq!(rows(&j).len(), 2);
    // Errors: code, position, suggestions.
    let r = q(&dev, "LIST ORDERS WHERE STATUS = \"OPEN\" AND AMOUNT > 1 OR AMOUNT < 5");
    assert_eq!((r.status, r.code()), (400, "query.mixed_and_or".to_string()));
    let j = r.json();
    assert!(j.get("position").is_some() && matches!(j.get("suggestions"), Some(Json::Arr(a)) if !a.is_empty()));
    let r = q(&dev, "LIST ORDERS AMONT");
    assert_eq!(r.code(), "query.unknown_word");
    assert!(r.text().contains("AMOUNT"));
    assert_eq!(q(&dev, "LIST ORDERS LPTR").code(), "query.removed_keyword");
    assert_eq!(dev.post(&format!("{}/query", DB), "{}").status, 400);
    assert_eq!(dev.post(&format!("{}/query", DB), "{\"sentence\":\"COUNT ORDERS\",\"tree\":{}}").status, 400);
    // Text and CSV renderings.
    let r = dev.post(&format!("{}/query", DB), &format!("{{\"sentence\":{},\"format\":\"csv\"}}", esc("LIST CUSTOMERS NAME WHERE ID = \"c1\"")));
    assert_eq!(r.header("content-type"), Some("text/csv; charset=utf-8"));
    assert_eq!(r.text(), "ID,NAME\r\nc1,Cust 1\r\n");
    let r = dev.post(&format!("{}/query", DB), &format!("{{\"sentence\":{},\"format\":\"text\",\"width\":40}}", esc("LIST CUSTOMERS NAME WHERE ID = \"c1\"")));
    assert!(r.text().contains("Cust 1") && r.text().contains("1 record(s) listed"), "{}", r.text());
}

/// I1: through the API a tree's `ids` absent or null is every record, `[]` is none, a list is those.
#[test]
fn a_tree_ids_absent_or_null_is_all_and_an_empty_list_is_none_over_the_api() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    shop(&dev);
    let n = |tree: &str| -> usize {
        let r = dev.post(&format!("{}/query", DB), &format!("{{\"tree\":{}}}", tree));
        assert_eq!(r.status, 200, "{} -> {}", tree, r.text());
        rows(&r.json()).len()
    };
    assert_eq!(n(r#"{"verb":"list","file":"ORDERS"}"#), 30, "absent");
    assert_eq!(n(r#"{"verb":"list","file":"ORDERS","ids":null}"#), 30, "null");
    assert_eq!(n(r#"{"verb":"list","file":"ORDERS","ids":[]}"#), 0, "[] is none, never all");
    assert_eq!(n(r#"{"verb":"list","file":"ORDERS","ids":["o01","o02","o03"]}"#), 3, "a list");
    // a sentence with no ids hands back a tree whose ids is null, and that tree runs as all
    let j = qj(&dev, "LIST ORDERS");
    assert_eq!(j.get("tree").unwrap().get("ids"), Some(&Json::Null));
    assert_eq!(n(&j.get("tree").unwrap().to_text()), 30);
    // a malformed list is refused, not read as all
    let r = dev.post(&format!("{}/query", DB), r#"{"tree":{"verb":"list","file":"ORDERS","ids":"o01"}}"#);
    assert_eq!(r.status, 400, "{}", r.text());
    // the empty list has no sentence form
    let r = dev.post(&format!("{}/query/sentence", DB), r#"{"tree":{"verb":"list","file":"ORDERS","ids":[]}}"#);
    assert_eq!(r.code(), "query.not_expressible");
}

#[test]
fn explain_shows_the_plan_without_running() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    shop(&dev);
    let r = dev.post(&format!("{}/query/explain", DB), &format!("{{\"sentence\":{}}}", esc("LIST ORDERS WHERE STATUS = \"OPEN\"")));
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    let plan = j.get("plan").unwrap();
    assert_eq!(plan.str("strategy"), Some("index"));
    assert_eq!(plan.boolean("every_candidate_rechecked"), Some(true));
    assert!(j.get("tree").is_some());
    let r = dev.post(&format!("{}/query/explain", DB), &format!("{{\"sentence\":{}}}", esc("LIST ORDERS WHERE NOTE = \"x\"")));
    assert_eq!(r.code(), "query.unknown_word");
}

#[test]
fn a_big_answer_is_held_and_paged_and_belongs_to_its_owner() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    shop(&dev);
    let r = dev.post(&format!("{}/query", DB), &format!("{{\"sentence\":{},\"page_size\":10}}", esc("LIST ORDERS AMOUNT BY AMOUNT DESC")));
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    assert_eq!(rows(&j).len(), 10);
    assert_eq!(j.num("row_count"), Some(30));
    let id = j.str("result_id").unwrap().to_string();
    assert!(j.str("expires_at").unwrap_or("").ends_with('Z'), "a held result expires at an RFC 3339 time: {}", r.text());
    // the next page is an opaque cursor, with a Link header naming the results route
    let cursor = j.str("next").unwrap().to_string();
    let link = r.header("link").unwrap_or("").to_string();
    assert!(link.contains(&format!("/results/{}", id)) && link.contains("rel=\"next\""), "{}", link);
    let next = format!("{}/results/{}?cursor={}&page_size=10", DB, id, cursor);
    // The next pages, to the end.
    let r = dev.get(&next);
    assert_eq!(r.status, 200, "{}", r.text());
    let j2 = r.json();
    assert_eq!(rows(&j2).len(), 10);
    assert_eq!(rows(&j2)[0][0], Json::Str("o20".into()), "the 11th largest");
    let next2 = format!("{}/results/{}?cursor={}&page_size=10", DB, id, j2.str("next").unwrap());
    let r = dev.get(&next2);
    let j3 = r.json();
    assert_eq!(rows(&j3).len(), 10);
    assert!(matches!(j3.get("next"), Some(Json::Null)));
    // More than the allowed page, and a made-up cursor, are refused.
    assert_eq!(dev.get(&format!("{}/results/{}?page_size=1001", DB, id)).status, 400);
    assert_eq!(dev.get(&format!("{}/results/{}?cursor=%25%25", DB, id)).status, 400);
    // Another user cannot read it; its owner can drop it.
    let user = env.token_client("dev2", Level::Developer);
    assert_eq!(user.get(&next).code(), "query.result_not_found");
    assert_eq!(dev.delete(&format!("{}/results/{}", DB, id), &[]).status, 204);
    assert_eq!(dev.get(&next).code(), "query.result_not_found");
    // A small answer is simply returned.
    let j = qj(&dev, "COUNT ORDERS");
    assert!(j.get("result_id").is_none() && matches!(j.get("next"), Some(Json::Null)));
}

#[test]
fn select_lists_are_per_user_and_list_zero_never_crosses_calls() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    shop(&dev);
    let j = qj(&dev, "SELECT ORDERS WHERE STATUS = \"OPEN\" TO open.orders");
    assert_eq!(j.get("selected").unwrap().num("count"), Some(10));
    let j = qj(&dev, "COUNT ORDERS USING open.orders WHERE AMOUNT > 150");
    assert_eq!(rows(&j), vec![vec![Json::Num((1..=30usize).filter(|i| i % 3 == 0 && i * 10 > 145).count().to_string())]]);
    // Another user does not see it.
    let user = env.token_client("dev2", Level::Developer);
    assert_eq!(q(&user, "COUNT ORDERS USING open.orders").code(), "query.list_missing");
    // A list is bound to its file.
    assert_eq!(q(&dev, "LIST CUSTOMERS USING open.orders").code(), "query.list_mismatch");
    // List 0: a SELECT without TO is used by the next command of a console session or run - an
    // API call is a run of its own, so the next call sees every record.
    let j = qj(&dev, "SELECT ORDERS WHERE STATUS = \"OPEN\"");
    assert_eq!(j.get("selected").unwrap().num("count"), Some(10));
    assert!(matches!(j.get("selected").unwrap().get("list"), Some(Json::Null)));
    assert_eq!(rows(&qj(&dev, "COUNT ORDERS")), vec![vec![Json::Num("30".into())]]);
}

#[test]
fn the_catalog_endpoint_gives_json_schema_with_reverse_names() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    shop(&dev);
    let r = dev.get(&format!("{}/catalog", DB));
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    let text = j.to_text();
    assert!(text.contains("\"time_zone\":\"UTC\"") && text.contains("https://json-schema.org/draft/2020-12/schema"));
    assert!(text.contains("\"reverse\":\"ORDERS_PLACED\"") && text.contains("\"reverse_relationships\""), "{}", text);
    let files = match j.get("files") {
        Some(Json::Arr(a)) => a.clone(),
        _ => panic!(),
    };
    let orders = files.iter().find(|f| f.str("name") == Some("ORDERS")).unwrap();
    assert_eq!(orders.boolean("defined"), Some(true));
    assert!(orders.to_text().contains("\"AMOUNT\":{\"type\":\"number\"}"));
    // A caller whose grant removes a file does not see it described.
    let mut g = Grant::new(Level::Developer);
    g.files.insert("CUSTOMERS".into(), Rights::NONE);
    g.files.insert("ORDERS".into(), Rights::ALL);
    env.sys().set_grant("dev2", "main", Some(g), "test").unwrap();
    let reader = env.token_client("dev2", Level::Developer);
    let r = reader.get(&format!("{}/catalog", DB));
    let t = r.text();
    assert!(t.contains("\"ORDERS\"") && !t.contains("\"name\":\"CUSTOMERS\""), "{}", t);
}

#[test]
fn integrity_at_commit_through_the_record_endpoints() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    let admin = env.elevated("admin1");
    shop(&dev);
    // Unchecked: a ref to nothing is accepted.
    assert_eq!(put_new(&dev, "ORDERS", "stray", &[("CUSTOMER", "nobody"), ("AMOUNT", "1.00"), ("STATUS", "OPEN")]).status, 201);
    // Checking needs admin mode (a developer who holds the admin role and entered it), and a clean file.
    let r = change(&dev, r#"{"op":"set_checked","file":"ORDERS","field":"CUSTOMER","checked":true}"#);
    assert_eq!((r.status, r.code()), (403, "permission.denied".to_string()));
    assert_eq!(reason(&r), "admin_mode");
    let r = change(&admin, r#"{"op":"set_checked","file":"ORDERS","field":"CUSTOMER","checked":true}"#);
    assert_eq!((r.status, r.code()), (422, "catalog.invalid".to_string()));
    assert!(r.text().contains("nobody"), "{}", r.text());
    // The check says how many do not fit, by field.
    let r = dev.post(&format!("{}/check", DB), "{\"kind\":\"catalog\",\"file\":\"ORDERS\"}");
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().num("violations"), Some(1));
    assert!(r.text().contains("missing_ref"));
    let g = dev.get(&format!("{}/files/ORDERS/records/stray", DB));
    let etag = g.header("etag").unwrap().to_string();
    assert_eq!(dev.delete(&format!("{}/files/ORDERS/records/stray", DB), &[("If-Match", &etag)]).status, 204);
    assert_eq!(change(&admin, r#"{"op":"set_checked","file":"ORDERS","field":"CUSTOMER","checked":true}"#).status, 200);
    // Now a ref to nothing is refused at commit, and nothing is written.
    let r = put_new(&dev, "ORDERS", "bad", &[("CUSTOMER", "nobody"), ("AMOUNT", "1.00"), ("STATUS", "OPEN")]);
    assert_eq!((r.status, r.code()), (409, "integrity.violation".to_string()), "{}", r.text());
    assert!(r.text().contains("nobody") && r.text().contains("not in CUSTOMERS"));
    assert_eq!(dev.get(&format!("{}/files/ORDERS/records/bad", DB)).status, 404);
    // Deleting a customer with orders is refused, listing the orders; no cascade.
    let g = dev.get(&format!("{}/files/CUSTOMERS/records/c1", DB));
    let etag = g.header("etag").unwrap().to_string();
    let r = dev.delete(&format!("{}/files/CUSTOMERS/records/c1", DB), &[("If-Match", &etag)]);
    assert_eq!((r.status, r.code()), (409, "integrity.violation".to_string()), "{}", r.text());
    assert!(r.text().contains("referred to by") && r.text().contains("ORDERS o"), "{}", r.text());
    assert_eq!(dev.get(&format!("{}/files/CUSTOMERS/records/c1", DB)).status, 200);
    // A transaction that writes the order and its customer together is fine (checked at commit).
    let body = "{\"items\":[{\"op\":\"put\",\"file\":\"ORDERS\",\"id\":\"o99\",\"if_none_match\":\"*\",\"fields\":{\"CUSTOMER\":\"c99\",\"AMOUNT\":\"5.00\",\"STATUS\":\"OPEN\"}},{\"op\":\"put\",\"file\":\"CUSTOMERS\",\"id\":\"c99\",\"if_none_match\":\"*\",\"fields\":{\"NAME\":\"N\",\"STATE\":\"CA\"}}]}";
    let r = dev.post(&format!("{}/batch", DB), body);
    assert_eq!(r.status, 200, "{}", r.text());
}

#[test]
fn permissions_and_masking_apply_to_queries() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    shop(&dev);
    // A file the user's grant takes away: a query naming it is refused, naming the file.
    let mut g = Grant::new(Level::Developer);
    g.files.insert("CUSTOMERS".into(), Rights::NONE);
    g.files.insert("ORDERS".into(), Rights::ALL);
    env.sys().set_grant("user1", "main", Some(g), "test").unwrap();
    let user = env.token_client("user1", Level::Developer);
    let r = q(&user, "LIST CUSTOMERS NAME");
    assert_eq!((r.status, r.code()), (403, "permission.denied".to_string()));
    assert_eq!(reason(&r), "grant");
    assert!(r.text().contains("CUSTOMERS"));
    let r = q(&user, "LIST ORDERS CUSTOMER.NAME");
    assert_eq!((r.code(), reason(&r)), ("permission.denied".to_string(), "grant".to_string()), "a path into a file the caller may not read");
    assert_eq!(q(&user, "LIST ORDERS CUSTOMER").status, 200);
    // A user (not a developer) cannot change the catalog, and queries only where the database lets
    // users read raw records (off as delivered).
    env.sys().set_grant("nobody", "main", Some(Grant::new(Level::User)), "test").unwrap();
    let reader = env.token_client("nobody", Level::User);
    assert_eq!(change(&reader, r#"{"op":"create_file","file":"X"}"#).status, 403);
    let r = q(&reader, "COUNT ORDERS");
    assert_eq!((r.status, r.code()), (403, "permission.denied".to_string()), "{}", r.text());
    assert_eq!((reason(&r), r.json().str("gate").unwrap_or("").to_string()), ("gate".to_string(), "users_read_raw".to_string()));
    env.sys().set_users_read_raw("main", true, "test", "local").unwrap();
    assert_eq!(q(&reader, "COUNT ORDERS").status, 200);
    assert_eq!(change(&reader, r#"{"op":"create_file","file":"X"}"#).status, 403, "reading is not changing");
    // An encrypted field: masked for the caller without the right, searchable by equality for
    // the caller with it, never sortable.
    assert_eq!(mkfile(&dev, "PEOPLE", "").status, 201);
    ok_change(&dev, r#"{"op":"define_field","file":"PEOPLE","name":"NAME","pos":1,"type":"text"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"PEOPLE","name":"SSN","pos":2,"type":"text"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"PEOPLE","name":"AGE","pos":3,"type":"integer"}"#);
    // encrypted fields are named once they exist, by an administrator in admin mode
    let r = env.elevated("admin2").send("PATCH", &format!("{}/files/PEOPLE", DB), &[], Some("{\"encrypted\":[\"SSN\"]}"));
    assert_eq!(r.status, 200, "{}", r.text());
    // Writing an encrypted field needs the right to decrypt it.
    let mut gd = Grant::new(Level::Developer);
    gd.decrypt.insert("PEOPLE".into(), vec![2]);
    env.sys().set_grant("dev1", "main", Some(gd), "test").unwrap();
    assert_eq!(put_new(&dev, "PEOPLE", "p1", &[("NAME", "Ann"), ("SSN", "111-22-3333"), ("AGE", "40")]).status, 201);
    assert_eq!(put_new(&dev, "PEOPLE", "p2", &[("NAME", "Bob"), ("SSN", "444-55-6666"), ("AGE", "30")]).status, 201);
    // user1 has no decrypt right: masked, and not usable to select.
    let mut g = Grant::new(Level::Developer);
    g.decrypt.insert("PEOPLE".into(), vec![]);
    env.sys().set_grant("user1", "main", Some(g), "test").unwrap();
    let j = qj(&user, "LIST PEOPLE NAME SSN BY NAME");
    let r = rows(&j);
    assert_eq!(r[0][2], Json::Str("***".into()));
    assert_eq!(q(&user, "LIST PEOPLE WHERE SSN = \"111-22-3333\"").code(), "query.encrypted");
    // With the right: the clear value, equality works, range and sort do not.
    let mut g = Grant::new(Level::Developer);
    g.decrypt.insert("PEOPLE".into(), vec![2]);
    env.sys().set_grant("user1", "main", Some(g), "test").unwrap();
    let j = qj(&user, "LIST PEOPLE NAME SSN WHERE SSN = \"111-22-3333\"");
    let r = rows(&j);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0][2], Json::Str("111-22-3333".into()));
    assert_eq!(q(&user, "LIST PEOPLE WHERE SSN > \"1\"").code(), "query.encrypted");
    assert_eq!(q(&user, "LIST PEOPLE BY SSN").code(), "query.encrypted");
    // The stored data is still ciphertext: the query decrypts for the caller, it changes nothing.
    // (A user with raw reading on and no decrypt grant sees the mask.)
    let raw = reader.get(&format!("{}/files/PEOPLE/records/p1", DB));
    assert!(!raw.text().contains("111-22-3333") && raw.text().contains("***"), "{}", raw.text());
}

#[test]
fn reads_of_a_sensitive_file_through_a_query_are_audited() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    let admin = env.elevated("admin1");
    assert_eq!(mkfile(&dev, "SEC", "\"sensitive\":true").status, 201);
    ok_change(&dev, r#"{"op":"define_field","file":"SEC","name":"NOTE","pos":1,"type":"text"}"#);
    assert_eq!(put_new(&dev, "SEC", "s1", &[("NOTE", "a")]).status, 201);
    assert_eq!(put_new(&dev, "SEC", "s2", &[("NOTE", "b")]).status, 201);
    let before = admin.get(&format!("{}/audit?action=read", DB)).text();
    let n_before = before.matches("\"action\":\"read\"").count();
    assert_eq!(q(&dev, "LIST SEC NOTE").status, 200);
    let after = admin.get(&format!("{}/audit?action=read", DB));
    assert_eq!(after.status, 200, "{}", after.text());
    let n_after = after.text().matches("\"action\":\"read\"").count();
    assert_eq!(n_after - n_before, 2, "one entry per record returned");
    // A count returns no record: nothing to audit.
    assert_eq!(q(&dev, "COUNT SEC").status, 200);
    assert_eq!(admin.get(&format!("{}/audit?action=read", DB)).text().matches("\"action\":\"read\"").count(), n_after);
}

#[test]
fn catalog_changes_over_the_api() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    let admin = env.elevated("admin1");
    shop(&dev);
    // Aliases are gone; a retype with a report first, indexes, the time zone (admin mode only).
    let r = change(&dev, r#"{"op":"alias","file":"CUSTOMERS","field":"NAME","name":"WHO"}"#);
    assert_eq!(r.status, 422);
    assert!(r.text().contains("Aliases were removed"), "{}", r.text());
    let j = ok_change(&dev, r#"{"op":"retype_field","file":"CUSTOMERS","name":"STATE","type":"integer"}"#);
    assert_eq!(j.num("would_be_invalid"), Some(6));
    assert_eq!(j.boolean("applied"), Some(false));
    let r = change(&dev, r#"{"op":"retype_field","file":"CUSTOMERS","name":"STATE","type":"integer","apply":true}"#);
    assert_eq!(r.status, 403, "applying a retype needs the admin role");
    assert_eq!(change(&dev, r#"{"op":"timezone","value":"+01:00"}"#).status, 403);
    assert_eq!(change(&admin, r#"{"op":"timezone","value":"+01:00"}"#).status, 200);
    assert_eq!(dev.get(&format!("{}/catalog", DB)).json().str("time_zone"), Some("+01:00"));
    // Errors say why.
    let r = change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"TOTAL","pos":9,"type":"text"}"#);
    assert_eq!((r.status, r.code()), (422, "catalog.invalid".to_string()));
    assert!(r.text().contains("reserved"));
    assert_eq!(change(&dev, r#"{"op":"define_field","file":"NOPE","name":"X","pos":1,"type":"text"}"#).status, 404);
    assert_eq!(change(&dev, r#"{"op":"create_file","file":"ORDERS"}"#).code(), "catalog.exists");
    assert_eq!(change(&dev, r#"{"op":"frobnicate"}"#).code(), "catalog.invalid");
    // The change is in the audit trail of the database.
    let a = admin.get(&format!("{}/audit", DB));
    assert_eq!(a.status, 200, "{}", a.text());
}

#[test]
fn an_api_made_file_is_described_at_once_and_the_audit_chain_verifies_over_the_api() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    let admin = env.elevated("admin1");
    // Made through the API, and written before any field is defined.  The API goes through the
    // catalog's change path, so the file has its description record from the start (a second
    // create_file is refused; only a file that came in with no description is adopted).
    assert_eq!(mkfile(&dev, "LATE", "").status, 201);
    let r = put_new(&dev, "LATE", "a", &[("NAME", "Ann")]);
    assert_eq!((r.status, r.code()), (409, "file.undescribed".to_string()), "a file with no fields takes no named write: {}", r.text());
    assert_eq!(put_raw(&dev, "LATE", "a", &[&["Ann"], &["10"]]).status, 201);
    assert_eq!(put_raw(&dev, "LATE", "b", &[&["Bob"], &["x"]]).status, 201);
    assert_eq!(change(&dev, r#"{"op":"create_file","file":"LATE"}"#).code(), "catalog.exists");
    ok_change(&dev, r#"{"op":"define_field","file":"LATE","name":"NAME","pos":1,"type":"text"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"LATE","name":"N","pos":2,"type":"integer","indexed":true}"#);
    assert_eq!(rows(&qj(&dev, "COUNT LATE WHERE N > 5"))[0][0], Json::Num("1".into()));
    let r = dev.post(&format!("{}/check", DB), "{\"kind\":\"catalog\",\"file\":\"LATE\"}");
    assert_eq!(r.json().num("violations"), Some(1), "{}", r.text());
    assert_eq!(dev.post(&format!("{}/check", DB), "{\"file\":\"LATE\"}").status, 400, "a check names its kind");
    assert_eq!(change(&dev, r#"{"op":"create_file","file":"LATE"}"#).code(), "catalog.exists");
    // The audit chain, over the API: admins only.
    let r = admin.get(&format!("{}/audit/verify", DB));
    assert_eq!(r.status, 200, "{}", r.text());
    let v = r.json();
    assert_eq!(v.boolean("ok"), Some(true));
    assert!(v.num("entries").unwrap() > 0 && v.str("head").unwrap().len() == 64);
    assert!(v.str("verified_at").unwrap_or("").ends_with('Z'), "{}", r.text());
    assert_eq!(dev.get(&format!("{}/audit/verify", DB)).status, 403);
    // A query warns about * and ? in an equality, in the answer.
    let j = qj(&dev, "COUNT LATE WHERE NAME = \"A*\"");
    assert_eq!(rows(&j)[0][0], Json::Num("0".into()));
    assert!(matches!(j.get("warnings"), Some(Json::Arr(a)) if a.len() == 1), "{}", j.to_text());
}

#[test]
fn a_fixed_scale_number_written_through_the_api_is_stored_with_its_scale() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    let admin = env.elevated("admin1");
    assert_eq!(mkfile(&dev, "PRICES", "").status, 201);
    ok_change(&dev, r#"{"op":"define_field","file":"PRICES","name":"P","pos":1,"type":"number(2)"}"#);
    assert_eq!(change(&admin, r#"{"op":"set_checked","file":"PRICES","field":"P","checked":true}"#).status, 200);
    let r = put_new(&dev, "PRICES", "a", &[("P", "5")]);
    assert_eq!(r.status, 201, "{}", r.text());
    assert_eq!(fields_text(&dev.get(&format!("{}/files/PRICES/records/a", DB))), "{\"P\":\"5.00\"}");
    let r = put_new(&dev, "PRICES", "b", &[("P", "1.234")]);
    assert_eq!((r.status, r.code()), (422, "field.invalid".to_string()), "{}", r.text());
    assert_eq!(r.json().str("field"), Some("P"));
}

#[test]
fn a_query_tree_has_a_canonical_sentence_that_reads_back_as_the_same_tree() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    shop(&dev);
    let sentence_of = |tree: &Json| -> Resp { dev.post(&format!("{}/query/sentence", DB), &format!("{{\"tree\":{}}}", tree.to_text())) };
    let tree_of = |s: &str| -> Json {
        let r = dev.post(&format!("{}/query/explain", DB), &format!("{{\"sentence\":{}}}", esc(s)));
        assert_eq!(r.status, 200, "{} -> {}", s, r.text());
        r.json().get("tree").unwrap().clone()
    };
    for s in [
        "LIST CUSTOMERS NAME STATE",
        "LIST ORDERS CUSTOMER.NAME AMOUNT WHERE STATUS = \"OPEN\" AND AMOUNT > 80 BY AMOUNT DESC LIMIT 5",
        "LIST ORDERS TOTAL AMOUNT WHERE (STATUS = \"OPEN\" OR STATUS = \"CLOSED\") AND AMOUNT BETWEEN 1 AND 900",
        "COUNT ORDERS PER STATUS",
        "LIST CUSTOMERS NAME WHERE STATE IN [\"CA\", \"NY\"] BY NAME",
        "LIST ORDERS WHERE NOT (STATUS = \"OPEN\") AND AMOUNT IS NOT EMPTY",
    ] {
        let tree = tree_of(s);
        let r = sentence_of(&tree);
        assert_eq!(r.status, 200, "{} -> {}", s, r.text());
        let out = r.json().str("sentence").unwrap().to_string();
        assert_eq!(tree_of(&out).to_text(), tree.to_text(), "{} -> {}", s, out);
        // and it is a sentence that RUNS
        assert_eq!(q(&dev, &out).status, 200, "{}", out);
    }
    // a bare tree is accepted too, and the exact words of a short one are fixed
    let r = dev.post(&format!("{}/query/sentence", DB), &tree_of("list customers name WHERE state = 'CA'").to_text());
    assert_eq!((r.status, r.json().str("sentence")), (200, Some("LIST customers name WHERE state = \"CA\"")), "{}", r.text());
    // a tree that is not a query, or that has no faithful sentence, is refused with a reason
    for (body, code) in [
        (r#"{"tree":{"verb":"frobnicate","file":"X"}}"#, "query.tree"),
        (r#"{"tree":{"verb":"list","file":"ORDERS","columns":[{"expr":{"path":["BY"]}}]}}"#, "query.not_expressible"),
    ] {
        let r = dev.post(&format!("{}/query/sentence", DB), body);
        assert_eq!((r.status, r.code().as_str()), (400, code), "{}: {}", body, r.text());
    }
    assert_eq!(dev.post(&format!("{}/query/sentence", DB), "{}").status, 400);
    assert_eq!(dev.post(&format!("{}/query/sentence", DB), r#"{"tree":"LIST X"}"#).status, 400);
    // the route's own access, as for running a query: a user has no raw reads here
    let user = env.token_client("user1", Level::User);
    assert_eq!(user.post(&format!("{}/query/sentence", DB), r#"{"tree":{"verb":"list","file":"ORDERS"}}"#).status, 403);
}

#[test]
fn dates_are_digits_when_stored_and_iso_when_shown() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    ok_change(&dev, r#"{"op":"create_file","file":"VISITS"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"VISITS","name":"VISITED","pos":1,"type":"date","indexed":true}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"VISITS","name":"AT","pos":2,"type":"time"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"VISITS","name":"SEEN","pos":3,"type":"datetime"}"#);
    // written in ISO, stored as digits, shown in ISO; ?view=raw shows the digits
    let r = put_new(&dev, "VISITS", "v1", &[("VISITED", "2026-11-23"), ("AT", "07:05:00.5"), ("SEEN", "2026-11-23T15:05:00Z")]);
    assert_eq!(r.status, 201, "{}", r.text());
    let p = format!("{}/files/VISITS/records/v1", DB);
    let g = dev.get(&p);
    assert_eq!((fv(&g, "VISITED"), fv(&g, "AT"), fv(&g, "SEEN")), ("2026-11-23".to_string(), "07:05:00.5".to_string(), "2026-11-23T15:05:00Z".to_string()));
    assert_eq!(fields_text(&dev.get(&format!("{}?view=raw", p))), "[[[\"20261123\"]],[[\"07050050\"]],[[\"2026112315050000\"]]]");
    assert_eq!(dev.get(&format!("{}?view=nonsense", p)).status, 400);
    // the digits are accepted as they are
    assert_eq!(put_new(&dev, "VISITS", "v2", &[("VISITED", "20261124"), ("AT", "07050025"), ("SEEN", "")]).status, 201);
    let g = dev.get(&format!("{}/files/VISITS/records/v2", DB));
    assert_eq!((fv(&g, "VISITED"), fv(&g, "AT")), ("2026-11-24".to_string(), "07:05:00.25".to_string()));
    // a value that does not fit its type is refused, naming the field
    let r = put_new(&dev, "VISITS", "v3", &[("VISITED", "2026-11-25"), ("AT", "not a time")]);
    assert_eq!((r.status, r.code()), (422, "field.invalid".to_string()), "{}", r.text());
    assert_eq!(r.json().str("field"), Some("AT"));
    // a stored value that does not fit (put there around the API) is shown as null, its text kept in `invalid`
    let dbh = env.server.as_ref().unwrap().api().dbs.get("main").unwrap().unwrap();
    let ks = dbh.file("VISITS").unwrap().unwrap().ks;
    let mut sess = dbh.db.session();
    sess.write(ks, b"v4", b"20261125\x1dnot a time\x1d").unwrap();
    let g = dev.get(&format!("{}/files/VISITS/records/v4", DB));
    assert_eq!(g.status, 200, "{}", g.text());
    assert_eq!(g.json().get("fields").unwrap().get("AT"), Some(&Json::Null), "{}", g.text());
    assert_eq!(g.json().get("invalid").unwrap().str("AT"), Some("not a time"), "{}", g.text());
    // a query takes either form of a literal, and shows ISO unless asked for the digits
    let j = qj(&dev, "LIST VISITS VISITED WHERE VISITED >= \"2026-11-24\"");
    assert_eq!(rows(&j), vec![vec![Json::Str("v2".into()), Json::Str("2026-11-24".into())], vec![Json::Str("v4".into()), Json::Str("2026-11-25".into())]]);
    let r = dev.post(&format!("{}/query?view=raw", DB), r#"{"sentence":"LIST VISITS VISITED WHERE VISITED >= \"20261124\" BY VISITED"}"#);
    assert_eq!(rows(&r.json()), vec![vec![Json::Str("v2".into()), Json::Str("20261124".into())], vec![Json::Str("v4".into()), Json::Str("20261125".into())]]);
}

fn fields_text(r: &Resp) -> String {
    r.json().get("fields").unwrap().to_text()
}

fn fv(r: &Resp, name: &str) -> String {
    r.json().get("fields").and_then(|f| f.str(name)).unwrap_or("<none>").to_string()
}

/// BREAK ON the exploded path: the rows are the exploded rows sorted by the item across records, each break's subtotal is its own.
fn explode_break_case(dev: &Client, file: &str) {
    let rows_of = |j: &Json| -> Vec<(String, String)> { rows(j).iter().map(|r| (r[0].to_text().trim_matches('"').to_string(), r[1].to_text().trim_matches('"').to_string())).collect() };
    let subs = |j: &Json| -> Vec<(String, String)> {
        match j.get("subtotals") {
            Some(Json::Arr(a)) => a.iter().map(|s| (s.str("key").unwrap_or("").to_string(), match s.get("values") { Some(Json::Arr(v)) => v[0].str("value").unwrap_or("").to_string(), _ => String::new() })).collect(),
            _ => panic!("no subtotals in {}", j.to_text()),
        }
    };
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    let j = qj(dev, &format!("LIST {} BY LINES.ITEM EXPLODE LINES.ITEM AMOUNT BREAK ON LINES.ITEM TOTAL AMOUNT", file));
    assert_eq!(rows_of(&j), vec![pair("o3", "glue"), pair("o1", "ink"), pair("o3", "ink"), pair("o1", "pen"), pair("o2", "pen"), pair("o3", "pen")], "{}", j.to_text());
    assert_eq!(subs(&j), vec![pair("glue", "30.00"), pair("ink", "130.00"), pair("pen", "180.00")], "{}", j.to_text());
    assert_eq!(j.get("totals").map(|t| t.to_text()).unwrap_or_default().contains("340.00"), true, "{}", j.to_text());
    // the same, the items running down
    let j = qj(dev, &format!("LIST {} BY LINES.ITEM EXPLODE DESC LINES.ITEM AMOUNT BREAK ON LINES.ITEM TOTAL AMOUNT", file));
    assert_eq!(rows_of(&j), vec![pair("o1", "pen"), pair("o2", "pen"), pair("o3", "pen"), pair("o1", "ink"), pair("o3", "ink"), pair("o3", "glue")], "{}", j.to_text());
    assert_eq!(subs(&j), vec![pair("pen", "180.00"), pair("ink", "130.00"), pair("glue", "30.00")], "{}", j.to_text());
}

#[test]
fn a_break_on_an_exploded_path_totals_each_value_across_records_described_first_or_adopted() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    let describe = |file: &str| {
        ok_change(&dev, &format!(r#"{{"op":"define_field","file":"{}","name":"AMOUNT","pos":1,"type":"number(2)"}}"#, file));
        ok_change(&dev, &format!(r#"{{"op":"define_field","file":"{}","name":"ITEM","pos":2,"type":"text","shape":"multi","group":"LINES"}}"#, file));
        ok_change(&dev, &format!(r#"{{"op":"define_field","file":"{}","name":"QTY","pos":3,"type":"integer","shape":"multi","group":"LINES"}}"#, file));
    };
    // the stored form: fields split by 0x1d, values by 0x1e
    let fill = |file: &str| {
        let dbh = env.server.as_ref().unwrap().api().dbs.get("main").unwrap().unwrap();
        let ks = dbh.file(file).unwrap().unwrap().ks;
        let mut sess = dbh.db.session();
        sess.write(ks, b"o1", "100.00\u{1d}ink\u{1e}pen\u{1d}1\u{1e}2".as_bytes()).unwrap();
        sess.write(ks, b"o2", "50.00\u{1d}pen\u{1d}3".as_bytes()).unwrap();
        sess.write(ks, b"o3", "30.00\u{1d}glue\u{1e}ink\u{1e}pen\u{1d}1\u{1e}1\u{1e}1".as_bytes()).unwrap();
    };
    // described first
    ok_change(&dev, r#"{"op":"create_file","file":"DESCRIBED"}"#);
    describe("DESCRIBED");
    fill("DESCRIBED");
    explode_break_case(&dev, "DESCRIBED");
    // adopted: the records are there before the fields are
    ok_change(&dev, r#"{"op":"create_file","file":"ADOPTED"}"#);
    fill("ADOPTED");
    describe("ADOPTED");
    explode_break_case(&dev, "ADOPTED");
}

#[test]
fn a_total_over_adopted_data_keeps_the_scale_of_the_field_it_sums() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    // records written before any field is described, the values as the program wrote them
    ok_change(&dev, r#"{"op":"create_file","file":"ORDERS"}"#);
    assert_eq!(put_raw(&dev, "ORDERS", "o1", &[&["x"], &["60"], &["A"]]).status, 201);
    assert_eq!(put_raw(&dev, "ORDERS", "o2", &[&["x"], &["250.5"], &["B"]]).status, 201);
    assert_eq!(put_raw(&dev, "ORDERS", "o3", &[&["x"], &["390.50"], &["C"]]).status, 201);
    ok_change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"ODATE","pos":1,"type":"text"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"AMOUNT","pos":2,"type":"number(2)"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"ITEM","pos":3,"type":"text","shape":"multi","group":"LINES"}"#);
    let cells = |s: &str| -> Vec<String> { rows(&qj(&dev, s)).iter().map(|r| r.last().unwrap().to_text().trim_matches('"').to_string()).collect() };
    assert_eq!(cells("SUM ORDERS AMOUNT PER LINES.ITEM EXPLODE"), vec!["60.00", "250.50", "390.50"]);
    assert_eq!(cells("SUM ORDERS AMOUNT WHERE ID = \"o1\""), vec!["60.00"]);
    assert_eq!(cells("SUM ORDERS AMOUNT"), vec!["701.00"]);
    let j = qj(&dev, "LIST ORDERS BY ID AMOUNT TOTAL AMOUNT NO DETAIL");
    assert!(j.to_text().contains("701.00"), "{}", j.to_text());
    assert_eq!(cells("MAX ORDERS AMOUNT WHERE ID = \"o1\""), vec!["60.00"]);
    assert_eq!(cells("MAX ORDERS AMOUNT PER LINES.ITEM EXPLODE"), vec!["60.00", "250.50", "390.50"]);
    // a break's subtotals and the grand total
    let j = qj(&dev, "LIST ORDERS BY ODATE BREAK ON ODATE TOTAL AMOUNT");
    let t = j.to_text();
    assert!(t.contains("\"701.00\"") && !t.contains("\"701\""), "{}", t);
}

#[test]
fn a_field_compared_with_another_field_in_a_sentence_and_in_a_tree_over_the_api() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    ok_change(&dev, r#"{"op":"create_file","file":"PAIRS"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"PAIRS","name":"SHIPPED","pos":1,"type":"integer"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"PAIRS","name":"ORDERED","pos":2,"type":"integer"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"PAIRS","name":"PRICE","pos":3,"type":"number(2)"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"PAIRS","name":"COST","pos":4,"type":"number(3)"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"PAIRS","name":"DUE","pos":5,"type":"date"}"#);
    for (id, s, o, p, c) in [("p1", "1", "2", "100.00", "100.000"), ("p2", "5", "5", "1.50", "2.000"), ("p3", "9", "2", "3.00", "3.00")] {
        assert_eq!(put_new(&dev, "PAIRS", id, &[("SHIPPED", s), ("ORDERED", o), ("PRICE", p), ("COST", c), ("DUE", "2026-03-01")]).status, 201);
    }
    let ids_of = |j: &Json| -> Vec<String> { rows(j).iter().map(|r| r[0].to_text().trim_matches('"').to_string()).collect() };
    let sentence = |s: &str| ids_of(&qj(&dev, &format!("LIST PAIRS WHERE {} BY ID", s)));
    assert_eq!(sentence("SHIPPED < ORDERED"), ["p1"]);
    assert_eq!(sentence("SHIPPED >= ORDERED"), ["p2", "p3"]);
    assert_eq!(sentence("PRICE = COST"), ["p1", "p3"], "decimals compare at their scales: 100.00 is 100.000");
    assert_eq!(sentence("PRICE <> COST"), ["p2"]);
    // the tree the sentence came back with runs to the same rows, and a tree written by hand says the same in either shape
    let j = qj(&dev, "LIST PAIRS WHERE SHIPPED < ORDERED");
    assert!(j.get("tree").unwrap().to_text().contains("\"field_right\":\"ORDERED\""), "{}", j.to_text());
    let tree = |cond: &str| -> Json {
        let r = dev.post(&format!("{}/query", DB), &format!(r#"{{"tree":{{"verb":"list","file":"PAIRS","where":{}}}}}"#, cond));
        assert_eq!(r.status, 200, "{}: {}", cond, r.text());
        r.json()
    };
    assert_eq!(ids_of(&tree(r#"{"test":{"quant":"any","expr":{"path":["SHIPPED"]},"op":"<","field_right":"ORDERED"}}"#)), ["p1"]);
    assert_eq!(ids_of(&tree(r#"{"field":"SHIPPED","op":"<","field_right":"ORDERED"}"#)), ["p1"]);
    // kinds that cannot be compared are refused naming both; an unknown field names it with a did-you-mean
    let r = q(&dev, "LIST PAIRS WHERE DUE < SHIPPED");
    assert_eq!((r.status, r.code().as_str()), (400, "query.type"), "{}", r.text());
    assert!(r.text().contains("DUE") && r.text().contains("date") && r.text().contains("SHIPPED") && r.text().contains("integer"), "{}", r.text());
    let r = q(&dev, "LIST PAIRS WHERE SHIPPED < ORDERD");
    assert!(r.status >= 400 && r.text().contains("ORDERD") && r.text().contains("ORDERED"), "{}", r.text());
    // a tree sends one or the other
    let r = dev.post(&format!("{}/query", DB), r#"{"tree":{"verb":"list","file":"PAIRS","where":{"field":"SHIPPED","op":"<","field_right":"ORDERED","value":{"number":"1"}}}}"#);
    assert!(r.status >= 400 && r.status < 500, "{}", r.text());
}
