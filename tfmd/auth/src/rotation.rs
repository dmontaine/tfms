// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Master-key rotation, step R1 (`cleanroom/shared/key-rotation-names.md` sections 9, 10 and 11, with `recovery-k2-names.md` section 5): a
//! new master key for the whole installation, every key file re-sealed under it, the recovery kit KEPT (a routine rotation re-seals the
//! lock under the stored K) or replaced (`--new-kit`).
//!
//! The record of a rotation is `rotation/ID` (ID = the new generation) in the system database's `ACTION_CONFIRMATIONS` keyspace, written at
//! the start and at every change of state BEFORE the work the state names.  The states: `starting` (the new key exists, nothing is
//! wrapped), `wrapping` (every key file is being re-sealed, the system database's last), `finishing` (all are; the scan, the verified
//! backups and the kit), `removing` (waiting for the command line to remove the old key), `finished`, `abandoned`.
//!
//! `drive` is the one place a rotation moves.  It runs at every start of the server and of any command that opens the system database
//! while a second master key is loadable (`F.next`, a second credential), so an interrupted rotation is finished - or, before any key file
//! names the new key, abandoned - by the next start, and every key file always opens with one of the two masters: a master is chosen by
//! the fingerprint a key file's header names, never "the highest".

use crate::jx::{self, Get};
use crate::system::{Config, Note, System};
use crypto::SecretKey;
use db::backup::list::State;
use db::backup::names;
use db::keyfile;
use journal::audit::{Action, Outcome};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use store::ks;
use store::Reader;
use text::json::{self, Json};

/// The key prefix of the rotation records.
pub const PREFIX: &str = "rotation/";

impl System {
    /// True from the moment a rotation is journaled `starting` in this system until the next start: a backup answers `backup.busy`.
    pub fn rotation_busy(&self) -> bool {
        // an after-theft rotation writes no backup until its new kit is in the system database (D1: a lock made before that would seal the
        // new master under a key of the stolen generation)
        self.rotating.load(Ordering::SeqCst) || self.rotation_active().is_some_and(|r| r.after_theft() && matches!(r.state.as_str(), "starting" | "wrapping" | "kit"))
    }
}

/// What a rotation was, as its record holds it (row 46, K2's `new_kit_*`, and the verified backups of the finish).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rotation {
    pub id: u32,
    pub kind: String,
    pub from: u32,
    pub to: u32,
    pub state: String,
    pub started_ms: u64,
    pub finished_ms: Option<u64>,
    /// The new master key's id (8 UPPER-case hexadecimal characters) and the old one's.
    pub key_id: String,
    pub old_key_id: String,
    pub databases: Vec<String>,
    /// `--new-kit`: the id and number of the kit that becomes the kit in use at the finish.
    pub new_kit_id: Option<String>,
    pub new_kit_no: Option<u32>,
    /// The verified backups the finish made: `(db, stamp)`.
    pub backups: Vec<(String, String)>,
    /// `--after-theft` only (s15, s16): the rotation waits at the next database boundary (`--pause`), the tokens end at the start
    /// (`--revoke-tokens`), each database's `(name, database key generation, field root generation)` as the rotation began (a database is done
    /// when its generations are above these and nothing is owed), when the record last changed, and what the checklist still waits for:
    /// the people whose second factor was made before the start and has not been made again, the people who have not changed their password
    /// since, the providers whose key has not been replaced.
    pub paused: bool,
    pub revoke_tokens: bool,
    pub starts: Vec<(String, u32, u32)>,
    pub updated_ms: u64,
    pub owed_factors: Vec<String>,
    pub owed_passwords: Vec<String>,
    pub owed_providers: Vec<String>,
    /// The audit row `key.rotate_waiting` for the present wait was written (so one stop is told once, however many times the runner meets it).
    pub wait_noted: bool,
}

impl Rotation {
    pub fn active(&self) -> bool {
        !matches!(self.state.as_str(), "finished" | "abandoned")
    }

    pub fn after_theft(&self) -> bool {
        self.kind == "after_theft"
    }

    /// A routine rotation's record, nothing after-theft in it.
    #[cfg(test)]
    fn plain(id: u32, kind: &str, state: &str) -> Rotation {
        Rotation { id, kind: kind.into(), from: id - 1, to: id, state: state.into(), started_ms: 0, finished_ms: None, key_id: String::new(), old_key_id: String::new(), databases: Vec::new(), new_kit_id: None, new_kit_no: None, backups: Vec::new(), paused: false, revoke_tokens: false, starts: Vec::new(), updated_ms: 0, owed_factors: Vec::new(), owed_passwords: Vec::new(), owed_providers: Vec::new(), wait_noted: false }
    }

    fn to_json(&self) -> Json {
        let strs = |v: &[String]| Json::Arr(v.iter().map(|d| jx::s(d)).collect());
        jx::obj(vec![
            ("kind", jx::s("rotation/1")),
            ("id", jx::n(self.id as u64)),
            ("rotation_kind", jx::s(&self.kind)),
            ("from", jx::n(self.from as u64)),
            ("to", jx::n(self.to as u64)),
            ("state", jx::s(&self.state)),
            ("paused", jx::b(self.paused)),
            ("started_at", jx::s(&names::iso(self.started_ms))),
            ("started_ms", jx::n(self.started_ms)),
            ("finished_at", self.finished_ms.map_or(Json::Null, |m| jx::s(&names::iso(m)))),
            ("finished_ms", self.finished_ms.map_or(Json::Null, jx::n)),
            ("key_id", jx::s(&self.key_id)),
            ("old_key_id", jx::s(&self.old_key_id)),
            ("databases", strs(&self.databases)),
            ("checklist", Json::Arr(Vec::new())),
            ("new_kit_id", self.new_kit_id.as_deref().map_or(Json::Null, jx::s)),
            ("new_kit_no", self.new_kit_no.map_or(Json::Null, |n| jx::n(n as u64))),
            ("backups", Json::Arr(self.backups.iter().map(|(d, s)| jx::obj(vec![("db", jx::s(d)), ("stamp", jx::s(s))])).collect())),
            ("revoke_tokens", jx::b(self.revoke_tokens)),
            ("starts", Json::Arr(self.starts.iter().map(|(d, k, r)| jx::obj(vec![("db", jx::s(d)), ("db_key", jx::n(*k as u64)), ("field_root", jx::n(*r as u64))])).collect())),
            ("updated_ms", jx::n(now_ms())),
            ("owed_factors", strs(&self.owed_factors)),
            ("owed_passwords", strs(&self.owed_passwords)),
            ("owed_providers", strs(&self.owed_providers)),
            ("wait_noted", jx::b(self.wait_noted)),
        ])
    }

