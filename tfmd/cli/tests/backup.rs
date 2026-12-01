// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd backup ...` on the real binary: now, list, verify (exit 0 / 1 / 2), prune, schedule, status, security; the first
//! backup of a new database; the refusal for space; a backup as a database; the same commands through a running server.
//! Every test works in a scratch directory.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use text::json::Json;

static N: AtomicU32 = AtomicU32::new(0);
const BIN: &str = env!("CARGO_BIN_EXE_tfmd");

/// After `script` ends, wait until the `tfmd` it started (its pid written to `pidfile`) has ended too: under load it can outlive
/// `script` a moment and still hold the system database.  Fails the test rather than go on if it is still there after 10 s.
fn wait_tfmd_gone(pidfile: &Path) {
    let Ok(t) = std::fs::read_to_string(pidfile) else { return };
    let proc = format!("/proc/{}", t.trim());
    let start = Instant::now();
    while Path::new(&proc).exists() {
        assert!(start.elapsed() < Duration::from_secs(10), "the tfmd started under `script` (pid {}) is still running 10 s after `script` ended", t.trim());
        std::thread::sleep(Duration::from_millis(20));
    }
}

struct Env {
    root: PathBuf,
}

impl Env {
    fn new() -> Env {
        let root = PathBuf::from(format!("/tmp/tfmd-bkcli-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = db::backup::make::remove_tree(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(root.join("master.key")).unwrap();
        f.write_all(format!("{}\n", "cd".repeat(32)).as_bytes()).unwrap();
        let e = Env { root };
        let (c, out, err) = e.run(&["user", "add", "boss", "--admin", "--generate-password"]);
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
        let o = self.cmd(args).output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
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

fn items(out: &str) -> Vec<Json> {
    match text::json::parse(out.trim()).unwrap_or_else(|e| panic!("not JSON ({}): {}", e, out)) {
        Json::Obj(o) => match o.into_iter().find(|(k, _)| k == "items") {
            Some((_, Json::Arr(a))) => a,
            _ => panic!("no items in {}", out),
        },
        _ => panic!("{}", out),
    }
}

fn s<'a>(j: &'a Json, k: &str) -> &'a str {
    auth::jx::Get::str(j, k).unwrap_or("")
}

#[test]
fn a_new_database_has_its_first_backup_and_now_list_verify_status_and_schedule_say_so() {
    let e = Env::new();
    let (c, out, err) = e.run(&["db", "create", "main"]);
    assert_eq!(c, 0, "{}{}", out, err);
    assert!(out.contains("first backup of main"), "{}", out);
    assert_eq!(e.backups("main").len(), 1);
    // `now`: no argument names --all and is a usage error; a name that is no name is too
    let (c, _, err) = e.run(&["backup", "now"]);
    assert_eq!(c, 2);
    assert!(err.contains("--all"), "{}", err);
    assert_eq!(e.run(&["backup", "now", "../x"]).0, 2);
    assert_eq!(e.run(&["backup", "now", "nonesuch"]).0, 1);
    assert!(!e.data().join("backups/nonesuch").exists());
    // --all: the system database last
    std::thread::sleep(Duration::from_millis(1100));
    let (c, out, err) = e.run(&["backup", "now", "--all", "--format", "json"]);
    assert_eq!(c, 0, "{}{}", out, err);
    let made = items(&out);
    assert_eq!(made.iter().map(|m| s(m, "db")).collect::<Vec<_>>(), vec!["main", "system"]);
    assert!(made.iter().all(|m| s(m, "state") == "verified" && s(m, "security") == "sealed"));
    // list
    let (c, out, _) = e.run(&["backup", "list", "--format", "json"]);
    assert_eq!(c, 0);
    let l = items(&out);
    assert_eq!(l.len(), 3, "{}", out);
    let (c, out, _) = e.run(&["backup", "list", "--db", "main"]);
    assert_eq!(c, 0);
    assert_eq!(out.lines().count(), 2, "{}", out);
    // the files are what `sha256sum -c` reads
    let first = e.backups("main")[0].clone();
    let dir = e.data().join("backups/main").join(&first);
    if let Ok(o) = Command::new("sha256sum").arg("-c").arg("SHA256SUMS").current_dir(&dir).output() {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));
    }
    // verify: 0
    assert_eq!(e.run(&["backup", "verify", "main"]).0, 0);
    assert_eq!(e.run(&["backup", "verify", "main", &first]).0, 0);
    assert_eq!(e.run(&["backup", "verify", "main", "not-a-stamp"]).0, 2);
    assert_eq!(e.run(&["backup", "verify", "nonesuch"]).0, 1, "a name that fits the pattern but has no backups is a refusal");
    assert_eq!(e.run(&["backup", "verify", "../x"]).0, 2, "a name that does not fit the pattern never reaches a path");
    // status and schedule
    let (c, out, _) = e.run(&["backup", "status", "--format", "json"]);
    assert_eq!(c, 0);
    assert!(out.contains("\"databases\":[") && out.contains("\"last_drill\":null"), "{}", out);
    let (c, out, _) = e.run(&["backup", "schedule", "--format", "json"]);
    assert_eq!(c, 0);
    let j = text::json::parse(out.trim()).unwrap();
    assert_eq!((s(&j, "time"), s(&j, "missed"), s(&j, "security")), ("03:30", "run once", "sealed"));
    let next = s(&j, "next_at");
    assert!(next.contains("T03:30:00") && (next.ends_with('Z') || next[next.len() - 6..].contains(':')), "{}", next);
}

