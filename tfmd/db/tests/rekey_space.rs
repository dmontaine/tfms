// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The space refusal of a rekey (key-rotation-names.md s15 "Space"): too little free space is refused naming the bytes needed and free,
//! and nothing is made - no next slot, no `.next` file, no intent.  Its own test program: `TFMD_BACKUP_FREE_BYTES` is a process-wide
//! variable and would lower what every other test of a program sees.

use crypto::SecretKey;
use db::backup::{Kind, FREE_BYTES_ENV};

#[test]
fn too_little_space_is_refused_naming_the_bytes_and_nothing_is_made() {
    let dir = std::path::PathBuf::from(format!("/home/don/vs/r2a-space-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let master = SecretKey::generate();
    let db = db::Database::create(&dir.join("main"), &master).unwrap();
    std::env::set_var(FREE_BYTES_ENV, "1000");
    let err = db::rekey::rekey_files(&db, &master).err().expect("refused");
    std::env::remove_var(FREE_BYTES_ENV);
    match err.kind {
        Kind::Space { needed, free } => {
            assert_eq!(free, 1000);
            assert!(needed > free);
            assert!(err.message.contains(&needed.to_string()) && err.message.contains("1000"), "{}", err.message);
        }
        other => panic!("{:?}: {}", other, err.message),
    }
    assert_eq!(db.generations(), (1, 1, 1));
    assert!(db::keyfile::read_v2(db.paths(), &master).unwrap().db_key.next.is_none(), "no next slot was written");
    let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !n.ends_with("-wal") && !n.ends_with("-shm")).collect();
    names.sort();
    assert_eq!(names, ["main.audit", "main.key", "main.lock", "main.tfmd", "main.wal-archive"]);
    // with the space back the same call goes through
    assert!(db::rekey::rekey_files(&db, &master).is_ok());
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}
