// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Plain access to a data file of ANY storage format, below the `Store` interface: its declared
//! format, its keyspaces and their sizes, and its rows in keyed pages.  It exists for the move
//! from one format to the next (`db::migrate`): the old file is read through a connection opened
//! READ-ONLY, and the new file is read back through a second connection that shares nothing with
//! the writer that made it - so the verification of the move is an independent read of both.
//!
//! Nothing here writes rows.  A read-write handle can fold the write-ahead log into the file
//! (`checkpoint`) and stamp the declared format of a copy (`set_format`); those are the only two
//! writes, and the move uses them on files it owns (the backup is taken after the checkpoint).

use crate::ffi::{Conn, Mode};
use crate::sql::{connect_mode, declared_format, map_raw};
use crate::{Error, Keyspace, Result};
use crypto::SecretKey;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    ReadOnly,
    ReadWrite,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawRow {
    pub ks: Keyspace,
    pub key: Vec<u8>,
    pub value: Vec<u8>,
}

/// How many rows a keyspace holds and how many bytes of keys and values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyspaceCount {
    pub ks: Keyspace,
    pub rows: u64,
    pub bytes: u64,
}

pub struct RawFile {
    conn: Conn,
    access: Access,
}

impl RawFile {
    /// Opens the file with the database key.  `NotFound` when it is absent.  The file's format is
    /// not checked here (`format` reports it): a file of any format opens.
    pub fn open(path: &Path, key: &SecretKey, access: Access) -> Result<RawFile> {
        if !path.exists() {
            return Err(Error::NotFound);
        }
        let mode = match access {
            // A file with nothing in its write-ahead log is opened as unchangeable: reading it
            // then makes no `-wal` or `-shm` file beside it (a dry run leaves the directory as
            // it was).  With a log that has content the log must be read, and SQLite makes the
            // shared-memory file for it.
            Access::ReadOnly => {
                let mut wal = path.as_os_str().to_owned();
                wal.push("-wal");
                if std::fs::metadata(&wal).map_or(0, |m| m.len()) == 0 {
                    Mode::Immutable
                } else {
                    Mode::ReadOnly
                }
            }
            Access::ReadWrite => Mode::ReadWrite,
        };
        Ok(RawFile { conn: connect_mode(path, Some(key), mode)?, access })
    }

    /// The storage format the file declares (`meta.format`).
    pub fn format(&self) -> Result<u32> {
        declared_format(&self.conn)
    }

    /// Every keyspace that holds a row, in order, with its counts.
    pub fn keyspaces(&self) -> Result<Vec<KeyspaceCount>> {
        let m = |r| map_raw(&r, true, false);
        let mut s = self.conn.prepare("SELECT ks, COUNT(*), SUM(LENGTH(k) + LENGTH(v)) FROM kv GROUP BY ks ORDER BY ks").map_err(m)?;
        let mut out = Vec::new();
        while s.step().map_err(m)? {
            out.push(KeyspaceCount { ks: s.column_i64(0) as Keyspace, rows: s.column_i64(1) as u64, bytes: s.column_i64(2).max(0) as u64 });
        }
        Ok(out)
    }

    /// The rows of keyspace `ks` after key `after` (from the start when None), in key order: at
    /// most `max_rows`, and fewer when `max_bytes` of keys and values are reached (one row is
    /// always given).  An empty answer means the keyspace is read to its end.
    pub fn page(&self, ks: Keyspace, after: Option<&[u8]>, max_rows: usize, max_bytes: usize) -> Result<Vec<RawRow>> {
        let m = |r| map_raw(&r, true, false);
        let sql = if after.is_some() {
            "SELECT k, v FROM kv WHERE ks = ?1 AND k > ?2 ORDER BY k LIMIT ?3"
        } else {
            "SELECT k, v FROM kv WHERE ks = ?1 ORDER BY k LIMIT ?3"
        };
        let mut s = self.conn.prepare(sql).map_err(m)?;
        s.bind_i64(1, ks as i64).map_err(m)?;
        if let Some(a) = after {
            s.bind_blob(2, a).map_err(m)?;
        }
        s.bind_i64(3, max_rows.clamp(1, i64::MAX as usize) as i64).map_err(m)?;
        let mut out = Vec::new();
        let mut bytes = 0usize;
        while s.step().map_err(m)? {
            let (k, v) = (s.column_blob(0), s.column_blob(1));
            bytes += k.len() + v.len();
            out.push(RawRow { ks, key: k, value: v });
            if bytes >= max_bytes {
                break;
            }
        }
        Ok(out)
    }

