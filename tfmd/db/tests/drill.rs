// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Backups, stage 4, at the level of one database: the restore drill.  It replays the newest verified backup and the
//! frames since it to a pinned live position, compares the records with the live database there, re-checks every retained
//! backup, only reads, and leaves nothing behind.  Scratch directories only.

use crypto::SecretKey;
use db::backup::drill::{self, Drilled, Verdict};
use db::backup::make::{backup_now, Options};
use db::backup::Kind;
use db::Database;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

static N: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        let p = std::env::temp_dir().join(format!("tfmd-dr-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
    fn base(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn backups(&self) -> PathBuf {
        self.0.join("backups")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = db::backup::make::remove_tree(&self.0);
    }
}

fn master() -> SecretKey {
    SecretKey::from_bytes(&[23; 32])
}

fn write(db: &Database, id: &str, text: &str) {
    let mut s = db.session();
    s.write(40, id.as_bytes(), text.as_bytes()).unwrap();
}

/// 2025-11-25 00:00:00 UTC, plus `h` hours.
fn at(h: u64) -> u64 {
    (20_417 * 86_400 + h * 3600) * 1000
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

fn drill_of(d: &TempDir, db: &Database) -> Drilled {
    drill::run(&d.backups(), &d.0, db, &master(), 1).unwrap()
}

/// A database `crm` with five records, backed up at 03:00 (stamp 20251125-030000), then four more writes.
fn sample(d: &TempDir) -> Database {
    let db = Database::create(&d.base("crm"), &master()).unwrap();
    // the records of file CRM (keyspace 40) are what a backup and a drill count
    db.session().write(store::ks::FILES, b"CRM", &catalog::filerec::bare("CRM", 40)).unwrap();
    for i in 0..5 {
        write(&db, &format!("r{}", i), &format!("first {}", i));
    }
    backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(3)), ..Options::default() }).unwrap();
    for i in 5..9 {
        write(&db, &format!("r{}", i), &format!("later {}", i));
    }
    db
}

/// Flips one byte of `file` in the backup `stamp` (the folder and the file are made writable for it, and put back).
fn flip(d: &TempDir, stamp: &str, file: &str) {
    let dir = d.backups().join("crm").join(stamp);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let p = dir.join(file);
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut b = std::fs::read(&p).unwrap();
    let at = b.len() / 2;
    b[at] ^= 0xFF;
    std::fs::write(&p, b).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o400)).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
}

#[test]
fn a_drill_replays_the_backup_and_the_frames_since_it_and_compares_the_records() {
    let d = TempDir::new();
    let db = sample(&d);
    let audit_before = db.journals().audit.head();
    let r = drill_of(&d, &db);
    assert_eq!(r.verdict, Verdict::Ok, "{:?}", r.detail);
    assert_eq!((r.db.as_str(), r.stamp.as_deref()), ("crm", Some("20251125-030000")));
    assert_eq!(r.position, Some(db.journals().archive.last_seq()));
    assert_eq!(r.frames, 4, "the four writes since the backup");
    assert!(r.position.unwrap() > r.frames);
    assert_eq!((r.records, r.live_records), (9, 9));
    assert_eq!((r.rechecked, r.damaged.len(), r.detail.clone()), (1, 0, None));
    assert!(r.at_ms > 0);
    // a drill only reads: no entry in the drilled database's own audit, nothing left in the backups folder
    assert_eq!(db.journals().audit.head(), audit_before);
    assert_eq!(names_in(&d.backups()), vec![".locks", "crm"]);
    assert_eq!(names_in(&d.backups().join("crm")), vec!["20251125-030000"], "no marker is left, no backup is renamed");
    let dir = d.backups().join("crm").join("20251125-030000");
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o500);
    assert_eq!(std::fs::metadata(dir.join("crm.tfmd")).unwrap().permissions().mode() & 0o777, 0o400);
    // and a second drill is the same
    assert_eq!(drill_of(&d, &db).verdict, Verdict::Ok);
}

#[test]
fn a_drill_of_a_database_that_is_being_written_to_is_pinned_at_one_position() {
    let d = TempDir::new();
    let db = sample(&d);
    let stop = std::sync::atomic::AtomicBool::new(false);
    // the writer stops when the drills end, even when an assertion fails
    struct Stop<'a>(&'a std::sync::atomic::AtomicBool);
    impl Drop for Stop<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    std::thread::scope(|s| {
        let _stop_on_exit = Stop(&stop);
        s.spawn(|| {
            let mut i = 100;
            while !stop.load(Ordering::SeqCst) {
                write(&db, &format!("w{}", i), "while the drill runs");
                i += 1;
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        });
        for _ in 0..4 {
            let r = drill_of(&d, &db);
            assert_eq!(r.verdict, Verdict::Ok, "{:?}", r.detail);
            assert_eq!(r.records, r.live_records, "the live count is read at the pinned position, not now");
            assert!(r.position.unwrap() >= 9);
        }
    });
}

