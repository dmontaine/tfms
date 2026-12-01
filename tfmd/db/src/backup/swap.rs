// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The swap (backup design 3, `cleanroom/shared/backup-stage3-names.md` 1f): the prepared copy takes the place of the
//! live database's data file and archive; the live `.audit` and `.key` stay.
//!
//! The swap is JOURNALED, so a crash leaves the old database or the new one, never a mix:
//!
//! 1. with the database paused, `NAME.swap.intent` is written and fsynced (phase `intent`), the old data file and
//!    archive (and a copy of the key file) are kept whole in `NAME.before-restore-STAMP/` (made as `.partial` and
//!    renamed), and every connection of the old files is closed and the old handle retired;
//! 2. the prepared data file, then the prepared archive, are renamed over the live ones (nothing else touches them);
//! 3. the intent says phase `swapped`;
//! 4. the database is opened again, and that open finishes the swap: the audit journal gains the fork (one entry that
//!    names who, the restore id, the backup, the position and time restored to and the abandoned tail, then an anchor
//!    of the restored archive's last frame), the line is written, sequences are raised to the live values, the
//!    database starts quiet, the prepared folder and the intent are removed.
//!
//! An open that finds the intent (`recover`) undoes it when the prepared data file is still in the prepared folder
//! (nothing of the live files was replaced), and finishes it otherwise.  Each finishing step can be done again.

use super::line::Line;
use super::restore::{self, hash_of_hex, jget, jnum, jstr};
use super::{lock, names, paths_in, BackupError, Kind};
use crate::Database;
use crypto::SecretKey;
use journal::archive::Archive;
use journal::audit::AuditJournal;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use store::Reader;
use text::json::{self, Json};

/// `NAME.swap.intent` beside the database: the swap's journal record.
pub const INTENT_SUFFIX: &str = ".swap.intent";
/// `NAME.before-restore-STAMP`: where the old data and archive are kept (never removed by tfmd).
pub const KEPT_INFIX: &str = ".before-restore-";

pub fn intent_path(data_dir: &Path, name: &str) -> PathBuf {
    data_dir.join(format!("{}{}", name, INTENT_SUFFIX))
}

/// A swap that was found interrupted at an open, and what was done about it (for the system audit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovered {
    pub db: String,
    pub restore_id: String,
    /// `finished` or `undone`.
    pub outcome: &'static str,
}

static RECOVERED: Mutex<Vec<Recovered>> = Mutex::new(Vec::new());

/// The interrupted swaps found (and finished or undone) since the last call.
pub fn take_recovered() -> Vec<Recovered> {
    std::mem::take(&mut *RECOVERED.lock().unwrap_or_else(|e| e.into_inner()))
}

/// As `take_recovered`, for one database only (what is found of the others stays).
pub fn take_recovered_for(db: &str) -> Vec<Recovered> {
    let mut all = RECOVERED.lock().unwrap_or_else(|e| e.into_inner());
    let (mine, rest): (Vec<Recovered>, Vec<Recovered>) = std::mem::take(&mut *all).into_iter().partition(|r| r.db == db);
    *all = rest;
    mine
}

/// The swap's journal record.
#[derive(Debug, Clone)]
pub(crate) struct Intent {
    restore_id: String,
    db: String,
    /// The folder the old data is kept in (`NAME.before-restore-STAMP`).
    kept: String,
    /// `intent` (nothing of the live files is replaced yet) or `swapped`.
    phase: String,
    position: u64,
    chain_hash: String,
    line: Line,
    backup: String,
    instant_ms: u64,
    abandoned_position: u64,
    abandoned_hash: String,
    lost_after: u64,
    /// The live sequences (name in hex, value): raised in the restored database unless `exactly`.
    sequences: Vec<(String, u64)>,
    exactly: bool,
    system: bool,
    at_ms: u64,
    pid: u64,
    /// Set in memory by `recover`: this open is not the one the swap itself made.
    recovered: bool,
}

