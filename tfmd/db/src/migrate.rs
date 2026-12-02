// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The move from storage format 1 to storage format 2 (`cleanroom/shared/storage-step.md`
//! section 1).  The machinery is stage S1's (a new file built beside the old one, verified by a
//! separate reading pass, a new archive, the old files kept); the transform is stage S2's: the
//! fixed keyspaces in one numbering with one record kind each, `file/1` records in place of the
//! catalog rows and definitions, files and their indexes renumbered (`layout`).  What a later
//! stage changes (the stored forms of dates and times, the keys, the settings) it adds to the
//! transform and to the verification, which re-derives the layout from the old file itself.
//!
//! ## The order of the steps, and why a crash at any point is safe
//!
//! Files of database `NAME` (data, key, audit, archive): `NAME.wmv`, `.key`, `.audit`,
//! `.wal-archive`.  The move makes `NAME.wmv.new`, `NAME.wal-archive.new` and `NAME.audit.new`
//! beside them, a backup directory `NAME.format1/`, and then renames.  `STEPS` is the order:
//!
//! 1. `check` - the old files are read through READ-ONLY connections.  Nothing is written.
//! 2. `build-data`, `build-archive`, `verify`, `checkpoint`, `build-audit`, `sync` - the three
//!    `.new` files are built and fsynced; `verify` compares every key and value of
//!    `NAME.wmv.new` with the old file, each read by its own connection.  The only change to a
//!    live format-1 file is `checkpoint` (the write-ahead log folded into its file, which keeps
//!    every row and every byte of content the old build would read): a format-1 database stays
//!    openable by the previous build until step 4.
//!    `sync` ends by writing `NAME.move-ready`, a marker (itself fsynced) that holds a digest of
//!    each of the three `.new` files: only a marker that is there, whole, and matches them says
//!    that the `.new` files are complete.  Every later step that trusts a `.new` file (a resumed
//!    move, `finish_pending`) checks it against the marker first.
//! 3. `backup-copy`, `backup-publish` - the four old files are copied, after the checkpoint and
//!    under their ORIGINAL names, into `NAME.format1.partial/`, compared with the live files,
//!    fsynced, and the directory is renamed to `NAME.format1`.  The rename is the mark that the
//!    backup is whole: a directory with the final name is never partly written.
//! 4. `commit` - `NAME.wmv.new` is renamed over `NAME.wmv`.  This ONE rename is the commit
//!    point: before it the live database is the format-1 database, byte for byte (the four old
//!    files; at most a partial or complete set of `.new` files and the backup beside them);
//!    after it the data file is a complete, verified format-2 file.
//! 5. `finish-archive`, `finish-audit` - `NAME.wal-archive.new` and `NAME.audit.new` replace the
//!    old ones.  A crash between 4 and 5 leaves format-2 data with the old journals still under
//!    their names and the new ones beside them, both complete and verified before the commit;
//!    every open of a format-2 file (`finish_pending`) completes the renames FIRST, before it
//!    opens a journal, so nothing ever runs against a mixed set.
//!
//! What the next attempt does with what a crash left (`move_database`, `ensure`):
//! - data file in format 1, no backup directory: whatever `.new` files and `.partial` directory
//!   exist are from a build that never reached the commit; they are deleted and the move starts
//!   again (the live files were never changed);
//! - data file in format 1, backup directory present, the live files byte-equal to the backup,
//!   the three `.new` files present, the marker whole and matching them, and the data one
//!   verifying against the old data: the crash was between 3 and 4; the move goes straight to
//!   `commit`.  Without the marker the `.new` files are deleted and built again;
//! - data file in format 2 and `.new` journals present: the crash was in 5.  A journal is
//!   replaced only when the one in place is still the format-1 one and the `.new` matches the
//!   marker and is what this move builds (a new archive with the old one's head as its base and
//!   no frame; an audit journal that verifies and declares format 2); anything else is refused,
//!   naming the file.  With no `.new` archive and a format-1 archive in place, the archive is
//!   built again from the old one's head;
//! - a backup directory that is NOT a copy of the live files is never overwritten or deleted:
//!   the move refuses and names it.
//!
//! The format-1 files are opened read-only until `checkpoint`; no row of them is ever written.
//!
//! ## The crash knob
//!
//! In a DEBUG build `WMV_TEST_CRASH_AT=<step name>` makes the process abort at the start of
//! that step.  The code that reads the variable is compiled only under `cfg(debug_assertions)`:
//! a release build has no code path, and not even the name, of it (the tests check the binary).

use crate::dates::{FieldCount, FileCounts, MoveKeys};
use crate::layout::{self, Layout, Routed};
use crate::master::reason;
use crate::keyfile::{self, KeyFile};
use crate::{read_key_file, take_lock, Error, Paths, Result};
use catalog::filerec;
use catalog::legacy;
use crypto::SecretKey;
use journal::archive::{self, Archive, LegacyHead};
use journal::audit::{self, Action, AuditJournal, Entry, Outcome as AuditOutcome};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use store::{ks, Access, Batch, Keyspace, KeyspaceCount, RawFile, RawRow, SqlStore, FORMAT};

/// The steps in the order they run, with what each does (`wmv db migrate --list-steps` prints
/// the names).  `build-data-midway` is inside `build-data`: after its first batch is committed.
pub const STEPS: &[(&str, &str)] = &[
    ("check", "read the old files read-only: the layout (files, aliases, lists, keyspaces), counts, refusing conditions, free space; nothing is written"),
    ("hold-pull", "(a database other than the system database) the system database has moved and holds this database's old switches; they were read from its holding record and nothing of this database is built yet"),
    ("build-data", "stream every keyspace of the old data file through the layout into NAME.wmv.new, in bounded batches"),
    ("build-data-midway", "(inside build-data) once the first batch is committed to NAME.wmv.new"),
    ("build-archive", "make NAME.wal-archive.new: a new archive that continues the old one's frame numbers and hash chain"),
    ("verify", "read the old data file and NAME.wmv.new on their own connections: every row the layout gives is in the new file as it should be, and the new file holds nothing else"),
    ("checkpoint", "fold the write-ahead logs of the old data file and audit journal into those files"),
    ("build-audit", "copy the audit journal to NAME.audit.new and append the entry that records the move and the entry that anchors the new archive's base"),
    ("build-key", "write NAME.key.new, the key file version 2 (the database's id, its key, the field root stored as generation 1, and the system database's own keys), and read it back"),
    ("sync", "fsync the new files, hand them to the old files' owner, and write NAME.move-ready (a digest of each)"),
    ("backup-copy", "copy the four old files, under their own names, into NAME.format1.partial/ (a database in format 2: NAME.format2.partial/)"),
    ("backup-publish", "rename that directory to NAME.format1 (format 2: NAME.format2)"),
    ("commit", "rename NAME.wmv.new over NAME.wmv: from here the database is in format 3"),
    ("finish-archive", "rename NAME.wal-archive.new over NAME.wal-archive"),
    ("finish-audit", "rename NAME.audit.new over NAME.audit"),
    ("finish-key", "keep the old key file as NAME.key.prev and rename NAME.key.new over NAME.key"),
];

/// Rows per batch and the most bytes of one batch (a single larger row is a batch of its own).
const BATCH_ROWS: usize = 1000;
const BATCH_BYTES: usize = 4 << 20;
/// The most fraction digits a stored time keeps in format 2 (`HHMMSSCC`).
const MAX_FRACTION_DIGITS: usize = 2;

/// Marks the start of a step; in a debug build `WMV_TEST_CRASH_AT` names the step to die at.
fn step(name: &str) {
    debug_assert!(STEPS.iter().any(|(n, _)| *n == name), "unknown step {}", name);
    #[cfg(debug_assertions)]
    if text::wmvenv::var("WMV_TEST_CRASH_AT").is_some_and(|v| v == name) {
        std::process::abort();
    }
}

/// What the move is told besides the database.  The fields are for the tests of this crate.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Move although refusing conditions were found (the identity transform loses nothing, which
    /// is the only reason a test may).  The command line never sets it.
    #[doc(hidden)]
    pub ignore_refusals: bool,
    /// Pretend this many bytes are free (the free-space check).
    #[doc(hidden)]
    pub free_override: Option<u64>,
    /// The root every encrypted field's key derives from (the master key's): the move opens an
    /// encrypted date with it, rewrites it and seals it again with the same key.  Without it a
    /// file with an encrypted date, time or datetime field refuses the move.
    pub field_root: Option<SecretKey>,
    /// The old switches the system database holds for this database (`held_for`): taken into the
    /// database's settings record.  None: there are none.
    pub held: Option<Vec<(String, String)>>,
    /// The master key: the move writes the key file version 2 under it (the field root's and the system keys'
    /// generation 1 are derived from it once, here, and never again).  The move refuses without it.
    pub master: Option<SecretKey>,
}

/// What the move needs on the file system, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpaceNeed {
    pub new_files: u64,
    pub backup: u64,
    pub headroom: u64,
}

impl SpaceNeed {
    /// `data` and `audit` are the sizes of those files (write-ahead log included), `archive` and
    /// `key` the other two: the new data file and the audit copy are about the size of the old
    /// ones, the backup is a copy of all four, and some room is left over.
    pub fn of(data: u64, audit: u64, archive: u64, key: u64) -> SpaceNeed {
        let new_files = data + audit + 4096;
        let backup = data + audit + archive + key;
        let headroom = ((data + audit) / 10).max(16 << 20);
        SpaceNeed { new_files, backup, headroom }
    }

    pub fn total(&self) -> u64 {
        self.new_files + self.backup + self.headroom
    }

    /// Err with the numbers when `free` is not enough.
    pub fn check(&self, free: u64, dir: &Path) -> std::result::Result<(), String> {
        if free >= self.total() {
            return Ok(());
        }
        Err(format!(
            "not enough free space in {}: the move needs {} bytes (new files {}, backup copy {}, headroom {}) and {} are free",
            dir.display(),
            self.total(),
            self.new_files,
            self.backup,
            self.headroom,
            free
        ))
    }
}

/// The state of `NAME.format1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupState {
    Absent,
    /// Present, and its four files are byte-for-byte the live ones.
    SameAsLive,
    /// Present and not a copy of the live files.
    Different,
}

/// Everything the dry run learns, and what the move uses.
#[derive(Debug, Clone)]
pub struct Plan {
    pub name: String,
    pub format: u32,
    pub data_bytes: u64,
    pub audit_bytes: u64,
    pub archive_bytes: u64,
    pub key_bytes: u64,
    /// Every keyspace that holds a row, with a label of what it is.
    pub keyspaces: Vec<(KeyspaceCount, String)>,
    pub archive: Option<LegacyHead>,
    /// The archive position the data file records (`archive.seq`).
    pub applied: u64,
    pub audit_entries: u64,
    /// What stops the move (it is refused with these, and nothing is changed).
    pub refusals: Vec<String>,
    /// What the move does not look into (it is not a reason to refuse).
    pub notes: Vec<String>,
    /// What the move makes of the old layout (None for a file that is not in format 1).
    pub layout: Option<Layout>,
    /// Values the move cannot carry and keeps whole in `QUARANTINE`.
    pub quarantined: u64,
    pub space: SpaceNeed,
    pub free: Option<u64>,
    pub space_error: Option<String>,
    pub backup: BackupState,
    pub backup_dir: PathBuf,
    /// What the move does to the values of each date, time and datetime field.
    pub dates: Vec<DateLine>,
    /// The stored computed fields computed again, per file.
    pub recomputes: Vec<RecomputeLine>,
    /// What the move does to the values of each encrypted field (sealed again in format 2).
    pub enc: Vec<EncLine>,
    /// The ids written in NFC, and the refs by id that follow them, per file.
    pub ids: Vec<IdLine>,
    /// Values that look sealed (`e1:`, `e2:`) at a position that is not encrypted (`ids` is their count).
    pub stray: Vec<IdLine>,
}

/// What the move does to the values of one encrypted field (counted by the dry run).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncLine {
    pub file: String,
    pub field: String,
    pub count: crate::dates::EncCount,
}

/// The record ids of one file that are not in NFC (the move writes them in NFC, and the refs by id
/// that name them, their index entries and their encrypted values follow).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdLine {
    pub file: String,
    pub ids: u64,
    pub examples: Vec<String>,
    /// Values of refs by id that were not in NFC.
    pub refs: u64,
}

/// The dry run's (and the report's) text about keys: the encrypted values sealed again, the ids
/// written in NFC, and what the move expires.
pub fn render_keys(enc: &[EncLine], ids: &[IdLine], stray: &[IdLine], expired: &[String]) -> String {
    let mut s = String::new();
    if !stray.is_empty() {
        s.push_str("values that look sealed at a position that is not encrypted (the move does not know what they are and carries each exactly as it is):\n");
        for i in stray {
            s.push_str(&format!("  {}: {} value(s) (e.g. record {})\n", i.file, i.ids, i.examples.join(", ")));
        }
    }
    if !enc.is_empty() {
        s.push_str("encrypted fields (every value is opened and sealed again in format 2, bound to the file, the field and the record; a value that does not open refuses the move):\n");
        for e in enc {
            let c = &e.count;
            s.push_str(&format!("  {}.{}: {} value(s) sealed again", e.file, e.field, c.resealed));
            if c.plaintext > 0 {
                s.push_str(&format!(
                    "; {} value(s) were stored in the clear in an encrypted field (e.g. {}) and are sealed now",
                    c.plaintext,
                    c.plaintext_ids.join(", ")
                ));
            }
            s.push('\n');
        }
    }
    if !ids.is_empty() {
        let total: u64 = ids.iter().map(|i| i.ids).sum();
        s.push_str(&format!(
            "record ids written in NFC ({}): a sealed value is bound to its record id, so each is opened with the id it has and sealed again under the NFC one; refs by id, index entries and the move's own checks follow\n",
            total
        ));
        for i in ids {
            let eg = if i.examples.is_empty() { String::new() } else { format!(" (e.g. {})", i.examples.join(", ")) };
            s.push_str(&format!("  {}: {} id(s){}, {} ref value(s) written in NFC\n", i.file, i.ids, eg, i.refs));
        }
    }
    if !expired.is_empty() {
        s.push_str(&format!(
            "bulk records expired ({}): sealed under format-1 keys and made against the stored bytes of format 1, they cannot be carried; each is kept whole in QUARANTINE and an undo or a run of them is refused as expired\n",
            expired.len()
        ));
        for e in expired {
            s.push_str(&format!("  {}\n", e));
        }
    }
    s
}

/// What the move does to the values of one date, time or datetime field (counted by the dry run).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DateLine {
    pub file: String,
    pub field: String,
    pub ty: &'static str,
    pub encrypted: bool,
    pub count: FieldCount,
}

