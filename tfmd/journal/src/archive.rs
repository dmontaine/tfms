// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The transaction archive (`<database>.wal-archive`): every committed batch, appended in
//! commit order, each frame encrypted with the database key. Restoring a database is a base
//! copy plus `replay` to a chosen point.
//!
//! The frame for a batch is written and flushed *before* the store applies it, so a crash
//! never leaves a committed batch missing from the archive. If the store then refuses the
//! batch, an abort frame names it and replay skips it. A batch that was archived but not
//! applied because the process died is rolled forward when the database is next opened
//! (`recover`): it was never acknowledged, so applying it is as correct as dropping it, and it
//! keeps the database and the archive in step.
//!
//! File (storage format 3): the 8 bytes `TFMDWAL3`, then the BASE - the number of the frame the
//! archive continues from (8 bytes, big-endian; 0 for an archive made with its database) and the
//! hash of that frame (32 bytes; for a moved database, the head of the archive it replaces) - then
//! the database's `db_id` (32 hex digits) and the generation of the database key the frames are
//! sealed under (4 bytes, big-endian: one key per archive file), then frames, each an 8-byte
//! big-endian length and that many bytes of XChaCha20-Poly1305 output.  The length is 64 bits
//! (format 1 had 32: a frame of 4 GiB or more was silently cut).  A frame's plaintext is the frame
//! number, the time, the kind and the hash of the previous frame (the first frame's is the base
//! hash); its associated data is the `db_id`, the key generation, the frame number and that hash,
//! so a frame cannot be moved, dropped or replaced - and the header cannot be changed - without
//! the next open or replay failing.  Format 2 (`TFMDWAL2`) had the base and no `db_id`; it is read
//! only by `legacy_head`, for the move.  A frame cut short at the end (a crash while appending), a last frame that
//! does not authenticate and ends the file, and a zero-filled end of the file are a torn tail:
//! dropped, and kept in `<archive>.torn` (`.torn.1`, ... - an earlier one is never overwritten).
//!
//! Format 1 (`TFMDWAL1`: a 4-byte length, no base) is never written now and never opened as an
//! archive: `Archive::open` refuses it with a message that says to move the database.  Its
//! head is read by `legacy_head`, for the move.
//!
//! Memory: opening an archive reads it frame by frame, authenticating each, and keeps only an
//! INDEX - the offset and previous-frame hash of every 256th frame (48 bytes per 256 frames)
//! and the set of aborted frame numbers - never the frames.  `hash_of`, `recover` and `replay`
//! seek to the nearest index mark and read forward from there; `frames()` (everything decoded,
//! for tests and tools) is the one call that holds them all.

use crate::codec::{Reader, Writer};
use crate::JournalError;
use crypto::SecretKey;
use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use store::{ks, Batch, Op, SqlStore, Store};

// historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
const MAGIC: &[u8; 8] = b"TFMDWAL3";
const MAGIC_V2: &[u8; 8] = b"TFMDWAL2";
const MAGIC_V1: &[u8; 8] = b"TFMDWAL1";
/// Magic, base frame number, base hash, `db_id` (32 hex digits), the database key's generation (4 bytes).
const HEADER_LEN: u64 = 8 + 8 + 32 + 32 + 4;
/// Storage format 2's header: magic, base frame number, base hash.
const HEADER_LEN_V2: u64 = 8 + 8 + 32;
const LEN_BYTES: u64 = 8;
// historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
const AD_TAG: &[u8] = b"tfmd archive frame v3";
const AD_TAG_V2: &[u8] = b"tfmd archive frame v2";
const AD_TAG_V1: &[u8] = b"tfmd archive frame v1";
/// What an archive made by a tool or a test that has no database to name carries as its `db_id`.
#[doc(hidden)]
pub const UNBOUND_ID: &str = "00000000000000000000000000000000";

/// What a storage format 3 archive's header names besides where it starts (key-rotation-design.md 2, P3):
/// the database it belongs to and the generation of the database key every frame of it is sealed under.
/// Both are bound into every frame's associated data, so a header changed afterwards fails the next open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub db_id: String,
    pub key_gen: u32,
}

impl Binding {
    pub fn new(db_id: &str, key_gen: u32) -> Binding {
        Binding { db_id: db_id.to_string(), key_gen }
    }
    fn unbound() -> Binding {
        Binding::new(UNBOUND_ID, 1)
    }
}
/// Every this-many frames the index keeps a mark.
const STRIDE: u64 = 256;
/// The most bytes one frame may hold, far above any record limit (a batch is a few records): a
/// longer length is garbage and is never allocated, and a batch that would not fit is refused.
pub const MAX_FRAME_BYTES: u64 = limits::ARCHIVE_FRAME_BYTES;
/// How many of the latest live (not aborted) commit frames `scan_file` remembers.
const LIVE_WINDOW: usize = 4096;
const KIND_COMMIT: u8 = 1;
const KIND_ABORT: u8 = 2;
/// The key (in `JOURNAL_STATE`) under which every applied batch records the frame number it came from.
pub const SEQ_KEY: &[u8] = b"state";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Commit(Batch),
    /// The commit frame with this number was not applied.
    Abort(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub seq: u64,
    pub time_ms: u64,
    pub kind: Kind,
    /// BLAKE2b-256 of the frame as stored (its sealed bytes): what the audit journal anchors.
    pub hash: [u8; 32],
}

/// Where replay stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Until {
    /// Every frame there is.
    End,
    /// Frames up to and including this number.
    Seq(u64),
    /// Frames written at or before this time (milliseconds since the Unix epoch).
    Time(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Applied {
    /// Batches applied by this call.
    pub batches: u64,
    /// The frame number the database now stands at (0 when it has applied none).
    pub last_seq: u64,
}

fn encode_batch(b: &Batch) -> Vec<u8> {
    let mut w = Writer::default();
    w.u32(b.ops.len() as u32);
    for op in &b.ops {
        match op {
            Op::Put { ks, key, value } => {
                w.u8(1);
                w.u32(*ks);
                w.bytes(key);
                w.bytes(value);
            }
            Op::Delete { ks, key } => {
                w.u8(2);
                w.u32(*ks);
                w.bytes(key);
            }
        }
    }
    w.0
}

fn decode_batch(r: &mut Reader<'_>) -> Option<Batch> {
    let n = r.u32()? as usize;
    let mut b = Batch::new();
    for _ in 0..n {
        match r.u8()? {
            1 => {
                let k = r.u32()?;
                let key = r.bytes()?;
                let value = r.bytes()?;
                b.put(k, key, value);
            }
            2 => {
                let k = r.u32()?;
                let key = r.bytes()?;
                b.delete(k, key);
            }
            _ => return None,
        }
    }
    Some(b)
}

/// The batch as the store applies it: its operations, then the number of the frame it came from.
pub fn with_seq(mut batch: Batch, seq: u64) -> Batch {
    batch.put(ks::JOURNAL_STATE, SEQ_KEY, &seq.to_be_bytes());
    batch
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    V1,
    V2,
    V3,
}

impl Layout {
    fn ad_tag(self) -> &'static [u8] {
        match self {
            Layout::V1 => AD_TAG_V1,
            Layout::V2 => AD_TAG_V2,
            Layout::V3 => AD_TAG,
        }
    }
    fn len_bytes(self) -> u64 {
        match self {
            Layout::V1 => 4,
            Layout::V2 | Layout::V3 => LEN_BYTES,
        }
    }
}

