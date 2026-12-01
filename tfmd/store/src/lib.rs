// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The narrow storage interface: keyspaces of byte keys and values, `get`, ordered `range`,
//! consistent snapshots and atomic batches. Two backends: `MemStore` (tests) and `SqlStore`
//! (one SQLCipher file). Nothing above this crate knows SQL exists.

mod ffi;
mod mem;
mod raw;
mod sql;

pub use mem::MemStore;
pub use raw::{Access, KeyspaceCount, RawFile, RawRow};
pub use sql::{engine_limits, BackupPin, EngineLimits, ReadOnlyStore, SqlStore};

/// The storage format this build writes and reads: `meta.format` of every data file.  A build
/// refuses a file whose format is newer (`Error::NewerFormat`) and does not open an older one
/// (`Error::OldFormat`: the move in `db::migrate` makes it current first).  Format 1 was the
/// layout before the storage step; 2 is the first moved layout (the machinery of the move, S1, and
/// the fixed keyspaces and `file/1`, S2, of `cleanroom/shared/storage-step-plan.md`); 3 is the layout
/// the backups are built on (backups stage 0: the key file version 2, `db_id` in every archive's header,
/// `IDEMPOTENCY` and `OPERATIONS` as keyspaces of their own).  A database moved to 3 is refused by every
/// older build.
pub const FORMAT: u32 = 3;
/// The newest storage format this build reads: 4 is a data file a key rotation rebuilt (`tfmd key rekey`, key-rotation-names.md section 15
/// "Older builds"): same layout as 3, but its encrypted values may be `e3` ones, so a build that knows only `e1` / `e2` refuses it
/// (`Error::NewerFormat`) instead of reading `e3` as plain text.  Nothing creates a database in format 4: only a rekey's swap makes one.
pub const FORMAT_ROTATED: u32 = 4;
/// The first storage format whose settings and state are as the moved layout keeps them (the move of
/// format 1 made it): a database in this format or a later one needs nothing of the system database's
/// holding record of its old switches.
pub const FORMAT_SETTINGS_MOVED: u32 = 2;

use std::fmt;
use std::time::Duration;

/// How long a snapshot may be read before it is refused (design 7a item 4): 5 minutes.
pub const DEFAULT_SNAPSHOT_LIMIT: Duration = Duration::from_secs(limits::SNAPSHOT_SECS);

/// A keyspace: one per tfmd file, one per index, plus the fixed ones in `ks`.
pub type Keyspace = u32;

pub mod ks;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NotFound,
    /// The database already exists (create) .
    Exists,
    /// The stored data failed its checks (a damaged page, a bad header).
    Corrupt(String),
    /// The file is encrypted and no key was given.
    KeyRequired,
    /// A key was given and it does not open the file (or the first page is damaged).
    WrongKey,
    Full,
    /// The snapshot is older than the store's snapshot limit; take a new one.
    SnapshotExpired,
    /// The file is in an older storage format than this build writes: it has to be moved first.
    OldFormat(u32),
    /// The file was written by a newer build than this one.
    NewerFormat(u32),
    /// A put into a fixed keyspace that is not a record of the kind it holds (`ks::check_batch`).
    KeyspaceRule(String),
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotFound => f.write_str("not found"),
            Error::Exists => f.write_str("already exists"),
            Error::Corrupt(m) => write!(f, "corrupt: {}", m),
            Error::KeyRequired => f.write_str("a database key is required"),
            // SQLCipher cannot tell a wrong key from a damaged first page, so the message says both;
            // whoever shows it names the file (data, audit journal or archive).
            Error::WrongKey => f.write_str("cannot be opened: the key is wrong or the file is damaged"),
            Error::Full => f.write_str("storage is full"),
            Error::SnapshotExpired => f.write_str("snapshot expired"),
            Error::OldFormat(n) => write!(f, "the file is in storage format {} and this build uses format {}: it has to be moved first (`tfmd db migrate`)", n, FORMAT),
            Error::NewerFormat(n) => write!(f, "the file is in storage format {}, newer than this build understands (format {}): use the build that made it", n, FORMAT),
            Error::KeyspaceRule(m) => write!(f, "keyspace rule: {}", m),
            Error::Io(m) => write!(f, "i/o error: {}", m),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Put { ks: Keyspace, key: Vec<u8>, value: Vec<u8> },
    Delete { ks: Keyspace, key: Vec<u8> },
}

/// Puts and deletes across any keyspaces, applied in order, atomically and durably or not at all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Batch {
    pub ops: Vec<Op>,
}

