// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The SQLCipher backend: one encrypted file, tables `kv` and `meta` (WITHOUT ROWID), WAL,
//! synchronous FULL, one writer thread applying batches in order, pooled reader connections
//! that serve snapshots.

use crate::ffi::{self, Conn, Raw};
use crate::{Batch, Direction, Error, Keyspace, Op, Pair, Reader, Result, Snapshot, Store};
use crypto::SecretKey;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// `meta.format` of a file this build makes (`crate::FORMAT` as text).
const FORMAT_VERSION: &str = "3";
// historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
const CHECK_VALUE: &[u8] = b"tfmd-store";
const MAX_IDLE_READERS: usize = 8;
const BUSY_MS: i32 = (limits::BUSY_WAIT_SECS * 1000) as i32;

/// What the linked storage engine says of its own limits: read from an empty in-memory database, so a test
/// can hold the limits registry (`limits::ENGINE_*`) to the library WebMV was built against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineLimits {
    /// `SQLITE_LIMIT_LENGTH`: the largest string or blob.
    pub max_value_bytes: u64,
    /// `PRAGMA page_size` of a new database.
    pub page_bytes: u64,
    /// `PRAGMA max_page_count`.
    pub max_pages: u64,
}

/// Reads the engine's limits (a connection to `:memory:`, nothing written to disk).
pub fn engine_limits() -> Result<EngineLimits> {
    let c = Conn::open_mode(Path::new(":memory:"), ffi::Mode::Create).map_err(|r| map_raw(&r, false, true))?;
    let m = |r: Raw| map_raw(&r, false, true);
    let num = |sql: &str| -> Result<u64> { c.rows_text(sql).map_err(m)?.first().and_then(|t| t.parse().ok()).ok_or_else(|| Error::Io(format!("{} gave no number", sql))) };
    Ok(EngineLimits { max_value_bytes: c.limit(0) as u64, page_bytes: num("PRAGMA page_size")?, max_pages: num("PRAGMA max_page_count")? })
}

struct Shared {
    path: PathBuf,
    key: Option<SecretKey>,
    pool: Mutex<Vec<Conn>>,
    /// Set by `SqlStore::close_for_replacement`: no connection is made or lent any more (a restore's swap put other
    /// files at this path, and a late close of a connection of the old file must not meet the new one's).
    closed: AtomicBool,
    /// How many connections are lent out now (a read in progress).
    leased: AtomicUsize,
    /// The snapshot limit in milliseconds, applied to snapshots taken from now on.
    limit_ms: AtomicU64,
    /// Open snapshots, so expired ones can be ended even if nobody reads them again.
    snapshots: Mutex<Vec<Weak<SnapState>>>,
}

/// One snapshot: its read connection (None once ended) and when it must stop being read.
struct SnapState {
    conn: Mutex<Option<Conn>>,
    started: Instant,
    limit: Duration,
}

struct Job {
    batch: Batch,
    reply: Sender<Result<()>>,
}

pub struct SqlStore {
    shared: Arc<Shared>,
    tx: Mutex<Option<Sender<Job>>>,
    writer: Mutex<Option<JoinHandle<()>>>,
}

pub(crate) fn map_raw(r: &Raw, have_key: bool, opening: bool) -> Error {
    match r.code {
        ffi::NOTADB if opening => {
            if have_key {
                Error::WrongKey
            } else {
                Error::KeyRequired
            }
        }
        // SQLCipher reports a page whose authentication check fails as a plain SQL error
        // (code 1); the statements this crate runs are fixed, so on a read it means damage.
        ffi::NOTADB | ffi::CORRUPT | ffi::GENERIC => Error::Corrupt(r.msg.clone()),
        ffi::FULL => Error::Full,
        ffi::CANTOPEN => Error::NotFound,
        _ => Error::Io(r.msg.clone()),
    }
}

/// Opens one connection, applies the key and the per-connection pragmas, and proves the key
/// by reading the schema. `create` makes the file if absent.
fn connect(path: &Path, key: Option<&SecretKey>, create: bool) -> Result<Conn> {
    connect_mode(path, key, if create { ffi::Mode::Create } else { ffi::Mode::ReadWrite })
}

