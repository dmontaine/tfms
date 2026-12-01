// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd backup restore` and `tfmd backup swap` on the real binary: the modes and their usage errors, the retired forms,
//! the prepared copy and the swap, the copy `--as`, the terminal's word and `--yes`, and the system database (prepared and
//! swapped from the machine only).  Every test works in a scratch directory.

use auth::jx::Get;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use text::json::Json;

static N: AtomicU32 = AtomicU32::new(0);
const BIN: &str = env!("CARGO_BIN_EXE_tfmd");

/// After `script` ends, wait until the `tfmd` it started (its pid written to `pidfile`) has ended too: under load it can outlive
/// `script` a moment and still hold the system database.  Fails the test rather than go on if it is still there after 10 s.
fn wait_tfmd_gone(pidfile: &std::path::Path) {
    let Ok(t) = std::fs::read_to_string(pidfile) else { return };
    let proc = format!("/proc/{}", t.trim());
    let start = std::time::Instant::now();
    while std::path::Path::new(&proc).exists() {
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "the tfmd started under `script` (pid {}) is still running 10 s after `script` ended", t.trim());
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

struct Env {
    root: PathBuf,
}

impl Env {
    fn new() -> Env {
        let root = PathBuf::from(format!("/tmp/tfmd-rscli-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = db::backup::make::remove_tree(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(root.join("master.key")).unwrap();
        f.write_all(format!("{}\n", "ab".repeat(32)).as_bytes()).unwrap();
        let e = Env { root };
        let (c, out, err) = e.run(&["user", "add", "boss", "--admin", "--generate-password"]);
        assert_eq!(c, 0, "{}{}", out, err);
        let (c, out, err) = e.run(&["db", "create", "main"]);
        assert_eq!(c, 0, "{}{}", out, err);
        e
    }
    fn data(&self) -> PathBuf {
        self.root.join("data")
    }
    fn key(&self) -> PathBuf {
        self.root.join("master.key")
    }
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.args(args).arg("--data-dir").arg(self.data()).arg("--key-file").arg(self.key());
        c
    }
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let o = self.cmd(args).stdin(Stdio::null()).output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    }
    /// A command at a terminal (`script`), with `input` typed; None when the machine has no `script`.
    fn at_terminal(&self, args: &[&str], input: &str) -> Option<(i32, String)> {
        Command::new("script").arg("--version").output().ok()?;
        let pidfile = self.root.join("terminal.pid");
        let _ = std::fs::remove_file(&pidfile);
        let line = format!("echo $$ > {}; exec {} {} --data-dir {} --key-file {}", pidfile.display(), BIN, args.join(" "), self.data().display(), self.key().display());
        let mut ch = Command::new("script").args(["-qec", &line, "/dev/null"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        ch.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let o = ch.wait_with_output().unwrap();
        wait_tfmd_gone(&pidfile);
        Some((o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned()))
    }
    fn json(&self, args: &[&str]) -> Json {
        let mut a = args.to_vec();
        a.extend(["--format", "json"]);
        let (c, out, err) = self.run(&a);
        assert_eq!(c, 0, "{:?}: {}{}", args, out, err);
        text::json::parse(out.trim()).unwrap_or_else(|e| panic!("not JSON ({}): {}", e, out))
    }
    fn backups(&self, db: &str) -> Vec<String> {
        let mut v: Vec<String> = match std::fs::read_dir(self.data().join("backups").join(db)) {
            Ok(rd) => rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
            Err(_) => Vec::new(),
        };
        v.sort();
        v
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = db::backup::make::remove_tree(&self.root);
    }
}

fn s<'a>(j: &'a Json, k: &str) -> &'a str {
    j.str(k).unwrap_or("")
}

fn n(j: &Json, k: &str) -> u64 {
    j.num(k).unwrap_or(u64::MAX)
}

fn main_status(e: &Env) -> Json {
    match e.json(&["backup", "status"]).get("databases") {
        Some(Json::Arr(a)) => a.iter().find(|d| s(d, "db") == "main").cloned().unwrap(),
        _ => panic!(),
    }
}

#[test]
fn the_modes_are_one_of_four_and_a_command_that_is_not_one_is_exit_2() {
    let e = Env::new();
    let s0 = e.backups("main").remove(0);
    for (args, why) in [
        (vec!["backup", "restore", "main"], "no mode"),
        (vec!["backup", "restore", "main", "--latest", "--backup", &s0], "two modes"),
        (vec!["backup", "restore", "main", "--to", "next tuesday"], "not a time"),
        (vec!["backup", "restore", "main", "--to", "2026-13-45 99:99"], "not a date"),
        (vec!["backup", "restore", "main", "--before", "abc"], "not a number"),
        (vec!["backup", "restore", "main", "--backup", "yesterday"], "not a stamp"),
        (vec!["backup", "restore", "main", "--at", "2026-11-26T03:30:00Z"], "--at is an unknown option"),
        (vec!["backup", "restore", "main", "--latest", "--from", "/tmp"], "--from needs --as"),
        (vec!["backup", "restore", "main", "--latest", "--as", "../x"], "a malformed new name"),
        (vec!["backup", "restore", "../x", "--latest"], "a malformed database name"),
        (vec!["backup", "restore"], "no database"),
        (vec!["backup", "restore", "main", "--latest", "--swap"], "the retired swap form"),
        (vec!["backup", "swap", "main"], "no restore id"),
        (vec!["backup", "swap"], "no database"),
        (vec!["restore", "main", "--latest"], "the retired restore command"),
        (vec!["db", "restore", "main", "--from", "/tmp"], "the retired db restore"),
    ] {
        let (c, out, err) = e.run(&args);
        assert_eq!(c, 2, "{} ({:?}): {}{}", why, args, out, err);
    }
    let (_, _, err) = e.run(&["restore", "main", "--latest"]);
    assert!(err.contains("backup restore"), "{}", err);
    let (_, _, err) = e.run(&["backup", "restore", "main", "--latest", "--swap"]);
    assert!(err.contains("backup swap"), "{}", err);
    let (_, _, err) = e.run(&["db", "restore", "main", "--from", "/tmp"]);
    assert!(err.contains("undo-migrate"), "{}", err);
    // the usage text lists the two new lines
    let (_, out, _) = e.run(&["backup", "--help"]);
    assert!(out.contains("tfmd backup restore DB") && out.contains("tfmd backup swap DB RESTORE_ID"), "{}", out);
    // nothing was prepared by any of it
    assert!(!e.data().join("main.prepared").exists());
}

#[test]
fn a_refused_restore_is_exit_1_and_says_why() {
    let e = Env::new();
    let s0 = e.backups("main").remove(0);
    for (args, want) in [
        (vec!["backup", "restore", "nonesuch", "--latest"], "nonesuch"),
        (vec!["backup", "restore", "main", "--backup", "20990101-000000"], "backup list"),
        (vec!["backup", "restore", "main", "--before", "0"], "backup list"),
        (vec!["backup", "restore", "main", "--to", "2001-01-01T00:00:00Z"], "oldest"),
        (vec!["backup", "restore", "main", "--to", "2999-01-01T00:00:00Z"], "future"),
        (vec!["backup", "restore", "main", "--latest", "--as", "main"], "already"),
        (vec!["backup", "restore", "main", "--latest", "--as", "system"], "new database"),
        (vec!["backup", "restore", "main", "--latest", "--as", "x.prepared"], "new database"),
        (vec!["backup", "restore", "system", "--latest", "--as", "second"], "system database"),
        (vec!["backup", "swap", "main", "no-such-id", "--yes"], "restore id"),
        (vec!["backup", "swap", "main", &"0".repeat(32), "--yes"], "no prepared copy"),
        (vec!["backup", "swap", "main", &"0".repeat(32)], "terminal"),
        (vec!["backup", "swap", "system", &"0".repeat(32), "--yes"], "--yes is refused"),
    ] {
        let (c, out, err) = e.run(&args);
        assert_eq!(c, 1, "{:?}: {}{}", args, out, err);
        assert!(err.contains(want), "{:?} should say {:?}: {}", args, want, err);
    }
    let _ = s0;
    assert!(!e.data().join("main.prepared").exists());
}

#[test]
fn a_local_time_that_happens_twice_or_not_at_all_is_refused_asking_for_an_offset() {
    let e = Env::new();
    let (c, _, _) = e.run(&["settings", "set", "time_zone", "Europe/Zurich", "--db", "main"]);
    if c != 0 {
        eprintln!("this machine has no zone database: skipped");
        return;
    }
    for (t, word) in [("2026-10-25 02:30", "twice"), ("2026-10-25T02:30:15", "twice"), ("2026-03-29 02:30", "does not happen")] {
        let (c, out, err) = e.run(&["backup", "restore", "main", "--to", t]);
        assert_eq!(c, 1, "{}: {}{}", t, out, err);
        assert!(err.contains(word) && err.contains("offset"), "{}: {}", t, err);
    }
    // with an offset there is nothing to ask: the time is before the only backup, which is the answer
    let (c, _, err) = e.run(&["backup", "restore", "main", "--to", "2026-10-25T02:30:00+02:00"]);
    assert_eq!(c, 1);
    assert!(err.contains("oldest"), "{}", err);
    assert!(!e.data().join("main.prepared").exists());
}

#[test]
fn a_restore_without_the_space_for_it_is_refused_and_leaves_nothing() {
    let e = Env::new();
    let o = e.cmd(&["backup", "restore", "main", "--latest"]).env("TFMD_BACKUP_FREE_BYTES", "1000").stdin(Stdio::null()).output().unwrap();
    assert_eq!(o.status.code(), Some(1));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("free space") && err.contains("bytes"), "{}", err);
    for leftover in ["main.prepared", "main.prepared.partial"] {
        assert!(!e.data().join(leftover).exists(), "{}", leftover);
    }
    // the database still takes a write
    assert_eq!(e.run(&["settings", "set", "time_zone", "+01:00", "--db", "main"]).0, 0);
}