impl Intent {
    fn to_json(&self) -> Json {
        let n = |v: u64| Json::Num(v.to_string());
        Json::Obj(vec![
            ("restore_id".into(), Json::Str(self.restore_id.clone())),
            ("db".into(), Json::Str(self.db.clone())),
            ("kept".into(), Json::Str(self.kept.clone())),
            ("phase".into(), Json::Str(self.phase.clone())),
            ("position".into(), n(self.position)),
            ("chain_hash".into(), Json::Str(self.chain_hash.clone())),
            ("line".into(), self.line.to_json()),
            ("backup".into(), Json::Str(self.backup.clone())),
            ("instant_ms".into(), n(self.instant_ms)),
            ("abandoned_position".into(), n(self.abandoned_position)),
            ("abandoned_hash".into(), Json::Str(self.abandoned_hash.clone())),
            ("lost_after".into(), n(self.lost_after)),
            ("sequences".into(), Json::Arr(self.sequences.iter().map(|(k, v)| Json::Arr(vec![Json::Str(k.clone()), n(*v)])).collect())),
            ("exactly".into(), Json::Bool(self.exactly)),
            ("system".into(), Json::Bool(self.system)),
            ("at_ms".into(), n(self.at_ms)),
            ("pid".into(), n(self.pid)),
        ])
    }

    fn from_json(j: &Json) -> Option<Intent> {
        let Json::Obj(o) = j else { return None };
        let b = |k: &str| matches!(jget(o, k), Some(Json::Bool(true)));
        let mut sequences = Vec::new();
        if let Some(Json::Arr(items)) = jget(o, "sequences") {
            for it in items {
                if let Json::Arr(p) = it {
                    if let (Some(Json::Str(k)), Some(Json::Num(v))) = (p.first(), p.get(1)) {
                        sequences.push((k.clone(), v.parse().ok()?));
                    }
                }
            }
        }
        Some(Intent {
            restore_id: jstr(o, "restore_id")?,
            db: jstr(o, "db")?,
            kept: jstr(o, "kept")?,
            phase: jstr(o, "phase")?,
            position: jnum(o, "position")?,
            chain_hash: jstr(o, "chain_hash")?,
            line: Line::from_json(jget(o, "line")?)?,
            backup: jstr(o, "backup")?,
            instant_ms: jnum(o, "instant_ms")?,
            abandoned_position: jnum(o, "abandoned_position")?,
            abandoned_hash: jstr(o, "abandoned_hash")?,
            lost_after: jnum(o, "lost_after")?,
            sequences,
            exactly: b("exactly"),
            system: b("system"),
            at_ms: jnum(o, "at_ms").unwrap_or(0),
            pid: jnum(o, "pid").unwrap_or(0),
            recovered: false,
        })
    }

    /// Writes the record whole (a file made beside, fsynced, renamed over), and the directory.
    fn write(&self, path: &Path) -> std::io::Result<()> {
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        let _ = std::fs::remove_file(&tmp);
        {
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
            f.write_all(format!("{}\n", self.to_json().to_text()).as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path)?;
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            super::make::sync_dir(dir)?;
        }
        Ok(())
    }

    fn read(path: &Path) -> Option<Intent> {
        let t = std::fs::read_to_string(path).ok()?;
        Intent::from_json(&json::parse(t.trim()).ok()?)
    }
}

/// What a swap asks for.
pub struct SwapRequest<'a> {
    pub data_dir: &'a Path,
    /// `DATA/backups`: where the database's lock is kept.
    pub lock_root: &'a Path,
    pub name: &'a str,
    pub restore_id: &'a str,
    /// Do not raise the sequences to the live values.
    pub exactly: bool,
    pub master: &'a SecretKey,
    pub now_ms: u64,
    /// The live database (open here); it is closed and retired by the swap.
    pub live: &'a Database,
    /// A test's way of stopping the swap as a crash would, leaving the files as they are at that step: `closed` (the
    /// old handle is closed, the intent is written, nothing is renamed), `data` (the data file is in place, the
    /// archive is not).  Always None outside tests.
    pub stop_after: Option<&'static str>,
}

