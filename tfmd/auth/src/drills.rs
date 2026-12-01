// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Restore drills as the system runs them (backup design 4; `cleanroom/shared/backup-stage4-names.md`): the engine is
//! `db::backup::drill`; this is what needs the system database - the setting `backup_drill_enabled`, the system audit
//! (one entry per database drilled: `backup.drill_ok`, `backup.drill_failed`, `backup.drill_skipped`), the weekly run
//! and the health entries.  There is no API route and no MCP tool for a drill: the command line and the schedule only.
//!
//! `last_drill` of a database is read from the system audit (as `backup status` reads `backup.made`): the cache below
//! reads the audit forward as it grows, its first read starting `limits::BACKUP_AUDIT_WINDOW` entries back.

use crate::jx;
use crate::system::{Note, System};
use db::backup::drill::{self, Drilled, Verdict};
use db::backup::{names, schedule, BackupError};
use journal::audit::{Action, Entry};
use std::collections::HashMap;
use std::sync::MutexGuard;
use text::json::Json;

/// How long after a drill that could not be started (a held lock) the weekly run tries a database again.
const RETRY_AFTER_MS: u64 = 15 * 60 * 1000;
/// How many audit entries one read of the cache takes.
const PAGE: usize = 1000;

/// A database's last finished drill (`ok` or `failed`), as its audit entry says.
#[derive(Debug, Clone)]
pub struct LastDrill {
    pub at_ms: u64,
    pub ok: bool,
    pub stamp: Option<String>,
    pub position: Option<u64>,
    pub records: Option<u64>,
    pub detail: Option<String>,
    /// Where the base backup was read: `local`, or `offsite` (the far copy; stage 6, row 93).
    pub source: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct PerDb {
    pub(crate) last: Option<LastDrill>,
    /// The newest drill was skipped: when, the backup it would have used, and why.
    skipped: Option<(u64, String)>,
    /// A failed drill stands and no `backup verify` of the database has been made since: prune keeps its backups.
    hold: bool,
    /// When the newest drill of any kind ended.
    newest_ms: Option<u64>,
}

/// What the audit says of every database's drills, read forward.
#[derive(Default)]
pub struct DrillCache {
    started: bool,
    scanned: u64,
    per: HashMap<String, PerDb>,
}

fn pstr(n: &Note, k: &str) -> Option<String> {
    match n.params.iter().find(|(p, _)| p == k) {
        Some((_, Json::Str(s))) => Some(s.clone()),
        _ => None,
    }
}

fn pnum(n: &Note, k: &str) -> Option<u64> {
    match n.params.iter().find(|(p, _)| p == k) {
        Some((_, Json::Num(s))) => s.parse().ok(),
        _ => None,
    }
}

impl DrillCache {
    fn feed(&mut self, e: &Entry) {
        if e.action != Action::KeyEvent {
            return;
        }
        let Some(note) = e.after.as_deref().and_then(Note::parse) else { return };
        let db = String::from_utf8_lossy(&e.record_id).into_owned();
        match note.code.as_str() {
            "backup.drill_ok" | "backup.drill_failed" => {
                let ok = note.code == "backup.drill_ok";
                let p = self.per.entry(db).or_default();
                p.last = Some(LastDrill { at_ms: e.time_ms, ok, stamp: pstr(&note, "stamp"), position: pnum(&note, "position"), records: pnum(&note, "records"), detail: if ok { None } else { pstr(&note, "detail") }, source: pstr(&note, "source") });
                p.skipped = None;
                p.hold = !ok;
                p.newest_ms = Some(e.time_ms);
            }
            "backup.drill_skipped" => {
                let p = self.per.entry(db).or_default();
                p.skipped = Some((e.time_ms, pstr(&note, "detail").unwrap_or_default()));
                p.newest_ms = Some(e.time_ms);
            }
            // (a `backup verify` does not end the hold: only the next ok drill does)
            _ => {}
        }
    }
}

/// A last drill as `backup status` shows it: `at`, `ok`, `stamp`, `position`, `records`, `detail`.
pub fn last_drill_json(l: &LastDrill) -> Json {
    jx::obj(vec![
        ("at", jx::s(&names::iso(l.at_ms))),
        ("ok", jx::b(l.ok)),
        ("stamp", l.stamp.as_deref().map_or(Json::Null, jx::s)),
        ("position", l.position.map_or(Json::Null, jx::n)),
        ("records", l.records.map_or(Json::Null, jx::n)),
        ("detail", l.detail.as_deref().map_or(Json::Null, jx::s)),
        ("source", l.source.as_deref().map_or(Json::Null, jx::s)),
    ])
}

/// One item of the drill's answer (`{"items": [...], "next": null}`).
pub fn drilled_json(d: &Drilled) -> Json {
    jx::obj(vec![
        ("db", jx::s(&d.db)),
        ("stamp", d.stamp.as_deref().map_or(Json::Null, jx::s)),
        ("state", jx::s(d.verdict.word())),
        ("at", jx::s(&names::iso(d.at_ms))),
        ("position", d.position.map_or(Json::Null, jx::n)),
        ("frames", jx::n(d.frames)),
        ("records", jx::n(d.records)),
        ("live_records", jx::n(d.live_records)),
        ("rechecked", jx::n(d.rechecked)),
        ("damaged", jx::arr_s(d.damaged.iter().map(String::as_str))),
        ("detail", d.detail.as_deref().map_or(Json::Null, jx::s)),
        ("source", jx::s(d.source)),
    ])
}

impl System {
    fn drill_state(&self) -> MutexGuard<'_, DrillCache> {
        let mut c = self.drill_cache.lock().unwrap_or_else(|e| e.into_inner());
        let audit = &self.db.journals().audit;
        let count = audit.count();
        if !c.started {
            c.started = true;
            c.scanned = count.saturating_sub(limits::BACKUP_AUDIT_WINDOW);
        }
        while c.scanned < count {
            let Ok(rows) = audit.entries(c.scanned, PAGE) else { break };
            if rows.is_empty() {
                break;
            }
            for (seq, e) in &rows {
                c.feed(e);
                c.scanned = *seq;
            }
        }
        c
    }

