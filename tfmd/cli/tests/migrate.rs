// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `wmv db migrate` and the move that every command makes when it opens a format-1 database,
//! on COPIES of the format-1 fixture (read, never written: `cleanroom/fixtures/format1`).  The
//! process is killed (the debug-only crash knob `WMV_TEST_CRASH_AT`) at the start of every step
//! of the move, and what is left must be the whole format-1 database or the whole format-2 one,
//! which the next attempt completes.  The release build must not know the knob.

use crypto::SecretKey;
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};
use store::{Access, RawFile, RawRow};

static N: AtomicU32 = AtomicU32::new(0);

const BIN: &str = env!("CARGO_BIN_EXE_wmv");

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../cleanroom/fixtures/format1")
}

struct Copy {
    root: PathBuf,
}

impl Copy {
    fn new() -> Option<Copy> {
        Copy::made(true)
    }

    /// A copy of the fixture; `rename` gives the databases their current extension (`.wmv`), `false` leaves the fixture's old `.tfmd` names.
    fn made(rename: bool) -> Option<Copy> {
        let src = fixture_dir();
        if !src.join("data").is_dir() {
            eprintln!("the format-1 fixture is not at {}: the move tests are skipped", src.display());
            return None;
        }
        let root = std::env::temp_dir().join(format!("tfmd-climig-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(root.join("data")).unwrap();
        for e in std::fs::read_dir(src.join("data")).unwrap() {
            let e = e.unwrap();
            let name = e.file_name();
            let target = match name.to_str() {
                Some(n) if rename && n.ends_with(".tfmd") => format!("{}.wmv", n.trim_end_matches(".tfmd")).into(),
                _ => name,
            };
            std::fs::copy(e.path(), root.join("data").join(target)).unwrap();
        }
        std::fs::copy(src.join("master.hex"), root.join("master.hex")).unwrap();
        std::fs::set_permissions(root.join("master.hex"), std::fs::Permissions::from_mode(0o600)).unwrap();
        Some(Copy { root })
    }

    fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    fn key_file(&self) -> PathBuf {
        self.root.join("master.hex")
    }

    fn base(&self, name: &str) -> PathBuf {
        self.data().join(name)
    }

    fn file(&self, name: &str, ext: &str) -> PathBuf {
        self.data().join(format!("{}.{}", name, ext))
    }

    fn backup(&self, name: &str) -> PathBuf {
        self.data().join(format!("{}.format1", name))
    }

    /// Runs `wmv ARGS --data-dir DIR --key-file FILE`, with extra environment.
    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut c = Command::new(BIN);
        c.args(args).arg("--data-dir").arg(self.data()).arg("--key-file").arg(self.key_file());
        for (k, v) in env {
            c.env(k, v);
        }
        c.output().unwrap()
    }

    /// Every file of the data directory (SQLite sidecars too; not directories) with its bytes.  The
    /// `.lock` files are left out: the owner lock of a database records its holder's pid in them
    /// each time one takes it, which is not a change to the database.
    fn snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        let mut m = BTreeMap::new();
        for e in std::fs::read_dir(self.data()).unwrap() {
            let e = e.unwrap();
            let n = e.file_name().to_string_lossy().into_owned();
            if e.path().is_dir() || n.ends_with(".lock") {
                continue;
            }
            m.insert(n, std::fs::read(e.path()).unwrap());
        }
        m
    }

    /// The database key of `name`, unwrapped from its key file with the master key.
    fn db_key(&self, name: &str) -> SecretKey {
        let master = db::master::load(&self.key_file()).unwrap();
        // (a key file of either version: version 1 before the move, version 2 after it)
        db::keyfile::read_any(&db::Paths::of(&self.data().join(name)), &master).unwrap().db_key().clone()
    }

    fn format_of(&self, path: &Path, name: &str) -> u32 {
        RawFile::open(path, &self.db_key(name), Access::ReadOnly).unwrap().format().unwrap()
    }

    fn rows(&self, path: &Path, name: &str) -> Vec<RawRow> {
        self.rows_with(path, &self.db_key(name))
    }

