// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Retargeting (design 8 group 8): an import lands in a database - one keyspace for the file, a
//! catalog row named after it, every record journaled - and the archive can rebuild it.

use conv::import::{import, Encoding};
use conv::{file_name_of, file_record, id_counter, write_database, IMPORT_KS};
use crypto::SecretKey;
use db::Database;
use std::ffi::OsStr;
use std::path::PathBuf;
use store::{ks, Direction, Reader};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../cleanroom/modules/conv/oracle/inputs")).join(name)
}

fn temp(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("tfmd-conv-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn master() -> SecretKey {
    SecretKey::from_bytes(&[21; 32])
}

#[test]
fn an_import_becomes_a_keyspace_a_catalog_row_and_journal_entries() {
    let dir = temp("plain");
    let imp = import(OsStr::new(fixture("plain").as_os_str()), Encoding::Utf8).unwrap();
    assert_eq!(imp.records.len(), 13);
    let base = dir.join("target");
    let db = Database::create(&base, &master()).unwrap();
    write_database(&db, &file_name_of(fixture("plain").as_os_str().as_encoded_bytes()), &imp).unwrap();
    // the records, byte for byte, in id order
    let rows = db.store().range(IMPORT_KS, None, None, Direction::Forward, None).unwrap();
    assert_eq!(rows, imp.records);
    // the file's record: key = the file's name, value = a `file/1` with the keyspace and no fields
    let cat = db.store().range(ks::FILES, None, None, Direction::Forward, None).unwrap();
    assert_eq!(cat.len(), 1);
    assert_eq!(cat[0].0, b"plain");
    let (row, def) = catalog::filerec::decode(b"plain", &cat[0].1).unwrap();
    assert_eq!((row.ks, row.sensitive, row.encrypted.is_empty(), def.is_none()), (IMPORT_KS, false, true, true));
    // the file has an id of its own (32 hex digits), so two files made alike are told apart
    assert!(db::keys::is_id(&row.id), "{:?}", row.id);
    assert_ne!(file_record(b"plain", IMPORT_KS), file_record(b"plain", IMPORT_KS), "every record made has a new id");
    assert_eq!(IMPORT_KS, 40, "the first keyspace a file can have");
    // one transaction: one archive frame; one audit entry per record and one for the catalog,
    // plus the creation event
    let frames = db.journals().archive.frames().unwrap();
    assert_eq!(frames.len(), 1);
    assert_eq!(db.verify_audit().unwrap().entries, 1 + 13 + 1 + 1, "creation event, 13 records, the catalog row, the archive anchor");
    let e = db.journals().audit.entries(1, 1).unwrap();
    assert_eq!(e[0].1.actor, "tfmd conv");
    drop(db);
    // reopen with the master key: the same rows
    let db = Database::open(&base, &master()).unwrap();
    assert_eq!(db.store().range(IMPORT_KS, None, None, Direction::Forward, None).unwrap(), imp.records);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn skipped_records_are_not_written_and_the_file_has_its_record() {
    let dir = temp("latin");
    let imp = import(OsStr::new(fixture("latin1").as_os_str()), Encoding::Utf8).unwrap();
    assert_eq!((imp.read, imp.records.len(), imp.skips.len()), (5, 2, 3));
    let db = Database::create(&dir.join("t"), &master()).unwrap();
    write_database(&db, b"latin1", &imp).unwrap();
    let rows = db.store().range(IMPORT_KS, None, None, Direction::Forward, None).unwrap();
    assert_eq!(rows.len(), 2);
    let cat = db.store().get(ks::FILES, b"latin1").unwrap().unwrap();
    let (row, def) = catalog::filerec::decode(b"latin1", &cat).unwrap();
    assert_eq!((row.ks, def.is_none()), (IMPORT_KS, true));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_next_sequential_id_becomes_the_counter_and_the_rest_of_the_header_is_not_kept() {
    let mut b = vec![0u8; 462];
    b[38] = 0x38;
    b[45] = 1;
    b[46..53].copy_from_slice(b"t_audit");
    b[458] = 7; // next sequential id
    let h = dh::header::Header::parse(&b, dh::order::Order::Little).unwrap();
    assert_eq!(id_counter(&h), Some(6), "the API gives counter + 1: the next id is 7");
    b[458] = 0;
    let h = dh::header::Header::parse(&b, dh::order::Order::Little).unwrap();
    assert_eq!(id_counter(&h), None, "a file with no next id has no counter");
}

#[test]
fn an_import_with_a_next_id_writes_the_counter_with_the_file() {
    let dir = temp("counter");
    let mut imp = import(OsStr::new(fixture("plain").as_os_str()), Encoding::Utf8).unwrap();
    imp.source.next_seq = 9;
    let db = Database::create(&dir.join("t"), &master()).unwrap();
    write_database(&db, b"plain", &imp).unwrap();
    let c = db.store().get(ks::SEQUENCES, format!("id:{}", IMPORT_KS).as_bytes()).unwrap().unwrap();
    assert_eq!(u64::from_be_bytes(c.try_into().unwrap()), 8);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_catalog_name_is_the_last_part_of_the_source_path() {
    assert_eq!(file_name_of(b"/a/b/CUSTOMER"), b"CUSTOMER");
    assert_eq!(file_name_of(b"rel/dict"), b"dict");
    assert_eq!(file_name_of(b"/a/b/c/"), b"c");
    assert_eq!(file_name_of(b".."), b"data");
}

#[test]
fn a_restore_from_the_archive_equals_the_import() {
    let dir = temp("restore");
    let imp = import(OsStr::new(fixture("grow").as_os_str()), Encoding::Utf8).unwrap();
    let base = dir.join("g");
    let db = Database::create(&base, &master()).unwrap();
    drop(db);
    std::fs::copy(db::Paths::of(&base).data, dir.join("base.tfmd")).unwrap();
    let db = Database::open(&base, &master()).unwrap();
    write_database(&db, b"grow", &imp).unwrap();
    let db_key = db::keyfile::read_any(&db::Paths::of(&base), &master()).unwrap().db_key().clone();
    drop(db);
    let restored = dir.join("restored.tfmd");
    std::fs::copy(dir.join("base.tfmd"), &restored).unwrap();
    let a = journal::archive::replay(&restored, &db_key, &db::Paths::of(&base).archive, journal::archive::Until::End).unwrap();
    assert_eq!(a.batches, 1);
    let s = store::SqlStore::open(&restored, Some(&db_key)).unwrap();
    assert_eq!(s.range(IMPORT_KS, None, None, Direction::Forward, None).unwrap(), imp.records);
    assert_eq!(imp.records.len(), 520);
    let _ = std::fs::remove_dir_all(dir);
}