    fn from_json(j: &Json) -> Option<Rotation> {
        if j.str("kind") != Some("rotation/1") {
            return None;
        }
        let list = |k: &str| -> Vec<Json> {
            match j.get(k) {
                Some(Json::Arr(v)) => v.clone(),
                _ => Vec::new(),
            }
        };
        Some(Rotation {
            id: j.num("id")? as u32,
            kind: j.str("rotation_kind")?.to_string(),
            from: j.num("from")? as u32,
            to: j.num("to")? as u32,
            state: j.str("state")?.to_string(),
            started_ms: j.num("started_ms")?,
            finished_ms: j.num("finished_ms"),
            key_id: j.str("key_id")?.to_string(),
            old_key_id: j.str("old_key_id")?.to_string(),
            databases: list("databases").iter().filter_map(|d| if let Json::Str(s) = d { Some(s.clone()) } else { None }).collect(),
            new_kit_id: j.str("new_kit_id").map(str::to_string),
            new_kit_no: j.num("new_kit_no").map(|n| n as u32),
            backups: list("backups").iter().filter_map(|b| Some((b.str("db")?.to_string(), b.str("stamp")?.to_string()))).collect(),
            paused: j.boolean("paused").unwrap_or(false),
            revoke_tokens: j.boolean("revoke_tokens").unwrap_or(false),
            starts: list("starts").iter().filter_map(|s| Some((s.str("db")?.to_string(), s.num("db_key")? as u32, s.num("field_root")? as u32))).collect(),
            updated_ms: j.num("updated_ms").unwrap_or(0),
            owed_factors: strs_of(&list("owed_factors")),
            owed_passwords: strs_of(&list("owed_passwords")),
            owed_providers: strs_of(&list("owed_providers")),
            wait_noted: j.boolean("wait_noted").unwrap_or(false),
        })
    }
}

fn strs_of(v: &[Json]) -> Vec<String> {
    v.iter().filter_map(|d| if let Json::Str(s) = d { Some(s.clone()) } else { None }).collect()
}

// ---- the key files of a data directory --------------------------------------------------------------------------------------------------

/// One key file found under the data directory (outside `backups/`): its place, whether it is of version 1, the name and generation its
/// header records and the fingerprint of the master key that sealed it.
#[derive(Debug, Clone)]
pub struct KeyFileInfo {
    pub path: PathBuf,
    pub v1: bool,
    pub name: String,
    pub gen: u32,
    pub fp: [u8; 16],
    /// `DATA/NAME.key` itself: a live database's, not a prepared copy's or a `before-restore-*` folder's.
    pub live: bool,
}

impl KeyFileInfo {
    pub fn id(&self) -> String {
        keyfile::fingerprint_text(&self.fp).to_ascii_uppercase()
    }

    /// The files' common base (`NAME` beside the key file), so `db::Paths::of` finds the four files.
    pub fn base(&self) -> PathBuf {
        let n = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.path.with_file_name(n.strip_suffix(".key").unwrap_or(&n))
    }
}

fn walk(dir: &Path, depth: usize, root: &Path, out: &mut Vec<KeyFileInfo>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let path = e.path();
        let Ok(ft) = e.file_type() else { continue };
        let fname = e.file_name().to_string_lossy().into_owned();
        if ft.is_dir() {
            // the backups are never touched (a backup is sealed under the master that made it); an old-format folder holds files of format 1
            if depth < 4 && fname != db::backup::FOLDER && fname != ".locks" && !fname.ends_with(".format1") && !fname.ends_with(".format2") {
                walk(&path, depth + 1, root, out);
            }
        } else if ft.is_file() && fname.ends_with(".key") {
            let Ok(bytes) = std::fs::read(&path) else { continue };
            // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
            if bytes.starts_with(b"TFMDKEY\x01") {
                out.push(KeyFileInfo { path: path.clone(), v1: true, name: keyfile::recorded_name(&bytes).unwrap_or_default(), gen: 0, fp: [0; 16], live: path.parent() == Some(root) });
            } else if let Some((name, gen, fp)) = keyfile::header_of(&bytes) {
                out.push(KeyFileInfo { path: path.clone(), v1: false, name, gen, fp, live: path.parent() == Some(root) });
            }
        }
    }
}

/// Every key file under `dir` outside `backups/` (prepared copies and `before-restore-*` folders included), the live ones first.
pub fn scan_key_files(dir: &Path) -> Vec<KeyFileInfo> {
    let mut v = Vec::new();
    walk(dir, 0, dir, &mut v);
    v.sort_by_key(|k| (!k.live, k.path.clone()));
    v
}

/// The master key's id as the audit and the answers show it.
pub fn id_text(master: &SecretKey) -> String {
    keyfile::fingerprint_text(&keyfile::fingerprint(master)).to_ascii_uppercase()
}

// ---- the incoming master key (`F.next`) is never removed while anything still needs it (section 12) ---------------------------------------

/// What the guard says of the development form's incoming master key `F.next`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    /// There is no `F.next`.
    Absent,
    /// It is byte-for-byte `F`, or nothing names its id: it may be removed.
    Removable,
    /// It does not load (damaged): evidence, never removed.
    Damaged(String),
    /// Something names its id (what, in words): kept.
    Needed(String),
}