    /// The last finished drill (`ok` or `failed`) of `db`, read from the system audit; None until one has run.
    pub fn last_drill_of(&self, db: &str) -> Option<LastDrill> {
        self.drill_state().per.get(db).and_then(|p| p.last.clone())
    }

    /// The newest `last_drill` of any database, or None.
    pub fn last_drill_any(&self) -> Option<LastDrill> {
        self.drill_state().per.values().filter_map(|p| p.last.clone()).max_by_key(|l| l.at_ms)
    }

    /// True while a failed drill of `db` stands, until the next `ok` drill of it (a `backup verify` does not end it): prune
    /// removes none of its backups (the scheduled prune and `backup prune` alike).
    pub fn drill_hold(&self, db: &str) -> bool {
        self.drill_state().per.get(db).is_some_and(|p| p.hold)
    }

    /// A start removes what a killed drill left in the backups folder (its scratch folder and its markers).
    pub fn drill_tidy(&self) {
        drill::tidy(&self.backups_root());
    }

    /// One drill of `name`, and its audit entry (a failed or skipped drill is an entry too).  A held lock is a refusal
    /// (`backup.busy`) and records nothing.
    pub fn drill_one(&self, name: &str, actor: &str, client: &str) -> Result<Drilled, BackupError> {
        let d = self.backup_target(name)?;
        let far = self.offsite_drill_source(name);
        let r = drill::run_from(&self.backups_root(), &self.dir, &d, &self.master, self.db.key_file().master_gen, far.as_deref())?;
        self.audit_drill(&r, actor, client);
        Ok(r)
    }

    /// Drills each of `names` in the order given, one at a time: each answer, in order.
    pub fn drill_many(&self, names: &[String], actor: &str, client: &str) -> Vec<(String, Result<Drilled, BackupError>)> {
        names.iter().map(|n| (n.clone(), self.drill_one(n, actor, client))).collect()
    }

    /// "Your kit opens this backup", proven without the paper (K18): the drilled backup's own lock opened with the stored secret's K.  Said in
    /// the entry's text (the members of the entry are the stage-4 table's and stay as they are).
    fn drill_kit_words(&self, d: &Drilled) -> String {
        let opens = d.stamp.as_deref().and_then(|s| {
            let t = std::fs::read_to_string(self.backups_root().join(&d.db).join(s).join(db::backup::MANIFEST_FILE)).ok()?;
            let r = db::backup::manifest::parse(&t).ok()?;
            self.recovery_opens(r.manifest.recovery.as_ref())
        });
        match opens {
            Some(true) => "; the recovery kit opens this backup".to_string(),
            Some(false) => "; WARNING: the recovery kit does not open this backup's lock".to_string(),
            None => String::new(),
        }
    }