/// The associated data of a frame: its layout's tag, (format 3:) the database's id and the key generation named
/// by the header, the frame number and the hash of the frame before.
fn frame_ad(layout: Layout, bind: &Binding, seq: u64, prev: &[u8; 32]) -> Vec<u8> {
    let mut ad = layout.ad_tag().to_vec();
    if layout == Layout::V3 {
        ad.extend_from_slice(bind.db_id.as_bytes());
        ad.extend_from_slice(&bind.key_gen.to_be_bytes());
    }
    ad.extend_from_slice(&seq.to_be_bytes());
    ad.extend_from_slice(prev);
    ad
}

/// The hash a format-1 archive's first frame chains from.
fn genesis_v1() -> [u8; 32] {
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    crypto::hash(b"tfmd archive genesis v1")
}

/// The base hash of an archive made with its database (no frame before it).
fn genesis() -> [u8; 32] {
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    crypto::hash(b"tfmd archive genesis v2")
}

fn seal_frame(key: &SecretKey, bind: &Binding, seq: u64, time_ms: u64, prev: &[u8; 32], kind: &Kind) -> Vec<u8> {
    let mut w = Writer::default();
    w.u64(seq);
    w.u64(time_ms);
    match kind {
        Kind::Commit(b) => {
            w.u8(KIND_COMMIT);
            w.0.extend_from_slice(prev);
            w.0.extend_from_slice(&encode_batch(b));
        }
        Kind::Abort(n) => {
            w.u8(KIND_ABORT);
            w.0.extend_from_slice(prev);
            w.u64(*n);
        }
    }
    crypto::seal(key, &frame_ad(Layout::V3, bind, seq, prev), &w.0)
}

/// Authenticates and decodes one sealed frame that must be number `seq` after `prev`.
fn open_frame(layout: Layout, bind: &Binding, key: &SecretKey, seq: u64, prev: &[u8; 32], sealed: &[u8]) -> Result<(u64, Kind), JournalError> {
    let bad = |m: &str| JournalError::Corrupt(format!("archive frame {}: {}", seq, m));
    let plain = crypto::open(key, &frame_ad(layout, bind, seq, prev), sealed)
        .map_err(|_| bad("does not authenticate (changed, moved, removed before it, or the wrong key)"))?;
    let mut r = Reader::new(&plain);
    let (fseq, time_ms, kind_code) = (r.u64(), r.u64(), r.u8());
    let (Some(fseq), Some(time_ms), Some(kind_code)) = (fseq, time_ms, kind_code) else { return Err(bad("short")) };
    if fseq != seq || r.array32() != Some(*prev) {
        return Err(bad("out of order"));
    }
    let kind = match kind_code {
        KIND_COMMIT => Kind::Commit(decode_batch(&mut r).ok_or_else(|| bad("cannot be read"))?),
        KIND_ABORT => Kind::Abort(r.u64().ok_or_else(|| bad("cannot be read"))?),
        _ => return Err(bad("unknown kind")),
    };
    if !r.done() {
        return Err(bad("has trailing bytes"));
    }
    Ok((time_ms, kind))
}

fn io_err(e: std::io::Error) -> JournalError {
    JournalError::Io(e.to_string())
}

/// Reads until `buf` is full or the file ends; the number of bytes read.
fn read_full(r: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// One index mark: frame `seq` starts at `offset` (its length field) and follows `prev`.
#[derive(Debug, Clone, Copy)]
struct Mark {
    seq: u64,
    offset: u64,
    prev: [u8; 32],
}

struct Scan {
    bind: Binding,
    base_seq: u64,
    base_hash: [u8; 32],
    last_seq: u64,
    prev: [u8; 32],
    /// Bytes of the file that hold the header and whole, valid frames (the rest is a torn tail).
    valid_len: u64,
    file_len: u64,
    marks: Vec<Mark>,
    aborted: HashSet<u64>,
    /// The number and hash of the last commit frame that no abort frame cancels (the base when
    /// there is none): where a database that applied everything stands.
    live_seq: u64,
    live_hash: [u8; 32],
}

/// True when everything `r` still holds is zero bytes.
fn rest_is_zero(r: &mut impl Read) -> std::io::Result<bool> {
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = read_full(r, &mut buf)?;
        if buf[..n].iter().any(|b| *b != 0) {
            return Ok(false);
        }
        if n < buf.len() {
            return Ok(true);
        }
    }
}