/// What names the master key `id` (8 hex characters, any case) now: a key file of any kind under `dir` (live, prepared copies,
/// `before-restore-*`, the system's), `DATA/recovery.lock`, a backup's manifest, or a rotation record that is not finished or abandoned.
/// None when nothing does.
pub fn what_names_master(dir: &Path, id: &str, record_active: bool) -> Option<String> {
    if record_active {
        return Some("a master key rotation is running".to_string());
    }
    if let Some(k) = scan_key_files(dir).iter().find(|k| !k.v1 && k.id().eq_ignore_ascii_case(id)) {
        return Some(format!("the key file {} is sealed under it", k.path.display()));
    }
    if let Ok(lock) = std::fs::read(dir.join(crate::kit::LOCK_FILE)) {
        if let Ok(h) = db::recovery::read_lock(&lock) {
            if h.master_id_text().eq_ignore_ascii_case(id) {
                return Some("the recovery lock names it".to_string());
            }
        }
    }
    let root = db::backup::root_of(dir);
    if let Some(e) = db::backup::list::all(&root, None).iter().find(|e| e.manifest.master_id.eq_ignore_ascii_case(id)) {
        return Some(format!("the backup {} of {} was made under it", e.stamp, e.db));
    }
    None
}

/// The guard's verdict on `next` (the incoming key file beside the key file `f`).  `record_active`: a rotation record that is not
/// finished or abandoned exists (the caller knows the system database; this function does not open it).
pub fn incoming_verdict(dir: &Path, f: &Path, next: &Path, record_active: bool) -> Incoming {
    if std::fs::symlink_metadata(next).is_err() {
        return Incoming::Absent;
    }
    let key = match db::master::load(next) {
        Ok(k) => k,
        Err(m) => return Incoming::Damaged(m),
    };
    if let Ok(cur) = db::master::load(f) {
        if crypto::ct_eq(cur.as_bytes(), key.as_bytes()) {
            return Incoming::Removable;
        }
    }
    match what_names_master(dir, &id_text(&key), record_active) {
        Some(why) => Incoming::Needed(why),
        None => Incoming::Removable,
    }
}

static KEPT_SAID: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// True the first time it is asked of `next` in this process (the line is said once, however often the data is opened).
fn first_say(next: &Path) -> bool {
    let mut said = KEPT_SAID.lock().unwrap_or_else(|e| e.into_inner());
    if said.iter().any(|p| p == next) {
        return false;
    }
    said.push(next.to_path_buf());
    true
}

/// The ONE removal of an incoming key: removes `next` only when the guard allows it; when it keeps it, says so once (one line on standard
/// error of this process) naming the file, why, and `wmv key status`.  True when `next` is gone afterwards.
pub fn remove_incoming(dir: &Path, f: &Path, next: &Path, record_active: bool) -> bool {
    match incoming_verdict(dir, f, next, record_active) {
        Incoming::Absent => true,
        Incoming::Removable => std::fs::remove_file(next).is_ok(),
        Incoming::Damaged(m) => {
            if first_say(next) {
                oslayer::errln!("wmv: the incoming master key {} is kept because it cannot be read ({}) and may be needed: `wmv key status` says where the rotation stands", next.display(), m);
            }
            false
        }
        Incoming::Needed(why) => {
            if first_say(next) {
                oslayer::errln!("wmv: the incoming master key {} is kept because it is needed ({}): `wmv key status` says where the rotation stands", next.display(), why);
            }
            false
        }
    }
}

/// True when the key file `f` loads and is the master key whose id is `key_id` (8 hex characters, any case).
pub fn key_file_is(f: &Path, key_id: &str) -> bool {
    db::master::load(f).is_ok_and(|k| id_text(&k).eq_ignore_ascii_case(key_id))
}

// ---- the system database's records ------------------------------------------------------------------------------------------------------

fn now_ms() -> u64 {
    names::ms_now()
}

impl System {
    /// Every rotation this installation started, oldest first.
    pub fn rotations(&self) -> Vec<Rotation> {
        let end = store::prefix_end(PREFIX.as_bytes());
        let rows = self.db.store().range(ks::ACTION_CONFIRMATIONS, Some(PREFIX.as_bytes()), end.as_deref(), store::Direction::Forward, None).unwrap_or_default();
        let mut v: Vec<Rotation> = rows.into_iter().filter_map(|(_, x)| json::parse(std::str::from_utf8(&x).ok()?).ok()).filter_map(|j| Rotation::from_json(&j)).collect();
        v.sort_by_key(|r| r.id);
        v
    }

    /// The rotation that has not finished or been abandoned, if any.
    pub fn rotation_active(&self) -> Option<Rotation> {
        self.rotations().into_iter().rev().find(Rotation::active)
    }

    pub(crate) fn rotation_put(&self, r: &Rotation, entries: &[journal::audit::Entry]) -> Result<(), String> {
        let mut b = store::Batch::new();
        b.put(ks::ACTION_CONFIRMATIONS, format!("{}{}", PREFIX, r.id).as_bytes(), r.to_json().to_text().as_bytes());
        self.db.commit(b, entries).map_err(|e| format!("system database: {}", e))
    }

    pub(crate) fn rotation_entry(&self, actor: &str, client: &str, outcome: Outcome, note: &Note) -> journal::audit::Entry {
        System::event_entry(actor, client, Action::KeyEvent, outcome, crate::SYSTEM_NAME, &note.to_json().to_text())
    }

    /// The next master generation: one more than every generation any key file names and every rotation's id (row 39: a number is never
    /// reused, even by an abandoned rotation; the records alone could be lost to a system restore).
    pub fn rotation_next_generation(&self) -> u32 {
        let from_files = scan_key_files(&self.dir).iter().map(|k| k.gen).max().unwrap_or(0);
        let from_records = self.rotations().iter().map(|r| r.id.max(r.to)).max().unwrap_or(0);
        from_files.max(from_records).max(self.kit_generation()) + 1
    }

    /// How many retained backups of the databases are of the kit in use (those a `--new-kit` makes `needs kit`).
    fn backups_of_kit(&self, kit_id: &str) -> usize {
        self.backup_entries(None).iter().filter(|e| e.manifest.recovery.as_ref().is_some_and(|m| m.kit_id.eq_ignore_ascii_case(kit_id))).count()
    }

    /// How many retained backups a `--new-kit` would make `needs kit` (those of the kit in use).
    pub fn rotation_new_kit_backups(&self) -> usize {
        self.kit_current_id().map_or(0, |id| self.backups_of_kit(&id))
    }

    /// Journals the start (`starting`): the new master's id and generation only - never the key.  The refusals are the caller's (the
    /// command line's); this one refuses a rotation already running.  `new_kit` is the id and number of the kit `--new-kit` made.
    pub fn rotation_begin(&self, kind: &str, to: u32, key_id: &str, new_kit: Option<(String, u32)>, actor: &str, client: &str) -> Result<Rotation, String> {
        self.rotation_begin_with(kind, to, key_id, new_kit, None, actor, client)
    }