pub(crate) fn connect_mode(path: &Path, key: Option<&SecretKey>, mode: ffi::Mode) -> Result<Conn> {
    let have_key = key.is_some();
    let c = Conn::open_mode(path, mode).map_err(|e| map_raw(&e, have_key, true))?;
    let e = |r: Raw| map_raw(&r, have_key, true);
    // SQLCipher's own log lines (a damaged page, a refused memory lock) go to standard error
    // from inside the library; the same facts reach the caller as typed errors, so the log is off.
    c.rows_text("PRAGMA cipher_log_level = NONE").map_err(e)?;
    c.exec("PRAGMA cipher_memory_security = ON").map_err(e)?;
    if let Some(k) = key {
        let mut text = Vec::with_capacity(67);
        text.extend_from_slice(b"x'");
        text.extend_from_slice(crypto::to_hex(k.as_bytes()).as_bytes());
        text.push(b'\'');
        let r = c.key(&text);
        crypto::wipe(&mut text);
        r.map_err(e)?;
    }
    c.busy_timeout(BUSY_MS);
    c.exec("PRAGMA synchronous = FULL").map_err(e)?;
    c.exec("PRAGMA foreign_keys = OFF").map_err(e)?;
    // Proves the key: the first page is read and its HMAC checked.
    c.rows_text("SELECT name FROM sqlite_master").map_err(e)?;
    Ok(c)
}

fn run_get(c: &Conn, ks: Keyspace, key: &[u8]) -> Result<Option<Vec<u8>>> {
    c.get_cached(ks as i64, key).map_err(|r| map_raw(&r, true, false))
}

pub(crate) fn run_range(
    c: &Conn,
    ks: Keyspace,
    from: Option<&[u8]>,
    to: Option<&[u8]>,
    dir: Direction,
    limit: Option<usize>,
) -> Result<Vec<Pair>> {
    let m = |r: Raw| map_raw(&r, true, false);
    let mut sql = String::from("SELECT k, v FROM kv WHERE ks = ?1");
    let mut n = 2;
    let mut from_idx = 0;
    let mut to_idx = 0;
    if from.is_some() {
        sql.push_str(&format!(" AND k >= ?{}", n));
        from_idx = n;
        n += 1;
    }
    if to.is_some() {
        sql.push_str(&format!(" AND k < ?{}", n));
        to_idx = n;
        n += 1;
    }
    sql.push_str(match dir {
        Direction::Forward => " ORDER BY k ASC",
        Direction::Reverse => " ORDER BY k DESC",
    });
    if limit.is_some() {
        sql.push_str(&format!(" LIMIT ?{}", n));
    }
    let mut s = c.prepare(&sql).map_err(m)?;
    s.bind_i64(1, ks as i64).map_err(m)?;
    if let Some(f) = from {
        s.bind_blob(from_idx, f).map_err(m)?;
    }
    if let Some(t) = to {
        s.bind_blob(to_idx, t).map_err(m)?;
    }
    if let Some(l) = limit {
        s.bind_i64(n, l.min(i64::MAX as usize) as i64).map_err(m)?;
    }
    let mut out = Vec::new();
    while s.step().map_err(m)? {
        out.push((s.column_blob(0), s.column_blob(1)));
    }
    Ok(out)
}

/// A connection lent out by `Shared::take`: it is counted while it is out, and a restore's swap waits for the count to
/// reach 0 before it puts other files where the old ones were.
struct Lease<'a> {
    shared: &'a Shared,
    conn: Option<Conn>,
}

impl std::ops::Deref for Lease<'_> {
    type Target = Conn;
    fn deref(&self) -> &Conn {
        self.conn.as_ref().expect("a lease holds its connection until it is given back")
    }
}

impl Lease<'_> {
    /// The connection itself (a snapshot keeps it beyond the lease).
    fn into_conn(mut self) -> Conn {
        self.conn.take().expect("a lease holds its connection until it is given back")
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        // the connection (when it was not given back) closes here, before the count falls
        self.conn.take();
        self.shared.leased.fetch_sub(1, Ordering::SeqCst);
    }
}

fn replaced_error() -> Error {
    Error::Io("this database's files were replaced by a restore: the handle is closed, open the database again".into())
}

