// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Off-site copies (backups stage 6; `cleanroom/shared/backup-stage6-names.md` rows 56-114 and 124-128): the system database keeps
//! (a) one record per folder made ready by `tfmd backup offsite init` (`{folder, id, made_at, made_by}`: the setting accepts a folder
//! only when its marker's id is a record's), (b) the LEDGER - one record `{db, stamp, SHA-256 of MANIFEST}` per copy made, which is the
//! only thing retention, `present` and `offsite verify` trust (anything else in the folder is `foreign`: never counted, removed or
//! drilled), (c) the last run and the per-database failure and damage entries.  The copying itself is `db::backup::offsite`.

use crate::jx::{self, Get};
use crate::system::{Note, System};
use db::backup::list::{self, State};
use db::backup::offsite as far;
use db::backup::prune::{self, Rule};
use db::backup::names;
use journal::audit::{Action, Outcome};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use store::{ks, Reader};
use text::json::{self, Json};

const FOLDER_PREFIX: &str = "offsite-folder/";
const COPY_PREFIX: &str = "offsite-copy/";
const LAST_KEY: &str = "offsite-last";
const FAILED_PREFIX: &str = "offsite-failed/";
const DAMAGED_PREFIX: &str = "offsite-damaged/";
/// tmpfs, ramfs and overlayfs: a file system on another device that is still no other disk (row 126).
const NOT_A_DISK: [i64; 3] = [0x0102_1994, 0x8584_58f6, 0x794c_7630];

fn health(code: &str, detail: String, remedy: &str) -> Json {
    jx::obj(vec![("code", jx::s(code)), ("detail", jx::s(&detail)), ("remedy", jx::s(remedy))])
}

/// What a run of `offsite now` for one database did.
struct DbRun {
    items: Vec<Json>,
    failed: bool,
}

impl System {
    fn offsite_get(&self, key: &str) -> Option<Json> {
        let v = self.database().store().get(ks::ACTION_CONFIRMATIONS, key.as_bytes()).ok().flatten()?;
        json::parse(std::str::from_utf8(&v).ok()?).ok()
    }

    fn offsite_put(&self, key: &str, v: &Json, entries: &[journal::audit::Entry]) -> Result<(), String> {
        let mut b = store::Batch::new();
        b.put(ks::ACTION_CONFIRMATIONS, key.as_bytes(), v.to_text().as_bytes());
        self.database().commit(b, entries).map_err(|e| format!("system database: {}", e))
    }

    fn offsite_del(&self, key: &str) {
        let mut b = store::Batch::new();
        b.delete(ks::ACTION_CONFIRMATIONS, key.as_bytes());
        let _ = self.database().commit(b, &[]);
    }

    fn offsite_scan(&self, prefix: &str) -> Vec<Json> {
        let end = store::prefix_end(prefix.as_bytes());
        let rows = self.database().store().range(ks::ACTION_CONFIRMATIONS, Some(prefix.as_bytes()), end.as_deref(), store::Direction::Forward, None).unwrap_or_default();
        rows.into_iter().filter_map(|(_, v)| json::parse(std::str::from_utf8(&v).ok()?).ok()).collect()
    }

    /// The off-site folder when the setting is on.
    pub fn offsite_folder(&self) -> Option<PathBuf> {
        let o = self.system_overrides().unwrap_or_default();
        let v = o.value(settings::find("backup_offsite_folder").expect("in the registry"));
        v.as_text().filter(|t| !t.is_empty()).map(PathBuf::from)
    }

    fn offsite_note(&self, actor: &str, client: &str, ok: bool, subject: &str, note: Note) {
        let _ = self.audit_note(actor, client, Action::KeyEvent, if ok { Outcome::Success } else { Outcome::Failed }, subject, &note);
    }