    /// `wmv key rotate --after-theft` (s15): the start, journaled.  `new_kit` is the id and number of the kit the command line made;
    /// `revoke_tokens` and `pause` are the options of the same names.  Never carries a key.
    #[allow(clippy::too_many_arguments)]
    pub fn rotation_begin_after_theft(&self, to: u32, key_id: &str, new_kit: (String, u32), revoke_tokens: bool, pause: bool, actor: &str, client: &str) -> Result<Rotation, String> {
        self.rotation_begin_with("after_theft", to, key_id, Some(new_kit), Some((revoke_tokens, pause)), actor, client)
    }

    #[allow(clippy::too_many_arguments)]
    fn rotation_begin_with(&self, kind: &str, to: u32, key_id: &str, new_kit: Option<(String, u32)>, theft: Option<(bool, bool)>, actor: &str, client: &str) -> Result<Rotation, String> {
        if let Some(a) = self.rotation_active() {
            return Err(format!("a rotation (to generation {}) is {} already: `wmv key status` says where it stands, `wmv key rotate --resume` finishes it", a.to, a.state));
        }
        let from = self.kit_generation();
        if to != self.rotation_next_generation() {
            return Err(format!("generation {} is not the next one ({}): run the command again", to, self.rotation_next_generation()));
        }
        let mut dbs: Vec<String> = scan_key_files(&self.dir).iter().filter(|k| k.live && !k.v1).map(|k| k.name.clone()).filter(|n| n != crate::SYSTEM_NAME).collect();
        dbs.sort();
        dbs.insert(0, crate::SYSTEM_NAME.to_string());
        let needed = if new_kit.is_some() { self.kit_current_id().map_or(0, |id| self.backups_of_kit(&id)) } else { 0 };
        let mut r = Rotation {
            id: to,
            kind: kind.to_string(),
            from,
            to,
            state: "starting".into(),
            started_ms: now_ms(),
            finished_ms: None,
            key_id: key_id.to_ascii_uppercase(),
            old_key_id: id_text(&self.master),
            databases: dbs.clone(),
            new_kit_id: new_kit.as_ref().map(|k| k.0.clone()),
            new_kit_no: new_kit.map(|k| k.1),
            backups: Vec::new(),
            paused: false,
            revoke_tokens: false,
            starts: Vec::new(),
            updated_ms: 0,
            owed_factors: Vec::new(),
            owed_passwords: Vec::new(),
            owed_providers: Vec::new(),
            wait_noted: false,
        };
        if let Some((revoke, pause)) = theft {
            r.revoke_tokens = revoke;
            r.paused = pause;
            r.starts = dbs.iter().map(|d| self.generations_of(d)).map(|(d, dk, fr)| (d, dk, fr)).collect();
            let (factors, passwords, providers) = self.after_theft_owed_lists();
            r.owed_factors = factors;
            r.owed_passwords = passwords;
            r.owed_providers = providers;
        }
        let note = Note::new("key.rotate_started", format!("a {} master key rotation started: generation {} to {}, new key id {}", kind, from, to, r.key_id)).s("kind", kind).n("from", from as u64).n("to", to as u64).s("key_id", &r.key_id).list("databases", &dbs).n("needed_backups", needed as u64);
        self.rotation_put(&r, &[self.rotation_entry(actor, client, Outcome::Success, &note)])?;
        self.rotating.store(true, Ordering::SeqCst);
        Ok(r)
    }

    pub(crate) fn rotation_state(&self, r: &mut Rotation, state: &str) -> Result<(), String> {
        r.state = state.to_string();
        self.rotation_put(r, &[])
    }

    /// `removing` -> `finished`: the command line removed the old key.  One audit entry, `key.rotate_finished`.
    pub fn rotation_finish(&self, actor: &str, client: &str) -> Result<Rotation, String> {
        let Some(mut r) = self.rotations().into_iter().rev().find(|r| r.state == "removing") else {
            // the open that found only the new key left had already finished it (the removal was done, the record said so)
            return self.rotations().into_iter().next_back().filter(|r| r.state == "finished").ok_or_else(|| "no rotation is waiting for the old key to be removed".to_string());
        };
        r.state = "finished".into();
        r.finished_ms = Some(now_ms());
        let note = Note::new("key.rotate_finished", format!("master key generation {} to {} finished (key id {} replaced {})", r.from, r.to, r.key_id, r.old_key_id)).s("kind", &r.kind).n("from", r.from as u64).n("to", r.to as u64).s("key_id", &r.key_id).s("old_key_id", &r.old_key_id);
        self.rotation_put(&r, &[self.rotation_entry(actor, client, Outcome::Success, &note)])?;
        Ok(r)
    }

    /// The rotation was abandoned (nothing was wrapped): one audit entry.
    pub(crate) fn rotation_abandon(&self, r: &mut Rotation, why: &str, actor: &str, client: &str) -> Result<(), String> {
        r.state = "abandoned".into();
        r.finished_ms = Some(now_ms());
        let note = Note::new("key.rotate_abandoned", format!("the rotation to generation {} was abandoned before any key file was re-sealed: {}", r.to, why)).n("from", r.from as u64).n("to", r.to as u64);
        self.rotation_put(r, &[self.rotation_entry(actor, client, Outcome::Failed, &note)])
    }

    // ---- what `key status` and `key rotate` say --------------------------------------------------------------------------------------

    /// The kit as `key status` shows it: `{kit_id, kit_no, state, kept_at}` (`state`: `none`, `made` or `kept`).
    fn key_status_kit(&self) -> Json {
        let rec = self.recovery_current();
        let st = self.kit_current_id().and_then(|id| self.kit_record(&id));
        let state = match (&rec, &st) {
            (None, _) | (_, None) => "none",
            (_, Some(s)) if s.kept_ms.is_some() => "kept",
            _ => "made",
        };
        jx::obj(vec![
            ("kit_id", rec.as_ref().map_or(Json::Null, |r| jx::s(&r.kit_id))),
            ("kit_no", rec.as_ref().map_or(Json::Null, |r| jx::n(r.kit_no as u64))),
            ("state", jx::s(state)),
            ("kept_at", st.and_then(|s| s.kept_ms).map_or(Json::Null, |m| jx::s(&names::iso(m)))),
        ])
    }

