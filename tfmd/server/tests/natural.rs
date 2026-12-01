// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Natural numeric order over HTTP (names table `natural-sort-names.md`, rows 6-8, 10-13): the `natural` field option and the
//! `set_natural` catalog change, `catalog show` and the schema, `BY field NATURAL` in a sentence, its refusals with their codes
//! (422), and the table's `natural` sort key (a column, a saved view, a page cursor through a naturally sorted column).

mod common;

use auth::jx::Get;
use auth::Level;
use common::*;
use text::json::{self, Json};

const DB: &str = "/api/v1/dbs/main";
const APP: &str = "/api/v1/dbs/main/apps/shop";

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

fn col(c: &Client, sentence: &str, column: usize) -> Vec<String> {
    let r = q(c, sentence);
    assert_eq!(r.status, 200, "{} -> {}", sentence, r.text());
    match r.json().get("rows") {
        Some(Json::Arr(rows)) => rows
            .iter()
            .map(|x| match x {
                Json::Arr(cells) => match &cells[column] {
                    Json::Str(s) => s.clone(),
                    other => other.to_text(),
                },
                _ => panic!("row"),
            })
            .collect(),
        _ => panic!("no rows"),
    }
}

const PARTS: [(&str, &str); 8] = [("p1", "file10"), ("p2", "file2"), ("p3", "file1"), ("p4", "file100"), ("p5", "file20"), ("p6", "File3"), ("p7", "v1.10"), ("p8", "v1.9")];

