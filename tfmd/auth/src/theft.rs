// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd key rotate --after-theft` (`cleanroom/shared/key-rotation-names.md` sections 15 and 16, with `recovery-k2-names.md` K20): what the
//! system does after the master key and the system database are done (those run inside the one restart: `rotation.rs` `drive`).
//!
//! The order of an after-theft (s15):
//!
//! 1. the command line: refusals, the word, the new master in memory, the new kit made BY THE COMMAND LINE (its secret, its K, its lock -
//!    written to `DATA/recovery.lock` under the NEW master and the NEW K);
//! 2. the new credential (`F.next`), read back; the server told the generation, id and kind only;
//! 3. `starting` -> `wrapping`: ONE restart; every key file re-sealed under the new master AND the system database's phases 1 and 2 - its new
//!    database key and root, new token / TOTP / provider keys, every system row sealed again - all before the server listens (`drive`);
//! 4. `kit`: only now does the command line seal the new kit's secret under the NEW system root's `kit-wrap` and hand the sealed bytes over
//!    (`kit_handoff`): nothing that opens the new master is ever sealed under a key of the stolen generation;
//! 5. the credential finish (the old master leaves the machine early); `credential_done` moves the rotation to `files`;
//! 6. `files` (every other database's phase 1, one at a time), then `values` (phase 2, one at a time): `after_theft_run`; a pause stops it only
//!    between databases;
//! 7. `verifying`, `backup` (a verified backup of every database), `removing` (`.key.prev` gone, the old kit void), `finished`.
//!
//! The checklist (row 63) is what tfmd then waits to SEE done - never an acknowledgement.

use crate::jx;
use crate::rotation::Rotation;
use crate::system::{Note, System};
use db::backup::list;
use db::backup::names;
use db::backup::prune;
use db::keyfile;
use journal::audit::{Action, Outcome};
use std::path::{Path, PathBuf};
use store::ks;
use store::Reader;
use text::json::Json;

/// The marker `after_theft_owed` stands on (a restore of keys from before a theft finished; ACTION_CONFIRMATIONS, exempt from every expiry).
pub const OWED_KEY: &str = "after_theft/owed";

/// How a run of the after-theft's long phases ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Run {
    /// Every phase is done; the rotation is `finished`.
    Finished,
    /// It waits at a database boundary (`--pause`).
    Paused,
    /// It cannot go on yet (the kit and credential are the command line's, or something remains): why.
    Waiting(String),
    /// Another runner in this process has it.
    Running,
    /// Something stopped it (an I/O error, a refusal): the record says where; the next start or `--resume` goes on.
    Stopped(String),
    /// No after-theft rotation is active.
    Idle,
}

static RUNNING: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

struct RunGuard(PathBuf);

impl RunGuard {
    fn take(dir: &Path) -> Option<RunGuard> {
        let mut g = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        if g.iter().any(|p| p == dir) {
            return None;
        }
        g.push(dir.to_path_buf());
        Some(RunGuard(dir.to_path_buf()))
    }
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        let mut g = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = g.iter().position(|p| *p == self.0) {
            g.remove(i);
        }
    }
}

fn now_ms() -> u64 {
    names::ms_now()
}

impl System {
    /// `(name, database key generation, field root generation)` of a database as its key file says (the system's from the open database).
    pub fn generations_of(&self, name: &str) -> (String, u32, u32) {
        if name == crate::SYSTEM_NAME {
            let (_, dk, fr) = self.db.generations();
            return (name.to_string(), dk, fr);
        }
        match keyfile::read_v2(&db::Paths::of(&self.dir.join(name)), &self.master) {
            Ok(kf) => (name.to_string(), kf.db_key_gen(), kf.field_root_gen()),
            Err(_) => (name.to_string(), 1, 1),
        }
    }

