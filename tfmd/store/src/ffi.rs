// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The only module of this crate with `unsafe`: hand-written declarations of the libsqlcipher
//! functions used, and two safe types, `Conn` and `Stmt`, that own the raw handles.

use std::ffi::{CStr, CString};
use std::marker::PhantomData;
use std::os::raw::{c_char, c_int, c_void};
use std::path::Path;
use std::ptr;

#[allow(non_camel_case_types)]
enum sqlite3 {}
#[allow(non_camel_case_types)]
enum sqlite3_stmt {}

pub const OK: i32 = 0;
pub const GENERIC: i32 = 1;
pub const FULL: i32 = 13;
pub const CORRUPT: i32 = 11;
pub const CANTOPEN: i32 = 14;
pub const NOTADB: i32 = 26;
const ROW: i32 = 100;
const DONE: i32 = 101;
const OPEN_READONLY: c_int = 0x1;
const OPEN_READWRITE: c_int = 0x2;
const OPEN_CREATE: c_int = 0x4;
const OPEN_URI: c_int = 0x40;
const OPEN_FULLMUTEX: c_int = 0x10000;
/// SQLITE_TRANSIENT: the library copies the bound bytes at once.
const TRANSIENT: isize = -1;

extern "C" {
    fn sqlite3_open_v2(
        filename: *const c_char,
        db: *mut *mut sqlite3,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close_v2(db: *mut sqlite3) -> c_int;
    fn sqlite3_key(db: *mut sqlite3, key: *const c_void, n: c_int) -> c_int;
    fn sqlite3_busy_timeout(db: *mut sqlite3, ms: c_int) -> c_int;
    fn sqlite3_limit(db: *mut sqlite3, id: c_int, new_val: c_int) -> c_int;
    fn sqlite3_threadsafe() -> c_int;
    fn sqlite3_errmsg(db: *mut sqlite3) -> *const c_char;
    fn sqlite3_prepare_v2(
        db: *mut sqlite3,
        sql: *const c_char,
        n: c_int,
        stmt: *mut *mut sqlite3_stmt,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_step(stmt: *mut sqlite3_stmt) -> c_int;
    fn sqlite3_reset(stmt: *mut sqlite3_stmt) -> c_int;
    fn sqlite3_finalize(stmt: *mut sqlite3_stmt) -> c_int;
    fn sqlite3_bind_int64(stmt: *mut sqlite3_stmt, i: c_int, v: i64) -> c_int;
    fn sqlite3_bind_blob(
        stmt: *mut sqlite3_stmt,
        i: c_int,
        p: *const c_void,
        n: c_int,
        destructor: isize,
    ) -> c_int;
    fn sqlite3_bind_zeroblob(stmt: *mut sqlite3_stmt, i: c_int, n: c_int) -> c_int;
    fn sqlite3_column_blob(stmt: *mut sqlite3_stmt, i: c_int) -> *const c_void;
    fn sqlite3_column_bytes(stmt: *mut sqlite3_stmt, i: c_int) -> c_int;
    fn sqlite3_column_int64(stmt: *mut sqlite3_stmt, i: c_int) -> i64;
    fn sqlite3_column_text(stmt: *mut sqlite3_stmt, i: c_int) -> *const u8;
    fn sqlite3_backup_init(dest: *mut sqlite3, dest_name: *const c_char, source: *mut sqlite3, source_name: *const c_char) -> *mut sqlite3_backup;
    fn sqlite3_backup_step(p: *mut sqlite3_backup, pages: c_int) -> c_int;
    fn sqlite3_backup_finish(p: *mut sqlite3_backup) -> c_int;
    fn sqlite3_backup_remaining(p: *mut sqlite3_backup) -> c_int;
}

#[allow(non_camel_case_types)]
enum sqlite3_backup {}

/// A failure reported by the library: the primary result code and its message.
#[derive(Debug, Clone)]
pub struct Raw {
    pub code: i32,
    pub msg: String,
}

pub struct Conn {
    db: *mut sqlite3,
    /// The prepared `get` statement, made on first use and kept (preparing costs far more than
    /// running it: SQLCipher's memory security locks every allocation). Null until made.
    get_stmt: std::cell::Cell<*mut sqlite3_stmt>,
}

// SAFETY: the library is checked to be thread-safe (serialized mode) when a connection is
// opened, and a `Conn` is used by one thread at a time (it is moved, never shared: `Conn` is
// not `Sync`).
unsafe impl Send for Conn {}

fn cstring(s: &str) -> Result<CString, Raw> {
    CString::new(s).map_err(|_| Raw { code: 21, msg: "text holds a NUL byte".into() })
}

/// How a connection opens its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The file is never written through this connection (SQLITE_OPEN_READONLY).
    ReadOnly,
    /// As `ReadOnly`, and the file is declared unchangeable (`immutable=1`): no lock, no
    /// write-ahead log and no shared-memory file is made or looked at, so opening it creates
    /// nothing beside it.  Right only for a file nobody writes and whose log is empty.
    Immutable,
    ReadWrite,
    /// Read-write, and the file is made when absent.
    Create,
}

impl Conn {
    pub fn open_mode(path: &Path, mode: Mode) -> Result<Conn, Raw> {
        // SAFETY: sqlite3_threadsafe takes no arguments and only reads a build constant.
        if unsafe { sqlite3_threadsafe() } == 0 {
            return Err(Raw { code: 21, msg: "libsqlcipher was built without thread safety".into() });
        }
        use std::os::unix::ffi::OsStrExt;
        let name: Vec<u8> = if mode == Mode::Immutable {
            // A URI: the path with every byte that is not plainly safe written as %XX.
            let mut u = b"file:".to_vec();
            for &b in path.as_os_str().as_bytes() {
                if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-' | b'~') {
                    u.push(b);
                } else {
                    u.extend_from_slice(format!("%{:02X}", b).as_bytes());
                }
            }
            u.extend_from_slice(b"?immutable=1");
            u
        } else {
            path.as_os_str().as_bytes().to_vec()
        };
        let p = CString::new(name).map_err(|_| Raw { code: CANTOPEN, msg: "path holds a NUL byte".into() })?;
        let mut db: *mut sqlite3 = ptr::null_mut();
        let flags = OPEN_FULLMUTEX
            | match mode {
                Mode::ReadOnly => OPEN_READONLY,
                Mode::Immutable => OPEN_READONLY | OPEN_URI,
                Mode::ReadWrite => OPEN_READWRITE,
                Mode::Create => OPEN_READWRITE | OPEN_CREATE,
            };
        // SAFETY: `p` is a valid NUL-terminated string that outlives the call; `db` is a valid
        // out-pointer; a null vfs selects the default.
        let rc = unsafe { sqlite3_open_v2(p.as_ptr(), &mut db, flags, ptr::null()) };
        if rc != OK {
            let e = Raw { code: rc & 0xff, msg: Self::msg_of(db) };
            if !db.is_null() {
                // SAFETY: `db` came from sqlite3_open_v2 (even a failed open returns a handle
                // to release) and is not used again.
                unsafe { sqlite3_close_v2(db) };
            }
            return Err(e);
        }
        Ok(Conn { db, get_stmt: std::cell::Cell::new(ptr::null_mut()) })
    }

    fn msg_of(db: *mut sqlite3) -> String {
        if db.is_null() {
            return "out of memory".into();
        }
        // SAFETY: `db` is a live handle; sqlite3_errmsg returns a NUL-terminated string valid
        // until the next call on this handle, copied at once.
        unsafe { CStr::from_ptr(sqlite3_errmsg(db)).to_string_lossy().into_owned() }
    }

    fn err(&self, rc: i32) -> Raw {
        Raw { code: rc & 0xff, msg: Self::msg_of(self.db) }
    }

    /// Gives the database key as SQLCipher text (`x'<hex>'`: a raw 256-bit key). The text is
    /// wiped by the caller.
    pub fn key(&self, text: &[u8]) -> Result<(), Raw> {
        // SAFETY: `db` is live; `text` is valid for text.len() bytes and is copied by the call.
        let rc = unsafe { sqlite3_key(self.db, text.as_ptr() as *const c_void, text.len() as c_int) };
        if rc == OK {
            Ok(())
        } else {
            Err(self.err(rc))
        }
    }

    /// The engine's own value of a compile-time limit (`SQLITE_LIMIT_*`; a negative new value only reads it).
    pub fn limit(&self, id: i32) -> i64 {
        // SAFETY: `db` is live; a negative new value changes nothing.
        unsafe { sqlite3_limit(self.db, id, -1) as i64 }
    }

    pub fn busy_timeout(&self, ms: i32) {
        // SAFETY: `db` is live.
        unsafe { sqlite3_busy_timeout(self.db, ms) };
    }

    pub fn prepare(&self, sql: &str) -> Result<Stmt<'_>, Raw> {
        let c = cstring(sql)?;
        let mut st: *mut sqlite3_stmt = ptr::null_mut();
        // SAFETY: `db` is live; `c` is NUL-terminated (length -1 means "to the NUL"); `st` is a
        // valid out-pointer; the tail pointer may be null.
        let rc = unsafe { sqlite3_prepare_v2(self.db, c.as_ptr(), -1, &mut st, ptr::null_mut()) };
        if rc != OK {
            return Err(self.err(rc));
        }
        Ok(Stmt { st, conn: self, _p: PhantomData })
    }

    /// `SELECT v FROM kv WHERE ks = ?1 AND k = ?2` through a statement prepared once per
    /// connection and reused.
    pub fn get_cached(&self, ks: i64, key: &[u8]) -> Result<Option<Vec<u8>>, Raw> {
        let mut st = self.get_stmt.get();
        if st.is_null() {
            let c = cstring("SELECT v FROM kv WHERE ks = ?1 AND k = ?2")?;
            // SAFETY: as in `prepare`: `db` is live, `c` is NUL-terminated, `st` is a valid
            // out-pointer.
            let rc = unsafe { sqlite3_prepare_v2(self.db, c.as_ptr(), -1, &mut st, ptr::null_mut()) };
            if rc != OK {
                return Err(self.err(rc));
            }
            self.get_stmt.set(st);
        }
        // The statement stays owned by the connection: the wrapper must not finalize it.
        let mut s = std::mem::ManuallyDrop::new(Stmt { st, conn: self, _p: PhantomData });
        let r = (|| {
            s.bind_i64(1, ks)?;
            s.bind_blob(2, key)?;
            if s.step()? {
                Ok(Some(s.column_blob(0)))
            } else {
                Ok(None)
            }
        })();
        // Leaves the statement ready for the next call (and releases its read lock on pages).
        s.reset();
        r
    }

    /// Copies the whole of this connection's `main` database into `dest`'s `main` (SQLite's online backup
    /// interface), a few hundred pages at a time.  When this connection is inside a read transaction the copy
    /// is of that transaction's snapshot, however long it takes and whatever is written meanwhile.  Both
    /// connections must be keyed alike (the same page size and cipher settings).
    pub fn backup_into(&self, dest: &Conn) -> Result<(), Raw> {
        let main = cstring("main")?;
        // SAFETY: both handles are live for the whole call; the names are NUL-terminated and outlive it.
        let b = unsafe { sqlite3_backup_init(dest.db, main.as_ptr(), self.db, main.as_ptr()) };
        if b.is_null() {
            return Err(dest.err(GENERIC));
        }
        let mut waited = 0u32;
        let rc = loop {
            // SAFETY: `b` is the live backup object made above and finished once, below.
            let rc = unsafe { sqlite3_backup_step(b, 256) };
            match rc & 0xff {
                0 => {}
                x if x == DONE & 0xff => break rc,
                // busy or locked: wait a little, a bounded number of times
                5 | 6 if waited < 600 => {
                    waited += 1;
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                _ => break rc,
            }
        };
        // SAFETY: `b` is finished exactly once and not used after.
        let _ = unsafe { sqlite3_backup_remaining(b) };
        let fin = unsafe { sqlite3_backup_finish(b) };
        if rc == DONE && fin == OK {
            Ok(())
        } else {
            Err(Raw { code: (if rc == DONE { fin } else { rc }) & 0xff, msg: format!("the online backup stopped: {}", Self::msg_of(dest.db)) })
        }
    }

    /// Runs one statement that returns no rows.
    pub fn exec(&self, sql: &str) -> Result<(), Raw> {
        let mut s = self.prepare(sql)?;
        while s.step()? {}
        Ok(())
    }

    /// Runs one statement and returns the first column of every row as text.
    pub fn rows_text(&self, sql: &str) -> Result<Vec<String>, Raw> {
        let mut s = self.prepare(sql)?;
        let mut out = Vec::new();
        while s.step()? {
            out.push(s.column_text(0));
        }
        Ok(out)
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        let st = self.get_stmt.get();
        if !st.is_null() {
            // SAFETY: `st` is the live statement this connection prepared and owns; it is
            // finalized once, before the connection closes, and not used after.
            unsafe { sqlite3_finalize(st) };
        }
        // SAFETY: `db` is a live handle owned by this value; it is not used after this. The
        // `_v2` form defers the release if a statement is somehow still unfinalized.
        unsafe { sqlite3_close_v2(self.db) };
    }
}