/// A swap that was done.
#[derive(Debug, Clone)]
pub struct Swapped {
    pub db: String,
    pub restore_id: String,
    pub backup: String,
    pub instant_ms: u64,
    pub last_transaction: u64,
    pub lost_after: u64,
    pub abandoned_position: u64,
    pub abandoned_hash: String,
    pub kept: String,
    pub line: Line,
    pub records: u64,
}

fn sync_data_dir(dir: &Path) -> Result<(), BackupError> {
    super::make::sync_dir(dir).map_err(BackupError::from)
}

/// The prepared copy's facts that the swap needs, checked.
struct Ready {
    info: restore::PreparedInfo,
    paths: crate::Paths,
}

fn ready(req: &SwapRequest<'_>) -> Result<Ready, BackupError> {
    let not_found = |m: String| BackupError::new(Kind::RestoreNotFound, m);
    if !restore::valid_restore_id(req.restore_id) {
        return Err(not_found(format!("{:?} is not a restore id: it is the 32 hexadecimal digits `tfmd backup restore` answered", req.restore_id)));
    }
    let Some(info) = restore::prepared_of(req.data_dir, req.name) else {
        return Err(not_found(format!("there is no prepared copy of {}: prepare one with `tfmd backup restore {} ...`", req.name, req.name)));
    };
    if info.restore_id != req.restore_id || info.db != req.name {
        return Err(not_found(format!("the prepared copy of {} is not the restore {}", req.name, req.restore_id)));
    }
    if info.expires_ms <= req.now_ms {
        let _ = restore::discard(req.data_dir, req.name);
        return Err(BackupError::new(Kind::RestoreExpired, format!("the restore {} of {} expired at {}: it was removed; prepare a new one", req.restore_id, req.name, names::iso(info.expires_ms))));
    }
    let paths = crate::Paths::of(&restore::prepared_dir(req.data_dir, req.name).join(req.name));
    for p in [&paths.data, &paths.archive] {
        if !p.exists() {
            return Err(not_found(format!("the prepared copy of {} is incomplete ({} is missing): prepare it again", req.name, p.display())));
        }
    }
    Ok(Ready { info, paths })
}

/// Keeps the old data file (a consistent copy of the paused moment), the archive as far as it is valid, and the key file
/// in `NAME.before-restore-STAMP/`: made as `.partial` and renamed, folder 0500 and files 0400.
fn make_kept(live: &Database, data_dir: &Path, name: &str, kept: &str, archive_len: u64) -> Result<(), BackupError> {
    let partial = data_dir.join(format!("{}.partial", kept));
    let _ = super::make::remove_tree(&partial);
    std::fs::create_dir(&partial)?;
    std::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o700))?;
    let to = crate::Paths::of(&partial.join(name));
    let pin = live.sql.backup_pin()?;
    pin.copy_to(&to.data)?;
    drop(pin);
    {
        use std::io::Read;
        let src = std::fs::File::open(&live.paths.archive)?;
        let mut dst = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&to.archive)?;
        std::io::copy(&mut src.take(archive_len), &mut dst)?;
        dst.sync_all()?;
    }
    {
        let mut src = std::fs::File::open(&live.paths.key)?;
        let mut dst = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&to.key)?;
        std::io::copy(&mut src, &mut dst)?;
        dst.sync_all()?;
    }
    for p in [&to.data, &to.archive, &to.key] {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o400))?;
    }
    std::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o500))?;
    super::make::sync_dir(&partial)?;
    std::fs::rename(&partial, data_dir.join(kept))?;
    sync_data_dir(data_dir)
}