impl Shared {
    fn take(&self) -> Result<Lease<'_>> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(replaced_error());
        }
        self.leased.fetch_add(1, Ordering::SeqCst);
        let conn = match self.pool.lock().unwrap_or_else(|e| e.into_inner()).pop() {
            Some(c) => Ok(c),
            None => connect(&self.path, self.key.as_ref(), false),
        };
        match conn {
            Ok(conn) => Ok(Lease { shared: self, conn: Some(conn) }),
            Err(e) => {
                self.leased.fetch_sub(1, Ordering::SeqCst);
                Err(e)
            }
        }
    }

    fn give(&self, mut lease: Lease<'_>) {
        if let Some(c) = lease.conn.take() {
            self.give_conn(c);
        }
    }

    fn give_conn(&self, c: Conn) {
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        let mut p = self.pool.lock().unwrap_or_else(|e| e.into_inner());
        if p.len() < MAX_IDLE_READERS {
            p.push(c);
        }
    }

    /// Ends the read transaction of every open snapshot and closes its connection (a restore's swap).
    fn end_all(&self) {
        let live: Vec<Arc<SnapState>> = {
            let mut g = self.snapshots.lock().unwrap_or_else(|e| e.into_inner());
            g.retain(|w| w.strong_count() > 0);
            g.iter().filter_map(Weak::upgrade).collect()
        };
        for st in live {
            let taken = st.conn.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(c) = taken {
                let _ = c.exec("COMMIT");
            }
        }
    }

    /// Ends the read transaction of every snapshot past its limit, so the write-ahead log can
    /// be checkpointed past it; a later read of such a snapshot gives `SnapshotExpired`.
    fn reap(&self) {
        let live: Vec<Arc<SnapState>> = {
            let mut g = self.snapshots.lock().unwrap_or_else(|e| e.into_inner());
            g.retain(|w| w.strong_count() > 0);
            g.iter().filter_map(Weak::upgrade).collect()
        };
        for st in live {
            if st.started.elapsed() > st.limit {
                self.end(&st);
            }
        }
    }

    /// Ends one snapshot's read transaction and returns its connection to the pool.
    fn end(&self, st: &SnapState) {
        let taken = st.conn.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(c) = taken {
            // A connection that cannot end its transaction cleanly is discarded, not reused.
            if c.exec("COMMIT").is_ok() {
                self.give_conn(c);
            }
        }
    }
}

fn writer_loop(conn: Conn, rx: std::sync::mpsc::Receiver<Job>) {
    let m = |r: Raw| map_raw(&r, true, false);
    for job in rx {
        let res = apply(&conn, &job.batch).map_err(m);
        if res.is_err() {
            let _ = conn.exec("ROLLBACK");
        }
        let _ = job.reply.send(res);
    }
}

fn apply(conn: &Conn, batch: &Batch) -> std::result::Result<(), Raw> {
    conn.exec("BEGIN IMMEDIATE")?;
    {
        let mut put = conn.prepare("INSERT OR REPLACE INTO kv (ks, k, v) VALUES (?1, ?2, ?3)")?;
        let mut del = conn.prepare("DELETE FROM kv WHERE ks = ?1 AND k = ?2")?;
        for op in &batch.ops {
            match op {
                Op::Put { ks, key, value } => {
                    put.bind_i64(1, *ks as i64)?;
                    put.bind_blob(2, key)?;
                    put.bind_blob(3, value)?;
                    put.step()?;
                    put.reset();
                }
                Op::Delete { ks, key } => {
                    del.bind_i64(1, *ks as i64)?;
                    del.bind_blob(2, key)?;
                    del.step()?;
                    del.reset();
                }
            }
        }
    }
    conn.exec("COMMIT")
}

impl SqlStore {
    /// Creates a new database file with this key; `Exists` if the path is taken.
    pub fn create(path: &Path, key: &SecretKey) -> Result<SqlStore> {
        if path.exists() {
            return Err(Error::Exists);
        }
        Self::create_in(path, key)
    }

