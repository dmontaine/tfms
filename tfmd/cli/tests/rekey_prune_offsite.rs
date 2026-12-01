// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd backup prune --retired` and the off-site folder (rotation step R2a, fix round 1, item 6; names table row 17): after a rekey the
//! retired backups go from the off-site folder too (the ledger of stage 6 updated as retention updates it), but only while a verified backup
//! of the current key exists for that database AND, with the setting on, its off-site copy.  Scratch folders and a made-up master key only.

use auth::jx::Get;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use text::json::Json;

static N: AtomicU32 = AtomicU32::new(0);
const BIN: &str = env!("CARGO_BIN_EXE_tfmd");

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
        let root = PathBuf::from(format!("/home/don/vs/r2a-pr-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = db::backup::make::remove_tree(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(root.join("master.key")).unwrap();
        f.write_all(format!("{}\n", "cd".repeat(32)).as_bytes()).unwrap();
        let e = Env { root };
        assert_eq!(e.run(&["user", "add", "boss", "--admin", "--generate-password"]).0, 0);
        assert_eq!(e.run(&["db", "create", "main"]).0, 0);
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
    fn json(&self, args: &[&str]) -> (i32, Json) {
        let mut a = args.to_vec();
        a.extend(["--format", "json"]);
        let (c, out, err) = self.run_in(&a, "");
        (c, text::json::parse(out.trim()).unwrap_or_else(|e| panic!("not JSON ({}): {}{}", e, out, err)))
    }
    fn master(&self) -> crypto::SecretKey {
        db::master::load(&self.root.join("master.key")).unwrap()
    }
    fn code(&self) -> String {
        let sys = auth::System::open(&self.data(), &self.master(), auth::Config { moderate_hash: false, ..auth::Config::default() }).unwrap();
        let rec = sys.recovery_current().expect("a recovery secret was made");
        drop(sys);
        let kf = db::keyfile::read_v2(&db::Paths::of(&self.data().join("system")), &self.master()).unwrap();
        let purpose = db::purpose_key(kf.field_root.key(), &kf.db_id, "kit-wrap");
        db::recovery::unwrap_secret(&purpose, &rec.kit_id, &rec.sealed).expect("the record opens").0.paper().line().to_string()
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
    fn stamps_in(dir: &str) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.len() == 15 && n.as_bytes()[8] == b'-').collect()).unwrap_or_default();
        v.sort();
        v
    }
    fn nap() {
        std::thread::sleep(std::time::Duration::from_millis(1100));
    }
}

#[test]
fn prune_retired_removes_the_off_site_copies_too_but_only_once_the_current_keys_have_theirs() {
    let e = Env::new();
    let far = e.offsite("off");
    Env::nap();
    assert_eq!(e.run(&["backup", "now", "main"]).0, 0);
    let (local, remote) = (format!("{}/backups/main", e.data().display()), format!("{}/main", far));
    let old = Env::stamps_in(&local);
    assert_eq!(old.len(), 2, "the first backup of the database and this one: {:?}", old);
    let far_old: Vec<String> = Env::stamps_in(&remote);
    assert_eq!(far_old, old, "every verified backup is far away too");
    // the rekey: every backup made so far is retired (another database key), and a new one is made under the new keys
    Env::nap();
    let (c, out, err) = e.run_in(&["key", "rekey", "main"], "REKEY\n");
    assert_eq!(c, 0, "{}{}", out, err);
    let all = Env::stamps_in(&local);
    assert_eq!(all.len(), old.len() + 1, "{:?}", all);
    let current = all.iter().find(|s| !old.contains(s)).cloned().unwrap();
    // 1. no off-site copy of the current keys yet: nothing is removed, here or there, and the answer says why
    let (c, j) = e.json(&["backup", "prune", "main", "--retired"]);
    assert_eq!(c, 0);
    let removed = |j: &Json| match j.get("items") {
        Some(Json::Arr(a)) => a.iter().map(|i| match i.get("removed") {
            Some(Json::Arr(r)) => r.len(),
            _ => 0,
        }).sum::<usize>(),
        _ => 99,
    };
    assert_eq!(removed(&j), 0, "{}", j.to_text());
    assert!(j.to_text().contains("off-site"), "the reason names the off-site copy: {}", j.to_text());
    assert_eq!(Env::stamps_in(&local), all, "nothing local was removed");
    assert_eq!(Env::stamps_in(&remote), far_old, "nothing far away was removed");
    // 2. a dry run with the copy made lists the retired copies far away and removes nothing
    assert_eq!(e.run(&["backup", "offsite", "now"]).0, 0);
    assert!(Env::stamps_in(&remote).contains(&current), "the copy of the current keys is far away now");
    let (c, j) = e.json(&["backup", "prune", "main", "--retired", "--dry-run"]);
    assert_eq!(c, 0);
    assert!(j.to_text().contains("off-site"), "{}", j.to_text());
    assert_eq!(Env::stamps_in(&remote).len(), far_old.len() + 1);
    // 3. the real run removes every retired backup, local and far away; the current ones stay
    let (c, j) = e.json(&["backup", "prune", "main", "--retired"]);
    assert_eq!(c, 0);
    assert!(j.to_text().contains("off-site"), "{}", j.to_text());
    assert_eq!(Env::stamps_in(&local), vec![current.clone()]);
    assert_eq!(Env::stamps_in(&remote), vec![current.clone()], "the retired copies are gone from the off-site folder");
    // the ledger: what is far away is exactly what the ledger vouches for (verify finds nothing foreign, damaged or missing)
    let (c, v) = e.json(&["backup", "offsite", "verify"]);
    assert_eq!(c, 0, "{}", v.to_text());
    let copies = match e.json(&["backup", "status"]).1.get("databases") {
        Some(Json::Arr(dbs)) => dbs.iter().find(|d| d.str("db") == Some("main")).and_then(|d| d.get("offsite").cloned()),
        _ => None,
    };
    assert_eq!(copies.and_then(|o| o.num("copies")), Some(1), "the ledger holds the one copy that is left");
    // the audit names each far removal
    let sys = auth::System::open(&e.data(), &e.master(), auth::Config { moderate_hash: false, ..auth::Config::default() }).unwrap();
    let count = sys.database().journals().audit.count();
    let pruned = sys.database().journals().audit.entries(0, count as usize).unwrap().iter().filter(|(_, x)| x.after.as_deref().is_some_and(|b| String::from_utf8_lossy(b).contains("backup.offsite_pruned"))).count();
    assert!(pruned >= 1, "an audit entry for each off-site copy removed");
}