impl Batch {
    pub fn new() -> Batch {
        Batch::default()
    }
    pub fn put(&mut self, ks: Keyspace, key: &[u8], value: &[u8]) -> &mut Batch {
        self.ops.push(Op::Put { ks, key: key.to_vec(), value: value.to_vec() });
        self
    }
    pub fn delete(&mut self, ks: Keyspace, key: &[u8]) -> &mut Batch {
        self.ops.push(Op::Delete { ks, key: key.to_vec() });
        self
    }
    pub fn len(&self) -> usize {
        self.ops.len()
    }
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Forward,
    Reverse,
}

pub type Pair = (Vec<u8>, Vec<u8>);

/// A reader as a trait object.  `&dyn Store` and `&dyn Snapshot` cannot be turned into a
/// `&dyn Reader` without trait upcasting (stable only from Rust 1.86, and tfmd builds with 1.85):
/// a function that takes `&dyn Rd` is given a concrete reader, or a reference to one -
/// `&store.as_ref()` for a `&dyn Store` - which is a concrete (sized) reader itself.
pub trait Rd: Reader {}

impl<T: Reader> Rd for T {}

impl<T: Reader + ?Sized> Reader for &T {
    fn get(&self, ks: Keyspace, key: &[u8]) -> Result<Option<Vec<u8>>> {
        (**self).get(ks, key)
    }
    fn range(&self, ks: Keyspace, from: Option<&[u8]>, to: Option<&[u8]>, dir: Direction, limit: Option<usize>) -> Result<Vec<Pair>> {
        (**self).range(ks, from, to, dir, limit)
    }
}

/// Read access: to the latest committed state (a `Store`) or to one frozen view (a `Snapshot`).
pub trait Reader {
    fn get(&self, ks: Keyspace, key: &[u8]) -> Result<Option<Vec<u8>>>;
    /// Entries of `ks` with `from <= key < to` (a missing bound is open), in byte order of the
    /// key (reversed for `Reverse`), at most `limit` of them.
    fn range(
        &self,
        ks: Keyspace,
        from: Option<&[u8]>,
        to: Option<&[u8]>,
        dir: Direction,
        limit: Option<usize>,
    ) -> Result<Vec<Pair>>;
}

/// A frozen, consistent view: it never shows half a commit and never changes.
pub trait Snapshot: Reader + Send {}

pub trait Store: Reader + Send + Sync {
    /// Applies the batch atomically; returns when it is durable.
    fn batch(&self, batch: Batch) -> Result<()>;
    /// A frozen view. Reading it after the snapshot limit has passed gives `SnapshotExpired`.
    fn snapshot(&self) -> Result<Box<dyn Snapshot>>;
    /// The longest a snapshot taken from now on may be read (default `DEFAULT_SNAPSHOT_LIMIT`).
    fn set_snapshot_limit(&self, d: Duration);
}

/// A `Store` seen through its reading half only: reads and snapshots, and no way to write.
/// Everything above the journal and transaction layers (the API, the programs, the query
/// engine) holds a `ReadOnly`, never a `Store`: a durable write has to go through the one
/// commit path (`journal::Journals::commit`, reached as `db::Database::commit` or a `txn`
/// session), which the archive replays.  A call to `batch` from those layers does not compile:
/// this type has no such method (its methods are inherent, so no trait import brings one in)
/// and nothing returns the `Store` inside it.
pub struct ReadOnly(std::sync::Arc<dyn Store>);

impl ReadOnly {
    pub fn new(store: std::sync::Arc<dyn Store>) -> ReadOnly {
        ReadOnly(store)
    }

    /// A frozen view; see `Store::snapshot`.
    pub fn snapshot(&self) -> Result<Box<dyn Snapshot>> {
        self.0.snapshot()
    }

    /// See `Store::set_snapshot_limit`.
    pub fn set_snapshot_limit(&self, d: Duration) {
        self.0.set_snapshot_limit(d)
    }
}

impl Reader for ReadOnly {
    fn get(&self, ks: Keyspace, key: &[u8]) -> Result<Option<Vec<u8>>> {
        self.0.get(ks, key)
    }
    fn range(&self, ks: Keyspace, from: Option<&[u8]>, to: Option<&[u8]>, dir: Direction, limit: Option<usize>) -> Result<Vec<Pair>> {
        self.0.range(ks, from, to, dir, limit)
    }
}

/// The smallest key greater than every key that starts with `prefix`; None if there is none
/// (all bytes 0xFF or empty prefix).
pub fn prefix_end(prefix: &[u8]) -> Option<Vec<u8>> {
    let mut v = prefix.to_vec();
    while let Some(last) = v.pop() {
        if last != 0xFF {
            v.push(last + 1);
            return Some(v);
        }
    }
    None
}