/// The stored computed fields of one file, computed again from the rewritten values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecomputeLine {
    pub file: String,
    pub fields: Vec<String>,
    pub records: u64,
    /// Records whose stored computed values changed.
    pub changed: u64,
    pub failed: u64,
    pub first_error: Option<String>,
}

/// The dry run's (and the report's) text about dates, times and datetimes: what is rewritten, what
/// stays, what is computed again, and the ISO literals a person wrote.
pub fn render_dates(dates: &[DateLine], recomputes: &[RecomputeLine], uses: &[layout::IsoUse]) -> String {
    let mut s = String::new();
    if !dates.is_empty() {
        s.push_str("dates, times and datetimes (stored from now on as YYYYMMDD, HHMMSSCC and YYYYMMDDHHMMSSCC in UTC; every value that is valid ISO is rewritten, an invalid one stays as it is):\n");
        for d in dates {
            let c = &d.count;
            s.push_str(&format!("  {}.{} ({}{}): {} value(s) rewritten, {} not valid and left as they are", d.file, d.field, d.ty, if d.encrypted { ", encrypted" } else { "" }, c.rewritten, c.invalid));
            if !c.invalid_ids.is_empty() {
                s.push_str(&format!(" (e.g. {})", c.invalid_ids.join(", ")));
            }
            if c.became_valid > 0 {
                s.push_str(&format!("; {} of those read as a valid {} in the new form (digits that were not a {} before)", c.became_valid, d.ty, d.ty));
            }
            s.push('\n');
        }
    }
    for r in recomputes {
        s.push_str(&format!(
            "stored computed fields of {} ({}): computed again from the rewritten values: {} record(s), {} changed{}\n",
            r.file,
            r.fields.join(", "),
            r.records,
            r.changed,
            if r.failed > 0 { format!(", {} could not be computed and keep their old value ({})", r.failed, r.first_error.as_deref().unwrap_or("")) } else { String::new() }
        ));
    }
    if !uses.is_empty() {
        s.push_str(&format!(
            "ISO date and time literals in deployed source, forms, saved queries, jobs and saved views ({} place(s)): a query and the API read an ISO literal as the value it names, and BASIC comparisons convert it, so they keep their meaning; read each (a program that builds or splits a date as text needs the digits)\n",
            uses.len()
        ));
        for u in uses {
            s.push_str(&format!("  {}: {}\n", u.place, u.literals.join(", ")));
        }
    }
    s
}

impl Plan {
    /// The text `render_dates` makes of this plan.
    pub fn dates_text(&self) -> String {
        render_dates(&self.dates, &self.recomputes, self.layout.as_ref().map_or(&[][..], |l| &l.iso_uses))
    }

    /// The text `render_keys` makes of this plan.
    pub fn keys_text(&self) -> String {
        render_keys(&self.enc, &self.ids, &self.stray, self.layout.as_ref().map_or(&[][..], |l| &l.expired_bulk))
    }

    pub fn rows(&self) -> u64 {
        self.keyspaces.iter().map(|(k, _)| k.rows).sum()
    }

    pub fn bytes(&self) -> u64 {
        self.keyspaces.iter().map(|(k, _)| k.bytes).sum()
    }

    /// True when the move would go ahead.
    pub fn can_move(&self) -> bool {
        (self.format == 1 || self.format == 2) && self.refusals.is_empty() && self.space_error.is_none() && self.backup != BackupState::Different
    }

    /// The dry run's text.
    pub fn render(&self) -> String {
        let mut s = String::new();
        let n = &self.name;
        if self.format >= FORMAT {
            s.push_str(&format!("{} is in storage format {}: there is nothing to move\n", n, self.format));
            return s;
        }
        s.push_str(&format!("{} is in storage format {}; this build uses format {}\n", n, self.format, FORMAT));
        s.push_str(&format!(
            "files: {}.wmv {} bytes, {}.audit {} bytes ({} entries), {}.wal-archive {} bytes, {}.key {} bytes\n",
            n, self.data_bytes, n, self.audit_bytes, self.audit_entries, n, self.archive_bytes, n, self.key_bytes
        ));
        if let Some(a) = &self.archive {
            s.push_str(&format!(
                "archive: {} frame(s), head {}; the new archive continues from frame {} (head {}){}{}\n",
                a.last_seq,
                crypto::to_hex(&a.head),
                a.live_seq,
                crypto::to_hex(&a.live_head),
                if a.last_seq > a.live_seq {
                    format!(" ({} frame(s) at its end, commits the store refused and their abort frames, changed nothing and are not carried over)", a.last_seq - a.live_seq)
                } else {
                    String::new()
                },
                if a.torn_bytes > 0 { format!(" ({} torn bytes at its end, a batch that was never applied, are not carried over)", a.torn_bytes) } else { String::new() }
            ));
        }
        s.push_str(&format!("keyspaces (format {}, and what each becomes in format {}):\n", self.format, FORMAT));
        s.push_str(&format!("  {:>12}  {:>10}  {:>12}  {}\n", "keyspace", "rows", "bytes", "holds -> becomes"));
        for (k, label) in &self.keyspaces {
            let becomes = match &self.layout {
                Some(l) => becomes(l, k),
                None if k.ks == ks::ACTION_CONFIRMATIONS => "ACTION_CONFIRMATIONS (the idem/ rows go to IDEMPOTENCY, the ops/ rows to OPERATIONS)".to_string(),
                None => format!("keyspace {} as it is", k.ks),
            };
            s.push_str(&format!("  {:>12}  {:>10}  {:>12}  {} -> {}\n", k.ks, k.rows, k.bytes, label, becomes));
        }
        s.push_str(&format!("  total: {} rows, {} bytes; {} value(s) quarantined\n", self.rows(), self.bytes(), self.quarantined));
        if let Some(l) = &self.layout {
            s.push_str(&render_layout(l));
        }
        s.push_str(&self.dates_text());
        s.push_str(&self.keys_text());
        s.push_str(&format!("the key file is made again as version 2, the archive starts a new file whose header names the database's id and the database key's generation, and one audit entry records the move\nold files are kept, under their own names, in {}\n", self.backup_dir.display()));
        match self.backup {
            BackupState::Absent => {}
            BackupState::SameAsLive => s.push_str("  (it exists already and is a copy of the current files: it is reused)\n"),
            BackupState::Different => s.push_str("  (it exists already and is NOT a copy of the current files: the move refuses to touch it)\n"),
        }
        match (self.free, &self.space_error) {
            (_, Some(e)) => s.push_str(&format!("space: {}\n", e)),
            (Some(f), None) => s.push_str(&format!("space: needs {} bytes, {} free: enough\n", self.space.total(), f)),
            (None, None) => s.push_str(&format!("space: needs {} bytes; the free space cannot be read here\n", self.space.total())),
        }
        for note in &self.notes {
            s.push_str(&format!("note: {}\n", note));
        }
        s.push_str("steps:\n");
        for (name, what) in STEPS {
            s.push_str(&format!("  {:<18} {}\n", name, what));
        }
        if self.refusals.is_empty() && self.can_move() {
            s.push_str("nothing blocks the move\n");
        } else {
            s.push_str("the move would be REFUSED:\n");
            for r in &self.refusals {
                s.push_str(&format!("  - {}\n", r));
            }
            if self.backup == BackupState::Different {
                s.push_str(&format!("  - {} exists and is not a copy of the current files: move it aside\n", self.backup_dir.display()));
            }
        }
        s
    }
}

/// What a finished move did.
#[derive(Debug, Clone)]
pub struct Report {
    pub name: String,
    pub keyspaces: usize,
    pub rows: u64,
    pub bytes: u64,
    pub archive_frames: u64,
    pub archive_head: [u8; 32],
    pub backup_dir: PathBuf,
    /// The move went on from what an earlier attempt had built.
    pub resumed: bool,
    /// Values kept whole in `QUARANTINE`.
    pub quarantined: u64,
    /// What the layout dropped or renamed (the dry run's text for them): the aliases with every
    /// place that names each, the renamed saved lists, the fields that shared a position.
    pub layout_text: String,
}

impl Report {
    pub fn render(&self) -> String {
        format!(
            "moved {} to storage format {}: {} rows in {} keyspaces ({} bytes); {} value(s) quarantined; the new archive continues from frame {} (head {}); the old files are in {}{}\n{}",
            self.name,
            FORMAT,
            self.rows,
            self.keyspaces,
            self.bytes,
            self.quarantined,
            self.archive_frames,
            crypto::to_hex(&self.archive_head),
            self.backup_dir.display(),
            if self.resumed { " (completed from an earlier attempt)" } else { "" },
            self.layout_text
        )
    }
}

/// What a format-1 keyspace becomes, in a few words.
fn becomes(l: &Layout, k: &KeyspaceCount) -> String {
    match k.ks {
        legacy::V1_CATALOG => format!("FILES: {} file/1 record(s) in all", l.files.len()),
        legacy::V1_DEFS => "merged into the file/1 records".to_string(),
        n if l.is_fixed_v1(n) => layout::destinations(l, n),
        n if n & 0x8000_0000 != 0 => match l.route(RawRow { ks: n, key: Vec::new(), value: Vec::new() }) {
            Routed::Put(r) => format!("keyspace {} (an index)", r.ks),
            // an index on a date, time or datetime (or on a stored computed field over them): made again from the records
            Routed::Consumed => legacy::v1_split_index_ks(n)
                .and_then(|(fks, fid)| l.new_index_ks(fks, fid))
                .map_or_else(|| "QUARANTINE".to_string(), |ks| format!("keyspace {} (an index, made again from the rewritten values)", ks)),
            _ => "QUARANTINE".to_string(),
        },
        n => match l.route(RawRow { ks: n, key: Vec::new(), value: Vec::new() }) {
            Routed::Put(r) => format!("keyspace {}", r.ks),
            _ => "QUARANTINE".to_string(),
        },
    }
}

/// The part of the dry run (and of the report of a move) that says what is dropped, renamed or
/// kept apart: the aliases with every place that names each, the saved lists renamed, the SD
/// import facts the catalog no longer holds, the fields that shared a position.
pub fn render_layout(l: &Layout) -> String {
    let mut s = String::new();
    s.push_str(&format!("files: {} file/1 record(s) replace the catalog rows and definitions (each file moves up {} keyspace numbers; its indexes with it)\n", l.files.len(), ks::FIRST_USER - legacy::V1_FIRST_USER));
    for f in &l.files {
        s.push_str(&format!("  {}: keyspace {} -> {}{}\n", f.name, f.old_ks, f.new_ks, if f.def.is_none() { " (no description of its fields)" } else { "" }));
    }
    let aliases: Vec<&layout::DroppedAlias> = l.files.iter().flat_map(|f| f.aliases.iter()).collect();
    if aliases.is_empty() {
        s.push_str("aliases dropped: none\n");
    } else {
        s.push_str(&format!("aliases dropped ({}): format 2 has none; each is kept whole in QUARANTINE, with the places that name it\n", aliases.len()));
        for a in aliases {
            let mut extra = Vec::new();
            if let Some(h) = &a.heading {
                extra.push(format!("heading {:?}", h));
            }
            if let Some(w) = a.width {
                extra.push(format!("width {}", w));
            }
            if let Some(p) = &a.pattern {
                extra.push(format!("pattern {:?}", p));
            }
            s.push_str(&format!("  {} alias {} of {}{}\n", a.file, a.alias, a.field, if extra.is_empty() { String::new() } else { format!(" ({})", extra.join(", ")) }));
            if a.referrers.is_empty() {
                s.push_str("    named by: nothing found\n");
            } else {
                for r in &a.referrers {
                    s.push_str(&format!("    named by: {}\n", r));
                }
            }
        }
    }
    if !l.dropped_found.is_empty() {
        s.push_str(&format!(
            "positions that hold data and have no field ({} file(s)): format 1 does not say which held a field that was dropped, so each is taken as dropped and is never given to a new field\n",
            l.dropped_found.len()
        ));
        for (file, ps) in &l.dropped_found {
            s.push_str(&format!("  {}: position(s) {}\n", file, ps.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ")));
        }
    }
    if !l.renamed_names.is_empty() {
        s.push_str(&format!("names renamed ({}): the dot means \"a member of\", so a name holds none and a dot is written _\n", l.renamed_names.len()));
        for r in &l.renamed_names {
            let label = if r.kind == "file" { "file".to_string() } else { format!("{} in {}", r.kind, r.file) };
            s.push_str(&format!("  {}: {} -> {}\n", label, r.old, r.new));
            if r.referrers.is_empty() {
                s.push_str("    named by (outside the catalog): nothing found\n");
            }
            for x in &r.referrers {
                s.push_str(&format!("    named by: {}\n", x));
            }
        }
        for x in &l.rewritten {
            s.push_str(&format!("  rewritten in the catalog: {}\n", x));
        }
    }
    if !l.dotted_programs.is_empty() {
        s.push_str(&format!("programs named with a dot ({}): not renamed - their sources and callers need `wmv basic convert`; until then the program and its approval keep working under the old name\n", l.dotted_programs.len()));
        for p in &l.dotted_programs {
            s.push_str(&format!("  {}: convert it with `wmv basic convert`, then deploy it and approve the new source\n", p));
        }
    }
    if !l.renamed_lists.is_empty() {
        s.push_str(&format!("saved lists renamed ({}): a name holds no dot, so a dot is written _\n", l.renamed_lists.len()));
        for r in &l.renamed_lists {
            s.push_str(&format!("  {}: {} -> {}\n", r.owner, r.old, r.new));
        }
    }
    for f in &l.files {
        for n in &f.notes {
            s.push_str(&format!("note: {}\n", n));
        }
        if let Some(sd) = &f.sd {
            s.push_str(&format!(
                "SD import of {}: records written {}, next sequential id {} (kept as the file's counter), flags {}, trigger {:?}: the rest is not kept in the catalog (kept whole in QUARANTINE)\n",
                sd.file, sd.records_written, sd.next_seq, sd.flags, sd.trigger
            ));
        }
    }
    for o in &l.orphans {
        let why = String::from_utf8_lossy(&o.value).into_owned();
        s.push_str(&format!("not carried: {}\n", why.chars().take(160).collect::<String>()));
    }
    if !l.settings.lines.is_empty() {
        s.push_str("settings and state:\n");
        for line in &l.settings.lines {
            s.push_str(&format!("  {}\n", line));
        }
    }
    s
}

/// What `migrate_database` found or did.
#[derive(Debug)]
pub enum Outcome {
    /// Already in this build's format.
    Current,
    /// The dry run.
    Planned(Box<Plan>),
    Moved(Report),
}

/// The paths of the files the move makes.
struct Names {
    data_new: PathBuf,
    archive_new: PathBuf,
    audit_new: PathBuf,
    key_new: PathBuf,
    /// Where a move from storage format 1 keeps the old files (`NAME.format1`) and builds that copy.
    backup: PathBuf,
    partial: PathBuf,
    /// The same for the move from storage format 2 (`NAME.format2`).
    backup_v2: PathBuf,
    partial_v2: PathBuf,
    /// The marker that says the four `.new` files are whole.
    ready: PathBuf,
}

fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

impl Names {
    fn of(paths: &Paths) -> Names {
        Names {
            data_new: with_suffix(&paths.data, ".new"),
            archive_new: with_suffix(&paths.archive, ".new"),
            audit_new: with_suffix(&paths.audit, ".new"),
            key_new: keyfile::new_path(paths),
            backup: with_suffix(&paths.base, ".format1"),
            partial: with_suffix(&paths.base, ".format1.partial"),
            backup_v2: with_suffix(&paths.base, ".format2"),
            partial_v2: with_suffix(&paths.base, ".format2.partial"),
            ready: with_suffix(&paths.base, ".move-ready"),
        }
    }

    /// The directory the old files of a database in storage format `format` are kept in.
    fn backup_for(&self, format: u32) -> &Path {
        if format == 1 {
            &self.backup
        } else {
            &self.backup_v2
        }
    }

    fn partial_for(&self, format: u32) -> &Path {
        if format == 1 {
            &self.partial
        } else {
            &self.partial_v2
        }
    }
}

/// `<base>.format1`, where the move from storage format 1 keeps the old files.
pub(crate) fn backup_dir_of(paths: &Paths) -> PathBuf {
    Names::of(paths).backup
}

/// `<base>.format2`, where the move from storage format 2 keeps them.
pub(crate) fn backup_dir_v2_of(paths: &Paths) -> PathBuf {
    Names::of(paths).backup_v2
}

/// Everything an unfinished move may leave beside the database (whether or not it is there).
pub(crate) fn leftovers_of(paths: &Paths) -> Vec<PathBuf> {
    let n = Names::of(paths);
    vec![n.data_new, n.archive_new, n.audit_new, n.key_new, n.ready, n.partial, n.partial_v2]
}

/// Removes the directory of old files a move from format 1 kept, which holds only the four files it put there.
pub(crate) fn remove_backup_dir(paths: &Paths) -> std::result::Result<(), String> {
    let n = Names::of(paths);
    remove_move_dir(paths, &n.backup, "the old files a move kept").map_err(|e| e.to_string())
}

/// The same for the directory the move from format 2 kept.
pub(crate) fn remove_backup_dir_v2(paths: &Paths) -> std::result::Result<(), String> {
    let n = Names::of(paths);
    remove_move_dir(paths, &n.backup_v2, "the old files a move kept").map_err(|e| e.to_string())
}

fn dir_of(paths: &Paths) -> PathBuf {
    paths.base.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."))
}

fn file_err(p: &Path, e: std::io::Error) -> Error {
    Error::File { file: p.to_path_buf(), detail: reason(&e) }
}

fn mv<T>(p: &Path, r: std::io::Result<T>) -> Result<T> {
    r.map_err(|e| file_err(p, e))
}

fn sync_path(p: &Path) -> Result<()> {
    mv(p, File::open(p).and_then(|f| f.sync_all()))
}

/// The size of a file, 0 when it is not there; any other failure to read it is an error.
fn len_of(p: &Path) -> Result<u64> {
    match std::fs::metadata(p) {
        Ok(m) => Ok(m.len()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(file_err(p, e)),
    }
}

fn exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

fn remove_if_present(p: &Path) -> Result<()> {
    match std::fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(file_err(p, e)),
    }
}

fn move_err(m: impl Into<String>) -> Error {
    Error::Move(m.into())
}

/// True when two files hold the same bytes.
fn files_equal(a: &Path, b: &Path) -> std::io::Result<bool> {
    let (mut fa, mut fb) = (File::open(a)?, File::open(b)?);
    if fa.metadata()?.len() != fb.metadata()?.len() {
        return Ok(false);
    }
    let (mut ba, mut bb) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        let n = read_up_to(&mut fa, &mut ba)?;
        let m = read_up_to(&mut fb, &mut bb)?;
        if n != m || ba[..n] != bb[..m] {
            return Ok(false);
        }
        if n == 0 {
            return Ok(true);
        }
    }
}

fn read_up_to(f: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        let k = f.read(&mut buf[n..])?;
        if k == 0 {
            break;
        }
        n += k;
    }
    Ok(n)
}