    /// One row, or None when there is none (the move's verification looks every expected row up).
    pub fn get(&self, ks: Keyspace, key: &[u8]) -> Result<Option<Vec<u8>>> {
        let m = |r| map_raw(&r, true, false);
        let mut s = self.conn.prepare("SELECT v FROM kv WHERE ks = ?1 AND k = ?2").map_err(m)?;
        s.bind_i64(1, ks as i64).map_err(m)?;
        s.bind_blob(2, key).map_err(m)?;
        if s.step().map_err(m)? {
            Ok(Some(s.column_blob(0)))
        } else {
            Ok(None)
        }
    }

    /// Entries of `ks` with `from <= key < to` as `Reader::range` says it.
    pub fn range(&self, ks: Keyspace, from: Option<&[u8]>, to: Option<&[u8]>, dir: crate::Direction, limit: Option<usize>) -> Result<Vec<crate::Pair>> {
        crate::sql::run_range(&self.conn, ks, from, to, dir, limit)
    }

    /// SQLCipher's page check and SQLite's structure check (the problems found; empty means both passed).
    pub fn integrity_problems(&self) -> Result<Vec<String>> {
        let m = |r| map_raw(&r, true, false);
        let mut out = self.conn.rows_text("PRAGMA cipher_integrity_check").map_err(m)?;
        let rows = self.conn.rows_text("PRAGMA integrity_check").map_err(m)?;
        if !(rows.len() == 1 && rows[0] == "ok") {
            out.extend(rows);
        }
        Ok(out)
    }

    /// Folds the write-ahead log into the file and truncates it (read-write handles only).  An
    /// error when a reader stopped it part way: the caller must not copy the file then.
    pub fn checkpoint(&self) -> Result<()> {
        if self.access != Access::ReadWrite {
            return Err(Error::Io("the file was opened read-only".into()));
        }
        let m = |r| map_raw(&r, true, false);
        self.conn.busy_timeout(0);
        let mut s = self.conn.prepare("PRAGMA wal_checkpoint(TRUNCATE)").map_err(m)?;
        let done = if s.step().map_err(m)? { s.column_text(0) == "0" } else { false };
        drop(s);
        if done {
            Ok(())
        } else {
            Err(Error::Io("the write-ahead log could not be folded into the file (another connection holds it)".into()))
        }
    }

    /// Stamps the declared storage format of a file (a read-write handle; used on the copy of a
    /// journal the move carries over, never on a file an older build still has to open).
    pub fn set_format(&self, format: u32) -> Result<()> {
        self.set_meta("format", format.to_string().as_bytes())
    }

    /// One row of `meta` (`format`, `created`, `check`), or None when there is none.
    pub fn meta(&self, name: &str) -> Result<Option<Vec<u8>>> {
        crate::sql::read_meta(&self.conn, name)
    }

    /// Replaces the value of an existing `meta` row (a read-write handle): the move carries the
    /// old file's `created` over to its new file.  The value is read back.
    pub fn set_meta(&self, name: &str, value: &[u8]) -> Result<()> {
        if self.access != Access::ReadWrite {
            return Err(Error::Io("the file was opened read-only".into()));
        }
        let m = |r| map_raw(&r, true, false);
        // The names in `meta` are stored as blobs, so the name is bound as one.
        let mut s = self.conn.prepare("UPDATE meta SET value = ?1 WHERE name = ?2").map_err(m)?;
        s.bind_blob(1, value).map_err(m)?;
        s.bind_blob(2, name.as_bytes()).map_err(m)?;
        s.step().map_err(m)?;
        drop(s);
        match crate::sql::read_meta(&self.conn, name)? {
            Some(v) if v == value => Ok(()),
            _ => Err(Error::Io(format!("the meta value {} was not written", name))),
        }
    }

    /// Calls `f` with every row of the file, keyspace by keyspace and key by key, from ONE
    /// statement (a full scan, not pages): the move's verification digests each side this way.
    /// Gives the number of rows.
    pub fn scan_all(&self, f: &mut dyn FnMut(&RawRow)) -> Result<u64> {
        let m = |r| map_raw(&r, true, false);
        let mut s = self.conn.prepare("SELECT ks, k, v FROM kv ORDER BY ks, k").map_err(m)?;
        let mut n = 0u64;
        while s.step().map_err(m)? {
            let row = RawRow { ks: s.column_i64(0) as Keyspace, key: s.column_blob(1), value: s.column_blob(2) };
            f(&row);
            n += 1;
        }
        Ok(n)
    }
}
