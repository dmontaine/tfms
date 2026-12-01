// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The space a rekey needs includes the archive growth of phase 2 (key-rotation-names.md s15 "Space", rotation step R2a fix round 1, item 2):
//! one frame per record that holds an encrypted value, estimated from the records' stored size plus a fixed overhead per frame.  The free
//! space is lowered through the call's own `free_hook` (not the process-wide variable, which `rekey_space.rs` owns).

use crypto::SecretKey;
use db::backup::{Kind, FREE_MARGIN_BYTES};

fn scratch(tag: &str) -> std::path::PathBuf {
    let d = std::path::PathBuf::from(format!("/home/don/vs/r2a-growth-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A database with one file whose second field is encrypted, holding `n` records (`n` may be 0).
fn sample(dir: &std::path::Path, master: &SecretKey, n: usize) -> db::Database {
    let main = db::Database::create(&dir.join("main"), master).unwrap();
    for op in [
        r#"{"op":"create_file","file":"ORDERS"}"#,
        r#"{"op":"define_field","file":"ORDERS","name":"CUST","pos":1,"type":"text"}"#,
        r#"{"op":"define_field","file":"ORDERS","name":"SECRET","pos":2,"type":"text","encrypted":true}"#,
    ] {
        main.catalog().apply("tester", "local", &text::json::parse(op).unwrap()).unwrap();
    }
    let st = main.catalog().state();
    let row = &st.files["ORDERS"].row;
    let fid = row.key_fid(2);
    for i in 0..n {
        let id = format!("A{:04}", i);
        let sealed = main.crypt().seal_field_value(&row.id, fid, id.as_bytes(), format!("secret value {}", i).as_bytes());
        let data = catalog::rec::set_field(&catalog::rec::set_field(b"", 1, format!("C{}", i).as_bytes()), 2, &sealed);
        main.session().write(row.ks, id.as_bytes(), &data).unwrap();
    }
    main
}

#[test]
fn the_space_needed_adds_one_archive_frame_per_record_with_an_encrypted_value() {
    let dir = scratch("n");
    let master = SecretKey::generate();
    let empty = sample(&dir, &master, 0);
    assert_eq!(db::rekey::phase2_archive_growth(&empty).unwrap(), 0, "no encrypted value, no growth");
    let base = db::rekey::space_needed(&empty).unwrap();
    assert!(base >= FREE_MARGIN_BYTES);
    drop(empty);
    let _ = std::fs::remove_dir_all(&dir);

    let dir = scratch("y");
    let db = sample(&dir, &master, 40);
    let growth = db::rekey::phase2_archive_growth(&db).unwrap();
    // one frame for each of the 40 records: at least the record's own bytes and the frame overhead
    assert!(growth >= 40 * 256, "growth {} for 40 records", growth);
    let needed = db::rekey::space_needed(&db).unwrap();
    assert!(needed >= growth + FREE_MARGIN_BYTES, "needed {} holds the growth {} and the margin", needed, growth);
    // the files' own part plus the margin are what the space was before; the growth is what is added
    let without = needed - growth;
    assert!(without >= FREE_MARGIN_BYTES);
    // just short of the whole is refused, naming what is needed and free; the whole is enough
    let err = db::rekey::check_space(&db, Some(needed - 1)).err().expect("refused");
    match err.kind {
        Kind::Space { needed: n, free } => assert_eq!((n, free), (needed, needed - 1)),
        other => panic!("{:?}: {}", other, err.message),
    }
    assert!(err.message.contains(&needed.to_string()) && err.message.contains(&(needed - 1).to_string()), "{}", err.message);
    // a free space that would have covered the files and the margin alone (the old rule) does not cover the growth
    let err = db::rekey::check_space(&db, Some(without)).err().expect("the growth is not covered");
    assert!(matches!(err.kind, Kind::Space { .. }));
    assert!(db::rekey::check_space(&db, Some(needed)).is_ok());
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}