    /// What the checklist waits for at the start (s15, row 63): the people with a second factor, the people (not service users) who sign in with
    /// a password, the providers that hold a key.
    pub(crate) fn after_theft_owed_lists(&self) -> (Vec<String>, Vec<String>, Vec<String>) {
        let users = self.users().unwrap_or_default();
        let factors = users.iter().filter(|u| u.totp.is_some()).map(|u| u.name.clone()).collect();
        let passwords = users.iter().filter(|u| !u.service && matches!(u.state, crate::State::Active | crate::State::MustChange)).map(|u| u.name.clone()).collect();
        let providers = self.ai_providers().iter().filter(|p| p.has_key()).map(|p| p.name.clone()).collect();
        (factors, passwords, providers)
    }

    /// The most recent after-theft rotation, in whatever state.
    pub fn after_theft_latest(&self) -> Option<Rotation> {
        self.rotations().into_iter().rev().find(Rotation::after_theft)
    }

    /// The active after-theft rotation, if there is one.
    pub fn after_theft_active(&self) -> Option<Rotation> {
        self.rotation_active().filter(Rotation::after_theft)
    }

    fn handle_of(&self, name: &str) -> Option<db::Database> {
        self.backup_target(name).ok()
    }

    /// `(phase, done, total)` of a database in an after-theft rotation (rows 23 and 25): `current` (its key file is not under the new master
    /// yet), `wrapped`, `next` (the new slots are written), `files` (phase 1: its intent stands), `values` (phase 2, with the values sealed
    /// again so far and the total), `done`.
    pub fn after_theft_phase(&self, r: &Rotation, name: &str) -> (&'static str, u64, u64) {
        let paths = db::Paths::of(&self.dir.join(name));
        let under_new = std::fs::read(&paths.key).ok().and_then(|b| keyfile::header_of(&b)).is_some_and(|(_, _, fp)| keyfile::fingerprint_text(&fp).eq_ignore_ascii_case(&r.key_id));
        if !under_new {
            return ("current", 0, 0);
        }
        let Ok(kf) = keyfile::read_v2(&paths, &self.master) else { return ("wrapped", 0, 0) };
        let start = r.starts.iter().find(|s| s.0 == name).map_or(1, |s| s.1);
        if db::rekey::intent_path(&paths).exists() {
            return ("files", 0, 1);
        }
        if kf.db_key.next.is_some() {
            return ("next", 0, 1);
        }
        if kf.db_key.current.gen <= start {
            return ("wrapped", 0, 1);
        }
        let Some(d) = self.handle_of(name) else { return ("values", 0, 0) };
        match db::rekey::phase2_owed(&d) {
            db::rekey::Owed::No => ("done", 1, 1),
            _ => {
                let st = db::rekey::read_state(d.store().as_ref());
                ("values", st.as_ref().map_or(0, |s| s.resealed), st.as_ref().map_or(0, |s| s.total))
            }
        }
    }

    // ---- the checklist (row 63) ------------------------------------------------------------------------------------------------------

    /// How many retained backups are of keys from before the theft (`needs kit`, or under another database key than the live one), how many
    /// closed archives, and how many far (off-site) copies - what `backup prune --retired` removes: `(backups, archives, far)`.
    pub fn after_theft_old_counts(&self) -> (usize, usize, usize) {
        let (mut backups, mut archives, mut far) = (0, 0, 0);
        for name in self.backup_all_names() {
            let Ok(live) = self.backup_target(&name) else { continue };
            backups += list::of_database(&self.backups_root(), &name, Some(&self.master)).iter().filter(|e| prune::is_retired(&live, e)).count() + prune::retired_kept_folders(&live, &name, &self.master).len();
            archives += closed_archives(&live);
            far += self.offsite_prune_retired(&name, &live, true, "tfmd", "local").len();
        }
        (backups, archives, far)
    }