    /// `wmv key status --format json` (row 20 as K2 changes it, section 11 items 1-2).
    pub fn key_status_json(&self) -> Json {
        let gen = self.kit_generation();
        let all = self.rotations();
        let active = all.iter().rev().find(|r| r.active()).cloned();
        let made_at = all.iter().rev().find(|r| r.state == "finished" && r.to == gen).and_then(|r| r.finished_ms);
        let files = scan_key_files(&self.dir);
        let me = keyfile::fingerprint(&self.master);
        let mut dbs: Vec<Json> = Vec::new();
        let mut live: Vec<&KeyFileInfo> = files.iter().filter(|k| k.live && !k.v1).collect();
        live.sort_by_key(|k| (k.name != crate::SYSTEM_NAME, k.name.clone()));
        let rekeying = self.rekey_active();
        for k in live {
            let paths = db::Paths::of(&k.base());
            let kf = keyfile::read_v2(&paths, &self.master).ok();
            let (dk, fr) = kf.as_ref().map(|f| (f.db_key_gen(), f.field_root_gen())).unwrap_or((0, 0));
            // a rekey's place (row 25): `files` while its intent stands, `next` once the next slots are written, `values` while phase 2 runs
            let state = if let Some(r) = active.as_ref().filter(|r| r.after_theft()) {
                self.after_theft_phase(r, &k.name).0
            } else if k.fp != me {
                "waiting"
            } else if db::rekey::intent_path(&paths).exists() {
                "files"
            } else if kf.as_ref().is_some_and(|f| f.db_key.next.is_some()) {
                "next"
            } else if rekeying.as_ref().is_some_and(|r| r.db == k.name) {
                "values"
            } else if kf.as_ref().is_some_and(|f| db::rekey::owed_on_disk(&paths, f) != db::rekey::Owed::No) {
                // (the generations are raised and no record says a rekey runs - a record lost, an older crash - but the data file says phase 2
                // is still owed: the rekey is not finished, whatever else is shown)
                "values"
            } else {
                "current"
            };
            dbs.push(jx::obj(vec![("db", jx::s(&k.name)), ("master_generation", jx::n(k.gen as u64)), ("db_key_generation", jx::n(dk as u64)), ("field_root_generation", jx::n(fr as u64)), ("state", jx::s(state))]));
        }
        let rotation = match &active {
            None => Json::Null,
            Some(r) => {
                let new_id = r.key_id.to_ascii_uppercase();
                let per: Vec<Json> = r
                    .databases
                    .iter()
                    .map(|d| {
                        if r.after_theft() {
                            let (phase, done, total) = self.after_theft_phase(r, d);
                            return jx::obj(vec![("db", jx::s(d)), ("phase", jx::s(phase)), ("done", jx::n(done)), ("total", jx::n(total))]);
                        }
                        let wrapped = files.iter().any(|k| k.live && &k.name == d && k.id() == new_id);
                        jx::obj(vec![("db", jx::s(d)), ("phase", jx::s(if wrapped { "wrapped" } else { "current" })), ("done", jx::n(wrapped as u64)), ("total", jx::n(1))])
                    })
                    .collect();
                jx::obj(vec![
                    ("id", jx::n(r.id as u64)),
                    ("kind", jx::s(&r.kind)),
                    ("from", jx::n(r.from as u64)),
                    ("to", jx::n(r.to as u64)),
                    ("state", jx::s(&r.state)),
                    ("paused", jx::b(r.paused)),
                    ("started_at", jx::s(&names::iso(r.started_ms))),
                    ("databases", Json::Arr(per)),
                    ("checklist", if r.after_theft() { self.after_theft_checklist(Some(r)) } else { Json::Arr(Vec::new()) }),
                ])
            }
        };
        jx::obj(vec![
            ("master", jx::obj(vec![("generation", jx::n(gen as u64)), ("key_id", jx::s(&id_text(&self.master))), ("made_at", made_at.map_or(Json::Null, |m| jx::s(&names::iso(m))))])),
            ("kit", self.key_status_kit()),
            ("rotation", rotation),
            ("history", jx::obj(vec![("enabled", jx::b(false)), ("keys", jx::n(0))])),
            ("retired", self.retired_json()),
            ("databases", Json::Arr(dbs)),
        ])
    }

    /// How many retained backups now need an old kit, and the day the last of them ages out (row 21's `needed`).
    fn needed_json(&self) -> Json {
        let keep_ms = self.backup_settings().keep_days.saturating_mul(86_400_000);
        let needing: Vec<u64> = self.backup_entries(None).iter().filter(|e| matches!(e.state, State::NeedsKit(_))).map(|e| e.created_ms().saturating_add(keep_ms)).collect();
        jx::obj(vec![("backups", jx::n(needing.len() as u64)), ("last_ages_out", needing.iter().max().map_or(Json::Null, |m| jx::s(&names::iso(*m))))])
    }