#[test]
fn a_restore_is_prepared_then_swapped_in_and_the_database_is_as_it_was_on_a_new_line_and_quiet() {
    let e = Env::new();
    let s0 = e.backups("main").remove(0);
    // a change after the backup: the time zone
    assert_eq!(e.run(&["settings", "set", "time_zone", "+02:00", "--db", "main"]).0, 0);
    let (_, out, _) = e.run(&["settings", "show", "time_zone", "--db", "main"]);
    assert!(out.contains("+02:00"), "{}", out);
    // prepare to the backup alone
    let p = e.json(&["backup", "restore", "main", "--backup", &s0]);
    assert_eq!((s(&p, "state"), s(&p, "db"), s(&p, "backup")), ("prepared", "main", s0.as_str()));
    let id = s(&p, "restore_id").to_string();
    assert_eq!(id.len(), 32);
    assert!(n(&p, "lost_after") >= 1);
    assert_eq!(n(&p, "last_transaction"), n(&e.json(&["backup", "list", "--db", "main"]).get("items").map(|i| if let Json::Arr(a) = i { a[0].clone() } else { panic!() }).unwrap(), "archive_position"));
    // the text form tells the next step
    let (c, out, err) = e.run(&["backup", "restore", "main", "--backup", &s0]);
    assert_eq!(c, 0, "{}{}", out, err);
    assert!(out.contains("replaced the prepared copy") && out.contains("next: tfmd backup swap main "), "{}", out);
    let id = out.split("restore id ").nth(1).and_then(|r| r.split_whitespace().next()).unwrap().to_string();
    // the status shows the prepared copy
    let st = main_status(&e);
    assert_eq!(s(st.get("prepared").unwrap(), "restore_id"), id);
    assert_eq!(n(&st, "line"), 0);
    // not at a terminal and without --yes: refused, nothing changed
    let (c, _, err) = e.run(&["backup", "swap", "main", &id]);
    assert_eq!(c, 1, "{}", err);
    assert!(err.contains("--yes"), "{}", err);
    assert!(e.run(&["settings", "show", "time_zone", "--db", "main"]).1.contains("+02:00"));
    // --yes swaps
    let (c, out, err) = e.run(&["backup", "swap", "main", &id, "--yes"]);
    assert_eq!(c, 0, "{}{}", out, err);
    assert!(out.contains("swapped main") && out.contains("a verified backup of the new line was made"), "{}", out);
    let (_, out, _) = e.run(&["settings", "show", "time_zone", "--db", "main"]);
    assert!(out.contains("UTC"), "the zone is as it was at the backup: {}", out);
    let (_, out, _) = e.run(&["settings", "show", "jobs_paused", "--db", "main"]);
    assert!(out.contains("true"), "the database starts quiet: {}", out);
    // the old data is kept, the line is 1, the prepared copy and the journal are gone, the status says it started quiet
    let kept: Vec<String> = std::fs::read_dir(e.data()).unwrap().flatten().map(|d| d.file_name().to_string_lossy().into_owned()).filter(|f| f.starts_with("main.before-restore-")).collect();
    assert_eq!(kept.len(), 1, "{:?}", kept);
    for gone in ["main.prepared", "main.swap.intent", "main.prepared.partial"] {
        assert!(!e.data().join(gone).exists(), "{}", gone);
    }
    let st = main_status(&e);
    assert_eq!(n(&st, "line"), 1);
    assert!(matches!(st.get("prepared"), Some(Json::Null)));
    match st.get("before_restore") {
        Some(Json::Arr(a)) => assert_eq!(s(&a[0], "folder"), kept[0]),
        _ => panic!(),
    }
    assert!(st.to_text().contains("restored_quiet"), "{}", st.to_text());
    // the id is used up, and the audit holds the whole story
    let (c, _, _) = e.run(&["backup", "swap", "main", &id, "--yes"]);
    assert_eq!(c, 1);
    let (c, out, err) = e.run(&["audit", "verify", "--db", "main"]);
    assert_eq!(c, 0, "the audit chain verifies across the fork: {}{}", out, err);
    // the backups: the one of the new line, and the old ones kept
    let l = e.json(&["backup", "list", "--db", "main"]);
    let items = match l.get("items") {
        Some(Json::Arr(a)) => a.clone(),
        _ => panic!(),
    };
    assert_eq!(n(&items[0], "line"), 1);
    assert!(items.iter().all(|i| matches!(i.get("abandoned"), Some(Json::Bool(_)))));
    // turning the jobs back on ends the quiet health entry
    assert_eq!(e.run(&["settings", "set", "jobs_paused", "false", "--db", "main"]).0, 0);
    assert!(!main_status(&e).to_text().contains("restored_quiet"));
}

