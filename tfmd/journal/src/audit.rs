// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The audit journal: its own SQLCipher file (`<database>.audit`), append-only through this
//! API, every entry carrying the BLAKE2b hash of the one before it. `verify` recomputes the
//! chain; an entry that was edited, removed or moved is found, and so is a cut-off tail (the
//! head record keeps the count and the last hash).

use crate::codec::{Reader, Writer};
use crate::JournalError;
use crypto::SecretKey;
use std::path::Path;
use std::sync::{Arc, Mutex};
use store::{Batch, Direction, Keyspace, SqlStore, Store};

const ENTRIES: Keyspace = 16;
/// The keyspace of the audit file that holds the entries (one row per entry): what a reader of
/// the raw file counts to know how many there are.
pub const ENTRIES_KS: Keyspace = ENTRIES;
const HEAD_KS: Keyspace = 17;
const HEAD_KEY: &[u8] = b"head";
/// The version of an entry's body.  2 is what storage format 2 writes: the file number is a format-2
/// keyspace and the before / after bodies hold version-2 sealed fields.  A body of version 1 (an
/// entry made before the move) is read as it is - its file is a format-1 keyspace number and its
/// sealed fields are format-1 ones.  The version is read with `entries_versioned`; the database's
/// move record (`db::MoveRecord`) maps the old file numbers to files and holds a read-only opener of
/// the old sealed values, but the audit listing never shows an encrypted field in clear: it masks it,
/// as it does for every entry.
const BODY_VERSION: u8 = 2;
/// The oldest version `decode` reads.
const OLDEST_BODY_VERSION: u8 = 1;
const PAGE: usize = 500;

/// What happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Read,
    Write,
    Delete,
    Lock,
    SignIn,
    PermissionChange,
    KeyEvent,
    /// A commit's archive frame number and hash (`after`: 8 bytes, then 32).
    Anchor,
}

impl Action {
    fn code(self) -> u8 {
        match self {
            Action::Read => 1,
            Action::Write => 2,
            Action::Delete => 3,
            Action::Lock => 4,
            Action::SignIn => 5,
            Action::PermissionChange => 6,
            Action::KeyEvent => 7,
            Action::Anchor => 8,
        }
    }
    fn from_code(c: u8) -> Option<Action> {
        Some(match c {
            1 => Action::Read,
            2 => Action::Write,
            3 => Action::Delete,
            4 => Action::Lock,
            5 => Action::SignIn,
            6 => Action::PermissionChange,
            7 => Action::KeyEvent,
            8 => Action::Anchor,
            _ => return None,
        })
    }
    /// The lower-case word shown to people.
    pub fn name(self) -> &'static str {
        match self {
            Action::Read => "read",
            Action::Write => "write",
            Action::Delete => "delete",
            Action::Lock => "lock",
            Action::SignIn => "sign-in",
            Action::PermissionChange => "permission change",
            Action::KeyEvent => "key event",
            Action::Anchor => "anchor",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Denied,
    Failed,
}

impl Outcome {
    fn code(self) -> u8 {
        match self {
            Outcome::Success => 1,
            Outcome::Denied => 2,
            Outcome::Failed => 3,
        }
    }
    fn from_code(c: u8) -> Option<Outcome> {
        Some(match c {
            1 => Outcome::Success,
            2 => Outcome::Denied,
            3 => Outcome::Failed,
            _ => return None,
        })
    }
}

/// One audit entry. `before` and `after` are the stored bytes of a changed record, so fields
/// the record layer encrypted stay encrypted here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// UTC, milliseconds since the Unix epoch.
    pub time_ms: u64,
    pub session: u64,
    /// The user, API token or AI agent.
    pub actor: String,
    pub client: String,
    pub database: String,
    /// The file (keyspace); 0 when the event concerns no file.
    pub file: u32,
    pub record_id: Vec<u8>,
    /// The numbers (1-based) of the fields that changed or were read; empty when none apply.
    pub fields: Vec<u32>,
    pub action: Action,
    pub outcome: Outcome,
    pub before: Option<Vec<u8>>,
    pub after: Option<Vec<u8>>,
}

/// The current time as the journals write it.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

