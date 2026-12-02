// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Retention and the cut of the live archive (backup design 1a and 2).
//!
//! Keep `keep_days` days AND at least `keep_min` verified backups per database (floor 1; 0 is refused).  Prune runs
//! only after a backup of the database was made and verified in the same run - so a run of failed nights deletes
//! nothing - and never removes a backup that a prepared restore, a drill or an off-site copy is using (one lock per
//! database; a `STAMP.using` marker beside the folder).  FAILED copies, copies that need an earlier kit and copies on
//! an abandoned line are aged out by the days and never counted.  The live archive is cut only up to the position of
//! the OLDEST retained verified backup on the current line, here and nowhere else.

use super::list::{self, Entry, State};
use super::names;
use super::{db_dir, lock, BackupError, Kind};
use crate::Database;
use crypto::SecretKey;
use std::path::{Path, PathBuf};

/// The retention rule of one run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    pub keep_days: u64,
    pub keep_min: u64,
}

/// One backup the rule removes, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    pub stamp: String,
    pub folder: String,
    pub reason: String,
}

/// What a run of the rule does to one database.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub keep: Vec<String>,
    pub remove: Vec<Removal>,
}

/// What a prune did.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub db: String,
    pub dry_run: bool,
    pub as_of_ms: u64,
    pub keep: Vec<String>,
    pub removed: Vec<Removal>,
    /// The live archive was cut to this frame (None: not cut).
    pub archive_cut_to: Option<u64>,
    /// Why nothing was removed or cut, when that is not obvious.
    pub note: Option<String>,
}

/// `keep_min` 0 is refused: with none kept, a run of failed nights could leave nothing.
pub fn check_rule(rule: &Rule) -> Result<(), BackupError> {
    if rule.keep_min == 0 {
        return Err(BackupError::new(Kind::Refused, "keep-min 0 is refused: at least one verified backup is always kept"));
    }
    // keep-days 0 is legal with a keep-min of 1 or more: keep exactly the newest N verified backups
    Ok(())
}

fn age_secs(e: &Entry, as_of_ms: u64) -> u64 {
    let made = names::secs_of_stamp(&e.stamp).unwrap_or(0).max(0) as u64;
    (as_of_ms / 1000).saturating_sub(made)
}

/// The rule applied to the backups of one database as of `as_of_ms`: reads, changes nothing.
pub fn plan(entries: &[Entry], rule: &Rule, as_of_ms: u64, in_use: &dyn Fn(&str) -> bool) -> Plan {
    let days_secs = rule.keep_days.saturating_mul(86_400);
    let current_line = entries.iter().filter(|e| e.state == State::Verified).map(|e| e.manifest.line).max();
    // the verified backups that count: the current line, newest archive position first
    let mut counted: Vec<&Entry> = entries.iter().filter(|e| e.state == State::Verified && Some(e.manifest.line) == current_line).collect();
    counted.sort_by(|a, b| b.manifest.position.cmp(&a.manifest.position).then(b.stamp.cmp(&a.stamp)));
    let mut p = Plan::default();
    for e in entries {
        // with 0 days nothing is kept for its age: the newest keep-min verified ones are what stays
        let old = rule.keep_days == 0 || age_secs(e, as_of_ms) > days_secs;
        let verdict: Option<String> = match &e.state {
            State::Verified if Some(e.manifest.line) == current_line => {
                let rank = counted.iter().position(|c| c.stamp == e.stamp).unwrap_or(usize::MAX);
                (old && rank as u64 >= rule.keep_min).then(|| format!("older than {} days and not among the newest {} verified", rule.keep_days, rule.keep_min))
            }
            State::Verified => old.then(|| format!("on an abandoned line, older than {} days (never counted)", rule.keep_days)),
            State::Failed => old.then(|| format!("a FAILED copy older than {} days (never counted)", rule.keep_days)),
            State::NeedsKit(g) => old.then(|| format!("needs kit {}, older than {} days (never counted)", g, rule.keep_days)),
            // a folder with no manifest is not WebMV's to remove
            State::Unverified(_) => None,
        };
        match verdict {
            Some(reason) if in_use(&e.stamp) => {
                p.keep.push(format!("{} (in use by a restore, a drill or an off-site copy: {})", e.folder, reason));
            }
            Some(reason) => p.remove.push(Removal { stamp: e.stamp.clone(), folder: e.folder.clone(), reason }),
            None => p.keep.push(e.folder.clone()),
        }
    }
    p
}