/// Reads the archive from the start, one frame at a time, authenticating every frame and the
/// chain between them; keeps the index and drops each frame.
///
/// A frame that does not authenticate is the torn tail of a crash, not corruption, when nothing
/// follows it: it ends exactly at the end of the file (and a frame before it did authenticate,
/// which proves the key), or everything from where it starts to the end of the file is zero (a
/// file that was extended and not written).  Anywhere else it is an error.
fn scan_file(key: &SecretKey, path: &Path, layout: Layout) -> Result<Scan, JournalError> {
    let file = File::open(path).map_err(io_err)?;
    let file_len = file.metadata().map_err(io_err)?.len();
    let mut r = BufReader::with_capacity(1 << 20, file);
    let not_archive = || JournalError::Corrupt("not a transaction archive".into());
    let mut magic = [0u8; 8];
    if read_full(&mut r, &mut magic).map_err(io_err)? < 8 {
        return Err(not_archive());
    }
    let mut bind = Binding::unbound();
    let (base_seq, base_hash, header_len) = match layout {
        Layout::V1 => {
            if &magic != MAGIC_V1 {
                return Err(not_archive());
            }
            (0u64, genesis_v1(), 8u64)
        }
        Layout::V2 | Layout::V3 => {
            let (want, header_len) = if layout == Layout::V2 { (MAGIC_V2, HEADER_LEN_V2) } else { (MAGIC, HEADER_LEN) };
            if &magic == MAGIC_V1 || (layout == Layout::V3 && &magic == MAGIC_V2) {
                return Err(JournalError::Corrupt(format!(
                    "the transaction archive is in storage format {} ({}): the database has to be moved first (`wmv db migrate`)",
if &magic == MAGIC_V1 { 1 } else { 2 },
                    String::from_utf8_lossy(&magic)
                )));
            }
            if &magic != want {
                // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
                return Err(if magic.starts_with(b"TFMDWAL") {
                    JournalError::Corrupt("the transaction archive is in a newer storage format than this build understands".into())
                } else {
                    not_archive()
                });
            }
            let mut head = vec![0u8; header_len as usize - 8];
            if read_full(&mut r, &mut head).map_err(io_err)? < head.len() {
                return Err(JournalError::Corrupt("the transaction archive's header is cut short".into()));
            }
            if layout == Layout::V3 {
                let id = std::str::from_utf8(&head[40..72]).ok().filter(|s| s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
                let Some(id) = id else {
                    return Err(JournalError::Corrupt("the transaction archive's header holds no database id".into()));
                };
                bind = Binding::new(id, u32::from_be_bytes(head[72..76].try_into().expect("4 bytes")));
            }
            (u64::from_be_bytes(head[..8].try_into().expect("8 bytes")), <[u8; 32]>::try_from(&head[8..40]).expect("32 bytes"), header_len)
        }
    };
    let lenw = layout.len_bytes();
    let mut at = header_len;
    let mut prev = base_hash;
    let mut last_seq = base_seq;
    let mut marks = Vec::new();
    let mut aborted = HashSet::new();
    let mut live: std::collections::VecDeque<(u64, [u8; 32])> = std::collections::VecDeque::new();
    loop {
        let mut lenb = [0u8; 8];
        let got = read_full(&mut r, &mut lenb[..lenw as usize]).map_err(io_err)?;
        if got < lenw as usize {
            break;
        }
        let len = match layout {
            Layout::V1 => u64::from(u32::from_be_bytes(lenb[..4].try_into().expect("4 bytes"))),
            Layout::V2 | Layout::V3 => u64::from_be_bytes(lenb),
        };
        // A length past the end of the file is a torn frame (or garbage): never allocated.
        let Some(room) = file_len.checked_sub(at + lenw) else { break };
        if len > room {
            break;
        }
        if len > MAX_FRAME_BYTES {
            return Err(JournalError::Corrupt(format!(
                "archive frame {}: its length ({} bytes) is past the limit of {} bytes",
                last_seq + 1,
                len,
                MAX_FRAME_BYTES
            )));
        }
        let mut sealed = vec![0u8; len as usize];
        if read_full(&mut r, &mut sealed).map_err(io_err)? < sealed.len() {
            break;
        }
        let seq = last_seq + 1;
        let kind = match open_frame(layout, &bind, key, seq, &prev, &sealed) {
            Ok((_, kind)) => kind,
            Err(e) => {
                let at_end = at + lenw + len == file_len && last_seq > base_seq;
                let zeros = lenb[..lenw as usize].iter().all(|b| *b == 0) && sealed.iter().all(|b| *b == 0) && rest_is_zero(&mut r).map_err(io_err)?;
                if at_end || zeros {
                    break;
                }
                return Err(e);
            }
        };
        if (seq - base_seq - 1) % STRIDE == 0 {
            marks.push(Mark { seq, offset: at, prev });
        }
        let hash = crypto::hash(&sealed);
        match kind {
            Kind::Commit(_) => {
                live.push_back((seq, hash));
                if live.len() > LIVE_WINDOW {
                    live.pop_front();
                }
            }
            Kind::Abort(n) => {
                aborted.insert(n);
                if let Some(i) = live.iter().rposition(|(s, _)| *s == n) {
                    live.remove(i);
                }
            }
        }
        prev = hash;
        last_seq = seq;
        at += lenw + len;
    }
    let (live_seq, live_hash) = live.back().copied().unwrap_or((base_seq, base_hash));
    Ok(Scan { bind, base_seq, base_hash, last_seq, prev, valid_len: at, file_len, marks, aborted, live_seq, live_hash })
}

/// Where an archive stands at one moment (`Archive::position`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    /// The number of the last frame.
    pub seq: u64,
    /// The length of the file's valid bytes.
    pub len: u64,
    /// The hash of the last frame (the base hash when there is none): the chain hash at `seq`.
    pub hash: [u8; 32],
    /// The frame this file continues from and its hash.
    pub base_seq: u64,
    pub base_hash: [u8; 32],
}

/// A segment of an archive written by `Archive::copy_segment`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    pub base_seq: u64,
    pub base_hash: [u8; 32],
    pub last_seq: u64,
    pub last_hash: [u8; 32],
    pub frames: u64,
    pub bytes: u64,
}

/// What a format-1 archive ends with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyHead {
    /// The number of its last whole frame (0 when it holds none).
    pub last_seq: u64,
    /// The hash of that frame (what a chain continuing from it starts with).
    pub head: [u8; 32],
    /// The size of the file, and how many of its bytes are a torn last frame (never applied).
    pub bytes: u64,
    pub torn_bytes: u64,
    /// The number of the last commit frame that no abort frame cancels (0 when there is none),
    /// and that frame's hash (the genesis hash when there is none).  A database that applied
    /// every batch it archived stands here, and the archive that replaces this one continues
    /// from here: the frames after it - a commit the store refused and the abort frame that
    /// says so - changed nothing and are not carried over (they stay in the old archive).
    pub live_seq: u64,
    pub live_head: [u8; 32],
}

/// Reads an archive of storage format 1 (`TFMDWAL1`) or 2 (`TFMDWAL2`) frame by frame, authenticating all of
/// it, without changing it or holding it in memory: the head the move continues from.  (A format-3 archive is
/// not one: it is opened with `Archive::open`.)
pub fn legacy_head(path: &Path, key: &SecretKey) -> Result<LegacyHead, JournalError> {
    let layout = match declared_version(path)? {
        1 => Layout::V1,
        2 => Layout::V2,
        _ => return Err(JournalError::Corrupt("the transaction archive is in the current storage format already".into())),
    };
    let s = scan_file(key, path, layout)?;
    Ok(LegacyHead {
        last_seq: s.last_seq,
        head: s.prev,
        bytes: s.file_len,
        torn_bytes: s.file_len - s.valid_len,
        live_seq: s.live_seq,
        live_head: s.live_hash,
    })
}

/// What a format-3 archive's header says, read without reading a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub base_seq: u64,
    pub base_hash: [u8; 32],
    pub db_id: String,
    pub key_gen: u32,
}

