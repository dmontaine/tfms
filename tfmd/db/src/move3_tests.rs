// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Backups stage 0: the move from storage format 2 to 3 (the key file version 2, `db_id` in the archive's header,
//! the field root stored, `IDEMPOTENCY` and `OPERATIONS` as keyspaces of their own), tested on COPIES of the
//! format-2 fixture (`cleanroom/fixtures/format2`, made by the build before this one and never regenerated; it is
//! only read, to be copied into a scratch directory), and the checks that go with it (the ids that must agree, the
//! key file that is read back, the previous one kept until the next open).

use super::*;
use crate::{master, Database};
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicU32, Ordering};

static N: AtomicU32 = AtomicU32::new(0);

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../cleanroom/fixtures/format2")
}

/// Copies `src` into `dst` with the modes a database wants (files 0600, directories 0700: git keeps no modes).
fn copy_tree(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    std::fs::set_permissions(dst, std::fs::Permissions::from_mode(0o700)).unwrap();
    for e in std::fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let to = dst.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), &to).unwrap();
            std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }
}

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Option<Fixture> {
        let src = fixture_dir();
        if !src.join("data").is_dir() {
            eprintln!("the format-2 fixture is not at {}: the tests of its move are skipped", src.display());
            return None;
        }
        let root = std::env::temp_dir().join(format!("wmv-mig3-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        copy_tree(&src.join("data"), &root.join("data"));
        // The fixture was made under the project's first name (`NAME.tfmd`, never regenerated): the copy takes the data file's current
        // name (a database opened under the old name is renamed once; `a_copy_of_the_fixture_under_the_old_file_name...` proves that).
        for e in std::fs::read_dir(root.join("data")).unwrap() {
            let p = e.unwrap().path();
            if let Some(stem) = p.to_string_lossy().strip_suffix(".tfmd") {
                std::fs::rename(&p, format!("{}.wmv", stem)).unwrap();
            }
        }
        std::fs::copy(src.join("master.hex"), root.join("master.hex")).unwrap();
        std::fs::set_permissions(root.join("master.hex"), std::fs::Permissions::from_mode(0o600)).unwrap();
        Some(Fixture { root })
    }

    fn base(&self, name: &str) -> PathBuf {
        self.root.join("data").join(name)
    }

    fn master(&self) -> SecretKey {
        master::load(&self.root.join("master.hex")).unwrap()
    }

    fn key(&self, name: &str) -> SecretKey {
        read_key_file(&Paths::of(&self.base(name)), &self.master()).unwrap()
    }

    fn four(&self, name: &str) -> Vec<Vec<u8>> {
        Paths::of(&self.base(name)).all().iter().map(|f| std::fs::read(f).unwrap()).collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn rows_of(path: &Path, key: &SecretKey) -> Vec<RawRow> {
    let f = RawFile::open(path, key, Access::ReadOnly).unwrap();
    let mut out = Vec::new();
    for kc in f.keyspaces().unwrap() {
        for_each_row(&f, kc.ks, &mut |r| {
            out.push(r.clone());
            Ok(())
        })
        .unwrap();
    }
    out.sort_by(|a, b| (a.ks, &a.key).cmp(&(b.ks, &b.key)));
    out
}

fn fmt_of(path: &Path, key: &SecretKey) -> u32 {
    RawFile::open(path, key, Access::ReadOnly).unwrap().format().unwrap()
}

fn opts() -> Options {
    Options::default()
}

/// Puts rows into a COPY of a format-2 data file (as the build that made it would have), leaving it format 2.
fn put_v2(data: &Path, key: &SecretKey, rows: &[(Keyspace, &[u8], &[u8])]) {
    RawFile::open(data, key, Access::ReadWrite).unwrap().set_format(FORMAT).unwrap();
    {
        let s = SqlStore::open(data, Some(key)).unwrap();
        let mut b = Batch::new();
        for (k, key, v) in rows {
            b.put(*k, key, v);
        }
        store::Store::batch(&s, b).unwrap();
    }
    RawFile::open(data, key, Access::ReadWrite).unwrap().set_format(2).unwrap();
}

#[test]
fn the_dry_run_of_a_format_2_database_changes_no_file_and_says_what_it_would_do() {
    let Some(f) = Fixture::new() else { return };
    for name in ["system", "main", "shop"] {
        let paths = Paths::of(&f.base(name));
        let key = f.key(name);
        let (before, listing) = (f.four(name), std::fs::read_dir(f.root.join("data")).unwrap().count());
        let o = Options { field_root: Some(crate::field_root(&f.master())), master: Some(f.master()), ..opts() };
        let p = plan(&paths, name, &key, &o).unwrap();
        assert_eq!(p.format, 2);
        assert!(p.can_move() && p.refusals.is_empty(), "{:?}", p.refusals);
        assert_eq!(p.backup_dir, f.base(&format!("{}.format2", name)));
        assert_eq!(p.applied, p.archive.as_ref().unwrap().live_seq, "the data file stands at the archive's last applied commit");
        let text = p.render();
        assert!(text.contains("is in storage format 2; this build uses format 3") && text.contains("key file is made again as version 2") && text.contains("nothing blocks the move"), "{}", text);
        assert!(text.contains("kept answer(s) of an Idempotency-Key move from ACTION_CONFIRMATIONS to IDEMPOTENCY"), "{}", text);
        assert_eq!(f.four(name), before, "{}: the dry run wrote to a file", name);
        assert_eq!(std::fs::read_dir(f.root.join("data")).unwrap().count(), listing);
    }
}

#[test]
fn every_database_of_the_format_2_fixture_moves_and_reads_the_same() {
    let Some(f) = Fixture::new() else { return };
    let master = f.master();
    for name in ["main", "shop", "system"] {
        let paths = Paths::of(&f.base(name));
        let key = f.key(name);
        let original = f.four(name);
        let rows_before = rows_of(&paths.data, &key);
        let audit_before = audit_entry_count(&paths, &key).unwrap();
        let head = archive::legacy_head(&paths.archive, &key).unwrap();
        assert_eq!(fmt_of(&paths.data, &key), 2);

        let moved = match migrate_database(&paths.base, &master, false, &opts()).unwrap() {
            Outcome::Moved(r) => r,
            other => panic!("{}: {:?}", name, other),
        };
        assert_eq!((moved.rows, moved.archive_frames, moved.resumed), (rows_before.len() as u64, head.live_seq, false), "{}", name);
        assert_eq!(moved.backup_dir, f.base(&format!("{}.format2", name)));
        assert!(!Names::of(&paths).data_new.exists() && !Names::of(&paths).key_new.exists() && !Names::of(&paths).ready.exists(), "nothing of the move is left");

        // the data file: format 3, every row where it was (the kept answers and the operations in their own keyspaces)
        assert_eq!(fmt_of(&paths.data, &key), FORMAT);
        let mut expected: Vec<RawRow> = rows_before.iter().map(|r| RawRow { ks: keyspace_v3(r.ks, &r.key), key: r.key.clone(), value: r.value.clone() }).collect();
        expected.sort_by(|a, b| (a.ks, &a.key).cmp(&(b.ks, &b.key)));
        assert_eq!(rows_of(&paths.data, &key), expected, "{}: every record, encrypted value, index and state row is the same", name);

        // the old files, under their own names, in NAME.format2
        let kept = f.base(&format!("{}.format2", name));
        let mut names: Vec<String> = std::fs::read_dir(&kept).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, vec![format!("{}.audit", name), format!("{}.key", name), format!("{}.wal-archive", name), format!("{}.wmv", name)]);
        for (i, ext) in ["wmv", "key", "audit", "wal-archive"].iter().enumerate() {
            assert_eq!(std::fs::read(kept.join(format!("{}.{}", name, ext))).unwrap(), original[i], "{}.{} is kept as it was", name, ext);
        }
        assert_eq!(std::fs::metadata(&kept).unwrap().permissions().mode() & 0o777, 0o700);

        // the key file, version 2: the id every file agrees on, the key as it was, the field root as it was DERIVED
        let kf = keyfile::read_v2(&paths, &master).unwrap();
        let data_id = RawFile::open(&paths.data, &key, Access::ReadOnly).unwrap().get(ks::DB_ID, b"db_id").unwrap().unwrap();
        assert_eq!(kf.db_id.as_bytes(), data_id.as_slice(), "{}: the id the data file recorded is the one the key file records", name);
        assert_eq!((kf.master_gen, kf.db_key_gen(), kf.field_root_gen()), (1, 1, 1));
        assert_eq!(kf.master_fp, keyfile::fingerprint(&master));
        assert_eq!(kf.db_key.key().as_bytes(), key.as_bytes(), "the database key is the one it was");
        assert_eq!(kf.field_root.key().as_bytes(), crate::field_root(&master).as_bytes(), "generation 1 of the field root is what was derived: no value is sealed again");
        assert_eq!(kf.system.is_some(), name == "system");
        if let Some(s) = &kf.system {
            let d = keyfile::SystemKeys::derived(&master);
            assert_eq!(s.token.key().as_bytes(), d.token.key().as_bytes(), "a token made before the move is still hashed the same way");
            assert_eq!(s.totp.key().as_bytes(), d.totp.key().as_bytes());
            assert_eq!(s.ai.key().as_bytes(), d.ai.key().as_bytes());
        }
        // the previous key file is kept until the next successful open (the move's own read-back does not count)
        assert_eq!(std::fs::read(keyfile::prev_path(&paths)).unwrap(), original[1]);

        // the archive: a new file whose header names the id and the key generation, from the old head
        let h = archive::read_header(&paths.archive).unwrap();
        assert_eq!((h.base_seq, h.base_hash, h.db_id.as_str(), h.key_gen), (head.live_seq, head.live_head, kf.db_id.as_str(), 1));
        assert_eq!(&std::fs::read(&paths.archive).unwrap()[..8], b"TFMDWAL3");
        assert_eq!(std::fs::read(&paths.archive).unwrap().len(), 84, "no frame of its own yet");

        // the database opens (the next successful open: the previous key file goes), reads as before, its audit
        // journal verifies with one entry for the move and the anchor of the new archive's base
        let db = Database::open(&paths.base, &master).unwrap();
        assert!(!keyfile::prev_path(&paths).exists(), "{}: the next successful open removed the previous key file", name);
        assert_eq!(db.db_id(), kf.db_id);
        assert_eq!(db.generations(), (1, 1, 1));
        assert_eq!(db.system_keys().is_some(), name == "system");
        assert_eq!(db.verify_audit().unwrap().entries, audit_before + 2);
        let last = db.journals().audit.entries(audit_before, 10).unwrap();
        assert_eq!(last.len(), 2);
        assert_eq!((last[0].1.action, last[0].1.record_id.as_slice()), (Action::KeyEvent, b"database moved to storage format 3".as_slice()));
        // every field key is the one it was: the database's crypt holds the stored root
        assert_eq!(db.crypt().root().as_bytes(), crate::field_root(&master).as_bytes());
        drop(db);
        // and again: nothing is written by a second open
        let (data, key_file, archive_bytes) = (std::fs::read(&paths.data).unwrap(), std::fs::read(&paths.key).unwrap(), std::fs::read(&paths.archive).unwrap());
        drop(Database::open(&paths.base, &master).unwrap());
        assert_eq!(std::fs::read(&paths.key).unwrap(), key_file);
        assert_eq!(std::fs::read(&paths.archive).unwrap(), archive_bytes);
        assert_eq!(std::fs::read(&paths.data).unwrap().len(), data.len());
        assert!(matches!(migrate_database(&paths.base, &master, false, &opts()), Ok(Outcome::Current)));
    }
}

#[test]
fn the_first_open_moves_a_database_of_format_2_and_the_key_file_it_replaced_stays_for_the_next_open() {
    let Some(f) = Fixture::new() else { return };
    let paths = Paths::of(&f.base("shop"));
    let original = f.four("shop");
    let rows_before = rows_of(&paths.data, &f.key("shop"));
    let db = Database::open(&paths.base, &f.master()).unwrap();
    assert_eq!(fmt_of(&paths.data, &f.key("shop")), FORMAT);
    // an open that made the move leaves the key file it replaced; the next one removes it
    assert_eq!(std::fs::read(keyfile::prev_path(&paths)).unwrap(), original[1]);
    drop(db);
    assert_eq!(rows_of(&paths.data, &f.key("shop")), rows_before);
    drop(Database::open(&paths.base, &f.master()).unwrap());
    assert!(!keyfile::prev_path(&paths).exists());
}

#[test]
fn the_kept_answers_and_the_operations_each_move_to_a_keyspace_of_their_own() {
    let Some(f) = Fixture::new() else { return };
    let paths = Paths::of(&f.base("system"));
    let key = f.key("system");
    put_v2(
        &paths.data,
        &key,
        &[
            (ks::ACTION_CONFIRMATIONS, b"idem/aa11", br#"{"kind":"idempotency/1"}"#),
            (ks::ACTION_CONFIRMATIONS, b"idem/bb22", br#"{"kind":"idempotency/1"}"#),
            (ks::ACTION_CONFIRMATIONS, b"ops/cc33", br#"{"kind":"operation/1"}"#),
            (ks::ACTION_CONFIRMATIONS, b"oauth/c/dd44", br#"{"kind":"oauth-client/1"}"#),
            (ks::ACTION_CONFIRMATIONS, b"a1b2c3", br#"{"kind":"approval"}"#),
        ],
    );
    let o = Options { field_root: Some(crate::field_root(&f.master())), master: Some(f.master()), ..opts() };
    let p = plan(&paths, "system", &key, &o).unwrap();
    assert!(p.notes.iter().any(|n| n.contains("2 kept answer(s)") && n.contains("1 operation(s)")), "{:?}", p.notes);
    assert!(matches!(migrate_database(&paths.base, &f.master(), false, &opts()).unwrap(), Outcome::Moved(_)));
    let new = rows_of(&paths.data, &key);
    let ids = |k: Keyspace| new.iter().filter(|r| r.ks == k).map(|r| String::from_utf8_lossy(&r.key).into_owned()).collect::<Vec<_>>();
    assert_eq!(ids(ks::IDEMPOTENCY), vec!["idem/aa11", "idem/bb22"]);
    assert_eq!(ids(ks::OPERATIONS), vec!["ops/cc33"]);
    assert!(ids(ks::ACTION_CONFIRMATIONS).contains(&"oauth/c/dd44".to_string()) && ids(ks::ACTION_CONFIRMATIONS).contains(&"a1b2c3".to_string()));
    assert!(!ids(ks::ACTION_CONFIRMATIONS).iter().any(|k| k.starts_with("idem/") || k.starts_with("ops/")), "one kind of record in each keyspace");
    // the rule holds for a commit of the open database, too
    let db = Database::open(&paths.base, &f.master()).unwrap();
    let mut b = Batch::new();
    b.put(ks::ACTION_CONFIRMATIONS, b"idem/ee55", br#"{"kind":"idempotency/1"}"#);
    assert!(db.commit(b, &[]).is_err());
}

#[test]
fn undo_migrate_rebuilds_the_data_file_from_the_format_2_files_and_the_live_archive() {
    let Some(f) = Fixture::new() else { return };
    let paths = Paths::of(&f.base("main"));
    {
        let db = Database::open(&paths.base, &f.master()).unwrap();
        // a write after the move: the new archive holds it
        let mut b = Batch::new();
        let mut o = settings::Overrides::new();
        o.set(settings::find("apps_enabled").unwrap(), settings::Value::Bool(true));
        b.put(ks::DB_SETTINGS, settings::KEY, &o.encode(settings::Scope::Database));
        db.commit(b, &[]).unwrap();
    }
    let out = f.root.join("main.restored.wmv");
    let r = restore(&paths.base, &f.base("main.format2"), &f.master(), &out).unwrap();
    assert!(r.differences.is_empty(), "{:?}", r.differences);
    assert!(r.batches >= 1);
    assert_eq!(fmt_of(&out, &f.key("main")), FORMAT);
}

#[test]
fn the_id_must_agree_in_the_data_file_the_key_file_and_the_archive() {
    let Some(f) = Fixture::new() else { return };
    let master = f.master();
    let paths = Paths::of(&f.base("shop"));
    drop(Database::open(&paths.base, &master).unwrap());
    drop(Database::open(&paths.base, &master).unwrap());
    // a key file of another database (its own id, the same key): refused, naming the three files
    let mut kf = keyfile::read_v2(&paths, &master).unwrap();
    let real = kf.db_id.clone();
    kf.db_id = "0123456789abcdef0123456789abcdef".to_string();
    keyfile::rewrite(&paths, &master, &kf).unwrap();
    let e = Database::open(&paths.base, &master).err().expect("refused").to_string();
    assert!(e.contains("differs between its files") && e.contains("shop.wmv") && e.contains("shop.key") && e.contains("shop.wal-archive"), "{}", e);
    assert!(e.contains(&real) && e.contains("0123456789abcdef0123456789abcdef"), "{}", e);
    // ... and the key file kept as .prev is the one that was there, until an open succeeds
    assert!(keyfile::prev_path(&paths).exists(), "a failed open does not remove it");
    kf.db_id = real.clone();
    keyfile::rewrite(&paths, &master, &kf).unwrap();
    drop(Database::open(&paths.base, &master).unwrap());
    assert!(!keyfile::prev_path(&paths).exists());
    // an archive of another database: refused too
    let archive_bytes = std::fs::read(&paths.archive).unwrap();
    let other = f.root.join("other.wal-archive");
    let key = f.key("shop");
    drop(Archive::create_for(&other, &key, "fedcba9876543210fedcba9876543210", 1).unwrap());
    std::fs::rename(&other, &paths.archive).unwrap();
    let e = Database::open(&paths.base, &master).err().expect("refused").to_string();
    assert!(e.contains("differs between its files") && e.contains("fedcba9876543210fedcba9876543210"), "{}", e);
    std::fs::write(&paths.archive, &archive_bytes).unwrap();
    // an archive sealed under another generation of the database key: refused
    let gen2 = f.root.join("gen2.wal-archive");
    drop(Archive::create_for(&gen2, &key, &real, 2).unwrap());
    std::fs::rename(&gen2, &paths.archive).unwrap();
    let e = Database::open(&paths.base, &master).err().expect("refused").to_string();
    assert!(e.contains("generation 2") && e.contains("generation 1"), "{}", e);
    std::fs::write(&paths.archive, &archive_bytes).unwrap();
    drop(Database::open(&paths.base, &master).unwrap());
}

#[test]
fn a_data_file_without_a_record_of_its_id_gets_it_from_the_key_file_and_the_archive_never_from_the_key() {
    // (a data file rebuilt from an empty base by replaying the archive has no `db_id` row)
    let dir = std::env::temp_dir().join(format!("wmv-mig3-id-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    let master = SecretKey::from_bytes(&[5; 32]);
    let base = dir.join("rebuilt");
    let id = {
        let db = Database::create(&base, &master).unwrap();
        assert!(crate::keys::is_id(db.db_id()));
        assert_ne!(db.db_id(), crate::keys::db_id_of(&read_key_file(&Paths::of(&base), &master).unwrap()), "an id is random, not derived from the key");
        db.db_id().to_string()
    };
    // remove the id row from the data file
    let paths = Paths::of(&base);
    let key = read_key_file(&paths, &master).unwrap();
    {
        let s = SqlStore::open(&paths.data, Some(&key)).unwrap();
        let mut b = Batch::new();
        b.delete(ks::DB_ID, crate::DB_ID_KEY);
        store::Store::batch(&s, b).unwrap();
    }
    let db = Database::open(&base, &master).unwrap();
    assert_eq!(db.db_id(), id, "the id came back from the key file and the archive that agree");
    let v = <_ as store::Reader>::get(db.store().as_ref(), ks::DB_ID, crate::DB_ID_KEY).unwrap().unwrap();
    assert_eq!(v, id.as_bytes());
    drop(db);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_new_database_has_a_key_file_of_version_2_with_its_id_and_its_generations() {
    let dir = std::env::temp_dir().join(format!("wmv-mig3-new-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    let master = SecretKey::from_bytes(&[6; 32]);
    for name in ["shop", "system"] {
        let base = dir.join(name);
        let db = Database::create(&base, &master).unwrap();
        let paths = Paths::of(&base);
        let kf = keyfile::read_v2(&paths, &master).unwrap();
        assert_eq!(kf.db_id, db.db_id());
        assert_eq!(db.generations(), (1, 1, 1));
        assert_eq!(kf.system.is_some(), name == "system", "only the system database's key file holds the system keys");
        assert_ne!(kf.field_root.key().as_bytes(), crate::field_root(&master).as_bytes(), "a new database's field root is its own, not derived from the master key");
        let h = archive::read_header(&paths.archive).unwrap();
        assert_eq!((h.db_id.as_str(), h.key_gen, h.base_seq), (db.db_id(), 1, 0));
        assert_eq!(db.journals().archive.db_id(), db.db_id());
        // the key file is one authenticated envelope: the clear header is the associated data
        let bytes = std::fs::read(&paths.key).unwrap();
        assert!(bytes.starts_with(b"TFMDKEY\x02"));
        for at in [3usize, 10, 12 + name.len(), bytes.len() - 1] {
            let mut bad = bytes.clone();
            bad[at] ^= 1;
            assert!(KeyFile::decode(&bad, &master).is_err(), "a changed byte at {} is refused", at);
        }
        // another master key is told apart from damage, by its fingerprint
        let e = KeyFile::decode(&bytes, &SecretKey::from_bytes(&[7; 32])).err().expect("refused").to_string();
        assert!(e.contains("fingerprint") && e.contains(&keyfile::fingerprint_text(&keyfile::fingerprint(&master))), "{}", e);
        drop(db);
        // the system keys of a new system database are its own (random), and survive a reopen
        let again = Database::open(&base, &master).unwrap();
        assert_eq!(again.system_keys().map(|k| k.token.key().as_bytes().to_vec()), kf.system.as_ref().map(|k| k.token.key().as_bytes().to_vec()));
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_key_file_rewrite_is_read_back_and_the_old_one_is_kept_until_the_next_open() {
    let dir = std::env::temp_dir().join(format!("wmv-mig3-kf-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    let master = SecretKey::from_bytes(&[8; 32]);
    let base = dir.join("hobby");
    drop(Database::create(&base, &master).unwrap());
    let paths = Paths::of(&base);
    let before = std::fs::read(&paths.key).unwrap();
    let mut kf = keyfile::read_v2(&paths, &master).unwrap();
    // a slot with its own generation, and a kept-for-reading one
    kf.field_root.next = Some(keyfile::Slot { gen: 2, key: SecretKey::generate() });
    kf.field_root.kept.push(keyfile::Slot { gen: 0, key: SecretKey::generate() });
    keyfile::rewrite(&paths, &master, &kf).unwrap();
    assert_eq!(std::fs::read(keyfile::prev_path(&paths)).unwrap(), before, "the previous key file is kept");
    assert!(!keyfile::new_path(&paths).exists());
    let back = keyfile::read_v2(&paths, &master).unwrap();
    assert!(back.same_as(&kf) && back.field_root.next.as_ref().map(|s| s.gen) == Some(2) && back.field_root.kept.len() == 1);
    assert_eq!((back.db_key_gen(), back.field_root_gen()), (1, 1), "the counters are named apart: the next slot does not change the current generation");
    drop(Database::open(&paths.base, &master).unwrap());
    assert!(!keyfile::prev_path(&paths).exists(), "a successful open removes it");
    // a rewrite that does not read back is refused before anything is replaced: the pending file is written under a
    // master key and read with the same one, so it cannot be made to differ here; what is checked is that a
    // stale `.new` of a crash is replaced, never trusted
    let current = std::fs::read(&paths.key).unwrap();
    std::fs::write(keyfile::new_path(&paths), b"half a key file").unwrap();
    keyfile::write_pending(&paths, &master, &kf).unwrap();
    assert_eq!(std::fs::read(&paths.key).unwrap(), current, "writing the pending file leaves the key file in place alone");
    assert!(KeyFile::decode(&std::fs::read(keyfile::new_path(&paths)).unwrap(), &master).unwrap().same_as(&kf));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn what_a_move_that_did_not_finish_left_is_removed_by_the_next_run() {
    let Some(f) = Fixture::new() else { return };
    let paths = Paths::of(&f.base("main"));
    let n = Names::of(&paths);
    // a partial build of every `.new` and a half-made backup directory
    for p in [&n.data_new, &n.archive_new, &n.audit_new, &n.key_new, &n.ready] {
        std::fs::write(p, b"partial").unwrap();
    }
    std::fs::create_dir(&n.partial_v2).unwrap();
    std::fs::write(n.partial_v2.join("main.wmv"), b"half").unwrap();
    let before = f.four("main");
    match migrate_database(&paths.base, &f.master(), false, &opts()).unwrap() {
        Outcome::Moved(r) => assert!(!r.resumed),
        other => panic!("{:?}", other),
    }
    assert!(!n.partial_v2.exists() && !n.ready.exists() && !n.key_new.exists());
    assert_eq!(std::fs::read(n.backup_v2.join("main.wmv")).unwrap(), before[0]);
    drop(Database::open(&paths.base, &f.master()).unwrap());
}

#[test]
fn an_unmoved_database_with_a_key_file_of_version_2_is_refused_naming_the_files() {
    let Some(f) = Fixture::new() else { return };
    let master = f.master();
    let paths = Paths::of(&f.base("shop"));
    let key = f.key("shop");
    // a version 2 key file made for the database, beside a data file still in format 2
    let id = RawFile::open(&paths.data, &key, Access::ReadOnly).unwrap().get(ks::DB_ID, b"db_id").unwrap().map(|v| String::from_utf8(v).unwrap()).unwrap();
    let kf = KeyFile::from_v1("shop", &master, &id, &key, false);
    std::fs::remove_file(&paths.key).unwrap();
    keyfile::write_new(&paths, &master, &kf).unwrap();
    let e = Database::open(&paths.base, &master).err().expect("refused").to_string();
    assert!(e.contains("version 2 key file") && e.contains("shop.key") && e.contains("storage format 2"), "{}", e);
}
