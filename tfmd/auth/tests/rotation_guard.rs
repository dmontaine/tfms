// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The incoming master key `F.next` is never removed while anything needs it (`cleanroom/shared/key-rotation-names.md` section 12 item 1):
//! the guard removes it only when it loads, is not `F`, and nothing names its id - a key file (live, a prepared copy's), `recovery.lock`,
//! a backup's manifest, an active rotation record.  A damaged one is never removed.

use auth::rotation::{self, Incoming};
use auth::{Config, System};
use crypto::SecretKey;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn cfg() -> Config {
    Config { moderate_hash: false, ..Config::default() }
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("tfmd-guard-{}-{}", tag, std::process::id()));
    let _ = db::backup::make::remove_tree(&d);
    d
}

fn write_key(p: &Path, k: &SecretKey) {
    std::fs::write(p, format!("{}\n", crypto::to_hex(k.as_bytes()))).unwrap();
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600)).unwrap();
}

/// An installation under `m1` with a `main` database and a sealed backup of each; `F` (holding `m1`) and `F.next` (holding `m2`) beside it.
struct Fix {
    sys: System,
    dir: PathBuf,
    keys: PathBuf,
    f: PathBuf,
    next: PathBuf,
    m1: SecretKey,
    m2: SecretKey,
}

fn fix(tag: &str) -> Fix {
    let dir = scratch(tag);
    let keys = scratch(&format!("{}-keys", tag));
    std::fs::create_dir_all(&keys).unwrap();
    let m1 = SecretKey::generate();
    let m2 = SecretKey::generate();
    let sys = System::create(&dir, &m1, cfg()).unwrap();
    drop(db::Database::create(&dir.join("main"), &m1).unwrap());
    sys.backup_one("main", "t", "local").unwrap();
    sys.backup_one("system", "t", "local").unwrap();
    let (f, next) = (keys.join("master.key"), keys.join("master.key.next"));
    write_key(&f, &m1);
    write_key(&next, &m2);
    Fix { sys, dir, keys, f, next, m1, m2 }
}

/// A backup folder is read-only: it is copied, not moved.
fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let t = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &t);
        } else {
            std::fs::write(&t, std::fs::read(e.path()).unwrap()).unwrap();
        }
    }
}

impl Fix {
    fn verdict(&self, active: bool) -> Incoming {
        rotation::incoming_verdict(&self.dir, &self.f, &self.next, active)
    }
    fn gone(self) {
        drop(self.sys);
        let _ = db::backup::make::remove_tree(&self.dir);
        let _ = db::backup::make::remove_tree(&self.keys);
    }
}

#[test]
fn an_incoming_key_that_nothing_names_is_removed_and_a_missing_one_is_absent() {
    let x = fix("free");
    assert_eq!(x.verdict(false), Incoming::Removable);
    assert!(rotation::remove_incoming(&x.dir, &x.f, &x.next, false));
    assert!(!x.next.exists());
    assert_eq!(x.verdict(false), Incoming::Absent);
    assert!(rotation::remove_incoming(&x.dir, &x.f, &x.next, false), "nothing there is as good as removed");
    x.gone();
}

#[test]
fn an_incoming_key_that_is_byte_for_byte_the_key_file_may_be_removed_even_when_key_files_name_it() {
    let x = fix("same");
    write_key(&x.next, &x.m1);
    assert_eq!(x.verdict(false), Incoming::Removable);
    assert!(rotation::remove_incoming(&x.dir, &x.f, &x.next, false));
    x.gone();
}

#[test]
fn a_live_key_file_sealed_under_the_incoming_key_keeps_it() {
    let x = fix("live");
    db::keyfile::rewrap(&db::Paths::of(&x.dir.join("main")), &x.m1, &x.m2, 2).unwrap();
    assert!(matches!(x.verdict(false), Incoming::Needed(w) if w.contains("main.key")));
    assert!(!rotation::remove_incoming(&x.dir, &x.f, &x.next, false));
    assert!(x.next.exists(), "kept byte for byte");
    assert_eq!(std::fs::read_to_string(&x.next).unwrap().trim(), crypto::to_hex(x.m2.as_bytes()));
    x.gone();
}

#[test]
fn a_prepared_copys_key_file_sealed_under_the_incoming_key_keeps_it() {
    let x = fix("prepared");
    let p = x.dir.join("zz.prepared");
    std::fs::create_dir_all(&p).unwrap();
    drop(db::Database::create(&p.join("zz"), &x.m2).unwrap());
    assert!(matches!(x.verdict(false), Incoming::Needed(w) if w.contains("zz.prepared")));
    assert!(!rotation::remove_incoming(&x.dir, &x.f, &x.next, false));
    assert!(x.next.exists());
    x.gone();
}