/// Reads the header of the format-3 archive at `path` (nothing else is read and nothing is checked
/// but its shape).
pub fn read_header(path: &Path) -> Result<Header, JournalError> {
    let mut b = vec![0u8; HEADER_LEN as usize];
    let mut f = File::open(path).map_err(io_err)?;
    let n = read_full(&mut f, &mut b).map_err(io_err)?;
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    if n < 8 || !b.starts_with(b"TFMDWAL") {
        return Err(JournalError::Corrupt("not a transaction archive".into()));
    }
    if &b[..8] != MAGIC {
        return Err(JournalError::Corrupt(format!(
            "the transaction archive is not in the current storage format ({}): the database has to be moved first (`wmv db migrate`)",
String::from_utf8_lossy(&b[..8])
        )));
    }
    if n < HEADER_LEN as usize {
        return Err(JournalError::Corrupt("the transaction archive's header is cut short".into()));
    }
    let id = std::str::from_utf8(&b[48..80]).ok().filter(|s| s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)));
    let Some(id) = id else {
        return Err(JournalError::Corrupt("the transaction archive's header holds no database id".into()));
    };
    Ok(Header {
        base_seq: u64::from_be_bytes(b[8..16].try_into().expect("8 bytes")),
        base_hash: <[u8; 32]>::try_from(&b[16..48]).expect("32 bytes"),
        db_id: id.to_string(),
        key_gen: u32::from_be_bytes(b[80..84].try_into().expect("4 bytes")),
    })
}

/// The storage format an archive file declares by its first bytes: 1 (`TFMDWAL1`), 2 (`TFMDWAL2`) or 3
/// (`TFMDWAL3`).  Nothing else is read.
pub fn declared_version(path: &Path) -> Result<u32, JournalError> {
    let mut magic = [0u8; 8];
    let mut f = File::open(path).map_err(io_err)?;
    if read_full(&mut f, &mut magic).map_err(io_err)? < 8 {
        return Err(JournalError::Corrupt("not a transaction archive".into()));
    }
    if &magic == MAGIC_V1 {
        Ok(1)
    } else if &magic == MAGIC_V2 {
        Ok(2)
    } else if &magic == MAGIC {
        Ok(3)
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    } else if magic.starts_with(b"TFMDWAL") {
        Err(JournalError::Corrupt("the transaction archive is in a newer storage format than this build understands".into()))
    } else {
        Err(JournalError::Corrupt("not a transaction archive".into()))
    }
}

struct Inner {
    file: File,
    /// The frame this file continues from and its hash (the header's); a cut moves them forward.
    base_seq: u64,
    base_hash: [u8; 32],
    len: u64,
    seq: u64,
    prev: [u8; 32],
    marks: Vec<Mark>,
    aborted: HashSet<u64>,
    /// A write failed and could not be taken back: what the file holds past `len` is unknown,
    /// so no frame is appended until the archive is opened again.
    poisoned: bool,
}

/// Keeps the bytes of `path` from offset `from` on in a new file beside it, `path.torn` or the
/// first `path.torn.N` that does not exist yet (an earlier one is never overwritten): mode 0600,
/// made with `O_CREAT | O_EXCL` (a link planted there is refused, not followed), and fsynced.
fn keep_torn(path: &Path, from: u64) -> Result<PathBuf, JournalError> {
    for n in 0u32..100_000 {
        let mut name = path.as_os_str().to_owned();
        name.push(if n == 0 { ".torn".to_string() } else { format!(".torn.{}", n) });
        let name = PathBuf::from(name);
        match OpenOptions::new().write(true).create_new(true).mode(0o600).open(&name) {
            Ok(mut dst) => {
                let mut src = File::open(path).map_err(io_err)?;
                src.seek(SeekFrom::Start(from)).map_err(io_err)?;
                std::io::copy(&mut src, &mut dst).and_then(|_| dst.sync_all()).map_err(io_err)?;
                if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                    File::open(dir).and_then(|d| d.sync_all()).map_err(io_err)?;
                }
                return Ok(name);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io_err(e)),
        }
    }
    Err(JournalError::Io(format!("{}: too many .torn files beside it", path.display())))
}

pub struct Archive {
    path: PathBuf,
    key: SecretKey,
    bind: Binding,
    inner: Mutex<Inner>,
}

impl Archive {
    /// A new, empty archive (mode 0600) that starts with its database `db_id`, sealed under the database
    /// key `key` of generation `key_gen`; an existing path is refused.
    pub fn create_for(path: &Path, key: &SecretKey, db_id: &str, key_gen: u32) -> Result<Archive, JournalError> {
        Archive::create_continuing_for(path, key, db_id, key_gen, 0, genesis())
    }

