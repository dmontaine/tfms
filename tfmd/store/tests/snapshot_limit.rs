// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Design 7a item 4: a snapshot older than the store's limit is refused with "snapshot
//! expired", and an expired snapshot no longer stops the write-ahead log being checkpointed.

mod common;
use common::*;
use std::time::Duration;
use store::{Batch, Direction, Error, MemStore, Reader, SqlStore, Store};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn put(s: &dyn Store, key: &[u8], v: &[u8]) {
    let mut b = Batch::new();
    b.put(16, key, v);
    s.batch(b).unwrap();
}

/// One suite for both backends.
fn suite(s: &dyn Store) {
    s.set_snapshot_limit(ms(150));
    put(s, b"a", b"1");
    let snap = s.snapshot().unwrap();
    // inside its lifetime the snapshot reads, and stays frozen
    put(s, b"a", b"2");
    assert_eq!(snap.get(16, b"a").unwrap(), Some(b"1".to_vec()));
    assert_eq!(snap.range(16, None, None, Direction::Forward, None).unwrap().len(), 1);
    std::thread::sleep(ms(250));
    // past it, every read is refused with the one error, and stays refused
    assert_eq!(snap.get(16, b"a"), Err(Error::SnapshotExpired));
    assert_eq!(snap.range(16, None, None, Direction::Forward, None), Err(Error::SnapshotExpired));
    assert_eq!(snap.get(16, b"a"), Err(Error::SnapshotExpired));
    assert_eq!(Error::SnapshotExpired.to_string(), "snapshot expired");
    // the store itself is unaffected, and a new snapshot works
    assert_eq!(s.get(16, b"a").unwrap(), Some(b"2".to_vec()));
    let fresh = s.snapshot().unwrap();
    assert_eq!(fresh.get(16, b"a").unwrap(), Some(b"2".to_vec()));
    // the limit applies to snapshots taken after it is set; a long one keeps an old view alive
    s.set_snapshot_limit(Duration::from_secs(60));
    let long = s.snapshot().unwrap();
    std::thread::sleep(ms(200));
    assert_eq!(long.get(16, b"a").unwrap(), Some(b"2".to_vec()));
}

#[test]
fn snapshot_expires_memory_backend() {
    suite(&MemStore::new());
}

#[test]
fn snapshot_expires_sqlcipher_backend() {
    let d = TempDir::new("snaplimit");
    let s = SqlStore::create(&d.db(), &test_key(1)).unwrap();
    suite(&s);
}

#[test]
fn the_default_limit_is_five_minutes() {
    assert_eq!(store::DEFAULT_SNAPSHOT_LIMIT, Duration::from_secs(300));
}

fn wal_len(d: &TempDir) -> u64 {
    let mut p = d.db().into_os_string();
    p.push("-wal");
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

/// A snapshot nobody reads again must not keep the log from being truncated for ever: the
/// next write ends it.
#[test]
fn an_expired_snapshot_releases_the_write_ahead_log() {
    let d = TempDir::new("snapwal");
    let s = SqlStore::create(&d.db(), &test_key(2)).unwrap();
    s.set_snapshot_limit(ms(150));
    put(&s, b"seed", b"x");
    let snap = s.snapshot().unwrap();
    for i in 0..20u32 {
        put(&s, format!("k{}", i).as_bytes(), &[7u8; 2000]);
    }
    // the live snapshot stops the checkpoint
    assert!(!s.checkpoint().unwrap(), "a live snapshot should hold the log");
    assert!(wal_len(&d) > 0);
    std::thread::sleep(ms(250));
    // a write (here a small one) ends the expired snapshot; the log can now be truncated
    put(&s, b"after", b"y");
    assert!(s.checkpoint().unwrap(), "an expired snapshot must not hold the log");
    assert_eq!(wal_len(&d), 0);
    assert_eq!(snap.get(16, b"seed"), Err(Error::SnapshotExpired));
    assert_eq!(s.get(16, b"after").unwrap(), Some(b"y".to_vec()));
}