fn parts(dev: &Client) {
    ok_change(dev, r#"{"op":"create_file","file":"PARTS"}"#);
    ok_change(dev, r#"{"op":"define_field","file":"PARTS","name":"CODE","pos":1,"type":"text","indexed":true}"#);
    ok_change(dev, r#"{"op":"define_field","file":"PARTS","name":"QTY","pos":2,"type":"number"}"#);
    for (id, v) in PARTS {
        let r = dev.put(&format!("{}/files/PARTS/records/{}", DB, id), &[("If-None-Match", "*")], &format!("{{\"fields\":{{\"CODE\":{},\"QTY\":\"1\"}}}}", esc(v)));
        assert_eq!(r.status, 201, "{}", r.text());
    }
}

const NATURAL: [&str; 8] = ["file1", "file2", "File3", "file10", "file20", "file100", "v1.9", "v1.10"];
const DEFAULT: [&str; 8] = ["file1", "file10", "file100", "file2", "file20", "File3", "v1.10", "v1.9"];

#[test]
fn the_catalog_option_the_sentence_word_and_their_refusals() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    parts(&dev);
    // today's order, then the sentence word
    assert_eq!(col(&dev, "LIST PARTS CODE BY CODE", 1), DEFAULT);
    assert_eq!(col(&dev, "LIST PARTS CODE BY CODE NATURAL", 1), NATURAL);
    assert_eq!(col(&dev, "LIST PARTS CODE BY CODE desc natural", 1), NATURAL.iter().rev().copied().collect::<Vec<_>>());
    // the field option: the schema says it, every order is natural, its index is rebuilt
    let r = ok_change(&dev, r#"{"op":"set_natural","file":"PARTS","field":"CODE","natural":true}"#);
    assert_eq!((r.boolean("natural"), r.boolean("rebuilt"), r.boolean("already")), (Some(true), Some(true), Some(false)), "{}", r.to_text());
    assert_eq!(col(&dev, "LIST PARTS CODE BY CODE", 1), NATURAL);
    assert_eq!(col(&dev, "LIST PARTS CODE WHERE CODE >= \"file2\" AND CODE <= \"file100\" BY CODE", 1), ["file2", "File3", "file10", "file20", "file100"]);
    assert_eq!(col(&dev, "LIST PARTS CODE WHERE CODE = \"file2\"", 1), ["file2"]);
    let schema = dev.get(&format!("{}/catalog", DB));
    assert_eq!(schema.status, 200);
    assert!(schema.text().contains(r#""natural":true"#), "{}", schema.text());
    let r = ok_change(&dev, r#"{"op":"set_natural","file":"PARTS","field":"CODE","natural":true}"#);
    assert_eq!((r.boolean("already"), r.boolean("rebuilt")), (Some(true), Some(false)));
    // and a field defined natural at once, through alter_field too
    ok_change(&dev, r#"{"op":"alter_field","file":"PARTS","name":"CODE","natural":false}"#);
    assert_eq!(col(&dev, "LIST PARTS CODE BY CODE", 1), DEFAULT);

    // refusals: 422 with the two codes, naming the field and its type
    let r = change(&dev, r#"{"op":"set_natural","file":"PARTS","field":"QTY","natural":true}"#);
    assert_eq!((r.status, r.code().as_str()), (422, "catalog.natural_not_text"), "{}", r.text());
    assert!(r.text().contains("QTY") && r.text().contains("number"), "{}", r.text());
    let r = change(&dev, r#"{"op":"define_field","file":"PARTS","name":"N2","pos":3,"type":"integer","natural":true}"#);
    assert_eq!((r.status, r.code().as_str()), (422, "catalog.natural_not_text"), "{}", r.text());
    let r = q(&dev, "LIST PARTS BY QTY NATURAL");
    assert_eq!((r.status, r.code().as_str()), (422, "query.natural_not_text"), "{}", r.text());
    assert!(r.text().contains("QTY"), "{}", r.text());
    // the registry knows both codes
    let p = dev.get("/api/v1/problems");
    assert_eq!(p.status, 200);
    assert!(p.text().contains("catalog.natural_not_text") && p.text().contains("query.natural_not_text"));
}

const ITEMS_FORM: &str = r#"{"tfmd":1,"title":"Items","file":"ITEMS","allow":["read"],"sections":[{"fields":["code","qty"]}]}"#;
const SHOP_APP: &str = r#"{"tfmd":1,"title":"Shop","menu":[{"label":"Items","form":"items"}]}"#;

fn ids(j: &Json) -> Vec<String> {
    j.arr("items").unwrap().iter().map(|r| r.str("id").unwrap().to_string()).collect()
}

#[test]
fn a_table_sorts_naturally_pages_through_it_and_saves_it_in_a_view() {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    assert_eq!(dev.post(&format!("{}/files", DB), r#"{"name":"ITEMS"}"#).status, 201);
    ok_change(&dev, r#"{"op":"define_field","file":"ITEMS","name":"CODE","pos":1,"type":"text"}"#);
    ok_change(&dev, r#"{"op":"define_field","file":"ITEMS","name":"QTY","pos":2,"type":"integer"}"#);
    // 30 items: file1 .. file30, written in no order that helps
    let mut want: Vec<(u32, String)> = Vec::new();
    for i in 1..=30u32 {
        let n = (i * 7) % 30 + 1;
        let id = format!("I{:02}", n);
        let r = dev.put(&format!("{}/files/ITEMS/records/{}", DB, id), &[("If-None-Match", "*")], &format!("{{\"fields\":{{\"CODE\":\"file{}\",\"QTY\":\"{}\"}}}}", n, n));
        assert_eq!(r.status, 201, "{}", r.text());
        want.push((n, id));
    }
    want.sort();
    let natural_ids: Vec<String> = want.iter().map(|(_, id)| id.clone()).collect();
    let f: Vec<String> = [("forms/items.form.json", ITEMS_FORM), ("apps/shop.app.json", SHOP_APP)].iter().map(|(n, s)| format!("{}:{}", esc(n), esc(s))).collect();
    let r = dev.post(&format!("{}/deployments", DB), &format!("{{\"programs\":{{}},\"files\":{{{}}}}}", f.join(",")));
    assert_eq!(r.status, 201, "{}", r.text());
    assert_eq!(dev.promote_as_dev1("main", r.json().num("version").unwrap()).status, 200);
    let admin = env.elevated("admin1");
    assert_eq!(admin.send("PATCH", &format!("{}/settings", DB), &[], Some(r#"{"apps_enabled":true}"#)).status, 200);
    let r = admin.send("PUT", &format!("{}/audience", APP), &[], Some(r#"{"roles":["user"],"people":["dev1"]}"#));
    assert_eq!(r.status, 200, "{}", r.text());
    let table = format!("{}/forms/items/table", APP);
    let run = |body: &str| -> Json {
        let r = dev.post(&table, body);
        assert_eq!(r.status, 200, "{} -> {}", body, r.text());
        r.json()
    };
    // the default: the collation (file10 before file2)
    let plain = ids(&run(r#"{"sort":[{"field":"code"}],"page_size":50}"#));
    assert_eq!(&plain[..3], ["I01", "I10", "I11"], "{:?}", plain);
    // natural: 1, 2, 3 ... 30
    assert_eq!(ids(&run(r#"{"sort":[{"field":"code","natural":true}],"page_size":50}"#)), natural_ids);
    let mut rev = natural_ids.clone();
    rev.reverse();
    assert_eq!(ids(&run(r#"{"sort":[{"field":"code","natural":true,"desc":true}],"page_size":50}"#)), rev);
    // pages of seven, through the cursor, make the same list
    let mut got: Vec<String> = Vec::new();
    let mut body = r#"{"sort":[{"field":"code","natural":true}],"page_size":7}"#.to_string();
    for _ in 0..8 {
        let j = run(&body);
        got.extend(ids(&j));
        match j.str("next") {
            Some(c) if !c.is_empty() => body = format!(r#"{{"sort":[{{"field":"code","natural":true}}],"page_size":7,"cursor":{}}}"#, esc(c)),
            _ => break,
        }
    }
    assert_eq!(got, natural_ids, "the pages of a natural sort join up");
    // a number column cannot be sorted naturally: the query's refusal
    let r = dev.post(&table, r#"{"sort":[{"field":"qty","natural":true}],"page_size":5}"#);
    assert_eq!((r.status, r.code().as_str()), (422, "query.natural_not_text"), "{}", r.text());
    // a saved view keeps it
    let r = dev.put(&format!("{}/views/bypart", table), &[], r#"{"title":"By part","sort":[{"field":"code","natural":true}]}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.text().contains(r#""natural":true"#), "{}", r.text());
    let v = dev.get(&format!("{}/views", table)).json().arr("items").unwrap().iter().find(|v| v.str("name") == Some("bypart")).unwrap().clone();
    let body = format!(r#"{{"sort":{},"page_size":50}}"#, v.get("sort").unwrap().to_text());
    assert_eq!(ids(&run(&body)), natural_ids, "the stored view is a source that sorts naturally");
}