    /// A new archive (mode 0600) that continues another: its first frame is number
    /// `base_seq + 1` and follows `base_hash`.  The move makes one for the archive it replaces, so
    /// frame numbers - which the database and the audit journal record - go on.  The header names
    /// `db_id` and the generation of `key` (key-rotation-design.md 2 item 3).
    pub fn create_continuing_for(path: &Path, key: &SecretKey, db_id: &str, key_gen: u32, base_seq: u64, base_hash: [u8; 32]) -> Result<Archive, JournalError> {
        if db_id.len() != 32 || !db_id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Err(JournalError::Corrupt("an archive's header names a database id of 32 hex digits".into()));
        }
        let mut f = OpenOptions::new().read(true).append(true).create_new(true).mode(0o600).open(path).map_err(io_err)?;
        let mut header = Vec::with_capacity(HEADER_LEN as usize);
        header.extend_from_slice(MAGIC);
        header.extend_from_slice(&base_seq.to_be_bytes());
        header.extend_from_slice(&base_hash);
        header.extend_from_slice(db_id.as_bytes());
        header.extend_from_slice(&key_gen.to_be_bytes());
        f.write_all(&header).and_then(|_| f.sync_all()).map_err(io_err)?;
        Ok(Archive {
            path: path.to_path_buf(),
            key: key.clone(),
            bind: Binding::new(db_id, key_gen),
            inner: Mutex::new(Inner { file: f, base_seq, base_hash, len: HEADER_LEN, seq: base_seq, prev: base_hash, marks: Vec::new(), aborted: HashSet::new(), poisoned: false }),
        })
    }

    /// As `create_for`, for an archive of a tool or a test that has no database to name: its header
    /// carries `UNBOUND_ID`, which no database's open accepts.
    #[doc(hidden)]
    pub fn create(path: &Path, key: &SecretKey) -> Result<Archive, JournalError> {
        Archive::create_for(path, key, UNBOUND_ID, 1)
    }

    /// As `create_continuing_for`, with `UNBOUND_ID` (see `create`).
    #[doc(hidden)]
    pub fn create_continuing(path: &Path, key: &SecretKey, base_seq: u64, base_hash: [u8; 32]) -> Result<Archive, JournalError> {
        Archive::create_continuing_for(path, key, UNBOUND_ID, 1, base_seq, base_hash)
    }

    /// The database this archive belongs to (its header's `db_id`).
    pub fn db_id(&self) -> &str {
        &self.bind.db_id
    }

    /// The generation of the database key every frame of this archive is sealed under (its header's).
    pub fn key_gen(&self) -> u32 {
        self.bind.key_gen
    }

    /// Opens an archive, checking every frame; a half-written last frame is cut off.
    pub fn open(path: &Path, key: &SecretKey) -> Result<Archive, JournalError> {
        Archive::open_with(path, key, true)
    }

    /// Opens an archive to read it only (replay of a copy): every frame is checked and nothing
    /// is changed on disk, a torn tail included; appending to it fails.
    pub fn open_read_only(path: &Path, key: &SecretKey) -> Result<Archive, JournalError> {
        Archive::open_with(path, key, false)
    }

    fn open_with(path: &Path, key: &SecretKey, repair: bool) -> Result<Archive, JournalError> {
        let scan = scan_file(key, path, Layout::V3)?;
        let f = if repair {
            let f = OpenOptions::new().read(true).append(true).open(path).map_err(io_err)?;
            if scan.valid_len < scan.file_len {
                // Keep what is cut off (durably, before it is cut), in case it was not a
                // crash's torn frame after all.
                keep_torn(path, scan.valid_len)?;
                f.set_len(scan.valid_len).and_then(|_| f.sync_all()).map_err(io_err)?;
            }
            f
        } else {
            File::open(path).map_err(io_err)?
        };
        Ok(Archive {
            path: path.to_path_buf(),
            key: key.clone(),
            bind: scan.bind,
            inner: Mutex::new(Inner { file: f, base_seq: scan.base_seq, base_hash: scan.base_hash, len: scan.valid_len, seq: scan.last_seq, prev: scan.prev, marks: scan.marks, aborted: scan.aborted, poisoned: false }),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The number of the last frame (0 for an empty archive made with its database).
    pub fn last_seq(&self) -> u64 {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).seq
    }

    /// The number of the frame this archive continues from (0 unless it replaced another).
    pub fn base_seq(&self) -> u64 {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).base_seq
    }

    /// The hash of that frame: the head of the archive this one replaced.
    pub fn base_hash(&self) -> [u8; 32] {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).base_hash
    }

    fn append(&self, time_ms: u64, kind: Kind) -> Result<(u64, [u8; 32]), JournalError> {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.poisoned {
            return Err(JournalError::Io("the archive holds bytes of a failed write that could not be taken back: no frame is appended until the database is opened again".into()));
        }
        let seq = g.seq + 1;
        let sealed = seal_frame(&self.key, &self.bind, seq, time_ms, &g.prev, &kind);
        if sealed.len() as u64 > MAX_FRAME_BYTES {
            return Err(JournalError::Io(format!("the batch is too large for one archive frame ({} bytes; the limit is {})", sealed.len(), MAX_FRAME_BYTES)));
        }
        let mut buf = Vec::with_capacity(LEN_BYTES as usize + sealed.len());
        buf.extend_from_slice(&(sealed.len() as u64).to_be_bytes());
        buf.extend_from_slice(&sealed);
        let written = g.file.write_all(&buf).and_then(|_| g.file.sync_data());
        if let Err(e) = written {
            // Take back whatever part reached the file, so the next frame starts clean; when
            // that fails too the file's end is unknown and nothing more is appended to it.
            let len = g.len;
            return Err(match g.file.set_len(len) {
                Ok(()) => JournalError::Io(e.to_string()),
                Err(cut) => {
                    g.poisoned = true;
                    JournalError::Io(format!("{}; the cut-back failed too ({}): no frame is appended until the database is opened again", e, cut))
                }
            });
        }
        if (seq - g.base_seq - 1) % STRIDE == 0 {
            let mark = Mark { seq, offset: g.len, prev: g.prev };
            g.marks.push(mark);
        }
        if let Kind::Abort(n) = kind {
            g.aborted.insert(n);
        }
        g.len += buf.len() as u64;
        g.seq = seq;
        g.prev = crypto::hash(&sealed);
        Ok((seq, g.prev))
    }

    /// Appends a committed batch (flushed to disk before this returns); gives its frame number
    /// and the frame's hash.
    pub fn append_commit(&self, batch: &Batch, time_ms: u64) -> Result<(u64, [u8; 32]), JournalError> {
        self.append(time_ms, Kind::Commit(batch.clone()))
    }

    /// Records that the commit frame `seq` was not applied.
    pub fn append_abort(&self, seq: u64, time_ms: u64) -> Result<(), JournalError> {
        self.append(time_ms, Kind::Abort(seq)).map(|_| ())
    }

    /// Calls `f` with every frame from number `from` on, in order, reading from the nearest
    /// index mark: only one frame is held at a time.  `f` gets the set of aborted frame
    /// numbers too, and stops the walk by returning `Ok(false)`.
    fn walk(&self, from: u64, f: &mut dyn FnMut(u64, &[u8; 32], &[u8], &HashSet<u64>) -> Result<bool, JournalError>) -> Result<(), JournalError> {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.seq <= g.base_seq {
            return Ok(());
        }
        let from = from.max(g.base_seq + 1);
        if from > g.seq {
            return Ok(());
        }
        let idx = (((from - g.base_seq - 1) / STRIDE) as usize).min(g.marks.len().saturating_sub(1));
        let Some(mark) = g.marks.get(idx).copied() else { return Ok(()) };
        let mut file = File::open(&self.path).map_err(io_err)?;
        file.seek(SeekFrom::Start(mark.offset)).map_err(io_err)?;
        let mut r = BufReader::with_capacity(1 << 20, file);
        let (mut at, mut seq, mut prev) = (mark.offset, mark.seq, mark.prev);
        while at < g.len && seq <= g.seq {
            let mut lenb = [0u8; 8];
            r.read_exact(&mut lenb).map_err(io_err)?;
            let len = u64::from_be_bytes(lenb);
            if len > g.len.saturating_sub(at + LEN_BYTES) || len > MAX_FRAME_BYTES {
                return Err(JournalError::Corrupt(format!("archive frame {}: its length runs past the end of the archive", seq)));
            }
            let mut sealed = vec![0u8; len as usize];
            r.read_exact(&mut sealed).map_err(io_err)?;
            if seq >= from && !f(seq, &prev, &sealed, &g.aborted)? {
                return Ok(());
            }
            prev = crypto::hash(&sealed);
            at += LEN_BYTES + len;
            seq += 1;
        }
        Ok(())
    }

    /// Calls `f` with every decoded frame from number `from` on (see `walk`).
    pub fn for_each_frame(&self, from: u64, f: &mut dyn FnMut(Frame) -> Result<bool, JournalError>) -> Result<(), JournalError> {
        let key = self.key.clone();
        let bind = self.bind.clone();
        self.walk(from, &mut |seq, prev, sealed, _| {
            let (time_ms, kind) = open_frame(Layout::V3, &bind, &key, seq, prev, sealed)?;
            f(Frame { seq, time_ms, kind, hash: crypto::hash(sealed) })
        })
    }

    /// The hash of frame `seq`, or None when the archive has no such frame (the base frame of an
    /// archive that continues another is known by its hash only).
    pub fn hash_of(&self, seq: u64) -> Result<Option<[u8; 32]>, JournalError> {
        {
            let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if seq == g.base_seq {
                return Ok(Some(g.base_hash));
            }
        }
        let mut found = None;
        self.walk(seq, &mut |s, _, sealed, _| {
            if s == seq {
                found = Some(crypto::hash(sealed));
            }
            Ok(false)
        })?;
        Ok(found)
    }

    /// Where the archive stands: the last frame, the end of its valid bytes, the hash of the last frame and
    /// the base it starts from.  A backup notes it while commits are paused.
    pub fn position(&self) -> Position {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Position { seq: g.seq, len: g.len, hash: g.prev, base_seq: g.base_seq, base_hash: g.base_hash }
    }

    /// Reads frame lengths and sealed bytes from `offset` (the start of frame `seq`, which follows `prev`)
    /// and calls `f(seq, prev_hash, sealed)` for each frame whose number is at most `to`.  Reads from the
    /// file as it is: the caller keeps the archive from being cut meanwhile.
    fn read_frames(&self, offset: u64, seq: u64, prev: [u8; 32], limit_len: u64, to: u64, f: &mut dyn FnMut(u64, &[u8; 32], &[u8]) -> Result<(), JournalError>) -> Result<(), JournalError> {
        let mut file = File::open(&self.path).map_err(io_err)?;
        file.seek(SeekFrom::Start(offset)).map_err(io_err)?;
        let mut r = BufReader::with_capacity(1 << 20, file);
        let (mut at, mut seq, mut prev) = (offset, seq, prev);
        while at < limit_len && seq <= to {
            let mut lenb = [0u8; 8];
            r.read_exact(&mut lenb).map_err(io_err)?;
            let len = u64::from_be_bytes(lenb);
            if len > limit_len.saturating_sub(at + LEN_BYTES) || len > MAX_FRAME_BYTES {
                return Err(JournalError::Corrupt(format!("archive frame {}: its length runs past the end of the archive", seq)));
            }
            let mut sealed = vec![0u8; len as usize];
            r.read_exact(&mut sealed).map_err(io_err)?;
            f(seq, &prev, &sealed)?;
            prev = crypto::hash(&sealed);
            at += LEN_BYTES + len;
            seq += 1;
        }
        Ok(())
    }

    /// The offset of the frame after `from`, the number of that frame and the hash of `from` - found from
    /// the nearest index mark - for `from` a frame of this archive (or its base).
    fn start_after(g: &Inner, from: u64) -> Option<(u64, u64, [u8; 32])> {
        if from == g.base_seq {
            return Some((HEADER_LEN, g.base_seq + 1, g.base_hash));
        }
        let k = ((from - g.base_seq) / STRIDE) as usize;
        let m = g.marks.get(k.min(g.marks.len().checked_sub(1)?))?;
        Some((m.offset, m.seq, m.prev))
    }

    /// Writes the frames `from + 1 ..= to` of this archive, as they are (sealed, never opened), into a NEW
    /// file at `dest` (mode 0600, fsynced) that is an archive of its own: its header names the same database
    /// and key generation and starts from frame `from` and its hash.  This is a backup's segment (backup
    /// design 1a); `Archive::open_read_only` opens it.  The archive is not locked while it is read: the bytes
    /// up to `to` are never changed (a cut is made by the same process that holds the backup's lock).
    pub fn copy_segment(&self, from: u64, to: u64, dest: &Path) -> Result<Segment, JournalError> {
        let (start, limit_len) = {
            let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if from < g.base_seq || to > g.seq || from > to {
                return Err(JournalError::Corrupt(format!("the archive holds frames {} to {}: frames {} to {} were asked for", g.base_seq + 1, g.seq, from + 1, to)));
            }
            (Archive::start_after(&g, from).ok_or_else(|| JournalError::Corrupt("the archive's index has no mark for the segment's start".into()))?, g.len)
        };
        let (offset, first, prev_of_first) = start;
        let mut out = OpenOptions::new().write(true).create_new(true).mode(0o600).open(dest).map_err(io_err)?;
        // Frames up to `from` (read from the nearest index mark) are read past; the hash of `from` is what the
        // first copied frame follows.
        let mut base_hash = prev_of_first;
        let mut last_hash = prev_of_first;
        let mut started = false;
        let mut copied = 0u64;
        let mut bytes = 0u64;
        let header_for = |base_hash: &[u8; 32]| {
            let mut header = Vec::with_capacity(HEADER_LEN as usize);
            header.extend_from_slice(MAGIC);
            header.extend_from_slice(&from.to_be_bytes());
            header.extend_from_slice(base_hash);
            header.extend_from_slice(self.bind.db_id.as_bytes());
            header.extend_from_slice(&self.bind.key_gen.to_be_bytes());
            header
        };
        let mut w = std::io::BufWriter::with_capacity(1 << 20, &mut out);
        self.read_frames(offset, first, prev_of_first, limit_len, to, &mut |seq, prev, sealed| {
            if seq <= from {
                base_hash = crypto::hash(sealed);
                last_hash = base_hash;
                return Ok(());
            }
            if !started {
                started = true;
                base_hash = *prev;
                let h = header_for(&base_hash);
                bytes += h.len() as u64;
                w.write_all(&h).map_err(io_err)?;
            }
            w.write_all(&(sealed.len() as u64).to_be_bytes()).and_then(|_| w.write_all(sealed)).map_err(io_err)?;
            bytes += LEN_BYTES + sealed.len() as u64;
            last_hash = crypto::hash(sealed);
            copied += 1;
            Ok(())
        })?;
        if !started {
            let h = header_for(&base_hash);
            bytes += h.len() as u64;
            w.write_all(&h).map_err(io_err)?;
            last_hash = base_hash;
        }
        w.flush().map_err(io_err)?;
        drop(w);
        out.sync_all().map_err(io_err)?;
        Ok(Segment { base_seq: from, base_hash, last_seq: to, last_hash, frames: copied, bytes })
    }

    /// Frames `from + 1 ..= to` of this archive, as they are (sealed, never opened), appended to `w`: the
    /// first of them must follow `expect_prev` (the chain hash the caller has reached), or nothing is written
    /// and the answer says the chain does not continue.  Returns the hash of the last frame written (`expect_prev`
    /// when none) and how many frames and bytes were written.  The archive is read as it is; the caller keeps it
    /// from being cut meanwhile.
    fn copy_frames_into(&self, from: u64, to: u64, expect_prev: [u8; 32], w: &mut dyn Write) -> Result<([u8; 32], u64, u64), JournalError> {
        let (start, limit_len) = {
            let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if from < g.base_seq || to > g.seq || from > to {
                return Err(JournalError::Corrupt(format!("the archive holds frames {} to {}: frames {} to {} were asked for", g.base_seq + 1, g.seq, from + 1, to)));
            }
            (Archive::start_after(&g, from).ok_or_else(|| JournalError::Corrupt("the archive's index has no mark for the start".into()))?, g.len)
        };
        let (offset, first, prev_of_first) = start;
        let (mut last_hash, mut frames, mut bytes) = (expect_prev, 0u64, 0u64);
        let mut chained = from == to;
        self.read_frames(offset, first, prev_of_first, limit_len, to, &mut |seq, prev, sealed| {
            if seq <= from {
                return Ok(());
            }
            if !chained {
                if *prev != expect_prev {
                    return Err(JournalError::Corrupt(format!("frame {} does not follow the hash the frames before it ended on: the chain is broken here", seq)));
                }
                chained = true;
            }
            w.write_all(&(sealed.len() as u64).to_be_bytes()).and_then(|_| w.write_all(sealed)).map_err(io_err)?;
            bytes += LEN_BYTES + sealed.len() as u64;
            frames += 1;
            last_hash = crypto::hash(sealed);
            Ok(())
        })?;
        Ok((last_hash, frames, bytes))
    }

    /// The hash of the frame `seq` of this archive: its base hash for the base frame, None past the end or
    /// before the base.
    pub fn chain_hash_at(&self, seq: u64) -> Result<Option<[u8; 32]>, JournalError> {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if seq < g.base_seq || seq > g.seq {
            return Ok(None);
        }
        drop(g);
        self.hash_of(seq)
    }

    /// Cuts the archive: the frames up to and including `seq` are removed from this file, which then starts
    /// from frame `seq` and its hash.  The new file is made whole beside the old and renamed over it, so a
    /// crash leaves one or the other.  Commits wait while it is done.  Nothing is lost that a backup's
    /// segment does not hold: the caller cuts only to a backup that is verified and retained (design 1a).
    pub fn cut_to(&self, seq: u64) -> Result<(), JournalError> {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.poisoned {
            return Err(JournalError::Io("the archive holds bytes of a failed write: it is not cut until the database is opened again".into()));
        }
        if seq < g.base_seq || seq > g.seq {
            return Err(JournalError::Corrupt(format!("the archive holds frames {} to {}: it cannot be cut at frame {}", g.base_seq + 1, g.seq, seq)));
        }
        if seq == g.base_seq {
            return Ok(());
        }
        let (offset, first, prev) = Archive::start_after(&g, seq).ok_or_else(|| JournalError::Corrupt("the archive's index has no mark for the cut".into()))?;
        // Walk to the frame after `seq`: its offset, and the hash of `seq`.
        let (mut at, mut cut_at, mut cut_hash) = (offset, offset, prev);
        let len_now = g.len;
        self.read_frames(offset, first, prev, len_now, seq, &mut |_s, _p, sealed| {
            at += LEN_BYTES + sealed.len() as u64;
            cut_at = at;
            cut_hash = crypto::hash(sealed);
            Ok(())
        })?;
        let mut tmp_name = self.path.as_os_str().to_owned();
        tmp_name.push(".cut");
        let tmp = PathBuf::from(tmp_name);
        let _ = std::fs::remove_file(&tmp);
        let mut out = OpenOptions::new().read(true).append(true).create_new(true).mode(0o600).open(&tmp).map_err(io_err)?;
        let mut header = Vec::with_capacity(HEADER_LEN as usize);
        header.extend_from_slice(MAGIC);
        header.extend_from_slice(&seq.to_be_bytes());
        header.extend_from_slice(&cut_hash);
        header.extend_from_slice(self.bind.db_id.as_bytes());
        header.extend_from_slice(&self.bind.key_gen.to_be_bytes());
        out.write_all(&header).map_err(io_err)?;
        {
            let mut src = File::open(&self.path).map_err(io_err)?;
            src.seek(SeekFrom::Start(cut_at)).map_err(io_err)?;
            let mut rest = src.take(len_now - cut_at);
            std::io::copy(&mut rest, &mut out).map_err(io_err)?;
        }
        out.sync_all().map_err(io_err)?;
        // The index of the new file: a mark at every 256th frame from the new base.
        let mut marks = Vec::new();
        let new_len = HEADER_LEN + (len_now - cut_at);
        {
            let mut off = HEADER_LEN;
            let mut s = seq + 1;
            let mut p = cut_hash;
            let mut f = File::open(&tmp).map_err(io_err)?;
            f.seek(SeekFrom::Start(HEADER_LEN)).map_err(io_err)?;
            let mut r = BufReader::with_capacity(1 << 20, f);
            while off < new_len {
                let mut lenb = [0u8; 8];
                r.read_exact(&mut lenb).map_err(io_err)?;
                let len = u64::from_be_bytes(lenb);
                if len > new_len.saturating_sub(off + LEN_BYTES) {
                    return Err(JournalError::Corrupt("the cut archive's frame lengths do not add up".into()));
                }
                let mut sealed = vec![0u8; len as usize];
                r.read_exact(&mut sealed).map_err(io_err)?;
                if (s - seq - 1) % STRIDE == 0 {
                    marks.push(Mark { seq: s, offset: off, prev: p });
                }
                p = crypto::hash(&sealed);
                off += LEN_BYTES + len;
                s += 1;
            }
        }
        std::fs::rename(&tmp, &self.path).map_err(io_err)?;
        if let Some(dir) = self.path.parent().filter(|d| !d.as_os_str().is_empty()) {
            File::open(dir).and_then(|d| d.sync_all()).map_err(io_err)?;
        }
        g.file = out;
        g.base_seq = seq;
        g.base_hash = cut_hash;
        g.len = new_len;
        g.marks = marks;
        Ok(())
    }

    /// Every frame, checked and decoded - all of them in memory at once: for tests and tools,
    /// never for the open path.
    pub fn frames(&self) -> Result<Vec<Frame>, JournalError> {
        let mut out = Vec::new();
        self.for_each_frame(0, &mut |fr| {
            out.push(fr);
            Ok(true)
        })?;
        Ok(out)
    }
}