/// Swaps the prepared copy of `req.name` in for the live database.  The live handle is closed and retired; the answer
/// carries the database opened again (the new data).  A failure before the old files are touched leaves the live
/// database as it was; one after it is finished or undone by the next open (`recover`), which this function also
/// makes.
pub fn swap(req: &SwapRequest<'_>) -> Result<(Swapped, Database), BackupError> {
    let name = req.name;
    let live = req.live;
    let _lock = lock(req.lock_root, name)?;
    let rd = ready(req)?;
    let info = &rd.info;
    let db_key = live.key_file().db_key.key().clone();
    let parch = Archive::open_read_only(&rd.paths.archive, &db_key).map_err(|e| BackupError::failed(format!("the prepared copy's archive does not authenticate: {}", e)))?;
    let ppos = parch.position();
    // (a copy brought to the keys in use ends past the restore point: the frames of its values sealed again)
    if ppos.seq != info.archive_position || parch.db_id() != live.db_id() {
        return Err(BackupError::failed("the prepared copy is not the one its record says (its archive is another database's or ends elsewhere): prepare it again"));
    }
    // the new line: one more than the highest the database ever had
    let entries = super::list::of_database(req.lock_root, name, Some(req.master));
    let live_line = super::line::read(&live.paths.base);
    let highest = entries.iter().filter(|e| e.manifest.data_format != 0).map(|e| e.manifest.line).max().unwrap_or(0).max(live_line.number);
    let new_line = Line { number: highest + 1, parent: Some(info.line), fork_position: Some(info.last_transaction) };
    let mut stamp_ms = req.now_ms;
    let mut kept = format!("{}{}{}", name, KEPT_INFIX, names::stamp_of(stamp_ms));
    while req.data_dir.join(&kept).exists() || req.data_dir.join(format!("{}.partial", kept)).exists() {
        stamp_ms += 1000;
        kept = format!("{}{}{}", name, KEPT_INFIX, names::stamp_of(stamp_ms));
    }
    let ipath = intent_path(req.data_dir, name);
    let is_system = name == names::SYSTEM;
    // Paused: lost_after is computed again against the live position, the intent is written, the old data is kept,
    // and every connection of the old files is closed.
    let (facts, closed) = live.replace_under_pause(|| {
        let last = live.journals.archive.position();
        let sequences: Vec<(String, u64)> = if req.exactly {
            Vec::new()
        } else {
            live.sql
                .range(store::ks::SEQUENCES, None, None, store::Direction::Forward, None)?
                .into_iter()
                .filter_map(|(k, v)| <[u8; 8]>::try_from(v.as_slice()).ok().map(|b| (crypto::to_hex(&k), u64::from_be_bytes(b))))
                .collect()
        };
        let intent = Intent {
            restore_id: req.restore_id.to_string(),
            db: name.to_string(),
            kept: kept.clone(),
            phase: "intent".into(),
            position: ppos.seq,
            chain_hash: crypto::to_hex(&ppos.hash),
            line: new_line,
            backup: info.backup.clone(),
            instant_ms: info.instant_ms,
            abandoned_position: last.seq,
            abandoned_hash: crypto::to_hex(&last.hash),
            lost_after: last.seq.saturating_sub(info.last_transaction),
            sequences,
            exactly: req.exactly,
            system: is_system,
            at_ms: req.now_ms,
            pid: std::process::id() as u64,
            recovered: false,
        };
        intent.write(&ipath)?;
        if let Err(e) = make_kept(live, req.data_dir, name, &kept, last.len) {
            let _ = super::make::remove_tree(&req.data_dir.join(format!("{}.partial", kept)));
            let _ = super::make::remove_tree(&req.data_dir.join(&kept));
            let _ = std::fs::remove_file(&ipath);
            return Err(e);
        }
        Ok(intent)
    })?;
    let mut intent = facts;
    let base = live.paths.base.clone();
    let lock_file = {
        let mut s = base.as_os_str().to_owned();
        s.push(".lock");
        PathBuf::from(s)
    };
    if !closed {
        // the old handle is closed all the same: nothing was replaced, so the old files open again
        let _ = super::make::remove_tree(&req.data_dir.join(&kept));
        let _ = std::fs::remove_file(&ipath);
        let _ = std::fs::remove_file(&lock_file);
        let _ = Database::open(&base, req.master);
        return Err(BackupError::new(Kind::Busy, format!("{} still had reads in progress after ten seconds, so it was not swapped: try again", name)));
    }
    if req.stop_after == Some("closed") {
        // (a crash ends the process, and with it the old handle's lock)
        let _ = std::fs::remove_file(&lock_file);
        return Err(BackupError::failed("stopped after the old handle was closed (a test)"));
    }
    // From here the old handle writes nothing.  The prepared files take the live ones' places, the data file first.
    let swapped = (|| -> Result<(), BackupError> {
        for ext in ["-wal", "-shm"] {
            let mut s = live.paths.data.as_os_str().to_owned();
            s.push(ext);
            let _ = std::fs::remove_file(PathBuf::from(s));
        }
        std::fs::rename(&rd.paths.data, &live.paths.data)?;
        if req.stop_after == Some("data") {
            return Err(BackupError::failed("stopped after the data file was put in place (a test)"));
        }
        std::fs::rename(&rd.paths.archive, &live.paths.archive)?;
        sync_data_dir(req.data_dir)?;
        intent.phase = "swapped".into();
        intent.write(&ipath)?;
        Ok(())
    })();
    // a new lock file for the new open: the old handle keeps the old one, and is stale from now on
    let _ = std::fs::remove_file(&lock_file);
    if req.stop_after.is_some() {
        if let Err(e) = swapped {
            return Err(e);
        }
    }
    let reopened = Database::open(&base, req.master);
    let newdb = match (swapped, reopened) {
        (Ok(()), Ok(d)) => d,
        (Err(e), Ok(_)) => return Err(BackupError::failed(format!("the swap of {} was interrupted ({}): the database was opened again and its swap was finished or undone; look at `tfmd backup status`", name, e))),
        (_, Err(e)) => return Err(BackupError::failed(format!("{} was swapped but cannot be opened: {} (the next start finishes or undoes the swap from {})", name, e, ipath.display()))),
    };
    let records = info.records;
    Ok((
        Swapped {
            db: name.to_string(),
            restore_id: req.restore_id.to_string(),
            backup: info.backup.clone(),
            instant_ms: info.instant_ms,
            last_transaction: info.last_transaction,
            lost_after: intent.lost_after,
            abandoned_position: intent.abandoned_position,
            abandoned_hash: intent.abandoned_hash.clone(),
            kept,
            line: new_line,
            records,
        },
        newdb,
    ))
}

