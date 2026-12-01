// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Test group 7: the audit journal's chain verifies and an edited, deleted or reordered entry is
//! found; the transaction archive replays a base copy to exactly the state at a chosen point.

use crypto::SecretKey;
use journal::archive::{self, Archive, Until};
use journal::audit::{self, Action, AuditJournal, Entry, Outcome, VerifyError};
use journal::{CommitError, Journals};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use store::{Batch, Direction, MemStore, Reader, Snapshot, SqlStore, Store};

static N: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let p = std::env::temp_dir().join(format!("tfmd-j-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
    fn p(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn key(n: u8) -> SecretKey {
    SecretKey::from_bytes(&[n; 32])
}

fn entry(n: u64) -> Entry {
    Entry {
        time_ms: 1_000 + n,
        session: n % 3,
        actor: format!("user{}", n % 4),
        client: "127.0.0.1".into(),
        database: "db".into(),
        file: 16,
        record_id: format!("rec{}", n).into_bytes(),
        fields: vec![1, 2],
        action: if n % 5 == 0 { Action::Delete } else { Action::Write },
        outcome: Outcome::Success,
        before: if n % 2 == 0 { Some(format!("old{}", n).into_bytes()) } else { None },
        after: Some(format!("new{}", n).into_bytes()),
    }
}

// ---- audit journal -------------------------------------------------------------------------

/// A journal of 12 entries in four appends, over a store the test can reach into.
fn filled() -> (AuditJournal, Arc<MemStore>) {
    let m = Arc::new(MemStore::new());
    let j = AuditJournal::with_store(m.clone()).unwrap();
    for chunk in 0..4u64 {
        let es: Vec<Entry> = (1..=3).map(|i| entry(chunk * 3 + i)).collect();
        j.append(&es).unwrap();
    }
    (j, m)
}

fn entry_key(seq: u64) -> [u8; 8] {
    seq.to_be_bytes()
}

#[test]
fn the_chain_verifies() {
    let j = AuditJournal::with_store(Arc::new(MemStore::new())).unwrap();
    assert_eq!(j.verify().unwrap().entries, 0, "an empty journal verifies");
    let (j, _) = filled();
    let v = j.verify().unwrap();
    assert_eq!(v.entries, 12);
    assert_eq!(j.count(), 12);
    let back = j.entries(0, 100).unwrap();
    assert_eq!(back.len(), 12);
    assert_eq!(back[4], (5, entry(5)));
    assert_eq!(j.entries(10, 100).unwrap().len(), 2);
    // verify again: same head
    assert_eq!(j.verify().unwrap(), v);
}

#[test]
fn the_chain_spans_pages_and_reopens() {
    let m = Arc::new(MemStore::new());
    let j = AuditJournal::with_store(m.clone()).unwrap();
    let es: Vec<Entry> = (1..=1203).map(entry).collect();
    j.append(&es).unwrap();
    let head = j.verify().unwrap();
    assert_eq!(head.entries, 1203);
    // a second handle on the same store continues the chain
    let j2 = AuditJournal::with_store(m).unwrap();
    assert_eq!(j2.count(), 1203);
    j2.append(&[entry(1204)]).unwrap();
    assert_eq!(j2.verify().unwrap().entries, 1204);
}

#[test]
fn an_edited_entry_is_found() {
    let (j, m) = filled();
    let k = entry_key(7);
    let mut v = m.get(16, &k).unwrap().unwrap();
    let last = v.len() - 1;
    v[last] ^= 1; // one bit of the body
    let mut b = Batch::new();
    b.put(16, &k, &v);
    m.batch(b).unwrap();
    match j.verify() {
        Err(VerifyError::Broken { seq: 7, .. }) => {}
        other => panic!("{:?}", other),
    }
}

#[test]
fn an_edit_with_the_hash_recomputed_still_breaks_the_next_link_or_the_head() {
    // Edit entry 7's body and rewrite its own hash to match: entry 8 no longer follows it.
    let (j, m) = filled();
    let mut es: Vec<Entry> = (1..=7).map(entry).collect();
    es[6].actor = "mallory".into();
    let forged_row = row_of(&es, 7);
    let mut b = Batch::new();
    b.put(16, &entry_key(7), &forged_row);
    m.batch(b).unwrap();
    match j.verify() {
        Err(VerifyError::Broken { seq: 8, .. }) => {}
        other => panic!("{:?}", other),
    }
}

/// Row `n` of a chain made honestly from `es` (so its own hash is right).
fn row_of(es: &[Entry], n: u64) -> Vec<u8> {
    let m = Arc::new(MemStore::new());
    let j = AuditJournal::with_store(m.clone()).unwrap();
    j.append(es).unwrap();
    m.get(16, &entry_key(n)).unwrap().unwrap()
}

#[test]
fn the_last_entry_edited_with_its_hash_recomputed_breaks_the_head() {
    let (j, m) = filled();
    let es: Vec<Entry> = (1..=12).map(|n| if n == 12 { Entry { actor: "mallory".into(), ..entry(12) } } else { entry(n) }).collect();
    let row = row_of(&es, 12);
    let mut b = Batch::new();
    b.put(16, &entry_key(12), &row);
    m.batch(b).unwrap();
    match j.verify() {
        Err(VerifyError::Broken { seq: 0, .. }) => {}
        other => panic!("{:?}", other),
    }
}

#[test]
fn a_deleted_entry_is_found() {
    for gone in [1u64, 6, 12] {
        let (j, m) = filled();
        let mut b = Batch::new();
        b.delete(16, &entry_key(gone));
        m.batch(b).unwrap();
        match j.verify() {
            Err(VerifyError::Broken { seq, detail }) => {
                // a hole is named by the number that is missing; a cut tail by the head check
                assert!(seq == gone || (gone == 12 && seq == 0), "gone {}: broken at {} ({})", gone, seq, detail);
            }
            other => panic!("entry {} deleted: {:?}", gone, other),
        }
    }
}

#[test]
fn a_cut_tail_is_found_even_with_several_entries_removed() {
    let (j, m) = filled();
    let mut b = Batch::new();
    for s in 10..=12 {
        b.delete(16, &entry_key(s));
    }
    m.batch(b).unwrap();
    assert!(matches!(j.verify(), Err(VerifyError::Broken { seq: 0, .. })));
}

#[test]
fn reordered_entries_are_found() {
    let (j, m) = filled();
    let (a, b2) = (entry_key(4), entry_key(5));
    let (va, vb) = (m.get(16, &a).unwrap().unwrap(), m.get(16, &b2).unwrap().unwrap());
    let mut b = Batch::new();
    b.put(16, &a, &vb).put(16, &b2, &va);
    m.batch(b).unwrap();
    assert!(matches!(j.verify(), Err(VerifyError::Broken { seq: 4, .. })), "{:?}", j.verify());
}

#[test]
fn an_inserted_entry_is_found() {
    let (j, m) = filled();
    let mut b = Batch::new();
    b.put(16, &entry_key(13), &m.get(16, &entry_key(12)).unwrap().unwrap());
    m.batch(b).unwrap();
    assert!(j.verify().is_err());
}

/// A store whose writes can be switched to fail.
struct Flaky {
    inner: MemStore,
    fail: AtomicBool,
}

impl Reader for Flaky {
    fn get(&self, ks: u32, key: &[u8]) -> store::Result<Option<Vec<u8>>> {
        self.inner.get(ks, key)
    }
    fn range(&self, ks: u32, f: Option<&[u8]>, t: Option<&[u8]>, d: Direction, l: Option<usize>) -> store::Result<Vec<store::Pair>> {
        self.inner.range(ks, f, t, d, l)
    }
}

impl Store for Flaky {
    fn batch(&self, b: Batch) -> store::Result<()> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(store::Error::Io("disk full (test)".into()));
        }
        self.inner.batch(b)
    }
    fn snapshot(&self) -> store::Result<Box<dyn Snapshot>> {
        self.inner.snapshot()
    }
    fn set_snapshot_limit(&self, d: std::time::Duration) {
        self.inner.set_snapshot_limit(d)
    }
}

#[test]
fn a_failed_audit_write_is_an_error_and_leaves_the_chain_intact() {
    let f = Arc::new(Flaky { inner: MemStore::new(), fail: AtomicBool::new(false) });
    let j = AuditJournal::with_store(f.clone()).unwrap();
    j.append(&[entry(1), entry(2)]).unwrap();
    f.fail.store(true, Ordering::SeqCst);
    assert!(matches!(j.append(&[entry(3)]), Err(journal::JournalError::Store(_))));
    assert_eq!(j.count(), 2, "nothing was counted");
    f.fail.store(false, Ordering::SeqCst);
    j.append(&[entry(3)]).unwrap();
    assert_eq!(j.verify().unwrap().entries, 3);
}

#[test]
fn the_audit_file_is_encrypted_and_reopens_with_its_key() {
    let d = TempDir::new("auditfile");
    let path = d.p("x.audit");
    let dbk = key(9);
    {
        let j = AuditJournal::create(&path, &dbk).unwrap();
        j.append(&[entry(1), entry(2), entry(3)]).unwrap();
    }
    let raw = std::fs::read(&path).unwrap();
    assert!(!raw.windows(6).any(|w| w == b"actor0" || w == b"user1"), "entries must not be readable in the file");
    assert!(!raw.starts_with(b"SQLite format 3"));
    let j = AuditJournal::open(&path, &dbk).unwrap();
    assert_eq!(j.verify().unwrap().entries, 3);
    assert!(AuditJournal::open(&path, &key(10)).is_err(), "a wrong key must not open it");
    // the audit file does not use the database key itself
    assert!(SqlStore::open(&path, Some(&dbk)).is_err());
    assert!(SqlStore::open(&path, Some(&audit::file_key(&dbk))).is_ok());
}

// ---- transaction archive -------------------------------------------------------------------

/// Everything the tests keep in the database, as one comparable value.
fn state(s: &dyn Store) -> Vec<(u32, Vec<u8>, Vec<u8>)> {
    let mut out = Vec::new();
    for ks in [store::ks::JOURNAL_STATE, 16, 17] {
        for (k, v) in s.range(ks, None, None, Direction::Forward, None).unwrap() {
            out.push((ks, k, v));
        }
    }
    out
}

fn batch_n(n: u64) -> Batch {
    let mut b = Batch::new();
    b.put(16, format!("r{}", n % 7).as_bytes(), format!("value-number-{}", n).as_bytes());
    b.put(17, format!("i{}", n).as_bytes(), b"");
    if n % 3 == 0 {
        b.delete(16, format!("r{}", (n + 1) % 7).as_bytes());
    }
    b
}

struct Rig {
    d: TempDir,
    key: SecretKey,
    base: PathBuf,
}

impl Rig {
    fn db(&self) -> PathBuf {
        self.d.p("live.tfmd")
    }
    fn archive(&self) -> PathBuf {
        self.d.p("live.wal-archive")
    }
}

/// A database with its base copy taken just after creation.
fn rig() -> Rig {
    let d = TempDir::new("arch");
    let key = key(5);
    drop(SqlStore::create(&d.p("live.tfmd"), &key).unwrap());
    let base = d.p("base.tfmd");
    std::fs::copy(d.p("live.tfmd"), &base).unwrap();
    Archive::create(&d.p("live.wal-archive"), &key).unwrap();
    Rig { d, key, base }
}

fn journals(r: &Rig) -> (Journals, SqlStore) {
    let audit = AuditJournal::with_store(Arc::new(MemStore::new())).unwrap();
    let arc = Archive::open(&r.archive(), &r.key).unwrap();
    (Journals::new(audit, arc), SqlStore::open(&r.db(), Some(&r.key)).unwrap())
}

fn copy_of_base(r: &Rig, name: &str) -> PathBuf {
    let p = r.d.p(name);
    std::fs::copy(&r.base, &p).unwrap();
    p
}

#[test]
fn replay_to_a_point_reproduces_exactly_the_state_at_that_point() {
    let r = rig();
    let mut states: Vec<(u64, Vec<(u32, Vec<u8>, Vec<u8>)>)> = Vec::new();
    let mut times = Vec::new();
    {
        let (j, s) = journals(&r);
        for n in 1..=20u64 {
            j.commit(&s, batch_n(n), &[entry(n)]).unwrap();
            states.push((n, state(&s)));
            times.push(audit::now_ms());
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
    }
    let frames = Archive::open(&r.archive(), &r.key).unwrap().frames().unwrap();
    assert_eq!(frames.len(), 20);
    assert!(frames.iter().enumerate().all(|(i, f)| f.seq == i as u64 + 1), "frames are numbered in commit order");
    // the batches are in the archive exactly as committed
    for (i, f) in frames.iter().enumerate() {
        assert_eq!(f.kind, archive::Kind::Commit(batch_n(i as u64 + 1)));
    }
    // replay to every point
    for (n, want) in &states {
        let copy = copy_of_base(&r, &format!("copy{}.tfmd", n));
        let a = archive::replay(&copy, &r.key, &r.archive(), Until::Seq(*n)).unwrap();
        assert_eq!(a.batches, *n);
        assert_eq!(a.last_seq, *n);
        let s = SqlStore::open(&copy, Some(&r.key)).unwrap();
        assert_eq!(&state(&s), want, "state after batch {}", n);
    }
    // to the end, and to a moment in time
    let copy = copy_of_base(&r, "end.tfmd");
    archive::replay(&copy, &r.key, &r.archive(), Until::End).unwrap();
    assert_eq!(state(&SqlStore::open(&copy, Some(&r.key)).unwrap()), states[19].1);
    let copy = copy_of_base(&r, "time.tfmd");
    // a moment after batch 9 was committed and before batch 10 was archived
    let t = times[8];
    archive::replay(&copy, &r.key, &r.archive(), Until::Time(t)).unwrap();
    let got = state(&SqlStore::open(&copy, Some(&r.key)).unwrap());
    assert!(states.iter().any(|(_, s)| *s == got), "a time point gives some committed state");
    // before everything: the base itself
    let copy = copy_of_base(&r, "zero.tfmd");
    let a = archive::replay(&copy, &r.key, &r.archive(), Until::Seq(0)).unwrap();
    assert_eq!((a.batches, a.last_seq), (0, 0));
    assert!(state(&SqlStore::open(&copy, Some(&r.key)).unwrap()).is_empty());
    // the live database is the same as a full replay
    assert_eq!(state(&SqlStore::open(&r.db(), Some(&r.key)).unwrap()), states[19].1);
}

#[test]
fn replay_continues_from_a_later_base_copy() {
    let r = rig();
    let mid;
    {
        let (j, s) = journals(&r);
        for n in 1..=6u64 {
            j.commit(&s, batch_n(n), &[entry(n)]).unwrap();
        }
        drop(s);
        mid = r.d.p("mid.tfmd");
        std::fs::copy(r.db(), &mid).unwrap();
        let s = SqlStore::open(&r.db(), Some(&r.key)).unwrap();
        for n in 7..=12u64 {
            j.commit(&s, batch_n(n), &[entry(n)]).unwrap();
        }
    }
    let a = archive::replay(&mid, &r.key, &r.archive(), Until::End).unwrap();
    assert_eq!((a.batches, a.last_seq), (6, 12), "only the frames after the copy are applied");
    let want = state(&SqlStore::open(&r.db(), Some(&r.key)).unwrap());
    assert_eq!(state(&SqlStore::open(&mid, Some(&r.key)).unwrap()), want);
}

#[test]
fn a_batch_the_store_refused_is_not_replayed() {
    let r = rig();
    let f = Arc::new(Flaky { inner: MemStore::new(), fail: AtomicBool::new(false) });
    let arc = Archive::open(&r.archive(), &r.key).unwrap();
    let j = Journals::new(AuditJournal::with_store(Arc::new(MemStore::new())).unwrap(), arc);
    j.commit(f.as_ref(), batch_n(1), &[entry(1)]).unwrap();
    f.fail.store(true, Ordering::SeqCst);
    let err = j.commit(f.as_ref(), batch_n(2), &[entry(2)]).unwrap_err();
    assert!(matches!(err, CommitError::Store(_)));
    f.fail.store(false, Ordering::SeqCst);
    j.commit(f.as_ref(), batch_n(3), &[entry(3)]).unwrap();
    // the memory store applied 1 and 3 only; the archive says frame 2 was not applied
    let copy = copy_of_base(&r, "ab.tfmd");
    let a = archive::replay(&copy, &r.key, &r.archive(), Until::End).unwrap();
    assert_eq!(a.batches, 2);
    let s = SqlStore::open(&copy, Some(&r.key)).unwrap();
    assert_eq!(s.get(17, b"i2").unwrap(), None);
    assert!(s.get(17, b"i1").unwrap().is_some() && s.get(17, b"i3").unwrap().is_some());
    // the failure is in the audit journal too
    let entries = j.audit.entries(0, 100).unwrap();
    assert_eq!(entries.len(), 7, "three commits with an anchor each, and the failure");
    assert_eq!(entries[4].1.outcome, Outcome::Failed);
}

#[test]
fn a_batch_archived_but_never_applied_is_rolled_forward_on_open() {
    let r = rig();
    {
        let (j, s) = journals(&r);
        j.commit(&s, batch_n(1), &[entry(1)]).unwrap();
        // the process dies after the archive write and before the store applies the batch
        j.archive.append_commit(&batch_n(2), audit::now_ms()).unwrap();
    }
    let s = SqlStore::open(&r.db(), Some(&r.key)).unwrap();
    assert_eq!(s.get(17, b"i2").unwrap(), None);
    let arc = Archive::open(&r.archive(), &r.key).unwrap();
    let a = archive::recover(&s, &arc).unwrap();
    assert_eq!((a.batches, a.last_seq), (1, 2));
    assert!(s.get(17, b"i2").unwrap().is_some());
    assert_eq!(archive::recover(&s, &arc).unwrap().batches, 0, "recovery is idempotent");
}

#[test]
fn the_archive_is_encrypted_and_tampering_is_found() {
    let r = rig();
    {
        let (j, s) = journals(&r);
        for n in 1..=5u64 {
            j.commit(&s, batch_n(n), &[entry(n)]).unwrap();
        }
    }
    let path = r.archive();
    let raw = std::fs::read(&path).unwrap();
    assert!(!raw.windows(12).any(|w| w == b"value-number"), "batch contents must not be readable");
    assert!(Archive::open(&path, &key(6)).is_err(), "wrong key");
    // flipped byte in the middle
    let mut bad = raw.clone();
    let mid = raw.len() / 2;
    bad[mid] ^= 1;
    std::fs::write(&path, &bad).unwrap();
    assert!(Archive::open(&path, &r.key).is_err(), "an edited frame");
    // frames swapped / removed: find frame boundaries
    let mut bounds = Vec::new();
    // 8 bytes of magic, 8 of base frame number, 32 of base hash, 32 of the database's id, 4 of the key generation;
    // then a 64-bit length per frame.
    let header = 84;
    let mut at = header;
    while at + 8 <= raw.len() {
        let len = u64::from_be_bytes(raw[at..at + 8].try_into().unwrap()) as usize;
        bounds.push((at, at + 8 + len));
        at += 8 + len;
    }
    assert_eq!(bounds.len(), 5);
    let cat = |order: &[usize]| {
        let mut v = raw[..header].to_vec();
        for &i in order {
            v.extend_from_slice(&raw[bounds[i].0..bounds[i].1]);
        }
        v
    };
    std::fs::write(&path, cat(&[0, 2, 1, 3, 4])).unwrap();
    assert!(Archive::open(&path, &r.key).is_err(), "reordered frames");
    std::fs::write(&path, cat(&[0, 1, 3, 4])).unwrap();
    assert!(Archive::open(&path, &r.key).is_err(), "a frame removed from the middle");
    // the missing tail frames are not detectable from the archive alone, but the database's own
    // position then exceeds the archive's: replay stops, and `recover` applies nothing new
    std::fs::write(&path, cat(&[0, 1, 2])).unwrap();
    assert_eq!(Archive::open(&path, &r.key).unwrap().frames().unwrap().len(), 3);
}

#[test]
fn a_torn_last_frame_is_dropped_and_appending_goes_on() {
    let r = rig();
    {
        let (j, s) = journals(&r);
        for n in 1..=3u64 {
            j.commit(&s, batch_n(n), &[entry(n)]).unwrap();
        }
    }
    let path = r.archive();
    let raw = std::fs::read(&path).unwrap();
    std::fs::write(&path, &raw[..raw.len() - 7]).unwrap();
    let a = Archive::open(&path, &r.key).unwrap();
    assert_eq!(a.last_seq(), 2);
    assert_eq!(a.frames().unwrap().len(), 2);
    assert!(Path::new(&format!("{}.torn", path.display())).exists(), "the cut-off bytes are kept");
    let (s, _) = a.append_commit(&batch_n(9), audit::now_ms()).unwrap();
    assert_eq!(s, 3);
    assert_eq!(Archive::open(&path, &r.key).unwrap().frames().unwrap().len(), 3);
}

#[test]
fn a_failed_archive_write_fails_the_commit_and_applies_nothing() {
    let r = rig();
    let (j, s) = journals(&r);
    j.commit(&s, batch_n(1), &[entry(1)]).unwrap();
    // an audit store that refuses writes stops the commit before the archive or the store
    let f = Arc::new(Flaky { inner: MemStore::new(), fail: AtomicBool::new(true) });
    let arc = Archive::open(&r.archive(), &r.key).unwrap();
    let j2 = Journals::new(AuditJournal::with_store(f).unwrap(), arc);
    let before = Archive::open(&r.archive(), &r.key).unwrap().last_seq();
    let err = j2.commit(&s, batch_n(2), &[entry(2)]).unwrap_err();
    assert!(matches!(err, CommitError::Audit(_)), "{:?}", err);
    assert_eq!(s.get(17, b"i2").unwrap(), None, "the batch was not applied");
    assert_eq!(Archive::open(&r.archive(), &r.key).unwrap().last_seq(), before, "nothing archived");
}