    /// `tfmd backup offsite init` made `folder` ready: the record that the setting checks the marker against, and one audit entry.
    pub fn offsite_init_record(&self, folder: &str, id: &str, unit: bool, actor: &str, client: &str) -> Result<(), String> {
        let rec = jx::obj(vec![("folder", jx::s(folder)), ("id", jx::s(id)), ("made_at", jx::s(&names::iso(names::ms_now()))), ("made_by", jx::s(actor))]);
        let note = Note::new("backup.offsite_init", format!("the folder {} was made ready for off-site copies", folder)).s("folder", folder).s("id", id).b("unit", unit);
        let e = System::event_entry(actor, client, Action::KeyEvent, Outcome::Success, "system", &note.to_json().to_text());
        self.offsite_put(&format!("{}{}", FOLDER_PREFIX, id), &rec, &[e])
    }

    fn offsite_record_of(&self, folder: &Path) -> Option<String> {
        let real = std::fs::canonicalize(folder).ok()?;
        self.offsite_scan(FOLDER_PREFIX).into_iter().find(|r| r.str("folder").map(Path::new) == Some(real.as_path())).and_then(|r| r.str("id").map(str::to_string))
    }

    /// The folder is mounted: its marker is a real file of the two lines and its id is the record of THIS installation's `init` (a marker
    /// copied from another installation's folder is "not mounted" here).
    pub fn offsite_mounted(&self, folder: &Path) -> Result<(), String> {
        let id = far::read_marker(folder)?;
        match self.offsite_record_of(folder) {
            Some(r) if r == id => Ok(()),
            _ => Err(format!("the off-site folder {} is not mounted (its marker is not the one `tfmd backup offsite init` made for it here)", folder.display())),
        }
    }

    /// The setting `backup_offsite_folder` is given `value`: absolute, a folder, with this installation's marker, and the kit gate open
    /// (the `kit` health entry does not stand).  Empty (off) is always accepted.
    pub fn offsite_check_setting(&self, value: &str) -> Result<(), String> {
        if value.is_empty() {
            return Ok(());
        }
        let p = Path::new(value);
        if !p.is_absolute() {
            return Err(format!("backup_offsite_folder is the full path of a folder (it starts with /): {} is not", value));
        }
        let md = std::fs::metadata(p).map_err(|e| format!("backup_offsite_folder: {} cannot be used: {}", value, db::master::reason(&e)))?;
        if !md.is_dir() {
            return Err(format!("backup_offsite_folder: {} is not a folder", value));
        }
        self.offsite_mounted(p).map_err(|m| format!("backup_offsite_folder: {}. Make it ready with `tfmd backup offsite init {}`", m, value))?;
        if self.kit_health(names::ms_now()).iter().any(|h| h.str("code") == Some("kit")) {
            return Err("backup_offsite_folder is refused while the recovery key is not proven kept: copies that leave the machine are of no use on a new machine without it. Make the kit and prove it: `tfmd backup kit --out FILE`, then `tfmd backup kit --verify --mark-kept` (the tighter side is no off-site copy until then)".to_string());
        }
        Ok(())
    }

    fn offsite_ledger(&self, db: &str, stamp: &str) -> Option<Json> {
        self.offsite_get(&format!("{}{}/{}", COPY_PREFIX, db, stamp))
    }

    fn offsite_ledger_of(&self, db: &str) -> Vec<Json> {
        self.offsite_scan(&format!("{}{}/", COPY_PREFIX, db))
    }

    /// True when the far copy `folder/db/stamp` is one the ledger vouches for: a ledger entry whose manifest hash is the folder's MANIFEST's.
    fn offsite_trusted(&self, folder: &Path, db: &str, stamp: &str) -> bool {
        match (self.offsite_ledger(db, stamp), far::manifest_sha(&folder.join(db).join(stamp))) {
            (Some(l), Some(h)) => l.str("manifest_sha") == Some(h.as_str()),
            _ => false,
        }
    }

    /// The drill's off-site source (row 93): the far copy of the newest verified local backup of `db`, when the setting is on, the folder is
    /// mounted and the ledger vouches for that copy; None otherwise (the drill then reads the local backup, as when the folder is absent).
    pub(crate) fn offsite_drill_source(&self, db: &str) -> Option<PathBuf> {
        let folder = self.offsite_folder()?;
        self.offsite_mounted(&folder).ok()?;
        let newest = list::newest_verified(&self.backups_root(), db, Some(&self.master))?;
        self.offsite_trusted(&folder, db, &newest.stamp).then(|| folder.join(db).join(&newest.stamp))
    }