fn marker_exists(root: &Path, name: &str, stamp: &str) -> bool {
    db_dir(root, name).join(format!("{}.using", stamp)).exists()
}

/// Runs the rule on database `name`: re-verifies the newest verified backup (the run's own proof that there is
/// one), removes what the rule says, and cuts the live archive (`live`, when the database is open here) to the
/// oldest retained verified backup on the current line.  `dry_run` reads only and removes and cuts nothing.
pub fn prune(root: &Path, name: &str, live: Option<&Database>, master: &SecretKey, master_gen: u32, rule: &Rule, as_of_ms: u64, dry_run: bool) -> Result<Report, BackupError> {
    if !names::valid_db_name(name) {
        return Err(BackupError::new(Kind::NotFound, format!("{} is not a database name", name)));
    }
    check_rule(rule)?;
    let _lock = if dry_run { None } else { Some(lock(root, name)?) };
    let entries = list::of_database(root, name, Some(master));
    let p = plan(&entries, rule, as_of_ms, &|s| marker_exists(root, name, s));
    let mut rep = Report { db: name.to_string(), dry_run, as_of_ms, keep: p.keep.clone(), ..Report::default() };
    if dry_run {
        rep.removed = p.remove;
        return Ok(rep);
    }
    let newest = entries.iter().find(|e| e.state == State::Verified);
    let Some(newest) = newest else {
        rep.note = Some("there is no verified backup of this database: nothing was removed".into());
        return Ok(rep);
    };
    // A prune is the end of a run that made and verified a backup: the newest verified one is checked again now.
    match super::verify::check_dir(&newest.dir, name, &newest.stamp, master, master_gen) {
        super::verify::Check::Verified(_) => {}
        super::verify::Check::Wrong(why) | super::verify::Check::Unchecked(why) => {
            rep.note = Some(format!("the newest backup ({}) does not verify now, so nothing was removed: {}", newest.stamp, why));
            return Ok(rep);
        }
        super::verify::Check::NeedsKit(_) => {
            rep.note = Some("the newest backup needs an earlier recovery kit, so nothing was removed".into());
            return Ok(rep);
        }
    }
    for r in &p.remove {
        let dir = db_dir(root, name).join(&r.folder);
        super::make::remove_tree(&dir)?;
        rep.removed.push(r.clone());
    }
    if !p.remove.is_empty() {
        super::make::sync_dir(&db_dir(root, name))?;
    }
    // the cut: the oldest retained verified backup on the current line
    if let Some(db) = live {
        let left: Vec<&Entry> = entries.iter().filter(|e| e.state == State::Verified && !p.remove.iter().any(|r| r.folder == e.folder)).collect();
        let line = left.iter().map(|e| e.manifest.line).max();
        let oldest = left.iter().filter(|e| Some(e.manifest.line) == line).map(|e| (e.manifest.position, &e.manifest.chain_hash)).min();
        if let Some((pos, chain)) = oldest {
            let arch = &db.journals().archive;
            if pos > arch.base_seq() && pos <= arch.last_seq() {
                // only along the chain the backup recorded: another hash here means the archive is not that backup's
                if arch.hash_of(pos).ok().flatten().map(|h| crypto::to_hex(&h)).as_deref() == Some(chain.as_str()) {
                    arch.cut_to(pos)?;
                    rep.archive_cut_to = Some(pos);
                } else {
                    rep.note = Some(format!("the live archive was not cut: its frame {} is not the one the oldest retained backup recorded", pos));
                }
            }
        }
    }
    Ok(rep)
}

