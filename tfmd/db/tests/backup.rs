// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Backups, stages 1 and 2, at the level of one database: the pin, the copies, the manifest, the verification, the
//! states, retention and the cut of the live archive.  Everything happens in scratch directories.

use crypto::SecretKey;
use db::backup::list::{self, State};
use db::backup::make::{backup_now, Options};
use db::backup::prune::{self, Rule};
use db::backup::verify::{self, Check, Outcome};
use db::backup::{names, paths_in};
use db::{Database, Paths};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

static N: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        let p = std::env::temp_dir().join(format!("tfmd-bk-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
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
    SecretKey::from_bytes(&[21; 32])
}

fn write(db: &Database, n: u32, text: &str) {
    let mut s = db.session();
    s.write(40, format!("r{}", n).as_bytes(), text.as_bytes()).unwrap();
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

#[test]
fn a_backup_holds_exactly_its_files_is_read_only_and_verifies() {
    let d = TempDir::new();
    let db = Database::create(&d.base("crm"), &master()).unwrap();
    for i in 0..20 {
        write(&db, i, &format!("SENTINEL-RECORD-TEXT-{}", i));
    }
    let made = backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(3)), ..Options::default() }).unwrap();
    assert_eq!(made.stamp, "20251125-030000");
    assert_eq!(made.dir, d.backups().join("crm").join("20251125-030000"));
    assert_eq!(names_in(&made.dir), vec!["MANIFEST", "SHA256SUMS", "crm.audit", "crm.key", "crm.tfmd", "crm.wal-archive"]);
    // 0500 folder, 0400 files
    assert_eq!(std::fs::metadata(&made.dir).unwrap().permissions().mode() & 0o777, 0o500);
    for n in names_in(&made.dir) {
        assert_eq!(std::fs::metadata(made.dir.join(&n)).unwrap().permissions().mode() & 0o777, 0o400, "{}", n);
    }
    // no work folder, no failure note
    assert_eq!(names_in(&d.backups().join("crm")), vec!["20251125-030000"]);
    // the manifest says what the pin noted
    let list = list::of_database(&d.backups(), "crm", Some(&master()));
    assert_eq!(list.len(), 1);
    let m = &list[0].manifest;
    assert_eq!(list[0].state, State::Verified);
    assert_eq!((m.db.as_str(), m.db_id.as_str(), m.data_format, m.line, m.kind.as_str(), m.security.as_str()), ("crm", db.db_id(), 3, 0, "full", "sealed"));
    assert_eq!(m.position, db.journals().archive.last_seq());
    assert_eq!(m.segment_base, 0);
    assert_eq!(m.segment_frames, m.position);
    assert_eq!(m.audit_count, db.journals().audit.count());
    assert_eq!((m.master_gen, m.db_key_gen, m.field_root_gen), db.generations());
    assert!(m.cipher.iter().any(|(k, v)| k == "page_size" && v == "4096"), "{:?}", m.cipher);
    // verify again, from outside, with the master key only
    assert!(verify::check_dir(&made.dir, "crm", &made.stamp, &master(), 1).is_verified());
    // nothing of the data was written in the clear into any file of the backup
    for n in names_in(&made.dir) {
        let bytes = std::fs::read(made.dir.join(&n)).unwrap();
        assert!(!bytes.windows(15).any(|w| w == b"SENTINEL-RECORD"), "{} holds record text", n);
    }
    // opening the backup as a database is refused, whatever the way in
    let e = Database::open(&paths_in(&made.dir, "crm").base, &master()).err().unwrap().to_string();
    assert!(e.contains("backup"), "{}", e);
    // and the live database goes on
    write(&db, 99, "after");
}