/// One piece of an assembled archive: frames `from + 1 ..= to` of `archive`.
pub struct Part<'a> {
    pub archive: &'a Archive,
    pub from: u64,
    pub to: u64,
}

/// Writes a NEW archive file at `dest` (mode 0600, fsynced) that starts from frame `base_seq` and its hash and holds,
/// in order, the frames of each part, copied as they are (sealed, never opened).  Each part must start where the one
/// before it ended AND its first frame must follow the hash the one before it ended on: a part that does not chain is
/// refused (nothing is left at `dest`).  This is how a restore gathers the segments of several backups and the live
/// archive into one archive (backup design 1a).  The database id and key generation of the header are the ones given.
pub fn assemble(dest: &Path, db_id: &str, key_gen: u32, base_seq: u64, base_hash: [u8; 32], parts: &[Part<'_>]) -> Result<Segment, JournalError> {
    let made = (|| -> Result<Segment, JournalError> {
        let mut out = OpenOptions::new().write(true).create_new(true).mode(0o600).open(dest).map_err(io_err)?;
        let mut header = Vec::with_capacity(HEADER_LEN as usize);
        header.extend_from_slice(MAGIC);
        header.extend_from_slice(&base_seq.to_be_bytes());
        header.extend_from_slice(&base_hash);
        header.extend_from_slice(db_id.as_bytes());
        header.extend_from_slice(&key_gen.to_be_bytes());
        let (mut at, mut hash, mut frames, mut bytes) = (base_seq, base_hash, 0u64, header.len() as u64);
        let mut w = std::io::BufWriter::with_capacity(1 << 20, &mut out);
        w.write_all(&header).map_err(io_err)?;
        for p in parts {
            if p.from != at {
                return Err(JournalError::Corrupt(format!("the pieces of the archive do not meet: one ends at frame {} and the next starts after frame {}", at, p.from)));
            }
            if p.to < p.from {
                return Err(JournalError::Corrupt("a piece of the archive ends before it starts".into()));
            }
            let (h, n, b) = p.archive.copy_frames_into(p.from, p.to, hash, &mut w)?;
            hash = h;
            frames += n;
            bytes += b;
            at = p.to;
        }
        w.flush().map_err(io_err)?;
        drop(w);
        out.sync_all().map_err(io_err)?;
        Ok(Segment { base_seq, base_hash, last_seq: at, last_hash: hash, frames, bytes })
    })();
    if made.is_err() {
        let _ = std::fs::remove_file(dest);
    } else if let Some(dir) = dest.parent().filter(|d| !d.as_os_str().is_empty()) {
        File::open(dir).and_then(|d| d.sync_all()).map_err(io_err)?;
    }
    made
}

fn stored_seq(store: &dyn Store) -> Result<u64, JournalError> {
    match store.get(ks::JOURNAL_STATE, SEQ_KEY)? {
        None => Ok(0),
        Some(v) => <[u8; 8]>::try_from(v.as_slice())
            .map(u64::from_be_bytes)
            .map_err(|_| JournalError::Corrupt("the archive position in the database is damaged".into())),
    }
}

/// Applies to `store` the frames of `archive` after the position the store records, in order,
/// up to `until`, each as one batch (with its position). Aborted commits are skipped.  The
/// archive is read from the index mark before that position: it is never held whole.
pub fn apply_archive(store: &dyn Store, archive: &Archive, until: Until) -> Result<Applied, JournalError> {
    let base = stored_seq(store)?;
    if base < archive.base_seq() {
        return Err(JournalError::Corrupt(format!(
            "the archive continues from frame {} and the database stands at frame {}: the frames between are not in this archive",
            archive.base_seq(),
            base
        )));
    }
    let mut applied = Applied { batches: 0, last_seq: base };
    let key = archive.key.clone();
    let bind = archive.bind.clone();
    archive.walk(base + 1, &mut |seq, prev, sealed, aborted| {
        let (time_ms, kind) = open_frame(Layout::V3, &bind, &key, seq, prev, sealed)?;
        let past = match until {
            Until::End => false,
            Until::Seq(n) => seq > n,
            Until::Time(t) => time_ms > t,
        };
        if past {
            return Ok(false);
        }
        if let Kind::Commit(b) = kind {
            if !aborted.contains(&seq) {
                store.batch(with_seq(b, seq))?;
                applied.batches += 1;
                applied.last_seq = seq;
            }
        }
        Ok(true)
    })?;
    Ok(applied)
}

/// As `apply_archive`, for frames already in memory.
pub fn apply_frames(store: &dyn Store, frames: &[Frame], until: Until) -> Result<Applied, JournalError> {
    let base = stored_seq(store)?;
    let aborted: HashSet<u64> = frames.iter().filter_map(|f| if let Kind::Abort(n) = f.kind { Some(n) } else { None }).collect();
    let mut applied = Applied { batches: 0, last_seq: base };
    for f in frames {
        if f.seq <= base {
            continue;
        }
        let past = match until {
            Until::End => false,
            Until::Seq(n) => f.seq > n,
            Until::Time(t) => f.time_ms > t,
        };
        if past {
            break;
        }
        if let Kind::Commit(b) = &f.kind {
            if !aborted.contains(&f.seq) {
                store.batch(with_seq(b.clone(), f.seq))?;
                applied.batches += 1;
                applied.last_seq = f.seq;
            }
        }
    }
    Ok(applied)
}

/// Brings a database that stopped between archiving a batch and applying it up to date.
pub fn recover(store: &dyn Store, archive: &Archive) -> Result<Applied, JournalError> {
    apply_archive(store, archive, Until::End)
}

/// Rebuilds a database from a base copy: the copy at `base_copy` (a file of an earlier state,
/// opened with `key`) is brought forward in place by the archive's frames up to `until`.
///
/// The base copy must be in the CURRENT format.  The one a move keeps in `NAME.format1/` is a
/// format-1 file (it stands exactly where the archive that replaced the old one begins) and has
/// a different layout: it is refused here (`Error::OldFormat`), and `db::replay` moves a copy of
/// it to the current layout first (the same transform the move makes) and then calls this.
pub fn replay(base_copy: &Path, key: &SecretKey, archive_path: &Path, until: Until) -> Result<Applied, JournalError> {
    let archive = Archive::open_read_only(archive_path, key)?;
    let store = SqlStore::open(base_copy, Some(key))?;
    apply_archive(&store, &archive, until)
}
