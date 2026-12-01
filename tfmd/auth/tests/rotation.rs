// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Master-key rotation R1 as the system runs it (`cleanroom/shared/key-rotation-names.md` sections 9-11, `recovery-k2-names.md` K19-K21):
//! a routine rotation keeps the kit and every older backup stays readable; `--new-kit` voids the old kit and makes the older backups
//! `needs kit`; an interrupted rotation is abandoned before any key file names the new key and finished after; every key file always
//! opens with one of the two masters; a generation number is never reused.

use auth::rotation::{self, Driven};
use auth::{Config, System};
use crypto::SecretKey;
use db::backup::list::State;
use db::keyfile;
use std::path::{Path, PathBuf};

fn cfg() -> Config {
    Config { moderate_hash: false, ..Config::default() }
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("tfmd-rot-{}-{}", tag, std::process::id()));
    let _ = db::backup::make::remove_tree(&d);
    d
}

/// An installation: the system database and a database `main` with a record, one sealed backup of each (so the kit's secret exists).
fn installation(tag: &str) -> (System, PathBuf, SecretKey) {
    let dir = scratch(tag);
    let m1 = SecretKey::generate();
    let sys = System::create(&dir, &m1, cfg()).unwrap();
    let main = db::Database::create(&dir.join("main"), &m1).unwrap();
    let mut s = main.session();
    s.write(store::ks::FILES, b"CRM", &catalog::filerec::bare("CRM", 40)).unwrap();
    s.write(40, b"r1", b"x").unwrap();
    drop(s);
    drop(main);
    sys.backup_one("main", "t", "local").unwrap();
    sys.backup_one("system", "t", "local").unwrap();
    (sys, dir, m1)
}

fn begin(sys: &System, new: &SecretKey, new_kit: Option<(String, u32)>) {
    sys.rotation_begin("routine", sys.rotation_next_generation(), &rotation::id_text(new), new_kit, "t", "local").unwrap();
}

fn headers(dir: &Path) -> Vec<(String, u32, [u8; 16])> {
    let mut v: Vec<_> = rotation::scan_key_files(dir).into_iter().filter(|k| k.live).map(|k| (k.name, k.gen, k.fp)).collect();
    v.sort();
    v
}

fn all_under(dir: &Path, m: &SecretKey, gen: u32) -> bool {
    let h = headers(dir);
    !h.is_empty() && h.iter().all(|(_, g, fp)| *g == gen && *fp == keyfile::fingerprint(m))
}

fn finish(dir: &Path, sys: System, opened: SecretKey, masters: &[SecretKey]) -> (System, SecretKey) {
    match rotation::drive(dir, sys, opened, masters, &cfg()).unwrap() {
        Driven::Moved(s, k) => (s, k),
        Driven::Idle(..) => panic!("nothing moved"),
        Driven::Abandoned(..) => panic!("abandoned"),
    }
}

#[test]
fn a_routine_rotation_re_seals_every_key_file_keeps_the_kit_and_leaves_no_backup_needing_a_kit() {
    let (sys, dir, m1) = installation("routine");
    let old_stamp = sys.backup_entries(Some("main"))[0].stamp.clone();
    let kit_before = sys.kit_current_id().expect("a kit exists after a sealed backup");
    let m2 = SecretKey::generate();
    begin(&sys, &m2, None);
    assert!(sys.rotation_busy(), "from the start no key file is written");
    assert!(sys.backup_one("main", "t", "local").is_err_and(|e| e.message.contains("rotation")), "a backup is `backup.busy` while it starts");
    let (sys, key) = finish(&dir, sys, m1.clone(), &[m1.clone(), m2.clone()]);
    assert!(!sys.rotation_busy());
    assert!(crypto::ct_eq(key.as_bytes(), m2.as_bytes()));
    assert!(all_under(&dir, &m2, 2), "every key file names generation 2 and the new fingerprint: {:?}", headers(&dir).iter().map(|h| (h.0.clone(), h.1)).collect::<Vec<_>>());
    assert!(keyfile::read_v2(&db::Paths::of(&dir.join("main")), &m1).is_err(), "the old master opens no key file");
    for n in ["main", "system"] {
        assert!(!keyfile::prev_path(&db::Paths::of(&dir.join(n))).exists(), "no .key.prev after a finish");
    }
    let r = sys.rotations().into_iter().next_back().unwrap();
    assert_eq!((r.state.as_str(), r.from, r.to), ("removing", 1, 2), "waits for the command line to remove the old key");
    assert_eq!(r.backups.len(), 2, "a verified backup of each database ends it");
    assert_eq!(sys.kit_current_id().as_deref(), Some(kit_before.as_str()), "the kit is kept");
    // K19: the same paper opens the new lock; the old backup carries its own lock under the same K and is not `needs kit`
    let lock = std::fs::read(dir.join("recovery.lock")).unwrap();
    let h = db::recovery::read_lock(&lock).unwrap();
    assert_eq!(h.master_gen, 2);
    let old = sys.backup_entries(Some("main")).into_iter().find(|e| e.stamp == old_stamp).unwrap();
    assert_eq!(old.state, State::Verified, "a backup made before a routine rotation is read through its own lock");
    assert_eq!(old.manifest.master_gen, 1);
    assert!(sys.backup_entries(None).iter().all(|e| !matches!(e.state, State::NeedsKit(_))));
    sys.rotation_finish("t", "local").unwrap();
    assert!(sys.rotation_active().is_none());
    assert_eq!(sys.key_status_json().get_member("retired"), "[]");
    // a restore of the older backup needs no paper
    let st = sys.key_status_json();
    assert_eq!(st.get_member("master"), format!("{{\"generation\":2,\"key_id\":\"{}\",\"made_at\":{}}}", rotation::id_text(&m2), st.get_member_at("master", "made_at")));
    let _ = db::backup::make::remove_tree(&dir);
}