    fn rows_with(&self, path: &Path, key: &SecretKey) -> Vec<RawRow> {
        let f = RawFile::open(path, key, Access::ReadOnly).unwrap();
        let mut out = Vec::new();
        for kc in f.keyspaces().unwrap() {
            let mut after: Option<Vec<u8>> = None;
            loop {
                let page = f.page(kc.ks, after.as_deref(), 500, 1 << 20).unwrap();
                let Some(last) = page.last() else { break };
                after = Some(last.key.clone());
                out.extend(page);
            }
        }
        out
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn steps() -> Vec<String> {
    let o = Command::new(BIN).args(["db", "migrate", "--list-steps"]).output().unwrap();
    assert_eq!(o.status.code(), Some(0));
    text(&o.stdout).lines().map(str::to_string).collect()
}

#[test]
fn the_steps_are_listed_one_per_line() {
    let s = steps();
    assert_eq!(s.iter().map(String::as_str).collect::<Vec<_>>(), db::migrate::STEPS.iter().map(|(n, _)| *n).collect::<Vec<_>>());
    assert!(s.contains(&"commit".to_string()) && s.contains(&"backup-publish".to_string()));
}

#[test]
fn the_dry_run_changes_no_file_and_lists_what_it_would_do() {
    let Some(c) = Copy::new() else { return };
    let before = c.snapshot();
    let o = c.run(&["db", "migrate", "--dry-run", "system"], &[]);
    let out = text(&o.stdout);
    assert_eq!(o.status.code(), Some(0), "{}{}", out, text(&o.stderr));
    assert!(out.contains("system is in storage format 1") && out.contains("total:") && out.contains("nothing blocks the move"), "{}", out);
    assert!(out.contains("keyspace") && out.contains("rows") && out.contains("system.format1"), "{}", out);
    for (n, _) in db::migrate::STEPS {
        assert!(out.contains(n), "the dry run lists the step {}", n);
    }
    assert_eq!(c.snapshot(), before, "the dry run wrote a file");
    // main would be refused: exit 1, the reason named, nothing changed.
    let o = c.run(&["db", "migrate", "--dry-run", "main"], &[]);
    let out = text(&o.stdout);
    assert_eq!(o.status.code(), Some(1), "{}", out);
    assert!(out.contains("REFUSED") && out.contains("ORDERS.OTIME"), "{}", out);
    assert_eq!(c.snapshot(), before);
    assert!(!c.backup("system").exists() && !c.backup("main").exists());
}

#[test]
fn blocker_is_refused_with_both_reasons_and_stays_format_1() {
    let Some(c) = Copy::new() else { return };
    let before = c.snapshot();
    let key = c.db_key("blocker");
    let rows = c.rows_with(&c.file("blocker", "wmv"), &key);
    let dump = Command::new(BIN).args(["dump", "--file", "WIDE", "--key-file"]).arg(c.key_file()).arg(c.base("blocker")).output().unwrap();
    for (what, o) in [
        ("db migrate", c.run(&["db", "migrate", "blocker"], &[])),
        ("dump", dump),
        ("audit verify", c.run(&["audit", "verify", "--db", "blocker"], &[])),
    ] {
        let err = text(&o.stderr);
        assert!(matches!(o.status.code(), Some(code) if code != 0), "{}: {}", what, err);
        assert!(err.contains("multi2 field outside any group") && err.contains("fraction digits"), "{}: {}", what, err);
    }
    assert_eq!(c.snapshot(), before, "a refused move changed a file");
    assert_eq!(RawFile::open(&c.file("blocker", "wmv"), &key, Access::ReadOnly).unwrap().format().unwrap(), 1);
    assert_eq!(c.rows_with(&c.file("blocker", "wmv"), &key), rows);
    assert!(!c.backup("blocker").exists());
}

#[test]
fn migrate_moves_a_database_by_name_and_a_second_run_does_nothing() {
    let Some(c) = Copy::new() else { return };
    let original = c.snapshot();
    let key = c.db_key("system");
    let rows = c.rows_with(&c.file("system", "wmv"), &key);
    let laid = laid_out(&c.file("system", "wmv"), &key, &rows);
    let o = c.run(&["db", "migrate", "system"], &[]);
    let (out, err) = (text(&o.stdout), text(&o.stderr));
    assert_eq!(o.status.code(), Some(0), "{}{}", out, err);
    assert!(out.starts_with("moved system to storage format 3: "), "{}", out);
    assert!(err.contains("system is in storage format 1; moving it to format 3"), "the move says so on standard error: {}", err);
    // The backup: the four files under their original names; key and archive byte for byte.
    let mut names: Vec<String> = std::fs::read_dir(c.backup("system")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, vec!["system.audit", "system.key", "system.wal-archive", "system.wmv"]);
    assert_eq!(std::fs::read(c.backup("system").join("system.key")).unwrap(), original["system.key"]);
    assert_eq!(std::fs::read(c.backup("system").join("system.wal-archive")).unwrap(), original["system.wal-archive"]);
    assert_eq!(c.rows_with(&c.backup("system").join("system.wmv"), &key), rows);
    assert_eq!(c.format_of(&c.backup("system").join("system.wmv"), "system"), 1);
    // The live database: format 3, every row where the layout puts it, a new archive, a key file of version 2, a verifying audit chain.
    assert_eq!(c.format_of(&c.file("system", "wmv"), "system"), 3);
    assert_eq!(c.rows(&c.file("system", "wmv"), "system"), laid);
    assert_eq!(&std::fs::read(c.file("system", "wal-archive")).unwrap()[..8], b"TFMDWAL3");
    assert_eq!(&std::fs::read(c.file("system", "key")).unwrap()[..8], b"TFMDKEY\x02");
    assert_eq!(std::fs::read(c.file("system", "key.prev")).unwrap(), original["system.key"], "the key file it replaced is kept until the next open");
    let v = c.run(&["audit", "verify", "--db", "system"], &[]);
    assert_eq!(v.status.code(), Some(0), "{}{}", text(&v.stdout), text(&v.stderr));
    // Again: nothing to move, no file changes, nothing said on standard error.
    let after = c.snapshot();
    let o = c.run(&["db", "migrate", "system"], &[]);
    assert_eq!(o.status.code(), Some(0));
    assert!(text(&o.stdout).contains("nothing to move"), "{}", text(&o.stdout));
    assert_eq!(text(&o.stderr), "");
    assert_eq!(c.snapshot(), after);
}

/// The fixture as it was made, with its old `NAME.tfmd` names: the first command that opens the data directory renames each database
/// once (the move is audited by the open), and then moves the format-1 database as always.
#[test]
fn a_database_file_with_the_old_extension_is_renamed_once_and_then_moved_like_any_other() {
    let Some(c) = Copy::made(false) else { return };
    assert!(c.data().join("system.tfmd").exists() && !c.data().join("system.wmv").exists());
    let o = c.run(&["user", "list"], &[]);
    let (out, err) = (text(&o.stdout), text(&o.stderr));
    assert_eq!(o.status.code(), Some(0), "{}{}", out, err);
    assert!(out.contains("ann"), "the users read as before: {}", out);
    assert!(c.data().join("system.wmv").exists() && !c.data().join("system.tfmd").exists(), "renamed once: {}", err);
    assert_eq!(c.format_of(&c.file("system", "wmv"), "system"), 3);
    let o = c.run(&["user", "list"], &[]);
    assert_eq!(text(&o.stderr), "");
    assert!(text(&o.stdout).contains("ann"));
}

/// `wmv dump PATH/NAME.tfmd` on a directory not adopted yet opens the database under its old name, and the open renames it once (RN13).
#[test]
fn dump_of_an_old_named_database_adopts_it() {
    let Some(c) = Copy::made(false) else { return };
    let o = Command::new(BIN).args(["dump", "--catalog", "--key-file"]).arg(c.key_file()).arg(c.data().join("system.tfmd")).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "{}{}", text(&o.stdout), text(&o.stderr));
    assert!(c.data().join("system.wmv").exists() && !c.data().join("system.tfmd").exists());
    // it adopts only the database it opens
    assert!(c.data().join("main.tfmd").exists() && c.data().join("blocker.tfmd").exists() && !c.data().join("main.wmv").exists());
    // the bare name does the same for another database
    let Some(d) = Copy::made(false) else { return };
    let o = Command::new(BIN).args(["dump", "--catalog", "--key-file"]).arg(d.key_file()).arg(d.base("system")).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "{}{}", text(&o.stdout), text(&o.stderr));
    assert!(d.data().join("system.wmv").exists() && !d.data().join("system.tfmd").exists());
}

