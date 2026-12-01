// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The program cache is keyed by the catalog version: a field marked encrypted through the
//! catalog's change path moves the version, so a program loaded before is built again after it.

use crypto::SecretKey;
use programs::deploy::Registry;
use std::path::PathBuf;
use std::sync::Arc;
use text::json;

#[test]
fn a_program_loaded_before_a_field_is_marked_encrypted_is_built_again_after_it() {
    let dir = PathBuf::from(format!("/tmp/tfmd-prog-cc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = db::Database::create(&dir.join("main"), &SecretKey::generate()).unwrap();
    let cat = db.catalog().clone();
    let op = |s: &str| cat.apply("tester", "local", &json::parse(s).unwrap()).unwrap();
    op(r#"{"op":"create_file","file":"ORDERS"}"#);
    op(r#"{"op":"define_field","file":"ORDERS","name":"NOTE","pos":1,"type":"text"}"#);

    let reg = Registry::new(cat.scope);
    let src = "subroutine greet(who)\n   print 'hello ':who\n   return\nend\n";
    reg.deploy(&db, &[("greet".to_string(), src.to_string())], "tester", "local", cat.state().version).unwrap();
    let v0 = cat.state().version;
    let before = reg.current(&db, v0).unwrap();
    assert_eq!(before.catalog_version, v0);
    assert!(Arc::ptr_eq(&before, &reg.current(&db, v0).unwrap()), "the same catalog version is the same loaded deployment");

    // marked encrypted through the catalog's change path (what the API's PATCH of a file does)
    op(r#"{"op":"encrypt_fields","file":"ORDERS","positions":[1]}"#);
    let v1 = cat.state().version;
    assert!(v1 > v0, "the version moved ({} -> {})", v0, v1);
    let after = reg.current(&db, v1).unwrap();
    assert_eq!(after.catalog_version, v1);
    assert!(!Arc::ptr_eq(&before, &after), "the program is built again against the new catalog");
    assert_eq!(after.version, before.version, "the same deployment, rebuilt");
    let _ = std::fs::remove_dir_all(&dir);
}
