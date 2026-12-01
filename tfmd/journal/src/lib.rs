// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The two journals of a database (design section 7):
//! - the **audit journal** (`audit`): its own SQLCipher file, append-only, hash-chained, with
//!   `verify`; fail closed;
//! - the **transaction archive** (`archive`): every committed batch in commit order, encrypted
//!   with the database key, with `replay` to rebuild a database to a chosen point.
//!
//! `Journals::commit` is the one place a commit passes through: audit entries, then the archive
//! frame, then the store batch, serialised so all three agree on the order.

pub mod archive;
pub mod audit;
mod codec;

use archive::Archive;
use audit::{Action, AuditJournal, Entry, Outcome};
use std::fmt;
use std::sync::Mutex;
use store::{Batch, Store};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JournalError {
    Store(store::Error),
    Io(String),
    /// A journal failed its own checks (a bad file, a frame that does not authenticate).
    Corrupt(String),
}

impl fmt::Display for JournalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JournalError::Store(e) => write!(f, "{}", e),
            JournalError::Io(m) => write!(f, "i/o error: {}", m),
            JournalError::Corrupt(m) => write!(f, "{}", m),
        }
    }
}

impl std::error::Error for JournalError {}

impl From<store::Error> for JournalError {
    fn from(e: store::Error) -> Self {
        JournalError::Store(e)
    }
}

/// Why a commit did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitError {
    /// The audit entries could not be written: the operation fails (fail closed).
    Audit(JournalError),
    /// The archive frame could not be written: the batch was not applied.
    Archive(JournalError),
    /// The store refused the batch (the archive and audit journal say so).
    Store(store::Error),
}

impl fmt::Display for CommitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CommitError::Audit(e) => write!(f, "audit journal: {}", e),
            CommitError::Archive(e) => write!(f, "transaction archive: {}", e),
            CommitError::Store(e) => write!(f, "{}", e),
        }
    }
}

impl std::error::Error for CommitError {}

pub struct Journals {
    pub audit: AuditJournal,
    pub archive: Archive,
    order: Mutex<()>,
    /// Set when a restore's swap replaced this database's files: nothing is committed through these journals again.
    retired: std::sync::atomic::AtomicBool,
}

/// What a commit through retired journals says.
pub const RETIRED_MESSAGE: &str = "this database was replaced by a restore a moment ago: this handle is closed; try the request again";

impl Journals {
    pub fn new(audit: AuditJournal, archive: Archive) -> Journals {
        Journals { audit, archive, order: Mutex::new(()), retired: std::sync::atomic::AtomicBool::new(false) }
    }

    /// True once a swap retired these journals.
    pub fn is_retired(&self) -> bool {
        self.retired.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Runs `f` while no commit is in progress or starts (as `with_commits_paused`); when `f` succeeds the journals
    /// are RETIRED before the pause ends: every later commit or entry through them is refused, so a handle of the
    /// database that was replaced can never write into the old files.
    pub fn retire_on_ok<R, E>(&self, f: impl FnOnce() -> Result<R, E>) -> Result<R, E> {
        let _g = self.order.lock().unwrap_or_else(|e| e.into_inner());
        let r = f();
        if r.is_ok() {
            self.retired.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        r
    }

    /// Commits `batch` to `store` with its journal records: the audit `entries` first (a
    /// failure stops everything), then the archive frame (flushed), then an audit entry that
    /// anchors the frame (its number and hash), then the store batch. If the anchor cannot be
    /// written or the store refuses, the archive gets an abort frame (and, for the store, the
    /// audit journal a failure entry). One commit at a time, so all agree on the order.
    pub fn commit(&self, store: &dyn Store, batch: Batch, entries: &[Entry]) -> Result<(), CommitError> {
        let _g = self.order.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_retired() {
            return Err(CommitError::Archive(JournalError::Io(RETIRED_MESSAGE.into())));
        }
        self.audit.append(entries).map_err(CommitError::Audit)?;
        let (seq, hash) = self.archive.append_commit(&batch, audit::now_ms()).map_err(CommitError::Archive)?;
        if let Some(first) = entries.first() {
            if let Err(e) = self.audit.append(&[AuditJournal::anchor_entry(first, seq, &hash)]) {
                let _ = self.archive.append_abort(seq, audit::now_ms());
                return Err(CommitError::Audit(e));
            }
        }
        match store.batch(archive::with_seq(batch, seq)) {
            Ok(()) => Ok(()),
            Err(e) => {
                let _ = self.archive.append_abort(seq, audit::now_ms());
                if let Some(first) = entries.first() {
                    let mut failed = first.clone();
                    failed.record_id = Vec::new();
                    failed.file = 0;
                    failed.fields = Vec::new();
                    failed.action = Action::Write;
                    failed.outcome = Outcome::Failed;
                    failed.before = None;
                    failed.after = None;
                    let _ = self.audit.append(&[failed]);
                }
                Err(CommitError::Store(e))
            }
        }
    }

    /// Runs `f` while no commit and no audit entry written through the journals is in progress or starts:
    /// the archive, the audit journal and the data file agree on one moment for as long as `f` runs (the
    /// backup's pin: it is kept as short as taking the pins).
    pub fn with_commits_paused<R>(&self, f: impl FnOnce() -> R) -> R {
        let _g = self.order.lock().unwrap_or_else(|e| e.into_inner());
        f()
    }

    /// An audit entry on its own (a sign-in, a read of a sensitive file, a key event). Fail
    /// closed: the caller must refuse the operation when this errs.
    pub fn record(&self, entry: Entry) -> Result<(), JournalError> {
        let _g = self.order.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_retired() {
            return Err(JournalError::Io(RETIRED_MESSAGE.into()));
        }
        self.audit.append(&[entry]).map(|_| ())
    }
}
