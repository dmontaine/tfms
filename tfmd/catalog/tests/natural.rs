// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Natural numeric order as a field option (names table `natural-sort-names.md`, rows 6, 7, 12): `natural` on a text
//! field, its index in natural order, switching with `set_natural` (the index rebuilt, "already"), the refusal on a field
//! that is not text, `catalog show`, and the default order unchanged.

use catalog::value::FieldType;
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
        let dir = PathBuf::from(format!("/home/don/vs/nat-cat-{}-{}", std::process::id(), n));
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

    fn ks(&self, file: &str) -> u32 {
        self.cat.state().files[file].row.ks
    }

    fn write(&self, file: &str, id: &str, fields: &[&str]) {
        let mut s = self.db.session();
        s.write(self.ks(file), id.as_bytes(), fields.join("\u{1d}").as_bytes()).unwrap();
    }

    fn ids_in_index_order(&self, file: &str, field: &str) -> Vec<String> {
        use store::Reader;
        let st = self.cat.state();
        let f = st.files[file].def.as_ref().unwrap().field(field).unwrap().clone();
        self.db
            .store()
            .range(catalog::index_ks(self.ks(file), f.id), None, None, store::Direction::Forward, None)
            .unwrap()
            .into_iter()
            .map(|(k, _)| String::from_utf8(catalog::decode_index_key(&k).unwrap().1).unwrap())
            .collect()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const PARTS: [(&str, &str); 6] = [("r1", "file10"), ("r2", "file2"), ("r3", "file1"), ("r4", "file100"), ("r5", "file20"), ("r6", "File3")];

fn parts(e: &Env, extra: &str) {
    e.ok(r#"{"op":"create_file","file":"PARTS"}"#);
    e.ok(&format!(r#"{{"op":"define_field","file":"PARTS","name":"CODE","pos":1,"type":"text","indexed":true{}}}"#, extra));
    for (id, v) in PARTS {
        e.write("PARTS", id, &[v]);
    }
}

#[test]
fn a_natural_field_indexes_in_natural_order() {
    let e = Env::new();
    parts(&e, r#","natural":true"#);
    assert_eq!(e.ids_in_index_order("PARTS", "CODE"), ["r3", "r2", "r6", "r1", "r5", "r4"], "file1, file2, File3, file10, file20, file100");
    assert!(e.cat.verify_indexes("PARTS").unwrap().is_empty());
}

#[test]
fn the_default_order_is_unchanged() {
    let e = Env::new();
    parts(&e, "");
    // today's order: the collation, so file10 before file2
    assert_eq!(e.ids_in_index_order("PARTS", "CODE"), ["r3", "r1", "r4", "r2", "r5", "r6"], "file1, file10, file100, file2, file20, File3");
    let st = e.cat.state();
    let f = st.files["PARTS"].def.as_ref().unwrap().field("CODE").unwrap();
    assert!(!f.natural);
    for (_, v) in PARTS {
        assert_eq!(f.key(v), Some(catalog::value::text_sortkey(v, false)), "a field without natural keeps its collation key");
        assert_eq!(f.ty.key_n(v, false, false), f.ty.key(v, false));
    }
    let shown = catalog::schema::describe(&st, &|_| true).to_text();
    assert!(shown.contains(r#""natural":false"#), "{}", shown);
}

#[test]
fn switching_rebuilds_the_index_and_says_so_and_verifies() {
    let e = Env::new();
    parts(&e, "");
    let r = e.ok(r#"{"op":"set_natural","file":"PARTS","field":"CODE","natural":true}"#);
    assert_eq!((r.get_bool("natural"), r.get_bool("rebuilt"), r.get_bool("already")), (true, true, false), "{}", r.to_text());
    assert_eq!(e.ids_in_index_order("PARTS", "CODE"), ["r3", "r2", "r6", "r1", "r5", "r4"]);
    assert!(e.cat.verify_indexes("PARTS").unwrap().is_empty());
    let shown = catalog::schema::describe(&e.cat.state(), &|_| true).to_text();
    assert!(shown.contains(r#""natural":true"#), "{}", shown);
    // the state it is in: already, nothing rebuilt
    let r = e.ok(r#"{"op":"set_natural","file":"PARTS","field":"CODE","natural":true}"#);
    assert_eq!((r.get_bool("already"), r.get_bool("rebuilt")), (true, false));
    // and back
    let r = e.ok(r#"{"op":"set_natural","file":"PARTS","field":"CODE","natural":false}"#);
    assert_eq!((r.get_bool("natural"), r.get_bool("rebuilt")), (false, true));
    assert_eq!(e.ids_in_index_order("PARTS", "CODE"), ["r3", "r1", "r4", "r2", "r5", "r6"]);
    assert!(e.cat.verify_indexes("PARTS").unwrap().is_empty());
    // a change that did not touch the field leaves the index as it is (alter_field with natural, then verify again)
    e.ok(r#"{"op":"alter_field","file":"PARTS","name":"CODE","natural":true}"#);
    assert_eq!(e.ids_in_index_order("PARTS", "CODE"), ["r3", "r2", "r6", "r1", "r5", "r4"]);
    assert!(e.cat.verify_indexes("PARTS").unwrap().is_empty());
}

#[test]
fn a_field_with_no_index_is_switched_with_nothing_to_rebuild() {
    let e = Env::new();
    e.ok(r#"{"op":"create_file","file":"T"}"#);
    e.ok(r#"{"op":"define_field","file":"T","name":"CODE","pos":1,"type":"text"}"#);
    let r = e.ok(r#"{"op":"set_natural","file":"T","field":"CODE","natural":true}"#);
    assert_eq!((r.get_bool("natural"), r.get_bool("rebuilt")), (true, false));
}

#[test]
fn natural_is_refused_on_a_field_that_is_not_text_naming_the_field_and_its_type() {
    let e = Env::new();
    e.ok(r#"{"op":"create_file","file":"T"}"#);
    for (n, ty) in [("QTY", "number"), ("DUE", "date"), ("N2", "number(2)"), ("FLAG", "boolean")] {
        let pos = 1 + ["QTY", "DUE", "N2", "FLAG"].iter().position(|x| *x == n).unwrap();
        // at definition
        let err = e.op(&format!(r#"{{"op":"define_field","file":"T","name":"{}","pos":{},"type":"{}","natural":true}}"#, n, pos, ty)).unwrap_err();
        assert!(matches!(err, catalog::Error::NaturalNotText(_)), "{:?}", err);
        let m = err.to_string();
        assert!(m.contains("catalog.natural_not_text") && m.contains(n) && m.contains(ty), "{}", m);
        // defined without it, then switched
        e.ok(&format!(r#"{{"op":"define_field","file":"T","name":"{}","pos":{},"type":"{}"}}"#, n, pos, ty));
        let err = e.op(&format!(r#"{{"op":"set_natural","file":"T","field":"{}","natural":true}}"#, n)).unwrap_err();
        assert!(matches!(err, catalog::Error::NaturalNotText(_)), "{:?}", err);
        assert!(err.to_string().contains(n) && err.to_string().contains(ty), "{}", err);
        let err = e.op(&format!(r#"{{"op":"alter_field","file":"T","name":"{}","natural":true}}"#, n)).unwrap_err();
        assert!(matches!(err, catalog::Error::NaturalNotText(_)), "{:?}", err);
    }
    // a field with no type given is text (a text field), and "off" on a non-text field is "already"
    let r = e.ok(r#"{"op":"set_natural","file":"T","field":"QTY","natural":false}"#);
    assert_eq!(r.get_bool("already"), true);
    // a text field made natural stops being natural when it is retyped to a number
    e.ok(r#"{"op":"define_field","file":"T","name":"TXT","pos":9,"type":"text","indexed":true,"natural":true}"#);
    e.ok(r#"{"op":"retype_field","file":"T","name":"TXT","type":"text","apply":true}"#);
    assert!(e.cat.state().files["T"].def.as_ref().unwrap().field("TXT").unwrap().natural);
    e.ok(r#"{"op":"retype_field","file":"T","name":"TXT","type":"number","apply":true}"#);
    assert!(!e.cat.state().files["T"].def.as_ref().unwrap().field("TXT").unwrap().natural);
    assert!(e.cat.verify_indexes("T").unwrap().is_empty());
}

#[test]
fn natural_is_kept_when_the_database_is_opened_again() {
    let dir = PathBuf::from(format!("/home/don/vs/nat-cat-open-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let base = dir.join("t");
    let master = SecretKey::generate();
    {
        let db = db::Database::create(&base, &master).unwrap();
        for j in [
            r#"{"op":"create_file","file":"PARTS"}"#,
            r#"{"op":"define_field","file":"PARTS","name":"CODE","pos":1,"type":"text","indexed":true,"natural":true}"#,
        ] {
            db.catalog().apply("tester", "local", &json::parse(j).unwrap()).unwrap();
        }
        let ks = db.catalog().state().files["PARTS"].row.ks;
        let mut s = db.session();
        for (id, v) in PARTS {
            s.write(ks, id.as_bytes(), v.as_bytes()).unwrap();
        }
    }
    let db = db::Database::open(&base, &master).unwrap();
    let st = db.catalog().state();
    assert!(st.files["PARTS"].def.as_ref().unwrap().field("CODE").unwrap().natural);
    drop(st);
    assert!(db.catalog().verify_indexes("PARTS").unwrap().is_empty());
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn only_a_text_field_has_a_natural_key() {
    // the key of any other type ignores natural
    for (ty, v) in [(FieldType::Number(None), "12.5"), (FieldType::Date, "20260101"), (FieldType::Integer, "7")] {
        assert_eq!(ty.key_n(v, false, true), ty.key(v, false));
    }
    assert_ne!(FieldType::Text.key_n("file10", false, true), FieldType::Text.key_n("file10", false, false));
    assert!(FieldType::Text.key_n("file2", false, true) < FieldType::Text.key_n("file10", false, true));
    assert!(FieldType::Text.key_n("file10", false, false) < FieldType::Text.key_n("file2", false, false));
}

trait B {
    fn get_bool(&self, k: &str) -> bool;
}
impl B for Json {
    fn get_bool(&self, k: &str) -> bool {
        match self {
            Json::Obj(m) => m.iter().find(|(n, _)| n == k).map_or(false, |(_, v)| matches!(v, Json::Bool(true))),
            _ => false,
        }
    }
}