/// Run by an open once it holds the database's lock: an intent left by a swap is undone (nothing of the live files was
/// replaced) or finished (the prepared data file is in place).  Returns the intent whose finishing steps the open
/// runs, or None.
pub(crate) fn recover(paths: &crate::Paths, name: &str) -> crate::Result<Option<Intent>> {
    let data_dir = paths.base.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let ipath = intent_path(data_dir, name);
    if std::fs::symlink_metadata(&ipath).is_err() {
        return Ok(None);
    }
    let Some(mut it) = Intent::read(&ipath) else {
        return Err(crate::Error::File { file: ipath, detail: "the swap's journal record cannot be read: look at it and the folder NAME.prepared, then remove the record, or restore a backup".into() });
    };
    let io = |e: std::io::Error| crate::Error::Io(crate::master::reason(&e));
    let pdir = restore::prepared_dir(data_dir, name);
    let prepared = crate::Paths::of(&pdir.join(name));
    let note = |outcome: &'static str, it: &Intent| RECOVERED.lock().unwrap_or_else(|e| e.into_inner()).push(Recovered { db: name.to_string(), restore_id: it.restore_id.clone(), outcome });
    // found in phase `intent`, or left by another process: interrupted (the swap itself writes `swapped` before it opens)
    it.recovered = it.pid != std::process::id() as u64 || it.phase == "intent";
    if it.phase == "intent" {
        if prepared.data.exists() {
            // nothing of the live files was replaced: the swap is undone and the prepared copy stays for another try
            let _ = super::make::remove_tree(&data_dir.join(&it.kept));
            let _ = super::make::remove_tree(&data_dir.join(format!("{}.partial", it.kept)));
            std::fs::remove_file(&ipath).map_err(io)?;
            note("undone", &it);
            return Ok(None);
        }
        if prepared.archive.exists() {
            std::fs::rename(&prepared.archive, &paths.archive).map_err(io)?;
        }
        it.phase = "swapped".into();
        it.write(&ipath).map_err(io)?;
    }
    Ok(Some(it))
}

