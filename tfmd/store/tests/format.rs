// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The storage format number (`meta.format`): a new file declares this build's, a build refuses
//! a file of an older or a newer format without writing to it, and `RawFile` reads a file of any
//! format in keyed pages.

mod common;
use common::*;
use store::{Access, Batch, Error, RawFile, SqlStore, Store, FORMAT};

fn made(d: &TempDir, rows: usize) {
    let s = SqlStore::create(&d.db(), &test_key(5)).unwrap();
    for chunk in 0..rows / 50 {
        let mut b = Batch::new();
        for i in 0..50 {
            b.put(16, format!("rec{:05}", chunk * 50 + i).as_bytes(), &[b'v'; 100]);
        }
        b.put(17, format!("other{}", chunk).as_bytes(), b"x");
        s.batch(b).unwrap();
    }
}

fn stamp(d: &TempDir, n: u32) {
    RawFile::open(&d.db(), &test_key(5), Access::ReadWrite).unwrap().set_format(n).unwrap();
}

#[test]
fn a_new_file_declares_the_current_format() {
    let d = TempDir::new("fmt");
    made(&d, 100);
    assert_eq!(FORMAT, 3);
    assert_eq!(RawFile::open(&d.db(), &test_key(5), Access::ReadOnly).unwrap().format().unwrap(), FORMAT);
}

#[test]
fn an_older_or_a_newer_format_is_refused_and_nothing_is_written() {
    let d = TempDir::new("fmt");
    made(&d, 100);
    // (format 4 is a data file a key rotation rebuilt: understood since step R2a, see `format_four_is_read_and_five_is_newer`)
    for (n, older) in [(1u32, true), (2, true), (5, false), (9, false)] {
        stamp(&d, n);
        let before = std::fs::read(d.db()).unwrap();
        let r = SqlStore::open(&d.db(), Some(&test_key(5)));
        match (r, older) {
            (Err(Error::OldFormat(f)), true) => assert_eq!(f, n),
            (Err(Error::NewerFormat(f)), false) => assert_eq!(f, n),
            (other, _) => panic!("format {}: {:?}", n, other.map(|_| ())),
        }
        assert_eq!(std::fs::read(d.db()).unwrap(), before, "the refused file is unchanged");
    }
    // The audit journal's opener takes an older format too.
    stamp(&d, 1);
    assert!(SqlStore::open_accepting(&d.db(), Some(&test_key(5)), 1).is_ok());
    assert!(matches!(SqlStore::open_accepting(&d.db(), Some(&test_key(5)), 2), Err(Error::OldFormat(1))));
    stamp(&d, 2);
    assert!(matches!(SqlStore::open(&d.db(), Some(&test_key(5))), Err(Error::OldFormat(2))), "format 2 is moved, never read as format 3");
    // A file whose declared format is not a number is not a tfmd database.
    stamp(&d, 0);
    assert!(matches!(SqlStore::open(&d.db(), Some(&test_key(5))), Err(Error::Corrupt(_))));
}

#[test]
fn format_four_is_read_and_a_rekeyed_copy_declares_it() {
    use store::{FORMAT_ROTATED, Reader};
    let d = TempDir::new("fmt");
    made(&d, 20);
    assert_eq!(FORMAT_ROTATED, 4);
    // a file of format 4 opens (it is what a rekey makes)
    stamp(&d, 4);
    assert!(SqlStore::open(&d.db(), Some(&test_key(5))).is_ok());
    stamp(&d, 3);
    // a pinned moment copied under another key: every row carried over, the format stamped, readable only with the new key
    let st = SqlStore::open(&d.db(), Some(&test_key(5))).unwrap();
    let new_key = test_key(9);
    let out = d.db().with_extension("rekeyed");
    {
        let pin = st.backup_pin().unwrap();
        assert_eq!(pin.format().unwrap(), 3);
        pin.copy_rekeyed_to(&out, &new_key, FORMAT_ROTATED).unwrap();
        assert!(matches!(pin.copy_rekeyed_to(&out, &new_key, FORMAT_ROTATED), Err(Error::Exists)), "an existing file is refused");
    }
    assert_eq!(RawFile::open(&out, &new_key, Access::ReadOnly).unwrap().format().unwrap(), 4);
    assert!(RawFile::open(&out, &test_key(5), Access::ReadOnly).is_err(), "the old key does not open the copy");
    let copy = SqlStore::open(&out, Some(&new_key)).unwrap();
    assert_eq!(copy.range(16, None, None, store::Direction::Forward, None).unwrap(), st.range(16, None, None, store::Direction::Forward, None).unwrap());
    assert_eq!(copy.range(17, None, None, store::Direction::Forward, None).unwrap(), st.range(17, None, None, store::Direction::Forward, None).unwrap());
}