#[test]
fn verify_tells_wrong_from_could_not_be_checked() {
    let e = Env::new();
    assert_eq!(e.run(&["db", "create", "main"]).0, 0);
    let stamp = e.backups("main")[0].clone();
    let dir = e.data().join("backups/main").join(&stamp);
    // one byte changed in the data file: checked and wrong, exit 1, the folder is FAILED-STAMP
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let data = dir.join("main.tfmd");
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut b = std::fs::read(&data).unwrap();
    let at = b.len() / 2;
    b[at] ^= 0x55;
    std::fs::write(&data, &b).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let (c, out, _) = e.run(&["backup", "verify", "main", &stamp]);
    assert_eq!(c, 1, "{}", out);
    assert_eq!(e.backups("main"), vec![format!("FAILED-{}", stamp)]);
    // listed as FAILED, and the status says what to do
    let (_, out, _) = e.run(&["backup", "list", "--db", "main"]);
    assert!(out.contains("FAILED"), "{}", out);
    let (_, out, _) = e.run(&["backup", "status"]);
    assert!(out.contains("failed_copy") || out.contains("FAILED-"), "{}", out);
    // the byte back: it verifies and has its name again
    let failed = e.data().join("backups/main").join(format!("FAILED-{}", stamp));
    std::fs::set_permissions(&failed, std::fs::Permissions::from_mode(0o700)).unwrap();
    b[at] ^= 0x55;
    std::fs::write(failed.join("main.tfmd"), &b).unwrap();
    std::fs::set_permissions(&failed, std::fs::Permissions::from_mode(0o500)).unwrap();
    assert_eq!(e.run(&["backup", "verify", "main", &stamp]).0, 0);
    assert_eq!(e.backups("main"), vec![stamp.clone()]);
    // a file that cannot be read cannot be checked: exit 2, nothing renamed
    let p = e.data().join("backups/main").join(&stamp).join("main.audit");
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o000)).unwrap();
    let (c, out, _) = e.run(&["backup", "verify", "main", &stamp]);
    assert_eq!(c, 2, "{}", out);
    assert_eq!(e.backups("main"), vec![stamp.clone()]);
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o400)).unwrap();
    assert_eq!(e.run(&["backup", "verify", "main", &stamp]).0, 0);
}

#[test]
fn a_backup_refused_for_space_leaves_no_file_and_the_database_still_takes_a_write() {
    let e = Env::new();
    assert_eq!(e.run(&["db", "create", "main"]).0, 0);
    let before = e.backups("main");
    let o = e.cmd(&["backup", "now", "main"]).env("TFMD_BACKUP_FREE_BYTES", "1000").output().unwrap();
    assert_eq!(o.status.code(), Some(1));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("not enough free space") && err.contains("bytes"), "{}", err);
    assert_eq!(e.backups("main").into_iter().filter(|n| !n.starts_with("LAST-")).collect::<Vec<_>>(), before, "no folder, partial or whole");
    // the live database still accepts a write, and its backup status carries the reason
    assert_eq!(e.run(&["user", "add", "bob", "--generate-password"]).0, 0);
    let (_, out, _) = e.run(&["backup", "status"]);
    assert!(out.contains("failed") && out.contains("free space"), "{}", out);
    // and a later backup works and clears it
    std::thread::sleep(Duration::from_millis(1100));
    assert_eq!(e.run(&["backup", "now", "main"]).0, 0);
    let (_, out, _) = e.run(&["backup", "status"]);
    assert!(!out.contains("the last attempt"), "{}", out);
}