fn four_files(paths: &Paths) -> [(&Path, &'static str); 4] {
    [(&paths.data, "data"), (&paths.key, "key"), (&paths.audit, "audit"), (&paths.archive, "archive")]
}

fn backup_state(paths: &Paths, backup: &Path) -> Result<BackupState> {
    if !exists(backup) {
        return Ok(BackupState::Absent);
    }
    // A live write-ahead log with content means the live file is not what the backup holds.
    if len_of(&with_suffix(&paths.data, "-wal"))? > 0 || len_of(&with_suffix(&paths.audit, "-wal"))? > 0 {
        return Ok(BackupState::Different);
    }
    for (live, _) in four_files(paths) {
        let Some(file_name) = live.file_name() else { return Ok(BackupState::Different) };
        let copy = backup.join(file_name);
        match files_equal(live, &copy) {
            Ok(true) => {}
            Ok(false) => return Ok(BackupState::Different),
            // A file the directory lacks makes it not a copy; any other failure is an error.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !exists(&copy) => return Ok(BackupState::Different),
            Err(e) => return Err(file_err(&copy, e)),
        }
    }
    Ok(BackupState::SameAsLive)
}

/// A new regular file `dst` (mode 0600, made with `O_CREAT | O_EXCL`: a link planted there is
/// refused, never followed) holding the bytes of `src`, fsynced.
fn copy_new(src: &Path, dst: &Path) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut from = mv(src, File::open(src))?;
    let mut to = mv(dst, std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(dst))?;
    mv(dst, std::io::copy(&mut from, &mut to).and_then(|_| to.sync_all()))?;
    Ok(())
}

// ---- who owns what ---------------------------------------------------------------------------

/// Err with the advice when a process that runs as `euid` would leave the files of a move owned
/// by someone other than `owner`, the user the database's files belong to.  None for `euid`
/// (the system does not say) is let through.
pub fn foreign_owner_check(euid: Option<u32>, owner: u32, name: &str) -> std::result::Result<(), String> {
    match euid {
        Some(e) if e != owner => Err(format!(
            "{} is in storage format 1 and belongs to uid {}, but this process runs as uid {}: moving it here would leave new files that uid {} owns and the service could not open. \
             Run `wmv db migrate {}` (as root it gives the new files back to uid {}), or run this command as uid {}",
            name, owner, e, e, name, owner, owner
        )),
        _ => Ok(()),
    }
}

/// The automatic move of an open: refused (naming `wmv db migrate` and the owner) when the
/// effective user is not the data file's owner.
pub fn refuse_foreign_owner(paths: &Paths, name: &str) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let owner = mv(&paths.data, std::fs::metadata(&paths.data))?.uid();
    foreign_owner_check(oslayer::effective_uid(), owner, name).map_err(move_err)
}

/// Gives `p` to the user and group that own the old data file, when the system allows it (a
/// move run by root must not leave files only root can open).  Not being permitted is not an
/// error: the file stays as it was made.
fn hand_over(paths: &Paths, p: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let like = mv(&paths.data, std::fs::metadata(&paths.data))?;
    let f = mv(p, File::open(p))?;
    match std::os::unix::fs::fchown(&f, Some(like.uid()), Some(like.gid())) {
        Err(e) if e.kind() != std::io::ErrorKind::PermissionDenied => Err(file_err(p, e)),
        _ => Ok(()),
    }
}

// ---- the analysis ----------------------------------------------------------------------------

/// Calls `f` with every row of keyspace `ks`, a page at a time.
pub(crate) fn for_each_row(file: &RawFile, ks: Keyspace, f: &mut dyn FnMut(&RawRow) -> Result<()>) -> Result<()> {
    let mut after: Option<Vec<u8>> = None;
    loop {
        let page = file.page(ks, after.as_deref(), BATCH_ROWS, BATCH_BYTES)?;
        let Some(last) = page.last() else { return Ok(()) };
        after = Some(last.key.clone());
        for row in &page {
            f(row)?;
        }
    }
}

/// The name the key file of the database records (a renamed database keeps the keys it was made
/// with: its encrypted fields were sealed under that name).
fn key_file_name(paths: &Paths) -> Option<String> {
    keyfile::recorded_name(&std::fs::read(&paths.key).ok()?)
}

/// The names the format-1 keys of the database whose files are `paths` may have been derived under: its name
/// now, and the one its key file records.  The live move, the restore of a copy and the move record all take
/// them from here, so they are the same list.
pub(crate) fn v1_names(paths: &Paths, name: &str) -> Vec<String> {
    let mut names = vec![name.to_string()];
    names.extend(key_file_name(paths));
    names
}

/// What a keyspace of storage format 1 holds, in words.
fn label_of(k: Keyspace, l: &Layout) -> String {
    match k {
        1 => "the catalog (one row per file)".into(),
        2 => "sequences".into(),
        3 => "users".into(),
        4 => "settings and state".into(),
        5 => "field definitions".into(),
        6 => "saved select lists".into(),
        7 => "programs, program trust, jobs, audiences, saved views, bulk records".into(),
        18 if l.system => "API tokens".into(),
        19 if l.system => "agent approvals".into(),
        20 if l.system => "the AI helper's records".into(),
        k if k & 0x8000_0000 != 0 => match legacy::v1_split_index_ks(k) {
            Some((file_ks, field)) => match l.file_by_old(file_ks) {
                Some(f) => format!("an index of {} (field id {})", f.name, field),
                None => format!("an index (file keyspace {}, field id {})", file_ks, field),
            },
            None => "an index".into(),
        },
        k => match l.file_by_old(k) {
            Some(f) => format!("the records of {}", f.name),
            None => "records of no catalogued file".into(),
        },
    }
}

