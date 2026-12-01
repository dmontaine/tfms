// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd key rekey DB` (`cleanroom/shared/key-rotation-names.md` row 4 and 22, sections 15-16): one database's new database key and new
//! field root; the master key, the kit and the system keys do not change.
//!
//! The record of a rekey is `rekey/DB/N` (N = the database key generation it goes to) in the system database's `ACTION_CONFIRMATIONS` keyspace,
//! written (journaled) at the start and at the finish BEFORE the work it names has to be redone: a start that finds one `started` goes on with
//! it (`rekey_resume`).  The engine is `db::rekey`: phase 1 (the files), phase 2 (the values), both driven from here, one database at a time.
//! One rekey at a time, and not while a master key rotation runs (row 16).

use crate::jx::{self, Get};
use crate::system::{Note, System};
use db::backup::names;
use journal::audit::{Action, Outcome};
use store::ks;
use store::Reader;
use text::json::{self, Json};

/// The key prefix of the rekey records (`rekey/DB/N`); exempt from every expiry of `ACTION_CONFIRMATIONS` (section 9).
pub const PREFIX: &str = "rekey/";

/// What a rekey was, as its record holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rekey {
    pub db: String,
    /// The database key generation the rekey goes to (and so the field root's: both rise by one).
    pub n: u32,
    /// `started`, `finished` or `abandoned`.
    pub state: String,
    pub field_root_generation: u32,
    pub started_ms: u64,
    pub finished_ms: Option<u64>,
}

impl Rekey {
    pub fn active(&self) -> bool {
        self.state == "started"
    }

    fn key(&self) -> String {
        format!("{}{}/{}", PREFIX, self.db, self.n)
    }

    fn to_json(&self) -> Json {
        jx::obj(vec![
            ("kind", jx::s("rekey/1")),
            ("db", jx::s(&self.db)),
            ("n", jx::n(self.n as u64)),
            ("state", jx::s(&self.state)),
            ("db_key_generation", jx::n(self.n as u64)),
            ("field_root_generation", jx::n(self.field_root_generation as u64)),
            ("started_at", jx::s(&names::iso(self.started_ms))),
            ("started_ms", jx::n(self.started_ms)),
            ("finished_ms", self.finished_ms.map_or(Json::Null, jx::n)),
        ])
    }

    fn from_json(j: &Json) -> Option<Rekey> {
        if j.str("kind") != Some("rekey/1") {
            return None;
        }
        Some(Rekey {
            db: j.str("db")?.to_string(),
            n: j.num("n")? as u32,
            state: j.str("state")?.to_string(),
            field_root_generation: j.num("field_root_generation")? as u32,
            started_ms: j.num("started_ms")?,
            finished_ms: j.num("finished_ms"),
        })
    }

    /// The answer of `tfmd key rekey` (row 22): `{state, db, db_key_generation, field_root_generation, started_at}`.
    pub fn answer_json(&self) -> Json {
        jx::obj(vec![
            ("state", jx::s(if self.state == "finished" { "finished" } else { "started" })),
            ("db", jx::s(&self.db)),
            ("db_key_generation", jx::n(self.n as u64)),
            ("field_root_generation", jx::n(self.field_root_generation as u64)),
            ("started_at", jx::s(&names::iso(self.started_ms))),
        ])
    }
}

/// A rekey that was refused (exit 1: nothing was made) or that stopped (exit 2: its record says where; the next start or `key rekey` goes on).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RekeyError {
    Refused(String),
    Stopped(String),
}

impl RekeyError {
    pub fn message(&self) -> &str {
        match self {
            RekeyError::Refused(m) | RekeyError::Stopped(m) => m,
        }
    }
}

impl System {
    /// Every rekey this installation started, oldest first.
    pub fn rekeys(&self) -> Vec<Rekey> {
        let end = store::prefix_end(PREFIX.as_bytes());
        let rows = self.db.store().range(ks::ACTION_CONFIRMATIONS, Some(PREFIX.as_bytes()), end.as_deref(), store::Direction::Forward, None).unwrap_or_default();
        let mut v: Vec<Rekey> = rows.into_iter().filter_map(|(_, x)| json::parse(std::str::from_utf8(&x).ok()?).ok()).filter_map(|j| Rekey::from_json(&j)).collect();
        v.sort_by(|a, b| (a.started_ms, &a.db, a.n).cmp(&(b.started_ms, &b.db, b.n)));
        v
    }

    /// The rekey that has not finished, if any.
    pub fn rekey_active(&self) -> Option<Rekey> {
        self.rekeys().into_iter().rev().find(Rekey::active)
    }

    fn rekey_put(&self, r: &Rekey, entries: &[journal::audit::Entry]) -> Result<(), String> {
        let mut b = store::Batch::new();
        b.put(ks::ACTION_CONFIRMATIONS, r.key().as_bytes(), r.to_json().to_text().as_bytes());
        self.db.commit(b, entries).map_err(|e| format!("system database: {}", e))
    }