/// The field numbers (1-based) at which two versions of a record's data differ; fields are
/// separated by byte 0x1D. A missing side counts as having no fields.
pub fn changed_fields(old: Option<&[u8]>, new: Option<&[u8]>) -> Vec<u32> {
    let split = |d: Option<&[u8]>| -> Vec<Vec<u8>> {
        d.map(|d| d.split(|&b| b == 0x1D).map(<[u8]>::to_vec).collect()).unwrap_or_default()
    };
    let (o, n) = (split(old), split(new));
    let mut out = Vec::new();
    for i in 0..o.len().max(n.len()) {
        if o.get(i) != n.get(i) {
            out.push(i as u32 + 1);
        }
    }
    out
}

impl Entry {
    fn encode(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.u8(BODY_VERSION);
        w.u64(self.time_ms);
        w.u64(self.session);
        w.bytes(self.actor.as_bytes());
        w.bytes(self.client.as_bytes());
        w.bytes(self.database.as_bytes());
        w.u32(self.file);
        w.bytes(&self.record_id);
        w.u32(self.fields.len() as u32);
        for f in &self.fields {
            w.u32(*f);
        }
        w.u8(self.action.code());
        w.u8(self.outcome.code());
        w.opt(self.before.as_deref());
        w.opt(self.after.as_deref());
        w.0
    }

    fn decode(b: &[u8]) -> Option<Entry> {
        let mut r = Reader::new(b);
        if !(OLDEST_BODY_VERSION..=BODY_VERSION).contains(&r.u8()?) {
            return None;
        }
        let time_ms = r.u64()?;
        let session = r.u64()?;
        let text = |b: &[u8]| String::from_utf8(b.to_vec()).ok();
        let actor = text(r.bytes()?)?;
        let client = text(r.bytes()?)?;
        let database = text(r.bytes()?)?;
        let file = r.u32()?;
        let record_id = r.bytes()?.to_vec();
        let n = r.u32()? as usize;
        let mut fields = Vec::new();
        for _ in 0..n {
            fields.push(r.u32()?);
        }
        let action = Action::from_code(r.u8()?)?;
        let outcome = Outcome::from_code(r.u8()?)?;
        let before = r.opt()?.map(<[u8]>::to_vec);
        let after = r.opt()?.map(<[u8]>::to_vec);
        if !r.done() {
            return None;
        }
        Some(Entry { time_ms, session, actor, client, database, file, record_id, fields, action, outcome, before, after })
    }
}

/// The key of the audit file, derived from the database key so the two files do not share one.
pub fn file_key(db_key: &SecretKey) -> SecretKey {
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    let v = crypto::blake2b(Some(db_key.as_bytes()), b"tfmd audit file key v1", 32).expect("fixed valid lengths");
    SecretKey::from_slice(&v).expect("32 bytes")
}

fn genesis() -> [u8; 32] {
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    crypto::hash(b"tfmd audit genesis v1")
}

fn chain_hash(prev: &[u8; 32], seq: u64, body: &[u8]) -> [u8; 32] {
    let mut d = Vec::with_capacity(40 + body.len());
    d.extend_from_slice(prev);
    d.extend_from_slice(&seq.to_be_bytes());
    d.extend_from_slice(body);
    crypto::hash(&d)
}

#[derive(Clone, Copy)]
struct Head {
    seq: u64,
    hash: [u8; 32],
}

fn head_value(h: &Head) -> Vec<u8> {
    let mut v = h.seq.to_be_bytes().to_vec();
    v.extend_from_slice(&h.hash);
    v
}

fn parse_head(v: &[u8]) -> Option<Head> {
    let mut r = Reader::new(v);
    let seq = r.u64()?;
    let hash = r.array32()?;
    r.done().then_some(Head { seq, hash })
}

/// What a successful `verify` found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    pub entries: u64,
    /// The hash of the last entry: a value an operator can note down elsewhere.
    pub head: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyError {
    Store(store::Error),
    /// The chain is broken at entry `seq` (0: at the end or in the head record).
    Broken { seq: u64, detail: String },
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VerifyError::Store(e) => write!(f, "{}", e),
            VerifyError::Broken { seq: 0, detail } => write!(f, "audit journal broken: {}", detail),
            VerifyError::Broken { seq, detail } => write!(f, "audit journal broken at entry {}: {}", seq, detail),
        }
    }
}

