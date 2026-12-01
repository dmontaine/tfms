// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd backup drill` on the real binary: the answer and its exit codes (0 ok, 1 failed or refused, 2 skipped or not a
//! command), the damage cases, the space skip, prune's hold, and the text form of `backup status` and `backup schedule`.
//! Every test works in a scratch directory.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use std::sync::atomic::{AtomicU32, Ordering};
use text::json::Json;

static N: AtomicU32 = AtomicU32::new(0);
const BIN: &str = env!("CARGO_BIN_EXE_tfmd");

struct Env {
    root: PathBuf,
}

impl Env {
    fn new() -> Env {
        let root = PathBuf::from(format!("/tmp/tfmd-drcli-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = db::backup::make::remove_tree(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(root.join("master.key")).unwrap();
        f.write_all(format!("{}\n", "ef".repeat(32)).as_bytes()).unwrap();
        let e = Env { root };
        let (c, out, err) = e.run(&["user", "add", "boss", "--admin", "--generate-password"]);
        assert_eq!(c, 0, "{}{}", out, err);
        // `db create` makes main's first backup; the system database has none until one is asked for
        let (c, out, err) = e.run(&["db", "create", "main"]);
        assert_eq!(c, 0, "{}{}", out, err);
        let (c, out, err) = e.run(&["backup", "now", "system"]);
        assert_eq!(c, 0, "{}{}", out, err);
        e
    }
    fn data(&self) -> PathBuf {
        self.root.join("data")
    }
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.args(args).arg("--data-dir").arg(self.data()).arg("--key-file").arg(self.root.join("master.key"));
        c
    }
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let o = self.cmd(args).output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    }
    fn backups(&self, db: &str) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(self.data().join("backups").join(db)).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        v.sort();
        v
    }
    fn top(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(self.data().join("backups")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }
    /// Flips one byte of `file` of the newest backup of main (as bit rot would), or puts it back.
    fn flip(&self, file: &str) {
        let stamp = self.backups("main").into_iter().filter(|n| !n.starts_with("FAILED-") && !n.ends_with(".using")).max().unwrap();
        let d = self.data().join("backups/main").join(&stamp);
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
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = db::backup::make::remove_tree(&self.root);
    }
}

fn obj(out: &str) -> Json {
    text::json::parse(out.trim()).unwrap_or_else(|e| panic!("not JSON ({}): {}", e, out))
}

fn items(out: &str) -> Vec<Json> {
    match obj(out) {
        Json::Obj(o) => match o.into_iter().find(|(k, _)| k == "items") {
            Some((_, Json::Arr(a))) => a,
            _ => panic!("no items in {}", out),
        },
        _ => panic!("{}", out),
    }
}

fn g<'a>(j: &'a Json, k: &str) -> &'a str {
    auth::jx::Get::str(j, k).unwrap_or("")
}

fn main_of(status: &Json) -> Json {
    match auth::jx::Get::get(status, "databases") {
        Some(Json::Arr(a)) => a.iter().find(|d| g(d, "db") == "main").cloned().unwrap(),
        _ => panic!(),
    }
}

#[test]
fn a_drill_by_name_and_for_all_answers_one_item_each_and_exits_0() {
    let e = Env::new();
    let (c, out, err) = e.run(&["backup", "drill", "main", "--format", "json"]);
    assert_eq!(c, 0, "{}{}", out, err);
    let it = items(&out);
    assert_eq!(it.len(), 1);
    assert_eq!((g(&it[0], "db"), g(&it[0], "state")), ("main", "ok"));
    assert_eq!(g(&it[0], "stamp"), e.backups("main")[0]);
    assert_eq!(auth::jx::Get::get(&it[0], "detail"), Some(&Json::Null));
    assert_eq!(auth::jx::Get::num(&it[0], "rechecked"), Some(1));
    // text: one line per database, then --all: every database, the system one last
    let (c, out, _) = e.run(&["backup", "drill", "main"]);
    assert_eq!(c, 0);
    assert!(out.starts_with("main\tok\tbackup ") && out.contains(" records at position "), "{}", out);
    let (c, out, err) = e.run(&["backup", "drill", "--all", "--format", "json"]);
    assert_eq!(c, 0, "{}{}", out, err);
    assert_eq!(items(&out).iter().map(|i| g(i, "db").to_string()).collect::<Vec<_>>(), vec!["main", "system"]);
    // it only reads: nothing new in the data directory, no scratch, no marker
    assert_eq!(e.top(), vec![".locks", "main", "system"]);
    assert_eq!(e.backups("main").len(), 1);
}

