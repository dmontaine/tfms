// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The `Database` type: create and open, the key file, journals wired into every commit, an
//! archive that cannot fall behind unnoticed, and a restore by replay.

use crypto::SecretKey;
use db::{master, Database, Error, Paths};
use journal::archive::{self, Until};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use store::{Direction, Reader, SqlStore};

static N: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        let p = std::env::temp_dir().join(format!("wmv-db-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
    fn base(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn master_key() -> SecretKey {
    SecretKey::from_bytes(&[11; 32])
}

#[test]
fn create_makes_the_four_files_and_open_reads_them_back() {
    let d = TempDir::new();
    let base = d.base("crm");
    {
        let db = Database::create(&base, &master_key()).unwrap();
        assert_eq!(db.name(), "crm");
        let mut s = db.session();
        s.write(40, b"r1", b"hello").unwrap();
    }
    let p = Paths::of(&base);
    for f in [&p.data, &p.key, &p.audit, &p.archive] {
        assert!(f.exists(), "{} missing", f.display());
    }
    assert_eq!(p.data.file_name().unwrap(), "crm.wmv");
    assert_eq!(p.archive.file_name().unwrap(), "crm.wal-archive");
    for f in [&p.key, &p.archive] {
        assert_eq!(std::fs::metadata(f).unwrap().permissions().mode() & 0o777, 0o600, "{}", f.display());
    }
    let db = Database::open(&base, &master_key()).unwrap();
    let mut s = db.session();
    assert_eq!(s.read(40, b"r1").unwrap(), Some(b"hello".to_vec()));
    // the audit journal holds the creation event and the write, and verifies
    let v = db.verify_audit().unwrap();
    assert_eq!(v.entries, 3, "creation, the write, the archive anchor");
    let es = db.journals().audit.entries(0, 10).unwrap();
    assert_eq!(es[0].1.action.name(), "key event");
    assert_eq!(es[1].1.database, "crm");
}

#[test]
fn create_refuses_an_existing_database_and_leaves_it_alone() {
    let d = TempDir::new();
    let base = d.base("x");
    drop(Database::create(&base, &master_key()).unwrap());
    assert!(matches!(Database::create(&base, &master_key()), Err(Error::Exists(_))));
    assert!(Database::open(&base, &master_key()).is_ok());
    // any one file in the way is enough
    let b2 = d.base("y");
    std::fs::write(Paths::of(&b2).audit, b"x").unwrap();
    assert!(matches!(Database::create(&b2, &master_key()), Err(Error::Exists(_))));
    assert!(!Paths::of(&b2).data.exists() && !Paths::of(&b2).key.exists(), "nothing else was made");
}

#[test]
fn a_wrong_master_key_or_a_missing_file_is_refused() {
    let d = TempDir::new();
    let base = d.base("k");
    drop(Database::create(&base, &master_key()).unwrap());
    assert!(matches!(Database::open(&base, &SecretKey::from_bytes(&[12; 32])), Err(Error::KeyFile(_))));
    assert!(matches!(Database::open(&d.base("none"), &master_key()), Err(Error::Missing(_))));
    let p = Paths::of(&base);
    std::fs::remove_file(&p.key).unwrap();
    assert!(matches!(Database::open(&base, &master_key()), Err(Error::Missing(_))));
}

#[test]
fn from_arg_accepts_the_data_file_name() {
    assert_eq!(Paths::from_arg(std::path::Path::new("/a/b/t.wmv")).base, PathBuf::from("/a/b/t"));
    // (the name the data file had before the product was renamed is still read as the data file's name)
    assert_eq!(Paths::from_arg(std::path::Path::new("/a/b/t.tfmd")).base, PathBuf::from("/a/b/t"));
    assert_eq!(Paths::from_arg(std::path::Path::new("/a/b/t")).base, PathBuf::from("/a/b/t"));
    assert_eq!(Paths::from_arg(std::path::Path::new("/a/b/t.v2")).data, PathBuf::from("/a/b/t.v2.wmv"));
}

#[test]
fn a_database_under_the_old_name_is_renamed_once_when_opened_and_nothing_is_written_into_it() {
    let d = TempDir::new();
    let base = d.base("old");
    {
        let db = Database::create(&base, &master_key()).unwrap();
        let mut s = db.session();
        s.write(40, b"r1", b"hello").unwrap();
    }
    let p = Paths::of(&base);
    let old = p.old_data();
    assert_eq!(old.file_name().unwrap(), "old.tfmd");
    std::fs::rename(&p.data, &old).unwrap();
    assert!(p.any_exists(), "a database under its old name still counts as there");
    assert!(matches!(Database::create(&base, &master_key()), Err(Error::Exists(_))), "and is never made over");
    let db = Database::open(&base, &master_key()).unwrap();
    assert!(p.data.exists() && !old.exists(), "NAME.tfmd became NAME.wmv");
    let mut s = db.session();
    assert_eq!(s.read(40, b"r1").unwrap(), Some(b"hello".to_vec()));
    let es = db.journals().audit.entries(0, 20).unwrap();
    assert!(!es.iter().any(|(_, e)| String::from_utf8_lossy(&e.record_id).contains("renamed")), "the rename writes nothing into the database's own journal (the system journal holds it)");
    assert!(db.verify_audit().is_ok());
    drop(s);
    drop(db);
    // the second open renames nothing and records nothing more
    let before = Database::open(&base, &master_key()).unwrap().verify_audit().unwrap().entries;
    assert_eq!(Database::open(&base, &master_key()).unwrap().verify_audit().unwrap().entries, before);
    // both names present: nothing is chosen for the administrator
    std::fs::write(&old, b"x").unwrap();
    assert!(matches!(Database::open(&base, &master_key()), Err(Error::File { .. })));
}

#[test]
fn an_archive_shorter_than_the_database_is_refused() {
    let d = TempDir::new();
    let base = d.base("cut");
    {
        let db = Database::create(&base, &master_key()).unwrap();
        let mut s = db.session();
        for i in 0..4u8 {
            s.write(40, &[b'r', i], b"v").unwrap();
        }
    }
    // put back an older archive: the first two frames only
    let p = Paths::of(&base);
    let raw = std::fs::read(&p.archive).unwrap();
    // 84 bytes of header (magic, base number, base hash, the database's id, the key generation), then frames with a 64-bit length.
    let mut at = 84usize;
    for _ in 0..2 {
        let len = u64::from_be_bytes(raw[at..at + 8].try_into().unwrap()) as usize;
        at += 8 + len;
    }
    std::fs::write(&p.archive, &raw[..at]).unwrap();
    match Database::open(&base, &master_key()) {
        Err(Error::ArchiveShort { anchored: 4, archive: 2 }) => {}
        Err(e) => panic!("{}", e),
        Ok(_) => panic!("opened with a truncated archive"),
    }
}

#[test]
fn a_batch_archived_but_not_applied_is_applied_on_open() {
    let d = TempDir::new();
    let base = d.base("rec");
    {
        let db = Database::create(&base, &master_key()).unwrap();
        db.session().write(40, b"a", b"1").unwrap();
        // the stop: a frame reaches the archive and the process ends before the store applies it
        let mut b = store::Batch::new();
        b.put(40, b"b", b"2");
        db.journals().archive.append_commit(&b, journal::audit::now_ms()).unwrap();
    }
    let db = Database::open(&base, &master_key()).unwrap();
    let mut s = db.session();
    assert_eq!(s.read(40, b"b").unwrap(), Some(b"2".to_vec()));
    assert_eq!(s.read(40, b"a").unwrap(), Some(b"1".to_vec()));
}

#[test]
fn a_restore_is_a_base_copy_plus_replay() {
    let d = TempDir::new();
    let base = d.base("live");
    let key_copy;
    {
        let db = Database::create(&base, &master_key()).unwrap();
        drop(db);
        // the base copy: the data file alone, as an earlier backup
        std::fs::copy(Paths::of(&base).data, d.base("backup.wmv")).unwrap();
        let db = Database::open(&base, &master_key()).unwrap();
        let mut s = db.session();
        s.write(40, b"a", b"1").unwrap();
        s.begin();
        s.write(40, b"b", b"2").unwrap();
        s.write(40, b"c", b"3").unwrap();
        s.commit().unwrap();
        s.delete(40, b"a").unwrap();
        s.write(40, b"d", b"4").unwrap();
        key_copy = db.journals().archive.frames().unwrap();
        assert_eq!(key_copy.len(), 4);
    }
    // the database key comes from the key file, unwrapped by the master key
    let db_key = db::keyfile::read_any(&Paths::of(&base), &master_key()).unwrap().db_key().clone();
    let at = |upto: u64| -> Vec<(Vec<u8>, Vec<u8>)> {
        let copy = d.base(&format!("restore{}.wmv", upto));
        std::fs::copy(d.base("backup.wmv"), &copy).unwrap();
        archive::replay(&copy, &db_key, &Paths::of(&base).archive, Until::Seq(upto)).unwrap();
        SqlStore::open(&copy, Some(&db_key)).unwrap().range(40, None, None, Direction::Forward, None).unwrap()
    };
    let kv = |k: &str, v: &str| (k.as_bytes().to_vec(), v.as_bytes().to_vec());
    assert_eq!(at(0), vec![]);
    assert_eq!(at(1), vec![kv("a", "1")]);
    assert_eq!(at(2), vec![kv("a", "1"), kv("b", "2"), kv("c", "3")], "the transaction is one step");
    assert_eq!(at(3), vec![kv("b", "2"), kv("c", "3")]);
    assert_eq!(at(4), vec![kv("b", "2"), kv("c", "3"), kv("d", "4")]);
    // and the live database is the same as the full replay
    let live = Database::open(&base, &master_key()).unwrap();
    assert_eq!(live.store().range(40, None, None, Direction::Forward, None).unwrap(), at(4));
}

#[test]
fn master_key_files_are_made_checked_and_found() {
    let d = TempDir::new();
    let base = d.base("m");
    let kf = d.base("some.key");
    // not there: the error names the reason
    assert!(master::load(&kf).is_err());
    let k = master::generate(&kf).unwrap();
    assert_eq!(std::fs::metadata(&kf).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(master::load(&kf).unwrap().as_bytes(), k.as_bytes());
    assert!(master::generate(&kf).is_err(), "an existing file is not overwritten");
    // too open
    std::fs::set_permissions(&kf, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(master::load(&kf).unwrap_err().contains("mode"));
    std::fs::set_permissions(&kf, std::fs::Permissions::from_mode(0o600)).unwrap();
    // junk
    std::fs::write(&kf, b"not a key\n").unwrap();
    assert!(master::load(&kf).unwrap_err().contains("64 hexadecimal"));
    // next to the database: made on request, found afterwards
    assert!(master::resolve(None, &base, false).is_err());
    let (k1, src) = master::resolve(None, &base, true).unwrap();
    assert!(matches!(src, master::Source::Generated(_)));
    let (k2, src) = master::resolve(None, &base, false).unwrap();
    assert!(matches!(src, master::Source::NextToDatabase(_)));
    assert_eq!(k1.as_bytes(), k2.as_bytes());
}

/// A database with `n` commits; returns its base and the frames' byte ranges in the archive.
fn with_commits(d: &TempDir, name: &str, n: u8) -> (PathBuf, Vec<u8>, Vec<(usize, usize)>) {
    let base = d.base(name);
    {
        let db = Database::create(&base, &master_key()).unwrap();
        let mut s = db.session();
        for i in 0..n {
            s.write(40, &[b'r', i], b"v").unwrap();
        }
    }
    let raw = std::fs::read(Paths::of(&base).archive).unwrap();
    let mut at = 84usize;
    let mut bounds = Vec::new();
    while at < raw.len() {
        let len = u64::from_be_bytes(raw[at..at + 8].try_into().unwrap()) as usize;
        bounds.push((at, at + 8 + len));
        at += 8 + len;
    }
    (base, raw, bounds)
}

#[test]
fn an_intact_database_and_archive_open() {
    let d = TempDir::new();
    let (base, _, bounds) = with_commits(&d, "ok", 3);
    assert_eq!(bounds.len(), 3);
    assert!(Database::open(&base, &master_key()).is_ok());
    assert!(Database::open(&base, &master_key()).is_ok(), "and again");
}

#[test]
fn a_cut_archive_tail_is_refused_whole_or_torn() {
    let d = TempDir::new();
    let (base, raw, bounds) = with_commits(&d, "cut", 3);
    let path = Paths::of(&base).archive;
    // the last frame removed whole
    std::fs::write(&path, &raw[..bounds[1].1]).unwrap();
    match Database::open(&base, &master_key()) {
        Err(Error::ArchiveShort { anchored: 3, archive: 2 }) => {}
        other => panic!("{:?}", other.err().map(|e| e.to_string())),
    }
    // the last frame cut in the middle
    std::fs::write(&path, &raw[..raw.len() - 9]).unwrap();
    assert!(matches!(Database::open(&base, &master_key()), Err(Error::ArchiveShort { .. })));
    // an archive emptied of every frame
    std::fs::write(&path, &raw[..84]).unwrap();
    let e = Database::open(&base, &master_key()).err().unwrap();
    assert!(e.to_string().contains("ends at frame 0 but the audit journal anchored frame 3"), "{}", e);
}

#[test]
fn a_different_archive_of_the_same_length_is_refused() {
    let d = TempDir::new();
    let (base, _, _) = with_commits(&d, "swap", 3);
    let p = Paths::of(&base);
    let kf = db::keyfile::read_v2(&p, &master_key()).unwrap();
    let db_key = kf.db_key.key().clone();
    std::fs::remove_file(&p.archive).unwrap();
    let a = journal::archive::Archive::create_for(&p.archive, &db_key, &kf.db_id, kf.db_key_gen()).unwrap();
    for i in 0..3u8 {
        let mut b = store::Batch::new();
        b.put(40, &[b'x', i], b"other");
        a.append_commit(&b, 1).unwrap();
    }
    drop(a);
    match Database::open(&base, &master_key()) {
        Err(Error::ArchiveMismatch { frame: 3 }) => {}
        other => panic!("{:?}", other.err().map(|e| e.to_string())),
    }
}