    /// The answer of `key rotate` (row 21 as K2 changes it) for the rotation `r`.  `credential` is the command line's to say.
    pub fn rotation_answer_json(&self, r: &Rotation, credential: bool) -> Json {
        let done = matches!(r.state.as_str(), "finished" | "removing");
        let state = match r.state.as_str() {
            "finished" => "finished",
            "removing" if !r.after_theft() => "finished",
            "abandoned" => "abandoned",
            // an after-theft that was handed to the server (it runs there: `started`, whether or not it waits at a boundary)
            _ if r.after_theft() => "started",
            _ => "waiting",
        };
        let kit = {
            let rec = r.new_kit_id.as_deref().and_then(|id| self.recovery_record(id)).or_else(|| self.recovery_current());
            let rs = rec.as_ref().and_then(|x| self.kit_record(&x.kit_id));
            let via = rs.as_ref().and_then(|s| s.kept_via.clone());
            jx::obj(vec![
                ("kit_id", rec.as_ref().map_or(Json::Null, |x| jx::s(&x.kit_id))),
                ("kit_no", rec.as_ref().map_or(Json::Null, |x| jx::n(x.kit_no as u64))),
                ("state", jx::s(if rs.as_ref().is_some_and(|s| s.kept_ms.is_some()) { "kept" } else { "made" })),
                ("via", via.as_deref().map_or(Json::Null, jx::s)),
            ])
        };
        jx::obj(vec![
            ("state", jx::s(state)),
            ("kind", jx::s(&r.kind)),
            ("from", jx::n(r.from as u64)),
            ("to", jx::n(r.to as u64)),
            ("key_id", jx::s(&r.key_id)),
            ("old_key_id", jx::s(&r.old_key_id)),
            ("credential", jx::b(credential)),
            ("kit", kit),
            ("databases", Json::Arr(r.databases.iter().map(|d| {
                if r.after_theft() && r.active() {
                    let phase = self.after_theft_phase(r, d).0;
                    return jx::obj(vec![("db", jx::s(d)), ("state", jx::s(phase)), ("master_generation", jx::n(if phase == "current" { r.from } else { r.to } as u64))]);
                }
                let done = done || r.state == "finished";
                jx::obj(vec![("db", jx::s(d)), ("state", jx::s(if done { "done" } else { "current" })), ("master_generation", jx::n(if done { r.to } else { r.from } as u64))])
            }).collect())),
            ("backups", Json::Arr(r.backups.iter().map(|(d, s)| jx::obj(vec![("db", jx::s(d)), ("stamp", jx::s(s))])).collect())),
            ("needed", self.needed_json()),
        ])
    }

    /// The finished rotations' lock work (K19 / K20) and the verified backups, with the system database open under the NEW master: the
    /// kit in use is kept (its lock re-sealed to the new master, `DATA/recovery.lock` rewritten) or replaced by `--new-kit`'s.
    fn rotation_finishing(&self, r: &mut Rotation, actor: &str, client: &str) -> Result<(), String> {
        if let Some(new) = r.new_kit_id.clone() {
            self.recovery_switch_to(&new, &r.kind, actor, client)?;
        }
        // the lock the new backups carry: made now under the stored K for the new master (a fresh nonce, read back), written new and renamed
        match self.recovery_lock_current()? {
            Some(_) => {}
            None => {} // an installation with no kit has no lock to keep
        }
        r.backups.clear();
        for (db, res) in self.backup_many_waiting(&self.backup_all_names(), actor, client, System::FINISH_WAIT) {
            match res {
                Ok(m) => r.backups.push((db, m.stamp)),
                Err(e) => return Err(format!("the verified backup of {} that ends the rotation could not be made: {}", db, e)),
            }
        }
        Ok(())
    }
}

// ---- the mover --------------------------------------------------------------------------------------------------------------------------

/// What `drive` did.
pub enum Driven {
    /// Nothing was running (or the rotation waits for the command line to remove the old key): the system database is as it was.
    Idle(System, SecretKey),
    /// A rotation moved: it is `removing` (or `finished`), and this is the system database under the NEW master.
    Moved(System, SecretKey),
    /// The rotation was abandoned (nothing was wrapped); the system database is as it was and the caller removes the leftover new key.
    Abandoned(System, SecretKey),
}

impl Driven {
    pub fn into_parts(self) -> (System, SecretKey) {
        match self {
            Driven::Idle(s, k) | Driven::Moved(s, k) | Driven::Abandoned(s, k) => (s, k),
        }
    }
}

/// The master of `masters` whose id (8 hex) is `id`.
fn by_id<'a>(masters: &'a [SecretKey], id: &str) -> Option<&'a SecretKey> {
    masters.iter().find(|m| id_text(m).eq_ignore_ascii_case(id))
}

fn mode_of(p: &Path) -> u32 {
    std::fs::metadata(p).map(|m| m.permissions().mode() & 0o7777).unwrap_or(0o700)
}

/// Re-seals every key file of `files` that is still sealed under `old` (the others are left: already new, or - a prepared copy of another
/// master's - refused), the live databases first and the system database last.  A file is opened again after (`rewrap` reads it back).
fn wrap_files(sys: &System, files: &[KeyFileInfo], old: &SecretKey, new: &SecretKey, to: u32, system_pass: bool) -> Result<usize, String> {
    let (ofp, nfp) = (keyfile::fingerprint(old), keyfile::fingerprint(new));
    let mut n = 0;
    for k in files {
        if k.v1 || (k.name == crate::SYSTEM_NAME && k.live) != system_pass || k.fp == nfp {
            continue;
        }
        if k.fp != ofp {
            if !k.live {
                continue; // a copy of another master's (a stranger's prepared copy): not this rotation's to touch
            }
            return Err(format!("{} is sealed under a master key (id {}) that is neither the old one ({}) nor the new one ({}): it is not this installation's, or it is damaged", k.path.display(), k.id(), id_text(old), id_text(new)));
        }
        let guard = if k.live && k.name != crate::SYSTEM_NAME { Some(db::backup::lock_waiting(&db::backup::root_of(&sys.dir), &k.name, System::FINISH_WAIT).map_err(|e| format!("{}: {}", k.name, e))?) } else { None };
        let paths = db::Paths::of(&k.base());
        // a `before-restore-*` folder is read-only by design (0500, files 0400) and a prepared copy may be: made writable for the re-seal,
        // modes put back after, whatever happens (section 11 item 12)
        let saved = if k.live { None } else { k.path.parent().map(|d| (d.to_path_buf(), mode_of(d), mode_of(&k.path))) };
        if let Some((d, _, _)) = &saved {
            let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700));
        }
        let done = keyfile::rewrap(&paths, old, new, to).map_err(|e| format!("{}: {}", k.path.display(), e));
        if let Some((d, dm, fm)) = saved {
            keyfile::drop_prev(&paths);
            let _ = std::fs::set_permissions(&k.path, std::fs::Permissions::from_mode(fm));
            let _ = std::fs::set_permissions(&d, std::fs::Permissions::from_mode(dm));
        }
        let wrote = done?;
        drop(guard);
        let note = Note::new("key.wrapped", format!("the key file of {} was re-sealed under the master key of generation {}", k.name, to)).s("db", &k.name).n("to", to as u64).n("files", 1);
        // a failure to write the entry does not stop a rotation half way: the key file is re-sealed and the finish says what it found
        let _ = sys.audit_note("wmv key rotate", "local", Action::KeyEvent, Outcome::Success, &k.name, &note);
        // row 71: and in the database's own audit, one entry per key file re-sealed (a live database that is not the system's: it is not open)
        if k.live && k.name != crate::SYSTEM_NAME {
            let mut e = System::event_entry("wmv key rotate", "local", Action::KeyEvent, Outcome::Success, &k.name, &note.to_json().to_text());
            e.database = k.name.clone();
            if let Ok(j) = journal::audit::AuditJournal::open(&paths.audit, wrote.db_key.key()) {
                let _ = j.append(&[e]);
            }
        }
        n += 1;
    }
    Ok(n)
}

