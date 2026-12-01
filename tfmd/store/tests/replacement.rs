// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A restore's swap puts other files where a store's were: `close_for_replacement` closes every connection first, so
//! no late close of an old connection can meet the new file's write-ahead log, and every later use of the old handle is
//! an error that says why.

mod common;
use common::*;
use std::time::Duration;
use store::{Batch, Reader, SqlStore, Store};

fn put(s: &dyn Store, key: &[u8], v: &[u8]) {
    let mut b = Batch::new();
    b.put(16, key, v);
    s.batch(b).unwrap();
}

#[test]
fn a_store_closed_for_replacement_refuses_every_later_use_and_leaves_its_files_complete() {
    let d = TempDir::new("replace");
    let key = test_key(7);
    let s = SqlStore::create(&d.db(), &key).unwrap();
    put(&s, b"a", b"1");
    let snap = s.snapshot().unwrap();
    assert_eq!(snap.get(16, b"a").unwrap(), Some(b"1".to_vec()));
    // closes: the snapshot's connection, the pooled readers and the writer's
    assert!(s.close_for_replacement(Duration::from_secs(5)));
    for r in [s.get(16, b"a").map(|_| ()), s.range(16, None, None, store::Direction::Forward, None).map(|_| ()), s.batch({
        let mut b = Batch::new();
        b.put(16, b"b", b"2");
        b
    }), s.snapshot().map(|_| ()), s.backup_pin().map(|_| ())] {
        let e = r.unwrap_err().to_string();
        assert!(e.contains("replaced by a restore"), "{}", e);
    }
    assert!(snap.get(16, b"a").is_err(), "a snapshot taken before is ended too");
    // no write-ahead log or shared-memory file is left behind: what was committed is in the file itself
    for ext in ["-wal", "-shm"] {
        let mut p = d.db().into_os_string();
        p.push(ext);
        assert!(!std::path::Path::new(&p).exists(), "{}", ext);
    }
    drop(snap);
    drop(s);
    // the files are whole: a store opened on them reads what was written
    let again = SqlStore::open(&d.db(), Some(&key)).unwrap();
    assert_eq!(again.get(16, b"a").unwrap(), Some(b"1".to_vec()));
}

#[test]
fn closing_with_nothing_in_progress_is_immediate_and_closing_twice_is_the_same() {
    let d = TempDir::new("replace-wait");
    let key = test_key(8);
    let s = std::sync::Arc::new(SqlStore::create(&d.db(), &key).unwrap());
    put(&*s, b"a", b"1");
    // nothing in progress: closes at once, and says so
    assert!(s.close_for_replacement(Duration::from_millis(10)));
    // closing twice is the same
    assert!(s.close_for_replacement(Duration::from_millis(10)));
}