impl std::error::Error for VerifyError {}

/// Rewrites an entry before it is stored (the system database uses it to keep credentials out).
pub type Redactor = Box<dyn Fn(Entry) -> Entry + Send + Sync>;

pub struct AuditJournal {
    store: Arc<dyn Store>,
    /// The same store as a file, when it is one (a backup copies the file as it was at one moment).
    file: Option<Arc<SqlStore>>,
    head: Mutex<Head>,
    redactor: std::sync::OnceLock<Redactor>,
}

/// The audit journal as a backup pinned it: how many entries it held, the hash of the last, and the file as it
/// was at that moment.
pub struct AuditPin {
    pub entries: u64,
    pub head: [u8; 32],
    pub file: store::BackupPin,
}

impl AuditJournal {
    /// A new audit file at `path`, encrypted under the key derived from `db_key`.
    pub fn create(path: &Path, db_key: &SecretKey) -> Result<AuditJournal, JournalError> {
        let s = Arc::new(SqlStore::create(path, &file_key(db_key))?);
        AuditJournal::with_stores(s.clone(), Some(s))
    }

    pub fn open(path: &Path, db_key: &SecretKey) -> Result<AuditJournal, JournalError> {
        // Format 1 or 2: the audit journal's layout did not change with the data file's, so a
        // journal carried over by the move keeps working whichever it declares.
        let s = Arc::new(SqlStore::open_accepting(path, Some(&file_key(db_key)), 1)?);
        AuditJournal::with_stores(s.clone(), Some(s))
    }

    /// An audit journal over any store (the tests use an in-memory one).
    pub fn with_store(store: Arc<dyn Store>) -> Result<AuditJournal, JournalError> {
        AuditJournal::with_stores(store, None)
    }

    fn with_stores(store: Arc<dyn Store>, file: Option<Arc<SqlStore>>) -> Result<AuditJournal, JournalError> {
        let head = match store.get(HEAD_KS, HEAD_KEY)? {
            None => Head { seq: 0, hash: genesis() },
            Some(v) => parse_head(&v).ok_or_else(|| JournalError::Corrupt("the audit head record is damaged".into()))?,
        };
        Ok(AuditJournal { store, file, head: Mutex::new(head), redactor: std::sync::OnceLock::new() })
    }

    /// The journal as it is at this moment, for a backup: no entry is appended while the pin is taken, so the
    /// count, the head and the file are one moment.  An error for a journal that is not a file.
    pub fn backup_pin(&self) -> Result<AuditPin, JournalError> {
        let g = self.head.lock().unwrap_or_else(|e| e.into_inner());
        let f = self.file.as_ref().ok_or_else(|| JournalError::Io("this audit journal is not a file".into()))?;
        let file = f.backup_pin()?;
        Ok(AuditPin { entries: g.seq, head: g.hash, file })
    }

    /// Closes every connection of the audit file and refuses every later use of it (a key rotation's swap puts another file under
    /// the name: a connection of the old file that closed late would delete the write-ahead log of the NEW one).  True when none
    /// is left within `wait`; true for a journal that is not a file.
    pub fn close_for_replacement(&self, wait: std::time::Duration) -> bool {
        match &self.file {
            Some(f) => f.close_for_replacement(wait),
            None => true,
        }
    }

    /// From now on every entry passes through `f` before it is stored and chained, whichever
    /// way it arrives (a commit, a security event, a direct append). Set once; a second call is
    /// ignored.
    pub fn set_redactor(&self, f: Redactor) {
        let _ = self.redactor.set(f);
    }

