// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The recovery kit as the system records it (backups stage 5 as changed by `cleanroom/shared/recovery-k2-names.md`, rows K11-K21).
//!
//! The system database holds, in the small-records keyspace `ACTION_CONFIRMATIONS` (every fixed keyspace number is taken, and a new
//! kind of fixed keyspace would move the files):
//! - `recovery/current` - the id of the kit in use;
//! - `recovery/KITID` - the kit's public numbers (its salt, passes and memory) and the recovery SECRET and its K, SEALED under the
//!   system database's `kit-wrap` purpose key.  Never in clear, never sent over the administration socket: the command that prints the
//!   kit receives the sealed bytes and opens them in its own process, where it holds the master key;
//! - `kit/KITID` - the kit's state: when it was made and last made, and when and how it was proven kept (bound to the kit id, so a
//!   routine rotation keeps it).
//!
//! It also makes the LOCK (`db::recovery`) every backup's manifest carries and writes `DATA/recovery.lock` (0600, new file, fsynced,
//! renamed).  The secret itself is never here in clear for longer than one call.
//!
//! `--mark-kept` is proven by a one-time nonce: the server hands out a fresh one (single use, about 60 seconds), the command answers with
//! `db::recovery::proof` made under the K derived from the TYPED secret, and the server checks it with the stored K.

use crate::jx::{self, Get};
use crate::system::{Note, System};
use crypto::SecretKey;
use db::backup::list::{self, State};
use db::backup::names;
use db::recovery::{self, Member, Params, Secret};
use journal::audit::{Action, Outcome};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::time::{SystemTime, UNIX_EPOCH};
use store::ks;
use store::Reader;
use text::json::{self, Json};

/// The nonces waiting, with when each was made: of this PROCESS (the running server holds them across requests; the command line, run
/// without a server, makes and checks its nonce in the one process too).
static NONCES: std::sync::Mutex<Vec<(Vec<u8>, u64)>> = std::sync::Mutex::new(Vec::new());
/// One secret is made at a time in a process (two backups at once must not each make one).
static MAKING: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// How long a nonce lives.
const NONCE_MS: u64 = 60_000;
/// How many nonces wait at once (a flood of requests cannot grow the list).
const NONCES_MAX: usize = 16;
/// The yearly entry: 365 days after the kit was proven kept.
pub const YEARLY_MS: u64 = 365 * 24 * 3600 * 1000;
/// The state record's key prefix.
const PREFIX: &str = "kit/";
/// The secret record's key prefix, and the pointer to the kit in use.
const RECOVERY_PREFIX: &str = "recovery/";
const CURRENT_KEY: &str = "recovery/current";
/// The lock's file in the data directory (K12).
pub const LOCK_FILE: &str = "recovery.lock";

/// Section 13 item 12: whom a file made in `dir` must belong to - the directory's owner and group, when `euid` is root and the directory
/// belongs to someone else (the installed form: user `wmv`).  None otherwise.
pub fn owner_to_give(dir: &std::path::Path, euid: Option<u32>) -> Option<(u32, u32)> {
    use std::os::unix::fs::MetadataExt;
    if euid != Some(0) {
        return None;
    }
    let m = std::fs::metadata(dir).ok()?;
    (m.uid() != 0).then(|| (m.uid(), m.gid()))
}

/// One kit's state: its id and number, when it was first and last made, and when and by whom it was proven kept.  A later making never
/// resets `kept`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KitRecord {
    pub kit_id: String,
    pub kit_no: u32,
    pub made_ms: u64,
    pub last_made_ms: u64,
    pub kits_made: u64,
    pub kept_ms: Option<u64>,
    pub kept_by: Option<String>,
    /// How it was proven kept: `paper` (the key typed from the paper) or `sealed_file` (a sealed kit file opened with its passphrase).
    pub kept_via: Option<String>,
}

impl KitRecord {
    fn to_json(&self) -> Json {
        jx::obj(vec![
            ("kind", jx::s("kit/2")),
            ("kit_id", jx::s(&self.kit_id)),
            ("kit_no", jx::n(self.kit_no as u64)),
            ("made_at", jx::s(&names::iso(self.made_ms))),
            ("made_ms", jx::n(self.made_ms)),
            ("last_made_at", jx::s(&names::iso(self.last_made_ms))),
            ("last_made_ms", jx::n(self.last_made_ms)),
            ("kits_made", jx::n(self.kits_made)),
            ("kept_at", self.kept_ms.map_or(Json::Null, |m| jx::s(&names::iso(m)))),
            ("kept_ms", self.kept_ms.map_or(Json::Null, jx::n)),
            ("kept_by", self.kept_by.as_deref().map_or(Json::Null, jx::s)),
            ("kept_via", self.kept_via.as_deref().map_or(Json::Null, jx::s)),
        ])
    }

    fn from_json(j: &Json) -> Option<KitRecord> {
        if j.str("kind") != Some("kit/2") {
            return None;
        }
        Some(KitRecord {
            kit_id: j.str("kit_id")?.to_string(),
            kit_no: j.num("kit_no")? as u32,
            made_ms: j.num("made_ms")?,
            last_made_ms: j.num("last_made_ms")?,
            kits_made: j.num("kits_made")?,
            kept_ms: j.num("kept_ms"),
            kept_by: j.str("kept_by").map(str::to_string),
            kept_via: j.str("kept_via").map(str::to_string),
        })
    }
}

/// The recovery secret's record: its public numbers, and the secret and K sealed (empty once a new kit replaced it: the numbers stay so
/// an old paper answers `void`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryRecord {
    pub kit_id: String,
    pub kit_no: u32,
    pub params: Params,
    pub sealed: Vec<u8>,
    pub made_ms: u64,
    /// When a rotation made a NEW kit and so voided this one (`--new-kit`, K20): None while it is the kit in use.
    pub void_ms: Option<u64>,
}

impl RecoveryRecord {
    /// The record as the command line receives it (the sealed bytes base64url): never anything in clear.
    pub fn to_json(&self) -> Json {
        jx::obj(vec![
            ("kind", jx::s("recovery/1")),
            ("kit_id", jx::s(&self.kit_id)),
            ("kit_no", jx::n(self.kit_no as u64)),
            ("salt", jx::s(&crypto::to_hex(&self.params.salt))),
            ("ops", jx::n(self.params.ops as u64)),
            ("memory", jx::n(self.params.memory as u64)),
            ("sealed", if self.sealed.is_empty() { Json::Null } else { jx::s(&text::encode::base64url_encode(&self.sealed)) }),
            ("made_ms", jx::n(self.made_ms)),
            ("void_ms", self.void_ms.map_or(Json::Null, jx::n)),
        ])
    }