trait Peek {
    fn get_member(&self, k: &str) -> String;
    fn get_member_at(&self, k: &str, k2: &str) -> String;
}

impl Peek for text::json::Json {
    fn get_member(&self, k: &str) -> String {
        match self {
            text::json::Json::Obj(o) => o.iter().find(|(n, _)| n == k).map(|(_, v)| v.to_text()).unwrap_or_default(),
            _ => String::new(),
        }
    }
    fn get_member_at(&self, k: &str, k2: &str) -> String {
        match self {
            text::json::Json::Obj(o) => o.iter().find(|(n, _)| n == k).map(|(_, v)| v.get_member(k2)).unwrap_or_default(),
            _ => String::new(),
        }
    }
}

#[test]
fn a_read_only_before_restore_folder_is_re_sealed_and_gets_its_modes_back_and_each_database_audits_its_wrap() {
    use std::os::unix::fs::PermissionsExt;
    let (sys, dir, m1) = installation("readonly");
    let paths = db::Paths::of(&dir.join("main"));
    let key = keyfile::read_v2(&paths, &m1).unwrap();
    let head_before = journal::audit::AuditJournal::open(&paths.audit, key.db_key.key()).unwrap().head();
    // as a swap leaves it: the folder 0500, its key file 0400
    let ro = dir.join("main.before-restore-20260101-000000");
    std::fs::create_dir(&ro).unwrap();
    std::fs::copy(&paths.key, ro.join("main.key")).unwrap();
    std::fs::set_permissions(ro.join("main.key"), std::fs::Permissions::from_mode(0o400)).unwrap();
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o500)).unwrap();
    let m2 = SecretKey::generate();
    begin(&sys, &m2, None);
    let (_sys, _) = finish(&dir, sys, m1.clone(), &[m1.clone(), m2.clone()]);
    let b = std::fs::read(ro.join("main.key")).unwrap();
    assert_eq!(keyfile::header_of(&b).unwrap().2, keyfile::fingerprint(&m2), "the read-only copy is re-sealed too");
    assert_eq!(std::fs::metadata(&ro).unwrap().permissions().mode() & 0o777, 0o500);
    assert_eq!(std::fs::metadata(ro.join("main.key")).unwrap().permissions().mode() & 0o777, 0o400);
    assert!(!ro.join("main.key.prev").exists());
    let key2 = keyfile::read_v2(&paths, &m2).unwrap();
    let head_after = journal::audit::AuditJournal::open(&paths.audit, key2.db_key.key()).unwrap().head();
    assert_ne!(head_before, head_after, "`key.wrapped` is in the database's own audit");
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o700)).unwrap();
    let _ = db::backup::make::remove_tree(&dir);
}

#[test]
fn a_rotation_whose_new_key_is_lost_before_any_key_file_names_it_is_abandoned_and_its_number_is_never_reused() {
    let (sys, dir, m1) = installation("abandon");
    let m2 = SecretKey::generate();
    begin(&sys, &m2, None);
    match rotation::drive(&dir, sys, m1.clone(), &[m1.clone()], &cfg()).unwrap() {
        Driven::Abandoned(sys, _) => {
            assert!(sys.rotation_active().is_none());
            assert_eq!(sys.rotations().last().unwrap().state, "abandoned");
            assert!(all_under(&dir, &m1, 1), "nothing was wrapped");
            assert_eq!(sys.rotation_next_generation(), 3, "generation 2 was used by the abandoned rotation: the next try is 3");
        }
        _ => panic!("expected the rotation to be abandoned"),
    }
    let _ = db::backup::make::remove_tree(&dir);
}

#[test]
fn a_rotation_killed_between_two_key_files_is_finished_by_the_next_start_and_every_file_opens_with_one_of_the_two_masters() {
    let (sys, dir, m1) = installation("between");
    let m2 = SecretKey::generate();
    begin(&sys, &m2, None);
    // killed after `main`'s key file was re-sealed, before the system database's
    keyfile::rewrap(&db::Paths::of(&dir.join("main")), &m1, &m2, 2).unwrap();
    for n in ["main", "system"] {
        let p = db::Paths::of(&dir.join(n));
        assert!(keyfile::read_v2(&p, &m1).is_ok() ^ keyfile::read_v2(&p, &m2).is_ok(), "{} opens with exactly one of the two masters", n);
    }
    drop(sys);
    db::share::forget_dir(&dir);
    let sys = System::open(&dir, &m1, cfg()).unwrap();
    let (sys, _) = finish(&dir, sys, m1.clone(), &[m1.clone(), m2.clone()]);
    assert!(all_under(&dir, &m2, 2));
    assert_eq!(sys.rotations().last().unwrap().to, 2);
    let _ = db::backup::make::remove_tree(&dir);
}

