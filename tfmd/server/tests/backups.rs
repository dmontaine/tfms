// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Backups, stages 1 and 2, through the API and the scheduler of a running server.

mod common;

use auth::jx::Get;
use common::*;
use std::collections::HashMap;
use text::json::Json;

const B: &str = "/api/v1/system/backups";

fn names_of(j: &Json) -> Vec<String> {
    match j.get("items") {
        Some(Json::Arr(a)) => a.iter().map(|x| x.str("db").unwrap_or("").to_string()).collect(),
        _ => panic!("no items in {}", j.to_text()),
    }
}

#[test]
fn an_admin_in_admin_mode_makes_lists_and_reads_the_status_of_backups() {
    let env = Env::new();
    let admin = env.elevated("admin1");
    let r = admin.post(B, r#"{"databases":["main"]}"#);
    assert_eq!(r.status, 201, "{}", r.text());
    let j = r.json();
    let item = match j.get("items") {
        Some(Json::Arr(a)) => a[0].clone(),
        _ => panic!(),
    };
    assert_eq!((item.str("db"), item.str("state"), item.str("security")), (Some("main"), Some("verified"), Some("sealed")));
    let stamp = item.str("stamp").unwrap().to_string();
    assert!(env.dir.join("backups/main").join(&stamp).join("MANIFEST").is_file());
    // listed, newest first, and filtered by database
    let l = admin.get(B).json();
    assert_eq!(names_of(&l), vec!["main"]);
    assert_eq!(names_of(&admin.get(&format!("{}?db=other", B)).json()), Vec::<String>::new());
    // the status says what the schedule is and has no complaint about main
    let s = admin.get(&format!("{}/status", B));
    assert_eq!(s.status, 200, "{}", s.text());
    let sj = s.json();
    assert_eq!(sj.get("schedule").unwrap().str("time"), Some("03:30"));
    assert_eq!(sj.get("schedule").unwrap().str("missed"), Some("run once"));
    // the backup is an audit entry of the system
    let audit = admin.get("/api/v1/system/audit").text();
    assert!(audit.contains("backup.made"), "{}", audit);
}

#[test]
fn only_an_admin_in_admin_mode_and_every_input_is_checked_before_a_path_is_built() {
    let env = Env::new();
    // not signed in, a developer, a token, an admin who has not entered admin mode
    assert_eq!(env.client().get(B).status, 401);
    let mut dev = env.client();
    dev.sign_in_fully("dev1");
    assert_eq!(dev.get(B).status, 403);
    assert_eq!(dev.post(B, r#"{"all":true}"#).status, 403);
    let tok = env.token_client("dev1", auth::Level::Developer);
    assert_eq!(tok.get(B).status, 403);
    let mut plain = env.client();
    plain.sign_in_fully("admin2");
    let r = plain.post(B, r#"{"all":true}"#);
    assert_eq!((r.status, r.reason().as_str()), (403, "admin_mode"));
    let admin = env.elevated("admin1");
    for bad in [r#"{"databases":["../etc"]}"#, r#"{"databases":["a/b"]}"#, r#"{"databases":[1]}"#, r#"{"databases":"main"}"#, r#"{}"#, r#"{"all":true,"databases":["main"]}"#, r#"{"all":"yes"}"#] {
        let r = admin.post(B, bad);
        assert_eq!((r.status, r.code().as_str()), (400, "request.invalid"), "{}: {}", bad, r.text());
    }
    // B5: an unknown member is refused naming it (a path above all), never ignored; nothing is made
    for bad in [r#"{"databases":["main"],"out":"/tmp/x"}"#, r#"{"databases":["main"],"bogus":1}"#] {
        let r = admin.post(B, bad);
        assert_eq!((r.status, r.code().as_str()), (400, "request.invalid"), "{}", r.text());
        assert!(r.text().contains("out") || r.text().contains("bogus"), "{}", r.text());
        assert!(r.text().contains("databases"), "it names the members it takes: {}", r.text());
    }
    assert!(!env.dir.join("backups/main").exists());
    // a name that is a name but no database
    let r = admin.post(B, r#"{"databases":["nonesuch"]}"#);
    assert_eq!((r.status, r.code().as_str()), (404, "backup.not_found"), "{}", r.text());
    assert_eq!(admin.get(&format!("{}?db=..%2Fx", B)).status, 400);
    assert!(!env.dir.join("backups/nonesuch").exists());
    assert!(!env.dir.join("backups/..").join("x").exists());
}

#[test]
fn all_backs_up_every_database_and_the_system_database_last() {
    let env = Env::new();
    let admin = env.elevated("admin1");
    let r = admin.post(B, r#"{"all":true}"#);
    assert_eq!(r.status, 201, "{}", r.text());
    assert_eq!(names_of(&r.json()), vec!["main", "other", "system"]);
    // the system database's backup holds the audit entries of the other two
    let sys = env.sys().backup_entries(Some("system"));
    assert_eq!(sys.len(), 1);
    assert!(sys[0].manifest.audit_count >= 2);
}

#[test]
fn open_backups_cannot_be_set_through_the_api_or_the_settings_and_are_listed_as_open_once_on() {
    let env = Env::new();
    let admin = env.elevated("admin1");
    let r = admin.send("PATCH", "/api/v1/system/settings", &[], Some(r#"{"backup_security":"open"}"#));
    assert_eq!(r.status, 422, "{}", r.text());
    assert!(r.text().contains("terminal"), "{}", r.text());
    assert_eq!(env.sys().backup_settings().open, false);
    assert!(env.sys().set_system_setting("backup_security", "open", "test", "local").is_err());
    // sealed is what the registry delivers
    let j = admin.get("/api/v1/system/settings").text();
    assert!(j.contains("backup_security"), "{}", j);
    // at the terminal (what `tfmd backup security open` does after the warning and the typed word)
    env.sys().set_backup_security_open_at_terminal("test", "local").unwrap();
    let made = admin.post(B, r#"{"databases":["main"]}"#);
    assert_eq!(made.status, 201, "{}", made.text());
    let l = admin.get(&format!("{}?db=main", B)).json();
    let sec = match l.get("items") {
        Some(Json::Arr(a)) => a[0].str("security").unwrap().to_string(),
        _ => panic!(),
    };
    assert_eq!(sec, "open");
    let st = admin.get(&format!("{}/status", B)).text();
    assert!(st.contains("open_backups"), "a health entry while it is on: {}", st);
    // back to sealed (a tightening: any way a setting is set)
    assert_eq!(admin.send("PATCH", "/api/v1/system/settings", &[], Some(r#"{"backup_security":"sealed"}"#)).status, 200);
    let again = admin.post(B, r#"{"databases":["main"]}"#);
    assert_eq!(again.status, 201);
    let l = admin.get(&format!("{}?db=main", B)).json();
    let secs: Vec<String> = match l.get("items") {
        Some(Json::Arr(a)) => a.iter().map(|x| x.str("security").unwrap().to_string()).collect(),
        _ => panic!(),
    };
    assert!(secs.contains(&"open".to_string()) && secs.contains(&"sealed".to_string()), "{:?}", secs);
}

/// The server's clock as `HH:MM` in its own time zone, `back` seconds ago.
fn local_hhmm(back: i64) -> String {
    let z = oslayer::tz::Zone::server();
    let now = (db::backup::names::ms_now() / 1000) as i64 - back;
    let local = now + z.offset_at(now) as i64;
    let s = local.rem_euclid(86_400);
    format!("{:02}:{:02}", s / 3600, (s % 3600) / 60)
}

#[test]
fn the_nightly_job_runs_once_for_a_missed_time_and_only_after_that_prunes() {
    let env = Env::new();
    let sys = env.sys().clone();
    // the time was two minutes ago and nothing was ever backed up: the server started before it, so it is due
    sys.set_system_setting("backup_time", &local_hhmm(120), "test", "local").unwrap();
    let mut last: HashMap<String, u64> = HashMap::new();
    let now = db::backup::names::ms_now();
    let ran = sys.backup_tick(now, 0, &mut last);
    let names: Vec<&str> = ran.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, vec!["main", "other", "system"], "every database in scope, the system one last");
    assert!(ran.iter().all(|(_, r)| r.is_ok()), "{:?}", ran.iter().map(|(_, r)| r.as_ref().err().map(|e| e.message.clone())).collect::<Vec<_>>());
    // the missed run is run once: the next look finds nothing due
    let mut last2: HashMap<String, u64> = HashMap::new();
    assert!(sys.backup_tick(db::backup::names::ms_now(), 0, &mut last2).is_empty());
    // a database that failed is not tried again before its time to retry
    let mut tried: HashMap<String, u64> = HashMap::new();
    tried.insert("main".into(), now);
    sys.set_system_setting("backup_time", &local_hhmm(60), "test", "local").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let later = sys.backup_tick(db::backup::names::ms_now(), 0, &mut tried);
    assert!(later.iter().all(|(n, _)| n != "main"), "{:?}", later.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>());
}

#[test]
fn a_drill_is_the_command_line_and_the_schedule_only_and_its_health_is_in_the_status() {
    let env = Env::new();
    let admin = env.elevated("admin1");
    let sys = env.sys().clone();
    sys.backup_one("main", "test", "local").unwrap();
    let before = admin.get(&format!("{}/status", B)).json();
    let main = |j: &Json| match j.get("databases") {
        Some(Json::Arr(a)) => a.iter().find(|d| d.str("db") == Some("main")).cloned().unwrap(),
        _ => panic!("no databases in {}", j.to_text()),
    };
    assert_eq!(main(&before).get("last_drill"), Some(&Json::Null));
    assert_eq!(before.get("last_drill"), Some(&Json::Null));
    let d = sys.drill_one("main", "test", "local").unwrap();
    assert_eq!(d.verdict.word(), "ok", "{:?}", d.detail);
    let after = admin.get(&format!("{}/status", B)).json();
    let ld = main(&after).get("last_drill").cloned().unwrap();
    assert_eq!((ld.boolean("ok"), ld.str("stamp").map(str::to_string)), (Some(true), d.stamp.clone()));
    assert_eq!(after.get("last_drill").unwrap().boolean("ok"), Some(true));
    let dr = after.get("schedule").unwrap().get("drill").unwrap().clone();
    assert_eq!((dr.boolean("enabled"), dr.str("day"), dr.str("time")), (Some(true), Some("sunday"), Some("04:30")));
    // the drill is in the system audit, read through the audit route
    assert!(admin.get("/api/v1/system/audit?page_size=200").text().contains("backup.drill_ok"));
    // no route for a drill: the command line and the schedule only
    assert!(api::ROUTES.iter().all(|r| !r.path.contains("drill")));
    for path in ["/api/v1/system/drills", "/api/v1/system/backups/drill", "/api/v1/system/backups/drills"] {
        assert_eq!(admin.get(path).status, 404, "{}", path);
        assert_eq!(admin.post(path, "{}").status, 404, "{}", path);
    }
    // the setting is read and changed like the nightly one; anything but a boolean is refused
    let r = admin.send("PATCH", "/api/v1/system/settings", &[], Some(r#"{"backup_drill_enabled":false}"#));
    assert_eq!(r.status, 200, "{}", r.text());
    let off = admin.get(&format!("{}/status", B)).json();
    assert!(off.get("health").map(|h| h.to_text().contains("drill_disabled")).unwrap_or(false), "{}", off.to_text());
    assert_eq!(off.get("schedule").unwrap().get("drill").unwrap().boolean("enabled"), Some(false));
    let r = admin.send("PATCH", "/api/v1/system/settings", &[], Some(r#"{"backup_drill_enabled":"perhaps"}"#));
    assert_eq!((r.status, r.code().as_str()), (422, "settings.invalid"), "{}", r.text());
}

#[test]
fn the_nightly_job_is_off_when_the_setting_is_off_and_follows_the_scope() {
    let env = Env::new();
    let sys = env.sys().clone();
    sys.set_system_setting("backup_time", &local_hhmm(120), "test", "local").unwrap();
    sys.set_system_setting("backup_enabled", "false", "test", "local").unwrap();
    let mut last = HashMap::new();
    assert!(sys.backup_tick(db::backup::names::ms_now(), 0, &mut last).is_empty());
    sys.set_system_setting("backup_enabled", "true", "test", "local").unwrap();
    sys.set_system_setting("backup_scope", "other", "test", "local").unwrap();
    let ran = sys.backup_tick(db::backup::names::ms_now(), 0, &mut last);
    assert_eq!(ran.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), vec!["other", "system"]);
    // the settings take what the registry takes
    assert!(sys.set_system_setting("backup_keep_min", "0", "test", "local").is_err());
    assert!(sys.set_system_setting("backup_time", "25:00", "test", "local").is_err());
    assert!(sys.set_system_setting("backup_scope", "../x", "test", "local").is_err());
}
