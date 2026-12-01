// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Backups as the system runs them (backup design 1, 2, 5a, 8): the engine is `db::backup`; this is what needs the
//! system database - the settings (`backup_*`), the system audit (every backup, verification, prune and change of
//! the protection is one entry) and the opener of the databases - so the command line and the API do the same thing.

use crate::jx;
use crate::system::{Note, System};
use db::backup::list::{self, Entry, State};
use db::backup::make::{self, Made, Options};
use db::backup::prune::{self, Report, Rule};
use db::backup::verify::{self, Outcome};
use db::backup::{names, schedule, BackupError, Kind};
use journal::audit::{self, Action, Outcome as AuditOutcome};
use settings::{Scope, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use text::json::Json;

/// The backup settings as they are now.
#[derive(Debug, Clone)]
pub struct BackupSettings {
    pub enabled: bool,
    /// The weekly restore drill (`backup_drill_enabled`).
    pub drill_enabled: bool,
    pub time: String,
    pub keep_days: u64,
    pub keep_min: u64,
    pub scope: String,
    pub open: bool,
}

/// How long after a failed attempt the scheduled run tries a database again.
const RETRY_AFTER_MS: u64 = 15 * 60 * 1000;
/// A backup is late when the newest verified one is older than a night and this much grace.
const LATE_AFTER_MS: u64 = (24 + 3) * 3600 * 1000;

/// The message an `open` setting made anywhere but at the terminal is refused with.
pub const OPEN_REFUSED: &str = "Open backups can be set only at the machine's terminal, by an administrator who types `open` after reading the warning: run `tfmd backup security open` there. They are never set through the API, the studio or an agent.";

impl System {
    /// The folder the backups are kept in (`DATA/backups`).
    pub fn backups_root(&self) -> PathBuf {
        db::backup::root_of(&self.dir)
    }

    pub fn backup_settings(&self) -> BackupSettings {
        let o = self.system_overrides().unwrap_or_default();
        let get = |n: &str| o.value(settings::find(n).expect("in the registry"));
        BackupSettings {
            enabled: get("backup_enabled").as_bool().unwrap_or(true),
            drill_enabled: get("backup_drill_enabled").as_bool().unwrap_or(true),
            time: get("backup_time").as_text().unwrap_or("03:30").to_string(),
            keep_days: get("backup_keep_days").as_u64().unwrap_or(14),
            keep_min: get("backup_keep_min").as_u64().unwrap_or(3),
            scope: get("backup_scope").as_text().unwrap_or("all").to_string(),
            open: get("backup_security").as_text() == Some("open"),
        }
    }

    /// Sets `backup_security` to `open`.  Only the command line, at the machine's terminal, calls this (after the
    /// warning and the typed word): `set_system_setting` and `apply_settings` refuse the value.
    pub fn set_backup_security_open_at_terminal(&self, actor: &str, client: &str) -> Result<Option<settings::Change>, String> {
        self.set_backup_security(true, actor, client)
    }

    /// Sets `backup_security` back to `sealed` (any way a setting is set).
    pub fn set_backup_security_sealed(&self, actor: &str, client: &str) -> Result<Option<settings::Change>, String> {
        self.set_backup_security(false, actor, client)
    }

    fn set_backup_security(&self, open: bool, actor: &str, client: &str) -> Result<Option<settings::Change>, String> {
        let def = settings::lookup(Scope::System, "backup_security")?;
        let v = Value::Text(if open { "open" } else { "sealed" }.to_string());
        let _g = self.settings_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut o = self.system_overrides()?;
        let old = o.value(def);
        if old == v {
            return Ok(None);
        }
        o.set(def, v.clone());
        // the two settings never disagree (names table 130'): `open` backups are the kit level `open`; sealed again is `stick`
        let kdef = settings::lookup(Scope::System, "backup_kit_proof")?;
        if open {
            o.set(kdef, Value::Text("open".to_string()));
        } else if o.value(kdef).as_text() == Some("open") {
            o.set(kdef, Value::Text("stick".to_string()));
        }
        let change = settings::Change::new(Scope::System, None, def, old, v);
        let note = Note::new(if open { "backup.security_open" } else { "backup.security_sealed" }, if open { "open backups switched on at the machine's terminal: each backup also holds its database's key in the clear" } else { "backups are sealed again: the next backups are sealed, the open ones already made stay readable until they age out" });
        let entry = System::event_entry(actor, client, Action::PermissionChange, AuditOutcome::Success, "backup_security", &note.to_json().to_text());
        self.commit_sys_overrides(&o, &[entry])?;
        Ok(Some(change))
    }

    /// The database `name` (the system database or one of the data directory's), opened here.
    pub fn backup_target(&self, name: &str) -> Result<db::Database, BackupError> {
        if !names::valid_db_name(name) {
            return Err(BackupError::new(Kind::NotFound, format!("{} is not a database name (lower-case letters, digits, '_', '-' and '.')", name)));
        }
        if name == names::SYSTEM {
            return Ok(self.db.clone());
        }
        match self.open_database(name) {
            Ok(Some(d)) => Ok(d),
            Ok(None) => Err(BackupError::new(Kind::NotFound, format!("there is no database {} in {}; the databases here: {}", name, self.dir.display(), self.backup_all_names().join(", ")))),
            Err(m) => Err(BackupError::failed(m)),
        }
    }

    /// Every database of the data directory, the system database last.
    pub fn backup_all_names(&self) -> Vec<String> {
        let mut v = self.database_names();
        v.push(names::SYSTEM.to_string());
        v
    }

    /// The databases the nightly run covers (`backup_scope`), the system database always, last.
    pub fn backup_scope_names(&self) -> Vec<String> {
        let s = self.backup_settings();
        let all = self.backup_all_names();
        if s.scope == "all" {
            return all;
        }
        let wanted: Vec<&str> = s.scope.split(',').map(str::trim).collect();
        all.into_iter().filter(|n| n == names::SYSTEM || wanted.contains(&n.as_str())).collect()
    }

    pub(crate) fn audit_backup(&self, actor: &str, client: &str, ok: bool, db: &str, code: &str, text: String, note: impl FnOnce(Note) -> Note) {
        let n = note(Note::new(code, text).s("db", db));
        let _ = self.audit_note(actor, client, Action::KeyEvent, if ok { AuditOutcome::Success } else { AuditOutcome::Failed }, db, &n);
    }

    /// One backup of `name`, verified, and its audit entry (a failure is one too).
    pub fn backup_one(&self, name: &str, actor: &str, client: &str) -> Result<Made, BackupError> {
        match self.backup_target(name) {
            Ok(d) => self.backup_handle(&d, actor, client),
            Err(e) => Err(e),
        }
    }

    /// As `backup_one`, for a database the caller holds open (a database just made).
    pub fn backup_handle(&self, d: &db::Database, actor: &str, client: &str) -> Result<Made, BackupError> {
        let name = d.name();
        if self.rotation_busy() {
            return Err(BackupError::new(Kind::Busy, "a master key rotation is starting: no key file is written until it has finished (`tfmd key status`)".to_string()));
        }
        if db::rekey::is_held(d) {
            return Err(BackupError::new(Kind::Busy, format!("{} is being rekeyed (its files are rebuilt under a new key for a few seconds): try again", name)));
        }
        let open = self.backup_settings().open;
        // every sealed backup carries the lock that opens the master key with the recovery secret (K11); the secret is made now when there is none (K14)
        let recovery = match self.recovery_member(!open, actor, client) {
            Ok(m) => Ok(m),
            Err(_) if open => Ok(None),
            Err(e) => Err(BackupError::failed(format!("the recovery lock could not be made, so the backup of {} was not made: {}", name, e))),
        };
        let r = recovery.and_then(|recovery| make::backup_now(&self.backups_root(), d, &self.master, &Options { open, now_ms: None, recovery }));
        match &r {
            Ok(m) => self.audit_backup(actor, client, true, name, "backup.made", format!("backup {} of {} made and verified (archive position {}, {} records{})", m.stamp, name, m.archive_position, m.records, if m.security == "open" { ", open" } else { "" }), |n| n.s("stamp", &m.stamp).n("position", m.archive_position).n("records", m.records).s("security", &m.security)),
            Err(e) => self.audit_backup(actor, client, false, name, "backup.failed", format!("the backup of {} failed: {}", name, e), |n| n.s("reason", &e.message)),
        }
        r
    }

    /// Backs up each of `names` in the order given, one at a time: each answer, in order.  (`--all` is
    /// `backup_all_names()`: the system database last, so it knows every database and grant the run's other backups
    /// need, and holds their audit entries.)
    pub fn backup_many(&self, names: &[String], actor: &str, client: &str) -> Vec<(String, Result<Made, BackupError>)> {
        names.iter().map(|n| (n.clone(), self.backup_one(n, actor, client))).collect()
    }

    /// How long the backups that end a rotation wait for another backup, verification or prune of the same database (30 minutes).
    pub const FINISH_WAIT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

    /// As `backup_many`, for the backups that END a rotation: when another backup, verification or prune of a database is running (its lock is
    /// held), it WAITS for that to end (polling, at most `max_wait`) and then makes its own; after that long the answer is the Busy one.
    pub fn backup_many_waiting(&self, names: &[String], actor: &str, client: &str, max_wait: std::time::Duration) -> Vec<(String, Result<Made, BackupError>)> {
        let start = std::time::Instant::now();
        names
            .iter()
            .map(|n| {
                loop {
                    // look first without making: a refused attempt would be one more failed backup in the audit
                    if let Err(e) = db::backup::lock(&self.backups_root(), n) {
                        if e.kind == Kind::Busy && start.elapsed() < max_wait {
                            std::thread::sleep(std::time::Duration::from_millis(100));
                            continue;
                        }
                    }
                    let r = self.backup_one(n, actor, client);
                    match &r {
                        Err(e) if e.kind == Kind::Busy && start.elapsed() < max_wait => std::thread::sleep(std::time::Duration::from_millis(100)),
                        _ => return (n.clone(), r),
                    }
                }
            })
            .collect()
    }

    /// The backups, optionally of one database, newest first within each database.
    pub fn backup_entries(&self, db: Option<&str>) -> Vec<Entry> {
        match db {
            Some(n) => list::of_database(&self.backups_root(), n, Some(&self.master)),
            None => list::all(&self.backups_root(), Some(&self.master)),
        }
    }

    /// Verifies one backup of `db` (`stamp`), or every one of it (None); each answer.  Wrong ones are renamed
    /// `FAILED-STAMP`, ones that cannot be checked are left; one audit entry for the verification.
    pub fn backup_verify(&self, db: &str, stamp: Option<&str>, actor: &str, client: &str) -> Result<Vec<Outcome>, BackupError> {
        if !names::valid_db_name(db) {
            return Err(BackupError::new(Kind::NotFound, format!("{} is not a database name", db)));
        }
        let gen = self.db.key_file().master_gen;
        let stamps: Vec<String> = match stamp {
            Some(s) => vec![s.to_string()],
            None => {
                let mut v: Vec<String> = self.backup_entries(Some(db)).into_iter().map(|e| e.stamp).collect();
                v.sort();
                v
            }
        };
        let mut out = Vec::new();
        for s in &stamps {
            out.push(verify::verify_folder(&self.backups_root(), db, s, &self.master, gen)?);
        }
        let summary = |o: &Outcome| match o {
            Outcome::Verified { stamp, .. } => format!("{} verified", stamp),
            Outcome::NeedsKit { stamp, generation } => format!("{} needs kit {}", stamp, generation),
            Outcome::Failed { stamp, why } => format!("{} FAILED: {}", stamp, why),
            Outcome::Unchecked { stamp, why } => format!("{} could not be checked: {}", stamp, why),
        };
        let bad = out.iter().any(|o| matches!(o, Outcome::Failed { .. }));
        // "your kit opens this backup", proven without the paper (K18): each verified backup's own lock opened with the stored K
        let (mut opens, mut not_opens) = (0u64, 0u64);
        for o in &out {
            if let Outcome::Verified { stamp, .. } = o {
                let text = std::fs::read_to_string(self.backups_root().join(db).join(stamp).join(db::backup::MANIFEST_FILE)).unwrap_or_default();
                if let Ok(r) = db::backup::manifest::parse(&text) {
                    match self.recovery_opens(r.manifest.recovery.as_ref()) {
                        Some(true) => opens += 1,
                        Some(false) => not_opens += 1,
                        None => {}
                    }
                }
            }
        }
        self.audit_backup(actor, client, !bad, db, "backup.verified", format!("verification of the backups of {}: {}", db, out.iter().map(summary).collect::<Vec<_>>().join("; ")), |n| {
            n.n("checked", out.len() as u64).n("failed", out.iter().filter(|o| matches!(o, Outcome::Failed { .. })).count() as u64).n("kit_opens", opens).n("kit_not_opening", not_opens)
        });
        Ok(out)
    }

    /// Prunes the backups of `db`: the settings' rule unless `rule` is given (a one-run override).  `dry_run` reads
    /// only.  The live archive is cut to the oldest retained verified backup.
    pub fn backup_prune(&self, db: &str, rule: Option<Rule>, as_of_ms: Option<u64>, dry_run: bool, actor: &str, client: &str) -> Result<Report, BackupError> {
        let s = self.backup_settings();
        let rule = rule.unwrap_or(Rule { keep_days: s.keep_days, keep_min: s.keep_min });
        if self.drill_hold(db) {
            // while a failed drill stands (a damaged backup would still count toward keep-min, and prune could remove the
            // older good ones) nothing of this database is removed: what the rule would remove is said as kept, and why
            let mut rep = prune::prune(&self.backups_root(), db, None, &self.master, self.db.key_file().master_gen, &rule, as_of_ms.unwrap_or_else(audit::now_ms), true)?;
            rep.dry_run = dry_run;
            let held: Vec<String> = rep.removed.drain(..).map(|r| format!("{} (kept, reason: drill_failed; the rule would remove it: {})", r.folder, r.reason)).collect();
            rep.keep.extend(held);
            rep.archive_cut_to = None;
            rep.note = Some(drill_hold_note(db));
            return Ok(rep);
        }
        let live = if dry_run { None } else { self.backup_target(db).ok() };
        let rep = prune::prune(&self.backups_root(), db, live.as_ref(), &self.master, self.db.key_file().master_gen, &rule, as_of_ms.unwrap_or_else(audit::now_ms), dry_run)?;
        if !dry_run {
            self.audit_backup(actor, client, true, db, "backup.pruned", format!("prune of the backups of {}: {} removed{}", db, rep.removed.len(), rep.archive_cut_to.map_or(String::new(), |p| format!(", the live archive cut to frame {}", p))), |n| n.n("removed", rep.removed.len() as u64).n("keep_days", rule.keep_days).n("keep_min", rule.keep_min));
        }
        Ok(rep)
    }

    /// `backup prune --open`: removes the open backups (once a sealed verified one stands in for them).
    pub fn backup_prune_open(&self, db: &str, dry_run: bool, actor: &str, client: &str) -> Result<Report, BackupError> {
        if self.drill_hold(db) {
            let mut rep = prune::prune_open(&self.backups_root(), db, &self.master, true)?;
            rep.dry_run = dry_run;
            let held: Vec<String> = rep.removed.drain(..).map(|r| format!("{} (kept, reason: drill_failed; {})", r.folder, r.reason)).collect();
            rep.keep.extend(held);
            rep.note = Some(drill_hold_note(db));
            return Ok(rep);
        }
        let rep = prune::prune_open(&self.backups_root(), db, &self.master, dry_run)?;
        if !dry_run {
            self.audit_backup(actor, client, true, db, "backup.pruned", format!("the open backups of {} removed early: {}", db, rep.removed.len()), |n| n.n("removed", rep.removed.len() as u64).b("open_only", true));
        }
        Ok(rep)
    }

    /// `backup prune --retired`: the backups of retired generations (a key rotation or a rekey changed what opens them) and the archives a
    /// rekey closed, removed once a verified backup under the current keys stands in for them.  `dry_run` removes nothing.
    pub fn backup_prune_retired(&self, db: &str, dry_run: bool, actor: &str, client: &str) -> Result<Report, BackupError> {
        let live = self.backup_target(db)?;
        // with the off-site setting on, a retired backup goes only while its off-site copy under the current keys exists too (row 17)
        let block = self.offsite_retire_block(db, &live);
        let mut rep = prune::prune_retired_with(&self.backups_root(), db, &live, &self.master, dry_run, block.as_deref())?;
        // the retired copies in the off-site folder, under the database's one lock (the ledger is updated as retention does)
        let local_stands = list::of_database(&self.backups_root(), db, Some(&self.master)).iter().any(|e| e.state == State::Verified && prune::is_current(&live, e));
        if block.is_none() && local_stands {
            let _lock = if dry_run { None } else { Some(db::backup::lock(&self.backups_root(), db)?) };
            let far = self.offsite_prune_retired(db, &live, dry_run, actor, client);
            rep.removed.extend(far);
        }
        if !dry_run && !rep.removed.is_empty() {
            self.audit_backup(actor, client, true, db, "backup.pruned", format!("the retired backups of {} removed: {}", db, rep.removed.len()), |n| n.n("removed", rep.removed.len() as u64).b("retired_only", true));
        }
        Ok(rep)
    }

    // ---- the nightly run ------------------------------------------------------------------------------------------

    /// The schedule as a document: whether it runs, when, in which zone, when next (with its offset), the rule
    /// for a missed run, the retention and the scope.
    pub fn backup_schedule_json(&self, now_ms: u64) -> Json {
        let s = self.backup_settings();
        let zone = oslayer::tz::Zone::server();
        let (h, m) = schedule::parse_time(&s.time).unwrap_or((3, 30));
        let now = (now_ms / 1000) as i64;
        let next = schedule::next_at(&zone, now, h, m);
        let last = self.backup_entries(None).iter().filter(|e| e.state == State::Verified).map(|e| e.created_ms()).max();
        jx::obj(vec![
            ("enabled", jx::b(s.enabled)),
            ("time", jx::s(&s.time)),
            ("time_zone", jx::s(&zone.name())),
            ("next_at", if s.enabled { jx::s(&schedule::rfc3339_in(&zone, next)) } else { Json::Null }),
            ("missed", jx::s("run once")),
            ("scope", jx::s(&s.scope)),
            ("keep_days", jx::n(s.keep_days)),
            ("keep_min", jx::n(s.keep_min)),
            ("security", jx::s(if s.open { "open" } else { "sealed" })),
            ("last_backup_at", last.map_or(Json::Null, |ms| jx::s(&names::iso(ms)))),
            // after the flat members of the nightly backup: the weekly restore drill's own part
            ("drill", self.drill_schedule_json(now_ms)),
            // after the drill: off-site copies (stage 6)
            ("offsite", self.offsite_schedule_json()),
        ])
    }

    /// One pass of the nightly job (the scheduler calls it about once a second, cheaply when nothing is due):
    /// every database in scope that is due gets a backup and, only after that backup verified, its prune.
    /// `last_attempt` is the scheduler's memory of when a database was last tried in this process.
    pub fn backup_tick(&self, now_ms: u64, started_ms: u64, last_attempt: &mut HashMap<String, u64>) -> Vec<(String, Result<Made, BackupError>)> {
        let s = self.backup_settings();
        if !s.enabled {
            return Vec::new();
        }
        let zone = oslayer::tz::Zone::server();
        let Some((h, m)) = schedule::parse_time(&s.time) else { return Vec::new() };
        let mut out = Vec::new();
        for name in self.backup_scope_names() {
            if last_attempt.get(&name).is_some_and(|t| now_ms.saturating_sub(*t) < RETRY_AFTER_MS) {
                continue;
            }
            let newest = list::newest_verified(&self.backups_root(), &name, Some(&self.master)).map(|e| e.created_ms());
            if !schedule::due(now_ms, &zone, h, m, newest, started_ms) {
                continue;
            }
            last_attempt.insert(name.clone(), now_ms);
            let r = self.backup_one(&name, "backup schedule", "scheduler");
            if r.is_ok() {
                // the copy off-site in the same run (a failed copy keeps the local backup and is a health entry)
                let _ = self.offsite_after_backup(&name, "backup schedule", "scheduler");
                // only after a verified backup of THIS database in this run: the prune
                let _ = self.backup_prune(&name, None, None, false, "backup schedule", "scheduler");
            }
            out.push((name, r));
        }
        out
    }

    /// A `backup_scope` that names a database that is not there is refused, naming the ones there are.
    pub(crate) fn check_backup_scope(&self, scope: &str) -> Result<(), String> {
        if scope == "all" {
            return Ok(());
        }
        let have = self.backup_all_names();
        for n in scope.split(',').map(str::trim) {
            if !have.iter().any(|h| h == n) {
                return Err(format!("backup_scope names {}, which is not a database here: the databases here are {}", n, have.join(", ")));
            }
        }
        Ok(())
    }

    /// The newest `limits::BACKUP_AUDIT_WINDOW` entries of the system audit, oldest first: where the backup failure of a
    /// database, the end of a restore and (through the drill cache) the newest drill are looked for.
    pub(crate) fn backup_audit_window(&self) -> Option<Vec<(u64, journal::audit::Entry)>> {
        let window = limits::BACKUP_AUDIT_WINDOW;
        let count = self.db.journals().audit.count();
        self.db.journals().audit.entries(count.saturating_sub(window), window as usize).ok()
    }

    /// The reason the newest attempt at `db` failed, when it did: read from the system audit (where every attempt, made
    /// or failed, is an entry), so it can be kept whatever the state of the backups folder.  None when the newest
    /// attempt made a backup (or none was ever recorded).
    pub fn last_failure_of(&self, db: &str) -> Option<(String, String)> {
        let rows = self.backup_audit_window()?;
        let mut last: Option<(bool, u64, String)> = None;
        for (_, e) in rows {
            if e.action != Action::KeyEvent || e.record_id != db.as_bytes() {
                continue;
            }
            let Some(note) = e.after.as_deref().and_then(Note::parse) else { continue };
            match note.code.as_str() {
                "backup.made" => last = Some((false, e.time_ms, String::new())),
                "backup.failed" => last = Some((true, e.time_ms, note.params.iter().find(|(k, _)| k == "reason").and_then(|(_, v)| if let Json::Str(s) = v { Some(s.clone()) } else { None }).unwrap_or(note.text.clone()))),
                _ => {}
            }
        }
        match last {
            Some((true, at, why)) => Some((names::iso(at), why)),
            _ => None,
        }
    }

    // ---- status ---------------------------------------------------------------------------------------------------

    /// `backup status`: per database the newest verified backup and what needs attention (each with its remedy),
    /// and what concerns every backup (open backups, free space, the schedule).
    pub fn backup_status_json(&self, now_ms: u64) -> Json {
        let s = self.backup_settings();
        let root = self.backups_root();
        let health = |code: &str, detail: String, remedy: &str| jx::obj(vec![("code", jx::s(code)), ("detail", jx::s(&detail)), ("remedy", jx::s(remedy))]);
        let mut dbs = Vec::new();
        for name in self.backup_all_names() {
            let entries = list::of_database(&root, &name, Some(&self.master));
            let newest = entries.iter().find(|e| e.state == State::Verified && !e.abandoned);
            let mut h = Vec::new();
            match newest {
                None => h.push(health("no_backup", format!("{} has no verified backup", name), &format!("run `tfmd backup now {}`", name))),
                Some(e) => {
                    if e.created_ms() > now_ms + 5 * 60 * 1000 {
                        h.push(health("clock", format!("the newest backup of {} says it was made at {}, which is in the future", name, names::iso(e.created_ms())), "check the machine's clock; a backup from the future is never counted as fresh"));
                    } else if s.enabled && now_ms.saturating_sub(e.created_ms()) > LATE_AFTER_MS {
                        h.push(health("stale", format!("the newest verified backup of {} is from {}, older than the schedule allows", name, names::iso(e.created_ms())), &format!("run `tfmd backup now {}` and look at `tfmd backup schedule`", name)));
                    }
                }
            }
            if let Some((at, why)) = self.last_failure_of(&name) {
                h.push(health("failed", format!("the last attempt at {} failed: {}", at, why), "fix the cause (free space, permissions) and run the backup again"));
            }
            let nfailed = entries.iter().filter(|e| e.state == State::Failed).count();
            if nfailed > 0 {
                h.push(health("failed_copy", format!("{} backup(s) of {} were checked and found wrong (FAILED-): they are never used and age out with the days", nfailed, name), &format!("run `tfmd backup verify {}`, and make a new backup", name)));
            }
            let open_n = entries.iter().filter(|e| e.security() == "open").count();
            // restores (stage 3): the line, the prepared copy, the kept folders, and what a restored database waits for
            let line = list::current_line(&root, &name, &entries);
            if line.number > 0 && !entries.iter().any(|e| e.state == State::Verified && !e.abandoned && e.manifest.line == line.number) {
                h.push(health("line_base_missing", format!("{} is on line {} and has no verified backup on it: the backup taken after its restore failed, so a restore cannot start from this line yet", name, line.number), &format!("run `tfmd backup now {}`", name)));
            }
            let prepared = db::backup::restore::prepared_of(&self.dir, &name);
            if let Some(p) = &prepared {
                h.push(health("prepared_copy", format!("a prepared copy of {} waits (restore id {}, to the backup {} at {}); it expires at {}", name, p.restore_id, p.backup, names::iso(p.instant_ms), names::iso(p.expires_ms)), &format!("`tfmd backup swap {} {}` puts it in place, or let it expire", name, p.restore_id)));
            }
            if name != names::SYSTEM && self.jobs_paused(&name) {
                h.push(health(
                    "restored_quiet",
                    format!("{} started quiet after a restore: its jobs are paused (a run that came due is skipped, never run later) and its AI, API and helper switches are off", name),
                    &format!("when you have looked at it: `tfmd db api {} on`, `tfmd db ai {} on`, and `tfmd settings set jobs_paused false --db {}`", name, name, name),
                ));
            }
            // restore drills (stage 4): a failed or skipped last drill, and the last drill itself
            h.extend(self.drill_health(&name));
            h.extend(self.offsite_health_db(&name));
            let last_drill = self.last_drill_of(&name);
            let before: Vec<Json> = db::backup::restore::kept_of(&self.dir, &name).iter().map(|k| jx::obj(vec![("folder", jx::s(&k.folder)), ("created_at", jx::s(&names::iso(k.created_ms))), ("bytes", jx::n(k.bytes))])).collect();
            dbs.push(jx::obj(vec![
                ("db", jx::s(&name)),
                ("line", jx::n(line.number)),
                (
                    "prepared",
                    prepared.as_ref().map_or(Json::Null, |p| {
                        jx::obj(vec![("restore_id", jx::s(&p.restore_id)), ("backup", jx::s(&p.backup)), ("instant_utc", jx::s(&names::iso(p.instant_ms))), ("expires_at", jx::s(&names::iso(p.expires_ms))), ("bytes", jx::n(p.bytes))])
                    }),
                ),
                ("before_restore", Json::Arr(before)),
                ("backups", jx::n(entries.len() as u64)),
                ("verified", jx::n(entries.iter().filter(|e| e.state == State::Verified).count() as u64)),
                ("open", jx::n(open_n as u64)),
                ("newest", newest.map_or(Json::Null, |e| jx::s(&e.stamp))),
                ("newest_at", newest.map_or(Json::Null, |e| jx::s(&names::iso(e.created_ms())))),
                ("archive_position", newest.map_or(Json::Null, |e| jx::n(e.manifest.position))),
                ("health", Json::Arr(h)),
                ("last_drill", last_drill.as_ref().map_or(Json::Null, crate::drills::last_drill_json)),
                ("offsite", self.offsite_db_json(&name)),
            ]));
        }
        let mut g = Vec::new();
        if s.open {
            g.push(health("open_backups", "backups are open: each holds its database's key in the clear, so anyone who gets a copy of a backup can read everything in it, encrypted fields included".to_string(), "keep the backups where only you can reach them; `tfmd settings set backup_security sealed` makes the next ones sealed, and `tfmd backup prune --open` removes the open ones already made"));
        }
        if !s.enabled {
            g.push(health("disabled", "the nightly backup is off (backup_enabled)".to_string(), "`tfmd settings set backup_enabled true`"));
        }
        g.extend(self.drill_health_global());
        // the recovery key (stage 5): installation-wide, from the first status, also while backups are open once a sealed one is held
        g.extend(self.kit_health(now_ms));
        // a rotation that waits and the after-theft checklist (rows 63-65): each stands until tfmd sees the thing done
        g.extend(self.after_theft_health(now_ms));
        // off-site (stage 6): the disk the copies are on, and whether the folder is mounted
        g.extend(self.offsite_health_global());
        if let Some(free) = std::fs::create_dir_all(&root).ok().and_then(|_| oslayer::free_bytes(&root)) {
            if free < db::backup::FREE_MARGIN_BYTES * 2 {
                g.push(health("space", format!("{} bytes are free where the backups are kept, less than twice the margin a backup keeps ({})", free, db::backup::FREE_MARGIN_BYTES), "free space, or move the data directory to a larger disk"));
            }
        }
        let newest_drill = self.last_drill_any();
        jx::obj(vec![("schedule", self.backup_schedule_json(now_ms)), ("databases", Json::Arr(dbs)), ("health", Json::Arr(g)), ("last_drill", newest_drill.as_ref().map_or(Json::Null, crate::drills::last_drill_json)), ("offsite", self.offsite_status_json()), ("kit", self.kit_status_json())])
    }
}

/// Why prune removed nothing of `db`: the reason `drill_failed`, what ends it.
fn drill_hold_note(db: &str) -> String {
    format!("drill_failed: the last drill of {} failed, so no backup of it is removed (a damaged one would count toward backup_keep_min and the older good ones could go): only the next drill that is ok ends the hold: `tfmd backup verify {}` (marks the damaged copy FAILED-) then `tfmd backup drill {}`", db, db, db)
}

/// An entry of a backup as the commands and the API list it.
pub fn entry_json(e: &Entry) -> Json {
    jx::obj(vec![
        ("db", jx::s(&e.db)),
        ("stamp", jx::s(&e.stamp)),
        ("state", jx::s(&e.state.word())),
        ("created_at", jx::s(&names::iso(e.created_ms()))),
        ("line", jx::n(e.manifest.line)),
        ("archive_position", jx::n(e.manifest.position)),
        ("records", jx::n(e.manifest.records)),
        ("security", jx::s(if e.manifest.security.is_empty() { "unknown" } else { &e.manifest.security })),
        ("bytes", jx::n(e.bytes)),
        ("abandoned", jx::b(e.abandoned)),
    ])
}

/// A backup just made, as an item of `backup now`.
pub fn made_json(m: &Made) -> Json {
    jx::obj(vec![
        ("db", jx::s(&m.db)),
        ("stamp", jx::s(&m.stamp)),
        ("state", jx::s("verified")),
        ("created_at", jx::s(&names::iso(m.created_ms))),
        ("line", jx::n(m.line)),
        ("archive_position", jx::n(m.archive_position)),
        ("records", jx::n(m.records)),
        ("security", jx::s(&m.security)),
        ("bytes", jx::n(m.bytes)),
    ])
}