#[test]
fn a_drill_is_asked_for_by_name_and_takes_no_other_option() {
    let e = Env::new();
    let (c, _, err) = e.run(&["backup", "drill"]);
    assert_eq!(c, 2);
    assert!(err.contains("--all"), "{}", err);
    assert_eq!(e.run(&["backup", "drill", "--all", "main"]).0, 2);
    assert_eq!(e.run(&["backup", "drill", "../x"]).0, 2);
    assert_eq!(e.run(&["backup", "drill", "main", "--backup", "20251125-030000"]).0, 2);
    assert_eq!(e.run(&["backup", "drill", "main", "--dry-run"]).0, 2);
    assert_eq!(e.run(&["backup", "drill", "main", "--as", "copy"]).0, 2);
    assert_eq!(e.run(&["backup", "drill", "main", "--keep-days", "3"]).0, 2);
    let (c, _, err) = e.run(&["backup", "drill", "nosuch"]);
    assert_eq!(c, 1);
    assert!(err.contains("main"), "it names the databases there are: {}", err);
    // no other door
    assert_eq!(e.run(&["health"]).0, 2);
    assert_eq!(e.run(&["drill", "main"]).0, 2);
    // the usage names the verb and the setting
    let (_, out, err) = e.run(&["backup", "--help"]);
    assert!(format!("{}{}", out, err).contains("tfmd backup drill DB... | --all") && format!("{}{}", out, err).contains("backup_drill_enabled"));
}

#[test]
fn a_damaged_backup_fails_the_drill_holds_prune_and_ends_with_the_next_ok_drill() {
    let e = Env::new();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert_eq!(e.run(&["backup", "now", "main"]).0, 0);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert_eq!(e.run(&["backup", "now", "main"]).0, 0);
    assert_eq!(e.backups("main").len(), 3);
    e.flip("main.tfmd");
    let (c, out, err) = e.run(&["backup", "drill", "main", "--format", "json"]);
    assert_eq!(c, 1, "{}{}", out, err);
    let it = items(&out);
    assert_eq!(g(&it[0], "state"), "failed");
    assert!(g(&it[0], "detail").contains("main.tfmd") && g(&it[0], "detail").contains("sha256"), "{}", out);
    assert!(err.contains("main.tfmd"), "the message says what was wrong: {}", err);
    assert!(matches!(auth::jx::Get::get(&it[0], "damaged"), Some(Json::Arr(a)) if a.len() == 1));
    // nothing was renamed, nothing is left behind
    assert!(e.backups("main").iter().all(|n| !n.starts_with("FAILED-") && !n.ends_with(".using")), "{:?}", e.backups("main"));
    assert_eq!(e.top(), vec![".locks", "main", "system"]);
    // the status: last_drill failed, a health entry with its remedy
    let (_, out, _) = e.run(&["backup", "status", "--format", "json"]);
    let st = obj(&out);
    let m = main_of(&st);
    assert_eq!(auth::jx::Get::boolean(auth::jx::Get::get(&m, "last_drill").unwrap(), "ok"), Some(false));
    let health = match auth::jx::Get::get(&m, "health") {
        Some(Json::Arr(a)) => a.clone(),
        _ => panic!(),
    };
    let h = health.iter().find(|h| g(h, "code") == "drill_failed").expect("drill_failed");
    assert!(g(h, "detail").contains("main.tfmd") && g(h, "remedy").contains("tfmd backup verify main"), "{}", out);
    // text form carries the last drill and the health entry
    let (_, text, _) = e.run(&["backup", "status"]);
    assert!(text.contains("last drill: failed at ") && text.contains("drill_failed: "), "{}", text);
    // the hold: prune, even with a rule that would remove the older backups, removes none; the dry run says why
    let (c, out, _) = e.run(&["backup", "prune", "main", "--keep-days", "1", "--keep-min", "1", "--dry-run", "--as-of", "2099-01-01T00:00:00Z", "--format", "json"]);
    assert_eq!(c, 0);
    let p = &items(&out)[0];
    assert!(matches!(auth::jx::Get::get(p, "remove"), Some(Json::Arr(a)) if a.is_empty()), "{}", out);
    assert!(out.contains("drill_failed"), "{}", out);
    let (c, _, _) = e.run(&["backup", "prune", "main", "--keep-days", "0", "--keep-min", "1"]);
    assert_eq!(c, 0);
    assert_eq!(e.backups("main").len(), 3, "nothing was removed while the failed drill stands");
    // the byte put back, at the same path: the backup verifies, and the next drill is ok and ends the hold
    e.flip("main.tfmd");
    assert_eq!(e.run(&["backup", "verify", "main"]).0, 0);
    assert_eq!(e.run(&["backup", "drill", "main"]).0, 0);
    let (_, out, _) = e.run(&["backup", "status", "--format", "json"]);
    assert!(!out.contains("drill_failed"), "{}", out);
    let (c, out, _) = e.run(&["backup", "prune", "main", "--keep-days", "0", "--keep-min", "1", "--format", "json"]);
    assert_eq!(c, 0);
    assert!(!out.contains("drill_failed"), "{}", out);
    assert_eq!(e.backups("main").len(), 1, "the hold is gone: the older two were removed");
}

