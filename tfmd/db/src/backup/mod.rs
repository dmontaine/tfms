// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Backups of an installed WebMV (`cleanroom/shared/backup-design.md`, stages 1 and 2).
//!
//! A backup is a folder `DATA/backups/NAME/STAMP/` that holds the database's four files as they were at ONE moment
//! (`NAME.wmv`, `NAME.key`, `NAME.audit`, and `NAME.wal-archive`, which is the SEGMENT of the archive since the
//! previous backup), a `MANIFEST` of form `backup/1` and a `SHA256SUMS` (and, for an open backup, a `KEY`).  It is
//! made in `NAME/STAMP.partial/` and renamed when whole; it is `verified` only when its manifest is there, its MAC
//! holds and the folder's name is the manifest's stamp.
//!
//! - `make`: the pin, the copies, the manifest, the verification, the rename (`backup_now`).
//! - `verify`: opening a backup the way a restore will (`check_dir`), and renaming one that is wrong.
//! - `list`: what is in the backups folder, newest by archive position.
//! - `prune`: retention, and the cut of the live archive.
//! - `schedule`: the nightly time and the missed-run rule.
//!
//! Nothing here reads a setting or writes the system audit: the callers (`auth::System`, the command line, the API)
//! hold those, and pass them in.

pub mod drill;
pub mod line;
pub mod list;
pub mod make;
pub mod manifest;
pub mod names;
pub mod offsite;
pub mod oldmaster;
pub mod prune;
pub mod restore;
pub mod schedule;
pub mod sha;
pub mod swap;
pub mod verify;

use std::fmt;
use std::path::{Path, PathBuf};

/// The folder backups are kept in, inside the data directory.
pub const FOLDER: &str = "backups";
/// The fixed margin the free-space check keeps (self-configuration's reserve file is a later step): a backup is
/// refused unless the files it will write and this margin fit in the free space of the folder's file system.  The
/// margin covers both the safety margin and the reserve that backups never eat into.
pub const FREE_MARGIN_BYTES: u64 = 32 * 1024 * 1024;
/// What a backup of an open database holds besides its files (never counted in the free-space check).
pub const OPEN_KEY_FILE: &str = "KEY";
pub const MANIFEST_FILE: &str = "MANIFEST";
pub const SUMS_FILE: &str = "SHA256SUMS";
/// Where the reason the last attempt for a database failed is kept (replaced by the next failure, removed by the
/// next success).
pub const LAST_FAILURE: &str = "LAST-FAILURE";
/// The test hook that LOWERS the free space the check sees (never raises it).
pub const FREE_BYTES_ENV: &str = "WMV_BACKUP_FREE_BYTES";

/// The backups folder of a data directory.
pub fn root_of(data_dir: &Path) -> PathBuf {
    data_dir.join(FOLDER)
}

/// What a backup call could not do, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// Another backup, verify or prune of the database holds its lock.
    Busy,
    /// Not enough free space: nothing was written.
    Space { needed: u64, free: u64 },
    /// The name or the stamp is not one (a strict pattern), or the thing asked for is not there.
    NotFound,
    /// A rule refused it (a keep-min of 0, an unknown setting value ...).
    Refused,
    /// The backup was made and did not verify, or the work failed: nothing is left of it.
    Failed,
    /// It could not be checked (the key is not available, an i/o error).
    Unchecked,
    /// `restore.not_found`: no prepared copy with that id for that database.
    RestoreNotFound,
    /// `restore.expired`: the prepared copy is older than 24 hours.
    RestoreExpired,
    /// `restore.replaced`: a later prepare replaced it.
    RestoreReplaced,
    /// `restore.time_ambiguous`: a zoneless local time that repeats or does not exist.
    TimeAmbiguous,
    /// `restore.time_range`: before the oldest usable backup, or in the future.
    TimeRange,
    /// `restore.gap`: the segments do not chain; the frames `from` to `to` are missing.
    Gap { from: u64, to: u64 },
    /// `restore.master_key`: the backup needs another master key (its id).
    MasterKey { id: String },
    /// `restore.ledger`: the erasure ledger cannot be read.
    Ledger,
    /// `db.exists`: `--as` names a database that exists.
    Exists,
}

