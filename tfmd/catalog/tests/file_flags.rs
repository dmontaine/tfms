// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A file's description changes only through the catalog's change path: a file made with its
//! `sensitive` flag and encrypted fields, `set_sensitive` and `encrypt_fields`.  Each moves
//! `catalog.version`, and a database opened afresh reads the change.

use crypto::SecretKey;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use text::json::{self, Json};

static N: AtomicU32 = AtomicU32::new(0);

struct Env {
    dir: PathBuf,
    master: SecretKey,
}

impl Env {
    fn new() -> Env {
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir = PathBuf::from(format!("/tmp/tfmd-flags-{}-{}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Env { dir, master: SecretKey::generate() }
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn op(db: &db::Database, j: &str) -> Result<Json, String> {
    db.catalog().apply("tester", "local", &json::parse(j).unwrap()).map_err(|e| e.to_string())
}

fn version(db: &db::Database) -> u64 {
    db.catalog().state().version
}

#[test]
fn every_change_of_a_files_description_moves_the_catalog_version_and_a_fresh_open_sees_it() {
    let e = Env::new();
    let base = e.dir.join("t");
    let db = db::Database::create(&base, &e.master).unwrap();
    let v0 = version(&db);
    op(&db, r#"{"op":"create_file","file":"ORDERS","sensitive":true,"encrypted":[3]}"#).unwrap();
    let v1 = version(&db);
    assert!(v1 > v0, "creating a file moves the version ({} -> {})", v0, v1);
    let row = db.catalog().state().files["ORDERS"].row.clone();
    assert!((row.sensitive, row.encrypted.clone()) == (true, vec![3]), "{:?}", row);
    assert!(db.catalog().state().files["ORDERS"].def.is_some(), "the file has its description record too");

    op(&db, r#"{"op":"encrypt_fields","file":"ORDERS","positions":[2,3]}"#).unwrap();
    let v2 = version(&db);
    assert!(v2 > v1, "marking fields encrypted moves the version ({} -> {})", v1, v2);
    assert_eq!(db.catalog().state().files["ORDERS"].row.encrypted, vec![2, 3], "added to the ones there");

    op(&db, r#"{"op":"set_sensitive","file":"ORDERS","sensitive":false}"#).unwrap();
    let v3 = version(&db);
    assert!(v3 > v2, "{} -> {}", v2, v3);
    assert!(!db.catalog().state().files["ORDERS"].row.sensitive);

    // refused changes move nothing
    assert!(op(&db, r#"{"op":"encrypt_fields","file":"ORDERS","positions":[]}"#).is_err());
    assert!(op(&db, r#"{"op":"encrypt_fields","file":"ORDERS","positions":[0]}"#).is_err());
    assert!(op(&db, r#"{"op":"set_sensitive","file":"NOPE","sensitive":true}"#).is_err());
    assert_eq!(version(&db), v3);

    // a fresh open of the database reads the same description and the same version
    drop(db);
    let db = db::Database::open(&base, &e.master).unwrap();
    assert_eq!(version(&db), v3);
    let row = db.catalog().state().files["ORDERS"].row.clone();
    assert!((row.sensitive, row.encrypted.clone()) == (false, vec![2, 3]), "{:?}", row);
}