    pub fn from_json(j: &Json) -> Option<RecoveryRecord> {
        if j.str("kind") != Some("recovery/1") {
            return None;
        }
        let salt = hex_bytes(j.str("salt")?)?;
        Some(RecoveryRecord {
            kit_id: j.str("kit_id")?.to_ascii_uppercase(),
            kit_no: j.num("kit_no")? as u32,
            params: Params { salt: salt.try_into().ok()?, ops: j.num("ops")? as u32, memory: j.num("memory")? as u32 },
            sealed: match j.str("sealed") {
                Some(s) => text::encode::base64url_decode(s).ok()?,
                None => Vec::new(),
            },
            made_ms: j.num("made_ms")?,
            void_ms: j.num("void_ms"),
        })
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// The date of an instant, `YYYY-MM-DD`.
fn date_of(ms: u64) -> String {
    names::iso(ms)[..10].to_string()
}

fn hex_bytes(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || s.is_empty() {
        return None;
    }
    s.as_bytes().chunks(2).map(|p| Some(((p[0] as char).to_digit(16)? * 16 + (p[1] as char).to_digit(16)?) as u8)).collect()
}

impl System {
    /// The `kit-wrap` purpose key of the system database: what the secret and K are sealed under.
    fn kit_wrap_key(&self) -> SecretKey {
        self.db.crypt().purpose_key("kit-wrap")
    }

    fn read_json(&self, key: &str) -> Option<Json> {
        let v = self.db.store().get(ks::ACTION_CONFIRMATIONS, key.as_bytes()).ok().flatten()?;
        json::parse(std::str::from_utf8(&v).ok()?).ok()
    }

    /// The id of the kit in use (8 upper-case hexadecimal characters); None when no recovery secret was made yet.
    pub fn kit_current_id(&self) -> Option<String> {
        self.read_json(CURRENT_KEY).and_then(|j| j.str("kit_id").map(|s| s.to_ascii_uppercase()))
    }

    /// The recovery record of a kit id.
    pub fn recovery_record(&self, kit_id: &str) -> Option<RecoveryRecord> {
        self.read_json(&format!("{}{}", RECOVERY_PREFIX, kit_id.to_ascii_uppercase())).and_then(|j| RecoveryRecord::from_json(&j)).filter(|r| r.kit_id.eq_ignore_ascii_case(kit_id))
    }

    /// The recovery record of the kit in use.
    pub fn recovery_current(&self) -> Option<RecoveryRecord> {
        self.kit_current_id().and_then(|id| self.recovery_record(&id))
    }

    /// The secret and K of the kit in use, opened here (None when there is none, or it was removed).
    fn recovery_material(&self) -> Option<(RecoveryRecord, Secret, SecretKey)> {
        let rec = self.recovery_current()?;
        let (s, k) = recovery::unwrap_secret(&self.kit_wrap_key(), &rec.kit_id, &rec.sealed)?;
        Some((rec, s, k))
    }

    /// The secret of the kit in use, for the tests of this crate's callers (a test types it back as a person would).
    #[cfg(test)]
    pub(crate) fn recovery_test_secret(&self) -> Secret {
        self.recovery_material().expect("a recovery secret was made").1
    }

    /// The raw records of the kit in use (the sealed secret, the pointer, the kit's state): what a system swap carries into the database it
    /// swaps in, so a swapped-in system database that predates the secret still has it (every sealed backup carries a lock, K14).
    pub fn recovery_carry(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        let Some(id) = self.kit_current_id() else { return Vec::new() };
        [CURRENT_KEY.to_string(), format!("{}{}", RECOVERY_PREFIX, id), format!("{}{}", PREFIX, id)]
            .into_iter()
            .filter_map(|k| self.db.store().get(ks::ACTION_CONFIRMATIONS, k.as_bytes()).ok().flatten().map(|v| (k.into_bytes(), v)))
            .collect()
    }

    /// Puts what `recovery_carry` took into `target` when it holds no kit in use yet.
    pub fn recovery_carry_into(target: &db::Database, carry: &[(Vec<u8>, Vec<u8>)]) -> Result<(), String> {
        if carry.is_empty() || target.store().get(ks::ACTION_CONFIRMATIONS, CURRENT_KEY.as_bytes()).ok().flatten().is_some() {
            return Ok(());
        }
        let mut b = store::Batch::new();
        for (k, v) in carry {
            b.put(ks::ACTION_CONFIRMATIONS, k, v);
        }
        target.commit(b, &[]).map_err(|e| format!("system database: {}", e))
    }

    /// The kit number the next secret takes: one more than any made.
    fn recovery_next_no(&self) -> u32 {
        let end = store::prefix_end(RECOVERY_PREFIX.as_bytes());
        let rows = self.db.store().range(ks::ACTION_CONFIRMATIONS, Some(RECOVERY_PREFIX.as_bytes()), end.as_deref(), store::Direction::Forward, None).unwrap_or_default();
        rows.into_iter().filter_map(|(_, v)| json::parse(std::str::from_utf8(&v).ok()?).ok()).filter_map(|j| RecoveryRecord::from_json(&j)).map(|r| r.kit_no).max().unwrap_or(0) + 1
    }

    fn recovery_write(&self, rec: &RecoveryRecord, entries: &[journal::audit::Entry]) -> Result<(), String> {
        let mut b = store::Batch::new();
        b.put(ks::ACTION_CONFIRMATIONS, format!("{}{}", RECOVERY_PREFIX, rec.kit_id).as_bytes(), rec.to_json().to_text().as_bytes());
        b.put(ks::ACTION_CONFIRMATIONS, CURRENT_KEY.as_bytes(), jx::obj(vec![("kind", jx::s("recovery/current/1")), ("kit_id", jx::s(&rec.kit_id))]).to_text().as_bytes());
        self.db.commit(b, entries).map_err(|e| format!("system database: {}", e))
    }

    /// Makes the recovery secret when there is none (K14): 115 random bits, a fresh salt, K by Argon2id at 64 MiB, the kit id; the secret and K
    /// sealed in the system database.  Returns the record of the kit in use.  Takes a moment (the derivation) the first time only.
    pub fn recovery_ensure(&self, actor: &str, client: &str) -> Result<RecoveryRecord, String> {
        let _one = MAKING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((rec, _, _)) = self.recovery_material() {
            return Ok(rec);
        }
        let secret = Secret::generate();
        let params = Params::fresh();
        let k = recovery::derive(&secret, &params).map_err(|mib| format!("the recovery key cannot be derived here: {} MiB of memory are needed and could not be had", mib))?;
        self.recovery_adopt(&secret, &k, &params, self.recovery_next_no(), actor, client)
    }

    /// Records a secret and its K as the kit in use (a new one made here, or the typed one of an `install --restore` that found no system
    /// backup): sealed, with its numbers.
    pub fn recovery_adopt(&self, secret: &Secret, k: &SecretKey, params: &Params, kit_no: u32, actor: &str, client: &str) -> Result<RecoveryRecord, String> {
        let kit_id = recovery::kit_id_text(k);
        let rec = RecoveryRecord { kit_id: kit_id.clone(), kit_no, params: *params, sealed: recovery::wrap_secret(&self.kit_wrap_key(), &kit_id, secret, k), made_ms: now_ms(), void_ms: None };
        let note = Note::new("backup.recovery_made", format!("a recovery secret (kit id {}, kit {}) was made: it is kept sealed, and every backup now carries the lock that opens the master key with it", kit_id, kit_no)).s("kit_id", &kit_id).n("kit_no", kit_no as u64);
        self.recovery_write(&rec, &[self.kit_entry(actor, client, Outcome::Success, &note)])?;
        // a kit that is read back opens: the sealed bytes give the same secret and K
        match recovery::unwrap_secret(&self.kit_wrap_key(), &kit_id, &rec.sealed) {
            Some((s, kk)) if s.data() == secret.data() && kk.as_bytes() == k.as_bytes() => {
                db::backup::oldmaster::register(&kit_id, k);
                Ok(rec)
            }
            _ => Err("the recovery secret did not read back as written".to_string()),
        }
    }

    /// Tells the backup layer the K of the kit in use (K19: it reads an older backup through its own lock).  Called at every open.
    pub(crate) fn register_recovery_k(&self) {
        if let Some((rec, _, k)) = self.recovery_material() {
            db::backup::oldmaster::register(&rec.kit_id, &k);
        }
    }

    /// Makes a NEW recovery secret for `key rotate --new-kit` (K20) and keeps it sealed beside the kit in use WITHOUT making it the kit in
    /// use: the rotation makes it current at its finish.  A rotation that is abandoned leaves this record, whose paper may exist.
    pub fn recovery_prepare_new(&self) -> Result<RecoveryRecord, String> {
        let _one = MAKING.lock().unwrap_or_else(|e| e.into_inner());
        let secret = Secret::generate();
        let params = Params::fresh();
        let k = recovery::derive(&secret, &params).map_err(|mib| format!("the recovery key cannot be derived here: {} MiB of memory are needed and could not be had", mib))?;
        let kit_id = recovery::kit_id_text(&k);
        let rec = RecoveryRecord { kit_id: kit_id.clone(), kit_no: self.recovery_next_no(), params, sealed: recovery::wrap_secret(&self.kit_wrap_key(), &kit_id, &secret, &k), made_ms: now_ms(), void_ms: None };
        let mut b = store::Batch::new();
        b.put(ks::ACTION_CONFIRMATIONS, format!("{}{}", RECOVERY_PREFIX, rec.kit_id).as_bytes(), rec.to_json().to_text().as_bytes());
        self.db.commit(b, &[]).map_err(|e| format!("system database: {}", e))?;
        match recovery::unwrap_secret(&self.kit_wrap_key(), &kit_id, &rec.sealed) {
            Some((s, kk)) if s.data() == secret.data() && kk.as_bytes() == k.as_bytes() => Ok(rec),
            _ => Err("the new recovery secret did not read back as written".to_string()),
        }
    }

    /// A lock sealing `master` (generation `master_gen`) under the stored K, a fresh nonce, read back and compared: the seam a routine
    /// rotation uses at `wrapping` (K19).  Writes nothing.
    pub fn recovery_lock_for(&self, master: &SecretKey, master_gen: u32) -> Result<Vec<u8>, String> {
        let (rec, _, k) = self.recovery_material().ok_or("this installation has no recovery secret")?;
        let lock = recovery::make_lock(&k, &rec.params, rec.kit_no, master, master_gen);
        match recovery::open_lock(&lock, &k) {
            Ok(m) if crypto::ct_eq(m.as_bytes(), master.as_bytes()) => Ok(lock),
            _ => Err("the recovery lock did not read back as made".to_string()),
        }
    }

    /// Writes `DATA/recovery.lock`: a new file (0600), fsynced, renamed over the old.
    pub fn recovery_write_lock_file(&self, lock: &[u8]) -> Result<(), String> {
        let path = self.dir.join(LOCK_FILE);
        let tmp = self.dir.join(format!("{}.new", LOCK_FILE));
        let _ = std::fs::remove_file(&tmp);
        let io = |e: std::io::Error| format!("{}: {}", path.display(), db::master::reason(&e));
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).map_err(io)?;
        f.write_all(lock).and_then(|_| f.sync_all()).map_err(io)?;
        // section 13 item 12: made by root in an installed data directory, it belongs to the directory's owner (the service reads it)
        if let Some((uid, gid)) = owner_to_give(&self.dir, oslayer::effective_uid()) {
            oslayer::set_owner(&tmp, uid, gid).map_err(io)?;
        }
        std::fs::rename(&tmp, &path).map_err(io)?;
        if let Ok(d) = std::fs::File::open(&self.dir) {
            let _ = d.sync_all();
        }
        Ok(())
    }

    /// The lock of the kit in use for this installation's master key, as `DATA/recovery.lock` holds it: the file when it opens to this
    /// master key, else a new one (written).  None when there is no secret.
    pub fn recovery_lock_current(&self) -> Result<Option<Vec<u8>>, String> {
        let Some((rec, _, k)) = self.recovery_material() else { return Ok(None) };
        if let Ok(have) = std::fs::read(self.dir.join(LOCK_FILE)) {
            if let (Ok(m), Ok(h)) = (recovery::open_lock(&have, &k), recovery::read_lock(&have)) {
                if crypto::ct_eq(m.as_bytes(), self.master.as_bytes()) && h.kit_no == rec.kit_no && h.master_gen == self.kit_generation() {
                    return Ok(Some(have));
                }
            }
        }
        let lock = self.recovery_lock_for(&self.master, self.kit_generation())?;
        self.recovery_write_lock_file(&lock)?;
        Ok(Some(lock))
    }

    /// What a backup's manifest carries (K11).  A sealed backup always has it: the secret is made now when there is none.  An open backup
    /// has it only when a secret exists.
    pub fn recovery_member(&self, sealed: bool, actor: &str, client: &str) -> Result<Option<Member>, String> {
        if sealed {
            self.recovery_ensure(actor, client)?;
        }
        Ok(self.recovery_lock_current()?.and_then(|l| Member::of_lock(&l)))
    }

    /// "Your kit opens this backup", proven without the paper (K18): the backup's own lock opened with the stored K, its master key's
    /// fingerprint compared.  None when this installation has no stored secret or the backup has no lock.
    pub fn recovery_opens(&self, lock: Option<&Member>) -> Option<bool> {
        let (_, _, k) = self.recovery_material()?;
        let m = lock?;
        Some(recovery::open_lock(&m.lock, &k).is_ok_and(|master| crypto::ct_eq(master.as_bytes(), self.master.as_bytes())))
    }

    /// The generation of this installation's master key.
    pub fn kit_generation(&self) -> u32 {
        self.db.key_file().master_gen
    }

    /// The kit record of the kit with this id (None: no kit was made).
    pub fn kit_record(&self, kit_id: &str) -> Option<KitRecord> {
        self.read_json(&format!("{}{}", PREFIX, kit_id.to_ascii_uppercase())).and_then(|j| KitRecord::from_json(&j)).filter(|r| r.kit_id.eq_ignore_ascii_case(kit_id))
    }

    fn kit_write(&self, r: &KitRecord, entries: &[journal::audit::Entry]) -> Result<(), String> {
        let mut b = store::Batch::new();
        b.put(ks::ACTION_CONFIRMATIONS, format!("{}{}", PREFIX, r.kit_id).as_bytes(), r.to_json().to_text().as_bytes());
        self.db.commit(b, entries).map_err(|e| format!("system database: {}", e))
    }

    fn kit_entry(&self, actor: &str, client: &str, outcome: Outcome, note: &Note) -> journal::audit::Entry {
        System::event_entry(actor, client, Action::KeyEvent, outcome, names::SYSTEM, &note.to_json().to_text())
    }

    /// A kit was made (`where_` is `terminal` or `file`): the record is made or its making counted, one audit entry.  `kit_id` is what the
    /// command line computed from the secret it unsealed: it must be the kit in use.  Returns the kit id, its number and the time.
    pub fn kit_made(&self, kit_id: &str, where_: &str, actor: &str, client: &str) -> Result<(String, u32, u64), String> {
        self.kit_made_as(kit_id, where_, false, actor, client)
    }

    /// As `kit_made`, saying whether the file made is a SEALED kit file (the audit entry's `sealed`).
    pub fn kit_made_as(&self, kit_id: &str, where_: &str, sealed: bool, actor: &str, client: &str) -> Result<(String, u32, u64), String> {
        let rec = self.recovery_current().ok_or("this installation has no recovery secret: there is no kit to make")?;
        if !kit_id.eq_ignore_ascii_case(&rec.kit_id) {
            return Err(format!("the kit the command holds (id {}) is not this installation's (id {})", kit_id.to_ascii_uppercase(), rec.kit_id));
        }
        self.kit_made_for(&rec, where_, sealed, actor, client)
    }

    /// As `kit_made_as`, for the kit of `rec` whether or not it is the kit in use yet (`key rotate --new-kit` makes the new kit first).
    pub fn kit_made_for(&self, rec: &RecoveryRecord, where_: &str, sealed: bool, actor: &str, client: &str) -> Result<(String, u32, u64), String> {
        let now = now_ms();
        let state = match self.kit_record(&rec.kit_id) {
            Some(mut r) => {
                r.kits_made += 1;
                r.last_made_ms = now;
                r.kit_no = rec.kit_no;
                r
            }
            None => KitRecord { kit_id: rec.kit_id.clone(), kit_no: rec.kit_no, made_ms: now, last_made_ms: now, kits_made: 1, kept_ms: None, kept_by: None, kept_via: None },
        };
        let note = Note::new("backup.kit_made", format!("a recovery key (kit id {}, kit {}) was made and {}", rec.kit_id, rec.kit_no, if where_ == "file" { "written to a file" } else { "shown on the terminal" })).s("kit_id", &rec.kit_id).n("kit_no", rec.kit_no as u64).s("master_id", &recovery::id_of(&self.master)).s("where", where_).b("sealed", sealed);
        self.kit_write(&state, &[self.kit_entry(actor, client, Outcome::Success, &note)])?;
        Ok((rec.kit_id.clone(), rec.kit_no, now))
    }

    /// A `--verify` run: one audit entry, ok or not (`kit_id` is the typed paper's kit id, None when it could not be told).
    pub fn kit_verified(&self, typed_id: Option<&str>, ok: bool, reason: Option<&str>, marked: bool, actor: &str, client: &str) -> Result<(), String> {
        self.kit_verified_from(typed_id, ok, reason, marked, "paper", actor, client)
    }

    /// As `kit_verified`, saying where the key came from (`typed`, or `sealed_file`: a wrong passphrase leaves its trace with `reason`
    /// `passphrase`).
    #[allow(clippy::too_many_arguments)]
    pub fn kit_verified_from(&self, typed_id: Option<&str>, ok: bool, reason: Option<&str>, marked: bool, source: &str, actor: &str, client: &str) -> Result<(), String> {
        let mut note = Note::new("backup.kit_verified", if ok { "a recovery key typed back was proven to open this installation's master key" } else { "a recovery key was typed and does not open this installation's master key" });
        note.params.push(("kit_id".to_string(), typed_id.map_or(Json::Null, |i| jx::s(&i.to_ascii_uppercase()))));
        note = note.b("ok", ok);
        note.params.push(("reason".to_string(), reason.map_or(Json::Null, jx::s)));
        note = note.b("marked", marked).s("source", source);
        self.audit_note(actor, client, Action::KeyEvent, if ok { Outcome::Success } else { Outcome::Failed }, names::SYSTEM, &note)
    }

    /// `key restore` wrote the master key back to `key_file`: one audit entry (the ids, never the key).
    pub fn kit_key_restored(&self, kit_id: &str, key_file: &str, actor: &str, client: &str) -> Result<(), String> {
        self.kit_key_restored_from(kit_id, key_file, "typed", actor, client)
    }

    /// As `kit_key_restored`, saying where the key came from (`typed` or `sealed_file`).
    pub fn kit_key_restored_from(&self, kit_id: &str, key_file: &str, source: &str, actor: &str, client: &str) -> Result<(), String> {
        let note = Note::new("backup.key_restored", format!("the master key was put back in {} from the recovery key (kit id {})", key_file, kit_id.to_ascii_uppercase())).s("kit_id", &kit_id.to_ascii_uppercase()).s("key_file", key_file).s("source", source);
        self.audit_note(actor, client, Action::KeyEvent, Outcome::Success, names::SYSTEM, &note)
    }

    /// A fresh nonce for one `--mark-kept` (32 random bytes as hexadecimal), valid for about 60 seconds, once.
    pub fn kit_nonce(&self) -> String {
        let n = crypto::random_bytes(32);
        let mut list = NONCES.lock().unwrap_or_else(|e| e.into_inner());
        let now = now_ms();
        list.retain(|(_, at)| now.saturating_sub(*at) < NONCE_MS);
        if list.len() >= NONCES_MAX {
            list.remove(0);
        }
        list.push((n.clone(), now));
        crypto::to_hex(&n)
    }

    /// `--mark-kept`: the proof must be `db::recovery::proof` under the stored K, the kit's id and a nonce this server made and has not
    /// used; then (and only then) the kit is `kept`: the record and one audit entry in one commit.  Returns the time.
    pub fn kit_mark_kept(&self, nonce_hex: &str, proof_hex: &str, actor: &str, client: &str) -> Result<u64, String> {
        self.kit_mark_kept_via(nonce_hex, proof_hex, "paper", actor, client)
    }

    /// The kit level (`backup_kit_proof`): `open`, `stick` (delivered), `passphrase` or `paper`.
    pub fn kit_level(&self) -> String {
        let o = self.system_overrides().unwrap_or_default();
        o.value(settings::find("backup_kit_proof").expect("in the registry")).as_text().unwrap_or("stick").to_string()
    }

    /// As `kit_mark_kept`, saying how it was proven (`paper`, or `sealed_file` - only at the `passphrase` level, row 131-132).
    pub fn kit_mark_kept_via(&self, nonce_hex: &str, proof_hex: &str, via: &str, actor: &str, client: &str) -> Result<u64, String> {
        if via == "sealed_file" && self.kit_level() != "passphrase" {
            return Err(format!("the kit level is {} (setting backup_kit_proof): only a key typed from the paper proves the kit kept at the paper level, and a sealed file is accepted only at the passphrase level (at open and stick nothing is asked)", self.kit_level()));
        }
        let nonce = hex_bytes(nonce_hex).ok_or("the nonce is not hexadecimal")?;
        let proof = hex_bytes(proof_hex).ok_or("the proof is not hexadecimal")?;
        let now = now_ms();
        {
            let mut list = NONCES.lock().unwrap_or_else(|e| e.into_inner());
            list.retain(|(_, at)| now.saturating_sub(*at) < NONCE_MS);
            let at = list.iter().position(|(n, _)| *n == nonce).ok_or("the nonce is not one this server made, or it was used or has expired: run the command again")?;
            list.remove(at);
        }
        let (rec, _, k) = self.recovery_material().ok_or("this installation has no recovery secret: there is no kit to prove")?;
        self.kit_kept_checked(&rec, &k, &nonce, &proof, via, actor, client)
    }

    /// `--mark-kept` for the kit of `rec` (whose K is `k`) once the nonce is spent: the proof must hold; the record and one audit entry in
    /// one commit.  `key rotate --new-kit` proves its new kit this way before anything is rotated.
    pub fn kit_mark_kept_for(&self, kit_id: &str, nonce_hex: &str, proof_hex: &str, via: &str, actor: &str, client: &str) -> Result<u64, String> {
        let nonce = hex_bytes(nonce_hex).ok_or("the nonce is not hexadecimal")?;
        let proof = hex_bytes(proof_hex).ok_or("the proof is not hexadecimal")?;
        let now = now_ms();
        {
            let mut list = NONCES.lock().unwrap_or_else(|e| e.into_inner());
            list.retain(|(_, at)| now.saturating_sub(*at) < NONCE_MS);
            let at = list.iter().position(|(n, _)| *n == nonce).ok_or("the nonce is not one this server made, or it was used or has expired: run the command again")?;
            list.remove(at);
        }
        let rec = self.recovery_record(kit_id).ok_or("this installation has no such recovery secret")?;
        let (_, k) = recovery::unwrap_secret(&self.kit_wrap_key(), &rec.kit_id, &rec.sealed).ok_or("that recovery secret is no longer kept")?;
        self.kit_kept_checked(&rec, &k, &nonce, &proof, via, actor, client)
    }

    #[allow(clippy::too_many_arguments)]
    fn kit_kept_checked(&self, rec: &RecoveryRecord, k: &SecretKey, nonce: &[u8], proof: &[u8], via: &str, actor: &str, client: &str) -> Result<u64, String> {
        let now = now_ms();
        let want = recovery::proof(k, &rec.kit_id, nonce);
        if !crypto::ct_eq(&want, proof) {
            return Err("the proof does not hold: the key typed is not this installation's recovery key".to_string());
        }
        let mut state = self.kit_record(&rec.kit_id).unwrap_or(KitRecord { kit_id: rec.kit_id.clone(), kit_no: rec.kit_no, made_ms: now, last_made_ms: now, kits_made: 0, kept_ms: None, kept_by: None, kept_via: None });
        state.kept_ms = Some(now);
        state.kept_by = Some(actor.to_string());
        state.kept_via = Some(via.to_string());
        let note = Note::new("backup.kit_kept", format!("the recovery key (kit id {}, kit {}) was proven kept: {}", rec.kit_id, rec.kit_no, if via == "sealed_file" { "a sealed kit file was opened with its passphrase" } else { "it was typed back from the paper" })).s("kit_id", &rec.kit_id).n("kit_no", rec.kit_no as u64).s("master_id", &recovery::id_of(&self.master)).s("kept_via", via);
        self.kit_write(&state, &[self.kit_entry(actor, client, Outcome::Success, &note)])?;
        Ok(now)
    }

    /// K20 at a rotation's finish: the kit `new_id` becomes the kit in use and the one before it is VOID: its secret and K are removed (its
    /// public numbers stay, so an old paper is told `void`), its K is forgotten, and one audit entry `backup.kit_void` says so.  Done
    /// already is not an error.
    pub fn recovery_switch_to(&self, new_id: &str, why: &str, actor: &str, client: &str) -> Result<(), String> {
        let new = self.recovery_record(new_id).ok_or("the new recovery secret is not in the system database")?;
        if self.kit_current_id().is_some_and(|c| c.eq_ignore_ascii_case(&new.kit_id)) {
            return Ok(());
        }
        let (_, k) = recovery::unwrap_secret(&self.kit_wrap_key(), &new.kit_id, &new.sealed).ok_or("the new recovery secret could not be opened")?;
        let now = now_ms();
        let mut b = store::Batch::new();
        let mut entries = Vec::new();
        let old = self.recovery_current();
        if let Some(mut o) = old.clone() {
            o.sealed = Vec::new();
            o.void_ms = Some(now);
            b.put(ks::ACTION_CONFIRMATIONS, format!("{}{}", RECOVERY_PREFIX, o.kit_id).as_bytes(), o.to_json().to_text().as_bytes());
            let note = Note::new("backup.kit_void", format!("the recovery key (kit id {}, kit {}) is void: a new one was made ({})", o.kit_id, o.kit_no, why)).s("kit_id", &o.kit_id).n("kit_no", o.kit_no as u64).s("void_why", why);
            entries.push(self.kit_entry(actor, client, Outcome::Success, &note));
        }
        b.put(ks::ACTION_CONFIRMATIONS, CURRENT_KEY.as_bytes(), jx::obj(vec![("kind", jx::s("recovery/current/1")), ("kit_id", jx::s(&new.kit_id))]).to_text().as_bytes());
        self.db.commit(b, &entries).map_err(|e| format!("system database: {}", e))?;
        db::backup::oldmaster::register(&new.kit_id, &k);
        if let Some(o) = old {
            db::backup::oldmaster::forget(&o.kit_id);
        }
        Ok(())
    }

    /// An after-theft rotation's phase 2 of the system database (D1, K20): the secret and K of every kit this installation made before are
    /// removed from its records (their public numbers stay, so an old paper is told `void`).  What they were sealed under was the stolen
    /// generation's system root.  Returns how many records were stripped.
    pub(crate) fn recovery_strip_secrets(&self) -> Result<usize, String> {
        let end = store::prefix_end(RECOVERY_PREFIX.as_bytes());
        let rows = self.db.store().range(ks::ACTION_CONFIRMATIONS, Some(RECOVERY_PREFIX.as_bytes()), end.as_deref(), store::Direction::Forward, None).unwrap_or_default();
        let mut b = store::Batch::new();
        let mut n = 0;
        for (_, v) in rows {
            let Some(mut r) = json::parse(std::str::from_utf8(&v).ok().unwrap_or("")).ok().and_then(|j| RecoveryRecord::from_json(&j)) else { continue };
            if !r.sealed.is_empty() {
                r.sealed = Vec::new();
                b.put(ks::ACTION_CONFIRMATIONS, format!("{}{}", RECOVERY_PREFIX, r.kit_id).as_bytes(), r.to_json().to_text().as_bytes());
                n += 1;
            }
        }
        if n > 0 {
            self.db.commit(b, &[]).map_err(|e| format!("system database: {}", e))?;
        }
        Ok(n)
    }

    /// D1: the new kit of an after-theft rotation, handed over by the command line SEALED under the NEW system root's `kit-wrap` (it made the
    /// secret itself and never gave it to a system that held the stolen key).  The record must open with that root, name the id of the kit
    /// the rotation says it made, and its K must open `DATA/recovery.lock` to this master key.  It becomes the kit in use.
    pub(crate) fn recovery_adopt_sealed(&self, rec: &RecoveryRecord, actor: &str, client: &str) -> Result<(), String> {
        let (_, k) = recovery::unwrap_secret(&self.kit_wrap_key(), &rec.kit_id, &rec.sealed).ok_or("the new recovery secret does not open with this system's key: it was not sealed for it")?;
        if !recovery::kit_id_text(&k).eq_ignore_ascii_case(&rec.kit_id) {
            return Err("the new recovery secret's id is not its key's".to_string());
        }
        let lock = std::fs::read(self.dir.join(LOCK_FILE)).map_err(|e| format!("{}: {}", LOCK_FILE, db::master::reason(&e)))?;
        match recovery::open_lock(&lock, &k) {
            Ok(m) if crypto::ct_eq(m.as_bytes(), self.master.as_bytes()) => {}
            _ => return Err(format!("{} does not hold this master key under the new recovery secret", LOCK_FILE)),
        }
        let note = Note::new("backup.recovery_made", format!("the new recovery secret (kit id {}, kit {}) was handed over sealed under the new keys: it is kept sealed, and every backup now carries the lock that opens the master key with it", rec.kit_id, rec.kit_no)).s("kit_id", &rec.kit_id).n("kit_no", rec.kit_no as u64);
        self.recovery_write(rec, &[self.kit_entry(actor, client, Outcome::Success, &note)])?;
        db::backup::oldmaster::register(&rec.kit_id, &k);
        Ok(())
    }

    /// An after-theft rotation's finish: every kit that is not the one in use is VOID (its secret was removed already; `void_ms` and one
    /// `backup.kit_void` audit entry say so).  Done already is not an error.  Returns how many were voided.
    pub(crate) fn recovery_void_others(&self, why: &str, actor: &str, client: &str) -> Result<usize, String> {
        let Some(current) = self.kit_current_id() else { return Ok(0) };
        let end = store::prefix_end(RECOVERY_PREFIX.as_bytes());
        let rows = self.db.store().range(ks::ACTION_CONFIRMATIONS, Some(RECOVERY_PREFIX.as_bytes()), end.as_deref(), store::Direction::Forward, None).unwrap_or_default();
        let now = now_ms();
        let mut b = store::Batch::new();
        let mut entries = Vec::new();
        let mut voided = Vec::new();
        for (_, v) in rows {
            let Some(mut r) = json::parse(std::str::from_utf8(&v).ok().unwrap_or("")).ok().and_then(|j| RecoveryRecord::from_json(&j)) else { continue };
            if r.kit_id.eq_ignore_ascii_case(&current) || r.void_ms.is_some() {
                continue;
            }
            r.sealed = Vec::new();
            r.void_ms = Some(now);
            b.put(ks::ACTION_CONFIRMATIONS, format!("{}{}", RECOVERY_PREFIX, r.kit_id).as_bytes(), r.to_json().to_text().as_bytes());
            let note = Note::new("backup.kit_void", format!("the recovery key (kit id {}, kit {}) is void: a new one was made ({})", r.kit_id, r.kit_no, why)).s("kit_id", &r.kit_id).n("kit_no", r.kit_no as u64).s("void_why", why);
            entries.push(self.kit_entry(actor, client, Outcome::Success, &note));
            voided.push(r.kit_id.clone());
        }
        if voided.is_empty() {
            return Ok(0);
        }
        self.db.commit(b, &entries).map_err(|e| format!("system database: {}", e))?;
        for id in &voided {
            db::backup::oldmaster::forget(id);
        }
        Ok(voided.len())
    }

    /// The next kit number (one more than any made): what the command line gives a new kit it makes itself.
    pub fn recovery_next_kit_no(&self) -> u32 {
        self.recovery_next_no()
    }

    /// The records of the voided kits (their public numbers: salt, passes, memory), with `void_since` and `needed_until` from `retired_json`:
    /// what lets a typed old paper be told `void` (rows 57 / K20).
    pub fn retired_records_json(&self) -> Json {
        let end = store::prefix_end(RECOVERY_PREFIX.as_bytes());
        let rows = self.db.store().range(ks::ACTION_CONFIRMATIONS, Some(RECOVERY_PREFIX.as_bytes()), end.as_deref(), store::Direction::Forward, None).unwrap_or_default();
        let recs: Vec<RecoveryRecord> = rows.into_iter().filter_map(|(_, v)| json::parse(std::str::from_utf8(&v).ok()?).ok()).filter_map(|j| RecoveryRecord::from_json(&j)).filter(|r| r.void_ms.is_some()).collect();
        let retired = match self.retired_json() {
            Json::Arr(v) => v,
            _ => Vec::new(),
        };
        Json::Arr(
            recs.iter()
                .map(|r| {
                    let mut j = r.to_json();
                    if let (Json::Obj(m), Some(x)) = (&mut j, retired.iter().find(|x| x.str("kit_id") == Some(r.kit_id.as_str()))) {
                        m.push(("void_since".into(), x.get("void_since").cloned().unwrap_or(Json::Null)));
                        m.push(("needed_until".into(), x.get("needed_until").cloned().unwrap_or(Json::Null)));
                    }
                    j
                })
                .collect(),
        )
    }

    /// Every voided kit this installation made:`{kit_id, kit_no, void_since, needed_until}` (`needed_until`: the day the last retained
    /// backup that needs it ages out, or null).  The same list is `key status` `retired` and `backup status` `kit.old`.
    pub fn retired_json(&self) -> Json {
        let end = store::prefix_end(RECOVERY_PREFIX.as_bytes());
        let rows = self.db.store().range(ks::ACTION_CONFIRMATIONS, Some(RECOVERY_PREFIX.as_bytes()), end.as_deref(), store::Direction::Forward, None).unwrap_or_default();
        let mut voids: Vec<RecoveryRecord> = rows.into_iter().filter_map(|(_, v)| json::parse(std::str::from_utf8(&v).ok()?).ok()).filter_map(|j| RecoveryRecord::from_json(&j)).filter(|r| r.void_ms.is_some()).collect();
        voids.sort_by_key(|r| (r.void_ms, r.kit_no));
        let entries = self.backup_entries(None);
        let keep_ms = self.backup_settings().keep_days.saturating_mul(86_400_000);
        Json::Arr(
            voids
                .iter()
                .map(|r| {
                    let ages: Vec<u64> = entries.iter().filter(|e| e.manifest.recovery.as_ref().is_some_and(|m| m.kit_id.eq_ignore_ascii_case(&r.kit_id))).map(|e| e.created_ms().saturating_add(keep_ms)).collect();
                    jx::obj(vec![
                        ("kit_id", jx::s(&r.kit_id)),
                        ("kit_no", jx::n(r.kit_no as u64)),
                        ("void_since", r.void_ms.map_or(Json::Null, |m| jx::s(&names::iso(m)))),
                        ("needed_until", ages.iter().max().map_or(Json::Null, |m| jx::s(&names::iso(*m)))),
                    ])
                })
                .collect(),
        )
    }

    /// `backup status`' quiet member `kit`: `{level, made, kept_at, old}` (row 130 and `key-rotation-names.md` row 55 as K2 changes it).
    pub(crate) fn kit_status_json(&self) -> Json {
        let r = self.kit_current_id().and_then(|id| self.kit_record(&id));
        jx::obj(vec![("level", jx::s(&self.kit_level())), ("made", jx::b(r.is_some())), ("kept_at", r.and_then(|r| r.kept_ms).map_or(Json::Null, |m| jx::s(&names::iso(m)))), ("old", self.retired_json())])
    }

    /// The plain line of the status text about the kit (row 130).
    pub fn kit_status_line(&self) -> String {
        let k = self.kit_status_json();
        let made = k.get("made") == Some(&Json::Bool(true));
        let kept = k.str("kept_at").map(str::to_string);
        let mut s = format!("recovery kit: level {}, {}{}", self.kit_level(), if made { "a kit was made" } else { "no kit was made" }, kept.as_ref().map_or(", never proven kept".to_string(), |t| format!(", proven kept {}", &t[..10])));
        if self.kit_level() == "stick" {
            s.push_str(" (the kit may be kept on any storage off this machine - a USB stick or other removable drive, a network share, a cloud drive - and whoever can read that storage can read every backup)");
        }
        if !made && !self.backup_settings().open {
            s.push_str(". Backups are sealed: they open only with this machine's key or a recovery kit, so if this machine is lost without a kit they can never be read (`wmv backup kit`)");
        }
        s
    }

    /// The health entries of the kit (`kit`, `kit_yearly`): none while backups are open and no sealed backup is held (the kit protects
    /// nothing those backups do not already give), none when the kit is proven kept less than a year ago.
    pub(crate) fn kit_health(&self, now_ms: u64) -> Vec<Json> {
        let level = self.kit_level();
        // at `open` no kit is needed and at the delivered `stick` the kit may live with the backups: no standing entry (rows 130', 131')
        if level == "open" || level == "stick" {
            return Vec::new();
        }
        let entries = list::all(&self.backups_root(), Some(&self.master));
        let sealed_held = entries.iter().any(|e| e.state == State::Verified && e.security() != "open");
        if self.backup_settings().open && !sealed_held {
            return Vec::new();
        }
        let health = |code: &str, detail: String, remedy: &str| jx::obj(vec![("code", jx::s(code)), ("detail", jx::s(&detail)), ("remedy", jx::s(remedy))]);
        let remedy = "`wmv backup kit` prints it (or --out FILE writes it); keep the paper away from this machine; then `wmv backup kit --verify --mark-kept` proves it";
        match self.kit_current_id().and_then(|id| self.kit_record(&id)) {
            None => vec![health("kit", "no recovery key has been made for this installation: if this machine is lost, its backups cannot be read on another".to_string(), remedy)],
            // at the paper level a proof by a sealed file does not count (row 133): the entry stands again
            Some(r) if level == "paper" && r.kept_via.as_deref() == Some("sealed_file") => {
                vec![health("kit", format!("a recovery key was made on {} and was proven kept only by a sealed kit file, and the level is paper: type it back from the paper to prove the paper is right", date_of(r.last_made_ms)), remedy)]
            }
            Some(r) => match r.kept_ms {
                None => vec![health("kit", format!("a recovery key was made on {} and has not been proven kept: type it back from the paper to prove the paper is right", date_of(r.last_made_ms)), remedy)],
                Some(k) if now_ms.saturating_sub(k) >= YEARLY_MS => {
                    vec![health("kit_yearly", format!("the recovery key was last proven kept on {}, a year ago or more: prove it again, the paper may be lost", date_of(k)), "`wmv backup kit --verify --mark-kept`")]
                }
                Some(_) => Vec::new(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;

    fn sys(tag: &str) -> (System, std::path::PathBuf) {
        let dir = std::path::PathBuf::from(format!("/tmp/wmv-kit-{}-{}", std::process::id(), tag));
        let _ = std::fs::remove_dir_all(&dir);
        let s = System::create(&dir, &crypto::SecretKey::generate(), Config { moderate_hash: false, ..Config::default() }).unwrap();
        // SPEC CHANGE (names table section 6): the standing `kit` entries these tests assert hold at the `paper` level, not at the
        // delivered `stick`
        s.set_system_setting_value("backup_kit_proof", settings::Value::Text("paper".to_string()), "test", "local").unwrap();
        (s, dir)
    }

    fn health_codes(s: &System, at: u64) -> Vec<String> {
        s.kit_health(at).iter().filter_map(|h| h.str("code").map(str::to_string)).collect()
    }

    /// What the command line does to prove a kit: derive K from the typed secret with the record's numbers, and answer the nonce.
    fn proof_of(s: &System, nonce: &str) -> String {
        let (rec, secret, _) = s.recovery_material().unwrap();
        let k = recovery::derive(&secret, &rec.params).unwrap();
        crypto::to_hex(&recovery::proof(&k, &rec.kit_id, &hex_bytes(nonce).unwrap()))
    }

    #[test]
    fn the_secret_is_made_once_sealed_and_never_in_clear_in_the_record() {
        let (s, dir) = sys("secret");
        assert!(s.kit_current_id().is_none() && s.recovery_current().is_none());
        let rec = s.recovery_ensure("tester", "local").unwrap();
        assert_eq!((rec.kit_no, rec.params.ops, rec.params.memory), (1, 3, 67_108_864));
        assert_eq!(s.recovery_ensure("tester", "local").unwrap(), rec, "made once");
        assert_eq!(s.kit_current_id(), Some(rec.kit_id.clone()));
        // the stored text holds neither the secret nor K, only the sealed bytes
        let (_, secret, k) = s.recovery_material().unwrap();
        let stored = String::from_utf8(s.db.store().get(ks::ACTION_CONFIRMATIONS, format!("recovery/{}", rec.kit_id).as_bytes()).unwrap().unwrap()).unwrap();
        assert!(!stored.contains(std::str::from_utf8(secret.data()).unwrap()) && !stored.contains(&crypto::to_hex(k.as_bytes())));
        assert!(!stored.contains(&secret.paper().line()[8..]), "nor the paper's form");
        // the kit id is the one K gives, and the secret derives K again
        assert_eq!(recovery::kit_id_text(&k), rec.kit_id);
        assert_eq!(recovery::derive(&secret, &rec.params).unwrap().as_bytes(), k.as_bytes());
        // sealed under the purpose key of THIS system database only
        assert!(recovery::unwrap_secret(&SecretKey::generate(), &rec.kit_id, &rec.sealed).is_none());
        assert!(recovery::unwrap_secret(&s.kit_wrap_key(), "00000000", &rec.sealed).is_none(), "bound to the kit id");
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_lock_file_is_0600_opens_to_the_master_and_is_made_again_when_it_does_not() {
        use std::os::unix::fs::PermissionsExt;
        let (s, dir) = sys("lockfile");
        assert_eq!(s.recovery_lock_current().unwrap(), None, "no secret, no lock");
        s.recovery_ensure("t", "local").unwrap();
        let lock = s.recovery_lock_current().unwrap().unwrap();
        let path = dir.join(LOCK_FILE);
        assert_eq!(std::fs::read(&path).unwrap(), lock);
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!dir.join("recovery.lock.new").exists());
        let (_, _, k) = s.recovery_material().unwrap();
        assert_eq!(recovery::open_lock(&lock, &k).unwrap().as_bytes(), s.master.as_bytes());
        assert_eq!(s.recovery_lock_current().unwrap().unwrap(), lock, "a good file is kept");
        // a damaged file is made again
        std::fs::write(&path, b"damaged").unwrap();
        let again = s.recovery_lock_current().unwrap().unwrap();
        assert_ne!(again, lock);
        assert_eq!(std::fs::read(&path).unwrap(), again);
        // the manifest's member is that lock
        let m = s.recovery_member(true, "t", "local").unwrap().unwrap();
        assert_eq!(m.lock, again);
        assert_eq!(m.kit_id, s.kit_current_id().unwrap());
        assert_eq!(s.recovery_opens(Some(&m)), Some(true));
        // the seam of a routine rotation: a lock for ANOTHER master key under the same K opens to it, and is not this master's
        let other = SecretKey::generate();
        let relock = s.recovery_lock_for(&other, 2).unwrap();
        assert_eq!(recovery::open_lock(&relock, &k).unwrap().as_bytes(), other.as_bytes());
        assert_eq!(s.recovery_opens(Member::of_lock(&relock).as_ref()), Some(false));
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_kit_is_not_made_then_made_then_kept_and_a_later_making_never_resets_kept() {
        let (s, dir) = sys("states");
        assert!(s.kit_current_id().is_none());
        assert_eq!(health_codes(&s, now_ms()), vec!["kit"]);
        assert!(s.kit_health(now_ms())[0].str("detail").unwrap().contains("no recovery key"));
        let id = s.recovery_ensure("t", "local").unwrap().kit_id;
        assert_eq!(health_codes(&s, now_ms()), vec!["kit"], "a secret that was made is not a kit that was printed");
        let (made_id, no, _) = s.kit_made(&id, "file", "tester", "local").unwrap();
        assert_eq!((made_id.as_str(), no), (id.as_str(), 1));
        assert_eq!(health_codes(&s, now_ms()), vec!["kit"]);
        assert!(s.kit_health(now_ms())[0].str("detail").unwrap().contains("has not been proven kept"));
        // kept needs the nonce and the proof of THIS installation's key
        let nonce = s.kit_nonce();
        let at = s.kit_mark_kept(&nonce, &proof_of(&s, &nonce), "tester", "local").unwrap();
        assert!(health_codes(&s, now_ms()).is_empty());
        assert_eq!(s.kit_record(&id).unwrap().kept_ms, Some(at));
        // another making counts but does not reset kept
        s.kit_made(&id, "terminal", "tester", "local").unwrap();
        let r = s.kit_record(&id).unwrap();
        assert_eq!((r.kits_made, r.kept_ms), (2, Some(at)));
        assert!(health_codes(&s, now_ms()).is_empty());
        // a year later the yearly entry stands; an installation younger than a year has none
        assert_eq!(health_codes(&s, at + YEARLY_MS), vec!["kit_yearly"]);
        assert!(health_codes(&s, at + YEARLY_MS - 1).is_empty());
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_proof_is_good_once_and_only_for_the_right_key_and_nonce() {
        let (s, dir) = sys("proof");
        let id = s.recovery_ensure("t", "local").unwrap().kit_id;
        let nonce = s.kit_nonce();
        let nb = hex_bytes(&nonce).unwrap();
        // the proof of another K is refused, and the nonce is spent
        let wrong = crypto::to_hex(&recovery::proof(&SecretKey::generate(), &id, &nb));
        assert!(s.kit_mark_kept(&nonce, &wrong, "t", "local").is_err());
        assert!(s.kit_mark_kept(&nonce, &proof_of(&s, &nonce), "t", "local").unwrap_err().contains("nonce"), "a nonce is used once");
        // a nonce the server did not make
        let right = proof_of(&s, &nonce);
        assert!(s.kit_mark_kept(&"ab".repeat(32), &right, "t", "local").is_err());
        // a proof made for another nonce
        let n2 = s.kit_nonce();
        assert!(s.kit_mark_kept(&n2, &right, "t", "local").is_err());
        assert!(s.kit_record(&id).is_none(), "nothing was recorded kept");
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_kit_made_by_a_command_holding_another_kit_is_refused() {
        let (s, dir) = sys("other");
        let id = s.recovery_ensure("t", "local").unwrap().kit_id;
        let e = s.kit_made("DEADBEEF", "file", "t", "local").unwrap_err();
        assert!(e.contains("DEADBEEF") && e.contains(&id));
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_health_words_are_not_the_words_other_entries_are_found_by() {
        let (s, dir) = sys("words");
        let mut all = s.kit_health(now_ms());
        let id = s.recovery_ensure("t", "local").unwrap().kit_id;
        s.kit_made(&id, "file", "t", "local").unwrap();
        all.extend(s.kit_health(now_ms()));
        let nonce = s.kit_nonce();
        let at = s.kit_mark_kept(&nonce, &proof_of(&s, &nonce), "t", "local").unwrap();
        all.extend(s.kit_health(at + YEARLY_MS));
        assert_eq!(all.len(), 3);
        for h in &all {
            let text = format!("{} {}", h.str("code").unwrap(), h.str("detail").unwrap()).to_ascii_lowercase();
            for banned in ["fail", "open", "drill", "paus", "quiet", "restor"] {
                assert!(!text.contains(banned), "{} holds {}", text, banned);
            }
            assert!(h.str("remedy").unwrap().contains("wmv backup kit"));
        }
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_audit_holds_the_words_and_the_ids_and_no_secret() {
        let (s, dir) = sys("audit");
        let id = s.recovery_ensure("t", "local").unwrap().kit_id;
        s.kit_made(&id, "terminal", "t", "local").unwrap();
        s.kit_verified(Some(&id), true, None, false, "t", "local").unwrap();
        s.kit_verified(None, false, Some("form"), false, "t", "local").unwrap();
        let nonce = s.kit_nonce();
        s.kit_mark_kept(&nonce, &proof_of(&s, &nonce), "t", "local").unwrap();
        let count = s.database().journals().audit.count();
        let rows = s.database().journals().audit.entries(0, count as usize).unwrap();
        let codes: Vec<String> = rows.iter().filter_map(|(_, e)| e.after.as_deref().and_then(Note::parse)).map(|n| n.code).collect();
        for want in ["backup.kit_made", "backup.kit_verified", "backup.kit_kept", "backup.recovery_made"] {
            assert!(codes.iter().any(|c| c == want), "{} in {:?}", want, codes);
        }
        let all: String = rows.iter().filter_map(|(_, e)| e.after.as_deref()).map(|b| String::from_utf8_lossy(b).into_owned()).collect::<Vec<_>>().join("\n");
        let (_, secret, k) = s.recovery_material().unwrap();
        assert!(!all.contains("TFMD-K2") && !all.contains("WMV-K2") && !all.contains(std::str::from_utf8(secret.data()).unwrap()) && !all.contains(&crypto::to_hex(k.as_bytes())), "no secret in the audit");
        assert!(all.contains(&id), "the kit id is");
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
