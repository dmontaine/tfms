// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Backups stage 4 as the system runs them: the drill's entry in the system audit and `last_drill` read back from it, the
//! health entries, the weekly schedule document and run, the setting that switches it off, and prune's hold while a failed
//! drill stands (names table row 88).

use auth::jx::Get;
use auth::{Config, System};
use crypto::SecretKey;
use db::backup::drill::Verdict;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use text::json::Json;

fn scratch(tag: &str) -> PathBuf {
    let d = PathBuf::from(format!("/tmp/tfmd-sysd-{}-{}", tag, std::process::id()));
    let _ = db::backup::make::remove_tree(&d);
    d
}

/// A system with a database `main` that holds a file CRM of three records.
fn sample(tag: &str) -> (System, PathBuf) {
    let dir = scratch(tag);
    let master = SecretKey::generate();
    let sys = System::create(&dir, &master, Config { moderate_hash: false, ..Config::default() }).unwrap();
    let main = db::Database::create(&dir.join("main"), &master).unwrap();
    let mut s = main.session();
    s.write(store::ks::FILES, b"CRM", &catalog::filerec::bare("CRM", 40)).unwrap();
    for i in 0..3 {
        s.write(40, format!("r{}", i).as_bytes(), b"x").unwrap();
    }
    drop(s);
    drop(main);
    (sys, dir)
}

fn list(j: &Json, k: &str) -> Vec<Json> {
    match j.get(k) {
        Some(Json::Arr(a)) => a.clone(),
        _ => panic!("no list {} in {}", k, j.to_text()),
    }
}

fn main_status(sys: &System) -> Json {
    let st = sys.backup_status_json(db::backup::names::ms_now());
    list(&st, "databases").into_iter().find(|d| d.str("db") == Some("main")).expect("main in the status")
}

fn codes(j: &Json) -> Vec<String> {
    list(j, "health").iter().filter_map(|h| h.str("code").map(str::to_string)).collect()
}

fn flip(dir: &std::path::Path, stamp: &str, file: &str) {
    let d = dir.join("backups").join("main").join(stamp);
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
    let p = d.join(file);
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut b = std::fs::read(&p).unwrap();
    let at = b.len() / 2;
    b[at] ^= 0xFF;
    std::fs::write(&p, b).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o400)).unwrap();
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o500)).unwrap();
}

fn count_of(sys: &System, db: &str) -> usize {
    sys.backup_entries(Some(db)).len()
}