#[test]
fn the_copy_is_one_moment_under_continuous_writes_and_the_live_database_is_untouched() {
    let d = TempDir::new();
    let db = Database::create(&d.base("busy"), &master()).unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer = {
        let (db, stop) = (db.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut i = 0;
            while !stop.load(Ordering::Relaxed) {
                write(&db, i % 50, &format!("value {}", i));
                i += 1;
            }
            i
        })
    };
    let mut positions = Vec::new();
    for round in 0..6 {
        let made = backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(round)), ..Options::default() }).unwrap();
        let r = verify::check_dir(&made.dir, "busy", &made.stamp, &master(), 1);
        assert!(r.is_verified(), "round {}: {:?}", round, r);
        positions.push(made.archive_position);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    stop.store(true, Ordering::Relaxed);
    let written = writer.join().unwrap();
    assert!(written > 0);
    assert!(positions.windows(2).all(|w| w[0] <= w[1]), "{:?}", positions);
    assert!(positions[5] > positions[0], "writes went on during the backups: {:?}", positions);
    // each later segment starts where the one before ended
    let list = list::of_database(&d.backups(), "busy", Some(&master()));
    assert_eq!(list.len(), 6);
    let mut by_pos: Vec<_> = list.iter().map(|e| (e.manifest.position, e.manifest.segment_base)).collect();
    by_pos.sort();
    for w in by_pos.windows(2) {
        assert_eq!(w[1].1, w[0].0, "a segment starts at the previous backup's position: {:?}", by_pos);
    }
    assert!(db.verify_audit().is_ok());
}

#[test]
fn what_is_wrong_is_renamed_failed_and_gets_its_name_back_when_it_verifies_again() {
    let d = TempDir::new();
    let db = Database::create(&d.base("w"), &master()).unwrap();
    write(&db, 1, "a");
    let made = backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(1)), ..Options::default() }).unwrap();
    let data = made.dir.join("w.tfmd");
    // change one byte of the data file (the folder and the file are made writable first)
    std::fs::set_permissions(&made.dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut b = std::fs::read(&data).unwrap();
    let at_byte = b.len() / 2;
    b[at_byte] ^= 0xff;
    std::fs::write(&data, &b).unwrap();
    match verify::verify_folder(&d.backups(), "w", &made.stamp, &master(), 1).unwrap() {
        Outcome::Failed { why, .. } => assert!(why.contains("w.tfmd"), "{}", why),
        o => panic!("{:?}", o),
    }
    let failed = d.backups().join("w").join("FAILED-20251125-010000");
    assert!(failed.is_dir() && !made.dir.exists());
    let l = list::of_database(&d.backups(), "w", Some(&master()));
    assert_eq!(l[0].state, State::Failed);
    // put the byte back: it verifies and has its name again
    let data = failed.join("w.tfmd");
    b[at_byte] ^= 0xff;
    std::fs::write(&data, &b).unwrap();
    match verify::verify_folder(&d.backups(), "w", &made.stamp, &master(), 1).unwrap() {
        Outcome::Verified { renamed_back, .. } => assert!(renamed_back),
        o => panic!("{:?}", o),
    }
    assert!(made.dir.is_dir());
}