    /// As `create`, but the (empty) file is made here with `O_CREAT | O_EXCL` and mode 0600, so a
    /// link planted at the path is refused, never followed (the move's new files).
    pub fn create_exclusive(path: &Path, key: &SecretKey) -> Result<SqlStore> {
        use std::os::unix::fs::OpenOptionsExt;
        match std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(Error::Exists),
            Err(e) => return Err(Error::Io(format!("{}: {}", path.display(), e))),
        }
        Self::create_in(path, key)
    }

    fn create_in(path: &Path, key: &SecretKey) -> Result<SqlStore> {
        let c = connect(path, Some(key), true)?;
        let m = |r: Raw| map_raw(&r, true, false);
        c.rows_text("PRAGMA journal_mode = WAL").map_err(m)?;
        c.exec("BEGIN IMMEDIATE").map_err(m)?;
        c.exec("CREATE TABLE kv (ks INTEGER NOT NULL, k BLOB NOT NULL, v BLOB NOT NULL, PRIMARY KEY (ks, k)) WITHOUT ROWID")
            .map_err(m)?;
        c.exec("CREATE TABLE meta (name TEXT NOT NULL PRIMARY KEY, value BLOB NOT NULL) WITHOUT ROWID")
            .map_err(m)?;
        {
            let mut s = c.prepare("INSERT INTO meta (name, value) VALUES (?1, ?2)").map_err(m)?;
            let created = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
                .to_string();
            for (n, v) in [
                ("format", FORMAT_VERSION.as_bytes()),
                ("created", created.as_bytes()),
                ("check", CHECK_VALUE),
            ] {
                s.bind_blob(1, n.as_bytes()).map_err(m)?;
                s.bind_blob(2, v).map_err(m)?;
                s.step().map_err(m)?;
                s.reset();
            }
        }
        c.exec("COMMIT").map_err(m)?;
        Self::start(path, Some(key), c)
    }

    /// Opens an existing database. With `key` None the file is tried as it is: an encrypted
    /// file then gives `KeyRequired`; a wrong key gives `WrongKey`.  A file in an older storage
    /// format gives `OldFormat` and one in a newer format `NewerFormat`; nothing is written to
    /// either (the format is read before anything else is done to the file).
    pub fn open(path: &Path, key: Option<&SecretKey>) -> Result<SqlStore> {
        Self::open_accepting(path, key, crate::FORMAT)
    }

    /// As `open`, but a file of any format from `oldest` up to this build's is accepted and left
    /// as it is.  The audit journal uses it: its layout did not change with the data file's.
    pub fn open_accepting(path: &Path, key: Option<&SecretKey>, oldest: u32) -> Result<SqlStore> {
        if !path.exists() {
            return Err(Error::NotFound);
        }
        let c = connect(path, key, false)?;
        let m = |r: Raw| map_raw(&r, key.is_some(), false);
        check_format(&c, oldest)?;
        c.rows_text("PRAGMA journal_mode = WAL").map_err(m)?;
        Self::start(path, key, c)
    }

    fn start(path: &Path, key: Option<&SecretKey>, writer_conn: Conn) -> Result<SqlStore> {
        let shared = Arc::new(Shared {
            path: path.to_path_buf(),
            key: key.cloned(),
            pool: Mutex::new(Vec::new()),
            closed: AtomicBool::new(false),
            leased: AtomicUsize::new(0),
            limit_ms: AtomicU64::new(crate::DEFAULT_SNAPSHOT_LIMIT.as_millis() as u64),
            snapshots: Mutex::new(Vec::new()),
        });
        let (tx, rx) = channel::<Job>();
        let h = std::thread::Builder::new()
            .name("wmv-store-writer".into())
            .spawn(move || writer_loop(writer_conn, rx))
            .map_err(|e| Error::Io(e.to_string()))?;
        Ok(SqlStore { shared, tx: Mutex::new(Some(tx)), writer: Mutex::new(Some(h)) })
    }

    /// Runs SQLCipher's page check and SQLite's structure check. Returns the problems found;
    /// empty means both passed.
    pub fn integrity_problems(&self) -> Result<Vec<String>> {
        let c = self.shared.take()?;
        let m = |r: Raw| map_raw(&r, true, false);
        let mut out = c.rows_text("PRAGMA cipher_integrity_check").map_err(m)?;
        let rows = c.rows_text("PRAGMA integrity_check").map_err(m)?;
        if !(rows.len() == 1 && rows[0] == "ok") {
            out.extend(rows);
        }
        self.shared.give(c);
        Ok(out)
    }

    pub fn path(&self) -> &Path {
        &self.shared.path
    }

    /// Pins the file as it is now for a backup: a read transaction on a connection of its own, which sees
    /// every batch applied before this call and none after, for as long as the pin lives.  The pin is not a
    /// snapshot of the store (it has no limit of 5 minutes: the write-ahead log grows while it is held, and
    /// whoever holds it keeps it as short as the copy takes).
    pub fn backup_pin(&self) -> Result<BackupPin> {
        if self.shared.closed.load(Ordering::SeqCst) {
            return Err(replaced_error());
        }
        let c = connect(&self.shared.path, self.shared.key.as_ref(), false)?;
        let m = |r: Raw| map_raw(&r, true, false);
        c.exec("BEGIN").map_err(m)?;
        // The first read fixes the snapshot this transaction sees.
        c.rows_text("SELECT name FROM meta LIMIT 1").map_err(m)?;
        Ok(BackupPin { conn: c, key: self.shared.key.clone() })
    }

    /// Closes every connection of this store and refuses every later use of it (an error saying the files were
    /// replaced), then waits up to `wait` for the reads in progress to end.  A restore's swap calls it before it
    /// puts other files where these were: a connection of the old file that closed late would delete the
    /// write-ahead log of the NEW file, which has the same name.  True when no connection is left.
    pub fn close_for_replacement(&self, wait: Duration) -> bool {
        self.shared.closed.store(true, Ordering::SeqCst);
        self.shared.end_all();
        self.tx.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(h) = self.writer.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = h.join();
        }
        self.shared.pool.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let until = Instant::now() + wait;
        while self.shared.leased.load(Ordering::SeqCst) > 0 {
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        self.shared.pool.lock().unwrap_or_else(|e| e.into_inner()).clear();
        true
    }

    /// Ends the snapshots that are past their limit now (a write does this too).
    pub fn reap_expired_snapshots(&self) {
        self.shared.reap();
    }

    /// Asks SQLite to fold the write-ahead log into the database file and truncate it. True
    /// when it ran to the end; false when a reader (a live snapshot) stopped it part way.
    pub fn checkpoint(&self) -> Result<bool> {
        let c = self.shared.take()?;
        let m = |r: Raw| map_raw(&r, true, false);
        // Do not wait for readers: a blocked checkpoint is an answer, not an error.
        c.busy_timeout(0);
        let mut st = c.prepare("PRAGMA wal_checkpoint(TRUNCATE)").map_err(m)?;
        let done = if st.step().map_err(m)? { st.column_text(0) == "0" } else { false };
        drop(st);
        c.busy_timeout(BUSY_MS);
        self.shared.give(c);
        Ok(done)
    }
}