#[test]
fn the_recovery_lock_that_names_the_incoming_key_keeps_it() {
    let x = fix("lock");
    assert_eq!(x.verdict(false), Incoming::Removable, "the lock made with the backups names the old key only");
    let lock = x.sys.recovery_lock_for(&x.m2, 2).unwrap();
    std::fs::write(x.dir.join("recovery.lock"), lock).unwrap();
    assert!(matches!(x.verdict(false), Incoming::Needed(w) if w.contains("recovery lock")));
    assert!(!rotation::remove_incoming(&x.dir, &x.f, &x.next, false));
    assert!(x.next.exists());
    x.gone();
}

#[test]
fn a_backups_manifest_that_names_the_incoming_key_keeps_it() {
    let x = fix("manifest");
    // a backup made under the other master, filed where a prepared or foreign folder would be
    let other = scratch("manifest-other");
    let sys2 = System::create(&other, &x.m2, cfg()).unwrap();
    drop(db::Database::create(&other.join("main"), &x.m2).unwrap());
    let made = sys2.backup_one("main", "t", "local").unwrap();
    drop(sys2);
    let to = db::backup::root_of(&x.dir).join("zz");
    std::fs::create_dir_all(&to).unwrap();
    copy_tree(&db::backup::root_of(&other).join("main").join(&made.stamp), &to.join(&made.stamp));
    let _ = db::backup::make::remove_tree(&other);
    assert!(matches!(x.verdict(false), Incoming::Needed(w) if w.contains("backup")), "{:?}", x.verdict(false));
    assert!(!rotation::remove_incoming(&x.dir, &x.f, &x.next, false));
    assert!(x.next.exists());
    x.gone();
}

#[test]
fn an_active_rotation_record_keeps_the_incoming_key() {
    let x = fix("record");
    x.sys.rotation_begin("routine", x.sys.rotation_next_generation(), &rotation::id_text(&x.m2), None, "t", "local").unwrap();
    assert!(x.sys.rotation_active().is_some());
    // nothing else names it yet (no key file is re-sealed): only the record does
    assert_eq!(x.verdict(false), Incoming::Removable);
    assert!(matches!(x.verdict(x.sys.rotation_active().is_some()), Incoming::Needed(w) if w.contains("rotation")));
    assert!(!rotation::remove_incoming(&x.dir, &x.f, &x.next, true));
    assert!(x.next.exists());
    x.gone();
}

#[test]
fn a_damaged_incoming_key_is_never_removed_and_the_one_line_says_so() {
    let x = fix("damaged");
    std::fs::write(&x.next, "not a key at all\n").unwrap();
    std::fs::set_permissions(&x.next, std::fs::Permissions::from_mode(0o600)).unwrap();
    oslayer::capture::begin(Vec::new(), "test");
    assert!(!rotation::remove_incoming(&x.dir, &x.f, &x.next, false));
    assert!(!rotation::remove_incoming(&x.dir, &x.f, &x.next, false));
    let (_, err) = oslayer::capture::end();
    let said = String::from_utf8_lossy(&err).to_string();
    assert!(x.next.exists());
    assert_eq!(said.lines().count(), 1, "one line, however often: {:?}", said);
    assert!(said.contains("master.key.next") && said.contains("tfmd key status"), "{}", said);
    x.gone();
}

#[test]
fn the_line_a_kept_key_says_names_the_file_why_and_the_status_command() {
    let x = fix("said");
    db::keyfile::rewrap(&db::Paths::of(&x.dir.join("main")), &x.m1, &x.m2, 2).unwrap();
    oslayer::capture::begin(Vec::new(), "test");
    assert!(!rotation::remove_incoming(&x.dir, &x.f, &x.next, false));
    let (_, err) = oslayer::capture::end();
    let said = String::from_utf8_lossy(&err).to_string();
    assert_eq!(said.lines().count(), 1, "{:?}", said);
    assert!(said.contains("master.key.next") && said.contains("needed") && said.contains("tfmd key status"), "{}", said);
    x.gone();
}

#[test]
fn a_key_file_is_the_new_key_only_when_it_loads_as_that_id() {
    let x = fix("is");
    assert!(rotation::key_file_is(&x.f, &rotation::id_text(&x.m1)));
    assert!(rotation::key_file_is(&x.f, &rotation::id_text(&x.m1).to_ascii_lowercase()));
    assert!(!rotation::key_file_is(&x.f, &rotation::id_text(&x.m2)));
    assert!(!rotation::key_file_is(&x.keys.join("missing"), &rotation::id_text(&x.m1)));
    x.gone();
}