    /// The checklist as `key status` shows it: `[{item, state}]` for the four items that exist (`peer_identity` is absent until peers exist);
    /// `state` is `waiting` or `done`.  `r` is the rotation (None: the latest after-theft's).
    pub fn after_theft_checklist(&self, r: Option<&Rotation>) -> Json {
        let latest;
        let r = match r {
            Some(r) => r,
            None => {
                latest = self.after_theft_latest();
                match &latest {
                    Some(l) => l,
                    None => return Json::Arr(Vec::new()),
                }
            }
        };
        let (b, a, f) = self.after_theft_old_counts();
        let waiting = |w: bool| jx::s(if w { "waiting" } else { "done" });
        Json::Arr(vec![
            jx::obj(vec![("item", jx::s("second_factors")), ("state", waiting(!r.owed_factors.is_empty()))]),
            jx::obj(vec![("item", jx::s("provider_keys")), ("state", waiting(!r.owed_providers.is_empty()))]),
            jx::obj(vec![("item", jx::s("passwords")), ("state", waiting(!r.owed_passwords.is_empty()))]),
            jx::obj(vec![("item", jx::s("old_backups")), ("state", waiting(b + a + f > 0))]),
        ])
    }

    /// tfmd SAW a checklist item done (never an acknowledgement): `kind` is `factors`, `passwords` or `providers`, `name` the person or the
    /// provider.  A no-op when no after-theft rotation lists it.
    pub fn after_theft_done(&self, kind: &str, name: &str) {
        let Some(mut r) = self.after_theft_latest() else { return };
        let list = match kind {
            "factors" => &mut r.owed_factors,
            "passwords" => &mut r.owed_passwords,
            "providers" => &mut r.owed_providers,
            _ => return,
        };
        let before = list.len();
        list.retain(|n| n != name);
        if list.len() != before {
            let _ = self.rotation_put(&r, &[]);
        }
    }

    fn health_entry(code: &str, detail: String, remedy: &str) -> Json {
        jx::obj(vec![("code", jx::s(code)), ("detail", jx::s(&detail)), ("remedy", jx::s(remedy))])
    }

    /// The health entries of rows 63-64 and `after_theft_owed` (the words of row 65: none of `kit`, `open`, `drill`, `fail`, `paus`, `quiet`,
    /// `restor`, `offsite`, `same_disk`, `copy`).  Each stands until tfmd sees the thing done; none is dismissible.
    pub(crate) fn after_theft_health(&self, now: u64) -> Vec<Json> {
        let mut g = Vec::new();
        if let Some(r) = self.rotation_active() {
            let waited = now.saturating_sub(r.updated_ms);
            if waited >= 3_600_000 {
                let days = waited / 86_400_000;
                g.push(Self::health_entry(
                    "rotation_waiting",
                    format!("a master key rotation to generation {} has been waiting {} day(s) at {}: until it finishes the old keys are still part of what protects the data", r.to, days, r.state),
                    "`tfmd key rotate --resume`",
                ));
            }
        }
        if self.db.store().get(ks::ACTION_CONFIRMATIONS, OWED_KEY.as_bytes()).ok().flatten().is_some() {
            g.push(Self::health_entry(
                "after_theft_owed",
                "this installation was brought back from backups made under keys that were stolen: whoever holds those keys can still read it".to_string(),
                "`tfmd key rotate --after-theft`",
            ));
        }
        let Some(r) = self.after_theft_latest() else { return g };
        let list = |v: &[String]| {
            let shown: Vec<&str> = v.iter().take(5).map(String::as_str).collect();
            format!("{}{}", shown.join(", "), if v.len() > 5 { ", ..." } else { "" })
        };
        if !r.owed_factors.is_empty() {
            g.push(Self::health_entry("after_theft_second_factors", format!("{} person(s) made a second factor before the key rotation after a theft and have not made a new one: the old secret was exposed ({})", r.owed_factors.len(), list(&r.owed_factors)), "each person sets up the second factor again from their own screen"));
        }
        if !r.owed_providers.is_empty() {
            g.push(Self::health_entry("after_theft_provider_keys", format!("{} provider key(s) were sealed before the key rotation after a theft and are not replaced: the old keys were exposed ({})", r.owed_providers.len(), list(&r.owed_providers)), "make a new key at each provider, then set it here"));
        }
        if !r.owed_passwords.is_empty() {
            g.push(Self::health_entry("after_theft_passwords", format!("{} person(s) have not signed in and changed their password since the key rotation after a theft: the old password hashes were exposed to guessing ({})", r.owed_passwords.len(), list(&r.owed_passwords)), "each person signs in and changes the password"));
        }
        let (b, a, f) = self.after_theft_old_counts();
        if b + a + f > 0 {
            g.push(Self::health_entry(
                "after_theft_old_backups",
                format!("{} backup(s), {} closed archive(s) and {} far-folder backup(s) are under keys from before the theft: whoever holds the old keys can read them", b, a, f),
                "`tfmd backup prune --retired` once the new verified backups exist",
            ));
        }
        g
    }