/// Reads the old files (read-only) and says what the move would do and what stops it.
fn analyse(paths: &Paths, name: &str, db_key: &SecretKey, opts: &Options) -> Result<Plan> {
    let n = Names::of(paths);
    // The four files are the database's own, not links to somewhere else: a link would send the
    // move's reads and its backup to a file this directory does not hold.
    for (p, _) in four_files(paths) {
        match std::fs::symlink_metadata(p) {
            Ok(m) if m.file_type().is_symlink() => {
                return Err(move_err(format!("{} is a symbolic link: the move does not follow links (put the file itself there)", p.display())));
            }
            Ok(_) => {}
            Err(e) => return Err(file_err(p, e)),
        }
    }
    let old = RawFile::open(&paths.data, db_key, Access::ReadOnly)?;
    let format = old.format()?;
    let sized = |p: &Path| -> Result<u64> { Ok(len_of(p)? + len_of(&with_suffix(p, "-wal"))?) };
    let (data_bytes, audit_bytes, archive_bytes, key_bytes) = (sized(&paths.data)?, sized(&paths.audit)?, len_of(&paths.archive)?, len_of(&paths.key)?);
    let space = SpaceNeed::of(data_bytes, audit_bytes, archive_bytes, key_bytes);
    let dir = dir_of(paths);
    let free = opts.free_override.or_else(|| oslayer::free_bytes(&dir));
    let mut plan = Plan {
        name: name.to_string(),
        format,
        data_bytes,
        audit_bytes,
        archive_bytes,
        key_bytes,
        keyspaces: Vec::new(),
        archive: None,
        applied: 0,
        audit_entries: 0,
        refusals: Vec::new(),
        notes: Vec::new(),
        layout: None,
        quarantined: 0,
        space,
        free,
        space_error: None,
        backup: BackupState::Absent,
        backup_dir: n.backup_for(format).to_path_buf(),
        dates: Vec::new(),
        recomputes: Vec::new(),
        enc: Vec::new(),
        ids: Vec::new(),
        stray: Vec::new(),
    };
    if format >= FORMAT {
        return Ok(plan);
    }
    if format == 2 {
        return analyse_v2(paths, db_key, &old, plan, &n);
    }

    // The layout: which file gets which keyspace, what each file's record says, what is dropped,
    // renamed or kept apart.  The keys open the encrypted dates (a database renamed since its
    // fields were sealed is tried under the name its key file records, too).
    let names = v1_names(paths, name);
    // (the ids of the database and its files derive from the database's key)
    let keys = MoveKeys::new(opts.field_root.clone(), names).with_seed(db_key.clone()).with_held(opts.held.clone().unwrap_or_default());
    let mut layout = Layout::read_with(&old, name == SYSTEM_NAME, &keys)?;
    layout.audit_entries = audit_entry_count(paths, db_key)?;
    plan.keyspaces = old.keyspaces()?.into_iter().map(|k| (k, label_of(k.ks, &layout))).collect();
    plan.refusals.extend(layout.refusals.iter().cloned());
    // What cannot be carried: whole keyspaces no file owns, rows of a fixed keyspace of no kind
    // of its, and the facts the move writes to the quarantine.
    let mut quarantined: u64 = layout.synthetic().iter().filter(|r| r.ks == ks::QUARANTINE).count() as u64;
    for (k, _) in &plan.keyspaces {
        if layout.is_fixed_v1(k.ks) {
            quarantined += layout.moved.iter().filter(|((o, d), _)| *o == k.ks && *d == ks::QUARANTINE).map(|(_, n)| *n).sum::<u64>();
        } else if matches!(layout.route(RawRow { ks: k.ks, key: Vec::new(), value: Vec::new() }), Routed::Quarantine(_)) {
            quarantined += k.rows;
        }
    }
    plan.quarantined = quarantined;
    if quarantined > 0 {
        plan.notes.push(format!("{} value(s) are kept whole in the QUARANTINE keyspace (a JSON record of what and why each is); none is dropped", quarantined));
    }
    let moved_files: Vec<layout::MovedFile> = layout.files.clone();
    plan.layout = Some(layout);

    // Refusing condition 1: a multi2 field outside any group.
    for file in &moved_files {
        let fname = &file.name;
        let Some(def) = &file.old_def else {
            plan.notes.push(format!("{} has no readable field definition: its values were not inspected", fname));
            continue;
        };
        for f in &def.fields {
            if f.shape == catalog::Shape::Multi2 && f.group.is_none() && !f.is_virtual() {
                plan.refusals.push(format!(
                    "{}.{}: a multi2 field outside any group; the new layout keeps a nested list only inside a group - put the field in a group, or change its shape to multi (see docs/upgrading.md)",
                    fname, f.name
                ));
            }
        }
    }

    // Dates, times and datetimes: every file that has them is read through the same rewrite the
    // build makes, and counted (what is rewritten, what is not valid and stays, what would read as
    // valid in the new form).  A time with more than two fraction digits and an encrypted value that
    // does not open refuse the move; so does a unique field that two records would now share.
    let lay = plan.layout.clone().ok_or_else(|| move_err("the layout was not read"))?;
    let recompute_files: Vec<&str> = lay.files.iter().filter(|f| f.recompute).map(|f| f.name.as_str()).collect();
    if !recompute_files.is_empty() && catalog::computed::evaluator().is_none() && !opts.ignore_refusals {
        plan.refusals.push(format!(
            "{}: stored computed fields over dates, times or datetimes must be computed again from the rewritten values, and this process has no evaluator for them (use `wmv db migrate`)",
            recompute_files.join(", ")
        ));
    }
    for file in lay.files.iter() {
        let mut counts = FileCounts::new(file);
        // a unique field: the keys of its new values, to find two records that now share one
        let mut seen: Vec<std::collections::HashMap<Vec<u8>, (Vec<u8>, bool)>> = file.temporal.iter().map(|_| std::collections::HashMap::new()).collect();
        let mut clashes: Vec<Vec<String>> = vec![Vec::new(); file.temporal.len()];
        // the ids that are not ASCII, by their NFC form: two ids that are one text refuse the move
        let mut nfc_seen: std::collections::HashMap<Vec<u8>, Vec<u8>> = std::collections::HashMap::new();
        let mut id_clashes: Vec<String> = Vec::new();
        let mut hygiene: (u64, Vec<String>) = (0, Vec::new());
        for_each_row(&old, file.old_ks, &mut |row| {
            let (id, data) = (&row.key, &row.value);
            let (new_id, rewritten) = file.transform(id, data, &lay.keys, Some(&mut counts)).unwrap_or_else(|_| (crate::dates::nfc_id(id), data.clone()));
            // the id rules (no marks or control characters, no leading or trailing space): an id that breaks
            // them is listed and refuses the move until it is renamed, never altered
            if let Ok(t) = std::str::from_utf8(&new_id) {
                let problem = match text::idcheck::check_id_hygiene(t) {
                    Err(e) => Some(e.to_string()),
                    Ok(()) if t.trim() != t => Some("a leading or trailing space".to_string()),
                    Ok(()) => None,
                };
                if let Some(e) = problem {
                    hygiene.0 += 1;
                    if hygiene.1.len() < 3 {
                        hygiene.1.push(format!("{:?}: {}", t, e));
                    }
                }
            } else {
                // an id that is not text cannot be checked, and is not an id the rules allow
                hygiene.0 += 1;
                if hygiene.1.len() < 3 {
                    hygiene.1.push(format!("hex {}: not UTF-8", crypto::to_hex(&new_id[..new_id.len().min(24)])));
                }
            }
            if !id.is_ascii() {
                match nfc_seen.get(&new_id) {
                    Some(first) if first != id => {
                        if id_clashes.len() < 3 {
                            id_clashes.push(format!("{} and {}", String::from_utf8_lossy(first), String::from_utf8_lossy(id)));
                        }
                    }
                    Some(_) => {}
                    None => {
                        nfc_seen.insert(new_id.clone(), id.clone());
                    }
                }
            }
            for (i, tf) in file.temporal.iter().enumerate() {
                if !tf.def.unique || tf.encrypted {
                    continue;
                }
                let olds = catalog::rec::leaves(catalog::rec::field_slice(data, tf.def.pos), tf.def.shape);
                let news = catalog::rec::leaves(catalog::rec::field_slice(&rewritten, tf.def.pos), tf.def.shape);
                for ((_, _, o), (_, _, n)) in olds.iter().zip(news.iter()) {
                    let Some(k) = tf.def.ty.key(n, false) else { continue };
                    // `became`: the text was not valid ISO and is a valid value of the new form
                    let became = o == n;
                    match seen[i].get(&k) {
                        Some((first, first_became)) if first != id && (became || *first_became) => {
                            if clashes[i].len() < 3 {
                                clashes[i].push(format!("{} and {}", String::from_utf8_lossy(first), String::from_utf8_lossy(id)));
                            }
                        }
                        Some(_) => {}
                        None => {
                            seen[i].insert(k, (id.clone(), became));
                        }
                    }
                }
            }
            let _ = file.recompute_values(lay.catalog_state(), &new_id, rewritten, Some(&mut counts));
            Ok(())
        })?;
        // an id that is not ASCII and becomes one that is (the Kelvin sign is K) meets the id that is there already
        for (nid, oid) in nfc_seen.iter().filter(|(n, o)| n != o) {
            if old.get(file.old_ks, nid)?.is_some() && id_clashes.len() < 3 {
                id_clashes.push(format!("{} and {}", String::from_utf8_lossy(oid), String::from_utf8_lossy(nid)));
            }
        }
        if hygiene.0 > 0 {
            plan.refusals.push(format!(
                "{}: {} record id(s) break the id rules ({}); the move never alters an id: rename each (`wmv catalog rename-id`) first",
                file.name,
                hygiene.0,
                hygiene.1.join("; ")
            ));
        }
        if !id_clashes.is_empty() {
            plan.refusals.push(format!(
                "{}: record ids that are the same text once written in NFC ({}): the move writes ids in NFC and never merges two records; rename one first (`wmv catalog rename-id`)",
                file.name,
                id_clashes.join("; ")
            ));
        }
        for (e, c) in file.enc.iter().zip(counts.enc.iter()) {
            if c.unopened > 0 {
                plan.refusals.push(format!(
                    "{}.{}: {} encrypted value(s) do not open with the keys the move has (e.g. {}); the move never guesses and never drops a value: find why (a database renamed, a key file replaced) before it is moved",
                    file.name,
                    e.name,
                    c.unopened,
                    c.unopened_ids.join(", ")
                ));
            }
            plan.enc.push(EncLine { file: file.name.clone(), field: e.name.clone(), count: c.clone() });
        }
        if counts.stray > 0 {
            plan.stray.push(IdLine { file: file.name.clone(), ids: counts.stray, examples: counts.stray_examples.clone(), refs: 0 });
        }
        if counts.ids_normalised > 0 || counts.refs_normalised > 0 {
            plan.ids.push(IdLine { file: file.name.clone(), ids: counts.ids_normalised, examples: counts.id_examples.clone(), refs: counts.refs_normalised });
        }
        for (i, tf) in file.temporal.iter().enumerate() {
            let c = counts.fields[i].clone();
            let f = &tf.def;
            if c.too_fine > 0 {
                plan.refusals.push(format!(
                    "{}.{}: {} record(s) hold a {} with more than {} fraction digits (e.g. {}); the new stored form keeps {} - round the values deliberately, or make the field text (see docs/upgrading.md)",
                    file.name,
                    f.name,
                    c.too_fine,
                    f.ty.name(),
                    MAX_FRACTION_DIGITS,
                    c.too_fine_ids.join(", "),
                    MAX_FRACTION_DIGITS
                ));
            }
            if !clashes[i].is_empty() {
                plan.refusals.push(format!(
                    "{}.{}: unique, and after the move two records would hold the same value ({}); one of them holds digits that were not a {} before: change one of them first",
                    file.name,
                    f.name,
                    clashes[i].join("; "),
                    f.ty.name()
                ));
            }
            plan.dates.push(DateLine { file: file.name.clone(), field: f.name.clone(), ty: crate::dates::type_word(&f.ty), encrypted: tf.encrypted, count: c });
        }
        if file.recompute {
            let fields: Vec<String> = file.def.as_ref().map(|d| d.fields.iter().filter(|f| f.is_stored_computed()).map(|f| f.name.clone()).collect()).unwrap_or_default();
            plan.recomputes.push(RecomputeLine { file: file.name.clone(), fields, records: counts.records, changed: counts.recomputed, failed: counts.recompute_failed, first_error: counts.first_recompute_error.clone() });
        }
    }

    finish_plan(paths, db_key, &old, plan, &n, 1)
}

/// What the move of a database in storage format 2 would do: the data file is carried as it is, the records of
/// the idempotency answers and of the operations go to the keyspaces of their own, and the archive, the audit
/// journal and the key file are made new.
fn analyse_v2(paths: &Paths, db_key: &SecretKey, old: &RawFile, mut plan: Plan, n: &Names) -> Result<Plan> {
    plan.keyspaces = old.keyspaces()?.into_iter().map(|k| (k, ks::info_of(k.ks).map_or_else(|| "the records or an index of a file".to_string(), |i| i.name.to_string()))).collect();
    let (mut idem, mut ops) = (0u64, 0u64);
    for_each_row(old, ks::ACTION_CONFIRMATIONS, &mut |row| {
        if row.key.starts_with(ks::IDEMPOTENCY_PREFIX) {
            idem += 1;
        } else if row.key.starts_with(ks::OPERATIONS_PREFIX) {
            ops += 1;
        }
        Ok(())
    })?;
    plan.notes.push(format!(
        "{} kept answer(s) of an Idempotency-Key move from ACTION_CONFIRMATIONS to IDEMPOTENCY and {} operation(s) to OPERATIONS; every other row is carried as it is",
        idem, ops
    ));
    plan.notes.push("the key file is written again as version 2 (the field root and, for the system database, the token, TOTP and AI provider keys are stored as generation 1, what they were derived as); no encrypted value is sealed again".to_string());
    if keyfile::version_of(&std::fs::read(&paths.key).map_err(|e| file_err(&paths.key, e))?) != Some(1) {
        plan.refusals.push(format!("{} is not a version 1 key file: a database in storage format 2 has one", paths.key.display()));
    }
    finish_plan(paths, db_key, old, plan, n, 2)
}

/// The archive and its agreement with the data file, the audit journal, the space and the backup directory:
/// what a plan holds besides the transform (`format` is the storage format the files are in).
fn finish_plan(paths: &Paths, db_key: &SecretKey, old: &RawFile, mut plan: Plan, n: &Names, format: u32) -> Result<Plan> {
    let (space, free, dir) = (plan.space, plan.free, dir_of(paths));
    match archive::legacy_head(&paths.archive, db_key) {
        Ok(head) => plan.archive = Some(head),
        Err(e) => return Err(Error::File { file: paths.archive.clone(), detail: e.to_string() }),
    }
    plan.applied = store_applied(old, format == 2)?.unwrap_or(0);
    // The data file stands at the last commit frame no abort frame cancels: frames after it (a
    // commit the store refused, and the abort frame that says so) changed nothing.
    if let Some(head) = &plan.archive {
        if plan.applied > head.live_seq {
            plan.refusals.push(format!(
                "the data file has applied archive frame {} but the archive's last applied commit is frame {}: frames were removed from the archive; restore it first",
                plan.applied, head.live_seq
            ));
        } else if plan.applied < head.live_seq {
            plan.refusals.push(format!(
                "the archive holds commits up to frame {} and the data file applied only up to {}: the database stopped between archiving and applying; open it once with the previous build to recover, then move it",
                head.live_seq, plan.applied
            ));
        }
    }
    // The audit journal: read-only too.
    let audit_file = RawFile::open(&paths.audit, &audit::file_key(db_key), Access::ReadOnly).map_err(|e| Error::File { file: paths.audit.clone(), detail: e.to_string() })?;
    plan.audit_entries = audit_file.keyspaces()?.iter().find(|k| k.ks == audit::ENTRIES_KS).map_or(0, |k| k.rows);

    // Space, and the backup directory.
    match free {
        Some(f) => {
            if let Err(e) = space.check(f, &dir) {
                plan.space_error = Some(e);
            }
        }
        None => plan.notes.push(format!("the free space of {} could not be read: the move did not check that it needs {} bytes", dir.display(), space.total())),
    }
    plan.backup = backup_state(paths, n.backup_for(format))?;
    Ok(plan)
}

/// The number of entries the audit journal holds (read-only): the entries made before the move, whose
/// bodies stay in format 1 (the move record keeps the number).
pub(crate) fn audit_entry_count(paths: &Paths, db_key: &SecretKey) -> Result<u64> {
    let f = RawFile::open(&paths.audit, &audit::file_key(db_key), Access::ReadOnly).map_err(|e| Error::File { file: paths.audit.clone(), detail: e.to_string() })?;
    Ok(f.keyspaces()?.iter().find(|k| k.ks == audit::ENTRIES_KS).map_or(0, |k| k.rows))
}

/// The archive position the data file records, if any: the `archive.seq` row of the settings keyspace
/// of format 1, or the one row of `JOURNAL_STATE` of format 2 (`v2`).
fn store_applied(file: &RawFile, v2: bool) -> Result<Option<u64>> {
    let found = if v2 {
        file.get(ks::JOURNAL_STATE, archive::SEQ_KEY)?
    } else {
        let mut found: Option<Vec<u8>> = None;
        for_each_row(file, legacy::V1_SETTINGS, &mut |row| {
            if row.key == legacy::V1_ARCHIVE_SEQ {
                found = Some(row.value.clone());
            }
            Ok(())
        })?;
        found
    };
    match found {
        None => Ok(None),
        Some(v) => <[u8; 8]>::try_from(v.as_slice())
            .map(|b| Some(u64::from_be_bytes(b)))
            .map_err(|_| move_err("the archive position the data file records is damaged")),
    }
}

// ---- the move ----------------------------------------------------------------------------------

/// The name of the system database.
pub const SYSTEM_NAME: &str = "system";

/// The old switches the system database holds for database `name` (`(old key, old value)`): from its
/// holding record when it has moved, from its own old rows when it has not.  Read-only; empty when
/// there is no system database beside `base`, or nothing is held.  A move of database `name` takes
/// them into its own settings record.
pub fn held_for(base: &Path, name: &str, master: &SecretKey) -> Result<Vec<(String, String)>> {
    if name == SYSTEM_NAME {
        return Ok(Vec::new());
    }
    let sys_base = base.parent().map_or_else(|| PathBuf::from(SYSTEM_NAME), |p| p.join(SYSTEM_NAME));
    let sys = Paths::of_existing(&sys_base);
    if !exists(&sys.data) || !exists(&sys.key) {
        return Ok(Vec::new());
    }
    let key = read_key_file(&sys, master)?;
    let f = RawFile::open(&sys.data, &key, Access::ReadOnly)?;
    if f.format()? >= store::FORMAT_SETTINGS_MOVED {
        return match f.get(ks::SETTINGS_HOLDING, name.as_bytes())? {
            None => Ok(Vec::new()),
            Some(v) => settings::legacy::decode_held(&v).map(|h| h.rows).ok_or_else(|| move_err(format!("the system database's holding record for {} is damaged", name))),
        };
    }
    Ok(layout::held_rows_v1(&f)?.remove(name).unwrap_or_default())
}