/// Run by an open after the archive and the audit journal are open and before they are compared: the audit journal gains
/// the fork (idempotent), and the database's line is written.
pub(crate) fn finish_in_open(paths: &crate::Paths, it: &Intent, audit: &AuditJournal, arch: &Archive) -> Result<(), crate::Error> {
    let bad = |m: String| crate::Error::File { file: paths.archive.clone(), detail: m };
    let hash = hash_of_hex(&it.chain_hash).ok_or_else(|| bad("the swap's journal record holds no chain hash".into()))?;
    if arch.last_seq() < it.position || arch.chain_hash_at(it.position).ok().flatten() != Some(hash) {
        return Err(bad(format!("the archive in place is not the restored one (it does not hold frame {} with the hash the swap recorded): the swap is not finished", it.position)));
    }
    let done = audit.last_anchor().map_err(|e| bad(e.to_string()))? == Some((it.position, hash));
    if !done {
        let params = vec![
            ("db", restore::jstring(&it.db)),
            ("restore_id", restore::jstring(&it.restore_id)),
            ("backup", restore::jstring(&it.backup)),
            ("position", restore::jnumber(it.position)),
            ("instant_utc", restore::jstring(&names::iso(it.instant_ms))),
            ("abandoned", Json::Obj(vec![("position".into(), restore::jnumber(it.abandoned_position)), ("chain_hash".into(), restore::jstring(&it.abandoned_hash))])),
            ("kept", restore::jstring(&it.kept)),
            ("line", it.line.to_json()),
            ("lost_after", restore::jnumber(it.lost_after)),
        ];
        let text = format!(
            "{} was restored to the backup {} at position {} ({}): {} transaction(s) after it are not in the database, they are kept in {}",
            it.db,
            it.backup,
            it.position,
            names::iso(it.instant_ms),
            it.lost_after,
            it.kept
        );
        // The system database's audit IS the system audit: its fork entry is the entry of the swap itself.
        let code = if it.system { "backup.restore_swapped" } else { "backup.restore_fork" };
        let entry = restore::event_entry(&it.db, &it.db, journal::audit::now_ms(), restore::note_json(code, &text, params));
        let anchor = AuditJournal::anchor_entry(&entry, it.position, &hash);
        audit.append(&[entry, anchor]).map_err(|e| bad(format!("the audit journal cannot take the fork entry: {}", e)))?;
    }
    super::line::write(&paths.base, &it.line).map_err(|e| bad(format!("the line cannot be written: {}", crate::master::reason(&e))))?;
    Ok(())
}