/// Moves a rotation forward (or abandons it).  `sys` is the system database opened with `opened`, the master of `masters` that opens
/// `system.key` now; `masters` holds every master key loadable (the credentials, `F` and `F.next`).  With no rotation running this does
/// nothing.  The system database is closed and opened again under the new master when its key file is re-sealed, so it is taken and given
/// back by value.
pub fn drive(dir: &Path, sys: System, opened: SecretKey, masters: &[SecretKey], cfg: &Config) -> Result<Driven, String> {
    sys.rotating.store(false, Ordering::SeqCst);
    let Some(mut r) = sys.rotation_active() else { return Ok(Driven::Idle(sys, opened)) };
    let actor = "wmv key rotate";
    let client = "local";
    if r.after_theft() {
        return drive_after_theft(dir, sys, opened, masters, cfg, r);
    }
    let files = scan_key_files(dir);
    let new_key = by_id(masters, &r.key_id).cloned();
    let old_key = by_id(masters, &r.old_key_id).cloned();
    let names_new = files.iter().any(|k| !k.v1 && k.id().eq_ignore_ascii_case(&r.key_id));
    if r.state == "starting" && !names_new && new_key.is_none() {
        sys.rotation_abandon(&mut r, "the new master key was not found at the next start", actor, client)?;
        return Ok(Driven::Abandoned(sys, opened));
    }
    if r.state == "removing" {
        // waiting for the command line to take the old key away; once only the new key is loadable, the removal was done
        if old_key.is_none() && new_key.is_some() {
            sys.rotation_finish(actor, client)?;
            return Ok(Driven::Moved(sys, opened));
        }
        return Ok(Driven::Idle(sys, opened));
    }
    let Some(new) = new_key else {
        return Err(format!("the rotation to generation {} is {}, and the new master key (id {}) cannot be loaded: it is waiting; `wmv key status` says where it stands", r.to, r.state, r.key_id));
    };
    let note = Note::new("key.rotate_resumed", format!("a start picked the rotation to generation {} up at {}", r.to, r.state)).n("from", r.from as u64).n("to", r.to as u64).s("state", &r.state);
    let _ = sys.audit_note(actor, client, Action::KeyEvent, Outcome::Success, crate::SYSTEM_NAME, &note);
    // the old master: the loaded one, unless every key file already names the new key
    let old = match old_key {
        Some(o) => o,
        None if files.iter().all(|k| k.v1 || k.id().eq_ignore_ascii_case(&r.key_id)) => opened.clone(),
        None => return Err(format!("the rotation to generation {} needs the old master key (id {}) to re-seal the key files still under it, and it cannot be loaded", r.to, r.old_key_id)),
    };
    let mut sys = sys;
    if r.state == "starting" || r.state == "wrapping" {
        if r.state == "starting" {
            sys.rotation_state(&mut r, "wrapping")?;
        }
        // one pass over every key file, the system database's last (row 5 of the order, N7); a file already under the new key is left
        wrap_files(&sys, &files, &old, &new, r.to, false)?;
        wrap_files(&sys, &files, &old, &new, r.to, true)?;
    }
    // the system database again, under the new master (a handle shared in this process is let go first)
    let opened_now = if keyfile::fingerprint(&opened) == keyfile::fingerprint(&new) { opened.clone() } else { new.clone() };
    if keyfile::fingerprint(&opened) != keyfile::fingerprint(&new) {
        drop(sys);
        db::share::forget_dir(dir);
        sys = System::open(dir, &opened_now, cfg.clone())?;
    }
    let mut r = sys.rotation_active().ok_or("the rotation record is gone")?;
    if r.state == "wrapping" {
        sys.rotation_state(&mut r, "finishing")?;
    }
    // the scan: nothing is left under the old key, and a `.key.prev` is removed at every finish (N18)
    let again = scan_key_files(dir);
    if again.iter().any(|k| !k.v1 && !k.id().eq_ignore_ascii_case(&r.key_id)) {
        wrap_files(&sys, &again, &old, &new, r.to, false)?;
    }
    for k in scan_key_files(dir).iter().filter(|k| !k.v1) {
        keyfile::drop_prev(&db::Paths::of(&k.base()));
    }
    sys.rotation_finishing(&mut r, actor, client)?;
    sys.rotation_state(&mut r, "removing")?;
    if by_id(masters, &r.old_key_id).is_none() {
        sys.rotation_finish(actor, client)?;
    }
    Ok(Driven::Moved(sys, opened_now))
}