    /// Appends the entries, in order, as one atomic batch; returns the number of the last one.
    /// An error means none was written: the caller must fail the operation it was recording.
    pub fn append(&self, entries: &[Entry]) -> Result<u64, JournalError> {
        let mut g = self.head.lock().unwrap_or_else(|e| e.into_inner());
        if entries.is_empty() {
            return Ok(g.seq);
        }
        let mut next = *g;
        let mut batch = Batch::new();
        for e in entries {
            let body = match self.redactor.get() {
                Some(f) => f(e.clone()).encode(),
                None => e.encode(),
            };
            next.seq += 1;
            let hash = chain_hash(&next.hash, next.seq, &body);
            let mut v = Vec::with_capacity(64 + body.len());
            v.extend_from_slice(&next.hash);
            v.extend_from_slice(&hash);
            v.extend_from_slice(&body);
            batch.put(ENTRIES, &next.seq.to_be_bytes(), &v);
            next.hash = hash;
        }
        batch.put(HEAD_KS, HEAD_KEY, &head_value(&next));
        self.store.batch(batch)?;
        *g = next;
        Ok(next.seq)
    }

    /// The entry that anchors an archive frame: `record_id` is `archive`, `after` the frame
    /// number (8 bytes, big-endian) and the frame's hash (32 bytes).
    pub fn anchor_entry(template: &Entry, frame: u64, hash: &[u8; 32]) -> Entry {
        let mut after = frame.to_be_bytes().to_vec();
        after.extend_from_slice(hash);
        Entry {
            time_ms: now_ms(),
            file: 0,
            record_id: b"archive".to_vec(),
            fields: Vec::new(),
            action: Action::Anchor,
            outcome: Outcome::Success,
            before: None,
            after: Some(after),
            ..template.clone()
        }
    }

    /// The last archive anchor in the journal: (frame number, frame hash).
    pub fn last_anchor(&self) -> Result<Option<(u64, [u8; 32])>, JournalError> {
        let mut to: Option<Vec<u8>> = None;
        loop {
            let rows = self.store.range(ENTRIES, None, to.as_deref(), Direction::Reverse, Some(PAGE))?;
            for (_, v) in &rows {
                let body = v.get(64..).ok_or_else(|| JournalError::Corrupt("short entry".into()))?;
                let e = Entry::decode(body).ok_or_else(|| JournalError::Corrupt("undecodable entry".into()))?;
                if e.action == Action::Anchor {
                    let a = e.after.unwrap_or_default();
                    if a.len() != 40 {
                        return Err(JournalError::Corrupt("an anchor entry is malformed".into()));
                    }
                    let n = u64::from_be_bytes(a[..8].try_into().expect("8 bytes"));
                    let h: [u8; 32] = a[8..].try_into().expect("32 bytes");
                    return Ok(Some((n, h)));
                }
            }
            if rows.len() < PAGE {
                return Ok(None);
            }
            to = Some(rows[rows.len() - 1].0.clone());
        }
    }

    /// The count and the hash of the last entry, without recomputing the chain (what the
    /// server publishes outside the file set, storage design 7a.6).
    pub fn head(&self) -> (u64, [u8; 32]) {
        let g = self.head.lock().unwrap_or_else(|e| e.into_inner());
        (g.seq, g.hash)
    }

    /// The number of entries written so far.
    pub fn count(&self) -> u64 {
        self.head.lock().unwrap_or_else(|e| e.into_inner()).seq
    }

    /// Entries after number `after` (0 for all), at most `limit`, with their numbers.
    pub fn entries(&self, after: u64, limit: usize) -> Result<Vec<(u64, Entry)>, JournalError> {
        let from = (after + 1).to_be_bytes();
        let rows = self.store.range(ENTRIES, Some(&from), None, Direction::Forward, Some(limit))?;
        let mut out = Vec::with_capacity(rows.len());
        for (k, v) in rows {
            let seq = u64::from_be_bytes(k.as_slice().try_into().map_err(|_| JournalError::Corrupt("bad entry key".into()))?);
            let body = v.get(64..).ok_or_else(|| JournalError::Corrupt("short entry".into()))?;
            let e = Entry::decode(body).ok_or_else(|| JournalError::Corrupt("undecodable entry".into()))?;
            out.push((seq, e));
        }
        Ok(out)
    }