/// The storage format of the database whose files are at `base`; None when it has no data file.
/// Read-only (a database that is open is read through a connection of its own).
pub fn format_of(base: &Path, master: &SecretKey) -> Result<Option<u32>> {
    let p = Paths::of_existing(base);
    if !exists(&p.data) {
        return Ok(None);
    }
    let key = read_key_file(&p, master)?;
    Ok(Some(RawFile::open(&p.data, &key, Access::ReadOnly)?.format()?))
}

/// Removes a directory this module makes (`dir`): the four copies of the database's files and
/// nothing else - anything else in it stops the removal, which names it.
fn remove_move_dir(paths: &Paths, dir: &Path, what: &str) -> Result<()> {
    if !exists(dir) {
        return Ok(());
    }
    let ours: Vec<std::ffi::OsString> = four_files(paths).iter().filter_map(|(p, _)| p.file_name().map(|f| f.to_os_string())).collect();
    let entries = mv(dir, std::fs::read_dir(dir))?;
    let mut names = Vec::new();
    for e in entries {
        names.push(mv(dir, e)?.file_name());
    }
    if let Some(stranger) = names.iter().find(|f| !ours.contains(f)) {
        return Err(move_err(format!("{} ({}) holds {:?}, which the move did not put there: it is left alone, move it aside", dir.display(), what, stranger)));
    }
    for f in &names {
        remove_if_present(&dir.join(f))?;
    }
    mv(dir, std::fs::remove_dir(dir))
}

/// Deletes what a move that did not finish built: the marker FIRST (without it nothing built is
/// trusted), then the `.new` files and the `.partial` directory.
pub(crate) fn remove_partials(paths: &Paths) -> Result<()> {
    let n = Names::of(paths);
    remove_if_present(&n.ready)?;
    for p in [&n.data_new, &n.archive_new, &n.audit_new] {
        for ext in ["", "-wal", "-shm"] {
            remove_if_present(&with_suffix(p, ext))?;
        }
    }
    remove_if_present(&n.key_new)?;
    remove_move_dir(paths, &n.partial, "an unfinished backup")?;
    remove_move_dir(paths, &n.partial_v2, "an unfinished backup")
}

/// After a file was closed: its write-ahead log must be empty and gone (a log with content is
/// folded in first).
fn settle(path: &Path, key: &SecretKey) -> Result<()> {
    let wal = with_suffix(path, "-wal");
    if len_of(&wal)? > 0 {
        let f = RawFile::open(path, key, Access::ReadWrite)?;
        f.checkpoint()?;
    }
    if len_of(&wal)? > 0 {
        return Err(move_err(format!("{} still has a write-ahead log with content", path.display())));
    }
    remove_if_present(&wal)?;
    remove_if_present(&with_suffix(path, "-shm"))
}

fn restrict(p: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    mv(p, std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600)))
}

// ---- the move-ready marker -------------------------------------------------------------------

/// A digest of a file's bytes: each megabyte is chained into the one before (`h = hash(h ++
/// chunk)`), so the file is never held whole.
fn file_digest(p: &Path) -> Result<[u8; 32]> {
    let mut f = mv(p, File::open(p))?;
    let mut buf = vec![0u8; 1 << 20];
    let mut h = [0u8; 32];
    loop {
        let n = mv(p, read_up_to(&mut f, &mut buf))?;
        if n == 0 {
            return Ok(h);
        }
        let mut chunk = h.to_vec();
        chunk.extend_from_slice(&buf[..n]);
        h = crypto::hash(&chunk);
    }
}

/// The digests the marker holds: of `NAME.wmv.new`, `NAME.wal-archive.new`, `NAME.audit.new`.
type Digests = [[u8; 32]; 4];

// historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
const READY_HEAD: &str = "tfmd move-ready 2";

fn digests_of(n: &Names) -> Result<Digests> {
    Ok([file_digest(&n.data_new)?, file_digest(&n.archive_new)?, file_digest(&n.audit_new)?, file_digest(&n.key_new)?])
}

/// Writes the marker: whole or not at all as far as a reader can tell (a torn one does not
/// parse), fsynced with its directory.
fn write_ready(paths: &Paths, n: &Names, d: &Digests) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let text = format!("{}\ndata {}\narchive {}\naudit {}\nkey {}\nend\n", READY_HEAD, crypto::to_hex(&d[0]), crypto::to_hex(&d[1]), crypto::to_hex(&d[2]), crypto::to_hex(&d[3]));
    let mut f = mv(&n.ready, std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&n.ready))?;
    mv(&n.ready, f.write_all(text.as_bytes()).and_then(|_| f.sync_all()))?;
    drop(f);
    hand_over(paths, &n.ready)?;
    sync_path(&dir_of(paths))
}

/// What `NAME.move-ready` says.
enum Ready {
    Absent,
    /// There, and not a whole marker of this version.
    Damaged,
    Whole(Digests),
}

fn read_ready(n: &Names) -> Result<Ready> {
    let bytes = match std::fs::read(&n.ready) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Ready::Absent),
        Err(e) => return Err(file_err(&n.ready, e)),
    };
    let Ok(text) = String::from_utf8(bytes) else { return Ok(Ready::Damaged) };
    let lines: Vec<&str> = text.lines().collect();
    let parse = |line: &str, word: &str| -> Option<[u8; 32]> {
        let hex = line.strip_prefix(word)?.strip_prefix(' ')?;
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return None;
        }
        let mut out = [0u8; 32];
        for (i, o) in out.iter_mut().enumerate() {
            *o = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
        }
        Some(out)
    };
    match lines.as_slice() {
        [h, a, b, c, k, "end"] if *h == READY_HEAD => match (parse(a, "data"), parse(b, "archive"), parse(c, "audit"), parse(k, "key")) {
            (Some(x), Some(y), Some(z), Some(w)) => Ok(Ready::Whole([x, y, z, w])),
            _ => Ok(Ready::Damaged),
        },
        _ => Ok(Ready::Damaged),
    }
}

/// Writes `NAME.wmv.new` (`new_path`): every row of `old` through the layout, in bounded
/// batches, then the rows no row of the old file gives (`Layout::synthetic`).
pub(crate) fn build_data(new_path: &Path, old: &RawFile, db_key: &SecretKey, layout: &Layout) -> Result<()> {
    let new = SqlStore::create_exclusive(new_path, db_key)?;
    restrict(new_path)?;
    let mut first = true;
    let mut written = |new: &SqlStore, batch: Batch| -> Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        store::Store::batch(new, batch)?;
        if first {
            first = false;
            step("build-data-midway");
        }
        Ok(())
    };
    for kc in old.keyspaces()? {
        let mut after: Option<Vec<u8>> = None;
        loop {
            let page = old.page(kc.ks, after.as_deref(), BATCH_ROWS, BATCH_BYTES)?;
            let Some(last) = page.last() else { break };
            after = Some(last.key.clone());
            let mut batch = Batch::new();
            for row in page {
                match layout.route(row) {
                    Routed::Put(out) | Routed::Quarantine(out) => {
                        batch.put(out.ks, &out.key, &out.value);
                    }
                    Routed::Many(rows) => {
                        for out in rows {
                            batch.put(out.ks, &out.key, &out.value);
                        }
                    }
                    Routed::Consumed => {}
                    Routed::Refused(why) => return Err(move_err(format!("a record cannot be carried, and nothing is carried as it was: {}", why))),
                }
            }
            written(&new, batch)?;
        }
    }
    let synthetic = layout.synthetic();
    for chunk in synthetic.chunks(BATCH_ROWS) {
        let mut batch = Batch::new();
        for r in chunk {
            batch.put(r.ks, &r.key, &r.value);
        }
        written(&new, batch)?;
    }
    if !new.checkpoint()? {
        return Err(move_err("the new data file's write-ahead log could not be folded into it"));
    }
    drop(new);
    settle(new_path, db_key)?;
    // The new file is the same database: it keeps the time the old one was made.
    if let Some(created) = old.meta("created")? {
        RawFile::open(new_path, db_key, Access::ReadWrite)?.set_meta("created", &created)?;
        settle(new_path, db_key)?;
    }
    Ok(())
}

/// Where a row of a storage format 2 file goes in format 3: every row where it was, but the kept answers of an
/// `Idempotency-Key` (`idem/...`) and the operations (`ops/...`) of the system database, which each have a keyspace of
/// their own now (one kind of record in a keyspace).
pub(crate) fn keyspace_v3(k: Keyspace, key: &[u8]) -> Keyspace {
    if k == ks::ACTION_CONFIRMATIONS {
        if key.starts_with(ks::IDEMPOTENCY_PREFIX) {
            return ks::IDEMPOTENCY;
        }
        if key.starts_with(ks::OPERATIONS_PREFIX) {
            return ks::OPERATIONS;
        }
    }
    k
}

/// Writes `NAME.wmv.new` (`new_path`) from a data file of storage format 2: every row of `old` carried as it is
/// (the encrypted values, the blind indexes and the file records are not touched: no value is sealed again, no key
/// changes) except that the rows of `keyspace_v3` go to their own keyspaces; in bounded batches.  A file with no
/// record of its database's id gets `db_id` as that record.
pub(crate) fn build_data_v2(new_path: &Path, old: &RawFile, db_key: &SecretKey, db_id: &str) -> Result<()> {
    let new = SqlStore::create_exclusive(new_path, db_key)?;
    restrict(new_path)?;
    let mut first = true;
    let mut written = |new: &SqlStore, batch: Batch| -> Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        store::Store::batch(new, batch)?;
        if first {
            first = false;
            step("build-data-midway");
        }
        Ok(())
    };
    for kc in old.keyspaces()? {
        let mut after: Option<Vec<u8>> = None;
        loop {
            let page = old.page(kc.ks, after.as_deref(), BATCH_ROWS, BATCH_BYTES)?;
            let Some(last) = page.last() else { break };
            after = Some(last.key.clone());
            let mut batch = Batch::new();
            for row in page {
                batch.put(keyspace_v3(row.ks, &row.key), &row.key, &row.value);
            }
            written(&new, batch)?;
        }
    }
    if old.get(ks::DB_ID, crate::DB_ID_KEY)?.is_none() {
        let mut batch = Batch::new();
        batch.put(ks::DB_ID, crate::DB_ID_KEY, db_id.as_bytes());
        written(&new, batch)?;
    }
    if !new.checkpoint()? {
        return Err(move_err("the new data file's write-ahead log could not be folded into it"));
    }
    drop(new);
    settle(new_path, db_key)?;
    // The new file is the same database: it keeps the time the old one was made.
    if let Some(created) = old.meta("created")? {
        RawFile::open(new_path, db_key, Access::ReadWrite)?.set_meta("created", &created)?;
        settle(new_path, db_key)?;
    }
    Ok(())
}

/// Reads the old data file (format 2) and the new one, each on its own connection, and checks them against each
/// other: the new one declares the current format and keeps the time the old was made; every row of the old file
/// is in the new one, where `keyspace_v3` puts it, with the same bytes; the new one holds as many rows in each
/// keyspace as that gives (nothing extra, nothing written twice) and the one record of the database's id, which
/// is `db_id`.  Gives the number of rows the new file holds.
pub(crate) fn verify_v2(old_path: &Path, new_path: &Path, db_key: &SecretKey, db_id: &str) -> Result<u64> {
    let old = RawFile::open(old_path, db_key, Access::ReadOnly)?;
    let new = RawFile::open(new_path, db_key, Access::ReadOnly)?;
    if new.format()? != FORMAT {
        return Err(move_err(format!("verification: {} does not declare storage format {}", new_path.display(), FORMAT)));
    }
    if old.meta("created")? != new.meta("created")? {
        return Err(move_err(format!("verification: {} does not keep the time the old file was made", new_path.display())));
    }
    let mut expected: BTreeMap<Keyspace, u64> = BTreeMap::new();
    let mut rows = 0u64;
    for kc in old.keyspaces()? {
        for_each_row(&old, kc.ks, &mut |row| {
            let to = keyspace_v3(row.ks, &row.key);
            let got = new.get(to, &row.key)?.ok_or_else(|| move_err(format!("verification: keyspace {} lacks the row {}", to, describe(&row.key))))?;
            if got != row.value {
                return Err(move_err(format!("verification: keyspace {} differs at the row {}", to, describe(&row.key))));
            }
            *expected.entry(to).or_insert(0) += 1;
            rows += 1;
            Ok(())
        })?;
    }
    if old.get(ks::DB_ID, crate::DB_ID_KEY)?.is_none() {
        *expected.entry(ks::DB_ID).or_insert(0) += 1;
        rows += 1;
    }
    match new.get(ks::DB_ID, crate::DB_ID_KEY)? {
        Some(v) if v == db_id.as_bytes() => {}
        _ => return Err(move_err("verification: the new file's record of the database's id is not the database's id")),
    }
    let found = new.keyspaces()?;
    for kc in &found {
        let want = expected.get(&kc.ks).copied().unwrap_or(0);
        if want != kc.rows {
            return Err(move_err(format!("verification: keyspace {} holds {} rows and the old file gives {}", kc.ks, kc.rows, want)));
        }
    }
    for (k, want) in &expected {
        if !found.iter().any(|f| f.ks == *k) {
            return Err(move_err(format!("verification: keyspace {} is missing ({} rows expected)", k, want)));
        }
    }
    Ok(rows)
}

fn describe(k: &[u8]) -> String {
    let t: String = String::from_utf8_lossy(k).chars().map(|c| if c.is_control() { '.' } else { c }).collect();
    format!("{} (hex {})", t, crypto::to_hex(&k[..k.len().min(32)]))
}