#[test]
fn a_drill_is_one_entry_in_the_system_audit_and_last_drill_is_read_back_from_it() {
    let (sys, dir) = sample("ok");
    sys.backup_one("main", "t", "local").unwrap();
    assert!(sys.last_drill_of("main").is_none());
    assert_eq!(main_status(&sys).get("last_drill"), Some(&Json::Null));
    assert_eq!(sys.backup_status_json(0).get("last_drill"), Some(&Json::Null));
    let main = sys.backup_target("main").unwrap();
    let own_audit = main.journals().audit.head();
    let d = sys.drill_one("main", "t", "local").unwrap();
    assert_eq!(d.verdict, Verdict::Ok, "{:?}", d.detail);
    assert_eq!((d.records, d.live_records), (3, 3), "{:?}", d);
    // the drilled database's own audit gained nothing
    assert_eq!(main.journals().audit.head(), own_audit);
    // the system audit holds the entry, with the table's members
    let all = sys.database().journals().audit.entries(0, 100_000).unwrap();
    let note = all.iter().rev().find_map(|(_, e)| e.after.as_deref().and_then(auth::Note::parse).filter(|n| n.code == "backup.drill_ok")).expect("backup.drill_ok in the system audit");
    let params: Vec<&str> = note.params.iter().map(|(k, _)| k.as_str()).collect();
    // stage 6 (row 93): `source` (`local` / `offsite`) follows `stamp`
    assert_eq!(params, vec!["db", "stamp", "source", "position", "frames", "records", "live_records", "rechecked"]);
    // last_drill, per database and at the top
    let l = sys.last_drill_of("main").unwrap();
    assert!(l.ok && l.detail.is_none() && l.stamp == d.stamp && l.position == d.position && l.records == Some(3));
    let m = main_status(&sys);
    let ld = m.get("last_drill").unwrap();
    assert_eq!((ld.boolean("ok"), ld.str("stamp").map(str::to_string)), (Some(true), d.stamp.clone()));
    assert!(ld.str("at").unwrap().ends_with('Z') && ld.num("position").is_some() && ld.num("records") == Some(3) && ld.get("detail") == Some(&Json::Null));
    let top = sys.backup_status_json(db::backup::names::ms_now());
    assert_eq!(top.get("last_drill").unwrap().boolean("ok"), Some(true));
    assert!(codes(&m).iter().all(|c| !c.starts_with("drill")), "an ok drill is no health entry: {:?}", codes(&m));
    // nothing of the drill is left in the backups folder
    let names: Vec<String> = std::fs::read_dir(dir.join("backups")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(names.iter().all(|n| !n.starts_with(".drill-")), "{:?}", names);
}

#[test]
fn a_failed_drill_is_a_health_entry_and_holds_prune_until_the_next_ok_drill() {
    let (sys, dir) = sample("hold");
    for _ in 0..3 {
        sys.backup_one("main", "t", "local").unwrap();
    }
    let stamps: Vec<String> = sys.backup_entries(Some("main")).iter().map(|e| e.stamp.clone()).collect();
    assert_eq!(stamps.len(), 3);
    let newest = stamps[0].clone();
    assert_eq!(sys.drill_one("main", "t", "local").unwrap().verdict, Verdict::Ok);
    assert!(!sys.drill_hold("main"));
    flip(&dir, &newest, "main.tfmd");
    let d = sys.drill_one("main", "t", "local").unwrap();
    assert_eq!(d.verdict, Verdict::Failed);
    assert_eq!(d.damaged, vec![newest.clone()]);
    assert!(sys.drill_hold("main"));
    let l = sys.last_drill_of("main").unwrap();
    assert!(!l.ok && l.detail.as_deref().unwrap().contains("main.tfmd"));
    let h = list(&main_status(&sys), "health");
    let e = h.iter().find(|e| e.str("code") == Some("drill_failed")).expect("a drill_failed entry");
    assert!(e.str("detail").unwrap().contains("main.tfmd") && e.str("remedy").unwrap().contains("tfmd backup verify main"));
    // prune, by any rule, removes none of main's backups while the failed drill stands; the dry run says why
    let rule = Some(db::backup::prune::Rule { keep_days: 1, keep_min: 1 });
    let far = db::backup::names::ms_now() + 400 * 86_400_000;
    let dry = sys.backup_prune("main", rule, Some(far), true, "t", "local").unwrap();
    assert!(dry.removed.is_empty() && dry.dry_run);
    assert!(dry.keep.iter().any(|k| k.contains("drill_failed")) && dry.note.as_deref().unwrap().contains("drill_failed"), "{:?}", dry);
    let real = sys.backup_prune("main", rule, Some(far), false, "t", "local").unwrap();
    assert!(real.removed.is_empty() && real.archive_cut_to.is_none());
    assert_eq!(count_of(&sys, "main"), 3);
    // put the byte back: the next drill that is ok ends the hold and the health entry
    flip(&dir, &newest, "main.tfmd");
    assert_eq!(sys.drill_one("main", "t", "local").unwrap().verdict, Verdict::Ok);
    assert!(!sys.drill_hold("main"));
    assert!(!codes(&main_status(&sys)).iter().any(|c| c == "drill_failed"));
    let dry = sys.backup_prune("main", rule, Some(far), true, "t", "local").unwrap();
    assert_eq!(dry.removed.len(), 2, "the hold is gone: {:?}", dry);
}

#[test]
fn a_backup_verify_does_not_end_the_hold_only_an_ok_drill_does() {
    let (sys, dir) = sample("verify");
    for _ in 0..2 {
        sys.backup_one("main", "t", "local").unwrap();
    }
    let newest = sys.backup_entries(Some("main"))[0].stamp.clone();
    flip(&dir, &newest, "main.tfmd");
    assert_eq!(sys.drill_one("main", "t", "local").unwrap().verdict, Verdict::Failed);
    assert!(sys.drill_hold("main"));
    sys.backup_verify("main", None, "t", "local").unwrap();
    assert!(dir.join("backups/main").join(format!("FAILED-{}", newest)).is_dir());
    assert!(sys.drill_hold("main"), "a verify does not end the hold (rule changed: only an ok drill does)");
    let rule = Some(db::backup::prune::Rule { keep_days: 0, keep_min: 1 });
    let held = sys.backup_prune("main", rule, None, false, "t", "local").unwrap();
    assert!(held.removed.is_empty() && held.note.as_deref().unwrap().contains("tfmd backup drill main"), "{:?}", held);
    assert!(codes(&main_status(&sys)).iter().any(|c| c == "drill_failed"));
    // the next drill replays the older good backup, is ok, and ends the hold
    assert_eq!(sys.drill_one("main", "t", "local").unwrap().verdict, Verdict::Ok);
    assert!(!sys.drill_hold("main"));
    assert!(!codes(&main_status(&sys)).iter().any(|c| c == "drill_failed"));
}

#[test]
fn a_database_with_no_backup_fails_its_drill_and_a_held_lock_records_nothing() {
    let (sys, dir) = sample("nobackup");
    let d = sys.drill_one("main", "t", "local").unwrap();
    assert_eq!(d.verdict, Verdict::Failed);
    assert!(sys.last_drill_of("main").is_some_and(|l| !l.ok && l.stamp.is_none()));
    // busy
    sys.backup_one("main", "t", "local").unwrap();
    let before = sys.database().journals().audit.count();
    let _held = db::backup::lock(&dir.join("backups"), "main").unwrap();
    let e = sys.drill_one("main", "t", "local").unwrap_err();
    assert_eq!(e.kind, db::backup::Kind::Busy);
    assert_eq!(sys.database().journals().audit.count(), before, "a refusal is no audit entry");
    // an unknown database
    assert_eq!(sys.drill_one("nosuch", "t", "local").unwrap_err().kind, db::backup::Kind::NotFound);
}

#[test]
fn the_schedule_has_a_weekly_drill_part_and_the_switch_turns_it_off() {
    let (sys, _dir) = sample("schedule");
    let now = db::backup::names::ms_now();
    let sc = sys.backup_schedule_json(now);
    let members: Vec<String> = match &sc {
        Json::Obj(o) => o.iter().map(|(k, _)| k.clone()).collect(),
        _ => panic!(),
    };
    // stage 6 puts the off-site part AFTER the drill's (names table row 96): the drill's part is the last but one
    assert_eq!(members.last().map(String::as_str), Some("offsite"), "the off-site part comes after the drill's: {:?}", members);
    assert_eq!(members[members.len() - 2], "drill", "the drill's part comes after the flat members: {:?}", members);
    let dr = sc.get("drill").unwrap();
    assert_eq!((dr.boolean("enabled"), dr.str("day"), dr.str("time"), dr.str("missed")), (Some(true), Some("sunday"), Some("04:30"), Some("run once")));
    assert!(dr.str("next_at").unwrap().contains("T04:30:00"), "{}", dr.to_text());
    assert!(sys.backup_status_json(now).get("schedule").unwrap().get("drill").is_some());
    assert!(!codes(&sys.backup_status_json(now)).iter().any(|c| c == "drill_disabled"));
    sys.set_system_setting("backup_drill_enabled", "false", "t", "local").unwrap();
    let dr = sys.backup_schedule_json(now);
    let dr = dr.get("drill").unwrap();
    assert_eq!((dr.boolean("enabled"), dr.get("next_at")), (Some(false), Some(&Json::Null)));
    let g = codes(&sys.backup_status_json(now));
    assert!(g.iter().any(|c| c == "drill_disabled"), "{:?}", g);
    assert!(sys.drill_tick(now + 30 * 86_400_000, 0, &mut Default::default()).is_empty(), "switched off: the weekly run does nothing");
    sys.set_system_setting("backup_drill_enabled", "true", "t", "local").unwrap();
    assert!(!codes(&sys.backup_status_json(now)).iter().any(|c| c == "drill_disabled"));
    assert!(sys.set_system_setting("backup_drill_enabled", "perhaps", "t", "local").is_err());
}

#[test]
fn the_weekly_run_drills_a_database_that_is_due_once_and_a_new_one_waits() {
    let (sys, _dir) = sample("weekly");
    sys.backup_one("main", "t", "local").unwrap();
    sys.backup_one("system", "t", "local").unwrap();
    let now = db::backup::names::ms_now();
    // no drill yet, and this process started after the last Sunday 04:30: nothing is due
    assert!(sys.drill_tick(now, now, &mut Default::default()).is_empty());
    // eight days on, with a process that started before that Sunday's time: both are due, the system database last
    let mut last = std::collections::HashMap::new();
    let ran = sys.drill_tick(now + 8 * 86_400_000, 0, &mut last);
    assert_eq!(ran.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), vec!["main", "system"]);
    assert!(ran.iter().all(|(_, r)| r.as_ref().is_ok_and(|d| d.verdict == Verdict::Ok)), "{:?}", ran.iter().map(|(n, r)| (n.clone(), r.as_ref().map(|d| d.detail.clone()))).collect::<Vec<_>>());
    // the same moment again: tried a moment ago, so not again; and with a fresh memory it is still due (the fake clock is far
    // ahead of the drill just made), but at the real time they were just drilled and are not
    assert!(sys.drill_tick(now + 8 * 86_400_000, 0, &mut last).is_empty());
    assert!(sys.drill_tick(db::backup::names::ms_now(), 0, &mut Default::default()).is_empty());
}

#[test]
fn a_drill_is_not_a_database_entry_and_the_system_database_can_be_drilled() {
    let (sys, _dir) = sample("system");
    sys.backup_one("system", "t", "local").unwrap();
    let d = sys.drill_one("system", "t", "local").unwrap();
    assert_eq!(d.verdict, Verdict::Ok, "{:?}", d.detail);
    assert!(sys.last_drill_of("system").is_some_and(|l| l.ok));
    // out of scope or never drilled: null, and no entry
    assert!(sys.last_drill_of("main").is_none());
}