#[test]
fn raw_pages_walk_a_keyspace_in_key_order_and_counts_add_up() {
    let d = TempDir::new("fmt");
    made(&d, 250);
    let r = RawFile::open(&d.db(), &test_key(5), Access::ReadOnly).unwrap();
    let counts = r.keyspaces().unwrap();
    assert_eq!(counts.iter().map(|k| (k.ks, k.rows)).collect::<Vec<_>>(), vec![(16, 250), (17, 5)]);
    let mut seen = Vec::new();
    let mut after: Option<Vec<u8>> = None;
    let mut pages = 0;
    loop {
        let page = r.page(16, after.as_deref(), 60, 1 << 20).unwrap();
        let Some(last) = page.last() else { break };
        assert!(page.len() <= 60);
        after = Some(last.key.clone());
        seen.extend(page.into_iter().map(|row| row.key));
        pages += 1;
    }
    assert_eq!(pages, 5);
    assert_eq!(seen.len(), 250);
    assert!(seen.windows(2).all(|w| w[0] < w[1]), "key order");
    // A byte cap ends a page early, but never gives an empty one while rows remain.
    let small = r.page(16, None, 1000, 1).unwrap();
    assert_eq!(small.len(), 1);
}

#[test]
fn meta_rows_are_read_and_replaced_and_a_full_scan_is_one_ordered_pass() {
    let d = TempDir::new("fmt");
    made(&d, 100);
    let r = RawFile::open(&d.db(), &test_key(5), Access::ReadWrite).unwrap();
    let created = r.meta("created").unwrap().expect("a new file records when it was made");
    assert!(r.meta("nothing").unwrap().is_none());
    r.set_meta("created", b"12345").unwrap();
    assert_eq!(r.meta("created").unwrap(), Some(b"12345".to_vec()));
    assert!(created != b"12345");
    assert!(r.set_meta("nothing", b"x").is_err(), "only an existing row is replaced");
    let mut seen: Vec<(u32, Vec<u8>)> = Vec::new();
    let n = r.scan_all(&mut |row| seen.push((row.ks, row.key.clone()))).unwrap();
    assert_eq!((n, seen.len()), (102, 102), "100 records and 2 of the other keyspace");
    assert!(seen.windows(2).all(|w| w[0] < w[1]), "keyspace, then key order");
    let ro = RawFile::open(&d.db(), &test_key(5), Access::ReadOnly).unwrap();
    assert!(ro.set_meta("created", b"1").is_err());
}

#[test]
fn an_exclusive_create_refuses_what_is_there_and_never_follows_a_link() {
    use std::os::unix::fs::PermissionsExt;
    let d = TempDir::new("fmt");
    let s = SqlStore::create_exclusive(&d.db(), &test_key(5)).unwrap();
    drop(s);
    assert_eq!(std::fs::metadata(d.db()).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(RawFile::open(&d.db(), &test_key(5), Access::ReadOnly).unwrap().format().unwrap(), FORMAT);
    assert!(matches!(SqlStore::create_exclusive(&d.db(), &test_key(5)), Err(Error::Exists)));
    let elsewhere = d.path().join("elsewhere");
    std::fs::write(&elsewhere, b"not a database").unwrap();
    let link = d.path().join("link.tfmd");
    std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
    assert!(matches!(SqlStore::create_exclusive(&link, &test_key(5)), Err(Error::Exists)));
    assert_eq!(std::fs::read(&elsewhere).unwrap(), b"not a database");
}

#[test]
fn a_read_only_handle_changes_nothing_and_cannot_write() {
    let d = TempDir::new("fmt");
    made(&d, 100);
    let before = std::fs::read(d.db()).unwrap();
    let listing = || {
        let mut v: Vec<String> = std::fs::read_dir(d.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    };
    let files = listing();
    {
        let r = RawFile::open(&d.db(), &test_key(5), Access::ReadOnly).unwrap();
        assert_eq!(r.keyspaces().unwrap().len(), 2);
        assert!(r.checkpoint().is_err());
        assert!(r.set_format(7).is_err());
    }
    assert_eq!(std::fs::read(d.db()).unwrap(), before);
    assert_eq!(listing(), files, "reading made no `-wal` or `-shm` file");
    assert!(matches!(RawFile::open(&d.path().join("none.tfmd"), &test_key(5), Access::ReadOnly), Err(Error::NotFound)));
    assert!(matches!(RawFile::open(&d.db(), &test_key(6), Access::ReadOnly), Err(Error::WrongKey)));
}