/// Reads the old file and the new one, each on its own connection (the old read-only), and checks
/// them against each other:
///
/// 1. the layout is made again from the OLD file (nothing of the build is trusted), and every row
///    it gives - each old row routed, and the rows no old row gives - is looked up in the new file
///    and must hold exactly that value;
/// 2. each keyspace of the new file holds as many rows as the layout expects: no row is extra,
///    none was written twice over another;
/// 3. each `file/1` record, read back through the catalog's own reader, is the file the layout
///    describes (what is written reads as what was meant).
///
/// Gives the number of rows the new file holds.
pub(crate) fn verify(old_path: &Path, new_path: &Path, db_key: &SecretKey, system: bool, keys: &MoveKeys, audit_entries: u64) -> Result<u64> {
    let old = RawFile::open(old_path, db_key, Access::ReadOnly)?;
    let new = RawFile::open(new_path, db_key, Access::ReadOnly)?;
    if new.format()? != FORMAT {
        return Err(move_err(format!("verification: {} does not declare storage format {}", new_path.display(), FORMAT)));
    }
    if old.meta("created")? != new.meta("created")? {
        return Err(move_err(format!("verification: {} does not keep the time the old file was made", new_path.display())));
    }
    let mut layout = Layout::read_with(&old, system, keys)?;
    layout.audit_entries = audit_entries;
    let expected: std::cell::RefCell<BTreeMap<Keyspace, u64>> = std::cell::RefCell::new(BTreeMap::new());
    let rows = std::cell::Cell::new(0u64);
    // The rows that no transform of a record makes: the fixed keyspaces, the old indexes that are carried, the
    // synthetic rows.  Each must be in the new file as the layout says (bytes equal).
    let check = |r: &RawRow| -> Result<()> {
        let got = new.get(r.ks, &r.key)?.ok_or_else(|| move_err(format!("verification: keyspace {} lacks the row {}", r.ks, describe(&r.key))))?;
        if got != r.value {
            return Err(move_err(format!("verification: keyspace {} differs at the row {}", r.ks, describe(&r.key))));
        }
        *expected.borrow_mut().entry(r.ks).or_insert(0) += 1;
        rows.set(rows.get() + 1);
        Ok(())
    };
    for kc in old.keyspaces()? {
        for_each_row(&old, kc.ks, &mut |row| {
            // A record of a file: it is checked below by its own rules, against the old file and apart from the
            // transform (`verifymove`, `verify_encrypted`); here it counts as one row of the file's new keyspace.
            if let Some(f) = layout.file_by_old(row.ks) {
                *expected.borrow_mut().entry(f.new_ks).or_insert(0) += 1;
                rows.set(rows.get() + 1);
                return Ok(());
            }
            match layout.route(row.clone()) {
                Routed::Put(out) | Routed::Quarantine(out) => check(&out),
                Routed::Many(rows) => rows.iter().try_for_each(&check),
                Routed::Consumed => Ok(()),
                Routed::Refused(why) => Err(move_err(format!("verification: {}", why))),
            }
        })?;
    }
    for r in layout.synthetic() {
        check(&r)?;
    }
    verify_encrypted(&old, &new, &layout, keys)?;
    // the settings records read back through the registry that will read them (every name a setting
    // of the scope, every value in its range)
    for (k, scope) in [(ks::SYS_SETTINGS, settings::Scope::System), (ks::DB_SETTINGS, settings::Scope::Database)] {
        if let Some(v) = new.get(k, settings::KEY)? {
            settings::Overrides::decode(scope, &v).map_err(|m| move_err(format!("verification: {}", m)))?;
        }
    }
    crate::verifymove::verify_records(&old, &new, &layout)?;
    crate::verifymove::verify_indexes(&old, &new, &layout, keys)?;
    let found = new.keyspaces()?;
    // the indexes the move makes again are not counted from the old file (their entries come from the records):
    // each ready one was compared with a scan of the new records above
    for f in &layout.files {
        for fid in &f.rebuild {
            let k = catalog::index_ks(f.new_ks, *fid);
            if let Some(c) = found.iter().find(|c| c.ks == k) {
                expected.borrow_mut().insert(k, c.rows);
            }
        }
    }
    let (expected, rows) = (expected.into_inner(), rows.get());
    for kc in &found {
        let want = expected.get(&kc.ks).copied().unwrap_or(0);
        if want != kc.rows {
            return Err(move_err(format!("verification: keyspace {} holds {} rows and the layout gives {}", kc.ks, kc.rows, want)));
        }
    }
    for (k, want) in &expected {
        if !found.iter().any(|f| f.ks == *k) {
            return Err(move_err(format!("verification: keyspace {} is missing ({} rows expected)", k, want)));
        }
    }
    for f in &layout.files {
        let bytes = new.get(ks::FILES, f.name.as_bytes())?.ok_or_else(|| move_err(format!("verification: the file record of {} is missing", f.name)))?;
        match filerec::decode(f.name.as_bytes(), &bytes) {
            Some((row, def)) if row == f.row && def == f.def => {}
            _ => return Err(move_err(format!("verification: the file record of {} does not read back as the file the layout describes", f.name))),
        }
    }
    Ok(rows)
}

/// The check that does not trust the transform: every encrypted value of every record of the OLD file is
/// opened (format 1, with the key format 1 derived), every encrypted value of the NEW file is opened (format 2,
/// with the keys its own file record and database id give, under the record's own id), and the two are
/// compared value by value - the old text, with a date, time or datetime written in its new form.  A
/// record the new file lacks, a value that does not open, or two values that differ, fail the move.
fn verify_encrypted(old: &RawFile, new: &RawFile, layout: &Layout, keys: &MoveKeys) -> Result<()> {
    let db_id = new.get(ks::DB_ID, b"db_id")?.and_then(|v| String::from_utf8(v).ok()).ok_or_else(|| move_err("verification: the new file holds no database id"))?;
    for f in layout.files.iter().filter(|f| !f.enc.is_empty()) {
        let bytes = new.get(ks::FILES, f.name.as_bytes())?.ok_or_else(|| move_err(format!("verification: the file record of {} is missing", f.name)))?;
        let (nrow, _) = filerec::decode(f.name.as_bytes(), &bytes).ok_or_else(|| move_err(format!("verification: the file record of {} cannot be read", f.name)))?;
        for_each_row(old, f.old_ks, &mut |r| {
            let new_id = crate::dates::nfc_id(&r.key);
            let nv = new.get(f.new_ks, &new_id)?.ok_or_else(|| move_err(format!("verification: {} lacks the record {}", f.name, String::from_utf8_lossy(&new_id))))?;
            for e in &f.enc {
                let (oc, nc) = (catalog::rec::field_slice(&r.value, e.pos), catalog::rec::field_slice(&nv, e.pos));
                let old_plain: Vec<u8> = if oc.is_empty() {
                    Vec::new()
                } else if record::enc::is_v1(oc) {
                    let spellings = [r.key.clone(), crate::dates::nfc_id(&r.key), std::str::from_utf8(&r.key).map(|s| text::normalize::nfd(s).into_bytes()).unwrap_or_default()];
                    keys.v1_candidates(f.old_ks, e.pos)
                        .iter()
                        .find_map(|k| spellings.iter().find_map(|id| record::enc::open_field(k, id, e.pos as usize, oc).ok()))
                        .ok_or_else(|| move_err(format!("verification: a format-1 value of {}.{} (record {}) does not open", f.name, e.name, String::from_utf8_lossy(&r.key))))?
                } else {
                    oc.to_vec()
                };
                let got: Vec<u8> = if nc.is_empty() {
                    Vec::new()
                } else {
                    let key = keys.v2_key_in(&db_id, &nrow.id, nrow.key_fid(e.pos)).ok_or_else(|| move_err("verification: no key to open the new values with"))?;
                    record::enc::open_v2(&key, record::enc::Bound { file_id: &nrow.id, fid: nrow.key_fid(e.pos) }, &new_id, nc)
                        .map_err(|x| move_err(format!("verification: a value of {}.{} (record {}) does not open as a format-2 value ({})", f.name, e.name, String::from_utf8_lossy(&new_id), x)))?
                };
                // (a date, time or datetime in its new form by the verification's own converter; a ref by id in NFC)
                if !crate::verifymove::plain_ok(f, e.pos, &old_plain, &got) {
                    return Err(move_err(format!("verification: {}.{} of record {} holds another value in the new file than in the old one", f.name, e.name, String::from_utf8_lossy(&new_id))));
                }
            }
            Ok(())
        })?;
    }
    Ok(())
}

/// The audit entry of the move: one entry, whatever format the database moved from (a database of format 1 moves
/// to the current format in one move).
fn move_entry(name: &str, plan: &Plan, head: &LegacyHead, db_id: &str) -> Entry {
    if plan.format == 2 {
        return Entry {
            time_ms: audit::now_ms(),
            session: 0,
            actor: "system".into(),
            client: "local".into(),
            database: name.to_string(),
            file: 0,
            record_id: format!("database moved to storage format {}", FORMAT).into_bytes(),
            fields: Vec::new(),
            action: Action::KeyEvent,
            outcome: AuditOutcome::Success,
            before: Some(format!("storage format 2; archive frames {}; archive head {}", head.last_seq, crypto::to_hex(&head.head)).into_bytes()),
            after: Some(
                format!(
                    "storage format {}; keyspaces {}; rows {}; bytes {}; key file version 2 (database id {}, database key generation {}, field root generation {} stored as it was derived); the new archive continues from frame {} (head {}) and its header names the database id; old files kept in {}.format2",
                    FORMAT,
                    plan.keyspaces.len(),
                    plan.rows(),
                    plan.bytes(),
                    db_id,
                    keyfile::FIRST_GEN,
                    keyfile::FIRST_GEN,
                    head.live_seq,
                    crypto::to_hex(&head.live_head),
                    name
                )
                .into_bytes(),
            ),
        };
    }
    Entry {
        time_ms: audit::now_ms(),
        session: 0,
        actor: "system".into(),
        client: "local".into(),
        database: name.to_string(),
        file: 0,
        record_id: format!("database moved to storage format {}", FORMAT).into_bytes(),
        fields: Vec::new(),
        action: Action::KeyEvent,
        outcome: AuditOutcome::Success,
        before: Some(format!("storage format {}; archive frames {}; archive head {}", plan.format, head.last_seq, crypto::to_hex(&head.head)).into_bytes()),
        after: Some(
            format!(
                "storage format {}; keyspaces {}; rows {}; bytes {}; {} file/1 record(s); {} alias(es) dropped; {} saved list(s) renamed; {} value(s) quarantined; {} date, time and datetime value(s) rewritten, {} not valid and left as they are; {} encrypted value(s) sealed again in format 2 ({} found in the clear and sealed); {} record id(s) written in NFC; {} bulk record(s) expired; the new archive continues from frame {} (head {}); key file version 2 (database id {}); old files kept in {}.format1",
                FORMAT,
                plan.keyspaces.len(),
                plan.rows(),
                plan.bytes(),
                plan.layout.as_ref().map_or(0, |l| l.files.len()),
                plan.layout.as_ref().map_or(0, |l| l.files.iter().map(|f| f.aliases.len()).sum::<usize>()),
                plan.layout.as_ref().map_or(0, |l| l.renamed_lists.len() + l.renamed_names.len()),
                plan.quarantined,
                plan.dates.iter().map(|d| d.count.rewritten).sum::<u64>(),
                plan.dates.iter().map(|d| d.count.invalid).sum::<u64>(),
                plan.enc.iter().map(|e| e.count.resealed + e.count.plaintext).sum::<u64>(),
                plan.enc.iter().map(|e| e.count.plaintext).sum::<u64>(),
                plan.ids.iter().map(|i| i.ids).sum::<u64>(),
                plan.layout.as_ref().map_or(0, |l| l.expired_bulk.len()),
                head.live_seq,
                crypto::to_hex(&head.live_head),
                db_id,
                name
            )
            .into_bytes(),
        ),
    }
}

/// `NAME.audit.new`: the old journal, declared the current format, with the entry that records the move and
/// the entry that anchors the new archive's base (its frame number and hash).  The anchor is
/// what a commit with no audit entries of its own leaves undone: without it the journal's last
/// anchor could name a frame of the OLD archive, which the new one does not hold, and the
/// database would not open.
fn build_audit(paths: &Paths, n: &Names, name: &str, db_key: &SecretKey, plan: &Plan, head: &LegacyHead, db_id: &str) -> Result<()> {
    let key = audit::file_key(db_key);
    copy_new(&paths.audit, &n.audit_new)?;
    {
        let r = RawFile::open(&n.audit_new, &key, Access::ReadWrite)?;
        r.set_format(FORMAT)?;
    }
    let named = |e: journal::JournalError| Error::File { file: n.audit_new.clone(), detail: e.to_string() };
    {
        let journal = AuditJournal::open(&n.audit_new, db_key).map_err(named)?;
        let moved = move_entry(name, plan, head, db_id);
        let anchor = AuditJournal::anchor_entry(&moved, head.live_seq, &head.live_head);
        journal.append(&[moved, anchor]).map_err(named)?;
        journal.verify().map_err(|e| Error::File { file: n.audit_new.clone(), detail: e.to_string() })?;
    }
    settle(&n.audit_new, &key)
}

fn copy_backup(paths: &Paths, n: &Names, format: u32) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let partial = n.partial_for(format);
    mv(partial, std::fs::DirBuilder::new().mode(0o700).create(partial))?;
    hand_over(paths, partial)?;
    let mut copies = Vec::new();
    for (src, _) in four_files(paths) {
        let file_name = src.file_name().ok_or_else(|| move_err(format!("{} has no file name", src.display())))?;
        let dst = partial.join(file_name);
        copy_new(src, &dst)?;
        hand_over(paths, &dst)?;
        copies.push((src, dst));
    }
    // Each copy is the live file it was taken from, before the directory is published.
    for (src, dst) in &copies {
        match files_equal(src, dst) {
            Ok(true) => {}
            Ok(false) => return Err(move_err(format!("the backup copy {} differs from {}: nothing was published", dst.display(), src.display()))),
            Err(e) => return Err(file_err(dst, e)),
        }
    }
    sync_path(partial)
}

fn commit_data(paths: &Paths, n: &Names) -> Result<()> {
    // The old file's log was folded in by `checkpoint`; its leftovers must not meet the new file.
    let wal = with_suffix(&paths.data, "-wal");
    if len_of(&wal)? > 0 {
        return Err(move_err(format!("{} has content: the old data file was written after its checkpoint", wal.display())));
    }
    remove_if_present(&wal)?;
    remove_if_present(&with_suffix(&paths.data, "-shm"))?;
    mv(&paths.data, std::fs::rename(&n.data_new, &paths.data))?;
    sync_path(&dir_of(paths))
}

/// True for a failure that says the file read is not what it should be (so a build is made
/// again); false for one that says the disk could not be read (which is reported).
fn is_content_problem(e: &Error) -> bool {
    match e {
        Error::Move(_) => true,
        Error::Store(s) => !matches!(s, store::Error::Io(_) | store::Error::Full),
        _ => false,
    }
}