    /// A restore of keys from before a theft finished (`install --restore` of a folder whose newest backups are under retired keys): the
    /// remedy is owed again.  Journaled; cleared by the next after-theft that finishes.
    pub fn after_theft_mark_owed(&self) -> Result<(), String> {
        let mut b = store::Batch::new();
        b.put(ks::ACTION_CONFIRMATIONS, OWED_KEY.as_bytes(), jx::obj(vec![("kind", jx::s("after_theft/owed/1")), ("at_ms", jx::n(now_ms()))]).to_text().as_bytes());
        self.db.commit(b, &[]).map_err(|e| format!("system database: {}", e))
    }

    // ---- the start --------------------------------------------------------------------------------------------------------------------

    /// Row 16 for EVERY database, s16 item 5 and "Space" (s15): the reasons an after-theft cannot start, joined by "; and ", or None.  A
    /// rekey that waits is finished forward first, never adopted.  Nothing is written but that finishing.
    pub fn after_theft_refusal(&self, free_hook: Option<u64>, actor: &str, client: &str) -> Option<String> {
        if self.rekey_active().is_some() {
            self.rekey_resume(actor, client);
        }
        let mut reasons: Vec<String> = Vec::new();
        if let Some(r) = self.rotation_active() {
            reasons.push(format!("a master key rotation (to generation {}) is {}: `tfmd key status` says where it stands, `tfmd key rotate --resume` finishes it", r.to, r.state));
        }
        if let Some(r) = self.rekey_active() {
            reasons.push(format!("a rekey of {} is waiting and could not be finished: `tfmd key rekey {}` goes on with it", r.db, r.db));
        }
        let root = self.backups_root();
        let mut names_all = self.database_names();
        names_all.insert(0, crate::SYSTEM_NAME.to_string());
        let mut largest = 0u64;
        for name in &names_all {
            let paths = db::Paths::of(&self.dir.join(name));
            if std::fs::read(&paths.key).ok().and_then(|b| keyfile::version_of(&b)) == Some(1) {
                reasons.push(format!("{} is a database in storage format 1: `tfmd db migrate {}` first", name, name));
                continue;
            }
            for dir in db::rekey::leftover_folders(&paths, &self.dir, name) {
                reasons.push(format!("{} exists: finish what it is (swap it in) or remove it, and run this again", dir.display()));
            }
            match db::backup::lock(&root, name) {
                Ok(l) => drop(l),
                Err(e) => reasons.push(format!("{} is held or locked: {}", name, e.message)),
            }
            match self.backup_target(name) {
                Ok(d) => largest = largest.max(db::rekey::space_needed(&d).unwrap_or(0)),
                Err(e) => reasons.push(format!("{} cannot be opened: {}", name, e.message)),
            }
        }
        if largest > 0 {
            let real = oslayer::free_bytes(&self.dir);
            let free = match (real, free_hook) {
                (Some(r), Some(h)) => Some(r.min(h)),
                (r, h) => r.or(h),
            };
            if let Some(free) = free.filter(|f| *f < largest) {
                reasons.push(format!("too little space: the largest database needs {} bytes to be rebuilt and {} are free where the data is", largest, free));
            }
        }
        if reasons.is_empty() {
            None
        } else {
            Some(reasons.join("; and "))
        }
    }