#[test]
fn a_drill_short_of_space_is_skipped_exit_2_and_clears_nothing() {
    let e = Env::new();
    let o = e.cmd(&["backup", "drill", "main", "--format", "json"]).env("TFMD_BACKUP_FREE_BYTES", "1000").output().unwrap();
    assert_eq!(o.status.code(), Some(2), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    let it = items(&String::from_utf8_lossy(&o.stdout));
    assert_eq!(g(&it[0], "state"), "skipped");
    assert!(g(&it[0], "detail").contains("1000") && g(&it[0], "detail").contains("free"), "{:?}", it[0]);
    assert_eq!(e.top(), vec![".locks", "main", "system"], "no scratch left");
    // not recorded as a drill, but a health entry stands until the next drill runs
    let (_, out, _) = e.run(&["backup", "status", "--format", "json"]);
    let m = main_of(&obj(&out));
    assert_eq!(auth::jx::Get::get(&m, "last_drill"), Some(&Json::Null));
    assert!(out.contains("drill_skipped"), "{}", out);
    assert_eq!(e.run(&["backup", "drill", "main"]).0, 0);
    let (_, out, _) = e.run(&["backup", "status", "--format", "json"]);
    assert!(!out.contains("drill_skipped"), "{}", out);
}

#[test]
fn a_database_with_no_verified_backup_fails_its_drill_and_says_what_to_run() {
    let e = Env::new();
    // a database made by `db create` has its first backup; remove it, so none is left to drill
    for n in e.backups("main") {
        db::backup::make::remove_tree(&e.data().join("backups/main").join(n)).unwrap();
    }
    let (c, out, err) = e.run(&["backup", "drill", "main", "--format", "json"]);
    assert_eq!(c, 1, "{}{}", out, err);
    let it = items(&out);
    assert_eq!((g(&it[0], "state"), auth::jx::Get::get(&it[0], "stamp")), ("failed", Some(&Json::Null)));
    assert!(g(&it[0], "detail").contains("tfmd backup now main"), "{}", out);
    let (_, out, _) = e.run(&["backup", "status", "--format", "json"]);
    assert_eq!(auth::jx::Get::boolean(auth::jx::Get::get(&main_of(&obj(&out)), "last_drill").unwrap(), "ok"), Some(false));
}

#[test]
fn the_text_of_the_schedule_and_the_setting_that_switches_the_weekly_drill() {
    let e = Env::new();
    let (c, out, _) = e.run(&["backup", "schedule"]);
    assert_eq!(c, 0);
    assert!(out.contains("weekly drill: on (sunday 04:30"), "{}", out);
    let (c, out, _) = e.run(&["backup", "schedule", "--format", "json"]);
    assert_eq!(c, 0);
    let sc = obj(&out);
    let dr = auth::jx::Get::get(&sc, "drill").unwrap();
    assert_eq!((auth::jx::Get::boolean(dr, "enabled"), g(dr, "day"), g(dr, "time"), g(dr, "missed")), (Some(true), "sunday", "04:30", "run once"));
    assert!(g(dr, "next_at").contains("T04:30:00"), "{}", out);
    let (c, out, _) = e.run(&["settings", "show", "backup_drill_enabled"]);
    assert_eq!(c, 0);
    assert!(out.contains("true"), "{}", out);
    assert_eq!(e.run(&["settings", "set", "backup_drill_enabled", "false"]).0, 0);
    let (_, text, _) = e.run(&["backup", "status"]);
    assert!(text.contains("drill_disabled: "), "{}", text);
    assert!(e.run(&["backup", "schedule"]).1.contains("weekly drill: off"));
    assert_eq!(e.run(&["settings", "set", "backup_drill_enabled", "true"]).0, 0);
    assert_eq!(e.run(&["settings", "set", "backup_drill_enabled", "perhaps"]).0, 1);
    // an unknown setting no longer names the retired `settings list`
    let (c, _, err) = e.run(&["settings", "show", "no_such_setting_at_all"]);
    assert_eq!(c, 1);
    assert!(err.contains("tfmd settings show") && !err.contains("settings list"), "{}", err);
}

#[test]
fn a_serving_tfmd_removes_what_a_killed_drill_left_and_carries_out_the_drill_itself() {
    let e = Env::new();
    // what a killed drill leaves: a scratch folder with a file in it, and a marker beside a backup
    let left = e.data().join("backups/.drill-deadbeefdeadbeefdeadbeefdeadbeef");
    std::fs::create_dir(&left).unwrap();
    std::fs::set_permissions(&left, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(left.join("main.tfmd"), b"half a copy").unwrap();
    let stamp = e.backups("main")[0].clone();
    let marker = e.data().join("backups/main").join(format!("{}.using", stamp));
    std::fs::write(&marker, b"").unwrap();
    let sock = e.root.join("tfmd.sock");
    let mut child = Command::new(BIN)
        .args(["serve", "--port", "0", "--socket"])
        .arg(&sock)
        .arg("--data-dir")
        .arg(e.data())
        .arg("--key-file")
        .arg(e.root.join("master.key"))
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut err = BufReader::new(child.stderr.take().unwrap());
    let t0 = Instant::now();
    loop {
        let mut l = String::new();
        if err.read_line(&mut l).unwrap() == 0 || t0.elapsed() > Duration::from_secs(20) {
            let _ = child.kill();
            panic!("tfmd serve did not start");
        }
        if l.contains("\"msg\":\"listening\"") {
            break;
        }
    }
    let t1 = Instant::now();
    while (left.exists() || marker.exists()) && t1.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!left.exists() && !marker.exists(), "a start removes the scratch folder and the marker");
    assert!(e.data().join("backups/main").join(&stamp).is_dir(), "and nothing else");
    // the command goes to the server, which drills its open databases
    let (c, out, errs) = e.run(&["backup", "drill", "--all", "--format", "json"]);
    assert_eq!(c, 0, "{}{}", out, errs);
    assert_eq!(items(&out).iter().map(|i| (g(i, "db").to_string(), g(i, "state").to_string())).collect::<Vec<_>>(), vec![("main".to_string(), "ok".to_string()), ("system".to_string(), "ok".to_string())]);
    let (_, out, _) = e.run(&["backup", "status", "--format", "json"]);
    assert_eq!(auth::jx::Get::boolean(auth::jx::Get::get(&main_of(&obj(&out)), "last_drill").unwrap(), "ok"), Some(true));
    unsafe {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        kill(child.id() as i32, 15);
    }
    let _ = child.wait();
}