/// A command that is then refused still leaves the adopted name: the rename is the rule, the refusal comes after it.
#[test]
fn a_refused_migrate_still_leaves_the_adopted_name() {
    let Some(c) = Copy::made(false) else { return };
    let o = c.run(&["db", "migrate", "blocker"], &[]);
    assert!(matches!(o.status.code(), Some(code) if code != 0), "{}", text(&o.stderr));
    assert!(c.data().join("blocker.wmv").exists() && !c.data().join("blocker.tfmd").exists(), "{}", text(&o.stderr));
}

#[test]
fn any_command_that_opens_a_format_1_database_moves_it_first() {
    let Some(c) = Copy::new() else { return };
    let o = c.run(&["user", "list"], &[]);
    let (out, err) = (text(&o.stdout), text(&o.stderr));
    assert_eq!(o.status.code(), Some(0), "{}{}", out, err);
    assert!(err.contains("system is in storage format 1; moving it to format 3"), "{}", err);
    assert!(out.contains("ann"), "the users read as before: {}", out);
    assert_eq!(c.format_of(&c.file("system", "wmv"), "system"), 3);
    assert!(c.backup("system").join("system.wmv").exists());
    // The second command says nothing about it.
    let o = c.run(&["user", "list"], &[]);
    assert_eq!(text(&o.stderr), "");
    assert_eq!(text(&o.stdout), out);
}