    fn offsite_set_last(&self, ok: bool) {
        let _ = self.offsite_put(LAST_KEY, &jx::obj(vec![("at", jx::s(&names::iso(names::ms_now()))), ("state", jx::s(if ok { "ok" } else { "failed" }))]), &[]);
    }

    fn offsite_not_mounted(&self, folder: &Path, why: &str, actor: &str, client: &str) {
        let note = Note::new("backup.offsite_missing", format!("the off-site folder {} is not mounted: nothing was written", folder.display())).s("folder", &folder.display().to_string()).s("reason", why);
        self.offsite_note(actor, client, false, "system", note);
        self.offsite_set_last(false);
    }

    fn free_hook() -> Option<u64> {
        std::env::var(db::backup::FREE_BYTES_ENV).ok().and_then(|v| v.trim().parse::<u64>().ok())
    }

    /// Copies every verified local backup of `db` that is not yet in the folder (newest first), under the database's one lock.
    fn offsite_copy_db(&self, folder: &Path, db: &str, actor: &str, client: &str) -> DbRun {
        let mut run = DbRun { items: Vec::new(), failed: false };
        let root = self.backups_root();
        let item = |stamp: &str, state: &str, bytes: u64, detail: Option<&str>| {
            jx::obj(vec![("db", jx::s(db)), ("stamp", jx::s(stamp)), ("state", jx::s(state)), ("bytes", jx::n(bytes)), ("at", jx::s(&names::iso(names::ms_now()))), ("detail", detail.map_or(Json::Null, jx::s))])
        };
        let _lock = match db::backup::lock(&root, db) {
            Ok(l) => l,
            Err(e) => {
                run.failed = true;
                let why = e.message.clone();
                self.offsite_put(&format!("{}{}", FAILED_PREFIX, db), &jx::obj(vec![("detail", jx::s(&why))]), &[]).ok();
                run.items.push(item("", "failed", 0, Some(&why)));
                return run;
            }
        };
        let entries: Vec<_> = list::of_database(&root, db, Some(&self.master)).into_iter().filter(|e| e.state == State::Verified && !e.abandoned).collect();
        for e in &entries {
            if self.offsite_trusted(folder, db, &e.stamp) {
                continue;
            }
            // the backup being read is marked, so prune never removes it (stage 4 row 60); the mark goes however the copy ends
            let mark = db::backup::db_dir(&root, db).join(format!("{}{}", e.stamp, db::backup::drill::USING_SUFFIX));
            let _ = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&mark);
            let copied = far::copy_backup(folder, e, Self::free_hook());
            let _ = std::fs::remove_file(&mark);
            match copied {
                Ok(c) => {
                    let (bytes, sha) = match &c {
                        Some(c) => (c.bytes, c.manifest_sha.clone()),
                        None => (0, far::manifest_sha(&folder.join(db).join(&e.stamp)).unwrap_or_default()),
                    };
                    let rec = jx::obj(vec![("db", jx::s(db)), ("stamp", jx::s(&e.stamp)), ("manifest_sha", jx::s(&sha)), ("bytes", jx::n(bytes)), ("at", jx::s(&names::iso(names::ms_now())))]);
                    let note = Note::new("backup.offsite_copied", format!("the backup {} of {} was copied to {}", e.stamp, db, folder.display())).s("db", db).s("stamp", &e.stamp).s("folder", &folder.display().to_string()).n("bytes", bytes);
                    let entry = System::event_entry(actor, client, Action::KeyEvent, Outcome::Success, db, &note.to_json().to_text());
                    if let Err(m) = self.offsite_put(&format!("{}{}/{}", COPY_PREFIX, db, e.stamp), &rec, &[entry]) {
                        run.failed = true;
                        run.items.push(item(&e.stamp, "failed", 0, Some(&m)));
                        continue;
                    }
                    if c.is_some() {
                        run.items.push(item(&e.stamp, "copied", bytes, None));
                    }
                }
                Err(why) => {
                    run.failed = true;
                    let note = Note::new("backup.offsite_failed", format!("the copy of the backup {} of {} to {} failed: {}", e.stamp, db, folder.display(), why)).s("db", db).s("stamp", &e.stamp).s("folder", &folder.display().to_string()).s("detail", &why);
                    self.offsite_note(actor, client, false, db, note);
                    run.items.push(item(&e.stamp, "failed", 0, Some(&why)));
                }
            }
        }
        if run.failed {
            let why = run.items.iter().find(|i| i.str("state") == Some("failed")).and_then(|i| i.str("detail")).unwrap_or("").to_string();
            let _ = self.offsite_put(&format!("{}{}", FAILED_PREFIX, db), &jx::obj(vec![("detail", jx::s(&why))]), &[]);
        } else {
            self.offsite_del(&format!("{}{}", FAILED_PREFIX, db));
            self.offsite_retention(folder, db, actor, client);
        }
        run
    }

    /// The local rule on the authenticated copies of `db` in the folder, after tonight's copy is there; never while `drill_failed` stands.
    fn offsite_retention(&self, folder: &Path, db: &str, actor: &str, client: &str) {
        if self.drill_hold(db) {
            return;
        }
        let s = self.backup_settings();
        let all = list::of_database(folder, db, Some(&self.master));
        let mine: Vec<_> = all.into_iter().filter(|e| e.state == State::Verified && self.offsite_trusted(folder, db, &e.stamp)).collect();
        let plan = prune::plan(&mine, &Rule { keep_days: s.keep_days, keep_min: s.keep_min }, names::ms_now(), &|_| false);
        for r in plan.remove {
            if far::remove_stamp(folder, db, &r.stamp).is_ok() {
                self.offsite_del(&format!("{}{}/{}", COPY_PREFIX, db, r.stamp));
                let note = Note::new("backup.offsite_pruned", format!("the off-site copy {} of {} was removed: {}", r.stamp, db, r.reason)).s("db", db).s("stamp", &r.stamp).s("reason", &r.reason);
                self.offsite_note(actor, client, true, db, note);
            }
        }
    }

    /// Why `backup prune --retired` may not remove the retired backups of `db` (row 17): the off-site setting is on and there is no
    /// off-site copy of a verified backup under the current keys that the ledger vouches for (or the folder cannot be looked at).  None:
    /// the setting is off, or that copy exists.
    pub(crate) fn offsite_retire_block(&self, db: &str, live: &db::Database) -> Option<String> {
        let folder = self.offsite_folder()?;
        if let Err(m) = self.offsite_mounted(&folder) {
            return Some(format!("the off-site folder cannot be looked at, so no off-site copy of a backup under the current keys can be shown ({})", m));
        }
        let stands = list::of_database(&folder, db, Some(&self.master)).iter().any(|e| e.state == State::Verified && prune::is_current(live, e) && self.offsite_trusted(&folder, db, &e.stamp));
        if stands {
            None
        } else {
            Some(format!("no off-site copy of a verified backup of {} under its current keys exists yet: make one with `tfmd backup offsite now {}`", db, db))
        }
    }

    /// The off-site half of `backup prune --retired`: the copies in the folder that the ledger vouches for and that are retired (an old
    /// kit's, or under another database key than the live one) are removed, their ledger records with them, one audit entry each, as the
    /// retention rule does for its own removals.  The caller has made sure a current copy stands in for them.  `dry_run` names and removes nothing.
    pub(crate) fn offsite_prune_retired(&self, db: &str, live: &db::Database, dry_run: bool, actor: &str, client: &str) -> Vec<prune::Removal> {
        let mut removed = Vec::new();
        let Some(folder) = self.offsite_folder() else { return removed };
        if self.offsite_mounted(&folder).is_err() {
            return removed;
        }
        for e in list::of_database(&folder, db, Some(&self.master)) {
            if !prune::is_retired(live, &e) || !self.offsite_trusted(&folder, db, &e.stamp) {
                continue;
            }
            let reason = "an off-site copy of a backup of a retired key generation".to_string();
            if !dry_run {
                if far::remove_stamp(&folder, db, &e.stamp).is_err() {
                    continue;
                }
                self.offsite_del(&format!("{}{}/{}", COPY_PREFIX, db, e.stamp));
                let note = Note::new("backup.offsite_pruned", format!("the off-site copy {} of {} was removed: {}", e.stamp, db, reason)).s("db", db).s("stamp", &e.stamp).s("reason", &reason);
                self.offsite_note(actor, client, true, db, note);
            }
            removed.push(prune::Removal { stamp: e.stamp.clone(), folder: format!("off-site {}", e.stamp), reason });
        }
        removed
    }

    /// `backup now` and the nightly run: copy `db`'s backups off-site in the same run.  None while the setting is off; else Ok, or the
    /// reason the copy failed (the local backup stands either way).
    pub fn offsite_after_backup(&self, db: &str, actor: &str, client: &str) -> Option<Result<(), String>> {
        let folder = self.offsite_folder()?;
        if let Err(m) = self.offsite_mounted(&folder) {
            self.offsite_not_mounted(&folder, &m, actor, client);
            return Some(Err(m));
        }
        let run = self.offsite_copy_db(&folder, db, actor, client);
        self.offsite_set_last(!run.failed);
        Some(if run.failed { Err(run.items.iter().find(|i| i.str("state") == Some("failed")).and_then(|i| i.str("detail")).unwrap_or("the copy failed").to_string()) } else { Ok(()) })
    }

    /// `backup offsite now [DB...]`: `{items, next}`, and whether any copy failed.  `Err((status, sentence))`: the setting is off or the
    /// folder is not mounted (exit 1).
    pub fn offsite_now(&self, only: &[String], actor: &str, client: &str) -> Result<(Json, bool), (i32, String)> {
        let folder = self.offsite_folder().ok_or((1, "off-site copies are off: set backup_offsite_folder to a folder made ready by `tfmd backup offsite init` (`tfmd settings set backup_offsite_folder FOLDER`)".to_string()))?;
        if let Err(m) = self.offsite_mounted(&folder) {
            self.offsite_not_mounted(&folder, &m, actor, client);
            return Err((1, m));
        }
        let mut dbs: Vec<String> = list::databases(&self.backups_root());
        if !only.is_empty() {
            dbs.retain(|d| only.contains(d));
        }
        let (mut items, mut failed) = (Vec::new(), false);
        for d in &dbs {
            let r = self.offsite_copy_db(&folder, d, actor, client);
            failed |= r.failed;
            items.extend(r.items);
        }
        self.offsite_set_last(!failed);
        Ok((jx::obj(vec![("items", Json::Arr(items)), ("next", Json::Null)]), failed))
    }

    /// `backup offsite verify [DB...]`: re-checks every copy in the folder (it only reads, and records what it found).  `Err((2, ..))`
    /// when the folder is not mounted (it could not be checked).
    pub fn offsite_verify(&self, only: &[String], actor: &str, client: &str) -> Result<(Json, bool), (i32, String)> {
        let folder = self.offsite_folder().ok_or((1, "off-site copies are off: set backup_offsite_folder first (`tfmd settings set backup_offsite_folder FOLDER`)".to_string()))?;
        if let Err(m) = self.offsite_mounted(&folder) {
            self.offsite_not_mounted(&folder, &m, actor, client);
            return Err((2, m));
        }
        let mut dbs = far::databases_in(&folder);
        for l in self.offsite_scan(COPY_PREFIX) {
            if let Some(d) = l.str("db") {
                if !dbs.iter().any(|x| x == d) {
                    dbs.push(d.to_string());
                }
            }
        }
        dbs.sort();
        if !only.is_empty() {
            dbs.retain(|d| only.contains(d));
        }
        let (mut items, mut damaged, mut foreign, mut rechecked) = (Vec::new(), Vec::<String>::new(), 0u64, 0u64);
        for d in &dbs {
            let mut bad: Vec<String> = Vec::new();
            let mut stamps = far::stamps_in(&folder, d);
            let ledger = self.offsite_ledger_of(d);
            for l in &ledger {
                if let Some(s) = l.str("stamp") {
                    if !stamps.iter().any(|x| x == s) {
                        stamps.push(s.to_string());
                    }
                }
            }
            stamps.sort();
            for s in &stamps {
                let dir = folder.join(d).join(s);
                // a copy under a retired master generation is `needs kit G`, never `foreign` (row 125): rotation's after-theft
                // checklist must be able to see and remove it
                // (K21: judged by the kit that made the copy, not by the master generation: a routine rotation keeps the kit)
                let current_kit = self.kit_current_id();
                let retired = std::fs::read_to_string(dir.join(db::backup::MANIFEST_FILE)).ok().and_then(|t| db::backup::manifest::parse(&t).ok()).map(|r| r.manifest).and_then(|m| match &m.recovery {
                    Some(r) => (!current_kit.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(&r.kit_id)) && (self.offsite_ledger(d, s).is_some() || m.master_gen != self.database().key_file().master_gen)).then_some(r.kit_no),
                    None => (m.master_gen != self.database().key_file().master_gen).then_some(m.master_gen),
                });
                let needs = retired.map(|g| format!("needs kit {}", g));
                let (state, detail) = if let Some(w) = &needs {
                    (w.as_str(), Some(format!("made under master key generation {}: only its kit opens it; it is never counted and not damage", retired.unwrap_or(0))))
                } else if !self.offsite_trusted(&folder, d, s) {
                    if self.offsite_ledger(d, s).is_some() && !dir.exists() {
                        ("damaged", Some("the copy is not in the folder".to_string()))
                    } else if self.offsite_ledger(d, s).is_some() {
                        ("damaged", Some("its MANIFEST is not the one that was copied".to_string()))
                    } else {
                        foreign += 1;
                        ("foreign", Some("not a copy this installation made: left alone".to_string()))
                    }
                } else {
                    rechecked += 1;
                    match far::check_copy(&dir) {
                        Ok(()) => ("ok", None),
                        Err(why) => ("damaged", Some(why)),
                    }
                };
                if state == "damaged" {
                    bad.push(s.clone());
                    damaged.push(format!("{}/{}", d, s));
                }
                items.push(jx::obj(vec![("db", jx::s(d)), ("stamp", jx::s(s)), ("state", jx::s(state)), ("detail", detail.as_deref().map_or(Json::Null, jx::s))]));
            }
            if bad.is_empty() {
                self.offsite_del(&format!("{}{}", DAMAGED_PREFIX, d));
            } else {
                let _ = self.offsite_put(&format!("{}{}", DAMAGED_PREFIX, d), &jx::obj(vec![("detail", jx::s(&format!("the off-site copies {} of {} do not check", bad.join(", "), d)))]), &[]);
            }
        }
        let note = Note::new("backup.offsite_verified", format!("{} off-site copies were re-checked, {} damaged, {} foreign", rechecked, damaged.len(), foreign)).n("rechecked", rechecked).list("damaged", &damaged).n("foreign", foreign);
        self.offsite_note(actor, client, damaged.is_empty(), "system", note);
        Ok((jx::obj(vec![("items", Json::Arr(items)), ("next", Json::Null)]), !damaged.is_empty()))
    }

    // ---- status ------------------------------------------------------------------------------------------------------------

    /// The device of `path` differs from the data's AND is a disk of its own (not tmpfs, ramfs or overlay).
    fn on_another_disk(&self, path: &Path) -> bool {
        let (Ok(a), Ok(b)) = (std::fs::metadata(path), std::fs::metadata(&self.dir)) else { return false };
        a.dev() != b.dev() && !oslayer::fs_type(path).is_some_and(|t| NOT_A_DISK.contains(&t))
    }

    /// `schedule.offsite`: `{enabled, folder}`.
    pub fn offsite_schedule_json(&self) -> Json {
        let f = self.offsite_folder();
        jx::obj(vec![("enabled", jx::b(f.is_some())), ("folder", f.map_or(Json::Null, |p| jx::s(&p.display().to_string())))])
    }

    /// The status' top-level `offsite`: null while off.
    pub fn offsite_status_json(&self) -> Json {
        let Some(f) = self.offsite_folder() else { return Json::Null };
        let last = self.offsite_get(LAST_KEY);
        jx::obj(vec![
            ("folder", jx::s(&f.display().to_string())),
            ("mounted", jx::b(self.offsite_mounted(&f).is_ok())),
            ("same_disk", jx::b(!self.on_another_disk(&f))),
            ("last_at", last.as_ref().and_then(|l| l.str("at")).map_or(Json::Null, jx::s)),
            ("last_state", last.as_ref().and_then(|l| l.str("state")).map_or(Json::Null, jx::s)),
        ])
    }

    /// A database item's `offsite`: null while off, else `{copies, newest, newest_at}` of what the ledger vouches for.
    pub fn offsite_db_json(&self, db: &str) -> Json {
        let Some(f) = self.offsite_folder() else { return Json::Null };
        let mut stamps: Vec<String> = self.offsite_ledger_of(db).iter().filter_map(|l| l.str("stamp").map(str::to_string)).filter(|s| f.join(db).join(s).is_dir()).collect();
        stamps.sort();
        let newest = stamps.last().cloned();
        jx::obj(vec![
            ("copies", jx::n(stamps.len() as u64)),
            ("newest", newest.as_deref().map_or(Json::Null, jx::s)),
            ("newest_at", newest.as_deref().and_then(names::secs_of_stamp).map_or(Json::Null, |s| jx::s(&names::iso(s.max(0) as u64 * 1000)))),
        ])
    }

    /// Installation-wide entries: `same_disk` (from the first status) and `offsite_missing` (the folder is not mounted).
    pub(crate) fn offsite_health_global(&self) -> Vec<Json> {
        let mut g = Vec::new();
        let remedy = "put the copies on another disk or a mounted share: `tfmd backup offsite init FOLDER` there (as root), then `tfmd settings set backup_offsite_folder FOLDER`";
        match self.offsite_folder() {
            None => {
                let root = self.backups_root();
                let _ = std::fs::create_dir_all(&root);
                if !self.on_another_disk(&root) {
                    g.push(health("same_disk", "backups are kept on the same disk as the data".to_string(), remedy));
                }
            }
            Some(f) => {
                if !self.on_another_disk(&f) {
                    g.push(health("same_disk", "the off-site folder is on the same disk as the data".to_string(), remedy));
                }
                if let Err(m) = self.offsite_mounted(&f) {
                    g.push(health("offsite_missing", format!("{}: nothing is written until it is", m), "mount the disk, then `tfmd backup offsite now`"));
                }
            }
        }
        g
    }

    /// Per-database entries: the last off-site copy of it failed; an `offsite verify` found damaged copies.
    pub(crate) fn offsite_health_db(&self, db: &str) -> Vec<Json> {
        let mut h = Vec::new();
        if self.offsite_folder().is_none() {
            return h;
        }
        if let Some(r) = self.offsite_get(&format!("{}{}", FAILED_PREFIX, db)) {
            h.push(health("offsite_copy_failed", format!("the last off-site copy of {} did not work: {}", db, r.str("detail").unwrap_or("")), "fix the cause, then `tfmd backup offsite now`"));
        }
        if let Some(r) = self.offsite_get(&format!("{}{}", DAMAGED_PREFIX, db)) {
            h.push(health("offsite_damaged", r.str("detail").unwrap_or("an off-site copy does not check").to_string(), "make a new copy: `tfmd backup now` then `tfmd backup offsite now`; `tfmd backup offsite verify` clears this once every copy checks"));
        }
        h
    }
}