impl Kind {
    /// The registry code the API answers with (`area.code`).
    pub fn code(&self) -> &'static str {
        match self {
            Kind::NotFound => "backup.not_found",
            Kind::Busy => "backup.busy",
            Kind::Space { .. } => "backup.space",
            Kind::Refused | Kind::Failed | Kind::Unchecked => "backup.failed",
            Kind::RestoreNotFound => "restore.not_found",
            Kind::RestoreExpired => "restore.expired",
            Kind::RestoreReplaced => "restore.replaced",
            Kind::TimeAmbiguous => "restore.time_ambiguous",
            Kind::TimeRange => "restore.time_range",
            Kind::Gap { .. } => "restore.gap",
            Kind::MasterKey { .. } => "restore.master_key",
            Kind::Ledger => "restore.ledger",
            Kind::Exists => "db.exists",
        }
    }

    /// The HTTP status of the code (api.md: exists 409, expired 410, not found 404).
    pub fn status(&self) -> u16 {
        match self {
            Kind::NotFound | Kind::RestoreNotFound => 404,
            Kind::Busy | Kind::Gap { .. } | Kind::MasterKey { .. } | Kind::Ledger | Kind::Exists => 409,
            Kind::RestoreExpired | Kind::RestoreReplaced => 410,
            Kind::TimeAmbiguous | Kind::TimeRange => 422,
            Kind::Space { .. } => 507,
            Kind::Refused | Kind::Failed | Kind::Unchecked => 500,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupError {
    pub kind: Kind,
    pub message: String,
}

impl BackupError {
    pub fn new(kind: Kind, message: impl Into<String>) -> BackupError {
        BackupError { kind, message: message.into() }
    }
    pub fn failed(message: impl Into<String>) -> BackupError {
        BackupError::new(Kind::Failed, message)
    }
}

impl fmt::Display for BackupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for BackupError {}

impl From<crate::Error> for BackupError {
    fn from(e: crate::Error) -> BackupError {
        BackupError::failed(e.to_string())
    }
}
impl From<store::Error> for BackupError {
    fn from(e: store::Error) -> BackupError {
        BackupError::failed(e.to_string())
    }
}
impl From<journal::JournalError> for BackupError {
    fn from(e: journal::JournalError) -> BackupError {
        BackupError::failed(e.to_string())
    }
}
impl From<std::io::Error> for BackupError {
    fn from(e: std::io::Error) -> BackupError {
        BackupError::failed(crate::master::reason(&e))
    }
}

/// A database pinned for a backup (`Database::backup_pin`).
pub struct Pin {
    pub data: store::BackupPin,
    pub audit: journal::audit::AuditPin,
    pub archive: journal::archive::Position,
    /// The position the data file records for itself at the pin.
    pub state_seq: u64,
    pub taken_ms: u64,
}

/// One database's lock for backup, verify and prune (and, later, restore, drill and off-site copy): taken without
/// waiting, held until dropped.  It is a file lock, so another process and a crashed holder are both covered.
pub struct DbLock {
    _file: std::fs::File,
}

/// Takes the lock of database `name`; `Busy` when another holds it.
pub fn lock(root: &Path, name: &str) -> Result<DbLock, BackupError> {
    use std::os::unix::fs::OpenOptionsExt;
    if !names::valid_db_name(name) {
        return Err(BackupError::new(Kind::NotFound, format!("{} is not a database name", name)));
    }
    let dir = root.join(".locks");
    std::fs::create_dir_all(&dir)?;
    let f = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o600).open(dir.join(format!("{}.lock", name)))?;
    if !oslayer::try_lock_exclusive(&f) {
        return Err(BackupError::new(Kind::Busy, format!("a backup, verification or prune of {} is running now: try again when it has ended", name)));
    }
    Ok(DbLock { _file: f })
}

/// As `lock`, but WAITS (polling, at most `max_wait`) while another backup, verification or prune of the database holds it; after that long
/// the answer is the `Busy` one.  For the work of a key rotation, which must not stop because a nightly backup happens to be running.
pub fn lock_waiting(root: &Path, name: &str, max_wait: std::time::Duration) -> Result<DbLock, BackupError> {
    let start = std::time::Instant::now();
    loop {
        match lock(root, name) {
            Err(e) if e.kind == Kind::Busy && start.elapsed() < max_wait => std::thread::sleep(std::time::Duration::from_millis(100)),
            r => return r,
        }
    }
}

/// The `NAME/` folder of a database's backups.
pub fn db_dir(root: &Path, name: &str) -> PathBuf {
    root.join(name)
}

/// The paths of a backup folder's four database files (`dir/NAME.wmv` ...).  A backup made before the product was renamed holds
/// its data file as `NAME.tfmd` (clarification (f)): when `NAME.wmv` is not there and `NAME.tfmd` is, that is the data file.
pub fn paths_in(dir: &Path, name: &str) -> crate::Paths {
    crate::Paths::of_existing(&dir.join(name))
}

/// True when `base` names a file inside a backup: its folder holds a `MANIFEST`, or it is a backup folder
/// (`STAMP`, `FAILED-STAMP`, `STAMP.partial`) of a `backups` folder.  A database is never opened there
/// (backup design 1 [B 18]).
pub fn is_inside_a_backup(base: &Path) -> bool {
    let Some(dir) = base.parent() else { return false };
    let dir = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
    if std::fs::symlink_metadata(dir.join(MANIFEST_FILE)).is_ok() {
        return true;
    }
    let canon = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let folder = canon.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = folder.strip_suffix(names::PARTIAL_SUFFIX).unwrap_or(&folder);
    let is_stamp = names::parse_folder(stem).is_some();
    let under_backups = canon.parent().and_then(|p| p.parent()).and_then(|p| p.file_name()).is_some_and(|n| n == FOLDER);
    is_stamp && under_backups
}