/// Where the layout of this build puts each row of the format-1 system database at `path`, in
/// the order of the file (read from the old file itself, before anything moves).
fn laid_out(path: &Path, key: &SecretKey, rows: &[RawRow]) -> Vec<RawRow> {
    let f = RawFile::open(path, key, Access::ReadOnly).unwrap();
    // the ids derive from the database's key, and the move record holds how many audit entries the old journal had
    let keys = db::dates::MoveKeys::new(None, vec!["system".to_string()]).with_seed(key.clone());
    let mut lay = db::layout::Layout::read_with(&f, true, &keys).unwrap();
    let audit = RawFile::open(&path.with_extension("audit"), &journal::audit::file_key(key), Access::ReadOnly).unwrap();
    lay.audit_entries = audit.keyspaces().unwrap().iter().find(|k| k.ks == journal::audit::ENTRIES_KS).map_or(0, |k| k.rows);
    let mut out = lay.synthetic();
    for r in rows {
        match lay.route(r.clone()) {
            db::layout::Routed::Put(x) | db::layout::Routed::Quarantine(x) => out.push(x),
            db::layout::Routed::Many(rows) => out.extend(rows),
            db::layout::Routed::Consumed => {}
            db::layout::Routed::Refused(why) => panic!("{}", why),
        }
    }
    out.sort_by(|a, b| (a.ks, &a.key).cmp(&(b.ks, &b.key)));
    out
}

