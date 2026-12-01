// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Restore drills (backup design 4; `cleanroom/shared/backup-stage4-names.md`): the proof that the backups can be
//! put back.  A drill takes the newest verified backup of a database, replays it and the frames since it - up to the
//! live archive position pinned at the start - into a scratch folder `DATA/backups/.drill-ID/`, compares the number of
//! records of the replayed copy with the live database's at that position, and re-checks the manifest MAC and every
//! file's SHA-256 of every retained backup on the current line.
//!
//! A drill only reads.  It never renames a backup (`backup verify` owns `FAILED-`), never opens the drilled database
//! as a database of its own (no jobs, no events, no entry in its audit), and leaves nothing behind: the scratch folder
//! and the `STAMP.using` markers it made are removed whatever happened, and a start removes any a killed process left.
//! What a drill found is a RESULT (`Verdict::Failed`), never an error: only a held lock (`Kind::Busy`) or a name that
//! is not one is refused.  The caller (`auth::System`) writes the system audit entry.

use super::list::{self, Entry, State};
use super::manifest;
use super::restore::{self, Request, Target};
use super::{db_dir, lock, names, paths_in, BackupError, Kind};
use crate::Database;
use crypto::SecretKey;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// The scratch folder of a drill is `DATA/backups/.drill-ID/` (ID: 32 lower-case hex digits).
pub const SCRATCH_PREFIX: &str = ".drill-";
/// `STAMP.using` beside a backup the drill reads, so prune never removes it.
pub const USING_SUFFIX: &str = ".using";

/// How a drill ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// It replayed, matched the live count and re-checked every retained backup.
    Ok,
    /// It found damage, a count that differs, or no verified backup.
    Failed,
    /// It could not start for want of space: nothing was checked.
    Skipped,
}

impl Verdict {
    pub fn word(self) -> &'static str {
        match self {
            Verdict::Ok => "ok",
            Verdict::Failed => "failed",
            Verdict::Skipped => "skipped",
        }
    }
}

/// What a drill of one database found.
#[derive(Debug, Clone)]
pub struct Drilled {
    pub db: String,
    /// The backup the replay started from (None: there was none).
    pub stamp: Option<String>,
    pub verdict: Verdict,
    /// When the verdict was reached (milliseconds since the epoch).
    pub at_ms: u64,
    /// The live archive position the replay was pinned to (None when nothing was replayed).
    pub position: Option<u64>,
    /// Frames replayed after the backup's own position.
    pub frames: u64,
    /// Records in the replayed copy.
    pub records: u64,
    /// Records in the live database at the pinned position.
    pub live_records: u64,
    /// Retained backups whose manifest MAC and file sums were re-checked.
    pub rechecked: u64,
    /// The stamps of retained backups whose sums or MAC did not hold.
    pub damaged: Vec<String>,
    /// What was wrong, or why it was skipped (None for `ok`).
    pub detail: Option<String>,
    /// Where the base backup was read: `local`, or `offsite` (the far copy, stage 6 row 93).
    pub source: &'static str,
}

impl Drilled {
    fn blank(db: &str) -> Drilled {
        Drilled { db: db.to_string(), stamp: None, verdict: Verdict::Ok, at_ms: 0, position: None, frames: 0, records: 0, live_records: 0, rechecked: 0, damaged: Vec::new(), detail: None, source: "local" }
    }
    fn fail(&mut self, detail: String) {
        self.verdict = Verdict::Failed;
        self.detail = Some(detail);
    }
}

/// Removes what a drill leaves when it ends, however it ends: its markers and its scratch folder.
struct Guard {
    markers: Vec<PathBuf>,
    scratch: Option<PathBuf>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        for m in &self.markers {
            let _ = std::fs::remove_file(m);
        }
        if let Some(s) = &self.scratch {
            let _ = super::make::remove_tree(s);
        }
    }
}