#[test]
fn a_backup_renamed_to_a_newer_stamp_or_cut_with_its_sums_redone_is_refused() {
    let d = TempDir::new();
    let db = Database::create(&d.base("w"), &master()).unwrap();
    for i in 0..5 {
        write(&db, i, "a");
    }
    let made = backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(1)), ..Options::default() }).unwrap();
    // renamed to a newer stamp: not verified
    let newer = d.backups().join("w").join("20251126-010000");
    std::fs::rename(&made.dir, &newer).unwrap();
    assert!(matches!(list::of_database(&d.backups(), "w", Some(&master()))[0].state, State::Unverified(_)));
    assert!(!verify::check_dir(&newer, "w", "20251126-010000", &master(), 1).is_verified());
    std::fs::rename(&newer, &made.dir).unwrap();
    assert!(verify::check_dir(&made.dir, "w", &made.stamp, &master(), 1).is_verified());
    // the segment cut at a frame boundary, with SHA256SUMS redone: the manifest (and its MAC) still say what it was
    std::fs::set_permissions(&made.dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let seg = made.dir.join("w.wal-archive");
    std::fs::set_permissions(&seg, std::fs::Permissions::from_mode(0o600)).unwrap();
    let bytes = std::fs::read(&seg).unwrap();
    // header 84 bytes, then frames of (8 + len): cut after the first frame
    let len = u64::from_be_bytes(bytes[84..92].try_into().unwrap()) as usize;
    std::fs::write(&seg, &bytes[..84 + 8 + len]).unwrap();
    let sums_path = made.dir.join("SHA256SUMS");
    std::fs::set_permissions(&sums_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let sums = std::fs::read_to_string(&sums_path).unwrap();
    let (new_sha, _) = db::backup::sha::file_digest(&seg).unwrap();
    let redone: String = sums.lines().map(|l| if l.ends_with("  w.wal-archive") { format!("{}  w.wal-archive\n", new_sha) } else { format!("{}\n", l) }).collect();
    std::fs::write(&sums_path, redone).unwrap();
    match verify::check_dir(&made.dir, "w", &made.stamp, &master(), 1) {
        Check::Wrong(why) => assert!(why.contains("w.wal-archive"), "{}", why),
        c => panic!("{:?}", c),
    }
}

#[test]
fn a_wrong_master_key_cannot_check_a_backup_and_nothing_is_renamed() {
    let d = TempDir::new();
    let db = Database::create(&d.base("w"), &master()).unwrap();
    write(&db, 1, "a");
    let made = backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(1)), ..Options::default() }).unwrap();
    let other = SecretKey::from_bytes(&[99; 32]);
    match verify::verify_folder(&d.backups(), "w", &made.stamp, &other, 1).unwrap() {
        // another master key is another generation of the key as far as the backup can tell: its sums only
        Outcome::NeedsKit { generation, .. } => assert_eq!(generation, 1),
        o => panic!("{:?}", o),
    }
    assert!(made.dir.is_dir(), "nothing was renamed");
    // listed as `needs kit 1`, never counted and never FAILED
    let l = list::of_database(&d.backups(), "w", Some(&other));
    assert_eq!(l[0].state, State::NeedsKit(1));
    assert_eq!(l[0].state.word(), "needs kit 1");
    // nor is a key that is not there a reason to call it wrong: with no master key at all it is simply unverified
    assert!(matches!(list::of_database(&d.backups(), "w", None)[0].state, State::Unverified(_)));
    // pruned by its days only, and the verified count ignores it
    let rule = Rule { keep_days: 1, keep_min: 1 };
    let p = prune::plan(&l, &rule, at(24 * 40), &|_| false);
    assert_eq!(p.remove.len(), 1, "an old needs-kit copy ages out with the days");
    let p = prune::plan(&l, &rule, at(2), &|_| false);
    assert!(p.remove.is_empty());
}

#[test]
fn an_open_backup_holds_the_key_and_says_so() {
    let d = TempDir::new();
    let db = Database::create(&d.base("w"), &master()).unwrap();
    write(&db, 1, "a");
    let made = backup_now(&d.backups(), &db, &master(), &Options { open: true, now_ms: Some(at(1)), ..Options::default() }).unwrap();
    assert_eq!(made.security, "open");
    assert!(made.dir.join("KEY").is_file());
    let key_text = std::fs::read_to_string(made.dir.join("KEY")).unwrap();
    assert!(key_text.contains("database_key="));
    assert!(verify::check_dir(&made.dir, "w", &made.stamp, &master(), 1).is_verified());
    assert_eq!(list::of_database(&d.backups(), "w", Some(&master()))[0].manifest.security, "open");
    // `prune --open` keeps it while no sealed backup stands in for it, and removes it after one is made
    let r = prune::prune_open(&d.backups(), "w", &master(), false).unwrap();
    assert!(r.removed.is_empty());
    backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(2)), ..Options::default() }).unwrap();
    let r = prune::prune_open(&d.backups(), "w", &master(), true).unwrap();
    assert_eq!(r.removed.len(), 1);
    assert!(made.dir.is_dir(), "a dry run removes nothing");
    prune::prune_open(&d.backups(), "w", &master(), false).unwrap();
    assert!(!made.dir.exists());
}