    // ---- the kit and the credential (steps 4 and 5) -------------------------------------------------------------------------------------

    /// Step 4 (D1): the command line sealed the new kit's secret and K under the NEW system root's `kit-wrap` and hands the record over.
    /// Valid only at `kit`, for the kit the rotation names.  The kit becomes the kit in use; its making is recorded (`kit_made`), as
    /// `where_` says (`file` or `terminal`).
    #[allow(clippy::too_many_arguments)]
    pub fn after_theft_kit_handoff(&self, rec: &crate::kit::RecoveryRecord, where_: &str, sealed_file: bool, actor: &str, client: &str) -> Result<(), String> {
        let r = self.after_theft_active().ok_or("no after-theft rotation is running")?;
        if r.state != "kit" {
            return Err(format!("the rotation is at {}: the new kit is handed over at `kit` only", r.state));
        }
        if !r.new_kit_id.as_deref().is_some_and(|id| id.eq_ignore_ascii_case(&rec.kit_id)) {
            return Err("this is not the kit the rotation made".to_string());
        }
        if self.kit_current_id().is_some_and(|c| c.eq_ignore_ascii_case(&rec.kit_id)) {
            return Ok(());
        }
        let before = self.kit_current_id();
        self.recovery_adopt_sealed(rec, actor, client)?;
        // the stolen kit's K is not held any more: a backup made under it needs its paper (`needs kit N`)
        if let Some(old) = before.filter(|b| !b.eq_ignore_ascii_case(&rec.kit_id)) {
            db::backup::oldmaster::forget(&old);
        }
        self.kit_made_for(rec, where_, sealed_file, actor, client)?;
        Ok(())
    }

    /// Step 5: the command line finished the credential (the old master is gone from the machine): the long phases may begin.
    pub fn after_theft_credential_done(&self) -> Result<Rotation, String> {
        let mut r = self.after_theft_active().ok_or("no after-theft rotation is running")?;
        if r.state != "kit" {
            return Ok(r);
        }
        if !r.new_kit_id.as_deref().is_some_and(|id| self.kit_current_id().is_some_and(|c| c.eq_ignore_ascii_case(id))) {
            return Err("the new recovery key has not been handed over yet: the old credential stays until it has".to_string());
        }
        self.rotation_state(&mut r, "files")?;
        Ok(r)
    }

    // ---- --pause and --resume ---------------------------------------------------------------------------------------------------------

    /// `key rotate --pause` / `--resume` (s16 item 1): sets the flag on the running after-theft.  Err when none runs, or it is already in
    /// that state (the command exits 1).
    pub fn after_theft_set_paused(&self, paused: bool, actor: &str, client: &str) -> Result<Rotation, String> {
        let mut r = self.after_theft_active().ok_or_else(|| if paused { "no after-theft rotation is running: there is nothing to wait".to_string() } else { "nothing waits: no after-theft rotation is running".to_string() })?;
        if r.paused == paused {
            return Err(if paused { "the rotation is waiting already".to_string() } else { "the rotation is not waiting".to_string() });
        }
        r.paused = paused;
        r.wait_noted = false;
        if paused {
            // only a REQUEST (s16 item 1): the rotation is asked to wait; `key.rotate_waiting` is written when it really stops
            self.rotation_put(&r, &[])?;
        } else {
            let note = Note::new("key.rotate_continued", "the rotation goes on").n("from", r.from as u64).n("to", r.to as u64);
            self.rotation_put(&r, &[self.rotation_entry(actor, client, Outcome::Success, &note)])?;
        }
        Ok(r)
    }