/// `backup prune --open`: removes the open backups of `name` (made while `backup_security` was `open`), as long as a
/// sealed verified backup exists to stand in for them.  `dry_run` removes nothing.
pub fn prune_open(root: &Path, name: &str, master: &SecretKey, dry_run: bool) -> Result<Report, BackupError> {
    if !names::valid_db_name(name) {
        return Err(BackupError::new(Kind::NotFound, format!("{} is not a database name", name)));
    }
    let _lock = if dry_run { None } else { Some(lock(root, name)?) };
    let entries = list::of_database(root, name, Some(master));
    let mut rep = Report { db: name.to_string(), dry_run, as_of_ms: journal::audit::now_ms(), ..Report::default() };
    let sealed_verified = entries.iter().any(|e| e.state == State::Verified && e.manifest.security == "sealed");
    for e in &entries {
        if e.manifest.security != "open" {
            rep.keep.push(e.folder.clone());
        } else if !sealed_verified {
            rep.keep.push(format!("{} (open; kept because no sealed verified backup of {} exists yet: make one with `wmv backup now`)", e.folder, name));
            rep.note = Some("no open backup was removed: there is no sealed verified backup to stand in for them yet".into());
        } else if marker_exists(root, name, &e.stamp) {
            rep.keep.push(format!("{} (open; in use)", e.folder));
        } else {
            rep.removed.push(Removal { stamp: e.stamp.clone(), folder: e.folder.clone(), reason: "an open backup, removed early".into() });
        }
    }
    if !dry_run {
        for r in &rep.removed {
            super::make::remove_tree(&db_dir(root, name).join(&r.folder))?;
        }
        if !rep.removed.is_empty() {
            super::make::sync_dir(&db_dir(root, name))?;
        }
    }
    Ok(rep)
}

/// `backup prune --retired` (key-rotation-names.md row 17, s15 D5): removes the backups of `name` that are of a RETIRED generation - one
/// that needs an old kit, or whose database key is not the live database's (the same `db_id`, another `db_key_id`: a rekey changed it) - and the
/// archives a rekey closed (`NAME.wal-archive.G`, G below the generation in use), only while a verified backup under the current key exists.
/// A retired backup stays `verified` (a current kit opens it) until this removes it.  `dry_run` removes nothing.
pub fn prune_retired(root: &Path, name: &str, live: &Database, master: &SecretKey, dry_run: bool) -> Result<Report, BackupError> {
    prune_retired_with(root, name, live, master, dry_run, None)
}

/// True when the backup is of the live database (same `db_id`) under its CURRENT database key.
pub fn is_current(live: &Database, e: &Entry) -> bool {
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    let live_key = super::manifest::key_id(live.key_file().db_key.key(), "tfmd database key id v1");
    e.manifest.db_id == live.db_id() && e.manifest.db_key_id == live_key
}

/// True when the backup is RETIRED (s15 D5): it needs an old kit, or it is of the live database under another database key.
pub fn is_retired(live: &Database, e: &Entry) -> bool {
    matches!(e.state, State::NeedsKit(_)) || (e.manifest.db_id == live.db_id() && !is_current(live, e) && e.manifest.data_format != 0)
}

/// What `Removal::reason` says of a folder a restore's swap kept beside the database (`NAME.before-restore-STAMP`).
pub const KEPT_FOLDER_REASON: &str = "the folder a restore kept (under the old database key)";

/// The folders `NAME.before-restore-STAMP` beside the live database that are RETIRED (s16 item 5): their key file (re-sealed under the master
/// in use by a rotation) is of this database (the same `db_id`) under another database key than the live one - a rekey changed it since.
/// A kept folder under the live database key is not retired, and one whose key file does not open is left alone.
pub fn retired_kept_folders(live: &Database, name: &str, master: &SecretKey) -> Vec<PathBuf> {
    let Some(dir) = live.paths().base.parent().map(|d| if d.as_os_str().is_empty() { Path::new(".").to_path_buf() } else { d.to_path_buf() }) else { return Vec::new() };
    let prefix = format!("{}{}", name, super::swap::KEPT_INFIX);
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut v: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix) && e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .filter(|p| match crate::keyfile::read_v2(&crate::Paths::of(&p.join(name)), master) {
            Ok(kf) => kf.db_id == live.db_id() && kf.db_key.key().as_bytes() != live.key_file().db_key.key().as_bytes(),
            Err(_) => false,
        })
        .collect();
    v.sort();
    v
}