/// A file pinned for a backup (`SqlStore::backup_pin`): what it reads and copies is one moment of the file.
pub struct BackupPin {
    conn: Conn,
    key: Option<SecretKey>,
}

impl BackupPin {
    /// One row, as of the pinned moment.
    pub fn get(&self, ks: Keyspace, key: &[u8]) -> Result<Option<Vec<u8>>> {
        run_get(&self.conn, ks, key)
    }

    /// Entries of `ks` as `Reader::range` says, as of the pinned moment.
    pub fn range(&self, ks: Keyspace, from: Option<&[u8]>, to: Option<&[u8]>, dir: Direction, limit: Option<usize>) -> Result<Vec<Pair>> {
        run_range(&self.conn, ks, from, to, dir, limit)
    }

    /// How many rows keyspace `ks` holds, as of the pinned moment.
    pub fn count(&self, ks: Keyspace) -> Result<u64> {
        let m = |r: Raw| map_raw(&r, true, false);
        let mut s = self.conn.prepare("SELECT COUNT(*) FROM kv WHERE ks = ?1").map_err(m)?;
        s.bind_i64(1, ks as i64).map_err(m)?;
        Ok(if s.step().map_err(m)? { s.column_i64(0).max(0) as u64 } else { 0 })
    }

    /// The storage format the pinned file declares (`meta.format`).
    pub fn format(&self) -> Result<u32> {
        declared_format(&self.conn)
    }

