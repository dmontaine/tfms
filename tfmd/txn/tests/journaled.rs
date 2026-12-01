// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Test group 7, the hook: every commit writes its audit entries and its archive frame, in
//! order, before the store applies the batch; a journal failure fails the commit (fail closed).

use journal::archive::{self, Archive, Kind};
use journal::audit::{Action, AuditJournal, Outcome};
use journal::Journals;
use locks::LockManager;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;
use store::{Batch, Direction, MemStore, Reader, Snapshot, Store};
use txn::{Database, TxnError};

const DATA: u32 = store::ks::FIRST_USER;

static N: AtomicU32 = AtomicU32::new(0);

fn archive_path() -> PathBuf {
    std::env::temp_dir().join(format!("tfmd-jt-{}-{}.wal-archive", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))
}

/// The audit entries of record changes (the archive anchors left out), in order.
fn changes(j: &Journals) -> Vec<journal::audit::Entry> {
    j.audit.entries(0, 1000).unwrap().into_iter().map(|(_, e)| e).filter(|e| e.action != Action::Anchor).collect()
}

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
    fn set_snapshot_limit(&self, d: Duration) {
        self.inner.set_snapshot_limit(d)
    }
}

struct Rig {
    db: Arc<Database>,
    journals: Arc<Journals>,
    audit_store: Arc<Flaky>,
    data: Arc<MemStore>,
    path: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn rig() -> Rig {
    let key = crypto::SecretKey::from_bytes(&[4; 32]);
    let path = archive_path();
    let audit_store = Arc::new(Flaky { inner: MemStore::new(), fail: AtomicBool::new(false) });
    let journals = Arc::new(Journals::new(
        AuditJournal::with_store(audit_store.clone()).unwrap(),
        Archive::create(&path, &key).unwrap(),
    ));
    let data = Arc::new(MemStore::new());
    let db = Database::with_journals(data.clone(), Arc::new(LockManager::new()), journals.clone(), "testdb");
    Rig { db, journals, audit_store, data, path }
}

#[test]
fn a_commit_writes_audit_entries_and_one_archive_frame_in_order() {
    let r = rig();
    let mut s = r.db.session();
    s.set_identity("ann", "10.1.2.3");
    s.begin();
    s.write(DATA, b"a", b"one\x1dtwo").unwrap();
    s.write(DATA, b"b", b"x").unwrap();
    s.delete(DATA, b"a").unwrap();
    s.write(DATA, b"c", b"z").unwrap();
    s.commit().unwrap();
    // the audit entries: one per change, in the order the changes were made
    let es: Vec<_> = changes(&r.journals);
    let ids: Vec<&[u8]> = es.iter().map(|e| e.record_id.as_slice()).collect();
    assert_eq!(ids, vec![b"a".as_slice(), b"b", b"a", b"c"]);
    assert_eq!(es[0].action, Action::Write);
    assert_eq!(es[0].before, None);
    assert_eq!(es[0].after.as_deref(), Some(b"one\x1dtwo".as_slice()));
    assert_eq!(es[0].fields, vec![1, 2]);
    assert_eq!(es[2].action, Action::Delete);
    assert_eq!(es[2].before.as_deref(), Some(b"one\x1dtwo".as_slice()));
    assert_eq!(es[2].after, None);
    for e in &es {
        assert_eq!((e.actor.as_str(), e.client.as_str(), e.database.as_str()), ("ann", "10.1.2.3", "testdb"));
        assert_eq!((e.file, e.outcome, e.session), (DATA, Outcome::Success, s.id()));
    }
    // the archive: one frame for the whole transaction
    let frames = r.journals.archive.frames().unwrap();
    assert_eq!(frames.len(), 1);
    let Kind::Commit(b) = &frames[0].kind else { panic!("not a commit") };
    assert_eq!(b.ops.len(), 3, "the final state of three records");
    // and the store has it, with its position
    assert_eq!(r.data.get(DATA, b"c").unwrap(), Some(b"z".to_vec()));
    assert_eq!(r.data.get(DATA, b"a").unwrap(), None);
    assert_eq!(r.data.get(store::ks::JOURNAL_STATE, archive::SEQ_KEY).unwrap(), Some(1u64.to_be_bytes().to_vec()));
    assert!(r.journals.audit.verify().is_ok());
    // and the commit's last audit entry anchors that frame: its number and its hash
    let all = r.journals.audit.entries(0, 100).unwrap();
    let anchor = &all.last().unwrap().1;
    assert_eq!(anchor.action, Action::Anchor);
    let after = anchor.after.as_ref().unwrap();
    assert_eq!(after[..8], 1u64.to_be_bytes());
    assert_eq!(Some(after[8..].try_into().unwrap()), r.journals.archive.hash_of(1).unwrap());
    assert_eq!(r.journals.audit.last_anchor().unwrap(), Some((1, frames[0].hash)));
}

#[test]
fn commits_are_journaled_in_commit_order() {
    let r = rig();
    let mut a = r.db.session();
    let mut b = r.db.session();
    a.write(DATA, b"1", b"a1").unwrap();
    b.write(DATA, b"2", b"b1").unwrap();
    a.write(DATA, b"3", b"a2").unwrap();
    let ids: Vec<Vec<u8>> = changes(&r.journals).into_iter().map(|e| e.record_id).collect();
    assert_eq!(ids, vec![b"1".to_vec(), b"2".to_vec(), b"3".to_vec()]);
    let frames = r.journals.archive.frames().unwrap();
    assert_eq!(frames.iter().map(|f| f.seq).collect::<Vec<_>>(), vec![1, 2, 3]);
}

#[test]
fn trigger_writes_are_journaled_too() {
    let r = rig();
    r.db.register_trigger(
        DATA,
        Arc::new(|s, c| {
            if c.id == b"main" {
                s.write(DATA + 1, b"log", b"saw main")?;
            }
            Ok(())
        }),
    );
    let mut s = r.db.session();
    s.write(DATA, b"main", b"x").unwrap();
    let es: Vec<_> = changes(&r.journals);
    assert_eq!(es.len(), 2);
    assert_eq!((es[0].file, es[0].record_id.as_slice()), (DATA, b"main".as_slice()));
    assert_eq!((es[1].file, es[1].record_id.as_slice()), (DATA + 1, b"log".as_slice()));
}

#[test]
fn a_rolled_back_transaction_leaves_no_journal_trace() {
    let r = rig();
    let mut s = r.db.session();
    s.begin();
    s.write(DATA, b"a", b"1").unwrap();
    s.begin();
    s.write(DATA, b"b", b"2").unwrap();
    s.rollback(); // the savepoint
    s.commit().unwrap();
    s.begin();
    s.write(DATA, b"z", b"9").unwrap();
    s.rollback();
    let ids: Vec<Vec<u8>> = changes(&r.journals).into_iter().map(|e| e.record_id).collect();
    assert_eq!(ids, vec![b"a".to_vec()], "only what was committed is journaled");
    assert_eq!(r.journals.archive.frames().unwrap().len(), 1);
}

#[test]
fn a_failed_audit_write_fails_the_commit() {
    let r = rig();
    let mut s = r.db.session();
    s.write(DATA, b"ok", b"1").unwrap();
    r.audit_store.fail.store(true, Ordering::SeqCst);
    let e = s.write(DATA, b"nope", b"2").unwrap_err();
    assert!(matches!(e, TxnError::Journal(_)), "{:?}", e);
    assert_eq!(r.data.get(DATA, b"nope").unwrap(), None, "the write must not have been applied");
    assert_eq!(r.journals.archive.frames().unwrap().len(), 1, "and not archived");
    // a transaction fails the same way, and the session is usable afterwards
    s.begin();
    s.write(DATA, b"nope2", b"3").unwrap();
    assert!(matches!(s.commit().unwrap_err(), TxnError::Journal(_)));
    assert!(!s.in_transaction());
    r.audit_store.fail.store(false, Ordering::SeqCst);
    s.write(DATA, b"later", b"4").unwrap();
    assert_eq!(r.data.get(DATA, b"later").unwrap(), Some(b"4".to_vec()));
    assert_eq!(r.journals.audit.verify().unwrap().entries, 4, "two commits: an entry and an anchor each");
}

#[test]
fn a_store_failure_after_the_journals_is_recorded_as_failed() {
    let key = crypto::SecretKey::from_bytes(&[4; 32]);
    let path = archive_path();
    let data = Arc::new(Flaky { inner: MemStore::new(), fail: AtomicBool::new(false) });
    let journals = Arc::new(Journals::new(
        AuditJournal::with_store(Arc::new(MemStore::new())).unwrap(),
        Archive::create(&path, &key).unwrap(),
    ));
    let db = Database::with_journals(data.clone(), Arc::new(LockManager::new()), journals.clone(), "d");
    let mut s = db.session();
    s.write(DATA, b"a", b"1").unwrap();
    data.fail.store(true, Ordering::SeqCst);
    assert!(matches!(s.write(DATA, b"b", b"2").unwrap_err(), TxnError::Store(_)));
    let es = journals.audit.entries(0, 10).unwrap();
    assert_eq!(es.len(), 5, "entry and anchor, entry and anchor, then the failure");
    assert_eq!(es[4].1.outcome, Outcome::Failed);
    let frames = journals.archive.frames().unwrap();
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[2].kind, Kind::Abort(2));
    let _ = std::fs::remove_file(path);
}