#[test]
fn retention_keeps_days_and_minimum_and_the_archive_is_cut_only_to_the_oldest_retained_backup() {
    let d = TempDir::new();
    let db = Database::create(&d.base("r"), &master()).unwrap();
    let mut positions = Vec::new();
    for day in 0..6u64 {
        for i in 0..4 {
            write(&db, i, &format!("day {}", day));
        }
        let m = backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(day * 24 + 3)), ..Options::default() }).unwrap();
        positions.push(m.archive_position);
    }
    let live_before = db.journals().archive.last_seq();
    let as_of = at(5 * 24 + 4);
    // a dry run says what a run at that time removes, and removes nothing
    let rule = Rule { keep_days: 2, keep_min: 3 };
    let dry = prune::prune(&d.backups(), "r", Some(&db), &master(), 1, &rule, as_of, true).unwrap();
    assert!(dry.dry_run && dry.removed.len() == 3, "{:?}", dry.removed);
    assert_eq!(list::of_database(&d.backups(), "r", Some(&master())).len(), 6);
    assert_eq!(db.journals().archive.base_seq(), 0);
    // the run
    let rep = prune::prune(&d.backups(), "r", Some(&db), &master(), 1, &rule, as_of, false).unwrap();
    assert_eq!(rep.removed.len(), 3);
    let left = list::of_database(&d.backups(), "r", Some(&master()));
    assert_eq!(left.iter().map(|e| e.stamp.as_str()).collect::<Vec<_>>(), vec!["20251130-030000", "20251129-030000", "20251128-030000"]);
    // cut to the oldest retained backup's position, and no further
    assert_eq!(rep.archive_cut_to, Some(positions[3]));
    assert_eq!(db.journals().archive.base_seq(), positions[3]);
    assert_eq!(db.journals().archive.last_seq(), live_before);
    // the database reopens, goes on, and the next backup's segment starts at the newest backup's position
    drop(db);
    let db = Database::open(&d.base("r"), &master()).unwrap();
    write(&db, 7, "after the cut");
    let m = backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(6 * 24 + 3)), ..Options::default() }).unwrap();
    let man = &list::of_database(&d.backups(), "r", Some(&master()))[0].manifest;
    assert_eq!(man.segment_base, positions[5]);
    assert!(verify::check_dir(&m.dir, "r", &m.stamp, &master(), 1).is_verified());
    // keep-min 0 is refused
    assert!(prune::prune(&d.backups(), "r", Some(&db), &master(), 1, &Rule { keep_days: 1, keep_min: 0 }, as_of, true).is_err());
}

#[test]
fn a_prune_removes_nothing_when_no_backup_verifies() {
    let d = TempDir::new();
    let db = Database::create(&d.base("p"), &master()).unwrap();
    write(&db, 1, "a");
    let made = backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(1)), ..Options::default() }).unwrap();
    // an old FAILED folder and nothing else that verifies: the one verified backup is damaged
    std::fs::set_permissions(&made.dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let data = made.dir.join("p.tfmd");
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut b = std::fs::read(&data).unwrap();
    let at_byte = b.len() / 3;
    b[at_byte] ^= 1;
    std::fs::write(&data, &b).unwrap();
    let old_failed = d.backups().join("p").join("FAILED-20250101-010000");
    std::fs::create_dir_all(&old_failed).unwrap();
    let rep = prune::prune(&d.backups(), "p", Some(&db), &master(), 1, &Rule { keep_days: 1, keep_min: 1 }, at(10), false).unwrap();
    assert!(rep.removed.is_empty(), "{:?}", rep.removed);
    assert!(rep.note.unwrap().contains("does not verify"));
    assert!(old_failed.exists());
}

#[test]
fn a_leftover_partial_folder_is_removed_by_the_next_start_and_a_lock_is_one_per_database() {
    let d = TempDir::new();
    let db = Database::create(&d.base("l"), &master()).unwrap();
    let ndir = d.backups().join("l");
    std::fs::create_dir_all(ndir.join("20250101-000000.partial")).unwrap();
    std::fs::write(ndir.join("20250101-000000.partial").join("junk"), b"x").unwrap();
    let held = db::backup::lock(&d.backups(), "l").unwrap();
    let e = backup_now(&d.backups(), &db, &master(), &Options::default()).unwrap_err();
    assert_eq!(e.kind, db::backup::Kind::Busy);
    drop(held);
    backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(1)), ..Options::default() }).unwrap();
    assert!(!ndir.join("20250101-000000.partial").exists());
    // a name that is not a name never reaches a path
    assert!(db::backup::lock(&d.backups(), "../x").is_err());
    assert!(names::valid_stamp("20251125-010000"));
    let _ = Paths::of(&d.base("l"));
}