/// As `prune_retired`; `offsite_block` is the reason a retired backup may not be removed even though a verified backup under the current
/// keys exists here: the off-site setting is on and its off-site copy does not exist (or cannot be looked at).  None: nothing holds it.
pub fn prune_retired_with(root: &Path, name: &str, live: &Database, master: &SecretKey, dry_run: bool, offsite_block: Option<&str>) -> Result<Report, BackupError> {
    if !names::valid_db_name(name) {
        return Err(BackupError::new(Kind::NotFound, format!("{} is not a database name", name)));
    }
    let _lock = if dry_run { None } else { Some(lock(root, name)?) };
    let entries = list::of_database(root, name, Some(master));
    let current = |e: &Entry| is_current(live, e);
    let retired = |e: &Entry| is_retired(live, e);
    let mut rep = Report { db: name.to_string(), dry_run, as_of_ms: journal::audit::now_ms(), ..Report::default() };
    let local_stands_in = entries.iter().any(|e| e.state == State::Verified && current(e));
    let stands_in = local_stands_in && offsite_block.is_none();
    for e in &entries {
        if !retired(e) {
            rep.keep.push(e.folder.clone());
        } else if local_stands_in && !stands_in {
            let why = offsite_block.unwrap_or("");
            rep.keep.push(format!("{} (retired; kept because {})", e.folder, why));
            rep.note = Some(format!("no retired backup was removed: {}", why));
        } else if !stands_in {
            rep.keep.push(format!("{} (retired; kept because no verified backup of {} under its current keys exists yet: make one with `wmv backup now`)", e.folder, name));
            rep.note = Some("no retired backup was removed: there is no verified backup under the current keys to stand in for them yet".into());
        } else if marker_exists(root, name, &e.stamp) {
            rep.keep.push(format!("{} (retired; in use)", e.folder));
        } else {
            rep.removed.push(Removal { stamp: e.stamp.clone(), folder: e.folder.clone(), reason: "a backup of a retired key generation".into() });
        }
    }
    // the archives a rekey closed: under a key that was changed
    let mut closed: Vec<PathBuf> = Vec::new();
    let paths = live.paths();
    if let (Some(dir), Some(base)) = (paths.archive.parent(), paths.archive.file_name().map(|n| n.to_string_lossy().into_owned())) {
        let dir = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if let Some(g) = n.strip_prefix(&format!("{}.", base)).and_then(|g| g.parse::<u32>().ok()) {
                    if g < live.generations().1 {
                        closed.push(e.path());
                    }
                }
            }
        }
    }
    closed.sort();
    if stands_in || entries.is_empty() {
        for p in &closed {
            let f = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            rep.removed.push(Removal { stamp: String::new(), folder: f, reason: "the archive a rekey closed (under the old database key)".into() });
        }
    } else {
        for p in &closed {
            rep.keep.push(format!("{} (a closed archive, kept until a verified backup under the current keys exists)", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
        }
    }
    // the folders a restore's swap kept beside the database, of a key that was changed (s16 item 5)
    for p in retired_kept_folders(live, name, master) {
        let f = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if stands_in || entries.is_empty() {
            rep.removed.push(Removal { stamp: String::new(), folder: f, reason: KEPT_FOLDER_REASON.into() });
        } else {
            rep.keep.push(format!("{} (a folder a restore kept, kept until a verified backup under the current keys exists)", f));
        }
    }
    if !dry_run {
        for r in &rep.removed {
            if r.reason == KEPT_FOLDER_REASON {
                let dir = paths.base.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
                super::make::remove_tree(&dir.join(&r.folder))?;
            } else if r.stamp.is_empty() {
                let p = paths.archive.with_file_name(&r.folder);
                std::fs::remove_file(&p).map_err(BackupError::from)?;
            } else {
                super::make::remove_tree(&db_dir(root, name).join(&r.folder))?;
            }
        }
        if rep.removed.iter().any(|r| !r.stamp.is_empty()) {
            super::make::sync_dir(&db_dir(root, name))?;
        }
        if rep.removed.iter().any(|r| r.stamp.is_empty()) {
            if let Some(d) = paths.archive.parent().filter(|d| !d.as_os_str().is_empty()) {
                super::make::sync_dir(d)?;
            }
        }
    }
    Ok(rep)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::manifest::Manifest;

    fn entry(stamp: &str, position: u64, state: State, line: u64) -> Entry {
        let m = Manifest {
            db: "main".into(),
            db_id: String::new(),
            stamp: stamp.into(),
            created_ms: 0,
            tfmd_version: String::new(),
            data_format: 3,
            archive_magic: String::new(),
            cipher: vec![],
            position,
            chain_hash: String::new(),
            state_position: position,
            segment_base: 0,
            segment_base_hash: String::new(),
            segment_frames: 0,
            line,
            parent_line: None,
            fork_position: None,
            audit_count: 0,
            audit_head: String::new(),
            records: 0,
            master_id: String::new(),
            db_key_id: String::new(),
            master_gen: 1,
            db_key_gen: 1,
            field_root_gen: 1,
            kind: "full".into(),
            base: String::new(),
            security: "sealed".into(),
            files: vec![],
            erasure_ledger: None,
            recovery: None,
            extra: vec![],
        };
        Entry { db: "main".into(), stamp: stamp.into(), folder: if state == State::Failed { format!("FAILED-{}", stamp) } else { stamp.into() }, dir: Default::default(), state, manifest: m, bytes: 0, abandoned: false }
    }

    // 2025-11-25 00:00:00 UTC
    const AS_OF: u64 = 20_417 * 86_400 * 1000;

    #[test]
    fn it_keeps_the_days_and_the_minimum_and_counts_only_verified_backups() {
        let rule = Rule { keep_days: 14, keep_min: 3 };
        let all = vec![
            entry("20251124-033000", 50, State::Verified, 0),
            entry("20251110-033000", 40, State::Verified, 0),
            entry("20251101-033000", 30, State::Verified, 0),
            entry("20251020-033000", 20, State::Verified, 0),
            entry("20251010-033000", 10, State::Verified, 0),
            entry("20251023-033000", 25, State::Failed, 0),
            entry("20251124-040000", 60, State::Failed, 0),
        ];
        let p = plan(&all, &rule, AS_OF, &|_| false);
        let gone: Vec<&str> = p.remove.iter().map(|r| r.folder.as_str()).collect();
        // the three newest verified stay whatever their age; the two older verified go; an old FAILED goes, a new one stays
        assert_eq!(gone, vec!["20251020-033000", "20251010-033000", "FAILED-20251023-033000"]);
        assert!(p.keep.iter().any(|k| k == "FAILED-20251124-040000"));
    }

    #[test]
    fn failed_nights_are_not_counted_so_the_last_verified_ones_stay() {
        let rule = Rule { keep_days: 1, keep_min: 2 };
        let all = vec![entry("20251101-033000", 30, State::Verified, 0), entry("20251020-033000", 20, State::Verified, 0), entry("20251010-033000", 10, State::Verified, 0)];
        let p = plan(&all, &rule, AS_OF, &|_| false);
        assert_eq!(p.remove.len(), 1);
        assert_eq!(p.remove[0].folder, "20251010-033000");
    }

    #[test]
    fn keep_days_zero_keeps_exactly_the_newest_keep_min_verified() {
        let rule = Rule { keep_days: 0, keep_min: 2 };
        assert!(check_rule(&rule).is_ok());
        let all = vec![entry("20251124-033000", 50, State::Verified, 0), entry("20251124-023000", 40, State::Verified, 0), entry("20251124-013000", 30, State::Verified, 0), entry("20251124-003000", 20, State::Verified, 0)];
        let p = plan(&all, &rule, AS_OF, &|_| false);
        assert_eq!(p.remove.iter().map(|r| r.folder.as_str()).collect::<Vec<_>>(), vec!["20251124-013000", "20251124-003000"]);
    }

    #[test]
    fn a_backup_in_use_is_not_removed_and_keep_min_zero_is_refused() {
        let rule = Rule { keep_days: 1, keep_min: 1 };
        let all = vec![entry("20251101-033000", 30, State::Verified, 0), entry("20251020-033000", 20, State::Verified, 0)];
        let p = plan(&all, &rule, AS_OF, &|s| s == "20251020-033000");
        assert!(p.remove.is_empty());
        assert!(check_rule(&Rule { keep_days: 14, keep_min: 0 }).is_err());
    }

    #[test]
    fn a_backup_on_an_abandoned_line_is_never_counted() {
        let rule = Rule { keep_days: 14, keep_min: 1 };
        let all = vec![entry("20251124-033000", 5, State::Verified, 1), entry("20251120-033000", 90, State::Verified, 0), entry("20251001-033000", 80, State::Verified, 0)];
        let p = plan(&all, &rule, AS_OF, &|_| false);
        // line 1 is the current line: its one backup is the one that counts; the line-0 ones are kept by days only
        assert_eq!(p.remove.iter().map(|r| r.folder.as_str()).collect::<Vec<_>>(), vec!["20251001-033000"]);
    }
}