    /// The rotation really stopped at a database boundary because it was asked to (`--pause`, either form): `key.rotate_waiting` once per stop.
    fn after_theft_waits(&self, r: &mut Rotation, actor: &str, client: &str) {
        if r.wait_noted {
            return;
        }
        r.wait_noted = true;
        let note = Note::new("key.rotate_waiting", "the rotation waits at a database boundary").n("from", r.from as u64).n("to", r.to as u64);
        let _ = self.rotation_put(r, &[self.rotation_entry(actor, client, Outcome::Success, &note)]);
    }

    /// A start picked an after-theft up that was not paused: say so (row 69) once per run.
    fn after_theft_resumed_note(&self, r: &Rotation, actor: &str, client: &str) {
        let note = Note::new("key.rotate_resumed", format!("the rotation to generation {} was picked up at {}", r.to, r.state)).n("from", r.from as u64).n("to", r.to as u64).s("state", &r.state);
        let _ = self.audit_note(actor, client, Action::KeyEvent, Outcome::Success, crate::SYSTEM_NAME, &note);
    }

    // ---- the long phases ---------------------------------------------------------------------------------------------------------------

    fn rotation_stop(&self, e: impl std::fmt::Display) -> Run {
        Run::Stopped(e.to_string())
    }

    /// Runs the after-theft from where its record stands to its end or to a pause: `files`, `values`, `verifying`, `backup`, `removing`.  One
    /// runner per data directory in a process (another call returns `Running`); a database at a time; a pause is looked for between
    /// databases only.  Every step can be done again, so a kill anywhere is gone on from.
    pub fn after_theft_run(&self, actor: &str, client: &str) -> Run {
        let Some(_guard) = RunGuard::take(&self.dir) else { return Run::Running };
        let mut told = false;
        loop {
            // a server that is being stopped ends the run at a boundary: the record says where it stands and the next start goes on
            if oslayer::stop_requested() {
                return Run::Stopped("the server is stopping".to_string());
            }
            let Some(mut r) = self.after_theft_active() else { return if self.after_theft_latest().is_some_and(|l| l.state == "finished") { Run::Finished } else { Run::Idle } };
            if matches!(r.state.as_str(), "files" | "values" | "verifying") {
                if let Err(e) = self.after_theft_adopt_new_databases(&mut r) {
                    return self.rotation_stop(e);
                }
            }
            if !told && !matches!(r.state.as_str(), "starting" | "wrapping" | "kit") {
                told = true;
                if !r.paused {
                    self.after_theft_resumed_note(&r, actor, client);
                }
            }
            match r.state.as_str() {
                "starting" | "wrapping" => return Run::Waiting("the system database is still being rekeyed".to_string()),
                "kit" => return Run::Waiting("the command line has not yet handed over the new recovery key and finished the credential".to_string()),
                "files" => {
                    if r.paused {
                        self.after_theft_waits(&mut r, actor, client);
                        return Run::Paused;
                    }
                    let todo = r.databases.iter().filter(|d| d.as_str() != crate::SYSTEM_NAME).find(|d| matches!(self.after_theft_phase(&r, d).0, "wrapped" | "next" | "files"));
                    match todo.cloned() {
                        Some(name) => {
                            if let Err(e) = self.theft_phase1(&name) {
                                return self.rotation_stop(format!("the files of {}: {}", name, e));
                            }
                        }
                        None => {
                            if let Err(e) = self.rotation_state(&mut r, "values") {
                                return self.rotation_stop(e);
                            }
                        }
                    }
                }
                "values" => {
                    if r.paused {
                        self.after_theft_waits(&mut r, actor, client);
                        return Run::Paused;
                    }
                    let todo = r.databases.iter().filter(|d| d.as_str() != crate::SYSTEM_NAME).find(|d| self.after_theft_phase(&r, d).0 == "values");
                    match todo.cloned() {
                        Some(name) => {
                            if let Err(e) = self.theft_phase2(&name, actor, client) {
                                return self.rotation_stop(format!("the values of {}: {}", name, e));
                            }
                        }
                        None => {
                            if let Err(e) = self.rotation_state(&mut r, "verifying") {
                                return self.rotation_stop(e);
                            }
                        }
                    }
                }
                "verifying" => {
                    if let Err(e) = self.theft_verify(&r) {
                        return Run::Waiting(e);
                    }
                    if let Err(e) = self.rotation_state(&mut r, "backup") {
                        return self.rotation_stop(e);
                    }
                }
                "backup" => {
                    r.backups.clear();
                    for (db, res) in self.backup_many_waiting(&self.backup_all_names(), actor, client, System::FINISH_WAIT) {
                        match res {
                            Ok(m) => r.backups.push((db, m.stamp)),
                            Err(e) => return self.rotation_stop(format!("the verified backup of {} that ends the rotation could not be made: {}", db, e)),
                        }
                    }
                    if let Err(e) = self.rotation_state(&mut r, "removing") {
                        return self.rotation_stop(e);
                    }
                }
                "removing" => {
                    if let Err(e) = self.theft_remove_old(&r, actor, client) {
                        return self.rotation_stop(e);
                    }
                    return match self.rotation_finish(actor, client) {
                        Ok(_) => Run::Finished,
                        Err(e) => self.rotation_stop(e),
                    };
                }
                _ => return Run::Idle,
            }
        }
    }

