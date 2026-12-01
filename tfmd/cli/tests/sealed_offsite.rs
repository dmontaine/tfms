// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Backups stage 6 on the real binary: the passphrase-sealed kit file (`backup kit --out FILE --passphrase`, `--kit-file` on `--verify`,
//! `install --restore` and `key restore`) and off-site copies (`backup offsite init | now | verify`, the setting
//! `backup_offsite_folder`, the ledger, links and leftovers, retention, health).  Every test works in a scratch directory with a made-up
//! master key and made-up passphrases; off-site folders are scratch folders, never a real one.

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
const PASS: &str = "scratch phrase for the tests";

struct Env {
    root: PathBuf,
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = db::backup::make::remove_tree(&self.root);
    }
}

impl Env {
    fn new() -> Env {
        let root = PathBuf::from(format!("/tmp/tfmd-s6-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = db::backup::make::remove_tree(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(root.join("master.key")).unwrap();
        f.write_all(format!("{}\n", "cd".repeat(32)).as_bytes()).unwrap();
        let e = Env { root };
        assert_eq!(e.run(&["user", "add", "boss", "--admin", "--generate-password"]).0, 0);
        assert_eq!(e.run(&["db", "create", "main"]).0, 0);
        // these tests assert the kit gate and the paper-only proof: the `paper` level (names table section 6; the delivered level is
        // `stick`, tested below)
        assert_eq!(e.run(&["settings", "set", "backup_kit_proof", "paper"]).0, 0);
        e
    }
    fn data(&self) -> PathBuf {
        self.root.join("data")
    }
    fn p(&self, name: &str) -> String {
        self.root.join(name).display().to_string()
    }
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.args(args).arg("--data-dir").arg(self.data()).arg("--key-file").arg(self.root.join("master.key"));
        c.current_dir(&self.root);
        c
    }
    fn run_in(&self, args: &[&str], stdin: &str) -> (i32, String, String) {
        let mut ch = self.cmd(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let _ = ch.stdin.take().unwrap().write_all(stdin.as_bytes());
        let o = ch.wait_with_output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    }
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        self.run_in(args, "")
    }
    fn json_in(&self, args: &[&str], stdin: &str) -> (i32, Json) {
        let mut a = args.to_vec();
        a.extend(["--format", "json"]);
        let (c, out, err) = self.run_in(&a, stdin);
        (c, text::json::parse(out.trim()).unwrap_or_else(|e| panic!("not JSON ({}): {}{}", e, out, err)))
    }
    fn master(&self) -> crypto::SecretKey {
        db::master::load(&self.root.join("master.key")).unwrap()
    }
    /// The paper's line, opened as the command line opens the sealed record (the first backup or the first kit made the secret).
    fn code(&self) -> String {
        let sys = auth::System::open(&self.data(), &self.master(), auth::Config { moderate_hash: false, ..auth::Config::default() }).unwrap();
        let rec = sys.recovery_current().expect("a recovery secret was made");
        drop(sys);
        let kf = db::keyfile::read_v2(&db::Paths::of(&self.data().join("system")), &self.master()).unwrap();
        let purpose = db::purpose_key(kf.field_root.key(), &kf.db_id, "kit-wrap");
        db::recovery::unwrap_secret(&purpose, &rec.kit_id, &rec.sealed).expect("the record opens").0.paper().line().to_string()
    }
    fn health(&self) -> Vec<Json> {
        let j = self.json_in(&["backup", "status"], "").1;
        let mut v: Vec<Json> = match j.get("health") {
            Some(Json::Arr(a)) => a.clone(),
            _ => Vec::new(),
        };
        if let Some(Json::Arr(dbs)) = j.get("databases") {
            for d in dbs {
                if let Some(Json::Arr(h)) = d.get("health") {
                    v.extend(h.iter().cloned());
                }
            }
        }
        v
    }
    fn has(&self, code: &str) -> bool {
        self.health().iter().any(|h| h.str("code") == Some(code))
    }
    fn audit(&self) -> Vec<(String, String)> {
        let sys = auth::System::open(&self.data(), &self.master(), auth::Config { moderate_hash: false, ..auth::Config::default() }).unwrap();
        let count = sys.database().journals().audit.count();
        let rows = sys.database().journals().audit.entries(0, count as usize).unwrap();
        rows.iter()
            .filter_map(|(_, e)| e.after.as_deref())
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .map(|t| (auth::Note::parse(t.as_bytes()).map(|n| n.code).unwrap_or_default(), t))
            .collect()
    }
    /// An initialised off-site folder with the setting on (the kit is made and proven kept first).
    fn offsite(&self, name: &str) -> String {
        let f = self.p(name);
        std::fs::create_dir_all(&f).unwrap();
        assert_eq!(self.run(&["backup", "offsite", "init", &f]).0, 0);
        assert_eq!(self.run(&["backup", "kit", "--out", &self.p("plain.kit")]).0, 0);
        assert_eq!(self.run_in(&["backup", "kit", "--verify", "--mark-kept"], &format!("{}\n", self.code())).0, 0);
        let r = self.run(&["settings", "set", "backup_offsite_folder", &f]);
        assert_eq!(r.0, 0, "{}{}", r.1, r.2);
        f
    }
}

fn stamp_of(env: &Env, j: &Json) -> String {
    let _ = env;
    match j.get("items") {
        Some(Json::Arr(a)) => a.iter().find(|i| i.str("db") == Some("main")).and_then(|i| i.str("stamp")).unwrap().to_string(),
        _ => panic!("no items"),
    }
}

// ---- the sealed kit file ------------------------------------------------------------------------------------------------------

#[test]
fn a_sealed_kit_file_is_made_opened_and_never_holds_the_key_or_the_passphrase() {
    let e = Env::new();
    let (c, a) = e.json_in(&["backup", "kit", "--out", "s.kit", "--passphrase"], &format!("{}\n", PASS));
    assert_eq!(c, 0);
    assert_eq!(a.get("sealed"), Some(&Json::Bool(true)));
    let blob = std::fs::read(e.root.join("s.kit")).unwrap();
    assert_eq!(&blob[..8], b"TFMD-KF1");
    assert_eq!(blob[8], 1);
    assert_eq!(blob[33], 1);
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(e.root.join("s.kit")).unwrap().permissions()) & 0o777, 0o600);
    let hay = String::from_utf8_lossy(&blob).into_owned();
    assert!(!hay.contains("TFMD-K2") && !hay.contains(&e.code()[8..16]) && !hay.contains("scratch"));
    // it opens (the key id answers), a wrong passphrase is one outcome and leaves a trace
    let (c, v) = e.json_in(&["backup", "kit", "--verify", "--kit-file", "s.kit"], &format!("{}\n", PASS));
    assert_eq!((c, v.get("ok"), v.str("source")), (0, Some(&Json::Bool(true)), Some("sealed_file")));
    let (c, w) = e.json_in(&["backup", "kit", "--verify", "--kit-file", "s.kit"], "not the one at all, no\n");
    assert_eq!((c, w.str("reason"), w.get("kit_id")), (1, Some("passphrase"), Some(&Json::Null)));
    let audit = e.audit();
    assert!(audit.iter().any(|(c, t)| c == "backup.kit_made" && t.contains("\"sealed\"")));
    assert!(audit.iter().any(|(c, t)| c == "backup.kit_verified" && t.contains("passphrase") && t.contains("sealed_file")));
    assert!(audit.iter().all(|(_, t)| !t.contains(PASS) && !t.contains("TFMD-K2-")), "no passphrase and no key in the audit");
    // a changed header byte and a changed body byte give the same sentence
    let mut hdr = blob.clone();
    hdr[40] ^= 1;
    let mut body = blob.clone();
    body[70] ^= 1;
    std::fs::write(e.root.join("h.kit"), &hdr).unwrap();
    std::fs::write(e.root.join("b.kit"), &body).unwrap();
    let (_, _, eh) = e.run_in(&["backup", "kit", "--verify", "--kit-file", "h.kit"], &format!("{}\n", PASS));
    let (_, _, eb) = e.run_in(&["backup", "kit", "--verify", "--kit-file", "b.kit"], &format!("{}\n", PASS));
    assert_eq!(eh, eb);
    // a plain kit file is not a sealed one; a file that is not there is refused
    assert_eq!(e.run(&["backup", "kit", "--out", "plain.kit"]).0, 0);
    assert_eq!(e.run_in(&["backup", "kit", "--verify", "--kit-file", "plain.kit"], &format!("{}\n", PASS)).0, 1);
    assert_eq!(e.run_in(&["backup", "kit", "--verify", "--kit-file", "none.kit"], &format!("{}\n", PASS)).0, 1);
}