/// Run by an open once the database is assembled: sequences are raised to the live values, the database starts quiet,
/// and the prepared folder and the journal record are removed.  A step that fails leaves the record for the next open.
pub(crate) fn finish_after_open(db: &Database, it: &Intent) {
    let data_dir = db.paths.base.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let mut ok = true;
    if !it.exactly && !it.sequences.is_empty() {
        let mut b = store::Batch::new();
        for (k, v) in &it.sequences {
            let Some(name) = unhex(k) else { continue };
            let cur = db.sql.get(store::ks::SEQUENCES, &name).ok().flatten().and_then(|x| <[u8; 8]>::try_from(x.as_slice()).ok()).map(u64::from_be_bytes).unwrap_or(0);
            if cur < *v {
                b.put(store::ks::SEQUENCES, &name, &v.to_be_bytes());
            }
        }
        if !b.is_empty() {
            ok &= db.commit(b, &[]).is_ok();
        }
    }
    if !it.system {
        ok &= apply_quiet(db).is_ok();
    }
    if !ok {
        return;
    }
    let _ = restore::discard(data_dir, &it.db);
    let _ = std::fs::remove_file(intent_path(data_dir, &it.db));
    let _ = super::make::sync_dir(data_dir);
    if it.recovered {
        RECOVERED.lock().unwrap_or_else(|e| e.into_inner()).push(Recovered { db: it.db.clone(), restore_id: it.restore_id.clone(), outcome: "finished" });
    }
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    s.as_bytes().chunks(2).map(|p| Some(((p[0] as char).to_digit(16)? * 16 + (p[1] as char).to_digit(16)?) as u8)).collect()
}

/// A restored database starts quiet (design 3, N17): the AI, the API and the helper are off and its jobs are paused;
/// an administrator turns each back on.  The record is written through the commit path, so the archive replays it.
pub fn apply_quiet(db: &Database) -> Result<(), String> {
    use settings::{Overrides, Scope, Value};
    let mut o = match db.sql.get(store::ks::DB_SETTINGS, settings::KEY).map_err(|e| e.to_string())? {
        None => Overrides::new(),
        Some(v) => Overrides::decode(Scope::Database, &v)?,
    };
    for (n, v) in [("ai_enabled", false), ("api_enabled", false), ("helper_enabled", false), ("jobs_paused", true)] {
        let def = settings::find(n).ok_or_else(|| format!("{} is not a setting", n))?;
        o.set(def, Value::Bool(v));
    }
    let mut b = store::Batch::new();
    if o.is_empty() {
        b.delete(store::ks::DB_SETTINGS, settings::KEY);
    } else {
        b.put(store::ks::DB_SETTINGS, settings::KEY, &o.encode(Scope::Database));
    }
    db.commit(b, &[]).map_err(|e| e.to_string())
}

/// The files of the kept folder of a swap, for a check of what it holds.
pub fn kept_paths(data_dir: &Path, kept: &str, name: &str) -> crate::Paths {
    paths_in(&data_dir.join(kept), name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_swap_journal_record_reads_back() {
        let it = Intent {
            restore_id: "0".repeat(32),
            db: "main".into(),
            kept: "main.before-restore-20261126-030000".into(),
            phase: "intent".into(),
            position: 12,
            chain_hash: "ab".repeat(32),
            line: Line { number: 2, parent: Some(1), fork_position: Some(12) },
            backup: "20261126-020000".into(),
            instant_ms: 1_000,
            abandoned_position: 15,
            abandoned_hash: "cd".repeat(32),
            lost_after: 3,
            sequences: vec![("736571".into(), 9)],
            exactly: false,
            system: false,
            at_ms: 5,
            pid: 7,
            recovered: false,
        };
        let back = Intent::from_json(&json::parse(&it.to_json().to_text()).unwrap()).unwrap();
        assert_eq!((back.restore_id, back.phase, back.position, back.line, back.sequences, back.lost_after), (it.restore_id, it.phase, 12, it.line, it.sequences, 3));
        assert_eq!(unhex("736571"), Some(b"seq".to_vec()));
        assert_eq!(unhex("7"), None);
    }

    #[test]
    fn the_intent_and_kept_names_are_the_tables() {
        assert_eq!(intent_path(Path::new("/d"), "main"), PathBuf::from("/d/main.swap.intent"));
        assert!(!names::valid_new_db_name("main.before-restore-20261126-030000"));
        assert!(!names::valid_new_db_name("main.prepared"));
        assert!(names::valid_new_db_name("main2"));
    }
}