/// Re-checks one backup folder without opening anything: the manifest's name and stamp, the files' SHA-256 against
/// `SHA256SUMS` and against the manifest, and the manifest's MAC under the key of the backup's own key file.  Err says
/// what is wrong, naming the file.
pub fn recheck(dir: &Path, name: &str, stamp: &str, master: &SecretKey) -> Result<(), String> {
    let mtext = std::fs::read_to_string(dir.join(super::MANIFEST_FILE)).map_err(|e| format!("{}: cannot be read: {}", super::MANIFEST_FILE, crate::master::reason(&e)))?;
    let read = manifest::parse(&mtext).map_err(|m| format!("{}: {}", super::MANIFEST_FILE, m))?;
    let man = &read.manifest;
    if man.db != name || man.stamp != stamp {
        return Err(format!("{}: it is of {} {}, not {} {}", super::MANIFEST_FILE, man.db, man.stamp, name, stamp));
    }
    let sums_text = std::fs::read_to_string(dir.join(super::SUMS_FILE)).map_err(|e| format!("{}: cannot be read: {}", super::SUMS_FILE, crate::master::reason(&e)))?;
    let sums = super::verify::parse_sums(&sums_text).ok_or_else(|| format!("{}: it is not a list of sums", super::SUMS_FILE))?;
    let mut wanted: Vec<String> = man.files.iter().map(|f| f.name.clone()).collect();
    wanted.push(super::MANIFEST_FILE.to_string());
    for n in &wanted {
        let (sha, size) = super::sha::file_digest(&dir.join(n)).map_err(|e| format!("{}: cannot be read: {}", n, crate::master::reason(&e)))?;
        if sums.get(n) != Some(&sha) {
            return Err(format!("{}: sha256 differs from {}", n, super::SUMS_FILE));
        }
        if let Some(f) = man.files.iter().find(|f| &f.name == n) {
            if f.sha256 != sha || f.size != size {
                return Err(format!("{}: sha256 or size differs from the {}", n, super::MANIFEST_FILE));
            }
        }
    }
    let own = super::oldmaster::master_of(man, master).unwrap_or_else(|| master.clone());
    match crate::keyfile::read_any(&paths_in(dir, name), &own) {
        Ok(crate::keyfile::Read::V2(kf)) => {
            if !read.mac_holds(kf.db_key.key()) {
                return Err(format!("{}: its MAC does not hold", super::MANIFEST_FILE));
            }
        }
        Ok(_) => return Err(format!("{}.key: it is not a version 2 key file", name)),
        Err(e) => return Err(format!("{}.key: {}", name, e)),
    }
    Ok(())
}

/// A refusal of the replay, with what the re-check had already found said first (a damaged older backup is why a replay
/// may not chain).  A space shortage, a held lock and an unknown name are said as they are.
fn with_reasons(e: BackupError, reasons: &[String]) -> BackupError {
    if reasons.is_empty() || matches!(e.kind, Kind::Busy | Kind::NotFound | Kind::Space { .. }) {
        return e;
    }
    BackupError::new(e.kind, format!("{}; {}", reasons.join("; "), e.message))
}

/// A start's tidying: every `DATA/backups/.drill-*` scratch folder and every `STAMP.using` marker a killed drill left.
/// (Only a start calls it: while a drill runs its scratch is its own.)
pub fn tidy(root: &Path) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with(SCRATCH_PREFIX) {
            let _ = super::make::remove_tree(&e.path());
        } else if names::valid_db_name(&n) && e.path().is_dir() {
            if let Ok(inner) = std::fs::read_dir(e.path()) {
                for f in inner.flatten() {
                    if f.file_name().to_string_lossy().ends_with(USING_SUFFIX) {
                        let _ = std::fs::remove_file(f.path());
                    }
                }
            }
        }
    }
}

/// Drills database `live`: see the module's text.  `Err` only when the database's lock is held (`Kind::Busy`) or its
/// name is not a name; everything a drill finds is in the answer.
pub fn run(root: &Path, data_dir: &Path, live: &Database, master: &SecretKey, master_gen: u32) -> Result<Drilled, BackupError> {
    run_from(root, data_dir, live, master, master_gen, None)
}