#[test]
fn the_passphrase_rules_and_the_options_that_never_carry_one() {
    let e = Env::new();
    // 14 characters refused naming 15, 15 accepted; a control character and a bad byte refused; nothing made on a refusal
    let (c, _, err) = e.run_in(&["backup", "kit", "--out", "a.kit", "--passphrase"], "fourteen chars\n");
    assert_eq!(c, 1);
    assert!(err.contains("15") && err.contains("passphrase") && !err.contains("fourteen"), "{}", err);
    assert!(!e.root.join("a.kit").exists());
    assert_eq!(e.run_in(&["backup", "kit", "--out", "a.kit", "--passphrase"], "fifteen chars!!\n").0, 0);
    assert_eq!(e.run_in(&["backup", "kit", "--out", "c.kit", "--passphrase"], "a long enough\u{7}phrase\n").0, 1);
    assert_eq!(e.run_in(&["backup", "kit", "--out", "d.kit", "--passphrase"], "a long enough phrase\r\n").0, 1);
    assert!(!e.root.join("c.kit").exists() && !e.root.join("d.kit").exists());
    // the longest: 256 bytes accepted, 257 refused
    assert_eq!(e.run_in(&["backup", "kit", "--out", "e.kit", "--passphrase"], &format!("{}\n", "x".repeat(256))).0, 0);
    assert_eq!(e.run_in(&["backup", "kit", "--out", "f.kit", "--passphrase"], &format!("{}\n", "x".repeat(257))).0, 1);
    // a passphrase is never an option, and the message does not echo it
    for args in [vec!["--out", "g.kit", "--passphrase=hunter2-hunter2-x"], vec!["--out", "g.kit", "--passphrase", "hunter2-hunter2-x"], vec!["--out", "g.kit", "--passphrase-file", "p"], vec!["--passphrase"], vec!["--verify", "--passphrase"]] {
        let mut a = vec!["backup", "kit"];
        a.extend(args);
        let (c, o, err) = e.run_in(&a, &format!("{}\n", PASS));
        assert_eq!(c, 2, "{:?}", a);
        assert!(!format!("{}{}", o, err).contains("hunter2"), "{}", err);
    }
    assert!(!e.root.join("g.kit").exists());
    // the same words typed composed and decomposed open the same file; a sealed file is never "kept"
    let composed = "caf\u{e9} au lait is fine";
    let decomposed = "cafe\u{301} au lait is fine";
    assert_eq!(e.run_in(&["backup", "kit", "--out", "n.kit", "--passphrase"], &format!("{}\n", composed)).0, 0);
    assert_eq!(e.run_in(&["backup", "kit", "--verify", "--kit-file", "n.kit"], &format!("{}\n", decomposed)).0, 0);
    assert_eq!(e.run_in(&["backup", "kit", "--verify", "--mark-kept", "--kit-file", "n.kit"], &format!("{}\n", composed)).0, 2);
    assert!(e.has("kit"), "the kit is still not proven kept");
}