#[test]
fn a_damaged_newest_backup_fails_the_drill_naming_the_file_and_changes_nothing() {
    let d = TempDir::new();
    let db = sample(&d);
    flip(&d, "20251125-030000", "crm.tfmd");
    let r = drill_of(&d, &db);
    assert_eq!(r.verdict, Verdict::Failed);
    assert_eq!(r.damaged, vec!["20251125-030000".to_string()]);
    let why = r.detail.clone().unwrap();
    assert!(why.contains("crm.tfmd") && why.contains("sha256"), "{}", why);
    assert_eq!(r.stamp.as_deref(), Some("20251125-030000"));
    // the drill never renames a backup (`backup verify` owns FAILED-), and leaves no scratch and no marker
    assert_eq!(names_in(&d.backups().join("crm")), vec!["20251125-030000"]);
    assert_eq!(names_in(&d.backups()), vec![".locks", "crm"]);
    // put the byte back at the same path: the drill is ok again
    flip(&d, "20251125-030000", "crm.tfmd");
    assert_eq!(drill_of(&d, &db).verdict, Verdict::Ok);
}

#[test]
fn damage_in_an_older_backup_fails_the_drill_and_names_its_stamp() {
    let d = TempDir::new();
    let db = sample(&d);
    write(&db, "r9", "between");
    backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(4)), ..Options::default() }).unwrap();
    write(&db, "r10", "after the second");
    assert_eq!(drill_of(&d, &db).verdict, Verdict::Ok);
    flip(&d, "20251125-030000", "crm.audit");
    let r = drill_of(&d, &db);
    assert_eq!(r.verdict, Verdict::Failed);
    assert_eq!(r.damaged, vec!["20251125-030000".to_string()]);
    assert_eq!(r.rechecked, 2);
    assert_eq!(r.stamp.as_deref(), Some("20251125-040000"), "the replay starts from the newest");
    assert!(r.detail.as_deref().unwrap().contains("20251125-030000") && r.detail.as_deref().unwrap().contains("crm.audit"), "{:?}", r.detail);
    assert_eq!(r.records, r.live_records, "the newest still replayed and matched");
}

#[test]
fn a_database_with_no_verified_backup_fails_the_drill_and_says_what_to_run() {
    let d = TempDir::new();
    let db = Database::create(&d.base("crm"), &master()).unwrap();
    write(&db, "r0", "x");
    let r = drill_of(&d, &db);
    assert_eq!(r.verdict, Verdict::Failed);
    assert_eq!((r.stamp, r.position), (None, None));
    assert!(r.detail.unwrap().contains("tfmd backup now crm"));
    assert!(!d.backups().join("crm").exists() || names_in(&d.backups().join("crm")).is_empty());
}

#[test]
fn a_database_whose_lock_is_held_is_refused_and_the_drill_records_nothing() {
    let d = TempDir::new();
    let db = sample(&d);
    let _held = db::backup::lock(&d.backups(), "crm").unwrap();
    let e = drill::run(&d.backups(), &d.0, &db, &master(), 1).map(|_| ()).unwrap_err();
    assert_eq!(e.kind, Kind::Busy);
    assert_eq!(names_in(&d.backups()), vec![".locks", "crm"]);
}

#[test]
fn a_start_removes_a_scratch_folder_and_markers_a_killed_drill_left() {
    let d = TempDir::new();
    let _db = sample(&d);
    let left = d.backups().join(".drill-deadbeefdeadbeefdeadbeefdeadbeef");
    std::fs::create_dir(&left).unwrap();
    std::fs::write(left.join("crm.tfmd"), b"half").unwrap();
    std::fs::write(d.backups().join("crm").join("20251125-030000.using"), b"").unwrap();
    drill::tidy(&d.backups());
    assert_eq!(names_in(&d.backups()), vec![".locks", "crm"]);
    assert_eq!(names_in(&d.backups().join("crm")), vec!["20251125-030000"]);
}

#[test]
fn recheck_reads_the_sums_and_the_mac_and_opens_nothing() {
    let d = TempDir::new();
    let db = sample(&d);
    let dir = d.backups().join("crm").join("20251125-030000");
    assert_eq!(drill::recheck(&dir, "crm", "20251125-030000", &master()), Ok(()));
    assert!(drill::recheck(&dir, "crm", "20251125-030001", &master()).is_err(), "the folder's stamp is the manifest's");
    flip(&d, "20251125-030000", "MANIFEST");
    let why = drill::recheck(&dir, "crm", "20251125-030000", &master()).unwrap_err();
    assert!(why.contains("MANIFEST"), "{}", why);
    drop(db);
}
