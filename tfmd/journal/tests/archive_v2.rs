// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The transaction archive in storage format 2 (`TFMDWAL2`): a base header, 64-bit frame lengths,
//! an index instead of the whole archive in memory, a continuation of another archive's frame
//! numbers and hash chain, and the refusal of a format-1 archive; plus the reader of a format-1
//! archive's head that the move uses.

use crypto::SecretKey;
use journal::archive::{self, Archive, Until};
use journal::audit;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use store::{ks, Batch, MemStore, Reader, Store};

static N: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        let p = std::env::temp_dir().join(format!("tfmd-av2-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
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

fn key() -> SecretKey {
    SecretKey::from_bytes(&[9; 32])
}

fn batch_n(n: u64) -> Batch {
    let mut b = Batch::new();
    b.put(17, format!("k{}", n).as_bytes(), format!("v{}", n).as_bytes());
    b
}

#[test]
fn a_new_archive_has_the_format_3_magic_a_base_the_database_id_and_64_bit_lengths() {
    let d = TempDir::new();
    let a = Archive::create_for(&d.p("a"), &key(), "0123456789abcdef0123456789abcdef", 1).unwrap();
    let (seq, _) = a.append_commit(&batch_n(1), audit::now_ms()).unwrap();
    assert_eq!(seq, 1);
    let raw = std::fs::read(d.p("a")).unwrap();
    assert_eq!(&raw[..8], b"TFMDWAL3");
    assert_eq!(u64::from_be_bytes(raw[8..16].try_into().unwrap()), 0, "an archive made with its database has base 0");
    assert_eq!(&raw[48..80], b"0123456789abcdef0123456789abcdef", "the header names the database's id");
    assert_eq!(u32::from_be_bytes(raw[80..84].try_into().unwrap()), 1, "and the generation of the database key");
    let len = u64::from_be_bytes(raw[84..92].try_into().unwrap()) as usize;
    assert_eq!(raw.len(), 84 + 8 + len, "one frame: an 8-byte length and that many bytes");
    assert_eq!((a.base_seq(), a.last_seq()), (0, 1));
    assert_eq!((a.db_id(), a.key_gen()), ("0123456789abcdef0123456789abcdef", 1));
    let h = archive::read_header(&d.p("a")).unwrap();
    assert_eq!((h.base_seq, h.db_id.as_str(), h.key_gen), (0, "0123456789abcdef0123456789abcdef", 1));
    drop(a);
    // the id and the generation are bound into every frame: a header changed afterwards fails the next open
    let mut other_id = raw.clone();
    other_id[48] = b'f';
    std::fs::write(d.p("b"), &other_id).unwrap();
    assert!(Archive::open(&d.p("b"), &key()).is_err(), "another database's id in the header");
    let mut other_gen = raw.clone();
    other_gen[83] = 2;
    std::fs::write(d.p("c"), &other_gen).unwrap();
    assert!(Archive::open(&d.p("c"), &key()).is_err(), "another key generation in the header");
    // a header that is not an id is refused
    let mut bad = raw.clone();
    bad[48] = b'Z';
    std::fs::write(d.p("d"), &bad).unwrap();
    assert!(Archive::open(&d.p("d"), &key()).err().expect("refused").to_string().contains("id"));
    assert!(Archive::create_for(&d.p("e"), &key(), "not an id", 1).is_err());
}

#[test]
fn a_length_that_runs_past_the_file_is_a_torn_tail_and_is_never_allocated() {
    let d = TempDir::new();
    {
        let a = Archive::create(&d.p("a"), &key()).unwrap();
        a.append_commit(&batch_n(1), 1).unwrap();
        a.append_commit(&batch_n(2), 2).unwrap();
    }
    let good = std::fs::read(d.p("a")).unwrap();
    // A frame header claiming 2^40 bytes (more than a 32-bit length can say) and 3 bytes of body.
    let mut torn = good.clone();
    torn.extend_from_slice(&(1u64 << 40).to_be_bytes());
    torn.extend_from_slice(&[1, 2, 3]);
    std::fs::write(d.p("a"), &torn).unwrap();
    let a = Archive::open(&d.p("a"), &key()).unwrap();
    assert_eq!(a.last_seq(), 2);
    assert_eq!(std::fs::read(d.p("a")).unwrap(), good, "the tail was cut off");
    assert_eq!(std::fs::read(d.p("a.torn")).unwrap().len(), 11, "and kept");
    // Read-only open changes nothing, torn tail included.
    std::fs::write(d.p("a"), &torn).unwrap();
    let ro = Archive::open_read_only(&d.p("a"), &key()).unwrap();
    assert_eq!(ro.last_seq(), 2);
    assert_eq!(std::fs::read(d.p("a")).unwrap(), torn);
    assert!(ro.append_commit(&batch_n(3), 3).is_err(), "a read-only archive does not append");
}

#[test]
fn an_archive_continues_another_and_the_numbers_and_chain_go_on() {
    let d = TempDir::new();
    let base_hash = crypto::hash(b"the head of the old archive");
    let a = Archive::create_continuing(&d.p("a"), &key(), 7, base_hash).unwrap();
    assert_eq!((a.base_seq(), a.base_hash(), a.last_seq()), (7, base_hash, 7));
    assert_eq!(a.hash_of(7).unwrap(), Some(base_hash));
    assert_eq!(a.hash_of(6).unwrap(), None);
    let (s1, h1) = a.append_commit(&batch_n(1), 1).unwrap();
    let (s2, h2) = a.append_commit(&batch_n(2), 2).unwrap();
    assert_eq!((s1, s2), (8, 9));
    drop(a);
    let a = Archive::open(&d.p("a"), &key()).unwrap();
    assert_eq!((a.base_seq(), a.base_hash(), a.last_seq()), (7, base_hash, 9));
    assert_eq!((a.hash_of(8).unwrap(), a.hash_of(9).unwrap(), a.hash_of(10).unwrap()), (Some(h1), Some(h2), None));
    let frames = a.frames().unwrap();
    assert_eq!(frames.iter().map(|f| f.seq).collect::<Vec<_>>(), vec![8, 9]);
    // The first frame follows the base hash: a different base does not authenticate.
    let raw = std::fs::read(d.p("a")).unwrap();
    let mut bad = raw.clone();
    bad[16] ^= 1;
    std::fs::write(d.p("a"), &bad).unwrap();
    assert!(Archive::open(&d.p("a"), &key()).is_err(), "the base is part of the chain");
}

#[test]
fn a_database_behind_the_archive_base_is_refused_by_replay() {
    let d = TempDir::new();
    let a = Archive::create_continuing(&d.p("a"), &key(), 7, crypto::hash(b"h")).unwrap();
    a.append_commit(&batch_n(1), 1).unwrap();
    let s = MemStore::new();
    let e = archive::recover(&s, &a).unwrap_err();
    assert!(e.to_string().contains("continues from frame 7"), "{}", e);
    // A database that stands at the base applies what follows.
    s.batch(archive::with_seq(Batch::new(), 7)).unwrap();
    let r = archive::recover(&s, &a).unwrap();
    assert_eq!((r.batches, r.last_seq), (1, 8));
}

#[test]
fn the_index_serves_hashes_and_recovery_from_the_middle_without_reading_everything_into_memory() {
    let d = TempDir::new();
    let a = Archive::create(&d.p("a"), &key()).unwrap();
    let mut hashes = Vec::new();
    for n in 1..=700u64 {
        hashes.push(a.append_commit(&batch_n(n), n).unwrap().1);
    }
    drop(a);
    let a = Archive::open(&d.p("a"), &key()).unwrap();
    assert_eq!(a.last_seq(), 700);
    for probe in [1u64, 2, 255, 256, 257, 300, 512, 513, 699, 700] {
        assert_eq!(a.hash_of(probe).unwrap(), Some(hashes[probe as usize - 1]), "frame {}", probe);
    }
    assert_eq!(a.hash_of(701).unwrap(), None);
    // Frames from the middle only.
    let mut seen = Vec::new();
    a.for_each_frame(513, &mut |f| {
        seen.push(f.seq);
        Ok(true)
    })
    .unwrap();
    assert_eq!((seen.first().copied(), seen.last().copied(), seen.len()), (Some(513), Some(700), 188));
    // A store that stands at frame 400 recovers exactly 300 batches.
    let s = MemStore::new();
    let first = archive::apply_archive(&s, &a, Until::Seq(400)).unwrap();
    assert_eq!((first.batches, first.last_seq), (400, 400));
    let rest = archive::recover(&s, &a).unwrap();
    assert_eq!((rest.batches, rest.last_seq), (300, 700));
    assert_eq!(s.get(17, b"k700").unwrap(), Some(b"v700".to_vec()));
    assert_eq!(s.get(ks::JOURNAL_STATE, archive::SEQ_KEY).unwrap(), Some(700u64.to_be_bytes().to_vec()));
}

/// A format-1 archive as the previous build wrote it: `TFMDWAL1`, then frames with a 4-byte length.
fn v1_archive(frames: u64, key: &SecretKey) -> (Vec<u8>, [u8; 32]) {
    let mut out = b"TFMDWAL1".to_vec();
    let mut prev = crypto::hash(b"tfmd archive genesis v1");
    for seq in 1..=frames {
        let mut plain = Vec::new();
        plain.extend_from_slice(&seq.to_be_bytes());
        plain.extend_from_slice(&(seq * 10).to_be_bytes());
        plain.push(1);
        plain.extend_from_slice(&prev);
        plain.extend_from_slice(&0u32.to_be_bytes());
        let mut ad = b"tfmd archive frame v1".to_vec();
        ad.extend_from_slice(&seq.to_be_bytes());
        ad.extend_from_slice(&prev);
        let sealed = crypto::seal(key, &ad, &plain);
        out.extend_from_slice(&(sealed.len() as u32).to_be_bytes());
        out.extend_from_slice(&sealed);
        prev = crypto::hash(&sealed);
    }
    (out, prev)
}

#[test]
fn a_format_1_archive_is_refused_by_open_and_its_head_is_read_for_the_move() {
    let d = TempDir::new();
    let (bytes, head) = v1_archive(3, &key());
    std::fs::write(d.p("old"), &bytes).unwrap();
    let e = Archive::open(&d.p("old"), &key()).err().expect("refused");
    assert!(e.to_string().contains("moved first"), "{}", e);
    assert!(Archive::open_read_only(&d.p("old"), &key()).is_err());
    assert_eq!(std::fs::read(d.p("old")).unwrap(), bytes, "refusing changes nothing");
    let h = archive::legacy_head(&d.p("old"), &key()).unwrap();
    assert_eq!((h.last_seq, h.head, h.bytes, h.torn_bytes), (3, head, bytes.len() as u64, 0));
    // A torn last frame is reported, not carried over.
    let mut torn = bytes.clone();
    torn.extend_from_slice(&[0, 0, 1, 0, 7, 7]);
    std::fs::write(d.p("torn"), &torn).unwrap();
    let h = archive::legacy_head(&d.p("torn"), &key()).unwrap();
    assert_eq!((h.last_seq, h.head, h.torn_bytes), (3, head, 6));
    // A wrong key and an empty archive.
    assert!(archive::legacy_head(&d.p("old"), &SecretKey::from_bytes(&[1; 32])).is_err());
    let (empty, genesis) = v1_archive(0, &key());
    std::fs::write(d.p("empty"), &empty).unwrap();
    let h = archive::legacy_head(&d.p("empty"), &key()).unwrap();
    assert_eq!((h.last_seq, h.head), (0, genesis));
    // A format-3 archive is not one the move reads, and a newer magic is named as newer.
    let v3 = Archive::create(&d.p("v3"), &key()).unwrap();
    drop(v3);
    assert!(archive::legacy_head(&d.p("v3"), &key()).is_err());
    let mut newer = std::fs::read(d.p("v3")).unwrap();
    newer[7] = b'4';
    std::fs::write(d.p("newer"), &newer).unwrap();
    let e = Archive::open(&d.p("newer"), &key()).err().expect("refused");
    assert!(e.to_string().contains("newer"), "{}", e);
    // A format-2 archive (`TFMDWAL2`: a base, no id) is refused by open, naming the move, and its head is read for the move.
    let mut v2 = b"TFMDWAL2".to_vec();
    v2.extend_from_slice(&0u64.to_be_bytes());
    v2.extend_from_slice(&crypto::hash(b"tfmd archive genesis v2"));
    std::fs::write(d.p("v2"), &v2).unwrap();
    let e = Archive::open(&d.p("v2"), &key()).err().expect("refused").to_string();
    assert!(e.contains("storage format 2") && e.contains("tfmd db migrate"), "{}", e);
    let h = archive::legacy_head(&d.p("v2"), &key()).unwrap();
    assert_eq!((h.last_seq, h.live_seq), (0, 0));
    assert_eq!(
        (archive::declared_version(&d.p("old")).unwrap(), archive::declared_version(&d.p("v2")).unwrap(), archive::declared_version(&d.p("v3")).unwrap()),
        (1, 2, 3)
    );
    assert!(archive::declared_version(&d.p("newer")).unwrap_err().to_string().contains("newer"));
    assert!(archive::declared_version(&d.p("nothing")).is_err());
}

/// A format-1 archive of frames of the given kinds (`Some(n)` is an abort of frame n, `None` a commit).
fn v1_kinds(kinds: &[Option<u64>], key: &SecretKey) -> (Vec<u8>, Vec<[u8; 32]>) {
    let mut out = b"TFMDWAL1".to_vec();
    let mut prev = crypto::hash(b"tfmd archive genesis v1");
    let mut hashes = Vec::new();
    for (i, kind) in kinds.iter().enumerate() {
        let seq = i as u64 + 1;
        let mut plain = Vec::new();
        plain.extend_from_slice(&seq.to_be_bytes());
        plain.extend_from_slice(&(seq * 10).to_be_bytes());
        match kind {
            None => {
                plain.push(1);
                plain.extend_from_slice(&prev);
                plain.extend_from_slice(&0u32.to_be_bytes());
            }
            Some(n) => {
                plain.push(2);
                plain.extend_from_slice(&prev);
                plain.extend_from_slice(&n.to_be_bytes());
            }
        }
        let mut ad = b"tfmd archive frame v1".to_vec();
        ad.extend_from_slice(&seq.to_be_bytes());
        ad.extend_from_slice(&prev);
        let sealed = crypto::seal(key, &ad, &plain);
        out.extend_from_slice(&(sealed.len() as u32).to_be_bytes());
        out.extend_from_slice(&sealed);
        prev = crypto::hash(&sealed);
        hashes.push(prev);
    }
    (out, hashes)
}

#[test]
fn the_legacy_head_names_the_last_commit_no_abort_cancels() {
    let d = TempDir::new();
    // commit 1, commit 2, commit 3, abort of 3: the database stands at commit 2.
    let (bytes, h) = v1_kinds(&[None, None, None, Some(3)], &key());
    std::fs::write(d.p("a"), &bytes).unwrap();
    let head = archive::legacy_head(&d.p("a"), &key()).unwrap();
    assert_eq!((head.last_seq, head.head), (4, h[3]));
    assert_eq!((head.live_seq, head.live_head), (2, h[1]));
    // An abort of an earlier commit, not the last one, still takes that commit out.
    let (bytes, h) = v1_kinds(&[None, None, Some(1), None], &key());
    std::fs::write(d.p("b"), &bytes).unwrap();
    let head = archive::legacy_head(&d.p("b"), &key()).unwrap();
    assert_eq!((head.last_seq, head.live_seq, head.live_head), (4, 4, h[3]));
    let (bytes, h) = v1_kinds(&[None, None, Some(2)], &key());
    std::fs::write(d.p("c"), &bytes).unwrap();
    let head = archive::legacy_head(&d.p("c"), &key()).unwrap();
    assert_eq!((head.live_seq, head.live_head), (1, h[0]));
    // Only aborted commits: it stands at the genesis.
    let (bytes, _) = v1_kinds(&[None, Some(1)], &key());
    std::fs::write(d.p("d"), &bytes).unwrap();
    let head = archive::legacy_head(&d.p("d"), &key()).unwrap();
    assert_eq!((head.live_seq, head.live_head), (0, crypto::hash(b"tfmd archive genesis v1")));
}

#[test]
fn a_last_frame_that_does_not_authenticate_and_ends_the_file_is_a_torn_tail() {
    let d = TempDir::new();
    let make = |name: &str| {
        let a = Archive::create(&d.p(name), &key()).unwrap();
        a.append_commit(&batch_n(1), 1).unwrap();
        a.append_commit(&batch_n(2), 2).unwrap();
        std::fs::read(d.p(name)).unwrap()
    };
    let good = make("g");
    // The last frame's bytes are garbage but it ends the file: a torn tail, kept.
    let mut bad = good.clone();
    let at = bad.len() - 5;
    bad[at] ^= 0xFF;
    std::fs::write(d.p("a"), &bad).unwrap();
    let a = Archive::open(&d.p("a"), &key()).unwrap();
    assert_eq!(a.last_seq(), 1);
    assert!(std::fs::read(d.p("a.torn")).unwrap().len() > 10);
    // A frame that does not authenticate in the MIDDLE of the file is corruption.
    let mut mid = good.clone();
    mid[60] ^= 0xFF;
    std::fs::write(d.p("m"), &mid).unwrap();
    assert!(Archive::open(&d.p("m"), &key()).is_err());
    // The only frame, garbage, with nothing before it to prove the key: not taken for a torn tail.
    let one = {
        let a = Archive::create(&d.p("one"), &key()).unwrap();
        a.append_commit(&batch_n(1), 1).unwrap();
        std::fs::read(d.p("one")).unwrap()
    };
    let mut bad_one = one.clone();
    let at = bad_one.len() - 5;
    bad_one[at] ^= 0xFF;
    std::fs::write(d.p("o"), &bad_one).unwrap();
    assert!(Archive::open(&d.p("o"), &key()).is_err());
    assert!(Archive::open(&d.p("one"), &SecretKey::from_bytes(&[1; 32])).is_err(), "a wrong key is not a torn tail");
}

#[test]
fn a_zero_filled_end_of_the_file_is_a_torn_tail_and_is_kept() {
    let d = TempDir::new();
    {
        let a = Archive::create(&d.p("a"), &key()).unwrap();
        a.append_commit(&batch_n(1), 1).unwrap();
        a.append_commit(&batch_n(2), 2).unwrap();
    }
    let good = std::fs::read(d.p("a")).unwrap();
    for zeros in [3usize, 8, 100, 70_000] {
        let mut ext = good.clone();
        ext.extend(std::iter::repeat(0u8).take(zeros));
        std::fs::write(d.p("a"), &ext).unwrap();
        let ro = Archive::open_read_only(&d.p("a"), &key()).unwrap();
        assert_eq!(ro.last_seq(), 2, "{} zero bytes", zeros);
        assert_eq!(std::fs::read(d.p("a")).unwrap(), ext, "a read-only open changes nothing");
        let a = Archive::open(&d.p("a"), &key()).unwrap();
        assert_eq!(a.last_seq(), 2, "{} zero bytes", zeros);
        assert_eq!(std::fs::read(d.p("a")).unwrap(), good, "the zeros were cut off");
        a.append_commit(&batch_n(3), 3).unwrap();
        std::fs::write(d.p("a"), &good).unwrap();
        // Each cut-off tail is kept in a file of its own: nothing is overwritten.
        let kept = std::fs::read_dir(&d.0).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with("a.torn")).count();
        assert!(kept >= 1);
    }
    // Zeros in front of a real frame are not a torn tail (the file goes on after them).
    let mut mid = good[..84].to_vec();
    mid.extend_from_slice(&[0u8; 32]);
    mid.extend_from_slice(&good[84..]);
    std::fs::write(d.p("m"), &mid).unwrap();
    assert!(Archive::open(&d.p("m"), &key()).is_err());
}

#[test]
fn torn_files_are_numbered_never_overwritten_private_and_not_made_through_a_link() {
    use std::os::unix::fs::PermissionsExt;
    let d = TempDir::new();
    let a = Archive::create(&d.p("a"), &key()).unwrap();
    a.append_commit(&batch_n(1), 1).unwrap();
    drop(a);
    let good = std::fs::read(d.p("a")).unwrap();
    // A link already stands where `a.torn` would be made: it is not followed.
    let victim = d.p("victim");
    std::fs::write(&victim, b"precious").unwrap();
    std::os::unix::fs::symlink(&victim, d.p("a.torn")).unwrap();
    for (i, tail) in [b"first".as_slice(), b"second tail".as_slice(), b"third".as_slice()].iter().enumerate() {
        let mut torn = good.clone();
        torn.extend_from_slice(&(1u64 << 40).to_be_bytes());
        torn.extend_from_slice(tail);
        std::fs::write(d.p("a"), &torn).unwrap();
        Archive::open(&d.p("a"), &key()).unwrap();
        let kept = d.p(&format!("a.torn.{}", i + 1));
        assert_eq!(std::fs::read(&kept).unwrap().len(), 8 + tail.len());
        assert_eq!(std::fs::metadata(&kept).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(std::fs::read(&victim).unwrap(), b"precious");
    assert_eq!(std::fs::read(d.p("a.torn.1")).unwrap().len(), 13, "the first one is still the first one's");
}

#[test]
fn an_archive_that_cannot_take_back_a_failed_write_takes_no_more_frames() {
    let d = TempDir::new();
    {
        let a = Archive::create(&d.p("a"), &key()).unwrap();
        a.append_commit(&batch_n(1), 1).unwrap();
    }
    // Opened read-only, a write fails and so does the cut-back: the archive is out of use.
    let ro = Archive::open_read_only(&d.p("a"), &key()).unwrap();
    let first = ro.append_commit(&batch_n(2), 2).unwrap_err().to_string();
    assert!(first.contains("cut-back failed"), "{}", first);
    let second = ro.append_commit(&batch_n(2), 2).unwrap_err().to_string();
    assert!(second.contains("opened again") && second.contains("could not be taken back"), "{}", second);
    assert_eq!(ro.last_seq(), 1);
}

#[test]
fn replay_refuses_a_format_1_base_copy_and_leaves_it_alone() {
    // The layout of format 1 is not the one the archive's frames were made on: `db::migrate::replay`
    // moves the copy to the current layout first (tested in `db`); this replay refuses it.
    use store::{Access, RawFile, SqlStore};
    let d = TempDir::new();
    // A database at frame 5 (as a moved database's file is), its archive continuing from there.
    let base_hash = crypto::hash(b"the head of the old archive");
    {
        let s = SqlStore::create(&d.p("db"), &key()).unwrap();
        s.batch(archive::with_seq(batch_n(0), 5)).unwrap();
    }
    let a = Archive::create_continuing(&d.p("a"), &key(), 5, base_hash).unwrap();
    a.append_commit(&batch_n(1), 1).unwrap();
    a.append_commit(&batch_n(2), 2).unwrap();
    drop(a);
    RawFile::open(&d.p("db"), &key(), Access::ReadWrite).unwrap().set_format(1).unwrap();
    std::fs::copy(d.p("db"), d.p("kept")).unwrap();
    let e = archive::replay(&d.p("db"), &key(), &d.p("a"), Until::End).unwrap_err();
    assert!(matches!(e, journal::JournalError::Store(store::Error::OldFormat(1))), "{:?}", e);
    // Nothing was written: the copy is the file it was, byte for byte, and still format 1.
    assert_eq!(RawFile::open(&d.p("db"), &key(), Access::ReadOnly).unwrap().format().unwrap(), 1);
    assert_eq!(std::fs::read(d.p("db")).unwrap(), std::fs::read(d.p("kept")).unwrap());
    // Moved to the current format by whoever owns the layout, it replays.
    RawFile::open(&d.p("db"), &key(), Access::ReadWrite).unwrap().set_format(store::FORMAT).unwrap();
    let r = archive::replay(&d.p("db"), &key(), &d.p("a"), Until::End).unwrap();
    assert_eq!((r.batches, r.last_seq), (2, 7));
    let s = SqlStore::open(&d.p("db"), Some(&key())).unwrap();
    assert_eq!(s.get(17, b"k2").unwrap(), Some(b"v2".to_vec()));
}