pub struct Stmt<'c> {
    st: *mut sqlite3_stmt,
    conn: &'c Conn,
    _p: PhantomData<&'c Conn>,
}

impl<'c> Stmt<'c> {
    pub fn bind_i64(&mut self, i: i32, v: i64) -> Result<(), Raw> {
        // SAFETY: `st` is a live statement owned by this value.
        let rc = unsafe { sqlite3_bind_int64(self.st, i, v) };
        self.check(rc)
    }

    /// Binds a BLOB; an empty slice binds a zero-length blob (not NULL).
    pub fn bind_blob(&mut self, i: i32, b: &[u8]) -> Result<(), Raw> {
        if b.len() > i32::MAX as usize {
            return Err(Raw { code: 18, msg: "value too large".into() });
        }
        let rc = if b.is_empty() {
            // SAFETY: `st` is live.
            unsafe { sqlite3_bind_zeroblob(self.st, i, 0) }
        } else {
            // SAFETY: `st` is live; `b` is valid for b.len() bytes and TRANSIENT makes the
            // library copy it before returning.
            unsafe { sqlite3_bind_blob(self.st, i, b.as_ptr() as *const c_void, b.len() as c_int, TRANSIENT) }
        };
        self.check(rc)
    }

    fn check(&self, rc: i32) -> Result<(), Raw> {
        if rc == OK {
            Ok(())
        } else {
            Err(self.conn.err(rc))
        }
    }

