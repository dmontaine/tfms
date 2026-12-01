// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Test group 1 (interface parity: one suite, two backends) and group 2 (atomicity and isolation).

mod common;
use common::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use store::{prefix_end, Batch, Direction, MemStore, Reader, SqlStore, Store};

fn k(s: &str) -> Vec<u8> {
    s.as_bytes().to_vec()
}

fn suite(s: &dyn Store) {
    // get / put / delete / overwrite
    assert_eq!(s.get(16, b"a").unwrap(), None);
    let mut b = Batch::new();
    b.put(16, b"a", b"1").put(16, b"b", b"2").put(17, b"a", b"other");
    s.batch(b).unwrap();
    assert_eq!(s.get(16, b"a").unwrap(), Some(k("1")));
    assert_eq!(s.get(17, b"a").unwrap(), Some(k("other")));
    let mut b = Batch::new();
    b.put(16, b"a", b"11").delete(16, b"b");
    s.batch(b).unwrap();
    assert_eq!(s.get(16, b"a").unwrap(), Some(k("11")));
    assert_eq!(s.get(16, b"b").unwrap(), None);
    // operations in a batch apply in order
    let mut b = Batch::new();
    b.put(16, b"x", b"1").delete(16, b"x").put(16, b"y", b"1").put(16, b"y", b"2").delete(16, b"z").put(16, b"z", b"9");
    s.batch(b).unwrap();
    assert_eq!(s.get(16, b"x").unwrap(), None);
    assert_eq!(s.get(16, b"y").unwrap(), Some(k("2")));
    assert_eq!(s.get(16, b"z").unwrap(), Some(k("9")));
    // empty batch, empty key, empty value, binary values, the largest keyspace
    s.batch(Batch::new()).unwrap();
    let mut b = Batch::new();
    b.put(18, b"", b"").put(18, &[0, 0xFF, 0x1D], &[0, 1, 2, 0xFF]).put(u32::MAX, b"k", b"v");
    s.batch(b).unwrap();
    assert_eq!(s.get(18, b"").unwrap(), Some(vec![]));
    assert_eq!(s.get(18, &[0, 0xFF, 0x1D]).unwrap(), Some(vec![0, 1, 2, 0xFF]));
    assert_eq!(s.get(u32::MAX, b"k").unwrap(), Some(k("v")));
    // delete of a missing key is not an error
    let mut b = Batch::new();
    b.delete(16, b"never");
    s.batch(b).unwrap();

    // range: byte order, bounds, direction, limit, keyspace isolation
    let mut b = Batch::new();
    for key in [&b"\x00"[..], b"a", b"ab", b"b", b"\xC3\xA9", b"\xFF"] {
        b.put(20, key, key);
    }
    b.put(19, b"zzz", b"neighbour").put(21, b"", b"neighbour");
    s.batch(b).unwrap();
    let keys = |v: Vec<(Vec<u8>, Vec<u8>)>| v.into_iter().map(|(k, _)| k).collect::<Vec<_>>();
    let all = keys(s.range(20, None, None, Direction::Forward, None).unwrap());
    assert_eq!(all, vec![k("\0"), k("a"), k("ab"), k("b"), b"\xC3\xA9".to_vec(), b"\xFF".to_vec()]);
    let rev = keys(s.range(20, None, None, Direction::Reverse, None).unwrap());
    let mut want = all.clone();
    want.reverse();
    assert_eq!(rev, want);
    assert_eq!(keys(s.range(20, Some(b"a"), Some(b"b"), Direction::Forward, None).unwrap()), vec![k("a"), k("ab")]);
    assert_eq!(keys(s.range(20, Some(b"ab"), None, Direction::Forward, Some(2)).unwrap()), vec![k("ab"), k("b")]);
    assert_eq!(keys(s.range(20, None, Some(b"b"), Direction::Reverse, Some(2)).unwrap()), vec![k("ab"), k("a")]);
    assert_eq!(keys(s.range(20, Some(b"b"), Some(b"a"), Direction::Forward, None).unwrap()), Vec::<Vec<u8>>::new());
    assert_eq!(keys(s.range(20, None, None, Direction::Forward, Some(0)).unwrap()), Vec::<Vec<u8>>::new());
    assert_eq!(keys(s.range(99, None, None, Direction::Forward, None).unwrap()), Vec::<Vec<u8>>::new());
    assert_eq!(s.range(20, Some(b"b"), Some(b"c"), Direction::Forward, None).unwrap(), vec![(k("b"), k("b"))]);
    let top = keys(s.range(u32::MAX, None, None, Direction::Forward, None).unwrap());
    assert_eq!(top, vec![k("k")]);
    // prefix scan
    let end = prefix_end(b"a").unwrap();
    assert_eq!(keys(s.range(20, Some(b"a"), Some(&end), Direction::Forward, None).unwrap()), vec![k("a"), k("ab")]);

    // snapshots: frozen against later commits, independent of each other
    let snap1 = s.snapshot().unwrap();
    let mut b = Batch::new();
    b.put(30, b"s", b"new").delete(20, b"a");
    s.batch(b).unwrap();
    let snap2 = s.snapshot().unwrap();
    assert_eq!(snap1.get(30, b"s").unwrap(), None);
    assert_eq!(snap1.get(20, b"a").unwrap(), Some(k("a")));
    assert_eq!(snap2.get(30, b"s").unwrap(), Some(k("new")));
    assert_eq!(snap2.get(20, b"a").unwrap(), None);
    assert_eq!(snap1.range(20, None, None, Direction::Forward, None).unwrap().len(), 6);
    assert_eq!(snap2.range(20, None, None, Direction::Forward, None).unwrap().len(), 5);
    // many open snapshots do not block a writer
    let many: Vec<_> = (0..12).map(|_| s.snapshot().unwrap()).collect();
    let mut b = Batch::new();
    b.put(30, b"s", b"newer");
    s.batch(b).unwrap();
    assert_eq!(s.get(30, b"s").unwrap(), Some(k("newer")));
    for m in &many {
        assert_eq!(m.get(30, b"s").unwrap(), Some(k("new")));
    }
    drop(many);
    drop(snap1);
    drop(snap2);
    assert_eq!(s.get(30, b"s").unwrap(), Some(k("newer")));

    // large values
    let big = vec![0xABu8; 3 * 1024 * 1024];
    let mut b = Batch::new();
    b.put(31, b"big", &big);
    s.batch(b).unwrap();
    assert_eq!(s.get(31, b"big").unwrap().unwrap(), big);
}