    /// N31: the rotation's list is read again from the key files of the data directory, and a database made while the rotation waits or runs
    /// (it is under the new master, with generation numbers current, from its creation) joins it: it is rekeyed like the others, and the finish
    /// does not say `finished` while one is not done.
    fn after_theft_adopt_new_databases(&self, r: &mut Rotation) -> Result<(), String> {
        let new_fp = keyfile::fingerprint_text(&keyfile::fingerprint(&self.master));
        let mut found: Vec<String> = crate::rotation::scan_key_files(&self.dir).iter().filter(|k| k.live && !k.v1).map(|k| k.name.clone()).filter(|n| n != crate::SYSTEM_NAME && !r.databases.contains(n)).filter(|n| db::Paths::of(&self.dir.join(n)).all().iter().all(|p| p.exists())).collect();
        if found.is_empty() {
            return Ok(());
        }
        found.sort();
        found.dedup();
        for n in &found {
            // under the master in use: made so by `tfmd db create` (it takes the key of the server that runs); one under another master is
            // not this rotation's to touch
            let under_new = std::fs::read(db::Paths::of(&self.dir.join(n)).key).ok().and_then(|b| keyfile::header_of(&b)).is_some_and(|(_, _, fp)| keyfile::fingerprint_text(&fp).eq_ignore_ascii_case(&new_fp));
            if !under_new {
                return Err(format!("the database {} was made while the rotation runs and is not under the new master key", n));
            }
        }
        r.databases.extend(found.iter().cloned());
        let note = Note::new("key.rotate_database_joined", format!("{} made while the rotation runs joined it", found.join(", "))).list("databases", &found);
        let entry = self.rotation_entry("tfmd key rotate", "local", Outcome::Success, &note);
        self.rotation_put(r, &[entry])
    }

    /// Phase 1 of one database: its files rebuilt under a new database key, its field root changed (the R2a engine), the database's backup
    /// lock held so a backup waits for the swap.  The API answers `409 backup.busy` to its writes while it runs (`db::rekey::hold`).
    fn theft_phase1(&self, name: &str) -> Result<(), String> {
        let d = self.open_database(name)?.ok_or_else(|| format!("there is no database {}", name))?;
        let _lock = db::backup::lock_waiting(&self.backups_root(), name, System::FINISH_WAIT).map_err(|e| e.message)?;
        db::rekey::rekey_files_with(&d, &self.master, None).map_err(|e| e.message)?;
        Ok(())
    }