#[test]
fn prune_after_a_verified_backup_with_its_dry_run_as_of_and_keep_min_never_zero() {
    let e = Env::new();
    assert_eq!(e.run(&["db", "create", "main"]).0, 0);
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(1100));
        assert_eq!(e.run(&["backup", "now", "main"]).0, 0);
    }
    assert_eq!(e.backups("main").len(), 4);
    // keep-min 0 is refused, in either order of the flags
    let (c, _, err) = e.run(&["backup", "prune", "--keep-min", "0"]);
    assert_eq!(c, 1);
    assert!(err.contains("keep-min 0"), "{}", err);
    assert_eq!(e.run(&["backup", "prune", "--keep-days", "1", "--keep-min", "0"]).0, 1);
    // as it is now nothing is removed (the days), and a dry run says what a run in a month would remove
    let (c, out, _) = e.run(&["backup", "prune", "main", "--dry-run", "--as-of", "2099-01-01T00:00:00Z", "--keep-min", "2", "--format", "json"]);
    assert_eq!(c, 0, "{}", out);
    let it = items(&out);
    let remove = match auth::jx::Get::get(&it[0], "remove") {
        Some(Json::Arr(a)) => a.len(),
        _ => panic!(),
    };
    assert_eq!(remove, 2, "{}", out);
    assert_eq!(e.backups("main").len(), 4, "a dry run reads only");
    assert_eq!(e.run(&["backup", "prune", "--as-of", "2099-01-01T00:00:00Z"]).0, 2, "--as-of is for --dry-run");
    // the run itself: one-run override, only after the newest verifies
    let (c, out, err) = e.run(&["backup", "prune", "main", "--keep-days", "1", "--keep-min", "2"]);
    assert_eq!(c, 0, "{}{}", out, err);
    assert_eq!(e.backups("main").len(), 4, "nothing is a day old yet");
    assert_eq!(e.run(&["backup", "verify", "main"]).0, 0);
}