#[test]
fn interface_parity_memory_backend() {
    suite(&MemStore::new());
}

#[test]
fn interface_parity_sqlcipher_backend() {
    let d = TempDir::new("iface");
    let s = SqlStore::create(&d.db(), &test_key(1)).unwrap();
    suite(&s);
    assert_eq!(s.integrity_problems().unwrap(), Vec::<String>::new());
    drop(s);
    // reopen: everything is still there
    let s = SqlStore::open(&d.db(), Some(&test_key(1))).unwrap();
    assert_eq!(s.get(30, b"s").unwrap(), Some(k("newer")));
    assert_eq!(s.get(16, b"y").unwrap(), Some(k("2")));
}

#[test]
fn create_refuses_existing_and_open_refuses_missing() {
    let d = TempDir::new("exists");
    let s = SqlStore::create(&d.db(), &test_key(1)).unwrap();
    drop(s);
    assert!(matches!(SqlStore::create(&d.db(), &test_key(1)), Err(store::Error::Exists)));
    assert!(matches!(SqlStore::open(&d.path().join("none.tfmd"), Some(&test_key(1))), Err(store::Error::NotFound)));
}

/// Readers must see every batch whole: each batch sets all keys to the same counter.
fn hammer(s: Arc<dyn Store>, keys: usize, batches: usize, readers: usize) {
    let mut b = Batch::new();
    for i in 0..keys {
        b.put(40, format!("k{:05}", i).as_bytes(), &0u64.to_be_bytes());
    }
    s.batch(b).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let mut hs = Vec::new();
    for r in 0..readers {
        let s = s.clone();
        let stop = stop.clone();
        hs.push(std::thread::spawn(move || {
            let mut seen = 0u64;
            let mut checks = 0u64;
            while !stop.load(Ordering::Relaxed) {
                if r % 2 == 0 {
                    // one range call must be one view
                    let rows = s.range(40, None, None, Direction::Forward, None).unwrap();
                    assert_eq!(rows.len(), keys);
                    let first = rows[0].1.clone();
                    assert!(rows.iter().all(|(_, v)| *v == first), "partial batch seen in range");
                    let n = u64::from_be_bytes(first.try_into().unwrap());
                    assert!(n >= seen, "time went backwards");
                    seen = n;
                } else {
                    // a snapshot must give one view across separate gets
                    let snap = s.snapshot().unwrap();
                    let a = snap.get(40, b"k00000").unwrap().unwrap();
                    std::thread::yield_now();
                    let z = snap.get(40, format!("k{:05}", keys - 1).as_bytes()).unwrap().unwrap();
                    assert_eq!(a, z, "partial batch seen across gets");
                    let a2 = snap.get(40, b"k00000").unwrap().unwrap();
                    assert_eq!(a, a2, "snapshot moved");
                }
                checks += 1;
            }
            checks
        }));
    }
    for n in 1..=batches as u64 {
        let mut b = Batch::new();
        for i in 0..keys {
            b.put(40, format!("k{:05}", i).as_bytes(), &n.to_be_bytes());
        }
        s.batch(b).unwrap();
    }
    stop.store(true, Ordering::Relaxed);
    let total: u64 = hs.into_iter().map(|h| h.join().unwrap()).sum();
    assert!(total > 0);
}

#[test]
fn atomicity_concurrent_readers_memory_backend() {
    hammer(Arc::new(MemStore::new()), 300, 300, 4);
}

#[test]
fn atomicity_concurrent_readers_sqlcipher_backend() {
    let d = TempDir::new("atomic");
    let s = SqlStore::create(&d.db(), &test_key(2)).unwrap();
    hammer(Arc::new(s), 500, 60, 4);
}