#[test]
fn segments_and_a_cut_work_across_the_archives_index_marks() {
    let d = TempDir::new();
    let db = Database::create(&d.base("m"), &master()).unwrap();
    for i in 0..300 {
        write(&db, i, "x");
    }
    let a = backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(1)), ..Options::default() }).unwrap();
    for i in 0..300 {
        write(&db, i, "y");
    }
    let b = backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(2)), ..Options::default() }).unwrap();
    for i in 0..10 {
        write(&db, i, "z");
    }
    let c = backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(3)), ..Options::default() }).unwrap();
    for m in [&a, &b, &c] {
        assert!(verify::check_dir(&m.dir, "m", &m.stamp, &master(), 1).is_verified());
    }
    assert!(b.archive_position - a.archive_position >= 300);
    let man = &list::of_database(&d.backups(), "m", Some(&master()))[0].manifest;
    assert_eq!((man.segment_base, man.segment_frames), (b.archive_position, 10));
    // cut to the first backup's position (past the first index mark), then reopen and go on
    let rep = prune::prune(&d.backups(), "m", Some(&db), &master(), 1, &Rule { keep_days: 1, keep_min: 3 }, at(1), false).unwrap();
    assert!(rep.removed.is_empty());
    assert_eq!(rep.archive_cut_to, Some(a.archive_position));
    drop(db);
    let db = Database::open(&d.base("m"), &master()).unwrap();
    assert_eq!(db.journals().archive.base_seq(), a.archive_position);
    write(&db, 1, "after");
    let e = backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(4)), ..Options::default() }).unwrap();
    assert!(verify::check_dir(&e.dir, "m", &e.stamp, &master(), 1).is_verified());
}

#[test]
fn a_backup_carries_the_recovery_lock_it_is_given_in_its_manifest_under_the_mac_and_it_opens_with_the_secret() {
    use db::recovery::{self, Member, Params, Secret};
    let d = TempDir::new();
    let db = Database::create(&d.base("crm"), &master()).unwrap();
    write(&db, 1, "x");
    let secret = Secret::generate();
    let params = Params { salt: [9; 16], ops: 3, memory: recovery::WRITE_MEMORY };
    let k = recovery::derive(&secret, &params).unwrap();
    let lock = recovery::make_lock(&k, &params, 1, &master(), 1);
    let member = Member::of_lock(&lock).unwrap();
    let made = backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(1)), recovery: Some(member.clone()), ..Options::default() }).unwrap();
    assert!(verify::check_dir(&made.dir, "crm", &made.stamp, &master(), 1).is_verified());
    let text = std::fs::read_to_string(made.dir.join("MANIFEST")).unwrap();
    let read = db::backup::manifest::parse(&text).unwrap();
    assert_eq!(read.manifest.recovery, Some(member));
    assert_eq!(read.manifest.kit_number(), 1);
    assert!(text.contains("\"recovery\":{\"kit_id\":\""), "a top-level member of the manifest");
    // the lock in the manifest opens, with the typed secret, to the master key
    let h = recovery::read_lock(&read.manifest.recovery.unwrap().lock).unwrap();
    let again = recovery::derive(&secret, &h.params).unwrap();
    assert_eq!(recovery::open_lock(&lock, &again).unwrap().as_bytes(), master().as_bytes());
    // a backup made with no lock says so: no member, `needs kit` falls back to the master generation
    let none = backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(2)), ..Options::default() }).unwrap();
    let r2 = db::backup::manifest::parse(&std::fs::read_to_string(none.dir.join("MANIFEST")).unwrap()).unwrap();
    assert_eq!((r2.manifest.recovery.is_none(), r2.manifest.kit_number()), (true, 1));
    // the folder of backups unlocks with the secret (the newest of the database), and another secret opens nothing
    let un = recovery::unlock_backups(&d.backups(), &secret);
    assert!(un.is_err(), "the newest backup carries no lock, so the folder is refused by name: {:?}", un.as_ref().err());
    assert!(un.err().unwrap().contains("no recovery lock"));
    let third = backup_now(&d.backups(), &db, &master(), &Options { now_ms: Some(at(3)), recovery: Some(Member::of_lock(&lock).unwrap()), ..Options::default() }).unwrap();
    assert!(verify::check_dir(&third.dir, "crm", &third.stamp, &master(), 1).is_verified());
    let un = recovery::unlock_backups(&d.backups(), &secret).unwrap_or_else(|m| panic!("{}", m));
    assert_eq!(un.master.as_bytes(), master().as_bytes());
    assert_eq!((un.kit_no, un.master_gen), (1, 1));
    assert!(recovery::unlock_backups(&d.backups(), &Secret::generate()).is_err());
}