    /// As `entries`, with the version of each entry's body (1: made before the move to storage format 2,
    /// its file is a format-1 keyspace number and its sealed fields are format-1 ones; 2: from the move on).
    pub fn entries_versioned(&self, after: u64, limit: usize) -> Result<Vec<(u64, u8, Entry)>, JournalError> {
        let from = (after + 1).to_be_bytes();
        let rows = self.store.range(ENTRIES, Some(&from), None, Direction::Forward, Some(limit))?;
        let mut out = Vec::with_capacity(rows.len());
        for (k, v) in rows {
            let seq = u64::from_be_bytes(k.as_slice().try_into().map_err(|_| JournalError::Corrupt("bad entry key".into()))?);
            let body = v.get(64..).ok_or_else(|| JournalError::Corrupt("short entry".into()))?;
            let version = *body.first().ok_or_else(|| JournalError::Corrupt("empty entry".into()))?;
            let e = Entry::decode(body).ok_or_else(|| JournalError::Corrupt("undecodable entry".into()))?;
            out.push((seq, version, e));
        }
        Ok(out)
    }

    /// Recomputes the whole chain from the first entry, and checks the head record.
    pub fn verify(&self) -> Result<Verified, VerifyError> {
        let broken = |seq: u64, d: &str| VerifyError::Broken { seq, detail: d.to_string() };
        let mut prev = genesis();
        let mut expect: u64 = 1;
        let mut from: Option<Vec<u8>> = None;
        loop {
            let rows = self
                .store
                .range(ENTRIES, from.as_deref(), None, Direction::Forward, Some(PAGE))
                .map_err(VerifyError::Store)?;
            let n = rows.len();
            for (k, v) in &rows {
                let seq = match <[u8; 8]>::try_from(k.as_slice()) {
                    Ok(a) => u64::from_be_bytes(a),
                    Err(_) => return Err(broken(expect, "an entry has a key of the wrong size")),
                };
                if seq != expect {
                    return Err(if seq > expect {
                        broken(expect, "the entry is missing (removed)")
                    } else {
                        broken(seq, "an entry is out of place")
                    });
                }
                if v.len() < 64 {
                    return Err(broken(seq, "the entry is too short"));
                }
                let (stored_prev, rest) = v.split_at(32);
                let (stored_hash, body) = rest.split_at(32);
                if stored_prev != prev {
                    return Err(broken(seq, "the entry does not follow the one before it (moved, or the one before was changed)"));
                }
                let h = chain_hash(&prev, seq, body);
                if stored_hash != h {
                    return Err(broken(seq, "the entry was edited (its hash does not match)"));
                }
                if Entry::decode(body).is_none() {
                    return Err(broken(seq, "the entry cannot be read"));
                }
                prev = h;
                expect += 1;
            }
            if n < PAGE {
                break;
            }
            let mut next = rows[n - 1].0.clone();
            next.push(0);
            from = Some(next);
        }
        let entries = expect - 1;
        match self.store.get(HEAD_KS, HEAD_KEY).map_err(VerifyError::Store)? {
            None if entries == 0 => {}
            None => return Err(broken(0, "the head record is missing")),
            Some(v) => match parse_head(&v) {
                Some(h) if h.seq == entries && h.hash == prev => {}
                Some(h) if h.seq > entries => return Err(broken(0, "entries were removed from the end")),
                _ => return Err(broken(0, "the head record does not match the entries")),
            },
        }
        Ok(Verified { entries, head: prev })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_fields_lists_numbers() {
        assert_eq!(changed_fields(Some(b"a\x1db\x1dc"), Some(b"a\x1dB\x1dc")), vec![2]);
        assert_eq!(changed_fields(None, Some(b"a\x1db")), vec![1, 2]);
        assert_eq!(changed_fields(Some(b"a\x1db"), None), vec![1, 2]);
        assert_eq!(changed_fields(Some(b"a"), Some(b"a\x1d")), vec![2]);
        assert!(changed_fields(Some(b"x"), Some(b"x")).is_empty());
    }

    #[test]
    fn an_entry_survives_its_encoding() {
        let e = Entry {
            time_ms: 1,
            session: 2,
            actor: "ann".into(),
            client: "10.0.0.1".into(),
            database: "db".into(),
            file: 16,
            record_id: vec![0, 1, 2],
            fields: vec![1, 3],
            action: Action::Write,
            outcome: Outcome::Success,
            before: None,
            after: Some(vec![9; 5]),
        };
        assert_eq!(Entry::decode(&e.encode()), Some(e));
        assert_eq!(Entry::decode(b"\x01"), None);
    }
}
