// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Natural numeric order in the query language (names table `natural-sort-names.md`, rows 6, 8, 13): `BY field NATURAL [DESC]`
//! on any text field, every order of a `natural` field (BY, the range tests, its index), `=` unchanged, the refusal on a field
//! that is not text, and the default order unchanged.  Every sentence runs with its indexes and without (`Env::q`).

mod common;

use common::*;
use crypto::SecretKey;
use query::{Input, Params};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use text::json;

static N: AtomicU32 = AtomicU32::new(0);

fn env() -> Env {
    let n = N.fetch_add(1, Ordering::SeqCst);
    let dir = PathBuf::from(format!("/home/don/vs/nat-q-{}-{}", std::process::id(), n));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = db::Database::create(&dir.join("t"), &SecretKey::generate()).unwrap();
    let cat = db.catalog().clone();
    let e = Env { dir, db, cat, eng: query::Engine::new() };
    e.op(r#"{"op":"create_file","file":"PARTS"}"#);
    e.op(r#"{"op":"define_field","file":"PARTS","name":"CODE","pos":1,"type":"text","indexed":true,"natural":true}"#);
    e.op(r#"{"op":"define_field","file":"PARTS","name":"PLAIN","pos":2,"type":"text","indexed":true}"#);
    e.op(r#"{"op":"define_field","file":"PARTS","name":"QTY","pos":3,"type":"number","indexed":true}"#);
    e.op(r#"{"op":"define_field","file":"PARTS","name":"CIN","pos":4,"type":"text","ci":true}"#);
    // CODE and PLAIN hold the same text; CIN differs in case only
    let codes = ["file10", "file2", "file1", "file100", "file20", "File3", "", "v1.10", "v1.9", "item7", "item07", "item007"];
    let recs: Vec<(String, Vec<u8>)> = codes.iter().enumerate().map(|(i, c)| (format!("r{:02}", i + 1), rec(&[c, c, &format!("{}", 100 - i), &c.to_uppercase()]))).collect();
    e.put("PARTS", &recs);
    e.cat.reload().unwrap();
    e
}

fn by_text(e: &Env, sentence: &str, field: &str) -> Vec<String> {
    col(&e.q(sentence), field)
}

#[test]
fn a_natural_field_orders_naturally_by_itself_with_and_without_its_index() {
    let e = env();
    let v = by_text(&e, "LIST PARTS CODE WHERE CODE IS NOT EMPTY BY CODE", "CODE");
    assert_eq!(v, ["file1", "file2", "File3", "file10", "file20", "file100", "item7", "item07", "item007", "v1.9", "v1.10"]);
    let d = by_text(&e, "LIST PARTS CODE WHERE CODE IS NOT EMPTY BY CODE DESC", "CODE");
    let mut r = v.clone();
    r.reverse();
    assert_eq!(d, r);
    // BY NATURAL on a natural field is the same order
    assert_eq!(by_text(&e, "LIST PARTS CODE WHERE CODE IS NOT EMPTY BY CODE NATURAL", "CODE"), v);
}

#[test]
fn by_natural_orders_any_text_field_for_the_sentence_only() {
    let e = env();
    let default = by_text(&e, "LIST PARTS PLAIN WHERE PLAIN IS NOT EMPTY BY PLAIN", "PLAIN");
    assert_eq!(default.len(), 11);
    // today's order: the collation, so file10 comes before file2
    let p10 = default.iter().position(|x| x == "file10").unwrap();
    let p2 = default.iter().position(|x| x == "file2").unwrap();
    assert!(p10 < p2, "{:?}", default);
    let nat = by_text(&e, "LIST PARTS PLAIN WHERE PLAIN IS NOT EMPTY BY PLAIN NATURAL", "PLAIN");
    assert_eq!(nat, ["file1", "file2", "File3", "file10", "file20", "file100", "item7", "item07", "item007", "v1.9", "v1.10"]);
    // any case, either order of the words, and DESC reverses
    for s in ["by plain natural", "BY PLAIN Natural"] {
        assert_eq!(by_text(&e, &format!("LIST PARTS PLAIN WHERE PLAIN IS NOT EMPTY {}", s), "PLAIN"), nat, "{}", s);
    }
    let mut rev = nat.clone();
    rev.reverse();
    assert_eq!(by_text(&e, "LIST PARTS PLAIN WHERE PLAIN IS NOT EMPTY BY PLAIN NATURAL DESC", "PLAIN"), rev);
    assert_eq!(by_text(&e, "LIST PARTS PLAIN WHERE PLAIN IS NOT EMPTY BY PLAIN DESC NATURAL", "PLAIN"), rev);
    // a sentence that does not say it is today's order again
    assert_eq!(by_text(&e, "LIST PARTS PLAIN WHERE PLAIN IS NOT EMPTY BY PLAIN", "PLAIN"), default);
}

#[test]
fn the_default_order_is_unchanged_where_natural_is_not_asked() {
    let e = env();
    // a field without natural, a BY without NATURAL: file10 before file2, file1 first
    let v = by_text(&e, "LIST PARTS PLAIN WHERE PLAIN LIKE 'file%' BY PLAIN", "PLAIN");
    assert_eq!(v, ["file1", "file10", "file100", "file2", "file20"], "the Unicode collation: file1, file10, file100, file2, file20");
    let w = by_text(&e, "LIST PARTS PLAIN WHERE PLAIN > 'file1' AND PLAIN < 'file2' BY PLAIN", "PLAIN");
    assert_eq!(w, ["file10", "file100"], "a range on a field without natural is the collation's");
}

#[test]
fn the_range_tests_of_a_natural_field_agree_with_its_by() {
    let e = env();
    let all = by_text(&e, "LIST PARTS CODE WHERE CODE IS NOT EMPTY BY CODE", "CODE");
    let pos = |t: &str| all.iter().position(|x| x == t).unwrap();
    // >= and <, the index used for it
    let (r, o) = e.qp("LIST PARTS CODE WHERE CODE >= 'file2' AND CODE < 'file100' BY CODE", &Params::new());
    assert_eq!(col(&r, "CODE"), all[pos("file2")..pos("file100")].to_vec());
    assert!(o.indexes_used.iter().any(|u| u.contains("CODE")), "the natural index serves the range: {:?}", o.indexes_used);
    // > and <=
    let r = e.q("LIST PARTS CODE WHERE CODE > 'file2' AND CODE <= 'file20' BY CODE");
    assert_eq!(col(&r, "CODE"), all[pos("file2") + 1..=pos("file20")].to_vec());
    // BETWEEN
    let r = e.q("LIST PARTS CODE WHERE CODE BETWEEN 'file2' AND 'file20' BY CODE");
    assert_eq!(col(&r, "CODE"), all[pos("file2")..=pos("file20")].to_vec());
    // a version: 1.9 before 1.10
    let r = e.q("LIST PARTS CODE WHERE CODE > 'v1.2' BY CODE");
    assert_eq!(col(&r, "CODE"), ["v1.9", "v1.10"]);
    // IN and = are exact (the order changes, not equality)
    assert_eq!(by_text(&e, "LIST PARTS CODE WHERE CODE = 'file2'", "CODE"), ["file2"]);
    assert!(by_text(&e, "LIST PARTS CODE WHERE CODE = 'file02'", "CODE").is_empty(), "file02 is not file2: equality is exact");
    assert_eq!(by_text(&e, "LIST PARTS CODE WHERE CODE IN ['file2', 'file100'] BY CODE", "CODE"), ["file2", "file100"]);
    assert_eq!(by_text(&e, "LIST PARTS CODE WHERE CODE <> 'file2' AND CODE LIKE 'file%' BY CODE", "CODE"), ["file1", "file10", "file20", "file100"], "LIKE is case-sensitive: File3 does not match file%");
    // the same range on the field without natural is the collation's, from its own index
    let r = e.q("LIST PARTS PLAIN WHERE PLAIN >= 'file2' AND PLAIN < 'file3' BY PLAIN");
    assert_eq!(col(&r, "PLAIN"), ["file2", "file20"]);
}

#[test]
fn a_ci_text_field_sorts_naturally_and_folded() {
    let e = env();
    let v = by_text(&e, "LIST PARTS CIN WHERE CIN IS NOT EMPTY BY CIN NATURAL", "CIN");
    assert_eq!(v[..6], ["FILE1", "FILE2", "FILE3", "FILE10", "FILE20", "FILE100"]);
}

#[test]
fn natural_is_refused_on_a_field_that_is_not_text_naming_it() {
    let e = env();
    let err = e.err("LIST PARTS BY QTY NATURAL");
    assert_eq!(err.code, "query.natural_not_text");
    assert!(err.message.contains("QTY") && err.message.contains("number"), "{}", err.message);
    // the id of a text-id file is text: allowed
    let r = e.q("LIST PARTS BY ID NATURAL");
    assert_eq!(ids(&r).len(), 12);
    // a tree says it too
    let plain = query::parse::parse("LIST PARTS BY QTY").unwrap().to_json().to_text();
    assert!(plain.contains(r#""explode":false}"#), "{}", plain);
    let tree = json::parse(&plain.replace(r#""explode":false}"#, r#""explode":false,"natural":true}"#)).unwrap();
    let st = e.cat.state();
    let snap = e.db.store().snapshot().unwrap();
    match e.eng.run(&snap.as_ref(), &st, &query::OpenHost, "tester", Input::Tree(&tree), &Params::new(), &mut query::RunCtx::default()) {
        Err(er) => assert_eq!(er.code, "query.natural_not_text"),
        Ok(_) => panic!("refused"),
    }
}

#[test]
fn the_tree_carries_natural_on_a_sort_key_and_on_a_test() {
    let e = env();
    let q = query::parse::parse("LIST PARTS PLAIN WHERE PLAIN IS NOT EMPTY BY PLAIN NATURAL DESC").unwrap();
    let tree = q.to_json();
    assert!(tree.to_text().contains(r#""natural":true"#), "{}", tree.to_text());
    let st = e.cat.state();
    let snap = e.db.store().snapshot().unwrap();
    let run = |t: &json::Json| e.eng.run(&snap.as_ref(), &st, &query::OpenHost, "tester", Input::Tree(t), &Params::new(), &mut query::RunCtx::default()).unwrap();
    let got = col(&run(&tree).result, "PLAIN");
    let mut want = by_text(&e, "LIST PARTS PLAIN WHERE PLAIN IS NOT EMPTY BY PLAIN NATURAL", "PLAIN");
    want.reverse();
    assert_eq!(got, want);
    // a test with natural, on a field that is not natural itself: compared in natural order, no index used
    let base = query::parse::parse("LIST PARTS PLAIN WHERE PLAIN >= 'file2' BY PLAIN NATURAL").unwrap().to_json().to_text();
    assert!(base.contains(r#""op":">=""#), "{}", base);
    let t2 = json::parse(&base.replace(r#""op":">=""#, r#""op":">=","natural":true"#)).unwrap();
    let o = run(&t2);
    assert!(o.indexes_used.is_empty(), "{:?}", o.indexes_used);
    let got = col(&o.result, "PLAIN");
    assert_eq!(got[..4], ["file2", "File3", "file10", "file20"]);
    // and the same test without natural is the collation's
    let t3 = query::parse::parse("LIST PARTS PLAIN WHERE PLAIN >= 'file2' BY PLAIN").unwrap().to_json();
    let got = col(&run(&t3).result, "PLAIN");
    assert_eq!(got[0], "file2");
    assert!(!got.contains(&"file10".to_string()));
}

#[test]
fn natural_is_a_sentence_word_not_a_name() {
    let e = env();
    // the catalog refuses it as a field name
    let v = json::parse(r#"{"op":"define_field","file":"PARTS","name":"NATURAL","pos":9,"type":"text"}"#).unwrap();
    assert!(e.cat.apply("tester", "local", &v).is_err());
    // and a stray one in the sentence is refused where DESC would be
    let err = e.err("LIST PARTS NATURAL");
    assert_eq!(err.code, "query.syntax");
}