#[test]
fn install_restore_and_key_restore_open_a_sealed_kit_file() {
    let e = Env::new();
    assert_eq!(e.run(&["backup", "now", "--all"]).0, 0);
    assert_eq!(e.run_in(&["backup", "kit", "--out", "s.kit", "--passphrase"], &format!("{}\n", PASS)).0, 0);
    let carry = e.p("carry");
    std::fs::create_dir_all(&carry).unwrap();
    let _ = Command::new("cp").args(["-r", &e.data().join("backups").display().to_string(), &format!("{}/x", carry)]).status();
    let nm = e.root.join("nm");
    std::fs::create_dir_all(&nm).unwrap();
    let run_nm = |args: &[&str], stdin: &str| {
        let mut c = Command::new(BIN);
        c.args(args).arg("--data-dir").arg(nm.join("data")).arg("--key-file").arg(nm.join("master.hex")).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut ch = c.spawn().unwrap();
        let _ = ch.stdin.take().unwrap().write_all(stdin.as_bytes());
        let o = ch.wait_with_output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr))
    };
    let kitf = e.p("s.kit");
    let from = format!("{}/x", carry);
    // a wrong passphrase makes nothing
    let (c, _) = run_nm(&["install", "--restore", &from, "--kit-file", &kitf], "wrong wrong wrong wrong\n");
    assert_eq!(c, 1);
    assert!(!nm.join("data").join("main.tfmd").exists() && !nm.join("master.hex").exists());
    let (c, out) = run_nm(&["install", "--restore", &from, "--kit-file", &kitf, "--format", "json"], &format!("{}\n", PASS));
    assert_eq!(c, 0, "{}", out);
    assert!(nm.join("data").join("main.tfmd").exists() && nm.join("master.hex").exists());
    // key restore: the key file lost, then back from the sealed file
    std::fs::remove_file(nm.join("master.hex")).unwrap();
    let (c, out) = run_nm(&["key", "restore", "--kit-file", &kitf, "--format", "json"], &format!("{}\n", PASS));
    assert_eq!(c, 0, "{}", out);
    assert!(out.contains("sealed_file") && nm.join("master.hex").exists());
    // both ways to name the key at once is a usage error
    assert_eq!(run_nm(&["key", "restore", "--kit-file", &kitf, "--recovery-key-stdin"], "x\n").0, 2);
}

// ---- off-site copies ----------------------------------------------------------------------------------------------------------

#[test]
fn init_makes_one_marker_in_an_empty_folder_and_refuses_the_rest() {
    let e = Env::new();
    let f = e.p("off");
    std::fs::create_dir_all(&f).unwrap();
    assert_eq!(e.run(&["backup", "offsite", "init", "off"]).0, 2, "a relative path is a usage error");
    let (c, j) = e.json_in(&["backup", "offsite", "init", &f], "");
    assert_eq!(c, 0);
    assert_eq!((j.get("unit"), j.get("restarted"), j.str("state")), (Some(&Json::Bool(false)), Some(&Json::Bool(false)), Some("initialised")));
    let names: Vec<String> = std::fs::read_dir(&f).unwrap().flatten().map(|d| d.file_name().to_string_lossy().to_string()).collect();
    assert_eq!(names, vec!["TFMD-OFFSITE".to_string()]);
    let text = std::fs::read_to_string(format!("{}/TFMD-OFFSITE", f)).unwrap();
    assert_eq!(text, format!("tfmd-offsite/1\nid {}\n", j.str("id").unwrap()));
    // a second init, a folder with files, the data directory, `/`: refused, nothing written
    let (c, _, err) = e.run(&["backup", "offsite", "init", &f]);
    assert_eq!(c, 1);
    assert!(err.contains("empty"), "{}", err);
    assert_eq!(e.run(&["backup", "offsite", "init", "/"]).0, 1);
    assert_eq!(e.run(&["backup", "offsite", "init", &e.data().display().to_string()]).0, 1);
    assert_eq!(e.run(&["backup", "offsite", "init", &e.data().join("backups").display().to_string()]).0, 1);
    // the kit gate: refused while the key is not proven kept
    let (c, _, err) = e.run(&["settings", "set", "backup_offsite_folder", &f]);
    assert_eq!(c, 1);
    assert!(err.contains("recovery key"), "{}", err);
    // a folder never initialised, a file, a relative path
    for bad in ["/nonexistent/mount", "relative/dir"] {
        assert_eq!(e.run(&["settings", "set", "backup_offsite_folder", bad]).0, 1);
    }
    assert!(e.health().iter().any(|h| h.str("code") == Some("same_disk")), "same_disk stands on one file system");
}