    /// True when a row is ready, false when the statement is finished.
    pub fn step(&mut self) -> Result<bool, Raw> {
        // SAFETY: `st` is live.
        let rc = unsafe { sqlite3_step(self.st) };
        match rc {
            ROW => Ok(true),
            DONE => Ok(false),
            _ => Err(self.conn.err(rc)),
        }
    }

    pub fn reset(&mut self) {
        // SAFETY: `st` is live. The result repeats the last step's error, already reported.
        unsafe { sqlite3_reset(self.st) };
    }

    pub fn column_blob(&self, i: i32) -> Vec<u8> {
        // SAFETY: `st` is live and positioned on a row (the caller stepped to ROW). The pointer
        // is valid for `n` bytes until the next step/reset and is copied here; a zero-length
        // blob may give a null pointer, which is not dereferenced.
        unsafe {
            let n = sqlite3_column_bytes(self.st, i) as usize;
            let p = sqlite3_column_blob(self.st, i) as *const u8;
            if n == 0 || p.is_null() {
                Vec::new()
            } else {
                std::slice::from_raw_parts(p, n).to_vec()
            }
        }
    }

    pub fn column_i64(&self, i: i32) -> i64 {
        // SAFETY: `st` is live and positioned on a row (the caller stepped to ROW).
        unsafe { sqlite3_column_int64(self.st, i) }
    }

    pub fn column_text(&self, i: i32) -> String {
        // SAFETY: as column_blob; the text pointer is valid for `n` bytes and is copied.
        unsafe {
            let p = sqlite3_column_text(self.st, i);
            let n = sqlite3_column_bytes(self.st, i) as usize;
            if n == 0 || p.is_null() {
                String::new()
            } else {
                String::from_utf8_lossy(std::slice::from_raw_parts(p, n)).into_owned()
            }
        }
    }
}

impl Drop for Stmt<'_> {
    fn drop(&mut self) {
        // SAFETY: `st` is a live statement owned by this value, not used after this.
        unsafe { sqlite3_finalize(self.st) };
    }
}
