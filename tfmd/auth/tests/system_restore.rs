// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Backups stage 3, the system database (design 3a, 8a S5): its restore is a difference in security terms, and the swap
//! keeps what is tighter in the live system - a token revoked there, a person locked there, a live password, a setting
//! that the restore would loosen - and brings back only what is not there.

use auth::jx::Get;
use auth::restores::{RestoreRequest, TargetText};
use auth::{Config, Grant, Level, State, System};
use crypto::SecretKey;
use std::path::PathBuf;
use text::json::Json;

fn cfg() -> Config {
    Config { moderate_hash: false, ..Config::default() }
}

fn scratch(tag: &str) -> PathBuf {
    let d = PathBuf::from(format!("/tmp/tfmd-sysr-{}-{}", tag, std::process::id()));
    let _ = db::backup::make::remove_tree(&d);
    d
}

fn list(j: &Json, k: &str) -> Vec<Json> {
    match j.get(k) {
        Some(Json::Arr(a)) => a.clone(),
        _ => panic!("no list {} in {}", k, j.to_text()),
    }
}

#[test]
fn the_system_swap_keeps_what_is_tighter_in_the_live_system_and_the_difference_says_what_it_would_have_changed() {
    let dir = scratch("keep");
    let master = SecretKey::generate();
    let sys = System::create(&dir, &master, cfg()).unwrap();
    db::Database::create(&dir.join("main"), &master).unwrap();
    sys.add_user("boss", "", "boss-pw-correct-horse", true, false, "t").unwrap();
    sys.add_user("ann", "", "ann-pw-correct-horse", false, false, "t").unwrap();
    sys.add_user("bob", "", "bob-pw-correct-horse", false, false, "t").unwrap();
    sys.set_grant("ann", "main", Some(Grant::new(Level::Developer)), "t").unwrap();
    sys.set_db_setting("main", "api_enabled", "true", "t", "local").unwrap();
    sys.set_db_setting("main", "ai_enabled", "true", "t", "local").unwrap();
    sys.set_api("ann", true, "t").unwrap();
    let (tok, _) = sys.create_token("ann", "main", Level::Developer, &[], "ci", 0, "t", "local").unwrap();
    let made = sys.backup_one("system", "t", "local").unwrap();
    // afterwards, in the live system: the token is revoked, bob is locked, ann's password changes, a setting is tightened,
    // and a person is added
    sys.revoke_token(&tok.id, "t", "local").unwrap();
    sys.set_locked("bob", true, "t").unwrap();
    sys.set_password("ann", "ann-new-password-correct", false, "t").unwrap();
    sys.set_system_setting("elevate_window_seconds", "600", "t", "local").unwrap();
    sys.add_user("late", "", "late-pw-correct-horse", false, false, "t").unwrap();
    let live_hash_of_ann = sys.user("ann").unwrap().unwrap().hash;

    // the prepare answers the difference: nothing returns that the live system lacks, and what is kept is counted
    let r = RestoreRequest { db: "system", target: TargetText::Backup(made.stamp.clone()), as_name: None, from: None };
    let p = sys.restore_prepare(&r, "t", "local").unwrap();
    let d = p.get("security_difference").unwrap();
    assert!(list(d, "people").is_empty(), "{}", d.to_text());
    assert!(list(d, "tokens").is_empty(), "{}", d.to_text());
    let kept = d.get("kept_live").unwrap();
    assert_eq!((kept.num("tokens_revoked"), kept.num("people_disabled")), (Some(1), Some(1)), "{}", d.to_text());
    assert!(kept.num("passwords").unwrap() >= 3 && kept.num("second_factors").is_some());
    let loosened = list(d, "settings");
    assert_eq!(loosened.len(), 1, "{}", d.to_text());
    assert_eq!((loosened[0].str("name"), loosened[0].str("live"), loosened[0].str("restored")), (Some("elevate_window_seconds"), Some("600"), Some("900")));
    let id = p.str("restore_id").unwrap().to_string();

    // the swap (the server is not running: the system database is this System's own)
    let s = sys.restore_swap_system(&id, "t", "local").unwrap();
    assert_eq!((s.str("state"), s.num("line").or_else(|| s.get("line").and_then(|l| l.num("number")))), (Some("swapped"), Some(1)));
    drop(sys);
    let sys = System::open(&dir, &master, cfg()).unwrap();
    // revoked stays revoked, locked stays locked, the live password stays, the tighter setting stays
    assert!(sys.tokens().unwrap().iter().find(|t| t.id == tok.id).unwrap().revoked);
    assert_eq!(sys.user("bob").unwrap().unwrap().state, State::Locked);
    assert_eq!(sys.user("ann").unwrap().unwrap().hash, live_hash_of_ann);
    assert_eq!(sys.system_value("elevate_window_seconds").as_u64(), Some(600));
    // a person the restore did not know is still there, and the audit chain of the system database verifies
    assert!(sys.user("late").unwrap().is_some());
    assert!(sys.journals().audit.verify().is_ok());
    assert!(sys.journals().audit.entries(0, 5000).unwrap().iter().any(|(_, e)| String::from_utf8_lossy(e.after.as_deref().unwrap_or_default()).contains("backup.restore_swapped")));
    // the copy is never an option for the system database, and its folder of kept data is there
    let r2 = RestoreRequest { db: "system", target: TargetText::Latest, as_name: Some("second"), from: None };
    assert!(sys.restore_prepare(&r2, "t", "local").is_err());
    assert!(std::fs::read_dir(&dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("system.before-restore-")));
    drop(sys);
    let _ = db::backup::make::remove_tree(&dir);
}