    fn audit_drill(&self, d: &Drilled, actor: &str, client: &str) {
        let (code, ok, text) = match d.verdict {
            Verdict::Ok => (
                "backup.drill_ok",
                true,
                format!(
                    "drill of {} ok: the backup {} and {} frame(s) after it replayed to position {}: {} records, as the live database holds there; {} backup(s) re-checked{}",
                    d.db,
                    d.stamp.as_deref().unwrap_or("-"),
                    d.frames,
                    d.position.unwrap_or(0),
                    d.records,
                    d.rechecked,
                    self.drill_kit_words(d)
                ),
            ),
            Verdict::Failed => ("backup.drill_failed", false, format!("drill of {} failed: {}", d.db, d.detail.as_deref().unwrap_or("")) ),
            Verdict::Skipped => ("backup.drill_skipped", true, format!("drill of {} skipped: {}", d.db, d.detail.as_deref().unwrap_or(""))),
        };
        self.audit_backup(actor, client, ok, &d.db, code, text, |mut n| {
            let opt_s = |v: Option<&str>| v.map_or(Json::Null, jx::s);
            n.params.push(("stamp".into(), opt_s(d.stamp.as_deref())));
            n.params.push(("source".into(), jx::s(d.source)));
            if d.verdict == Verdict::Skipped {
                n.params.push(("detail".into(), opt_s(d.detail.as_deref())));
                return n;
            }
            n.params.push(("position".into(), d.position.map_or(Json::Null, jx::n)));
            n = n.n("frames", d.frames).n("records", d.records).n("live_records", d.live_records).n("rechecked", d.rechecked);
            if d.verdict == Verdict::Failed {
                n = n.list("damaged", &d.damaged);
                n.params.push(("detail".into(), opt_s(d.detail.as_deref())));
            }
            n
        });
    }

    /// The weekly drill's part of the schedule document: Sunday 04:30 in the server's zone, no setting but the switch.
    pub fn drill_schedule_json(&self, now_ms: u64) -> Json {
        let enabled = self.backup_settings().drill_enabled;
        let zone = oslayer::tz::Zone::server();
        let next = schedule::next_drill(&zone, (now_ms / 1000) as i64);
        jx::obj(vec![
            ("enabled", jx::b(enabled)),
            ("day", jx::s(schedule::DRILL_DAY)),
            ("time", jx::s(schedule::DRILL_TIME)),
            ("time_zone", jx::s(&zone.name())),
            ("next_at", if enabled { jx::s(&schedule::rfc3339_in(&zone, next)) } else { Json::Null }),
            ("missed", jx::s("run once")),
        ])
    }

    /// One pass of the weekly drill (the backup thread calls it with the nightly pass): every database in `backup_scope`
    /// that is due gets a drill.  `last_attempt` is the thread's memory of when a database was last tried in this process
    /// (a held lock is tried again after a quarter of an hour).
    pub fn drill_tick(&self, now_ms: u64, started_ms: u64, last_attempt: &mut HashMap<String, u64>) -> Vec<(String, Result<Drilled, BackupError>)> {
        if !self.backup_settings().drill_enabled {
            return Vec::new();
        }
        let zone = oslayer::tz::Zone::server();
        let mut out = Vec::new();
        for name in self.backup_scope_names() {
            if last_attempt.get(&name).is_some_and(|t| now_ms.saturating_sub(*t) < RETRY_AFTER_MS) {
                continue;
            }
            let newest = self.drill_state().per.get(&name).and_then(|p| p.newest_ms);
            if !schedule::drill_due(now_ms, &zone, newest, started_ms) {
                continue;
            }
            last_attempt.insert(name.clone(), now_ms);
            let r = self.drill_one(&name, "backup schedule", "scheduler");
            out.push((name, r));
        }
        out
    }

    /// The drill's health entries of one database: a failed last drill, and a skipped newest one.
    pub(crate) fn drill_health(&self, name: &str) -> Vec<Json> {
        let entry = |code: &str, detail: String, remedy: String| jx::obj(vec![("code", jx::s(code)), ("detail", jx::s(&detail)), ("remedy", jx::s(&remedy))]);
        let st = self.drill_state();
        let Some(p) = st.per.get(name) else { return Vec::new() };
        let mut h = Vec::new();
        if let Some(l) = p.last.as_ref().filter(|l| !l.ok) {
            h.push(entry(
                "drill_failed",
                format!("the last drill of {} (at {}, from the backup {}) failed: {}", name, names::iso(l.at_ms), l.stamp.as_deref().unwrap_or("none"), l.detail.as_deref().unwrap_or("it found something wrong")),
                format!("`tfmd backup verify {}` then `tfmd backup now {}`, then `tfmd backup drill {}`", name, name, name),
            ));
        }
        if let Some((at, why)) = &p.skipped {
            h.push(entry("drill_skipped", format!("the last drill of {} (at {}) was skipped: {}", name, names::iso(*at), why), format!("free space where the backups are kept, then `tfmd backup drill {}`", name)));
        }
        h
    }

    /// The drill's health entry for the whole installation: the weekly drill is switched off.
    pub(crate) fn drill_health_global(&self) -> Option<Json> {
        if self.backup_settings().drill_enabled {
            return None;
        }
        Some(jx::obj(vec![
            ("code", jx::s("drill_disabled")),
            ("detail", jx::s("the weekly drill is off (backup_drill_enabled): nothing proves the backups can be put back")),
            ("remedy", jx::s("`tfmd settings set backup_drill_enabled true`")),
        ]))
    }
}