/// An after-theft rotation's part of the restart (s15 order step 3; D1, D2): every key file re-sealed under the new master (R1's pass), then
/// the SYSTEM database's phases 1 and 2 - its new database key and field root, new token / TOTP / provider keys, every system row sealed
/// again, the old kit's secret removed - all before anything listens.  The record ends at `kit`: the command line hands the new kit's secret
/// over (sealed under the NEW system root) and finishes the credential; the other databases are the runner's (`theft.rs`).  Every step can be
/// done again, so a kill anywhere is gone on from by the next open, forward.
fn drive_after_theft(dir: &Path, sys: System, opened: SecretKey, masters: &[SecretKey], cfg: &Config, mut r: Rotation) -> Result<Driven, String> {
    let actor = "wmv key rotate";
    let client = "local";
    let files = scan_key_files(dir);
    let new_key = by_id(masters, &r.key_id).cloned();
    let old_key = by_id(masters, &r.old_key_id).cloned();
    let names_new = files.iter().any(|k| !k.v1 && k.id().eq_ignore_ascii_case(&r.key_id));
    if r.state == "starting" && !names_new && new_key.is_none() {
        sys.rotation_abandon(&mut r, "the new master key was not found at the next start", actor, client)?;
        // the lock the command line wrote for the new kit names a master nothing uses: the lock of the kit in use goes back
        let _ = std::fs::remove_file(dir.join(crate::kit::LOCK_FILE));
        let _ = sys.recovery_lock_current();
        return Ok(Driven::Abandoned(sys, opened));
    }
    // past `wrapping` the master key files are all under the new key and the system database is done: nothing here but the runner's work
    if !matches!(r.state.as_str(), "starting" | "wrapping") {
        return Ok(Driven::Idle(sys, opened));
    }
    let Some(new) = new_key else {
        return Err(format!("the rotation to generation {} is {}, and the new master key (id {}) cannot be loaded: it is waiting; `wmv key status` says where it stands", r.to, r.state, r.key_id));
    };
    let note = Note::new("key.rotate_resumed", format!("a start picked the rotation to generation {} up at {}", r.to, r.state)).n("from", r.from as u64).n("to", r.to as u64).s("state", &r.state);
    let _ = sys.audit_note(actor, client, Action::KeyEvent, Outcome::Success, crate::SYSTEM_NAME, &note);
    let old = match old_key {
        Some(o) => o,
        None if files.iter().all(|k| k.v1 || k.id().eq_ignore_ascii_case(&r.key_id)) => opened.clone(),
        None => return Err(format!("the rotation to generation {} needs the old master key (id {}) to re-seal the key files still under it, and it cannot be loaded", r.to, r.old_key_id)),
    };
    let mut sys = sys;
    if r.state == "starting" {
        sys.rotation_state(&mut r, "wrapping")?;
    }
    // one pass over every key file, the system database's last; a file already under the new key is left
    wrap_files(&sys, &files, &old, &new, r.to, false)?;
    wrap_files(&sys, &files, &old, &new, r.to, true)?;
    // what the pass left of the old keys: each `.key.prev` is a copy of a key file sealed under the OLD master
    for k in scan_key_files(dir).iter().filter(|k| !k.v1) {
        keyfile::drop_prev(&db::Paths::of(&k.base()));
    }
    if keyfile::fingerprint(&opened) != keyfile::fingerprint(&new) {
        drop(sys);
        db::share::forget_dir(dir);
        sys = System::open(dir, &new, cfg.clone())?;
    }
    let sys = system_after_theft(dir, sys, &new, cfg, actor, client)?;
    let mut r = sys.after_theft_active().ok_or("the rotation record is gone")?;
    sys.rotation_state(&mut r, "kit")?;
    Ok(Driven::Moved(sys, new))
}

/// The system database's phases 1 and 2 of an after-theft (D1, D2, s15 item 7, D6), under the NEW master: its files rebuilt under a new
/// database key, its field root and its token / TOTP / provider keys changed; every TOTP secret and provider key sealed again; the old kit's
/// secret removed; every token ended when `--revoke-tokens` says so; the older TOTP and provider keys dropped once the scan proves no row
/// is under them.  The older token key is kept for reading (`syskeys.rs`).
fn system_after_theft(dir: &Path, mut sys: System, new: &SecretKey, cfg: &Config, actor: &str, client: &str) -> Result<System, String> {
    let r = sys.after_theft_active().ok_or("the rotation record is gone")?;
    let (sdk, _) = r.starts.iter().find(|s| s.0 == crate::SYSTEM_NAME).map_or((0, 0), |s| (s.1, s.2));
    let (_, dk, _) = sys.database().generations();
    if dk <= sdk {
        db::rekey::rekey_system_files(sys.database(), new).map_err(|e| format!("the system database could not be rekeyed: {}", e.message))?;
        drop(sys);
        db::share::forget_dir(dir);
        sys = System::open(dir, new, cfg.clone())?;
    }
    // phase 2 (nothing in the system database's files holds an encrypted value; the engine marks it done), then the system's own rows
    db::rekey::finish_phase2(sys.database(), &mut |_| {}).map_err(|e| format!("the system database: {}", e.message))?;
    sys.reseal_system_secrets(actor)?;
    sys.recovery_strip_secrets()?;
    if r.revoke_tokens {
        sys.revoke_every_token(actor)?;
    }
    sys.drop_kept_sealing_keys()?;
    let (_, dk, fr) = sys.database().generations();
    let note = Note::new("key.rekeyed", format!("the system database was rekeyed: database key generation {}, field root generation {}", dk, fr)).s("db", crate::SYSTEM_NAME).n("db_key_generation", dk as u64).n("field_root_generation", fr as u64);
    let _ = sys.audit_note(actor, client, Action::KeyEvent, Outcome::Success, crate::SYSTEM_NAME, &note);
    Ok(sys)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rotation_record_reads_back_as_written() {
        let r = Rotation { id: 3, kind: "routine".into(), from: 2, to: 3, state: "finishing".into(), started_ms: 1_700_000_000_000, finished_ms: None, key_id: "34FD2A9A".into(), old_key_id: "3FBB03B0".into(), databases: vec!["system".into(), "main".into()], new_kit_id: Some("8FA4A992".into()), new_kit_no: Some(2), backups: vec![("main".into(), "20260101-000000".into())], ..Rotation::plain(3, "routine", "finishing") };
        let back = Rotation::from_json(&json::parse(&r.to_json().to_text()).unwrap()).unwrap();
        // (`updated_ms` is the time of the write)
        assert_eq!(Rotation { updated_ms: 0, ..back }, r);
        let t = Rotation { kind: "after_theft".into(), paused: true, revoke_tokens: true, starts: vec![("system".into(), 1, 1), ("main".into(), 2, 3)], owed_factors: vec!["ann".into()], owed_passwords: vec!["ann".into(), "bob".into()], owed_providers: vec!["deepseek".into()], ..r.clone() };
        assert_eq!(Rotation { updated_ms: 0, ..Rotation::from_json(&json::parse(&t.to_json().to_text()).unwrap()).unwrap() }, t);
        assert!(t.after_theft() && !r.after_theft());
        assert!(r.active());
        assert!(!Rotation { state: "finished".into(), ..r.clone() }.active());
        assert!(!Rotation { state: "abandoned".into(), ..r }.active());
    }
}