    /// Copies the pinned moment of the file into a NEW file at `dest` under ANOTHER key (`new_key`), row by row, and stamps it with the
    /// storage format `format` (a key rotation's rebuilt file: `FORMAT_ROTATED`).  Every row of `kv` and `meta` is carried over as it is
    /// (the values are not touched: re-sealing is another step).  The file is created here (mode 0600, an existing `dest` is refused), is a
    /// plain file in rollback-journal mode with no write-ahead log beside it, and is fsynced.
    pub fn copy_rekeyed_to(&self, dest: &Path, new_key: &SecretKey, format: u32) -> Result<()> {
        use std::os::unix::fs::OpenOptionsExt;
        match std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(dest) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(Error::Exists),
            Err(e) => return Err(Error::Io(format!("{}: {}", dest.display(), e))),
        }
        let m = |r: Raw| map_raw(&r, true, false);
        let done = (|| -> Result<()> {
            let d = connect(dest, Some(new_key), false)?;
            d.exec("BEGIN IMMEDIATE").map_err(m)?;
            d.exec("CREATE TABLE kv (ks INTEGER NOT NULL, k BLOB NOT NULL, v BLOB NOT NULL, PRIMARY KEY (ks, k)) WITHOUT ROWID").map_err(m)?;
            d.exec("CREATE TABLE meta (name TEXT NOT NULL PRIMARY KEY, value BLOB NOT NULL) WITHOUT ROWID").map_err(m)?;
            {
                let mut put = d.prepare("INSERT INTO kv (ks, k, v) VALUES (?1, ?2, ?3)").map_err(m)?;
                let mut rows = self.conn.prepare("SELECT ks, k, v FROM kv ORDER BY ks, k").map_err(m)?;
                while rows.step().map_err(m)? {
                    put.bind_i64(1, rows.column_i64(0)).map_err(m)?;
                    put.bind_blob(2, &rows.column_blob(1)).map_err(m)?;
                    put.bind_blob(3, &rows.column_blob(2)).map_err(m)?;
                    put.step().map_err(m)?;
                    put.reset();
                }
            }
            {
                let mut put = d.prepare("INSERT INTO meta (name, value) VALUES (?1, ?2)").map_err(m)?;
                let mut rows = self.conn.prepare("SELECT name, value FROM meta ORDER BY name").map_err(m)?;
                while rows.step().map_err(m)? {
                    let name = rows.column_text(0);
                    let value = if name == "format" { format.to_string().into_bytes() } else { rows.column_blob(1) };
                    put.bind_blob(1, name.as_bytes()).map_err(m)?;
                    put.bind_blob(2, &value).map_err(m)?;
                    put.step().map_err(m)?;
                    put.reset();
                }
            }
            d.exec("COMMIT").map_err(m)?;
            d.rows_text("PRAGMA journal_mode = DELETE").map_err(m)?;
            Ok(())
        })();
        for ext in ["-wal", "-shm"] {
            let mut s = dest.as_os_str().to_owned();
            s.push(ext);
            let _ = std::fs::remove_file(PathBuf::from(s));
        }
        if let Err(e) = done {
            let _ = std::fs::remove_file(dest);
            return Err(e);
        }
        std::fs::File::open(dest).and_then(|f| f.sync_all()).map_err(|e| Error::Io(format!("{}: {}", dest.display(), e)))
    }

    /// The SQLCipher settings the file is opened with (page size, KDF, cipher, HMAC), as the library reports them.
    pub fn cipher_settings(&self) -> Vec<(String, String)> {
        let one = |pragma: &str| self.conn.rows_text(&format!("PRAGMA {}", pragma)).ok().and_then(|r| r.into_iter().next()).unwrap_or_default();
        let mut v = vec![("key".to_string(), "raw 256-bit key, x'hex' form".to_string())];
        for (name, pragma) in [("page_size", "cipher_page_size"), ("kdf_iter", "kdf_iter"), ("kdf_algorithm", "cipher_kdf_algorithm"), ("hmac_algorithm", "cipher_hmac_algorithm"), ("cipher", "cipher")] {
            let t = one(pragma);
            v.push((name.to_string(), if t.is_empty() { "library default".to_string() } else { t }));
        }
        v
    }

    /// Copies the pinned moment of the file to a NEW file at `dest` (created here, mode 0600, keyed with the
    /// pin's own key) with SQLite's online backup interface.  The copy is a single self-contained file in
    /// rollback-journal mode: no write-ahead log and no shared-memory file are left beside it, and it is
    /// fsynced.  An existing `dest` is refused.
    pub fn copy_to(&self, dest: &Path) -> Result<()> {
        use std::os::unix::fs::OpenOptionsExt;
        match std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(dest) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(Error::Exists),
            Err(e) => return Err(Error::Io(format!("{}: {}", dest.display(), e))),
        }
        let m = |r: Raw| map_raw(&r, true, false);
        {
            let d = connect(dest, self.key.as_ref(), false)?;
            self.conn.backup_into(&d).map_err(m)?;
            // A copy of a file in write-ahead-log mode is made a plain file: it is opened read-only later, in
            // a folder nobody may write, and must make no file beside itself when it is.
            d.rows_text("PRAGMA journal_mode = DELETE").map_err(m)?;
        }
        for ext in ["-wal", "-shm"] {
            let mut s = dest.as_os_str().to_owned();
            s.push(ext);
            let _ = std::fs::remove_file(PathBuf::from(s));
        }
        std::fs::File::open(dest).and_then(|f| f.sync_all()).map_err(|e| Error::Io(format!("{}: {}", dest.display(), e)))
    }
}