#[test]
fn a_copy_made_with_as_is_a_database_of_its_own_and_quiet() {
    let e = Env::new();
    let s0 = e.backups("main").remove(0);
    let c = e.json(&["backup", "restore", "main", "--backup", &s0, "--as", "second"]);
    assert_eq!((s(&c, "state"), s(&c, "as")), ("copied", "second"));
    assert!(matches!(c.get("restore_id"), Some(Json::Null)) && matches!(c.get("expires_at"), Some(Json::Null)));
    assert!(e.data().join("second.tfmd").is_file() && !e.data().join("second.prepared").exists());
    let (_, out, _) = e.run(&["settings", "show", "jobs_paused", "--db", "second"]);
    assert!(out.contains("true"), "{}", out);
    assert!(e.backups("second").len() == 1, "{:?}: the copy has its first backup", e.backups("second"));
    // listed among the databases the nightly backup covers; `audit verify` holds on its new journal
    let (c, out, err) = e.run(&["audit", "verify", "--db", "second"]);
    assert_eq!(c, 0, "{}{}", out, err);
    // `--from DIR`: the backups carried to another folder make a database too
    let carried = e.root.join("carried");
    std::fs::create_dir_all(&carried).unwrap();
    let cp = Command::new("cp").arg("-r").arg(e.data().join("backups").join("main")).arg(&carried).output().unwrap();
    assert!(cp.status.success());
    let f = e.json(&["backup", "restore", "main", "--latest", "--from", carried.to_str().unwrap(), "--as", "far"]);
    assert_eq!(s(&f, "as"), "far");
    assert!(e.data().join("far.tfmd").is_file());
}