#[test]
fn open_backups_are_refused_by_the_settings_and_a_pipe_and_set_at_a_terminal_after_the_warning() {
    let e = Env::new();
    assert_eq!(e.run(&["db", "create", "main"]).0, 0);
    // the settings: refused, naming the terminal
    let (c, _, err) = e.run(&["settings", "set", "backup_security", "open"]);
    assert_eq!(c, 1);
    assert!(err.contains("terminal"), "{}", err);
    // a pipe is not a terminal
    let o = e.cmd(&["backup", "security", "open"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let out = o.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("terminal"));
    // a hand-typed mark does not pass it either
    let o = e.cmd(&["backup", "security", "open", "--typed-open"]).stdin(Stdio::null()).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    let (_, out, _) = e.run(&["settings", "show", "backup_security"]);
    assert_eq!(out.trim(), "sealed");
    // at a terminal: the warning, then anything but `open` leaves it as it was
    let script = |input: &str| -> (i32, String) {
        let mut cmd = Command::new("script");
        let pidfile = e.root.join("terminal.pid");
        let _ = std::fs::remove_file(&pidfile);
        let line = format!("echo $$ > {}; exec {} backup security open --data-dir {} --key-file {}", pidfile.display(), BIN, e.data().display(), e.key().display());
        cmd.args(["-qec", &line, "/dev/null"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut ch = cmd.spawn().unwrap();
        ch.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let o = ch.wait_with_output().unwrap();
        wait_tfmd_gone(&pidfile);
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned())
    };
    if Command::new("script").arg("--version").output().is_ok() {
        let (_, out) = script("no\n");
        assert!(out.contains("anyone who gets a copy of a backup can read everything in it"), "{}", out);
        assert!(out.contains("sealed backups"), "{}", out);
        let (_, out, _) = e.run(&["settings", "show", "backup_security"]);
        assert_eq!(out.trim(), "sealed", "anything but open changes nothing");
        let (c, out) = script("open\n");
        assert_eq!(c, 0, "{}", out);
        let (_, out, _) = e.run(&["settings", "show", "backup_security"]);
        assert!(out.starts_with("open"), "{}", out);
        // from now on every backup is open and listed so, with a health entry
        std::thread::sleep(Duration::from_millis(1100));
        assert_eq!(e.run(&["backup", "now", "main"]).0, 0);
        let (_, out, _) = e.run(&["backup", "list", "--db", "main"]);
        assert!(out.lines().next().unwrap().ends_with("open"), "{}", out);
        let newest = e.backups("main").pop().unwrap();
        assert!(e.data().join("backups/main").join(&newest).join("KEY").is_file());
        assert_eq!(e.run(&["backup", "verify", "main", &newest]).0, 0);
        let (_, out, _) = e.run(&["backup", "status"]);
        assert!(out.contains("open_backups"), "{}", out);
        // back to sealed, and the open ones can be removed early once a sealed one stands in for them
        let (c, out, _) = e.run(&["backup", "security", "sealed"]);
        assert_eq!(c, 0);
        assert!(out.contains("prune --open"), "{}", out);
        // the sealed backup made at creation stands in for the open one: a dry run says it would go, and removes nothing
        let (_, out, _) = e.run(&["backup", "prune", "--open", "--dry-run", "main"]);
        assert!(out.contains("would remove") && out.contains("open backup"), "{}", out);
        assert_eq!(e.backups("main").len(), 2);
        assert_eq!(e.run(&["backup", "prune", "--open", "main"]).0, 0);
        assert_eq!(e.backups("main").len(), 1, "{:?}", e.backups("main"));
    }
}

#[test]
fn a_file_inside_a_backup_is_never_opened_as_a_database_and_the_backup_still_verifies() {
    let e = Env::new();
    assert_eq!(e.run(&["db", "create", "main"]).0, 0);
    let stamp = e.backups("main")[0].clone();
    let dir = e.data().join("backups/main").join(&stamp);
    let o = Command::new(BIN).arg("dump").arg(dir.join("main.tfmd")).arg("--key-file").arg(e.key()).output().unwrap();
    assert_ne!(o.status.code(), Some(0));
    let msg = String::from_utf8_lossy(&o.stderr).into_owned() + &String::from_utf8_lossy(&o.stdout);
    assert!(msg.contains("backup"), "{}", msg);
    let (c, _, err) = e.run_in(&["db", "check-ids", "main"], &dir);
    assert_ne!(c, 0);
    assert!(err.contains("backup"), "{}", err);
    assert_eq!(e.run(&["backup", "verify", "main"]).0, 0);
    // no file was made beside the backup's files
    assert_eq!(e.backups("main"), vec![stamp.clone()]);
    let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, vec!["MANIFEST", "SHA256SUMS", "main.audit", "main.key", "main.tfmd", "main.wal-archive"]);
}

#[test]
fn round_two_the_refusals_name_what_there_is_and_a_failure_shows_in_the_status() {
    let e = Env::new();
    assert_eq!(e.run(&["db", "create", "main"]).0, 0);
    // B1: an unknown database names the ones there are
    let (c, _, err) = e.run(&["backup", "now", "nosuchdb"]);
    assert_eq!(c, 1);
    assert!(err.contains("the databases here: main, system"), "{}", err);
    // B4: a scope naming a database that is not there is refused, naming the ones there are
    let (c, _, err) = e.run(&["settings", "set", "backup_scope", "nosuchdb"]);
    assert_eq!(c, 1, "{}", err);
    assert!(err.contains("main") && err.contains("system"), "{}", err);
    assert_eq!(e.run(&["settings", "set", "backup_scope", "main"]).0, 0);
    assert_eq!(e.run(&["settings", "reset", "backup_scope"]).0, 0);
    // B2: the backup folder of main cannot be used (a file is in its place): the failure is in `backup status` all the same
    db::backup::make::remove_tree(&e.data().join("backups/main")).unwrap();
    std::fs::write(e.data().join("backups/main"), b"not a folder").unwrap();
    let (c, _, err) = e.run(&["backup", "now", "main"]);
    assert_eq!(c, 1, "{}", err);
    let (_, out, _) = e.run(&["backup", "status"]);
    assert!(out.contains("failed:") && out.contains("the last attempt"), "{}", out);
    let (_, out, _) = e.run(&["backup", "status", "--format", "json"]);
    assert!(out.contains("\"code\":\"failed\""), "{}", out);
    std::fs::remove_file(e.data().join("backups/main")).unwrap();
    // and a backup that then works clears it
    assert_eq!(e.run(&["backup", "now", "main"]).0, 0);
    let (_, out, _) = e.run(&["backup", "status"]);
    assert!(!out.contains("the last attempt"), "{}", out);
}

#[test]
fn round_two_keep_days_zero_is_legal_and_a_verify_without_a_key_could_not_be_checked() {
    let e = Env::new();
    assert_eq!(e.run(&["db", "create", "main"]).0, 0);
    for _ in 0..2 {
        std::thread::sleep(Duration::from_millis(1100));
        assert_eq!(e.run(&["backup", "now", "main"]).0, 0);
    }
    assert_eq!(e.backups("main").len(), 3);
    // B7: no key file, or another master key: exit 2 and nothing renamed
    let before = e.backups("main");
    let stamp = before[0].clone();
    let o = Command::new(BIN).args(["backup", "verify", "main", &stamp, "--data-dir"]).arg(e.data()).arg("--key-file").arg(e.root.join("no-such.key")).output().unwrap();
    assert_eq!(o.status.code(), Some(2), "{}", String::from_utf8_lossy(&o.stderr));
    let other = e.root.join("other.key");
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&other).unwrap();
    f.write_all(format!("{}\n", "ef".repeat(32)).as_bytes()).unwrap();
    drop(f);
    let o = Command::new(BIN).args(["backup", "verify", "main", &stamp, "--data-dir"]).arg(e.data()).arg("--key-file").arg(&other).output().unwrap();
    assert_eq!(o.status.code(), Some(2), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(e.backups("main"), before);
    // B3: --keep-days 0 with a keep-min of 2 keeps exactly the newest two; keep-min 0 is still refused
    assert_eq!(e.run(&["backup", "prune", "--keep-days", "0", "--keep-min", "0"]).0, 1);
    let (c, out, err) = e.run(&["backup", "prune", "main", "--keep-days", "0", "--keep-min", "2"]);
    assert_eq!(c, 0, "{}{}", out, err);
    assert_eq!(e.backups("main").len(), 2, "{:?}", e.backups("main"));
    assert!(!e.backups("main").contains(&stamp), "the oldest went");
}

impl Env {
    /// As `run`, with another directory as the data directory (a backup's own folder).
    fn run_in(&self, args: &[&str], data: &Path) -> (i32, String, String) {
        let o = Command::new(BIN).args(args).arg("--data-dir").arg(data).arg("--key-file").arg(self.key()).output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    }
}

#[test]
fn the_same_commands_run_inside_a_serving_tfmd_which_makes_the_backups_of_databases_it_has_open() {
    let e = Env::new();
    assert_eq!(e.run(&["db", "create", "main"]).0, 0);
    let sock = e.root.join("tfmd.sock");
    let mut child = Command::new(BIN)
        .args(["serve", "--port", "0", "--socket"])
        .arg(&sock)
        .arg("--data-dir")
        .arg(e.data())
        .arg("--key-file")
        .arg(e.key())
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
    std::thread::sleep(Duration::from_millis(1100));
    let (c, out, errs) = e.run(&["backup", "now", "main", "system"]);
    assert_eq!(c, 0, "{}{}", out, errs);
    assert_eq!(out.lines().count(), 2, "{}", out);
    assert_eq!(e.run(&["backup", "verify", "main"]).0, 0);
    // a new database made while it serves gets its first backup too
    let (c, out, errs) = e.run(&["db", "create", "second"]);
    assert_eq!(c, 0, "{}{}", out, errs);
    assert!(out.contains("first backup of second"), "{}", out);
    // the terminal rule holds through it: the command is refused unless the client typed it
    assert_eq!(e.run(&["backup", "security", "open"]).0, 2);
    unsafe {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        kill(child.id() as i32, 15);
    }
    let _ = child.wait();
}