impl Drop for BackupPin {
    fn drop(&mut self) {
        let _ = self.conn.exec("COMMIT");
    }
}

/// A data or audit file opened to be READ and nothing else (a backup copy, in a folder nobody may write):
/// the file is never written, and nothing is made beside it.  It is a `Store` whose writes are refused.
pub struct ReadOnlyStore {
    file: Mutex<crate::raw::RawFile>,
}

impl ReadOnlyStore {
    pub fn open(path: &Path, key: &SecretKey) -> Result<ReadOnlyStore> {
        Ok(ReadOnlyStore { file: Mutex::new(crate::raw::RawFile::open(path, key, crate::raw::Access::ReadOnly)?) })
    }

    /// The file for the checks of a raw reader (format, integrity, keyspaces).
    pub fn file(&self) -> std::sync::MutexGuard<'_, crate::raw::RawFile> {
        self.file.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Reader for ReadOnlyStore {
    fn get(&self, ks: Keyspace, key: &[u8]) -> Result<Option<Vec<u8>>> {
        self.file().get(ks, key)
    }
    fn range(&self, ks: Keyspace, from: Option<&[u8]>, to: Option<&[u8]>, dir: Direction, limit: Option<usize>) -> Result<Vec<Pair>> {
        self.file().range(ks, from, to, dir, limit)
    }
}

impl Store for ReadOnlyStore {
    fn batch(&self, _batch: Batch) -> Result<()> {
        Err(Error::Io("the file was opened to be read only".into()))
    }
    fn snapshot(&self) -> Result<Box<dyn Snapshot>> {
        Err(Error::Io("the file was opened to be read only: it has no snapshots".into()))
    }
    fn set_snapshot_limit(&self, _d: Duration) {}
}

/// One row of the `meta` table.
pub(crate) fn read_meta(c: &Conn, name: &str) -> Result<Option<Vec<u8>>> {
    let m = |r: Raw| map_raw(&r, true, false);
    let mut st = c.prepare("SELECT value FROM meta WHERE name = ?1").map_err(m)?;
    st.bind_blob(1, name.as_bytes()).map_err(m)?;
    Ok(if st.step().map_err(m)? { Some(st.column_blob(0)) } else { None })
}

/// The storage format a file declares (its `meta.format`), after proving it is a WebMV file.
pub(crate) fn declared_format(c: &Conn) -> Result<u32> {
    let not_tfmd = || Error::Corrupt("not a WebMV database".into());
    if read_meta(c, "check")?.as_deref() != Some(CHECK_VALUE) {
        return Err(not_tfmd());
    }
    let v = read_meta(c, "format")?.ok_or_else(not_tfmd)?;
    std::str::from_utf8(&v).ok().and_then(|t| t.parse::<u32>().ok()).filter(|n| *n >= 1).ok_or_else(not_tfmd)
}

fn check_format(c: &Conn, oldest: u32) -> Result<()> {
    let n = declared_format(c)?;
    if n > crate::FORMAT_ROTATED {
        Err(Error::NewerFormat(n))
    } else if n < oldest {
        Err(Error::OldFormat(n))
    } else {
        Ok(())
    }
}

impl Drop for SqlStore {
    fn drop(&mut self) {
        // Closing the channel ends the writer loop; joining makes the close (and the WAL
        // checkpoint of the last connection) finish before the caller continues.
        self.tx.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(h) = self.writer.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = h.join();
        }
        self.shared.pool.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

impl Reader for SqlStore {
    fn get(&self, ks: Keyspace, key: &[u8]) -> Result<Option<Vec<u8>>> {
        let c = self.shared.take()?;
        let r = run_get(&c, ks, key);
        self.shared.give(c);
        r
    }
    fn range(&self, ks: Keyspace, from: Option<&[u8]>, to: Option<&[u8]>, dir: Direction, limit: Option<usize>) -> Result<Vec<Pair>> {
        let c = self.shared.take()?;
        let r = run_range(&c, ks, from, to, dir, limit);
        self.shared.give(c);
        r
    }
}

struct SqlSnapshot {
    state: Arc<SnapState>,
    shared: Arc<Shared>,
}

impl SqlSnapshot {
    /// Runs a read on the snapshot's connection, unless the snapshot is past its limit or ended.
    fn read<T>(&self, f: impl FnOnce(&Conn) -> Result<T>) -> Result<T> {
        if self.state.started.elapsed() > self.state.limit {
            self.shared.end(&self.state);
            return Err(Error::SnapshotExpired);
        }
        let g = self.state.conn.lock().unwrap_or_else(|e| e.into_inner());
        match g.as_ref() {
            Some(c) => f(c),
            None => Err(Error::SnapshotExpired),
        }
    }
}

impl Reader for SqlSnapshot {
    fn get(&self, ks: Keyspace, key: &[u8]) -> Result<Option<Vec<u8>>> {
        self.read(|c| run_get(c, ks, key))
    }
    fn range(&self, ks: Keyspace, from: Option<&[u8]>, to: Option<&[u8]>, dir: Direction, limit: Option<usize>) -> Result<Vec<Pair>> {
        self.read(|c| run_range(c, ks, from, to, dir, limit))
    }
}

impl Snapshot for SqlSnapshot {}

impl Drop for SqlSnapshot {
    fn drop(&mut self) {
        // Ending the read transaction frees the write-ahead log for checkpointing.
        self.shared.end(&self.state);
    }
}

impl Store for SqlStore {
    fn batch(&self, batch: Batch) -> Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        if self.shared.closed.load(Ordering::SeqCst) {
            return Err(replaced_error());
        }
        self.shared.reap();
        let (rtx, rrx) = channel();
        {
            let g = self.tx.lock().unwrap_or_else(|e| e.into_inner());
            let tx = g.as_ref().ok_or_else(|| Error::Io("store is closed".into()))?;
            tx.send(Job { batch, reply: rtx }).map_err(|_| Error::Io("writer stopped".into()))?;
        }
        rrx.recv().map_err(|_| Error::Io("writer stopped".into()))?
    }

    fn snapshot(&self) -> Result<Box<dyn Snapshot>> {
        self.shared.reap();
        let c = self.shared.take()?;
        let m = |r: Raw| map_raw(&r, true, false);
        c.exec("BEGIN").map_err(m)?;
        // The first read fixes the WAL snapshot this transaction sees.
        c.rows_text("SELECT name FROM meta LIMIT 1").map_err(m)?;
        let state = Arc::new(SnapState {
            conn: Mutex::new(Some(c.into_conn())),
            started: Instant::now(),
            limit: Duration::from_millis(self.shared.limit_ms.load(Ordering::Relaxed)),
        });
        self.shared.snapshots.lock().unwrap_or_else(|e| e.into_inner()).push(Arc::downgrade(&state));
        Ok(Box::new(SqlSnapshot { state, shared: self.shared.clone() }))
    }

    fn set_snapshot_limit(&self, d: Duration) {
        self.shared.limit_ms.store(d.as_millis().min(u128::from(u64::MAX)) as u64, Ordering::Relaxed);
    }
}