#[test]
fn the_word_swap_is_typed_at_a_terminal_and_anything_else_leaves_the_database_as_it_is() {
    let e = Env::new();
    let s0 = e.backups("main").remove(0);
    assert_eq!(e.run(&["settings", "set", "time_zone", "+02:00", "--db", "main"]).0, 0);
    let p = e.json(&["backup", "restore", "main", "--backup", &s0]);
    let id = s(&p, "restore_id").to_string();
    let Some((c, out)) = e.at_terminal(&["backup", "swap", "main", &id], "no\n") else { return };
    assert_eq!(c, 1, "{}", out);
    assert!(out.contains("transaction(s) made after it will no longer be in the database"), "the count is shown first: {}", out);
    assert!(out.contains("Not changed"), "{}", out);
    assert!(e.run(&["settings", "show", "time_zone", "--db", "main"]).1.contains("+02:00"));
    let (c, out) = e.at_terminal(&["backup", "swap", "main", &id], "swap\n").unwrap();
    assert_eq!(c, 0, "{}", out);
    assert!(e.run(&["settings", "show", "time_zone", "--db", "main"]).1.contains("UTC"));
}

#[test]
fn the_system_database_is_prepared_with_its_difference_and_swapped_only_by_the_typed_word_with_the_server_stopped() {
    let e = Env::new();
    // a person who is in the backup, then a second one that is not
    let (c, out, err) = e.run(&["backup", "now", "system"]);
    assert_eq!(c, 0, "{}{}", out, err);
    let (c, out, err) = e.run(&["user", "add", "late", "--generate-password"]);
    assert_eq!(c, 0, "{}{}", out, err);
    let p = e.json(&["backup", "restore", "system", "--latest"]);
    let d = p.get("security_difference").unwrap();
    for k in ["people", "grants", "tokens", "settings"] {
        assert!(matches!(d.get(k), Some(Json::Arr(_))), "{}: {}", k, d.to_text());
    }
    assert!(d.get("kept_live").is_some());
    let id = s(&p, "restore_id").to_string();
    // not by --yes, not by --exactly, not without the word
    for extra in [vec!["--yes"], vec!["--exactly", "--yes"]] {
        let mut a = vec!["backup", "swap", "system", &id];
        a.extend(extra);
        assert_eq!(e.run(&a).0, 1);
    }
    let (c, _, err) = e.run(&["backup", "swap", "system", &id]);
    assert_eq!(c, 1, "{}", err);
    assert!(err.contains("terminal"), "{}", err);
    // typed at a terminal, the swap is made; the person added after the backup is not lost (the live system's people stay)
    let Some((c, out)) = e.at_terminal(&["backup", "swap", "system", &id], "swap\n") else { return };
    assert_eq!(c, 0, "{}", out);
    let (c, out, err) = e.run(&["user", "list"]);
    assert_eq!(c, 0, "{}{}", out, err);
    assert!(out.contains("boss") && out.contains("late"), "the live people stay: {}", out);
    let (c, out, err) = e.run(&["backup", "verify", "system"]);
    assert_eq!(c, 0, "{}{}", out, err);
    let l = e.json(&["backup", "list", "--db", "system"]);
    match l.get("items") {
        Some(Json::Arr(a)) => assert_eq!(n(&a[0], "line"), 1),
        _ => panic!(),
    }
    assert!(std::fs::read_dir(e.data()).unwrap().flatten().any(|d| d.file_name().to_string_lossy().starts_with("system.before-restore-")));
}
