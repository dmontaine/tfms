// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Same-key sets in the catalog (round C-SK, `cleanroom/shared/csk-same-key-names.md`): K1 the set, K2 the joining field (an id or a
//! unique field; a non-unique field refused `catalog.same_key_not_unique`), K3 the names (`as`, `catalog.name_clash`), K5 change and
//! drop, K6 `describe` (`same_key_sets`, `by`), K7 the suggestion, and the limit `same_key_members`.

use catalog::jx::Get;
use catalog::Catalog;
use crypto::SecretKey;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use text::json::{self, Json};

static N: AtomicU32 = AtomicU32::new(0);

struct Env {
    dir: PathBuf,
    db: db::Database,
    cat: Arc<Catalog>,
}

impl Env {
    fn new() -> Env {
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir = PathBuf::from(format!("/home/don/vs/sk-cat-{}-{}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = db::Database::create(&dir.join("t"), &SecretKey::generate()).unwrap();
        let cat = db.catalog().clone();
        Env { dir, db, cat }
    }

    fn op(&self, j: &str) -> Result<Json, catalog::Error> {
        let v = json::parse(j).unwrap_or_else(|e| panic!("bad test json {}: {}", j, e));
        self.cat.apply("tester", "local", &v)
    }

    fn ok(&self, j: &str) -> Json {
        self.op(j).unwrap_or_else(|e| panic!("{} failed: {}", j, e))
    }

    fn err(&self, j: &str) -> String {
        match self.op(j) {
            Ok(r) => panic!("{} was accepted: {}", j, r.to_text()),
            Err(e) => e.to_string(),
        }
    }

    fn write(&self, file: &str, id: &str, fields: &[&str]) {
        let ks = self.cat.state().files[file].row.ks;
        let mut s = self.db.session();
        s.write(ks, id.as_bytes(), fields.join("\u{1d}").as_bytes()).unwrap();
    }

    /// CUSTOMERS (NAME), CUSTOMER_CREDIT (CEILING; joins by its id), CUSTOMER_PREFS (CUST unique, LANGUAGE; joins by CUST), and a
    /// plain CUSTOMER_NOTES whose CUST is NOT unique.
    fn shop(&self) -> &Env {
        self.ok(r#"{"op":"create_file","file":"CUSTOMERS"}"#);
        self.ok(r#"{"op":"define_field","file":"CUSTOMERS","name":"NAME","pos":1,"type":"text"}"#);
        self.ok(r#"{"op":"create_file","file":"CUSTOMER_CREDIT"}"#);
        self.ok(r#"{"op":"define_field","file":"CUSTOMER_CREDIT","name":"CEILING","pos":1,"type":"number(2)"}"#);
        self.ok(r#"{"op":"create_file","file":"CUSTOMER_PREFS"}"#);
        self.ok(r#"{"op":"define_field","file":"CUSTOMER_PREFS","name":"CUST","pos":1,"type":"text","unique":true}"#);
        self.ok(r#"{"op":"define_field","file":"CUSTOMER_PREFS","name":"LANGUAGE","pos":2,"type":"text"}"#);
        self.ok(r#"{"op":"create_file","file":"CUSTOMER_NOTES"}"#);
        self.ok(r#"{"op":"define_field","file":"CUSTOMER_NOTES","name":"CUST","pos":1,"type":"text"}"#);
        self.ok(r#"{"op":"define_field","file":"CUSTOMER_NOTES","name":"BODY","pos":2,"type":"text"}"#);
        self
    }

    fn set(&self) -> Json {
        self.ok(r#"{"op":"define_same_key","set":"CUST","members":[{"file":"CUSTOMERS"},{"file":"CUSTOMER_CREDIT","as":"CREDIT"},{"file":"CUSTOMER_PREFS","field":"CUST","as":"PREFS"}]}"#)
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn describe(e: &Env, visible: &dyn Fn(&str) -> bool) -> Json {
    catalog::schema::describe(&e.cat.state(), visible)
}

fn members_of(doc: &Json, set: &str) -> Vec<(String, String, String)> {
    let Some(Json::Arr(sets)) = doc.get("same_key_sets") else { panic!("no same_key_sets: {}", doc.to_text()) };
    let s = sets.iter().find(|s| s.str("name") == Some(set)).unwrap_or_else(|| panic!("no set {}: {}", set, doc.to_text()));
    let Some(Json::Arr(ms)) = s.get("members") else { panic!("no members") };
    ms.iter().map(|m| (m.str("file").unwrap().to_string(), m.str("as").unwrap().to_string(), m.str("by").unwrap().to_string())).collect()
}

#[test]
fn k1_k2_a_set_joins_files_by_id_or_by_a_unique_field_and_describe_lists_it() {
    let e = Env::new();
    e.shop();
    let r = e.set();
    assert_eq!(r.str("set"), Some("CUST"));
    let doc = describe(&e, &|_| true);
    // Q2: a member joined by its id has "by": "id"; by a field, "by": FIELD
    assert_eq!(
        members_of(&doc, "CUST"),
        vec![
            ("CUSTOMERS".to_string(), "CUSTOMERS".to_string(), "id".to_string()),
            ("CUSTOMER_CREDIT".to_string(), "CREDIT".to_string(), "id".to_string()),
            ("CUSTOMER_PREFS".to_string(), "PREFS".to_string(), "CUST".to_string()),
        ]
    );
    // the set is the catalog's: it is still there when the catalog is read again from the store
    e.cat.reload().unwrap();
    assert_eq!(members_of(&describe(&e, &|_| true), "CUST").len(), 3);
    // K3: from any member every other is reached by its name
    let st = e.cat.state();
    assert_eq!(st.same_key_reach("CUSTOMERS", "credit").unwrap().file, "CUSTOMER_CREDIT");
    assert_eq!(st.same_key_reach("CUSTOMER_CREDIT", "PREFS").unwrap().file, "CUSTOMER_PREFS");
    assert_eq!(st.same_key_reach("CUSTOMER_PREFS", "CUSTOMERS").unwrap().by, None);
    assert!(st.same_key_reach("CUSTOMERS", "CUSTOMERS").is_none(), "a file does not reach itself");
    // a caller who may not read one member is told of no set: nothing partial
    let doc = describe(&e, &|f| f != "CUSTOMER_PREFS");
    assert!(matches!(doc.get("same_key_sets"), Some(Json::Arr(a)) if a.is_empty()), "{}", doc.to_text());
}

#[test]
fn k2_a_field_that_is_not_unique_cannot_join_and_the_refusal_says_one_to_many() {
    let e = Env::new();
    e.shop();
    let m = e.err(r#"{"op":"define_same_key","set":"NOTES","members":[{"file":"CUSTOMERS"},{"file":"CUSTOMER_NOTES","field":"CUST"}]}"#);
    assert!(m.starts_with("catalog.same_key_not_unique: "), "{}", m);
    assert!(m.contains("CUST") && m.contains("CUSTOMER_NOTES") && m.contains("one-to-many"), "{}", m);
    // nothing was made
    assert!(e.cat.state().same_key.is_empty());
    // a field that does not exist, a file that does not exist, one member, the same file twice
    assert!(e.err(r#"{"op":"define_same_key","set":"X","members":[{"file":"CUSTOMERS"},{"file":"CUSTOMER_CREDIT","field":"NOPE"}]}"#).contains("NOPE"));
    assert!(e.err(r#"{"op":"define_same_key","set":"X","members":[{"file":"CUSTOMERS"},{"file":"GHOSTS"}]}"#).contains("GHOSTS"));
    assert!(e.err(r#"{"op":"define_same_key","set":"X","members":[{"file":"CUSTOMERS"}]}"#).contains("two or more"));
    assert!(e.err(r#"{"op":"define_same_key","set":"X","members":[{"file":"CUSTOMERS"},{"file":"CUSTOMERS","as":"AGAIN"}]}"#).contains("twice"));
}

#[test]
fn k3_a_member_name_may_not_clash_with_a_field_a_relationship_or_another_member() {
    let e = Env::new();
    e.shop();
    // NAME is a field of CUSTOMERS
    let m = e.err(r#"{"op":"define_same_key","set":"X","members":[{"file":"CUSTOMER_CREDIT","as":"NAME"},{"file":"CUSTOMERS"}]}"#);
    assert!(m.starts_with("catalog.name_clash: "), "{}", m);
    // a reverse name of a ref
    e.ok(r#"{"op":"create_file","file":"ORDERS"}"#);
    e.ok(r#"{"op":"define_field","file":"ORDERS","name":"CUSTOMER","pos":1,"type":"ref","ref":{"file":"CUSTOMERS","reverse":"ORDERS_PLACED"}}"#);
    let m = e.err(r#"{"op":"define_same_key","set":"X","members":[{"file":"CUSTOMER_CREDIT","as":"ORDERS_PLACED"},{"file":"CUSTOMERS"}]}"#);
    assert!(m.starts_with("catalog.name_clash: "), "{}", m);
    // two members of one name
    let m = e.err(r#"{"op":"define_same_key","set":"X","members":[{"file":"CUSTOMER_CREDIT","as":"SAME"},{"file":"CUSTOMER_PREFS","field":"CUST","as":"SAME"}]}"#);
    assert!(m.contains("SAME"), "{}", m);
    // a name that is a query word
    assert!(e.err(r#"{"op":"define_same_key","set":"X","members":[{"file":"CUSTOMER_CREDIT","as":"LIMIT"},{"file":"CUSTOMERS"}]}"#).contains("LIMIT"));
    // once a set exists, a field or a reverse name that would hide a member is refused too
    e.set();
    let m = e.err(r#"{"op":"define_field","file":"CUSTOMERS","name":"CREDIT","pos":2,"type":"text"}"#);
    assert!(m.starts_with("catalog.name_clash: "), "{}", m);
    let m = e.err(r#"{"op":"define_field","file":"ORDERS","name":"SHIP_TO","pos":2,"type":"ref","ref":{"file":"CUSTOMERS","reverse":"PREFS"}}"#);
    assert!(m.starts_with("catalog.name_clash: "), "{}", m);
}

#[test]
fn the_setting_same_key_members_bounds_a_set() {
    let e = Env::new();
    e.shop();
    e.cat.set_same_key_max(2);
    let m = e.err(r#"{"op":"define_same_key","set":"CUST","members":[{"file":"CUSTOMERS"},{"file":"CUSTOMER_CREDIT"},{"file":"CUSTOMER_PREFS","field":"CUST"}]}"#);
    assert!(m.contains("at most 2") && m.contains("same_key_members"), "{}", m);
    e.cat.set_same_key_max(3);
    e.set();
    assert_eq!(e.cat.state().same_key["CUST"].members.len(), 3);
}

#[test]
fn k5_a_joining_field_stays_and_a_member_or_the_set_can_be_dropped() {
    let e = Env::new();
    e.shop();
    e.set();
    // the joining field cannot be dropped, nor lose its uniqueness, while the set uses it
    let m = e.err(r#"{"op":"drop_field","file":"CUSTOMER_PREFS","name":"CUST"}"#);
    assert!(m.contains("same-key set CUST"), "{}", m);
    let m = e.err(r#"{"op":"alter_field","file":"CUSTOMER_PREFS","name":"CUST","unique":false}"#);
    assert!(m.contains("same-key set CUST"), "{}", m);
    // a rename follows the stable field id: the set still joins by it
    e.ok(r#"{"op":"alter_field","file":"CUSTOMER_PREFS","name":"CUST","rename":"CUSTOMER_KEY"}"#);
    assert_eq!(members_of(&describe(&e, &|_| true), "CUST")[2].2, "CUSTOMER_KEY");
    // dropping a member leaves a set of two; a set of two cannot lose one (drop the set)
    e.ok(r#"{"op":"drop_same_key_member","set":"CUST","member":"PREFS"}"#);
    assert_eq!(members_of(&describe(&e, &|_| true), "CUST").len(), 2);
    assert!(e.err(r#"{"op":"drop_same_key_member","set":"CUST","member":"CREDIT"}"#).contains("two members"));
    assert!(e.err(r#"{"op":"drop_same_key_member","set":"CUST","member":"NOPE"}"#).contains("NOPE"));
    e.ok(r#"{"op":"drop_same_key","set":"CUST"}"#);
    assert!(e.cat.state().same_key.is_empty());
    e.cat.reload().unwrap();
    assert!(e.cat.state().same_key.is_empty());
    assert!(e.err(r#"{"op":"drop_same_key","set":"CUST"}"#).contains("no same-key set"));
    // with the set gone the joining field may go
    e.ok(r#"{"op":"drop_field","file":"CUSTOMER_PREFS","name":"CUSTOMER_KEY"}"#);
}

#[test]
fn k7_a_suggestion_needs_ninety_percent_of_the_keys_to_match_and_three_distinct_values() {
    let e = Env::new();
    e.shop();
    for i in 1..=10 {
        e.write("CUSTOMERS", &format!("c{}", i), &[&format!("Cust {}", i)]);
    }
    // 9 of the 10 ids match, 10 of the 11 prefs match: both sides 90% or more
    for i in 1..=9 {
        e.write("CUSTOMER_CREDIT", &format!("c{}", i), &["100.00"]);
    }
    // a file whose keys match only half: not suggested
    for i in 1..=5 {
        e.write("CUSTOMER_NOTES", &format!("c{}", i), &["x", "y"]);
    }
    let rep = e.cat.suggest(None).unwrap();
    let hits: Vec<&catalog::suggest::SkSuggestion> = rep.same_key.iter().collect();
    assert_eq!(hits.len(), 1, "{:?}", hits);
    let mut files = hits[0].files.to_vec();
    files.sort();
    assert_eq!(files, ["CUSTOMERS".to_string(), "CUSTOMER_CREDIT".to_string()]);
    assert_eq!(hits[0].by, ["id".to_string(), "id".to_string()]);
    assert_eq!(hits[0].matched, 9);
    assert!((hits[0].rate() - 0.9).abs() < 1e-9);
    assert!(hits[0].command().starts_with("wmv catalog same-key "), "{}", hits[0].command());
    // the JSON shape: kind, files, by, match_rate, samples, command (never applied)
    let j = hits[0].to_json();
    assert_eq!(j.str("kind"), Some("same_key"));
    assert!(matches!(j.get("files"), Some(Json::Arr(a)) if a.len() == 2));
    assert!(j.get("samples").is_some() && j.get("match_rate").is_some() && j.str("command").is_some());
    assert!(e.cat.state().same_key.is_empty(), "a suggestion is never applied");
    // already a set: not suggested again
    e.ok(r#"{"op":"define_same_key","set":"CC","members":[{"file":"CUSTOMERS"},{"file":"CUSTOMER_CREDIT"}]}"#);
    assert!(e.cat.suggest(None).unwrap().same_key.is_empty());
    // fewer than three distinct values: nothing
    let e2 = Env::new();
    e2.shop();
    for i in 1..=2 {
        e2.write("CUSTOMERS", &format!("c{}", i), &["n"]);
        e2.write("CUSTOMER_CREDIT", &format!("c{}", i), &["1.00"]);
    }
    assert!(e2.cat.suggest(None).unwrap().same_key.is_empty());
}

#[test]
fn k7_a_unique_field_is_a_key_too() {
    let e = Env::new();
    e.shop();
    for i in 1..=6 {
        e.write("CUSTOMERS", &format!("c{}", i), &["n"]);
        e.write("CUSTOMER_PREFS", &format!("pref{}", i), &[&format!("c{}", i), "en"]);
    }
    let rep = e.cat.suggest(None).unwrap();
    let hit = rep.same_key.iter().find(|s| s.by.contains(&"CUST".to_string())).unwrap_or_else(|| panic!("{:?}", rep.same_key));
    assert!(hit.command().contains("CUSTOMER_PREFS.CUST"), "{}", hit.command());
}