    /// Writes (journals) a rekey record as it is, with no audit entry: what `rekey_database` does at its start and finish, and what a test
    /// does to stand in for a rekey that stopped part way.
    #[doc(hidden)]
    pub fn rekey_record(&self, r: &Rekey) -> Result<(), String> {
        self.rekey_put(r, &[])
    }

    /// The reasons a rekey of `name` is refused before anything is made (row 16), the first that applies: the message names it.
    pub fn rekey_refusal(&self, name: &str) -> Option<String> {
        if name == crate::SYSTEM_NAME {
            return Some("the system database is rekeyed with the whole installation (`tfmd key rotate --after-theft`), not alone".to_string());
        }
        if !names::valid_db_name(name) || !db::Paths::of(&self.dir.join(name)).data.exists() {
            return Some(format!("there is no database {} in {}; the databases here: {}", name, self.dir.display(), self.database_names().join(", ")));
        }
        // every reason that applies is named (row 16), then the one refusal
        let mut reasons: Vec<String> = Vec::new();
        if let Some(r) = self.rotation_active() {
            reasons.push(format!("a master key rotation (to generation {}) is {}: `tfmd key status` says where it stands, `tfmd key rotate --resume` finishes it", r.to, r.state));
        }
        if let Some(r) = self.rekey_active() {
            reasons.push(format!("a rekey of {} is running: `tfmd key rekey {}` finishes it", r.db, r.db));
        }
        let paths = db::Paths::of(&self.dir.join(name));
        if std::fs::read(&paths.key).ok().and_then(|b| db::keyfile::version_of(&b)) == Some(1) {
            reasons.push(format!("{} is a database in storage format 1: `tfmd db migrate {}` first", name, name));
        }
        for dir in db::rekey::leftover_folders(&paths, &self.dir, name) {
            reasons.push(format!("{} exists: remove it (or finish what it is) and run this again", dir.display()));
        }
        if reasons.is_empty() {
            None
        } else {
            Some(reasons.join("; and "))
        }
    }

    /// `tfmd key rekey NAME`, after the word: the refusals, the record, phase 1, phase 2, the finish.  Returns the record as it ends.
    pub fn rekey_database(&self, name: &str, actor: &str, client: &str) -> Result<Rekey, RekeyError> {
        self.rekey_database_with(name, actor, client, None)
    }

    /// As `rekey_database`; `free_hook` is the free space a command line process saw through `TFMD_BACKUP_FREE_BYTES` (the server that does
    /// the work does not hold the variable): the space refusal is made with it, before the record, the slots or any file.
    pub fn rekey_database_with(&self, name: &str, actor: &str, client: &str, free_hook: Option<u64>) -> Result<Rekey, RekeyError> {
        if let Some(why) = self.rekey_refusal(name) {
            return Err(RekeyError::Refused(format!("{}. Nothing was made", why)));
        }
        let d = self.open_database(name).map_err(RekeyError::Refused)?.ok_or_else(|| RekeyError::Refused(format!("there is no database {}", name)))?;
        db::rekey::check_space(&d, free_hook).map_err(|e| RekeyError::Refused(e.message))?;
        let (_, dk, fr) = d.generations();
        let mut rec = Rekey { db: name.to_string(), n: dk + 1, state: "started".into(), field_root_generation: fr + 1, started_ms: names::ms_now(), finished_ms: None };
        let note = Note::new("key.rekey_started", format!("a rekey of {} started: database key generation {} to {}, field root generation {} to {}", name, dk, dk + 1, fr, fr + 1)).s("db", name).n("db_key_generation", rec.n as u64).n("field_root_generation", rec.field_root_generation as u64);
        self.rekey_put(&rec, &[System::event_entry(actor, client, Action::KeyEvent, Outcome::Success, name, &note.to_json().to_text())]).map_err(RekeyError::Stopped)?;
        self.rekey_drive(&mut rec, true, actor, client, None)?;
        Ok(rec)
    }

    /// Goes on with a rekey the record says started (`rekey_active`), from wherever its database stands: its key file holds the next slots
    /// (phase 1), or its files are swapped and its values are being sealed again (phase 2).  A start calls it for every database.
    pub fn rekey_resume(&self, actor: &str, client: &str) {
        // a rotation after a theft owns every database's phases: it goes on with whatever stands half done, in its own order
        if self.after_theft_active().is_some() {
            return;
        }
        if let Some(mut r) = self.rekey_active() {
            if let Err(e) = self.rekey_drive(&mut r, false, actor, client, None) {
                eprintln!("tfmd: the rekey of {} could not go on and is waiting: {}", r.db, e.message());
            }
        }
        // a database whose phase 2 is owed with no record to say so (an older crash, or a record lost): its values are sealed again
        // all the same - a database never keeps values of a generation it does not read
        for name in self.database_names() {
            if name == crate::SYSTEM_NAME {
                continue;
            }
            let Ok(Some(d)) = self.open_database(&name) else { continue };
            if db::rekey::phase2_owed(&d) != db::rekey::Owed::No {
                if let Err(e) = db::rekey::finish_phase2(&d, &mut |_| {}) {
                    eprintln!("tfmd: the values of {} could not be sealed again and it is waiting: {}", name, e.message);
                }
            }
        }
    }