/// Err unless the new archive at `new` is what a move builds from `old`: its base is the old
/// archive's last applied commit and that frame's hash, it holds no frame yet, and its header names the
/// database `db_id` and the first generation of the database key.
fn check_new_archive(new: &Path, db_key: &SecretKey, old: &LegacyHead, db_id: &str) -> Result<()> {
    let a = Archive::open_read_only(new, db_key).map_err(|e| Error::File { file: new.to_path_buf(), detail: e.to_string() })?;
    if a.db_id() != db_id || a.key_gen() != keyfile::FIRST_GEN {
        return Err(move_err(format!(
            "{} is not the archive this move builds: its header names database {} and database key generation {}, and the database is {} (generation {})",
            new.display(),
            a.db_id(),
            a.key_gen(),
            db_id,
            keyfile::FIRST_GEN
        )));
    }
    if a.base_seq() != old.live_seq || a.base_hash() != old.live_head || a.last_seq() != a.base_seq() {
        return Err(move_err(format!(
            "{} is not the archive this move builds: it should continue from frame {} with no frame of its own, and it starts at frame {} and ends at frame {}",
            new.display(),
            old.live_seq,
            a.base_seq(),
            a.last_seq()
        )));
    }
    Ok(())
}

/// What an earlier attempt that got as far as the backup left, when all of it is whole and may be
/// finished: the backup is published and equal to the live files, the three `.new` files are
/// there and match the marker, the new archive is the one this move builds, and the new data
/// file verifies against the old.  A file that is wrong says so and the move starts again; a
/// file that cannot be read is an error.
fn resumable(paths: &Paths, n: &Names, plan: &Plan, db_key: &SecretKey, head: &LegacyHead, master: &SecretKey, db_id: &str) -> Result<bool> {
    if plan.backup != BackupState::SameAsLive || !(exists(&n.data_new) && exists(&n.archive_new) && exists(&n.audit_new) && exists(&n.key_new)) {
        return Ok(false);
    }
    let again = |why: String| {
        oslayer::errln!("wmv: {}: what an earlier attempt built is not used ({}); building it again", plan.name, why);
        Ok(false)
    };
    match read_ready(n)? {
        Ready::Absent => return again(format!("{} is missing", n.ready.display())),
        Ready::Damaged => return again(format!("{} is not whole", n.ready.display())),
        Ready::Whole(d) => {
            if digests_of(n)? != d {
                return again(format!("a new file does not match {}", n.ready.display()));
            }
        }
    }
    let keys = plan.layout.as_ref().map(|l| l.keys.clone()).unwrap_or_default();
    let audit_entries = plan.layout.as_ref().map_or(0, |l| l.audit_entries);
    let key_ok = || -> Result<()> {
        let bytes = std::fs::read(&n.key_new).map_err(|e| file_err(&n.key_new, e))?;
        let kf = KeyFile::decode(&bytes, master).map_err(|e| move_err(format!("{}: {}", n.key_new.display(), e)))?;
        if kf.db_id != db_id || kf.db_key.key().as_bytes() != db_key.as_bytes() {
            return Err(move_err(format!("{} is not the key file this move builds", n.key_new.display())));
        }
        Ok(())
    };
    let checked = check_new_archive(&n.archive_new, db_key, head, db_id).and_then(|_| key_ok()).and_then(|_| {
        if plan.format == 2 {
            verify_v2(&paths.data, &n.data_new, db_key, db_id).map(|_| ())
        } else {
            verify(&paths.data, &n.data_new, db_key, plan.name == SYSTEM_NAME, &keys, audit_entries).map(|_| ())
        }
    });
    match checked {
        Ok(()) => Ok(true),
        Err(e) if is_content_problem(&e) => again(e.to_string()),
        Err(e) => Err(e),
    }
}

/// The error for a `.new` journal that cannot be trusted: the marker that vouches for it is
/// missing, damaged or does not match.
fn untrusted(file: &Path, n: &Names, why: &str) -> Error {
    let kept = if exists(&n.backup_v2) { &n.backup_v2 } else { &n.backup };
    move_err(format!(
        "{} is left from a move that did not finish, and {} {}: it is not used. The old files are in {}: copy the four files back over the database's and open it again to move it afresh",
        file.display(),
        n.ready.display(),
        why,
        kept.display()
    ))
}

/// Err unless the marker is whole and holds, as the digest of `file`, entry `i` of its three.
fn vouched(n: &Names, ready: &Ready, i: usize, file: &Path) -> Result<()> {
    match ready {
        Ready::Absent => Err(untrusted(file, n, "is missing")),
        Ready::Damaged => Err(untrusted(file, n, "is not whole")),
        Ready::Whole(d) => {
            if file_digest(file)? == d[i] {
                Ok(())
            } else {
                Err(untrusted(file, n, "does not match it"))
            }
        }
    }
}

/// Completes what a crash after the commit left: the new archive, audit journal and key file take
/// their places.  Only called when the data file is in this build's format.  True when it did any work.
///
/// A file is replaced only when the one in place is still the OLD one (so a database made afresh
/// under the same name never adopts the dead files of another) and the `.new` file is the one this
/// move built (the marker's digest, and its content: an archive that continues the old one with no
/// frame of its own and names this database, an audit journal that declares the current format and
/// verifies, a key file that opens with the master key and holds this database's id and key).  An
/// old archive with no `.new` beside it is built again from its own head.
pub fn finish_pending(paths: &Paths, db_key: &SecretKey, master: &SecretKey) -> Result<bool> {
    let n = Names::of(paths);
    let ready = read_ready(&n)?;
    let audit_key = audit::file_key(db_key);
    let jerr = |p: &Path| {
        let p = p.to_path_buf();
        move |e: journal::JournalError| Error::File { file: p.clone(), detail: e.to_string() }
    };
    let mut did = false;
    // The database's id, as the data file (already in the current format) records it.
    let data_id = || -> Result<Option<String>> {
        let data = RawFile::open(&paths.data, db_key, Access::ReadOnly)?;
        Ok(data.get(ks::DB_ID, crate::DB_ID_KEY)?.and_then(|v| String::from_utf8(v).ok()))
    };

    // First everything is checked, and nothing is renamed unless both journals pass: a refusal
    // leaves the old journals exactly as they were.
    enum Archive1 {
        Leave,
        Adopt,
        Rebuild(LegacyHead),
    }
    let old_archive = archive::declared_version(&paths.archive).map_err(jerr(&paths.archive))? < 3;
    let archive_todo = if exists(&n.archive_new) {
        if old_archive {
            vouched(&n, &ready, 1, &n.archive_new)?;
            let head = archive::legacy_head(&paths.archive, db_key).map_err(jerr(&paths.archive))?;
            let id = data_id()?.ok_or_else(|| move_err(format!("{} holds no database id", paths.data.display())))?;
            check_new_archive(&n.archive_new, db_key, &head, &id)?;
            Archive1::Adopt
        } else {
            Archive1::Leave
        }
    } else if old_archive {
        // Current-format data, an old archive and no new one: build it again from the old one's head.
        let head = archive::legacy_head(&paths.archive, db_key).map_err(jerr(&paths.archive))?;
        let applied = {
            let data = RawFile::open(&paths.data, db_key, Access::ReadOnly)?;
            store_applied(&data, true)?.unwrap_or(0)
        };
        if applied != head.live_seq {
            return Err(move_err(format!(
                "{} stands at archive frame {} but the old archive's last applied commit is frame {}: the new archive cannot be built from it; the old files are in {} or {}",
                paths.data.display(),
                applied,
                head.live_seq,
                n.backup.display(),
                n.backup_v2.display()
            )));
        }
        Archive1::Rebuild(head)
    } else {
        Archive1::Leave
    };
    let mut adopt_audit = false;
    if exists(&n.audit_new) && RawFile::open(&paths.audit, &audit_key, Access::ReadOnly)?.format()? < FORMAT {
        vouched(&n, &ready, 2, &n.audit_new)?;
        if RawFile::open(&n.audit_new, &audit_key, Access::ReadOnly)?.format()? != FORMAT {
            return Err(move_err(format!("{} does not declare storage format {}", n.audit_new.display(), FORMAT)));
        }
        AuditJournal::open(&n.audit_new, db_key)
            .map_err(jerr(&n.audit_new))?
            .verify()
            .map_err(|e| Error::File { file: n.audit_new.clone(), detail: e.to_string() })?;
        let wal = with_suffix(&paths.audit, "-wal");
        if len_of(&wal)? > 0 {
            return Err(move_err(format!("{} has content: the old audit journal was written after its checkpoint", wal.display())));
        }
        adopt_audit = true;
    }
    // The key file: replaced only while the one in place is version 1 and the new one is the one this move built.
    let mut adopt_key = false;
    if exists(&n.key_new) && keyfile::version_of(&std::fs::read(&paths.key).map_err(|e| file_err(&paths.key, e))?) == Some(1) {
        vouched(&n, &ready, 3, &n.key_new)?;
        let bytes = std::fs::read(&n.key_new).map_err(|e| file_err(&n.key_new, e))?;
        let kf = KeyFile::decode(&bytes, master).map_err(|e| move_err(format!("{}: {}", n.key_new.display(), e)))?;
        let id = data_id()?;
        if id.as_deref() != Some(kf.db_id.as_str()) || kf.db_key.key().as_bytes() != db_key.as_bytes() {
            return Err(move_err(format!("{} is not the key file of the database in {}: it is not used", n.key_new.display(), paths.data.display())));
        }
        adopt_key = true;
    }

    match archive_todo {
        Archive1::Leave => {}
        Archive1::Adopt => {
            step("finish-archive");
            mv(&paths.archive, std::fs::rename(&n.archive_new, &paths.archive))?;
            sync_path(&dir_of(paths))?;
            did = true;
        }
        Archive1::Rebuild(head) => {
            step("finish-archive");
            let id = data_id()?.ok_or_else(|| move_err(format!("{} holds no database id", paths.data.display())))?;
            drop(Archive::create_continuing_for(&n.archive_new, db_key, &id, keyfile::FIRST_GEN, head.live_seq, head.live_head).map_err(jerr(&n.archive_new))?);
            sync_path(&n.archive_new)?;
            mv(&paths.archive, std::fs::rename(&n.archive_new, &paths.archive))?;
            sync_path(&dir_of(paths))?;
            did = true;
        }
    }
    if adopt_audit {
        step("finish-audit");
        for ext in ["-wal", "-shm"] {
            remove_if_present(&with_suffix(&paths.audit, ext))?;
        }
        mv(&paths.audit, std::fs::rename(&n.audit_new, &paths.audit))?;
        sync_path(&dir_of(paths))?;
        did = true;
    }
    if adopt_key {
        step("finish-key");
        keyfile::install_pending(paths)?;
        did = true;
    }

    // Nothing of the move is waiting: its marker goes.
    if !exists(&n.archive_new) && !exists(&n.audit_new) && !exists(&n.key_new) && exists(&n.ready) {
        remove_if_present(&n.ready)?;
        sync_path(&dir_of(paths))?;
    }
    if did {
        let name = paths.base.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        oslayer::errln!("wmv: {}: completed the move to storage format {} that an earlier run began", name, FORMAT);
    }
    Ok(did)
}

/// The database's id as a database in storage format 2 records it: the write-once record of its data file; a
/// file with none (one rebuilt from an empty base by replaying the archive) gets the one its key made, here and
/// nowhere else - `db_id_of` is reachable only by the move, for a version 1 key file.
fn id_of_v2(old: &RawFile, db_key: &SecretKey) -> Result<String> {
    match old.get(ks::DB_ID, crate::DB_ID_KEY)? {
        Some(v) => String::from_utf8(v).ok().filter(|s| crate::keys::is_id(s)).ok_or_else(|| move_err("the record of the database's id is damaged")),
        None => Ok(crate::keys::db_id_of(db_key)),
    }
}

/// Moves a database of storage format 1 or 2 to this build's format (3).  The caller holds the database's lock.
/// Refuses (changing nothing) with the reasons when a refusing condition is found.  The new
/// files are given to the old data file's owner (when the system allows it), so a move run as
/// root leaves a database the service can open.  A database of format 1 moves to 3 in this one move.
pub fn move_database(paths: &Paths, name: &str, db_key: &SecretKey, opts: &Options) -> Result<Report> {
    step("check");
    let master = opts.master.as_ref().ok_or_else(|| move_err("the move writes the key file version 2 under the master key and was not given it"))?;
    let plan = analyse(paths, name, db_key, opts)?;
    if plan.format != 1 && plan.format != 2 {
        return Err(move_err(format!("{} is in storage format {}; only formats 1 and 2 are moved", name, plan.format)));
    }
    let format = plan.format;
    let mut reasons = plan.refusals.clone();
    if opts.ignore_refusals {
        reasons.clear();
    }
    if let Some(e) = &plan.space_error {
        reasons.push(e.clone());
    }
    if plan.backup == BackupState::Different {
        reasons.push(format!("{} exists and is not a copy of the current files: move it aside (it is never overwritten or deleted)", plan.backup_dir.display()));
    }
    if !reasons.is_empty() {
        return Err(Error::Refused { database: name.to_string(), reasons });
    }
    let head = plan.archive.clone().ok_or_else(|| move_err("the archive was not read"))?;
    let n = Names::of(paths);
    // The system database may have moved already and holds this database's old switches: they were
    // read above (`Options::held`); a crash here leaves both as they were (the move starts again).
    if name != SYSTEM_NAME {
        step("hold-pull");
    }
    // The database's id, recorded now for good: made from its key by the move of a format-1 file (as it always
    // was), read from the data file of a format-2 one.
    let db_id = match &plan.layout {
        Some(l) if format == 1 => l.keys.db_id(),
        _ => id_of_v2(&RawFile::open(&paths.data, db_key, Access::ReadOnly)?, db_key)?,
    };
    let backup_dir = n.backup_for(format).to_path_buf();
    oslayer::errln!(
        "wmv: {} is in storage format {}; moving it to format {} ({} rows; the old files are kept in {})",
        name,
        format,
        FORMAT,
        plan.rows(),
        backup_dir.display()
    );

    if plan.free.is_none() {
        oslayer::errln!("wmv: {}: the free space could not be read, so it was not checked", name);
    }

    // An earlier attempt that got as far as the backup: finish it, if all of it is whole.
    let resumed = resumable(paths, &n, &plan, db_key, &head, master, &db_id)?;
    if resumed {
        oslayer::errln!("wmv: {}: completing the move an earlier attempt prepared", name);
    } else {
        remove_partials(paths)?;
        step("build-data");
        {
            let old = RawFile::open(&paths.data, db_key, Access::ReadOnly)?;
            if format == 2 {
                build_data_v2(&n.data_new, &old, db_key, &db_id)?;
            } else {
                let layout = plan.layout.as_ref().ok_or_else(|| move_err("the layout was not read"))?;
                build_data(&n.data_new, &old, db_key, layout)?;
            }
        }
        step("build-archive");
        drop(
            Archive::create_continuing_for(&n.archive_new, db_key, &db_id, keyfile::FIRST_GEN, head.live_seq, head.live_head)
                .map_err(|e| Error::File { file: n.archive_new.clone(), detail: e.to_string() })?,
        );
        step("verify");
        if format == 2 {
            verify_v2(&paths.data, &n.data_new, db_key, &db_id)?;
        } else {
            verify(&paths.data, &n.data_new, db_key, name == SYSTEM_NAME, &plan.layout.as_ref().map(|l| l.keys.clone()).unwrap_or_default(), plan.layout.as_ref().map_or(0, |l| l.audit_entries))?;
        }
        step("checkpoint");
        RawFile::open(&paths.data, db_key, Access::ReadWrite)?.checkpoint()?;
        RawFile::open(&paths.audit, &audit::file_key(db_key), Access::ReadWrite)?.checkpoint()?;
        step("build-audit");
        build_audit(paths, &n, name, db_key, &plan, &head, &db_id)?;
        step("build-key");
        // The name the key file records is the one the database was made with (a renamed database keeps its keys).
        let recorded = key_file_name(paths).unwrap_or_else(|| name.to_string());
        keyfile::write_pending(paths, master, &KeyFile::from_v1(&recorded, master, &db_id, db_key, name == SYSTEM_NAME))?;
        step("sync");
        for p in [&n.data_new, &n.archive_new, &n.audit_new, &n.key_new] {
            hand_over(paths, p)?;
            sync_path(p)?;
        }
        sync_path(&dir_of(paths))?;
        // Only now are the four files whole: the marker says so, and only a whole marker does.
        write_ready(paths, &n, &digests_of(&n)?)?;
        if plan.backup == BackupState::Absent {
            step("backup-copy");
            copy_backup(paths, &n, format)?;
            step("backup-publish");
            mv(&backup_dir, std::fs::rename(n.partial_for(format), &backup_dir))?;
            sync_path(&dir_of(paths))?;
        }
    }
    step("commit");
    commit_data(paths, &n)?;
    finish_pending(paths, db_key, master)?;
    Ok(Report {
        name: name.to_string(),
        keyspaces: plan.keyspaces.len(),
        rows: plan.rows(),
        bytes: plan.bytes(),
        archive_frames: head.live_seq,
        archive_head: head.live_head,
        backup_dir,
        resumed,
        quarantined: plan.quarantined,
        layout_text: format!("{}{}{}", plan.layout.as_ref().map(render_layout).unwrap_or_default(), plan.dates_text(), plan.keys_text()),
    })
}

