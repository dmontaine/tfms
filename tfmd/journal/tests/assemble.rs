// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Backups stage 3, the journal's part: an archive assembled from pieces of other archives (the segments of several
//! backups and the live archive) chains or is refused, and journals retired by a swap commit nothing more.

use crypto::SecretKey;
use journal::archive::{self, Archive, Part, Until};
use journal::audit::{Action, AuditJournal, Entry, Outcome};
use journal::{CommitError, Journals};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use store::{Batch, MemStore, Reader, SqlStore};

static N: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        let p = std::env::temp_dir().join(format!("tfmd-asm-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
    fn p(&self, n: &str) -> PathBuf {
        self.0.join(n)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const ID: &str = "0123456789abcdef0123456789abcdef";

fn key() -> SecretKey {
    SecretKey::from_bytes(&[5; 32])
}

fn commit(a: &Archive, n: u8) {
    let mut b = Batch::new();
    b.put(40, &[n], &[n, n]);
    a.append_commit(&b, 1000 + n as u64).unwrap();
}

#[test]
fn an_archive_assembled_from_segments_chains_replays_and_refuses_a_piece_that_does_not_follow() {
    let d = TempDir::new();
    let full = Archive::create_for(&d.p("full"), &key(), ID, 1).unwrap();
    for n in 1..=9 {
        commit(&full, n);
    }
    // the segments two backups would hold: frames 1-4 and 5-7, and the live archive's frames after 7
    full.copy_segment(0, 4, &d.p("s1")).unwrap();
    let seg2 = full.copy_segment(4, 7, &d.p("s2")).unwrap();
    let s1 = Archive::open_read_only(&d.p("s1"), &key()).unwrap();
    let s2 = Archive::open_read_only(&d.p("s2"), &key()).unwrap();
    assert_eq!((s1.last_seq(), s2.base_seq(), s2.last_seq()), (4, 4, 7));
    // from the base backup at 2: frames 3-4 from the first segment, 5-7 from the second, 8-9 from the live archive
    let hash2 = full.hash_of(2).unwrap().unwrap();
    let seg = archive::assemble(
        &d.p("out"),
        ID,
        1,
        2,
        hash2,
        &[Part { archive: &s1, from: 2, to: 4 }, Part { archive: &s2, from: 4, to: 7 }, Part { archive: &full, from: 7, to: 9 }],
    )
    .unwrap();
    assert_eq!((seg.base_seq, seg.last_seq, seg.frames), (2, 9, 7));
    assert_eq!(seg2.last_hash, full.hash_of(7).unwrap().unwrap());
    let out = Archive::open_read_only(&d.p("out"), &key()).unwrap();
    assert_eq!((out.base_seq(), out.last_seq()), (2, 9));
    assert_eq!(out.hash_of(9).unwrap(), full.hash_of(9).unwrap());
    assert_eq!(out.position().hash, full.position().hash);
    // replayed onto a copy of the state at frame 2, it reaches the state at frame 9
    let base = SqlStore::create(&d.p("data"), &key()).unwrap();
    archive::apply_archive(&base, &Archive::open_read_only(&d.p("full"), &key()).unwrap(), Until::Seq(2)).unwrap();
    let applied = archive::apply_archive(&base, &out, Until::End).unwrap();
    assert_eq!((applied.batches, applied.last_seq), (7, 9));
    assert_eq!(base.get(40, &[9]).unwrap(), Some(vec![9, 9]));
    // a piece that does not start where the one before ended is refused, and nothing is left
    let e = archive::assemble(&d.p("bad1"), ID, 1, 2, hash2, &[Part { archive: &s1, from: 2, to: 4 }, Part { archive: &full, from: 5, to: 9 }]);
    assert!(e.unwrap_err().to_string().contains("do not meet"));
    assert!(!d.p("bad1").exists());
    // a piece whose first frame does not follow the hash reached is refused: another archive of the same database
    let other = Archive::create_for(&d.p("other"), &key(), ID, 1).unwrap();
    for n in 21..=29 {
        commit(&other, n);
    }
    let e = archive::assemble(&d.p("bad2"), ID, 1, 2, hash2, &[Part { archive: &s1, from: 2, to: 4 }, Part { archive: &other, from: 4, to: 8 }]);
    assert!(e.unwrap_err().to_string().contains("chain is broken"));
    assert!(!d.p("bad2").exists());
    // the chain hash at a frame is None outside the archive
    assert_eq!(s2.chain_hash_at(3).unwrap(), None);
    assert_eq!(s2.chain_hash_at(4).unwrap(), full.hash_of(4).unwrap());
    assert_eq!(s2.chain_hash_at(8).unwrap(), None);
}

fn entry() -> Entry {
    Entry { time_ms: 1, session: 0, actor: "t".into(), client: "t".into(), database: "d".into(), file: 0, record_id: vec![], fields: vec![], action: Action::KeyEvent, outcome: Outcome::Success, before: None, after: None }
}

#[test]
fn journals_retired_by_a_swap_commit_nothing_more() {
    let d = TempDir::new();
    let store = MemStore::new();
    let j = Journals::new(AuditJournal::with_store(std::sync::Arc::new(MemStore::new())).unwrap(), Archive::create_for(&d.p("a"), &key(), ID, 1).unwrap());
    let mut b = Batch::new();
    b.put(40, b"x", b"1");
    j.commit(&store, b.clone(), &[entry()]).unwrap();
    // a swap that does not go ahead retires nothing
    let r: Result<(), &str> = j.retire_on_ok(|| Err("not this time"));
    assert!(r.is_err() && !j.is_retired());
    j.commit(&store, b.clone(), &[]).unwrap();
    // one that does: the pause ends with the journals retired
    let r: Result<u8, &str> = j.retire_on_ok(|| Ok(7));
    assert_eq!(r, Ok(7));
    assert!(j.is_retired());
    assert!(matches!(j.commit(&store, b, &[entry()]), Err(CommitError::Archive(_))));
    assert!(j.record(entry()).unwrap_err().to_string().contains("replaced by a restore"));
    assert_eq!(j.archive.last_seq(), 2, "no frame was written after the retirement");
    assert_eq!(j.audit.count(), 2, "the one commit's entry and its anchor, and none after");
}