    /// A test's way of stopping a rekey as a crash would (`stop` names a step of phase 1 as `db::rekey::rekey_files_with` does, or
    /// `values` - phase 2 begun, nothing sealed again - or `commits:N` - N commits of values done): the record stays `started`.
    #[doc(hidden)]
    pub fn rekey_database_stopping(&self, name: &str, actor: &str, client: &str, stop: &'static str) -> Result<Rekey, RekeyError> {
        if let Some(why) = self.rekey_refusal(name) {
            return Err(RekeyError::Refused(format!("{}. Nothing was made", why)));
        }
        let d = self.open_database(name).map_err(RekeyError::Refused)?.ok_or_else(|| RekeyError::Refused(format!("there is no database {}", name)))?;
        let (_, dk, fr) = d.generations();
        let mut rec = Rekey { db: name.to_string(), n: dk + 1, state: "started".into(), field_root_generation: fr + 1, started_ms: names::ms_now(), finished_ms: None };
        self.rekey_put(&rec, &[]).map_err(RekeyError::Stopped)?;
        drop(d);
        self.rekey_drive(&mut rec, true, actor, client, Some(stop))?;
        Ok(rec)
    }

    fn rekey_drive(&self, rec: &mut Rekey, fresh: bool, actor: &str, client: &str, stop: Option<&'static str>) -> Result<(), RekeyError> {
        let stopped = |m: String| RekeyError::Stopped(format!("the rekey of {} stopped: {}; it is journaled, and the next start or `tfmd key rekey {}` goes on", rec.db, m, rec.db));
        let name = rec.db.clone();
        let mut d = self.open_database(&name).map_err(&stopped)?.ok_or_else(|| stopped("the database is gone".into()))?;
        // phase 1: the files (the key file holds next slots: a first try, or one that stopped before its swap)
        // (a record that says started while its database is still on the old generation and holds no next slot - a stop right after the
        // record was written - starts phase 1 here too)
        if fresh || db::rekey::rekey_waiting(&d) || d.generations().1 < rec.n {
            // (phase 1 is the one thing that runs with the database's backup lock held: a backup waits for the swap)
            let _lock = db::backup::lock_waiting(&self.backups_root(), &name, System::FINISH_WAIT).map_err(|e| stopped(e.message))?;
            let phase1_stop = stop.filter(|s| !s.starts_with("commits:") && *s != "values");
            let p1 = db::rekey::rekey_files_with(&d, &self.master, phase1_stop).map_err(|e| stopped(e.message))?;
            d = p1.db.clone();
        }
        // phase 2: the values.  What is owed is read from the database itself (`db::rekey::phase2_owed`): the swap marked phase 2 owed in the
        // new data file before it promoted the root, so whatever finished the swap - this run, an opener, the start - finds it, and a database
        // of an older crash (values of a generation the state does not name) is scheduled here too, never answered `key.generation_retired`.
        let begun = match db::rekey::phase2_owed(&d) {
            db::rekey::Owed::Begin { db_key_from, field_root_from } => {
                db::rekey::begin_values_from(&d, db_key_from, field_root_from, names::ms_now()).map_err(|e| stopped(e.message))?;
                true
            }
            _ => false,
        };
        if begun && stop == Some("values") {
            return Err(stopped("phase 2 was begun (a test)".into()));
        }
        if db::rekey::phase2_owed(&d) == db::rekey::Owed::Resume {
            let commits = stop.and_then(|s| s.strip_prefix("commits:")).and_then(|n| n.parse::<usize>().ok());
            db::rekey::reseal_values_with(&d, &mut |_| {}, commits).map_err(|e| stopped(e.message))?;
        }
        let (_, dk, fr) = d.generations();
        rec.n = dk;
        rec.field_root_generation = fr;
        rec.state = "finished".into();
        rec.finished_ms = Some(names::ms_now());
        let note = Note::new("key.rekeyed", format!("{} was rekeyed: database key generation {}, field root generation {}", name, dk, fr)).s("db", &name).n("db_key_generation", dk as u64).n("field_root_generation", fr as u64);
        self.rekey_put(rec, &[System::event_entry(actor, client, Action::KeyEvent, Outcome::Success, &name, &note.to_json().to_text())]).map_err(&stopped)?;
        // a verified backup under the new keys: the first backup after the swap starts from the new archive's base (best effort)
        // it waits (at most 30 minutes) for another backup, verification or prune of the database to end, then makes its own
        let start = std::time::Instant::now();
        while db::backup::lock(&self.backups_root(), &name).is_err_and(|e| e.kind == db::backup::Kind::Busy) && start.elapsed() < System::FINISH_WAIT {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let _ = self.backup_handle(&d, actor, client);
        Ok(())
    }
}