    /// Phase 2 of one database: every value sealed again under the new root (begun when the swap marked it owed, gone on from its cursor),
    /// then `key.rekeyed` in the system audit.
    fn theft_phase2(&self, name: &str, actor: &str, client: &str) -> Result<(), String> {
        let d = self.open_database(name)?.ok_or_else(|| format!("there is no database {}", name))?;
        db::rekey::finish_phase2(&d, &mut |_| {}).map_err(|e| e.message)?;
        let (_, dk, fr) = d.generations();
        let note = Note::new("key.rekeyed", format!("{} was rekeyed: database key generation {}, field root generation {}", name, dk, fr)).s("db", name).n("db_key_generation", dk as u64).n("field_root_generation", fr as u64);
        self.audit_note(actor, client, Action::KeyEvent, Outcome::Success, name, &note)
    }

    /// The verification (s15, finish step 1): every database is on generations above where it began and owes nothing, and no system row is
    /// under an older key.  Err names the remainder; the finish waits.
    fn theft_verify(&self, r: &Rotation) -> Result<(), String> {
        // the finish's scan (s9 "Interruption", N31): EVERY key file outside `backups/` - a database made while the rotation ran, a prepared copy,
        // a `before-restore-*` folder - names the new master key, whatever the record's list says
        if let Some(k) = crate::rotation::scan_key_files(&self.dir).iter().find(|k| !k.v1 && !k.id().eq_ignore_ascii_case(&r.key_id)) {
            return Err(format!("{} is still sealed under the master key of before the theft (id {})", k.path.display(), k.id()));
        }
        for name in &r.databases {
            let (phase, _, _) = self.after_theft_phase(r, name);
            if phase != "done" && phase != "current" {
                return Err(format!("{} is not finished (it is at {})", name, phase));
            }
            if phase == "current" && name != crate::SYSTEM_NAME && db::Paths::of(&self.dir.join(name)).data.exists() {
                return Err(format!("{} is not under the new master key", name));
            }
            let (_, dk, fr) = self.generations_of(name);
            let (sdk, sfr) = r.starts.iter().find(|s| &s.0 == name).map_or((0, 0), |s| (s.1, s.2));
            if db::Paths::of(&self.dir.join(name)).data.exists() && (dk <= sdk || fr <= sfr) {
                return Err(format!("{} still holds its database key or field root of before the theft", name));
            }
        }
        let (t, a) = self.system_rows_below_current();
        if t + a > 0 {
            return Err(format!("{} second factor(s) and {} provider key(s) are still sealed under an older system key", t, a));
        }
        Ok(())
    }

    /// The `removing` state: `.key.prev` of every key file goes, the old kit is VOID, the lock is the new kit's, the older token key goes when
    /// nothing names it.  (The old master left the machine at step 5.)
    fn theft_remove_old(&self, r: &Rotation, actor: &str, client: &str) -> Result<(), String> {
        for k in crate::rotation::scan_key_files(&self.dir).iter().filter(|k| !k.v1) {
            keyfile::drop_prev(&db::Paths::of(&k.base()));
        }
        self.recovery_void_others("after_theft", actor, client)?;
        self.recovery_lock_current()?;
        self.drop_unused_kept_token_keys()?;
        // a restore's "owed" marker is answered by this rotation
        let mut b = store::Batch::new();
        b.delete(ks::ACTION_CONFIRMATIONS, OWED_KEY.as_bytes());
        self.db.commit(b, &[]).map_err(|e| format!("system database: {}", e))?;
        let _ = r;
        Ok(())
    }
}

/// The archives a rekey closed (`NAME.wal-archive.G`, G below the generation in use): under a database key that was changed.
pub fn closed_archives(live: &db::Database) -> usize {
    let paths = live.paths();
    let (Some(dir), Some(base)) = (paths.archive.parent(), paths.archive.file_name().map(|n| n.to_string_lossy().into_owned())) else { return 0 };
    let dir = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
    std::fs::read_dir(dir).map(|rd| rd.flatten().filter(|e| e.file_name().to_string_lossy().strip_prefix(&format!("{}.", base)).and_then(|g| g.parse::<u32>().ok()).is_some_and(|g| g < live.generations().1)).count()).unwrap_or(0)
}