/// What a crash at `step` must leave, and the completion of it.
fn crash_at(step: &str, finish_with: &[&str]) {
    let Some(c) = Copy::new() else { return };
    let original = c.snapshot();
    let key = c.db_key("system");
    let rows = c.rows_with(&c.file("system", "wmv"), &key);
    let laid = laid_out(&c.file("system", "wmv"), &key, &rows);
    let audit_key = journal::audit::file_key(&key);
    let audit_rows = c.rows_with(&c.file("system", "audit"), &audit_key);

    let o = c.run(&["db", "migrate", "system"], &[("WMV_TEST_CRASH_AT", step)]);
    assert_eq!(o.status.signal(), Some(6), "{}: the process was to abort at the start of the step: {:?} {}", step, o.status, text(&o.stderr));

    let all = steps();
    let pos = |s: &str| all.iter().position(|x| x == s).unwrap();
    let committed = pos(step) > pos("commit");
    let data = c.file("system", "wmv");
    let format = c.format_of(&data, "system");
    if !committed {
        // The format-1 database, whole: the same rows, the same archive and key, the same journal.
        assert_eq!(format, 1, "{}", step);
        assert_eq!(c.rows_with(&data, &key), rows, "{}", step);
        assert_eq!(c.rows_with(&c.file("system", "audit"), &audit_key), audit_rows, "{}", step);
        let now = c.snapshot();
        for n in ["system.key", "system.wal-archive"] {
            assert_eq!(now[n], original[n], "{}: {} changed", step, n);
        }
        assert_eq!(&now["system.wal-archive"][..8], b"TFMDWAL1");
        // The backup directory exists exactly once its step is done, and then it is whole (it is
        // only ever published whole: before that it is `system.format1.partial`).
        assert_eq!(c.backup("system").exists(), pos(step) > pos("backup-publish"), "{}", step);
        if c.backup("system").exists() {
            let mut n: Vec<String> = std::fs::read_dir(c.backup("system")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
            n.sort();
            assert_eq!(n, vec!["system.audit", "system.key", "system.wal-archive", "system.wmv"], "{}", step);
        }
        // What is left of the building is `.new` files, the marker that says they are whole and a
        // `.partial` directory, nothing else; and the marker is there only once `sync` is done.
        for n in now.keys() {
            assert!(original.contains_key(n) || n.contains(".new") || n.ends_with(".move-ready"), "{}: unexpected file {}", step, n);
        }
        assert_eq!(now.contains_key("system.move-ready"), pos(step) > pos("sync"), "{}", step);
        if step == "build-data-midway" {
            assert!(c.data().join("system.wmv.new").exists(), "the crash left a partial new file");
        }
    } else {
        // The format-3 database: the committed data file, the old journals and key file or the new ones.
        assert_eq!(format, 3, "{}", step);
        assert_eq!(c.rows(&data, "system"), laid, "{}", step);
        assert!(c.backup("system").join("system.wmv").exists(), "{}", step);
        let magic = std::fs::read(c.file("system", "wal-archive")).unwrap();
        assert!(&magic[..8] == b"TFMDWAL1" || &magic[..8] == b"TFMDWAL3", "{}", step);
        let key_magic = std::fs::read(c.file("system", "key")).unwrap();
        assert!(&key_magic[..8] == b"TFMDKEY\x01" || &key_magic[..8] == b"TFMDKEY\x02", "{}", step);
    }

    // The next attempt completes it.
    let o = c.run(finish_with, &[]);
    assert_eq!(o.status.code(), Some(0), "{}: {:?}: {}{}", step, finish_with, text(&o.stdout), text(&o.stderr));
    assert_eq!(c.format_of(&data, "system"), 3, "{}", step);
    assert_eq!(c.rows_with(&c.backup("system").join("system.wmv"), &key), rows, "{}: the backup", step);
    assert_eq!(std::fs::read(c.backup("system").join("system.wal-archive")).unwrap(), original["system.wal-archive"], "{}", step);
    assert_eq!(std::fs::read(c.backup("system").join("system.key")).unwrap(), original["system.key"], "{}", step);
    let live = c.rows(&data, "system");
    for r in &laid {
        assert!(live.contains(r), "{}: lost a row", step);
    }
    assert_eq!(&std::fs::read(c.file("system", "wal-archive")).unwrap()[..8], b"TFMDWAL3", "{}", step);
    assert_eq!(&std::fs::read(c.file("system", "key")).unwrap()[..8], b"TFMDKEY\x02", "{}", step);
    let names: Vec<String> = c.snapshot().into_keys().collect();
    assert!(names.iter().all(|n| !n.contains(".new") && !n.contains(".partial") && !n.contains("move-ready")), "{}: {:?}", step, names);
    assert!(!c.data().join("system.format1.partial").exists(), "{}", step);
    let v = c.run(&["audit", "verify", "--db", "system"], &[]);
    assert_eq!(v.status.code(), Some(0), "{}: {}{}", step, text(&v.stdout), text(&v.stderr));
    // Two entries record the move - the move itself and the anchor of the new archive's base -
    // however many attempts it took.
    let entries = c.rows_with(&c.file("system", "audit"), &audit_key);
    let moves = entries.iter().filter(|r| r.ks == journal::audit::ENTRIES_KS).count() - audit_rows.iter().filter(|r| r.ks == journal::audit::ENTRIES_KS).count();
    assert_eq!(moves, 2, "{}: audit entries added by the move", step);
}

#[test]
fn a_crash_at_every_step_leaves_a_whole_database_and_the_next_attempt_completes_the_move() {
    for step in steps() {
        // `hold-pull` is a step of a database's move, not of the system database's (its test is below)
        if step == "hold-pull" {
            continue;
        }
        crash_at(&step, &["db", "migrate", "system"]);
    }
}

#[test]
fn an_ordinary_command_completes_a_move_a_crash_interrupted() {
    for step in ["verify", "build-key", "backup-publish", "commit", "finish-archive", "finish-audit", "finish-key"] {
        crash_at(step, &["user", "list"]);
    }
}

#[test]
fn the_release_build_ignores_the_crash_knob_and_does_not_contain_it() {
    let debug = PathBuf::from(BIN);
    let release = debug.parent().and_then(Path::parent).map(|t| t.join("release/wmv")).filter(|p| p.exists());
    let needle = b"WMV_TEST_CRASH_AT";
    let has = |p: &Path| std::fs::read(p).unwrap().windows(needle.len()).any(|w| w == needle);
    assert!(has(&debug), "the debug build carries the knob (so the search below means something)");
    let Some(release) = release else {
        panic!("no release build at {}/release/wmv: run `cargo build --release` before the tests", debug.parent().unwrap().parent().unwrap().display());
    };
    assert!(!has(&release), "the release binary contains the name of the crash knob");
    if Copy::new().is_none() {
        return;
    }
    for step in steps() {
        // (a step of a database's move: the move of `system` never reaches it)
        if step == "hold-pull" {
            continue;
        }
        let fresh = Copy::new().unwrap();
        let o = Command::new(&release)
            .args(["db", "migrate", "system"])
            .arg("--data-dir")
            .arg(fresh.data())
            .arg("--key-file")
            .arg(fresh.key_file())
            .env("WMV_TEST_CRASH_AT", &step)
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(0), "release build, knob at {}: {}{}", step, text(&o.stdout), text(&o.stderr));
        assert_eq!(fresh.format_of(&fresh.file("system", "wmv"), "system"), 3);
    }
}