/// Moves a COPY of a format-1 data file to the current layout, in place: the same transform the
/// move makes, built beside it and verified against it before it replaces it (a restore from the
/// old files the move kept, `replay`).  A file already in the current format is left alone.
/// `system` is true for a copy of the system database.
///
/// `source` is the four old files the move kept (`NAME.format1/NAME`): the database's name, the name its
/// key file records and the number of audit entries the old journal held are READ from them - the same
/// names and the same number the live move used - so the copy comes out as the live database is (ids,
/// sealed bytes, move record).  `field_root` (from the master key) opens the encrypted values; without it
/// a copy that holds some is refused, and so is one with a value that does not open.
pub fn move_copy(path: &Path, db_key: &SecretKey, system: bool, source: &Paths, field_root: Option<&SecretKey>) -> Result<()> {
    move_copy_held(path, db_key, system, source, field_root, &[])
}

/// As `move_copy`, with the old switches the system database held for the database when it was moved
/// (`MoveRecord::held` of the live database): the copy's settings record is made from them as the
/// live one was.
pub fn move_copy_held(path: &Path, db_key: &SecretKey, system: bool, source: &Paths, field_root: Option<&SecretKey>, held: &[(String, String)]) -> Result<()> {
    let old = RawFile::open(path, db_key, Access::ReadOnly)?;
    let format = old.format()?;
    if format >= FORMAT {
        return Ok(());
    }
    if format == 2 {
        // a copy of the data file the move from format 2 kept: the same carrying of every row the live move made
        let wal = with_suffix(path, "-wal");
        if len_of(&wal)? > 0 {
            return Err(move_err(format!("{} has a write-ahead log with content: fold it in before the copy is moved", wal.display())));
        }
        let db_id = id_of_v2(&old, db_key)?;
        let tmp = with_suffix(path, ".new");
        for ext in ["", "-wal", "-shm"] {
            remove_if_present(&with_suffix(&tmp, ext))?;
        }
        build_data_v2(&tmp, &old, db_key, &db_id)?;
        drop(old);
        verify_v2(path, &tmp, db_key, &db_id)?;
        remove_if_present(&wal)?;
        remove_if_present(&with_suffix(path, "-shm"))?;
        mv(path, std::fs::rename(&tmp, path))?;
        return sync_path(&dir_of_path(path));
    }
    let name = source.base.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let keys = MoveKeys::new(field_root.cloned(), v1_names(source, &name)).with_seed(db_key.clone()).with_held(held.to_vec());
    let audit_entries = audit_entry_count(source, db_key)?;
    let mut layout = Layout::read_with(&old, system, &keys)?;
    layout.audit_entries = audit_entries;
    let mut reasons = layout.refusals.clone();
    // a value that does not open refuses the copy (nothing is carried as it was)
    for file in layout.files.iter().filter(|f| !f.enc.is_empty()) {
        let mut counts = FileCounts::new(file);
        for_each_row(&old, file.old_ks, &mut |row| {
            let _ = file.transform(&row.key, &row.value, &keys, Some(&mut counts));
            Ok(())
        })?;
        for (e, c) in file.enc.iter().zip(counts.enc.iter()).filter(|(_, c)| c.unopened > 0) {
            reasons.push(format!("{}.{}: {} encrypted value(s) do not open with the keys the copy has (e.g. {})", file.name, e.name, c.unopened, c.unopened_ids.join(", ")));
        }
    }
    if !reasons.is_empty() {
        return Err(Error::Refused { database: path.display().to_string(), reasons });
    }
    let wal = with_suffix(path, "-wal");
    if len_of(&wal)? > 0 {
        return Err(move_err(format!("{} has a write-ahead log with content: fold it in before the copy is moved", wal.display())));
    }
    let tmp = with_suffix(path, ".new");
    for ext in ["", "-wal", "-shm"] {
        remove_if_present(&with_suffix(&tmp, ext))?;
    }
    build_data(&tmp, &old, db_key, &layout)?;
    drop(old);
    verify(path, &tmp, db_key, system, &keys, audit_entries)?;
    remove_if_present(&wal)?;
    remove_if_present(&with_suffix(path, "-shm"))?;
    mv(path, std::fs::rename(&tmp, path))?;
    sync_path(&dir_of_path(path))
}

fn dir_of_path(p: &Path) -> PathBuf {
    p.parent().filter(|d| !d.as_os_str().is_empty()).map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."))
}

/// Rebuilds a database from a base copy and the archive: a COPY of a data file (`base_copy`, of an
/// earlier state, opened with `key`) is brought forward in place by the archive's frames up to
/// `until`.  A base in format 1 - the data file a move keeps in `NAME.format1/` - is moved to the
/// current layout first (`move_copy`), by the transform the move itself made, so replaying the
/// new archive from it gives the live database.  Copy the file first: replay writes it.
pub fn replay(base_copy: &Path, key: &SecretKey, archive_path: &Path, until: archive::Until, system: bool, source: &Paths, field_root: Option<&SecretKey>) -> Result<archive::Applied> {
    replay_held(base_copy, key, archive_path, until, system, source, field_root, &[])
}

/// As `replay`, with the old switches the system database held for the database (`MoveRecord::held`).
#[allow(clippy::too_many_arguments)]
pub fn replay_held(base_copy: &Path, key: &SecretKey, archive_path: &Path, until: archive::Until, system: bool, source: &Paths, field_root: Option<&SecretKey>, held: &[(String, String)]) -> Result<archive::Applied> {
    move_copy_held(base_copy, key, system, source, field_root, held)?;
    archive::replay(base_copy, key, archive_path, until).map_err(Error::Journal)
}

/// What `restore` made and found.
#[derive(Debug, Clone)]
pub struct Restored {
    /// The restored data file.
    pub file: PathBuf,
    pub batches: u64,
    pub rows: u64,
    /// Where the restored file and the live one differ (empty: they hold the same rows).
    pub differences: Vec<String>,
}

/// `wmv db restore NAME --from DIR`: the data file of the moved database `live_base` is rebuilt from the
/// four old files the move kept (`backup_dir`, `NAME.format1/`) and the live database's transaction archive,
/// into the new file `out`, and compared with the live data file row by row.  Nothing of the live database
/// is written, and the copy is never put in its place.
pub fn restore(live_base: &Path, backup_dir: &Path, master: &SecretKey, out: &Path) -> Result<Restored> {
    let name = live_base.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let live = Paths::of(live_base);
    if !exists(&live.data) {
        return Err(Error::Missing(live.data.clone()));
    }
    // The database's lock: refused (with the message every command gives) while the server or another process has it open.
    let _lock = take_lock(&live, &name)?;
    // The backup is found by the directory it is in, not by the live name (the database may have been renamed since).
    let stems: Vec<String> = std::fs::read_dir(backup_dir)
        .map_err(|e| file_err(backup_dir, e))?
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.strip_suffix(".wmv").or_else(|| n.strip_suffix(crate::OLD_DATA_EXT)).map(str::to_string)
        })
        .collect();
    let [stem] = stems.as_slice() else {
        return Err(move_err(format!("{} holds {} data file(s) (`*.wmv`): it must be the directory the move made, `NAME.format1` or `NAME.format2`, with the one", backup_dir.display(), stems.len())));
    };
    // (a directory a move made before the product was renamed holds `NAME.tfmd`)
    let mut backup = Paths::of(&backup_dir.join(stem));
    if !exists(&backup.data) && exists(&backup.old_data()) {
        backup.data = backup.old_data();
    }
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if canon(&backup.data) == canon(&live.data) || canon(backup_dir) == canon(&dir_of(&live)) {
        return Err(move_err(format!("{} is the live data directory (or holds the live data file): --from is the directory of the OLD files, `NAME.format1` or `NAME.format2`", backup_dir.display())));
    }
    for p in [&backup.data, &backup.key, &backup.audit, &backup.archive, &live.archive] {
        if !exists(p) {
            return Err(Error::Missing(p.to_path_buf()));
        }
    }
    let db_key = read_key_file(&backup, master)?;
    // it must be what a move kept: a data file of storage format 1 (`NAME.format1`) or 2 (`NAME.format2`)
    let backup_format = RawFile::open(&backup.data, &db_key, Access::ReadOnly)?.format()?;
    if backup_format != 1 && backup_format != 2 {
        return Err(move_err(format!("{} is in storage format {}, not 1 or 2: --from is the directory of the old files the move kept", backup.data.display(), backup_format)));
    }
    if exists(out) {
        return Err(Error::Exists(out.to_path_buf()));
    }
    copy_new(&backup.data, out)?;
    // the switches the system database held for this database when it moved are in its move record
    let held = RawFile::open(&live.data, &db_key, Access::ReadOnly)?
        .get(ks::MOVE_RECORD, crate::MOVE_RECORD_KEY)?
        .and_then(|v| crate::MoveRecord::parse(&v))
        .map(|m| m.held)
        .unwrap_or_default();
    let applied = replay_held(out, &db_key, &live.archive, archive::Until::End, name == SYSTEM_NAME, &backup, Some(&crate::field_root(master)), &held)?;
    // the restored file against the live one
    let live_file = RawFile::open(&live.data, &db_key, Access::ReadOnly)?;
    let mut want: BTreeMap<(Keyspace, Vec<u8>), [u8; 32]> = BTreeMap::new();
    live_file.scan_all(&mut |r| {
        want.insert((r.ks, r.key.clone()), crypto::hash(&r.value));
    })?;
    let restored = RawFile::open(out, &db_key, Access::ReadOnly)?;
    let mut differences = Vec::new();
    let mut rows = 0u64;
    restored.scan_all(&mut |r| {
        rows += 1;
        match want.remove(&(r.ks, r.key.clone())) {
            Some(h) if h == crypto::hash(&r.value) => {}
            Some(_) => differences.push(format!("keyspace {} row {} differs", r.ks, describe(&r.key))),
            None => differences.push(format!("keyspace {} row {} is in the restored file only", r.ks, describe(&r.key))),
        }
    })?;
    for (k, key) in want.keys() {
        differences.push(format!("keyspace {} row {} is in the live file only", k, describe(key)));
    }
    differences.truncate(50);
    Ok(Restored { file: out.to_path_buf(), batches: applied.batches as u64, rows, differences })
}

/// The dry run: what the move would do, changing nothing.  The caller holds the database's lock.
pub fn plan(paths: &Paths, name: &str, db_key: &SecretKey, opts: &Options) -> Result<Plan> {
    analyse(paths, name, db_key, opts)
}

#[cfg(test)]
#[path = "migrate_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "move3_tests.rs"]
mod tests_v3;

/// The command `wmv db migrate [--dry-run] NAME`: takes the database's lock (so nothing else
/// writes it meanwhile), reads its key and plans or moves it.
pub fn migrate_database(base: &Path, master: &SecretKey, dry_run: bool, opts: &Options) -> Result<Outcome> {
    crate::refuse_backup(base)?;
    let mut paths = Paths::of(base);
    // A database made under the project's first name (`NAME.tfmd`) is renamed once, as every command that opens one does; a dry run
    // changes nothing, so it reads the file under the name it has.
    if dry_run {
        if !exists(&paths.data) && exists(&paths.old_data()) {
            paths.data = paths.old_data();
        }
    } else {
        paths.adopt_old_name().map_err(|detail| Error::File { file: paths.old_data(), detail })?;
    }
    for p in [&paths.data, &paths.audit, &paths.archive] {
        if !exists(p) {
            return Err(Error::Missing(p.to_path_buf()));
        }
    }
    let name = base.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let _lock = take_lock(&paths, &name)?;
    let db_key = read_key_file(&paths, master)?;
    let format = RawFile::open(&paths.data, &db_key, Access::ReadOnly)?.format()?;
    // the master key opens the encrypted dates the move rewrites
    let mut opts = Options { field_root: Some(crate::field_root(master)), master: Some(master.clone()), ..opts.clone() };
    // the switches the system database holds for this database (when it is not the system database)
    if opts.held.is_none() && format == 1 {
        opts.held = Some(held_for(base, &name, master)?);
    }
    let opts = &opts;
    if dry_run {
        return Ok(Outcome::Planned(Box::new(analyse(&paths, &name, &db_key, opts)?)));
    }
    if format >= FORMAT {
        finish_pending(&paths, &db_key, master)?;
        return Ok(Outcome::Current);
    }
    move_database(&paths, &name, &db_key, opts).map(Outcome::Moved)
}