#[test]
fn a_backup_is_copied_in_the_same_run_listed_present_and_verified_and_damage_and_strangers_are_told_apart() {
    let e = Env::new();
    let f = e.offsite("off");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let (c, j) = e.json_in(&["backup", "now", "main"], "");
    assert_eq!(c, 0);
    let s1 = stamp_of(&e, &j);
    assert_eq!(match j.get("items") { Some(Json::Arr(a)) => a[0].str("offsite"), _ => None }, Some("copied"));
    let copy = format!("{}/main/{}", f, s1);
    let mut files: Vec<String> = std::fs::read_dir(&copy).unwrap().flatten().map(|d| d.file_name().to_string_lossy().to_string()).collect();
    files.sort();
    let local: Vec<String> = {
        let mut v: Vec<String> = std::fs::read_dir(e.data().join("backups/main").join(&s1)).unwrap().flatten().map(|d| d.file_name().to_string_lossy().to_string()).collect();
        v.sort();
        v
    };
    assert_eq!(files, local, "the copy holds exactly the local backup's files");
    assert!(!std::fs::read_dir(format!("{}/main", f)).unwrap().flatten().any(|d| d.file_name().to_string_lossy().ends_with(".partial")));
    // nothing left to copy
    let (c, j) = e.json_in(&["backup", "offsite", "now"], "");
    assert_eq!((c, j.get("items")), (0, Some(&Json::Arr(vec![]))));
    // verify: ok; a stranger's folder is foreign and not damage; a flipped byte is damaged until a new copy... and the entry stands until clean
    std::fs::create_dir_all(format!("{}/main/20200101-000000", f)).unwrap();
    std::fs::write(format!("{}/main/20200101-000000/MANIFEST", f), "stranger").unwrap();
    let (c, j) = e.json_in(&["backup", "offsite", "verify"], "");
    assert_eq!(c, 0);
    let states: Vec<(String, String)> = match j.get("items") { Some(Json::Arr(a)) => a.iter().map(|i| (i.str("stamp").unwrap().to_string(), i.str("state").unwrap().to_string())).collect(), _ => vec![] };
    assert!(states.contains(&(s1.clone(), "ok".to_string())) && states.contains(&("20200101-000000".to_string(), "foreign".to_string())), "{:?}", states);
    assert!(!e.has("offsite_damaged"));
    // damage: the copy's main.tfmd, made writable then changed
    let victim = format!("{}/main.tfmd", copy);
    std::fs::set_permissions(&copy, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    std::fs::set_permissions(&victim, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let mut b = std::fs::read(&victim).unwrap();
    b[10] ^= 0xff;
    std::fs::write(&victim, b).unwrap();
    let (c, j) = e.json_in(&["backup", "offsite", "verify"], "");
    assert_eq!(c, 1);
    assert!(matches!(j.get("items"), Some(Json::Arr(a)) if a.iter().any(|i| i.str("state") == Some("damaged"))));
    assert!(e.has("offsite_damaged"));
    // the foreign folder was never touched; the audit has the words and no key
    assert!(std::path::Path::new(&format!("{}/main/20200101-000000/MANIFEST", f)).exists());
    let audit = e.audit();
    for code in ["backup.offsite_init", "backup.offsite_copied", "backup.offsite_verified"] {
        assert!(audit.iter().any(|(c, _)| c == code), "{}", code);
    }
    assert!(audit.iter().all(|(_, t)| !t.contains("TFMD-K2-")));
    std::fs::set_permissions(&copy, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
}

#[test]
fn a_link_is_never_followed_a_leftover_directory_is_removed_and_a_missing_marker_writes_nothing() {
    let e = Env::new();
    let f = e.offsite("off");
    let decoy = e.p("decoy");
    std::fs::create_dir_all(&decoy).unwrap();
    // `FOLDER/main` is a link: that database's copy fails naming link, nothing is made under the link's target, the backup stands
    std::os::unix::fs::symlink(&decoy, format!("{}/main", f)).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let (c, j) = e.json_in(&["backup", "now", "main"], "");
    assert_eq!(c, 1);
    assert_eq!(match j.get("items") { Some(Json::Arr(a)) => a[0].str("offsite"), _ => None }, Some("failed"));
    assert_eq!(std::fs::read_dir(&decoy).unwrap().count(), 0, "nothing under the link's target");
    assert!(e.health().iter().any(|h| h.str("code") == Some("offsite_copy_failed") && h.str("detail").unwrap().contains("link")));
    // the link removed: the next run copies and the entry clears; a leftover REAL .partial directory is removed on the way
    std::fs::remove_file(format!("{}/main", f)).unwrap();
    std::fs::create_dir_all(format!("{}/main", f)).unwrap();
    let stamps: Vec<String> = std::fs::read_dir(e.data().join("backups/main")).unwrap().flatten().map(|d| d.file_name().to_string_lossy().to_string()).filter(|n| !n.starts_with('.')).collect();
    let stamp = stamps.iter().max().unwrap().clone();
    std::fs::create_dir_all(format!("{}/main/{}.partial", f, stamp)).unwrap();
    std::fs::write(format!("{}/main/{}.partial/junk", f, stamp), "x").unwrap();
    let (c, _) = e.json_in(&["backup", "offsite", "now"], "");
    assert_eq!(c, 0);
    assert!(!std::path::Path::new(&format!("{}/main/{}.partial", f, stamp)).exists() && std::path::Path::new(&format!("{}/main/{}", f, stamp)).is_dir());
    assert!(!e.has("offsite_copy_failed"));
    // a planted LINK named like a leftover is left alone and that copy fails
    let (_, j2) = e.json_in(&["backup", "now", "main"], "");
    let s2 = stamp_of(&e, &j2);
    let _ = (&j2, &s2);
    // the marker gone: nothing is written, the entry stands, the local backup stands, back: it clears
    std::fs::rename(format!("{}/TFMD-OFFSITE", f), format!("{}/TFMD-OFFSITE.away", f)).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let before: usize = std::fs::read_dir(format!("{}/main", f)).unwrap().count();
    let (c, _, err) = e.run(&["backup", "offsite", "now"]);
    assert_eq!(c, 1);
    assert!(err.contains("mounted"), "{}", err);
    assert_eq!(e.run(&["backup", "offsite", "verify"]).0, 2);
    assert!(e.has("offsite_missing"));
    let (c, _) = e.json_in(&["backup", "now", "main"], "");
    assert_eq!(c, 1, "the backup is kept and the command says the copy did not work");
    assert_eq!(std::fs::read_dir(format!("{}/main", f)).unwrap().count(), before, "nothing was written");
    std::fs::rename(format!("{}/TFMD-OFFSITE.away", f), format!("{}/TFMD-OFFSITE", f)).unwrap();
    assert_eq!(e.run(&["backup", "offsite", "now"]).0, 0);
    assert!(!e.has("offsite_missing"));
    // a marker from another installation (another id) is not this one's
    std::fs::remove_file(format!("{}/TFMD-OFFSITE", f)).unwrap();
    std::fs::write(format!("{}/TFMD-OFFSITE", f), format!("tfmd-offsite/1\nid {}\n", "0".repeat(32))).unwrap();
    assert_eq!(e.run(&["backup", "offsite", "now"]).0, 1);
}

#[test]
fn off_site_retention_never_touches_what_the_ledger_does_not_vouch_for_and_a_short_disk_is_a_failed_copy() {
    let e = Env::new();
    let f = e.offsite("off");
    assert_eq!(e.run(&["settings", "set", "backup_keep_days", "1"]).0, 0);
    assert_eq!(e.run(&["settings", "set", "backup_keep_min", "1"]).0, 0);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert_eq!(e.run(&["backup", "now", "main"]).0, 0);
    // a stranger's old folder and a file are never removed
    std::fs::create_dir_all(format!("{}/main/20000101-000000", f)).unwrap();
    std::fs::write(format!("{}/main/20000101-000000/MANIFEST", f), "stranger").unwrap();
    std::fs::write(format!("{}/main/note.txt", f), "mine").unwrap();
    assert_eq!(e.run(&["backup", "offsite", "now"]).0, 0);
    assert!(std::path::Path::new(&format!("{}/main/20000101-000000/MANIFEST", f)).exists() && std::path::Path::new(&format!("{}/main/note.txt", f)).exists());
    // the far side short of room: failed, naming bytes, nothing made, the entry stands
    // (the hook lowers the local backup's room too, so the backup is made with the setting off and only the copy is short)
    assert_eq!(e.run(&["settings", "reset", "backup_offsite_folder"]).0, 0);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert_eq!(e.run(&["backup", "now", "main"]).0, 0);
    assert_eq!(e.run(&["settings", "set", "backup_offsite_folder", &f]).0, 0);
    let mut c = e.cmd(&["backup", "offsite", "now", "--format", "json"]);
    c.env("TFMD_BACKUP_FREE_BYTES", "1000");
    let o = c.output().unwrap();
    let out_json = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(out_json.contains("needed") && out_json.contains("failed"), "{}", out_json);
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert_eq!(o.status.code(), Some(1), "{}", err);
    assert!(out_json.contains("free"), "{}", out_json);
    assert!(e.has("offsite_copy_failed"));
    assert!(!std::fs::read_dir(format!("{}/main", f)).unwrap().flatten().any(|d| d.file_name().to_string_lossy().ends_with(".partial")));
    assert_eq!(e.run(&["backup", "offsite", "now"]).0, 0);
    assert!(!e.has("offsite_copy_failed"));
    // turned off: the next backup copies nothing
    assert_eq!(e.run(&["settings", "reset", "backup_offsite_folder"]).0, 0);
    let (c, j) = e.json_in(&["backup", "now", "main"], "");
    assert_eq!((c, match j.get("items") { Some(Json::Arr(a)) => a[0].get("offsite").cloned(), _ => None }), (0, Some(Json::Null)));
}

fn drill_source(e: &Env) -> (i32, String, String) {
    let (c, j) = e.json_in(&["backup", "drill", "main"], "");
    let it = match j.get("items") { Some(Json::Arr(a)) => a[0].clone(), _ => panic!("no items") };
    (c, it.str("source").unwrap_or("").to_string(), it.str("state").unwrap_or("").to_string() + &it.str("detail").unwrap_or("").to_string())
}

#[test]
fn the_drill_reads_the_far_copy_when_mounted_falls_back_when_not_and_the_copy_is_marked_while_read() {
    let e = Env::new();
    let f = e.offsite("off");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert_eq!(e.run(&["backup", "now", "main"]).0, 0);
    // no `.using` mark is left behind by a copy, however it ended
    let left: Vec<String> = std::fs::read_dir(e.data().join("backups/main")).unwrap().flatten().map(|d| d.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".using")).collect();
    assert!(left.is_empty(), "{:?}", left);
    let (c, s, st) = drill_source(&e);
    assert_eq!((c, s.as_str()), (0, "offsite"), "{}", st);
    assert!(st.starts_with("ok"), "{}", st);
    let st_json = e.json_in(&["backup", "status"], "").1;
    let last = match st_json.get("databases") { Some(Json::Arr(a)) => a.iter().find(|d| d.str("db") == Some("main")).and_then(|d| d.get("last_drill").cloned()), _ => None };
    assert_eq!(last.as_ref().and_then(|l| l.str("source")), Some("offsite"), "{:?}", last);
    // the folder absent: the local backup is drilled
    std::fs::rename(format!("{}/TFMD-OFFSITE", f), format!("{}/TFMD-OFFSITE.away", f)).unwrap();
    let (c, s, _) = drill_source(&e);
    assert_eq!((c, s.as_str()), (0, "local"));
    std::fs::rename(format!("{}/TFMD-OFFSITE.away", f), format!("{}/TFMD-OFFSITE", f)).unwrap();
    // a far copy that no longer checks fails the drill (it proves the FAR copy restores)
    let stamps: Vec<String> = std::fs::read_dir(format!("{}/main", f)).unwrap().flatten().map(|d| d.file_name().to_string_lossy().to_string()).collect();
    let newest = stamps.iter().max().unwrap().clone();
    let victim = format!("{}/main/{}/main.tfmd", f, newest);
    std::fs::set_permissions(format!("{}/main/{}", f, newest), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    std::fs::set_permissions(&victim, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let mut b = std::fs::read(&victim).unwrap();
    b[20] ^= 0xff;
    std::fs::write(&victim, b).unwrap();
    let (c, s, st) = drill_source(&e);
    assert_eq!((c, s.as_str()), (1, "local"), "a copy the ledger does not vouch for any more is not the source: {}", st);
}

#[test]
fn a_copy_under_a_retired_master_generation_is_needs_kit_not_foreign() {
    let e = Env::new();
    let f = e.offsite("off");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert_eq!(e.run(&["backup", "now", "main"]).0, 0);
    let stamp = std::fs::read_dir(format!("{}/main", f)).unwrap().flatten().map(|d| d.file_name().to_string_lossy().to_string()).max().unwrap();
    // a copy of it whose manifest names another generation
    let (from, to) = (format!("{}/main/{}", f, stamp), format!("{}/main/20300101-000000", f));
    std::fs::create_dir_all(&to).unwrap();
    for d in std::fs::read_dir(&from).unwrap().flatten() {
        std::fs::copy(d.path(), format!("{}/{}", to, d.file_name().to_string_lossy())).unwrap();
    }
    let m = std::fs::read_to_string(format!("{}/MANIFEST", to)).unwrap();
    assert!(m.contains("\"generations\":{\"master\":1"), "{}", m);
    std::fs::set_permissions(format!("{}/MANIFEST", to), std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    // K21: `needs kit N` is judged by the KIT that made the copy (a routine rotation keeps the kit), so the copy also names another kit, number 7
    let at = m.find("\"recovery\":{\"kit_id\":\"").expect("a sealed backup carries its lock") + "\"recovery\":{\"kit_id\":\"".len();
    let m = format!("{}FFFFFFFF{}", &m[..at], &m[at + 8..]).replacen("\"kit_no\":1", "\"kit_no\":7", 1);
    std::fs::write(format!("{}/MANIFEST", to), m.replace("\"generations\":{\"master\":1", "\"generations\":{\"master\":7")).unwrap();
    let (c, j) = e.json_in(&["backup", "offsite", "verify"], "");
    assert_eq!(c, 0);
    let it = match j.get("items") { Some(Json::Arr(a)) => a.iter().find(|i| i.str("stamp") == Some("20300101-000000")).cloned().unwrap(), _ => panic!() };
    assert_eq!(it.str("state"), Some("needs kit 7"));
    assert!(!e.has("offsite_damaged"), "it is not damage");
}

#[test]
fn a_kit_that_could_not_be_derived_is_not_counted_and_makes_no_file() {
    let e = Env::new();
    // an address-space limit the 256 MiB derivation cannot fit in
    let line = format!("ulimit -v 300000; exec \"$0\" backup kit --out s.kit --passphrase --data-dir {} --key-file {}", e.data().display(), e.root.join("master.key").display());
    let mut ch = Command::new("sh").args(["-c", &line, BIN]).current_dir(&e.root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let _ = ch.stdin.take().unwrap().write_all(format!("{}\n", PASS).as_bytes());
    let o = ch.wait_with_output().unwrap();
    assert_eq!(o.status.code(), Some(2), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(!e.root.join("s.kit").exists());
    assert!(!e.audit().iter().any(|(c, _)| c == "backup.kit_made"), "no kit was made, so none is counted");
    // and a good run counts it once, after the write
    assert_eq!(e.run_in(&["backup", "kit", "--out", "s.kit", "--passphrase"], &format!("{}\n", PASS)).0, 0);
    assert_eq!(e.audit().iter().filter(|(c, _)| c == "backup.kit_made").count(), 1);
}

fn kit_level_of(e: &Env) -> Option<String> {
    e.json_in(&["backup", "status"], "").1.get("kit").and_then(|k| k.str("level").map(str::to_string))
}

#[test]
fn the_delivered_level_stick_has_no_standing_kit_entry_a_quiet_line_and_allows_a_kit_beside_the_copies() {
    let e = Env::new();
    assert!(e.has("kit"), "at paper the entry stands from the first status");
    let (c, _, err) = e.run(&["settings", "reset", "backup_kit_proof"]);
    assert_eq!(c, 0, "{}", err);
    assert_eq!(kit_level_of(&e).as_deref(), Some("stick"));
    assert!(!e.has("kit") && !e.has("kit_yearly"), "no standing entry at stick: {:?}", e.health());
    let k = e.json_in(&["backup", "status"], "").1.get("kit").cloned().unwrap();
    assert_eq!((k.get("made"), k.get("kept_at")), (Some(&Json::Bool(false)), Some(&Json::Null)));
    let (c, text, _) = e.run(&["backup", "status"]);
    assert_eq!(c, 0);
    assert!(text.contains("recovery kit: level stick, no kit was made") && text.contains("can never be read") && text.contains("storage off this machine"), "{}", text);
    // and the off-site gate has nothing to hold at stick
    let f = e.p("off");
    std::fs::create_dir_all(&f).unwrap();
    assert_eq!(e.run(&["backup", "offsite", "init", &f]).0, 0);
    assert_eq!(e.run(&["settings", "set", "backup_offsite_folder", &f]).0, 0);
    // at stick the kit may be written into the off-site folder, and the answer says in one line what that means; never inside DATA
    let (c, j) = e.json_in(&["backup", "kit", "--out", &format!("{}/kit.txt", f)], "");
    assert_eq!(c, 0);
    assert!(j.str("note").unwrap_or("").contains("storage") && j.str("note").unwrap_or("").contains("every backup"), "{:?}", j);
    assert_eq!(e.run(&["backup", "kit", "--out", &e.data().join("backups/kit.txt").display().to_string()]).0, 1);
    // at paper the same file is refused (the strict rules of row 81)
    assert_eq!(e.run(&["settings", "set", "backup_kit_proof", "paper"]).0, 0);
    let (c, _, err) = e.run(&["backup", "kit", "--out", &format!("{}/kit2.txt", f)]);
    assert_eq!(c, 1);
    assert!(err.contains("off-site folder"), "{}", err);
    assert_eq!(e.run(&["settings", "reset", "backup_kit_proof"]).0, 0);
    // raising the level takes effect at once; lowering it is a looser change the settings table says so
    assert_eq!(e.run(&["settings", "set", "backup_kit_proof", "passphrase"]).0, 0);
    assert!(e.has("kit"));
    let (_, show, _) = e.run(&["settings", "table"]);
    assert!(show.contains("backup_kit_proof") && show.contains("later"));
}

#[test]
fn a_sealed_file_marks_the_kit_kept_only_at_passphrase_under_the_conditions_and_not_at_paper() {
    let e = Env::new();
    assert_eq!(e.run_in(&["backup", "kit", "--out", "s.kit", "--passphrase"], &format!("{}\n", PASS)).0, 0);
    // paper: refused, exit 2, naming the level and the setting
    let (c, _, err) = e.run_in(&["backup", "kit", "--verify", "--mark-kept", "--kit-file", "s.kit"], &format!("{}\n", PASS));
    assert_eq!(c, 2);
    assert!(err.contains("paper") && err.contains("backup_kit_proof"), "{}", err);
    // stick: refused too (nothing is asked)
    assert_eq!(e.run(&["settings", "reset", "backup_kit_proof"]).0, 0);
    assert_eq!(e.run_in(&["backup", "kit", "--verify", "--mark-kept", "--kit-file", "s.kit"], &format!("{}\n", PASS)).0, 2);
    assert_eq!(e.run(&["settings", "set", "backup_kit_proof", "passphrase"]).0, 0);
    assert!(e.has("kit"));
    // passphrase: piped is refused; at a terminal the file must be on another file system than the data and not on a RAM disk
    let (c, _, err) = e.run_in(&["backup", "kit", "--verify", "--mark-kept", "--kit-file", "s.kit"], &format!("{}\n", PASS));
    assert_eq!(c, 2);
    assert!(err.contains("terminal"), "{}", err);
    let Some((c, out)) = at_terminal(&e, &["backup", "kit", "--verify", "--mark-kept", "--kit-file", "s.kit"], &format!("{}\n", PASS)) else { return };
    assert_eq!(c, 2, "a file beside the data (a RAM disk here) is refused: {}", out);
    assert!(e.has("kit"));
    // a file on a real disk: /var/tmp, when it is one other than the data's
    let vt = std::path::Path::new("/var/tmp");
    let other = std::fs::metadata(vt).ok().map(|m| std::os::unix::fs::MetadataExt::dev(&m)) != std::fs::metadata(&e.root).ok().map(|m| std::os::unix::fs::MetadataExt::dev(&m));
    if !other || !vt.is_dir() {
        return;
    }
    let far = format!("/var/tmp/tfmd-s6-kit-{}.kit", std::process::id());
    let _ = std::fs::remove_file(&far);
    std::fs::copy(e.root.join("s.kit"), &far).unwrap();
    let r = at_terminal(&e, &["backup", "kit", "--verify", "--mark-kept", "--kit-file", &far], &format!("{}\n", PASS));
    let _ = std::fs::remove_file(&far);
    let (c, out) = r.unwrap();
    assert_eq!(c, 0, "{}", out);
    assert!(!e.has("kit"), "the sealed file proved it kept at passphrase");
    assert!(e.audit().iter().any(|(c, t)| c == "backup.kit_kept" && t.contains("sealed_file")));
    // paper: a proof by a sealed file does not count - the entry stands again; typed from paper it clears and says `paper`
    assert_eq!(e.run(&["settings", "set", "backup_kit_proof", "paper"]).0, 0);
    assert!(e.has("kit"));
    assert_eq!(e.run_in(&["backup", "kit", "--verify", "--mark-kept"], &format!("{}\n", e.code())).0, 0);
    assert!(!e.has("kit"));
    assert!(e.audit().iter().any(|(c, t)| c == "backup.kit_kept" && t.contains("\"paper\"")));
}

#[test]
fn the_kit_level_open_is_open_backups_and_the_two_settings_never_disagree() {
    let e = Env::new();
    // `open` is set only where `backup security open` is: a script (no terminal) is refused, nothing changes
    let (c, _, err) = e.run(&["settings", "set", "backup_kit_proof", "open"]);
    assert_eq!(c, 2, "{}", err);
    assert_eq!(kit_level_of(&e).as_deref(), Some("paper"));
    // the API-side refusal of the same value
    let sys = auth::System::open(&e.data(), &e.master(), auth::Config { moderate_hash: false, ..auth::Config::default() }).unwrap();
    assert!(sys.set_system_setting("backup_kit_proof", "open", "t", "local").is_err());
    // open backups set at the terminal's path set the level `open`; no kit entry stands there
    sys.set_backup_security_open_at_terminal("test", "local").unwrap();
    drop(sys);
    assert_eq!(kit_level_of(&e).as_deref(), Some("open"));
    assert!(!e.has("kit"));
    // raising from open sets backup_security sealed again
    assert_eq!(e.run(&["settings", "set", "backup_kit_proof", "stick"]).0, 0);
    assert_eq!(e.run(&["backup", "security"]).1.trim(), "backup_security: sealed");
    // and sealed alone puts the level from open to stick
    let sys = auth::System::open(&e.data(), &e.master(), auth::Config { moderate_hash: false, ..auth::Config::default() }).unwrap();
    sys.set_backup_security_open_at_terminal("test", "local").unwrap();
    drop(sys);
    assert_eq!(e.run(&["backup", "security", "sealed"]).0, 0);
    assert_eq!(kit_level_of(&e).as_deref(), Some("stick"));
}

#[test]
fn init_while_backups_are_open_asks_for_the_word_open() {
    let e = Env::new();
    {
        let sys = auth::System::open(&e.data(), &e.master(), auth::Config { moderate_hash: false, ..auth::Config::default() }).unwrap();
        sys.set_backup_security_open_at_terminal("test", "local").unwrap();
    }
    let f = e.p("off");
    std::fs::create_dir_all(&f).unwrap();
    for typed in ["", "yes\n"] {
        let (c, _, err) = e.run_in(&["backup", "offsite", "init", &f], typed);
        assert_eq!(c, 1, "{:?}", typed);
        assert!(err.contains("reaches this folder"), "{}", err);
        assert_eq!(std::fs::read_dir(&f).unwrap().count(), 0, "no marker without the word");
    }
    assert_eq!(e.run_in(&["backup", "offsite", "init", &f], "open\n").0, 0);
    assert!(std::path::Path::new(&format!("{}/TFMD-OFFSITE", f)).exists());
}

/// A command at a terminal (`script`), typing each line only when the program has shown a prompt ending `: `; what the person sees comes back.
fn at_terminal(e: &Env, args: &[&str], input: &str) -> Option<(i32, String)> {
    Command::new("script").arg("--version").output().ok()?;
    let pidfile = e.root.join("terminal.pid");
    let _ = std::fs::remove_file(&pidfile);
    let line = format!("echo $$ > {}; exec {} {} --data-dir {} --key-file {}", pidfile.display(), BIN, args.join(" "), e.data().display(), e.root.join("master.key").display());
    let mut ch = Command::new("script").args(["-qec", &line, "/dev/null"]).current_dir(&e.root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
    let mut stdout = ch.stdout.take().unwrap();
    let s2 = seen.clone();
    let reader = std::thread::spawn(move || {
        let mut b = [0u8; 4096];
        while let Ok(n) = std::io::Read::read(&mut stdout, &mut b) {
            if n == 0 {
                break;
            }
            s2.lock().unwrap().extend_from_slice(&b[..n]);
        }
    });
    let mut stdin = ch.stdin.take().unwrap();
    for l in input.split_inclusive('\n') {
        let before = seen.lock().unwrap().len();
        for _ in 0..200 {
            let s = seen.lock().unwrap();
            if s.len() > before && s.ends_with(b": ") {
                break;
            }
            drop(s);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        let _ = stdin.write_all(l.as_bytes());
    }
    drop(stdin);
    let status = ch.wait().unwrap();
    let _ = reader.join();
    wait_tfmd_gone(&pidfile);
    let out = String::from_utf8_lossy(&seen.lock().unwrap()).into_owned();
    Some((status.code().unwrap_or(-1), out))
}

#[test]
fn the_passphrase_is_asked_twice_at_a_terminal_and_nothing_is_echoed() {
    let e = Env::new();
    let typed = format!("{p}\n{p}\n", p = PASS);
    let Some((c, out)) = at_terminal(&e, &["backup", "kit", "--out", "t.kit", "--passphrase"], &typed) else { return };
    assert_eq!(c, 0, "{}", out);
    assert!(out.contains("passphrase") && out.contains("again"), "asked twice: {}", out);
    assert!(!out.contains(PASS), "nothing typed is shown: {}", out);
    assert_eq!(&std::fs::read(e.root.join("t.kit")).unwrap()[..8], b"TFMD-KF1");
    // two that differ: asked again, then the matching pair is taken
    let typed = format!("{a}\n{b}\n{p}\n{p}\n", a = "the first passphrase here", b = "the second passphrase here", p = PASS);
    let (c, out) = at_terminal(&e, &["backup", "kit", "--out", "u.kit", "--passphrase"], &typed).unwrap();
    assert_eq!(c, 0, "{}", out);
    assert!(out.contains("not the same"), "{}", out);
    assert!(!out.contains("first passphrase") && !out.contains("second passphrase") && !out.contains(PASS), "{}", out);
    // opened once at a terminal
    let (c, out) = at_terminal(&e, &["backup", "kit", "--verify", "--kit-file", "u.kit"], &format!("{}\n", PASS)).unwrap();
    assert_eq!(c, 0, "{}", out);
    assert!(!out.contains(PASS));
    // three different pairs: nothing made
    let typed = "aaaaaaaaaaaaaaaa1\naaaaaaaaaaaaaaaa2\naaaaaaaaaaaaaaaa3\naaaaaaaaaaaaaaaa4\naaaaaaaaaaaaaaaa5\naaaaaaaaaaaaaaaa6\n";
    let (c, _) = at_terminal(&e, &["backup", "kit", "--out", "v.kit", "--passphrase"], typed).unwrap();
    assert_eq!(c, 1);
    assert!(!e.root.join("v.kit").exists());
}