/// As `run`; with `far` (a ledger-vouched off-site copy of the newest verified backup, a folder `FOLDER/NAME/STAMP`) the base backup is
/// read from it - it is checked against its own sums and copied into the scratch folder, so the replay proves the FAR copy restores.
pub fn run_from(root: &Path, data_dir: &Path, live: &Database, master: &SecretKey, master_gen: u32, far: Option<&Path>) -> Result<Drilled, BackupError> {
    let name = live.name().to_string();
    if !names::valid_db_name(&name) {
        return Err(BackupError::new(Kind::NotFound, format!("{} is not a database name", name)));
    }
    std::fs::create_dir_all(root)?;
    let _ = std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700));
    let _lock = lock(root, &name)?;
    let mut out = Drilled::blank(&name);
    let mut guard = Guard { markers: Vec::new(), scratch: None };
    if let Err(e) = inner(root, data_dir, live, master, master_gen, far, &mut out, &mut guard) {
        match e.kind {
            Kind::Busy | Kind::NotFound => return Err(e),
            Kind::Space { needed, free } => {
                out.verdict = Verdict::Skipped;
                out.position = None;
                out.detail = Some(format!("short of space: the drill of {} needs {} bytes where the backups are kept and {} are free; nothing was checked", name, needed, free));
            }
            _ => out.fail(e.message),
        }
    }
    drop(guard);
    out.at_ms = names::ms_now();
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn inner(root: &Path, data_dir: &Path, live: &Database, master: &SecretKey, master_gen: u32, far: Option<&Path>, out: &mut Drilled, guard: &mut Guard) -> Result<(), BackupError> {
    let name = live.name().to_string();
    let entries = list::of_database(root, &name, Some(master));
    let retained: Vec<&Entry> = entries.iter().filter(|e| e.state == State::Verified && !e.abandoned).collect();
    let Some(newest) = retained.first().copied() else {
        out.fail(format!("there is no verified backup of {} to drill: run `tfmd backup now {}`", name, name));
        return Ok(());
    };
    out.stamp = Some(newest.stamp.clone());
    // the backups the drill reads are marked, so prune never removes one while it is read
    for e in &retained {
        let m = db_dir(root, &name).join(format!("{}{}", e.stamp, USING_SUFFIX));
        if std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&m).is_ok() {
            guard.markers.push(m);
        }
    }
    // the sums and the manifest of every retained backup (decay in the older ones shows here)
    let mut reasons: Vec<String> = Vec::new();
    for e in &retained {
        out.rechecked += 1;
        if let Err(why) = recheck(&e.dir, &name, &e.stamp, master) {
            out.damaged.push(e.stamp.clone());
            reasons.push(format!("the backup {} is damaged: {}", e.stamp, why));
        }
    }
    if out.damaged.iter().any(|s| *s == newest.stamp) {
        // the base itself is damaged: nothing is replayed from it
        out.fail(format!("{}; nothing was replayed (`tfmd backup verify {}` makes the damaged copy FAILED-)", reasons.join("; "), name));
        return Ok(());
    }
    // the live position and count, pinned once: a writer keeps writing during the drill
    let (pin_seq, live_records) = {
        let pin = live.backup_pin()?;
        (pin.archive.seq, super::make::records_of_pin(&pin.data)?)
    };
    out.live_records = live_records;
    // the scratch folder, inside the backups folder, owner only
    let scratch = root.join(format!("{}{}", SCRATCH_PREFIX, crypto::to_hex(&crypto::random_bytes(16))));
    std::fs::create_dir(&scratch)?;
    guard.scratch = Some(scratch.clone());
    std::fs::set_permissions(&scratch, std::fs::Permissions::from_mode(0o700))?;
    // the off-site source: the far copy, checked on its own and copied into a view that holds it alone (the restore then reads
    // exactly that backup, never a foreign folder beside it)
    let view = scratch.join("offsite-view");
    let mut base_root: &Path = root;
    if let Some(fd) = far {
        let stamp = fd.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        super::offsite::check_copy(fd).map_err(|why| BackupError::failed(format!("the off-site copy {} of {} does not check: {}", stamp, name, why)))?;
        let dst = view.join(&name).join(&stamp);
        std::fs::create_dir_all(&dst)?;
        for e in std::fs::read_dir(fd)?.flatten() {
            if e.metadata().map(|m| m.is_file()).unwrap_or(false) {
                std::fs::copy(e.path(), dst.join(e.file_name()))?;
            }
        }
        base_root = &view;
        out.source = "offsite";
    }
    let req = Request { data_dir, root: base_root, lock_root: root, name: &name, target: Target::Before(pin_seq + 1), as_name: None, master, master_gen, live: Some(live), now_ms: names::ms_now() };
    let ch = restore::choose(&req).map_err(|e| with_reasons(e, &reasons))?;
    out.stamp = Some(ch.base.stamp.clone());
    // the backup's own key file travels with the copy (still wrapped: nothing is written in the clear)
    {
        let from = paths_in(&ch.base.dir, &name).key;
        let to = scratch.join(format!("{}.key", name));
        std::fs::copy(&from, &to)?;
        std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o600))?;
    }
    let built = restore::build(&req, &ch, &name, &scratch, false).map_err(|e| with_reasons(e, &reasons))?;
    out.position = Some(ch.stop);
    out.frames = ch.stop.saturating_sub(ch.base.manifest.position);
    out.records = built.records;
    let mut problems = reasons.clone();
    if ch.stop != pin_seq {
        problems.push(format!("the replay stopped at frame {} and the live position was {}", ch.stop, pin_seq));
    }
    if built.records != live_records {
        problems.push(format!("records {} against {} (the replayed copy against the live database at position {})", built.records, live_records, pin_seq));
    }
    if !problems.is_empty() {
        out.fail(problems.join("; "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_removes_scratch_folders_and_markers_and_nothing_else() {
        let root = std::env::temp_dir().join(format!("tfmd-drill-tidy-{}", std::process::id()));
        let _ = super::super::make::remove_tree(&root);
        std::fs::create_dir_all(root.join(".drill-0123456789abcdef0123456789abcdef")).unwrap();
        std::fs::write(root.join(".drill-0123456789abcdef0123456789abcdef").join("main.tfmd"), b"x").unwrap();
        std::fs::create_dir_all(root.join("main").join("20251125-030000")).unwrap();
        std::fs::write(root.join("main").join("20251125-030000.using"), b"").unwrap();
        std::fs::create_dir_all(root.join(".locks")).unwrap();
        tidy(&root);
        assert!(!root.join(".drill-0123456789abcdef0123456789abcdef").exists());
        assert!(!root.join("main").join("20251125-030000.using").exists());
        assert!(root.join("main").join("20251125-030000").is_dir());
        assert!(root.join(".locks").is_dir());
        let _ = super::super::make::remove_tree(&root);
    }

    #[test]
    fn the_words_of_a_verdict() {
        assert_eq!((Verdict::Ok.word(), Verdict::Failed.word(), Verdict::Skipped.word()), ("ok", "failed", "skipped"));
    }
}