#[test]
fn a_rotation_killed_after_the_system_key_file_changed_goes_forward_never_back() {
    let (sys, dir, m1) = installation("system");
    let m2 = SecretKey::generate();
    begin(&sys, &m2, None);
    for n in ["main", "system"] {
        keyfile::rewrap(&db::Paths::of(&dir.join(n)), &m1, &m2, 2).unwrap();
    }
    drop(sys);
    db::share::forget_dir(&dir);
    // the master that opens `system.key` is the one its header names: the new one, with the old still loadable
    let sys = System::open(&dir, &m2, cfg()).unwrap();
    assert_eq!(sys.rotation_active().unwrap().state, "starting");
    let (sys, key) = finish(&dir, sys, m2.clone(), &[m1.clone(), m2.clone()]);
    assert!(crypto::ct_eq(key.as_bytes(), m2.as_bytes()));
    assert!(all_under(&dir, &m2, 2));
    assert_eq!(sys.rotations().last().unwrap().state, "removing");
    let _ = db::backup::make::remove_tree(&dir);
}

#[test]
fn a_rotation_killed_while_the_old_key_waits_to_be_removed_is_finished_when_only_the_new_key_is_left() {
    let (sys, dir, m1) = installation("removing");
    let m2 = SecretKey::generate();
    begin(&sys, &m2, None);
    let (sys, key) = finish(&dir, sys, m1.clone(), &[m1.clone(), m2.clone()]);
    assert_eq!(sys.rotations().last().unwrap().state, "removing");
    drop(sys);
    db::share::forget_dir(&dir);
    // the start after the kill: the old key is gone (the command line was killed after it took it away)
    let sys = System::open(&dir, &key, cfg()).unwrap();
    match rotation::drive(&dir, sys, key.clone(), &[key.clone()], &cfg()).unwrap() {
        Driven::Moved(sys, _) => {
            assert!(sys.rotation_active().is_none());
            assert_eq!(sys.rotations().last().unwrap().state, "finished");
            assert_eq!(sys.key_status_json().get_member_at("master", "generation"), "2");
        }
        _ => panic!("the rotation should finish"),
    }
    assert!(all_under(&dir, &m2, 2));
    let _ = db::backup::make::remove_tree(&dir);
}

#[test]
fn a_new_kit_voids_the_old_one_and_makes_the_older_backups_need_it() {
    let (sys, dir, m1) = installation("newkit");
    let old_kit = sys.recovery_current().unwrap();
    let old_stamp = sys.backup_entries(Some("main"))[0].stamp.clone();
    let fresh = sys.recovery_prepare_new().unwrap();
    assert_ne!(fresh.kit_id, old_kit.kit_id);
    assert_eq!(fresh.kit_no, old_kit.kit_no + 1);
    assert_eq!(sys.kit_current_id().as_deref(), Some(old_kit.kit_id.as_str()), "the new secret waits: the old kit is the kit in use until the finish");
    let m2 = SecretKey::generate();
    begin(&sys, &m2, Some((fresh.kit_id.clone(), fresh.kit_no)));
    let (sys, _) = finish(&dir, sys, m1.clone(), &[m1.clone(), m2.clone()]);
    assert_eq!(sys.kit_current_id().as_deref(), Some(fresh.kit_id.as_str()));
    let e = sys.backup_entries(Some("main")).into_iter().find(|e| e.stamp == old_stamp).unwrap();
    assert_eq!(e.state, State::NeedsKit(old_kit.kit_no), "the older backup needs the old kit");
    let lock = std::fs::read(dir.join("recovery.lock")).unwrap();
    let h = db::recovery::read_lock(&lock).unwrap();
    assert_eq!((h.kit_id_text(), h.kit_no, h.master_gen), (fresh.kit_id.clone(), fresh.kit_no, 2), "the new lock is the new kit's, for the new master");
    let retired = sys.key_status_json().get_member("retired");
    assert!(retired.contains(&old_kit.kit_id) && retired.contains("void_since"), "{}", retired);
    assert!(sys.recovery_record(&old_kit.kit_id).unwrap().sealed.is_empty(), "the void kit's secret and K are removed");
    let newest = sys.backup_entries(Some("main")).into_iter().find(|e| e.state == State::Verified).expect("a verified backup of the new kit at the finish");
    assert_eq!(newest.manifest.master_gen, 2);
    assert_eq!(newest.manifest.recovery.as_ref().unwrap().kit_id, fresh.kit_id);
    let _ = db::backup::make::remove_tree(&dir);
}
