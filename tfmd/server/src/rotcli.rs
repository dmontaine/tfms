// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Master-key rotation on the command line, step R1: `tfmd key status` and `tfmd key rotate [--new-kit]`
//! (`cleanroom/shared/key-rotation-names.md` sections 9-11, `cleanroom/shared/recovery-k2-names.md` section 5).
//!
//! The order that matters (section 9, N7):
//! 1. the refusals; the new master in this process' memory; with `--new-kit` the new kit, made and (at the levels `passphrase` and `paper`)
//!    typed back before anything else is written;
//! 2. the new credential is written (`tfmd.master.next` installed, `F.next` in the development form) and read back;
//! 3. the running server (or, with none, the system database directly) is told the generation, the key id and the kind ONLY - never the key;
//!    it journals `starting` and from then writes no key file;
//! 4. ONE restart: the server stops and starts again in its own process (installed: the unit is restarted), loads every credential and
//!    finds the new key by its fingerprint; with no server the next open of the data does the same;
//! 5. the server journals `wrapping`, re-seals every key file (the system database's last), and finishes: the scan, the verified backups,
//!    the kit (kept, or replaced by `--new-kit`'s);
//! 6. this command removes the old key (installed: `tfmd.master.next` sealed again as `tfmd.master`, then removed; `F.next` renamed over `F` in the development form) and tells the system.
//!
//! The key never crosses the administration socket and never reaches an option, an argument, a variable or a log.

use crate::admin::{fail, json_format, next_key_path, uerr, usage, Args};
use crate::kitcli::{self, creds, cred_path, installed_form, kit_text, may_seal, wipe_string, CRED_NAME};
use auth::jx::{self, Get};
use auth::rotation;
use auth::System;
use crypto::SecretKey;
use db::recovery::{self, Secret};
use db::recoveryin::{read_key, Got};
use oslayer::secret;
use std::path::{Path, PathBuf};
use text::json::Json;

// ---- what the server (or the direct run) does: the hidden `backup rotate-note VERB` -----------------------------------------------------

/// The server side of `rotate-note`: status, kit-new, kit-made, kit-kept, begin, finish, answer.  Never carries a key.
pub(crate) fn run_note(a: &Args, sys: &System, who: &str) -> Result<i32, String> {
    let verb = a.pos.get(1).map(String::as_str).unwrap_or("");
    let need = |n: &str| a.opt(n).ok_or_else(|| uerr(format!("rotate-note {} needs --{}", verb, n)));
    let client = "local";
    match verb {
        "status" => {
            let active = sys.rotation_active();
            let latest = sys.rotations().into_iter().next_back();
            oslayer::outln!(
                "{}",
                jx::obj(vec![
                    ("key", sys.key_status_json()),
                    ("next_generation", jx::n(sys.rotation_next_generation() as u64)),
                    ("new_kit_backups", jx::n(sys.rotation_new_kit_backups() as u64)),
                    ("new_kit_no", jx::n(sys.recovery_next_kit_no() as u64)),
                    ("databases", jx::n(sys.database_names().len() as u64 + 1)),
                    (
                        "active",
                        active.as_ref().map_or(Json::Null, |r| {
                            // `kit_pending`: the new kit of an after-theft has not been handed over sealed yet (the command line must do it)
                            let pending = r.after_theft() && r.new_kit_id.as_deref().is_some_and(|id| !sys.kit_current_id().is_some_and(|c| c.eq_ignore_ascii_case(id)));
                            jx::obj(vec![
                                ("state", jx::s(&r.state)),
                                ("kind", jx::s(&r.kind)),
                                ("from", jx::n(r.from as u64)),
                                ("to", jx::n(r.to as u64)),
                                ("key_id", jx::s(&r.key_id)),
                                ("old_key_id", jx::s(&r.old_key_id)),
                                ("paused", jx::b(r.paused)),
                                ("new_kit_id", r.new_kit_id.as_deref().map_or(Json::Null, jx::s)),
                                ("kit_pending", jx::b(pending)),
                            ])
                        })
                    ),
                    ("latest", latest.as_ref().map_or(Json::Null, |r| sys.rotation_answer_json(r, false))),
                    ("level", jx::s(&sys.kit_level())),
                ])
                .to_text()
            );
        }
        "retired" => oslayer::outln!("{}", jx::obj(vec![("records", sys.retired_records_json())]).to_text()),
        "kit-new" => {
            let rec = sys.recovery_prepare_new()?;
            oslayer::outln!("{}", jx::obj(vec![("record", rec.to_json()), ("made_at", jx::s(&db::backup::names::iso(db::backup::names::ms_now())))]).to_text());
        }
        "kit-made" => {
            let rec = sys.recovery_record(need("kit-id")?).ok_or_else(|| "this installation has no such recovery secret".to_string())?;
            let (id, no, at) = sys.kit_made_for(&rec, need("where")?, a.opt("sealed") == Some("true"), who, client)?;
            oslayer::outln!("{}", jx::obj(vec![("kit_id", jx::s(&id)), ("kit_no", jx::n(no as u64)), ("made_at", jx::s(&db::backup::names::iso(at)))]).to_text());
        }
        "kit-kept" => {
            let via = if a.opt("source") == Some("sealed_file") { "sealed_file" } else { "paper" };
            let at = sys.kit_mark_kept_for(need("kit-id")?, need("nonce")?, need("proof")?, via, who, client)?;
            oslayer::outln!("{}", jx::obj(vec![("kept_at", jx::s(&db::backup::names::iso(at)))]).to_text());
        }
        "begin" => {
            let to: u32 = need("to")?.parse().map_err(|_| uerr("--to is a whole number"))?;
            let kind = a.opt("kind").unwrap_or("routine");
            if kind != "routine" && kind != "after_theft" {
                return Err(uerr("rotate-note begin: the kind is routine or after_theft"));
            }
            let new_kit = match (a.opt("new-kit-id"), a.opt("new-kit-no")) {
                (Some(i), Some(n)) => Some((i.to_ascii_uppercase(), n.parse::<u32>().map_err(|_| uerr("--new-kit-no is a whole number"))?)),
                _ => None,
            };
            let r = if kind == "after_theft" {
                let kit = new_kit.ok_or_else(|| uerr("an after-theft rotation always makes a new kit: --new-kit-id and --new-kit-no are needed"))?;
                sys.rotation_begin_after_theft(to, need("key-id")?, kit, a.opt("revoke") == Some("true"), a.opt("pause") == Some("true"), who, client)?
            } else {
                sys.rotation_begin(kind, to, need("key-id")?, new_kit, who, client)?
            };
            // a server holds the system database open: it stops and starts again in its own process to load the new key
            // (installed, the CLI restarts the unit instead: only a new start of the unit sees a new credential)
            let restart = crate::local::context_for(&a.data_dir()).is_some() && a.opt("where") != Some("unit");
            if restart {
                crate::RESTART.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            oslayer::outln!("{}", jx::obj(vec![("restart", jx::b(restart)), ("pid", jx::n(std::process::id() as u64)), ("to", jx::n(r.to as u64)), ("state", jx::s(&r.state))]).to_text());
        }
        "finish" => {
            let r = sys.rotation_finish(who, client)?;
            oslayer::outln!("{}", jx::obj(vec![("state", jx::s(&r.state))]).to_text());
        }
        // `tfmd key rekey DB` (R2a): the whole rekey of one database runs here - in the server when one runs, else in this process.  A refusal
        // (nothing made) and a stop (journaled: the next start or `key rekey` goes on) are told in the answer, never as an error.
        "rekey" => {
            use auth::rekey::RekeyError;
            let free_hook = a.opt("free-bytes").and_then(|v| v.trim().parse::<u64>().ok());
            let answer = match sys.rekey_database_with(need("db")?, who, client, free_hook) {
                Ok(r) => r.answer_json(),
                Err(RekeyError::Refused(m)) => jx::obj(vec![("refused", jx::s(&m))]),
                Err(RekeyError::Stopped(m)) => jx::obj(vec![("stopped", jx::s(&m))]),
            };
            oslayer::outln!("{}", answer.to_text());
        }
        // ---- `tfmd key rotate --after-theft` (R2b) ----
        // the reasons it cannot start, for every database (row 16): `{"refused": MESSAGE | null}`
        "refusals" => {
            let hook = a.opt("free-bytes").and_then(|v| v.trim().parse::<u64>().ok());
            let m = sys.after_theft_refusal(hook, who, client);
            oslayer::outln!("{}", jx::obj(vec![("refused", m.as_deref().map_or(Json::Null, jx::s))]).to_text());
        }
        // D1 step 4: the new kit's secret, sealed by the command line under the NEW system root, handed over
        "kit-handoff" => {
            let salt = need("salt")?;
            let salt: [u8; 16] = (0..salt.len() / 2).map(|i| u8::from_str_radix(&salt[i * 2..i * 2 + 2], 16).unwrap_or(0)).collect::<Vec<u8>>().try_into().map_err(|_| uerr("--salt is 32 hexadecimal digits"))?;
            let sealed = text::encode::base64url_decode(need("sealed-b64")?).map_err(|_| uerr("--sealed-b64 is base64url"))?;
            let rec = auth::kit::RecoveryRecord {
                kit_id: need("kit-id")?.to_ascii_uppercase(),
                kit_no: need("kit-no")?.parse().map_err(|_| uerr("--kit-no is a whole number"))?,
                params: db::recovery::Params { salt, ops: need("ops")?.parse().map_err(|_| uerr("--ops is a whole number"))?, memory: need("memory")?.parse().map_err(|_| uerr("--memory is a whole number"))? },
                sealed,
                made_ms: db::backup::names::ms_now(),
                void_ms: None,
            };
            sys.after_theft_kit_handoff(&rec, need("where")?, a.opt("sealed-file") == Some("true"), who, client)?;
            oslayer::outln!("{}", jx::obj(vec![("kit_id", jx::s(&rec.kit_id)), ("kit_no", jx::n(rec.kit_no as u64))]).to_text());
        }
        // step 5: the credential is finished; the long phases may begin
        "credential-done" => {
            let r = sys.after_theft_credential_done()?;
            oslayer::outln!("{}", jx::obj(vec![("state", jx::s(&r.state)), ("paused", jx::b(r.paused))]).to_text());
        }
        // the long phases, run here (in the server when one runs, else in this process) until they end or wait at a database boundary
        "continue" => {
            use auth::theft::Run;
            let (word, why) = match sys.after_theft_run(who, client) {
                Run::Finished => ("finished", String::new()),
                Run::Paused => ("paused", String::new()),
                Run::Waiting(m) => ("waiting", m),
                Run::Running => ("running", String::new()),
                Run::Stopped(m) => ("stopped", m),
                Run::Idle => ("idle", String::new()),
            };
            oslayer::outln!("{}", jx::obj(vec![("run", jx::s(word)), ("message", jx::s(&why))]).to_text());
        }
        "pause" | "resume" => {
            let r = sys.after_theft_set_paused(verb == "pause", who, client)?;
            oslayer::outln!("{}", jx::obj(vec![("state", jx::s(&r.state)), ("paused", jx::b(r.paused))]).to_text());
        }
        // an after-theft that never began: the lock goes back to the kit in use
        "restore-lock" => {
            sys.recovery_lock_current()?;
            oslayer::outln!("{}", jx::obj(vec![("done", jx::b(true))]).to_text());
        }
        _ => return Err(uerr("rotate-note: status, kit-new, kit-made, kit-kept, begin, finish, rekey, refusals, kit-handoff, credential-done, continue, pause, resume or restore-lock")),
    }
    Ok(0)
}

fn note(a: &Args, verb: &str, kv: &[(&str, &str)]) -> Result<Json, String> {
    kitcli::note_verb(a, "rotate-note", verb, kv)
}

// ---- tfmd key status ------------------------------------------------------------------------------------------------------------------

pub(crate) fn run_status(a: &Args) -> i32 {
    if let Some(m) = a.pos.get(1) {
        return usage("key", &format!("unexpected word {:?} after `status`", if m.len() > 40 { "(that)" } else { m.as_str() }));
    }
    for o in ["kit-out", "kit-file"] {
        if a.opt(o).is_some() {
            return usage("key", &format!("--{} is not an option of `status`", o));
        }
    }
    for f in ["new-kit", "passphrase", "resume", "recovery-key-stdin", "pause", "after-theft", "revoke-tokens"] {
        if a.flag(f) {
            return usage("key", &format!("--{} is not an option of `status`", f));
        }
    }
    let json = match json_format(a) {
        Ok(j) => j,
        Err(m) => return crate::admin::fail_or_usage("key", &m),
    };
    let st = match note(a, "status", &[]) {
        Ok(j) => j,
        Err(m) => return fail("key", &m),
    };
    let key = st.get("key").cloned().unwrap_or(Json::Null);
    if json {
        oslayer::outln!("{}", key.to_text());
        return 0;
    }
    let master = key.get("master");
    let kit = key.get("kit");
    let g = |j: Option<&Json>, k: &str| j.and_then(|j| j.str(k)).unwrap_or("").to_string();
    let gen = master.and_then(|m| m.num("generation")).unwrap_or(0);
    let made = master.and_then(|m| m.str("made_at")).map_or("when it was made is not recorded".to_string(), |d| format!("made {}", &d[..d.len().min(10)]));
    let kit_line = match kit.and_then(|k| k.str("state")) {
        Some("kept") => format!("recovery kit kept (kit id {})", g(kit, "kit_id")),
        Some("made") => format!("recovery kit made, not yet proven kept (kit id {})", g(kit, "kit_id")),
        _ => "no recovery kit yet".to_string(),
    };
    match key.get("rotation") {
        Some(r) if !matches!(r, Json::Null) => {
            oslayer::outln!("Master key: generation {} ({}), {}.  A rotation to generation {} is running: {}.", gen, g(master, "key_id"), kit_line, r.num("to").unwrap_or(0), g(Some(r), "state"));
            if let Some(Json::Arr(ds)) = r.get("databases") {
                for d in ds {
                    oslayer::outln!("Phase {}: {}", g(Some(d), "db"), g(Some(d), "phase"));
                }
            }
        }
        _ => oslayer::outln!("Master key: generation {} ({}), {}, {}.  No rotation running.", gen, g(master, "key_id"), made, kit_line),
    }
    if let Some(Json::Arr(old)) = key.get("retired") {
        for o in old {
            oslayer::outln!("Kit {} (id {}) is void since {}{}.", o.num("kit_no").unwrap_or(0), g(Some(o), "kit_id"), g(Some(o), "void_since"), o.str("needed_until").map_or(String::new(), |d| format!(", still needed for backups up to {}", &d[..d.len().min(10)])));
        }
    }
    0
}

// ---- tfmd key rekey -------------------------------------------------------------------------------------------------------------------

/// `tfmd key rekey DB` (names table rows 4, 9, 22, 27-29): one database's new database key and new field root; the master key and the
/// kit do not change.  The word `REKEY` is typed after the plain sentence (a terminal) or is the first line of standard input.  Exit 0
/// done, 1 refused (nothing made), 2 usage or a rekey that stopped part way (the record says where; the next start or `key rekey` goes on).
pub(crate) fn run_rekey(a: &Args) -> i32 {
    let names: Vec<&String> = a.pos.iter().skip(1).collect();
    for o in ["kit-out", "kit-file"] {
        if a.opt(o).is_some() {
            return usage("key", &format!("--{} is not an option of `rekey`: the master key and the kit do not change", o));
        }
    }
    for f in ["new-kit", "passphrase", "resume", "recovery-key-stdin", "pause", "after-theft", "revoke-tokens"] {
        if a.flag(f) {
            return usage("key", &format!("--{} is not an option of `rekey`", f));
        }
    }
    let name = match names.as_slice() {
        [n] => n.as_str(),
        [] => return usage("key", "say which database: `tfmd key rekey DB` (one name)"),
        _ => return usage("key", "`tfmd key rekey` takes one database name only"),
    };
    let json = match json_format(a) {
        Ok(j) => j,
        Err(m) => return crate::admin::fail_or_usage("key", &m),
    };
    let data = a.data_dir();
    let installed = installed_form(a);
    if installed && !may_seal() {
        return fail("key", "rekeying a database of an installed machine needs root: run it with sudo, naming `root`");
    }
    // one `tfmd key rotate` / `rekey` at a time (section 12 item 2): the exclusive lock on the data directory, held until this command ends
    let _one_at_a_time = match take_rotate_lock(&data) {
        Ok(l) => l,
        Err(m) => return fail("key", &m.replace("tfmd key rotate", "tfmd key rotate or rekey")),
    };
    let sent = format!(
        "This makes a NEW database key and a NEW field root for {}: its files are rebuilt under them and every encrypted value is sealed again. While its files are rebuilt (seconds; longer for a big database) writes to {} are refused with a request to try again - reads go on - and every bulk undo and pending bulk plan of {} lapses. The master key and the recovery kit you hold do not change; the backups made before stay readable with your kit until `tfmd backup prune --retired` removes them.",
        name, name, name
    );
    oslayer::errln!("{}", sent);
    if oslayer::is_terminal(0) {
        eprint!("Type REKEY to go on: ");
    }
    match read_word() {
        Some(w) if w == "REKEY" => {}
        _ => return fail("key", "the word REKEY was not typed: nothing was made"),
    }
    // the server that does the work does not hold this process's `TFMD_BACKUP_FREE_BYTES`: the value goes with the request
    let hook = std::env::var(db::backup::FREE_BYTES_ENV).ok().filter(|v| v.trim().parse::<u64>().is_ok());
    let mut kv: Vec<(&str, &str)> = vec![("db", name)];
    if let Some(h) = hook.as_deref() {
        kv.push(("free-bytes", h));
    }
    let answer = match note(a, "rekey", &kv) {
        Ok(j) => j,
        Err(m) => return fail("key", &m),
    };
    if let Some(m) = answer.str("refused") {
        return fail("key", m);
    }
    if let Some(m) = answer.str("stopped") {
        oslayer::errln!("tfmd key: {}", m);
        return 2;
    }
    if json {
        oslayer::outln!("{}", answer.to_text());
    } else {
        oslayer::outln!(
            "{} rekeyed: database key generation {}, field root generation {} ({})",
            answer.str("db").unwrap_or(name),
            answer.num("db_key_generation").unwrap_or(0),
            answer.num("field_root_generation").unwrap_or(0),
            answer.str("state").unwrap_or("finished")
        );
    }
    0
}

// ---- tfmd key rotate ------------------------------------------------------------------------------------------------------------------

/// The word typed to go on: at a terminal after the sentence, from a pipe the FIRST line of standard input.  None when nothing was typed.
fn read_word() -> Option<String> {
    let mut buf = [0u8; 65];
    match secret::read_visible_line(&mut buf, 64) {
        secret::Secret::Line(n) => Some(String::from_utf8_lossy(&buf[..n]).trim().to_string()),
        _ => None,
    }
}

fn sentence(n_dbs: usize, new_kit: bool, needed: u64) -> String {
    if new_kit {
        format!("This makes a NEW master key for everything tfmd keeps ({} databases, every key file sealed again under it) and a NEW recovery key first, which you must keep. Type ROTATE to go on: the paper you hold now is void, and the {} retained backups made before this need the OLD kit, kept off this machine, until they age out. The server stops and starts once, a few seconds, and people sign in again.", n_dbs, needed)
    } else {
        format!("This makes a NEW master key for everything tfmd keeps ({} databases, every key file sealed again under it). The recovery kit you hold still opens every backup, old and new; nothing is asked of you but the word. The server stops and starts once, a few seconds, and people sign in again.", n_dbs)
    }
}

/// The free space the check sees where the data is: the file system's, lowered by the backups' test hook.
fn free_bytes(at: &Path) -> Option<u64> {
    let hook = std::env::var(db::backup::FREE_BYTES_ENV).ok().and_then(|v| v.trim().parse::<u64>().ok());
    match (oslayer::free_bytes(at), hook) {
        (Some(r), Some(h)) => Some(r.min(h)),
        (r, h) => r.or(h),
    }
}

/// The key file `F` of the development form (`--key-file`, the variable, or the file beside the system database).
fn key_file_path(a: &Args) -> PathBuf {
    match a.opt("key-file") {
        Some(f) => PathBuf::from(f),
        None => match std::env::var_os(db::master::ENV_KEY_FILE).filter(|v| !v.is_empty()) {
            Some(v) => PathBuf::from(v),
            None => db::master::next_to(&a.data_dir().join(auth::SYSTEM_NAME)),
        },
    }
}

/// The installed credential's name (section 13): `tfmd.master` is the master in use, every generation; `tfmd.master.next` is a rotation's
/// incoming key, there during a rotation only.  The generation lives in the key files' headers and the record, never in a file name.
fn credential_name(next: bool) -> String {
    if next {
        format!("{}.next", CRED_NAME)
    } else {
        CRED_NAME.to_string()
    }
}

pub(crate) fn credential_path(next: bool) -> String {
    let base = cred_path();
    match base.strip_suffix(CRED_NAME) {
        Some(dir) => format!("{}{}", dir, credential_name(next)),
        None => base,
    }
}

/// The installed credential `next` (or the one in use), opened with `systemd-creds` (root).
pub(crate) fn open_credential(next: bool) -> Result<SecretKey, String> {
    let mut out = creds(&["decrypt", &format!("--name={}", credential_name(next)), &credential_path(next), "-"], None)?;
    let k = crate::kitcli::parse_hex_key(&out);
    crypto::wipe(&mut out);
    k.ok_or_else(|| "the sealed master key does not hold 64 hexadecimal digits".to_string())
}

/// The installed guard (section 13 item 2, section 12 item 1): `tfmd.master.next` is removed only when it opens, is not `tfmd.master`, and
/// nothing names its id.  A damaged one is never removed.  Says one line on standard error when it keeps it.  True when it is gone.
fn remove_installed_next(data: &Path, record_active: bool) -> bool {
    let path = credential_path(true);
    if std::fs::symlink_metadata(&path).is_err() {
        return true;
    }
    let keep = |why: String| {
        oslayer::errln!("tfmd: the incoming master key {} is kept because {}: `tfmd key status` says where the rotation stands", path, why);
        false
    };
    let key = match open_credential(true) {
        Ok(k) => k,
        Err(m) => return keep(format!("it cannot be opened ({}) and may be needed", m)),
    };
    let same = open_credential(false).is_ok_and(|cur| crypto::ct_eq(cur.as_bytes(), key.as_bytes()));
    if !same {
        if let Some(why) = rotation::what_names_master(data, &rotation::id_text(&key), record_active) {
            return keep(format!("it is needed ({})", why));
        }
    }
    match std::fs::remove_file(&path) {
        Ok(()) => {
            if let Some(d) = Path::new(&path).parent() {
                kitcli::sync_dir(d);
            }
            true
        }
        Err(e) => keep(format!("it could not be removed ({})", db::master::reason(&e))),
    }
}

/// Section 13 item 13: the temporary file of a credential being sealed (`tfmd.master.next.new`, `tfmd.master.new`), left by a kill between
/// its making and its rename, is tidied as an unclaimed incoming key: only when older than 20 seconds, and through the guard - it opens
/// (under the name it was sealed for), and either another credential holds the same key or nothing names it.  A damaged one is kept.
/// Root's commands call it; true when it is gone (or was never there).
pub(crate) fn tidy_installed_new(data: &Path, record_active: bool) -> bool {
    let mut all_gone = true;
    for next in [true, false] {
        let path = format!("{}.new", credential_path(next));
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        let old = meta.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e.as_secs() > 20);
        if !old || record_active && next {
            all_gone = false;
            continue;
        }
        let keep = |why: String| {
            oslayer::errln!("tfmd: the temporary credential {} is kept because {}: `tfmd key status` says where the rotation stands", path, why);
            false
        };
        let opened = creds(&["decrypt", &format!("--name={}", credential_name(next)), &path, "-"], None).map(|mut out| {
            let k = crate::kitcli::parse_hex_key(&out);
            crypto::wipe(&mut out);
            k
        });
        let key = match opened {
            Ok(Some(k)) => k,
            _ => {
                all_gone = false;
                keep("it cannot be opened and may be needed".to_string());
                continue;
            }
        };
        let held_elsewhere = [false, true].iter().any(|n| std::fs::symlink_metadata(credential_path(*n)).is_ok() && open_credential(*n).is_ok_and(|k| crypto::ct_eq(k.as_bytes(), key.as_bytes())));
        if !held_elsewhere {
            if let Some(why) = rotation::what_names_master(data, &rotation::id_text(&key), record_active) {
                all_gone = false;
                keep(format!("it is needed ({})", why));
                continue;
            }
        }
        if std::fs::remove_file(&path).is_err() {
            all_gone = false;
        }
    }
    all_gone
}

/// Section 13 item 3: the finish of an installed rotation.  `tfmd.master.next` is opened, its id must be the record's; it is sealed again
/// as `tfmd.master` (read back, renamed over, the directory fsynced) and only then removed.  With `.next` already gone, `tfmd.master` must
/// open as the new key.  A kill anywhere leaves both names loadable and the next `--resume` completes it.
fn finish_installed(new_id: &str) -> Result<(), String> {
    let next = credential_path(true);
    if std::fs::symlink_metadata(&next).is_ok() {
        let key = open_credential(true).map_err(|m| format!("{}: {}", next, m))?;
        if !rotation::id_text(&key).eq_ignore_ascii_case(new_id) {
            return Err(format!("{} is not the new master key (id {})", next, new_id));
        }
        seal_credential(&key, false)?;
        std::fs::remove_file(&next).map_err(|e| format!("{}: {}", next, db::master::reason(&e)))?;
        if let Some(d) = Path::new(&next).parent() {
            kitcli::sync_dir(d);
        }
    }
    match open_credential(false) {
        Ok(k) if rotation::id_text(&k).eq_ignore_ascii_case(new_id) => Ok(()),
        Ok(_) => Err(format!("{} does not hold the new master key (id {})", credential_path(false), new_id)),
        Err(m) => Err(format!("{}: {}", credential_path(false), m)),
    }
}

/// Section 13 item 5: the unit must import `tfmd.master.next` (an installation made before this round does not).  Read from the unit file,
/// or from `systemctl show -p ImportCredential tfmd`; it never edits the unit.
fn check_unit_imports_next() -> Result<(), String> {
    let wants = format!("ImportCredential={}", credential_name(true));
    let file = std::fs::read_to_string(kitcli::under_root("/etc/systemd/system/tfmd.service")).unwrap_or_default();
    if file.lines().any(|l| l.trim() == wants) {
        return Ok(());
    }
    let program = if kitcli::SEAMS_HONOURED { std::env::var_os("TFMD_SYSTEMCTL").filter(|v| !v.is_empty()) } else { None };
    let shown = std::process::Command::new(program.unwrap_or_else(|| "systemctl".into())).args(["show", "-p", "ImportCredential", "tfmd"]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    if shown.split_whitespace().any(|w| w.trim_start_matches("ImportCredential=") == credential_name(true)) {
        return Ok(());
    }
    Err("the service unit does not import the incoming master key: it was made before master key rotation could be installed. Add the two lines `ImportCredential=tfmd.master` and `ImportCredential=tfmd.master.next` to the [Service] section of /etc/systemd/system/tfmd.service (and remove its `LoadCredentialEncrypted=tfmd.master:...` line), run `systemctl daemon-reload`, and run this again. Nothing was made".to_string())
}

/// Seals `key` as the installed credential (`next`: `tfmd.master.next`, else `tfmd.master`): made as the install makes it, `systemd-creds`
/// through pipes, written as `.new`, read back and compared, fsynced, renamed, the directory fsynced - VM only.
fn seal_credential(key: &SecretKey, next: bool) -> Result<(), String> {
    let name = credential_name(next);
    let final_path = credential_path(next);
    let new = format!("{}.new", final_path);
    let _ = std::fs::remove_file(&new);
    if let Some(dir) = Path::new(&final_path).parent() {
        if !dir.exists() {
            let _ = std::fs::create_dir_all(dir);
        }
    }
    let mut hex = crypto::to_hex(key.as_bytes()).into_bytes();
    hex.push(b'\n');
    let sealed = creds(&["encrypt", "--with-key=auto", &format!("--name={}", name), "-", &new], Some(&hex));
    let checked = sealed.and_then(|_| creds(&["decrypt", &format!("--name={}", name), &new, "-"], None)).and_then(|mut back| {
        let same = crypto::ct_eq(&back, &hex);
        crypto::wipe(&mut back);
        if same {
            Ok(())
        } else {
            Err("the sealed credential did not read back as the key".to_string())
        }
    });
    crypto::wipe(&mut hex);
    let checked = checked.and_then(|_| std::fs::File::open(&new).and_then(|f| f.sync_all()).map_err(|e| format!("{}: {}", new, db::master::reason(&e))));
    checked.and_then(|_| std::fs::rename(&new, &final_path).map_err(|e| format!("{}: {}", final_path, db::master::reason(&e)))).inspect_err(|_| {
        let _ = std::fs::remove_file(&new);
    })?;
    if let Some(d) = Path::new(&final_path).parent() {
        kitcli::sync_dir(d);
    }
    Ok(())
}

/// Restarts the installed unit (root); a test's scratch layout names another program through a debug-only variable.
fn restart_unit() -> Result<(), String> {
    use std::process::{Command, Stdio};
    let program = if kitcli::SEAMS_HONOURED { std::env::var_os("TFMD_SYSTEMCTL").filter(|v| !v.is_empty()) } else { None };
    let program = program.unwrap_or_else(|| "systemctl".into());
    // section 13 item 6: a start limit hit by earlier restarts must not leave the rotation waiting - the rotation's restart is deliberate
    let _ = Command::new(&program).args(["reset-failed", "tfmd"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    let st = Command::new(&program).args(["restart", "tfmd"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map_err(|e| format!("systemctl could not be run: {}", db::master::reason(&e)))?;
    if st.success() {
        Ok(())
    } else {
        Err(format!("`systemctl restart tfmd` did not work (exit status {})", st.code().map_or("none".to_string(), |c| c.to_string())))
    }
}

/// A server is running on this data directory: its administration socket answers.
fn server_up(data: &Path) -> bool {
    std::fs::read_to_string(data.join(crate::local::DISCOVERY_FILE)).ok().map(|s| PathBuf::from(s.trim())).is_some_and(|p| std::os::unix::net::UnixStream::connect(p).is_ok())
}

/// Waits for the server to go away and come back (its administration socket answers again), when one was running.
fn wait_for_server(data: &Path, installed: bool, pid: Option<u64>) -> bool {
    // the server's process is gone (a failed finish, a kill): there is nothing to wait for (item 12)
    let gone = || !installed && pid.is_some_and(|p| !Path::new(&format!("/proc/{}", p)).exists());
    let up = || server_up(data);
    let t0 = std::time::Instant::now();
    // it stops first (the discovery file goes), unless the unit's restart already finished before we looked
    while up() && !gone() && t0.elapsed().as_secs() < if installed { 2 } else { 120 } {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let t1 = std::time::Instant::now();
    while !up() {
        if t1.elapsed().as_secs() > 900 || gone() {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    true
}

/// The secret of a new kit, opened here from the record the system made (the sealed bytes only crossed the socket).
fn open_record(a: &Args, master: &SecretKey, rec: &auth::kit::RecoveryRecord) -> Result<(Secret, SecretKey), String> {
    let kf = db::keyfile::read_v2(&db::Paths::of(&a.data_dir().join(auth::SYSTEM_NAME)), master).map_err(|e| format!("the system key file: {}", e))?;
    let purpose = db::purpose_key(kf.field_root.key(), &kf.db_id, "kit-wrap");
    recovery::unwrap_secret(&purpose, &rec.kit_id, &rec.sealed).ok_or_else(|| "the new recovery secret could not be opened with this machine's master key".to_string())
}

/// What `--new-kit` made: its id, number and how it was proven kept (None: made, not proven).
struct NewKit {
    id: String,
    no: u32,
    via: Option<&'static str>,
    written: Option<PathBuf>,
}

/// The new kit, before anything else is written (K20, section 11 item 6): the secret made by the system, written to the file or shown on
/// the terminal, and at the levels `passphrase` and `paper` typed back.  Any refusal leaves the old kit and key untouched.
fn make_new_kit(a: &Args, master: &SecretKey, new_master_id: &str, level: &str, json: bool) -> Result<NewKit, (i32, String)> {
    let out = a.opt("kit-out");
    let sealed = a.flag("passphrase");
    let terminal_out = out.is_none();
    if terminal_out && (json || !oslayer::is_terminal(1)) {
        return Err((if json { 2 } else { 1 }, "the new recovery key is shown only on a terminal, and standard output is not one (or --format json was asked): use --kit-out FILE to write it to a new file".to_string()));
    }
    // a sealed kit file: the passphrase is read and checked FIRST (line 2 of a pipe, after the word), so a refusal makes nothing
    let pass = if sealed { Some(db::sealedkit::entry::making().map_err(|m| (1, format!("{}. Nothing was made", m)))?) } else { None };
    let offsite = kitcli::note_verb(a, "kit-note", "level", &[]).ok().and_then(|j| j.str("offsite_folder").map(PathBuf::from));
    let relaxed = level == "stick" || level == "open";
    let kit_file = match out {
        Some(o) => Some(kitcli::create_kit_file(a, o, relaxed, offsite).map_err(|m| (1, m))?),
        None => None,
    };
    let named = kit_file.as_ref().map(|k| k.named.clone());
    let cleanup = |named: &Option<PathBuf>| {
        if let Some(n) = named {
            let _ = std::fs::remove_file(n);
        }
    };
    let j = note(a, "kit-new", &[]).map_err(|m| {
        cleanup(&named);
        (1, m)
    })?;
    let rec = j.get("record").and_then(auth::kit::RecoveryRecord::from_json).ok_or_else(|| {
        cleanup(&named);
        (1, "the system database's answer was not understood".to_string())
    })?;
    let made_ms = j.str("made_at").and_then(db::backup::names::ms_of_iso).unwrap_or_else(db::backup::names::ms_now);
    let (secret, k) = open_record(a, master, &rec).map_err(|m| {
        cleanup(&named);
        (1, m)
    })?;
    let p = secret.paper();
    drop(secret);
    let text = kit_text(&p, &rec.kit_id, rec.kit_no, new_master_id, made_ms, terminal_out);
    // the kit is made: the file written, fsynced and READ BACK before any line is read from standard input
    if let Some(kf) = kit_file {
        let written = match &pass {
            Some(pass) => match db::sealedkit::seal(pass, text.as_bytes()) {
                Ok(bytes) => kf.write_bytes(&bytes, true),
                Err(r) => {
                    kf.remove();
                    wipe_string(text);
                    return Err((1, format!("{}. Nothing was made", r.message())));
                }
            },
            None => kf.write_bytes(text.as_bytes(), true),
        };
        wipe_string(text);
        if let Err(m) = written {
            return Err((1, m));
        }
        if let Err(m) = note(a, "kit-made", &[("kit-id", &rec.kit_id), ("where", "file"), ("sealed", if sealed { "true" } else { "false" })]) {
            cleanup(&named);
            return Err((1, m));
        }
    } else {
        note(a, "kit-made", &[("kit-id", &rec.kit_id), ("where", "terminal"), ("sealed", "false")]).map_err(|m| (1, m))?;
        print!("\x1b[?1049h\x1b[H\x1b[2J{}\nPress Enter when you have copied it to paper (the screen is then cleared): ", text);
        let _ = std::io::Write::flush(&mut std::io::stdout());
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        wipe_string(text);
        print!("\x1b[2J\x1b[3J\x1b[H\x1b[?1049l");
        let _ = std::io::Write::flush(&mut std::io::stdout());
        println!("The new recovery key (kit id {}, kit {}) was shown once.", rec.kit_id, rec.kit_no);
    }
    drop(p);
    let mut via = None;
    if level == "passphrase" || level == "paper" {
        // typed back as written: three tries at a terminal, one line from a pipe
        let tries = if oslayer::is_terminal(0) { 3 } else { 1 };
        let mut proved = false;
        for _ in 0..tries {
            match read_key() {
                Got::Key(typed) => {
                    let ok = recovery::derive(&typed, &rec.params).is_ok_and(|kk| crypto::ct_eq(kk.as_bytes(), k.as_bytes()));
                    if ok {
                        proved = true;
                        break;
                    }
                    oslayer::errln!("tfmd key: that is not the new recovery key as it was made");
                }
                Got::Bad(_, m) => oslayer::errln!("tfmd key: {}", m),
            }
        }
        if !proved {
            cleanup(&named);
            return Err((1, "the new recovery key was not typed back: nothing was rotated and the master key is unchanged (the paper just made is void)".to_string()));
        }
        let nonce = kitcli::note_verb(a, "kit-note", "nonce", &[]).ok().and_then(|n| n.str("nonce").map(str::to_string)).ok_or((1, "no nonce was given".to_string()))?;
        let bytes: Vec<u8> = (0..nonce.len() / 2).map(|i| u8::from_str_radix(&nonce[i * 2..i * 2 + 2], 16).unwrap_or(0)).collect();
        let proof = crypto::to_hex(&recovery::proof(&k, &rec.kit_id, &bytes));
        let src = if sealed { "sealed_file" } else { "paper" };
        note(a, "kit-kept", &[("kit-id", &rec.kit_id), ("nonce", &nonce), ("proof", &proof), ("source", src)]).map_err(|m| (1, m))?;
        via = Some(if sealed { "sealed_file" } else { "paper" });
    }
    Ok(NewKit { id: rec.kit_id, no: rec.kit_no, via, written: named })
}

/// Section 12 item 2: the exclusive, non-blocking lock on the data directory itself (opened read-only, so no file is made) that makes one
/// `tfmd key rotate` at a time.  None when the directory cannot be opened (the later steps say why); Err when another holds it.
fn take_rotate_lock(data: &Path) -> Result<Option<std::fs::File>, String> {
    match std::fs::File::open(data) {
        Ok(d) if oslayer::try_lock_exclusive(&d) => Ok(Some(d)),
        Ok(_) => Err("another `tfmd key rotate` is running on this data directory. Nothing was made".to_string()),
        Err(_) => Ok(None),
    }
}

pub(crate) fn run_rotate(a: &Args) -> i32 {
    secret::harden_for_derivation();
    if let Some(m) = a.pos.get(1) {
        return usage("key", &format!("unexpected word {:?} after `rotate`: the key is never an argument", if m.len() > 40 || m.to_ascii_uppercase().starts_with("TFMD") { "(that)" } else { m.as_str() }));
    }
    let json = match json_format(a) {
        Ok(j) => j,
        Err(m) => return crate::admin::fail_or_usage("key", &m),
    };
    for o in ["kit-file"] {
        if a.opt(o).is_some() {
            return usage("key", &format!("--{} is not an option of `rotate`", o));
        }
    }
    if a.flag("recovery-key-stdin") {
        return usage("key", "--recovery-key-stdin is not an option of `rotate`: the new recovery key is typed back on standard input when the kit level asks for it");
    }
    let data = a.data_dir();
    let installed = installed_form(a);
    if installed && !may_seal() {
        return fail("key", "rotating the master key of an installed machine needs root (the credential is sealed and replaced): run it with sudo, naming `root`");
    }
    // usage errors (section 11 item 9; s16 item 1) come before anything is read from standard input
    let after_theft = a.flag("after-theft");
    let (pause, resume) = (a.flag("pause"), a.flag("resume"));
    if a.flag("revoke-tokens") && !after_theft {
        return usage("key", "--revoke-tokens ends every token, refresh token, code, device code and OAuth client secret: it goes with --after-theft only. Nothing was made");
    }
    if after_theft && resume {
        return usage("key", "--after-theft starts the remedy and --resume goes on with one that waits: they are not said together. Nothing was made");
    }
    if pause && resume {
        return usage("key", "--pause asks a rotation to wait and --resume lets it go on: they are not said together. Nothing was made");
    }
    if pause && !after_theft && (a.flag("new-kit") || a.opt("kit-out").is_some() || a.flag("passphrase")) {
        return usage("key", "--pause goes with --after-theft (start, and wait at the first database boundary) or stands alone (asks a running rotation after a theft to wait at its next boundary); a routine rotation or --new-kit is not made in steps. Nothing was made");
    }
    if a.flag("passphrase") && a.opt("kit-out").is_none() {
        return usage("key", "--passphrase seals the kit file that --kit-out writes: say `--new-kit --kit-out FILE --passphrase`. Nothing was made");
    }
    if (a.opt("kit-out").is_some() || a.flag("passphrase")) && !a.flag("new-kit") && !after_theft && !pause {
        return usage("key", "--kit-out and --passphrase write the NEW recovery key that `--new-kit` makes: a routine rotation keeps the kit you hold, so there is no kit to write. Nothing was made");
    }
    if (a.flag("new-kit") || after_theft) && a.opt("kit-out").is_none() && json {
        return usage("key", "--format json is not offered with the terminal print of the new recovery key (a key is not data): use --kit-out FILE. Nothing was made");
    }
    // `--pause` alone (s16 item 1) starts nothing: it only ASKS a running after-theft to wait, so it does not take the one-at-a-time lock of the
    // rotation it asks (nor does `key status`)
    if pause && !after_theft {
        return theft_pause_alone(a);
    }
    // section 12 item 2: one `tfmd key rotate` at a time - an exclusive, non-blocking lock on the data directory itself (opened read-only;
    // no file is made), taken before the status is read or a word is, and held until this command ends
    let _one_at_a_time = match take_rotate_lock(&data) {
        Ok(l) => l,
        Err(m) => return fail("key", &m),
    };
    if resume {
        return resume_run(a, json, installed);
    }
    if after_theft {
        return run_after_theft(a, json, installed);
    }
    if installed && !server_up(&data) {
        return fail("key", "the service is not running: an installed machine rotates its master key through the running service, which loads the new credential when the unit restarts. Start it (`systemctl start tfmd`) and run this again. Nothing was made");
    }
    if installed {
        if let Err(m) = check_unit_imports_next() {
            return fail("key", &m);
        }
    }
    let new_kit = a.flag("new-kit");
    // the word (rows 9, 28): the first line of standard input, or typed at a terminal after the sentence
    let master = match kitcli::master_key(a) {
        Ok(k) => k,
        Err(m) => return fail("key", &format!("could not get this installation's master key: {}", m)),
    };
    let st = match note(a, "status", &[]) {
        Ok(j) => j,
        Err(m) => return fail("key", &m),
    };
    if let Some(r) = st.get("active").filter(|r| !matches!(r, Json::Null)) {
        return fail("key", &format!("a rotation (to generation {}) is {} already: `tfmd key status` says where it stands, `tfmd key rotate --resume` finishes it", r.num("to").unwrap_or(0), r.str("state").unwrap_or("")));
    }
    let files = rotation::scan_key_files(&data);
    let live: Vec<&rotation::KeyFileInfo> = files.iter().filter(|k| k.live).collect();
    let sent = sentence(live.len(), new_kit, st.num("new_kit_backups").unwrap_or(0));
    if oslayer::is_terminal(0) {
        oslayer::errln!("{}", sent);
        eprint!("Type ROTATE to go on: ");
    } else {
        oslayer::errln!("{}", sent);
    }
    match read_word() {
        Some(w) if w == "ROTATE" => {}
        _ => return fail("key", "the word ROTATE was not typed: nothing was made"),
    }
    // the status again, after the word and under the lock: a rotation that began while the word was awaited refuses this one
    let st = match note(a, "status", &[]) {
        Ok(j) => j,
        Err(m) => return fail("key", &m),
    };
    if let Some(r) = st.get("active").filter(|r| !matches!(r, Json::Null)) {
        return fail("key", &format!("a rotation (to generation {}) is {} already: `tfmd key status` says where it stands, `tfmd key rotate --resume` finishes it", r.num("to").unwrap_or(0), r.str("state").unwrap_or("")));
    }
    // the refusals before anything is made (row 16)
    for k in &live {
        if k.v1 {
            return fail("key", &format!("{} is a database in storage format 1: `tfmd db migrate {}` first. Nothing was made", k.path.display(), k.path.file_stem().map_or(String::new(), |s| s.to_string_lossy().into_owned())));
        }
    }
    let me = rotation::id_text(&master);
    for k in files.iter().filter(|k| !k.v1) {
        if k.id() != me {
            return fail("key", &format!("{} is sealed under another master key (id {}) than this installation's ({}): it cannot be opened, so nothing is rotated. Nothing was made", k.path.display(), k.id(), me));
        }
        if db::keyfile::read_v2(&db::Paths::of(&k.base()), &master).is_err() {
            return fail("key", &format!("{} cannot be opened with this installation's master key. Nothing was made", k.path.display()));
        }
    }
    match kitcli::opens_system(&data, &master) {
        Ok(true) => {}
        Ok(false) => return fail("key", "the master key is not the one that opens the system key file. Nothing was made"),
        Err(m) => return fail("key", &m),
    }
    let root = db::backup::root_of(&data);
    for k in &live {
        if let Err(e) = db::backup::lock(&root, &k.name) {
            return fail("key", &format!("{}: {}. Nothing was made", k.name, e));
        }
    }
    let total: u64 = files.iter().map(|k| std::fs::metadata(&k.path).map_or(0, |m| m.len())).sum();
    let want = total.saturating_mul(2) + 1_048_576;
    if let Some(free) = free_bytes(&data) {
        if free < want {
            return fail("key", &format!("too little space to re-seal the key files: {} bytes are needed and {} are free where the data is. Nothing was made", want, free));
        }
    }
    let to = st.num("next_generation").unwrap_or(0) as u32;
    if to < 2 {
        return fail("key", "the next master key generation could not be told");
    }
    let level = st.str("level").unwrap_or("stick").to_string();
    // a stale incoming key of an earlier attempt that never began is removed
    let f = key_file_path(a);
    let next = next_key_path(&f);
    if !installed && !rotation::remove_incoming(&data, &f, &next, false) {
        return fail("key", &format!("{} is a master key that is still needed (or cannot be read), so it is not replaced: `tfmd key status` says where a rotation stands. Nothing was made", next.display()));
    }
    if installed && !remove_installed_next(&data, false) {
        return fail("key", &format!("{} is a master key that is still needed (or cannot be read), so it is not replaced: `tfmd key status` says where a rotation stands. Nothing was made", credential_path(true)));
    }
    // the new master key: in this process' memory only until its credential is written
    let new = SecretKey::generate();
    let new_id = rotation::id_text(&new);
    // 1. the kit, per level, before anything is written (K20): proven before the key is used
    let mut kit: Option<NewKit> = None;
    if new_kit {
        match make_new_kit(a, &master, &new_id, &level, json) {
            Ok(k) => kit = Some(k),
            Err((c, m)) => {
                oslayer::errln!("tfmd key: {}", m);
                return c;
            }
        }
    }
    // 2. the new credential, read back
    let wrote = if installed { seal_credential(&new, true) } else { kitcli::write_key_file(&next, &new) };
    if let Err(m) = wrote {
        return fail("key", &format!("the new master key could not be written ({}): nothing was rotated", m));
    }
    // 3. the system is told the generation, the id and the kind only
    let toarg = to.to_string();
    let no = kit.as_ref().map(|k| k.no.to_string());
    let mut kv: Vec<(&str, &str)> = vec![("to", &toarg), ("key-id", &new_id), ("kind", "routine")];
    if installed {
        kv.push(("where", "unit"));
    }
    if let (Some(k), Some(n)) = (&kit, &no) {
        kv.push(("new-kit-id", &k.id));
        kv.push(("new-kit-no", n));
    }
    let was_up = server_up(&data);
    let began = match note(a, "begin", &kv) {
        Ok(j) => j,
        Err(m) => {
            // the key just written is removed through the guard like every incoming key (nothing names it: no key file is sealed under it)
            if installed {
                remove_installed_next(&data, false);
            } else {
                rotation::remove_incoming(&data, &f, &next, false);
            }
            return fail("key", &format!("{}: nothing was rotated", m));
        }
    };
    drop(new);
    // 4. the one restart
    let server = began.get("restart") == Some(&Json::Bool(true));
    // installed, a running unit is restarted (the service loads the new credential itself); with no server running the next open of the
    // data - this command's own, below - does the work
    if installed && (was_up || server) {
        if let Err(m) = restart_unit() {
            oslayer::errln!("tfmd key: {}: the rotation is journaled and waits; `tfmd key rotate --resume` finishes it", m);
            return 2;
        }
    }
    if (server || was_up) && (installed || server) {
        wait_for_server(&data, installed, began.num("pid"));
    }
    finish_run(a, json, installed, kit, Some(to))
}

/// After the restart: the rotation is driven by whoever opens the data (the server's start, or this very call with no server); this reads
/// where it stands, removes the old key and tells the system it is gone.
fn finish_run(a: &Args, json: bool, installed: bool, kit: Option<NewKit>, to: Option<u32>) -> i32 {
    let f = key_file_path(a);
    let next = next_key_path(&f);
    let mut st = None;
    for _ in 0..2400 {
        match note(a, "status", &[]) {
            Ok(j) => {
                let state = j.get("active").and_then(|r| r.str("state")).map(str::to_string);
                match state.as_deref() {
                    Some("removing") | None => {
                        st = Some(j);
                        break;
                    }
                    Some(_) => std::thread::sleep(std::time::Duration::from_millis(250)),
                }
            }
            Err(m) => {
                oslayer::errln!("tfmd key: {}", m);
                oslayer::errln!("tfmd key: the rotation stopped part way: it is journaled, `tfmd key status` says where, and the next start of the server or `tfmd key rotate --resume` finishes it");
                return 2;
            }
        }
    }
    let Some(st) = st else {
        oslayer::errln!("tfmd key: the rotation has not finished in time: `tfmd key status` says where it stands; `tfmd key rotate --resume` finishes it");
        return 2;
    };
    let latest = st.get("latest").cloned().unwrap_or(Json::Null);
    if matches!(latest, Json::Null) {
        return fail("key", "no rotation was ever started here: there is nothing to resume");
    }
    if let Some(Json::Null) | None = st.get("active") {
        if to.is_none() && latest.str("state") != Some("finished") {
            return fail("key", "no rotation is running: nothing to resume (`tfmd key status` says where the last one stands)");
        }
        // nothing is left to remove: finished already, or abandoned
        if latest.str("state") == Some("abandoned") || to.is_some_and(|t| latest.num("to") != Some(t as u64)) {
            // through the guard, like every removal of an incoming key (section 13 item 4: the installed `tfmd.master.next` too)
            let gone = if installed { remove_installed_next(&a.data_dir(), false) } else { rotation::remove_incoming(&a.data_dir(), &f, &next, false) };
            if gone {
                oslayer::errln!("tfmd key: the rotation was abandoned before any key file was re-sealed: nothing changed, and the new key was removed");
            } else {
                oslayer::errln!("tfmd key: the rotation was abandoned before any key file was re-sealed: nothing changed, and the new key was NOT removed (see above)");
            }
            return 2;
        }
    } else {
        // 6. the old key goes: `tfmd.master.next` becomes `tfmd.master` (installed), `F.next` is renamed over `F` (the development form)
        if installed {
            let new_id = st.get("active").and_then(|r| r.str("key_id")).unwrap_or("").to_string();
            if let Err(m) = finish_installed(&new_id) {
                oslayer::errln!("tfmd key: {}: the old key is not taken away and the rotation is not finished: it is journaled and waits; `tfmd key status` says where it stands, `tfmd key rotate --resume` goes on", m);
                return 2;
            }
        } else {
            // section 12 item 3: `F.next` goes over `F` only when it is the new key, and the rotation finishes only when `F` is
            let new_id = st.get("active").and_then(|r| r.str("key_id")).unwrap_or("").to_string();
            if next.exists() && rotation::key_file_is(&next, &new_id) {
                if let Err(e) = std::fs::rename(&next, &f) {
                    oslayer::errln!("tfmd key: {}: {}", f.display(), db::master::reason(&e));
                    return 2;
                }
                if let Some(d) = f.parent() {
                    kitcli::sync_dir(&if d.as_os_str().is_empty() { PathBuf::from(".") } else { d.to_path_buf() });
                }
            }
            if !rotation::key_file_is(&f, &new_id) {
                oslayer::errln!("tfmd key: the key file {} does not hold the new master key (id {}), so the old key is not taken away and the rotation is not finished: it is journaled and waits; `tfmd key status` says where it stands", f.display(), new_id);
                return 2;
            }
        }
        if let Err(m) = note(a, "finish", &[]) {
            oslayer::errln!("tfmd key: {}", m);
            return 2;
        }
    }
    let st2 = match note(a, "status", &[]) {
        Ok(j) => j,
        Err(m) => return fail("key", &m),
    };
    let mut answer = st2.get("latest").cloned().unwrap_or(Json::Null);
    // `credential` and the kit's way of being kept are the command's to say
    if let Json::Obj(members) = &mut answer {
        for (k, v) in members.iter_mut() {
            if k == "credential" {
                *v = Json::Bool(installed);
            }
            if k == "kit" {
                if let (Json::Obj(km), Some(nk)) = (v, kit.as_ref()) {
                    for (kk, vv) in km.iter_mut() {
                        if kk == "via" {
                            *vv = match (nk.via, &nk.written) {
                                (Some(v), _) => jx::s(v),
                                (None, Some(_)) => jx::s("file"),
                                (None, None) => jx::s("paper"),
                            };
                        }
                        if kk == "state" && nk.via.is_none() {
                            *vv = jx::s("made");
                        }
                    }
                }
            }
        }
    }
    if json {
        oslayer::outln!("{}", answer.to_text());
    } else {
        oslayer::outln!(
            "master key rotated: generation {} to {} (key id {} replaced {}); {} databases; recovery kit {}",
            answer.num("from").unwrap_or(0),
            answer.num("to").unwrap_or(0),
            answer.str("key_id").unwrap_or(""),
            answer.str("old_key_id").unwrap_or(""),
            match answer.get("databases") {
                Some(Json::Arr(d)) => d.len(),
                _ => 0,
            },
            if kit.is_some() { "new (the old paper is void)" } else { "kept (the paper you hold still opens every backup)" }
        );
        if let Some(Json::Arr(bs)) = answer.get("backups") {
            for b in bs {
                oslayer::outln!("  {}\tbackup {}", b.str("db").unwrap_or(""), b.str("stamp").unwrap_or(""));
            }
        }
        if kit.is_some() {
            if let Some(n) = answer.get("needed").and_then(|n| n.num("backups")) {
                oslayer::outln!("{} retained backups now need the old paper until they age out.", n);
            }
        }
    }
    0
}

// ---- tfmd key rotate --after-theft (R2b) ----------------------------------------------------------------------------------------------
//
// The order (s15 "Order of an after-theft", D1) - a wrong order is a total defect:
//  1. the refusals (row 16, every database), the word, the new master in memory, the NEW KIT made HERE (its secret, K and lock), the kit per the
//     owner's level, `DATA/recovery.lock` written under the NEW master and the NEW K;
//  2. the new credential (`F.next` / `tfmd.master.next`), read back; the server is told the generation, id and kind only;
//  3. ONE restart: every key file re-sealed and the system database's phases 1 and 2 - before the server listens (the system's `drive`);
//  4. only then the secret and K are sealed under the NEW system root's `kit-wrap` and handed over;
//  5. the credential finish: the old master leaves the machine;
//  6. the long phases (`continue`), `--pause` stopping only between databases; 7. the finish.

/// What the new kit is, kept in this process until it is handed over.
struct TheftKit {
    secret: Secret,
    k: SecretKey,
    params: db::recovery::Params,
    id: String,
    no: u32,
    /// How it was proven kept (`paper` / `sealed_file`), None when it was not asked (the level `stick`).
    proved: Option<&'static str>,
    written: Option<PathBuf>,
    sealed_file: bool,
    lock: Vec<u8>,
}

fn theft_sentence(n_dbs: usize, retained: u64, revoke: bool) -> String {
    format!(
        "This is the remedy after a theft: it makes a NEW master key for everything tfmd keeps and a NEW recovery key first (which you must keep: the paper you hold now becomes void), then a new database key and a new field root for each of {} databases - their files are rebuilt, one database at a time, and every encrypted value is sealed again - and new keys for tokens, second factors and AI providers. While a database's files are rebuilt (seconds; longer for a big one) writes to it are refused with a request to try again, and its bulk undos, pending bulk plans, approvals and record ETags lapse. The server stops and starts once, and people sign in again. The {} retained backups made before this are under the keys that were stolen: they stay until you remove them with `tfmd backup prune --retired`.{} The checklist of what you must do by hand (second factors, provider keys, passwords, the old backups) is kept by tfmd until it sees each done.",
        n_dbs,
        retained,
        if revoke { " Every token, refresh token, code, device code and OAuth client secret also ends now: an app sets a new secret." } else { "" }
    )
}

/// `DATA/recovery.lock` (K12): written new (0600), fsynced, renamed over the old, the directory fsynced.
fn write_lock_file(data: &Path, lock: &[u8]) -> Result<(), String> {
    write_lock_file_for(data, lock, crate::admin::data_owner_of(data))
}

/// As `write_lock_file`, the file given to `owner` (uid, gid) BEFORE it is renamed into place (section 13 item 12: run by root in an
/// installed data directory the file belongs to the service's user, who reads it at the kit handoff).
fn write_lock_file_for(data: &Path, lock: &[u8], owner: Option<(u32, u32)>) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let path = data.join(auth::kit::LOCK_FILE);
    let tmp = data.join(format!("{}.new", auth::kit::LOCK_FILE));
    let _ = std::fs::remove_file(&tmp);
    let io = |e: std::io::Error| format!("{}: {}", path.display(), db::master::reason(&e));
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).map_err(io)?;
    f.write_all(lock).and_then(|_| f.sync_all()).map_err(io)?;
    if let Some((uid, gid)) = owner {
        oslayer::set_owner(&tmp, uid, gid).map_err(io)?;
    }
    std::fs::rename(&tmp, &path).map_err(io)?;
    kitcli::sync_dir(data);
    Ok(())
}

/// The new kit, made HERE (K14, D1): a new secret, a new salt, K, the kit id; the kit written or shown; at the levels `passphrase` and `paper`
/// typed back; the lock that opens `new` under it.  Any refusal leaves the old kit and key untouched and makes nothing.
#[allow(clippy::too_many_arguments)]
fn make_theft_kit(a: &Args, new: &SecretKey, new_id: &str, to: u32, kit_no: u32, level: &str, json: bool) -> Result<TheftKit, (i32, String)> {
    let out = a.opt("kit-out");
    let sealed = a.flag("passphrase");
    let terminal_out = out.is_none();
    if terminal_out && (json || !oslayer::is_terminal(1)) {
        return Err((if json { 2 } else { 1 }, "the new recovery key is shown only on a terminal, and standard output is not one (or --format json was asked): use --kit-out FILE to write it to a new file. Nothing was made".to_string()));
    }
    let pass = if sealed { Some(db::sealedkit::entry::making().map_err(|m| (1, format!("{}. Nothing was made", m)))?) } else { None };
    let offsite = kitcli::note_verb(a, "kit-note", "level", &[]).ok().and_then(|j| j.str("offsite_folder").map(PathBuf::from));
    let relaxed = level == "stick" || level == "open";
    let kit_file = match out {
        Some(o) => Some(kitcli::create_kit_file(a, o, relaxed, offsite).map_err(|m| (1, format!("{}. Nothing was made", m)))?),
        None => None,
    };
    let named = kit_file.as_ref().map(|k| k.named.clone());
    let cleanup = |named: &Option<PathBuf>| {
        if let Some(n) = named {
            let _ = std::fs::remove_file(n);
        }
    };
    let secret = Secret::generate();
    let params = db::recovery::Params::fresh();
    let k = recovery::derive(&secret, &params).map_err(|mib| {
        cleanup(&named);
        (1, format!("the recovery key cannot be derived here: {} MiB of memory are needed and could not be had. Nothing was made", mib))
    })?;
    let id = recovery::kit_id_text(&k);
    let made_ms = db::backup::names::ms_now();
    let p = secret.paper();
    let text = kit_text(&p, &id, kit_no, new_id, made_ms, terminal_out);
    drop(p);
    if let Some(kf) = kit_file {
        let written = match &pass {
            Some(pass) => match db::sealedkit::seal(pass, text.as_bytes()) {
                Ok(bytes) => kf.write_bytes(&bytes, true),
                Err(r) => {
                    kf.remove();
                    wipe_string(text);
                    return Err((1, format!("{}. Nothing was made", r.message())));
                }
            },
            None => kf.write_bytes(text.as_bytes(), true),
        };
        wipe_string(text);
        if let Err(m) = written {
            return Err((1, format!("{}. Nothing was made", m)));
        }
    } else {
        print!("\x1b[?1049h\x1b[H\x1b[2J{}\nPress Enter when you have copied it to paper (the screen is then cleared): ", text);
        let _ = std::io::Write::flush(&mut std::io::stdout());
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        wipe_string(text);
        print!("\x1b[2J\x1b[3J\x1b[H\x1b[?1049l");
        let _ = std::io::Write::flush(&mut std::io::stdout());
        println!("The new recovery key (kit id {}, kit {}) was shown once.", id, kit_no);
    }
    // typed back as written at the levels that ask (the key line is the line after the word and the passphrase)
    let mut proved = None;
    if level == "passphrase" || level == "paper" {
        let tries = if oslayer::is_terminal(0) { 3 } else { 1 };
        let mut ok = false;
        for _ in 0..tries {
            match read_key() {
                Got::Key(typed) => {
                    if recovery::derive(&typed, &params).is_ok_and(|kk| crypto::ct_eq(kk.as_bytes(), k.as_bytes())) {
                        ok = true;
                        break;
                    }
                    oslayer::errln!("tfmd key: that is not the new recovery key as it was made");
                }
                Got::Bad(_, m) => oslayer::errln!("tfmd key: {}", m),
            }
        }
        if !ok {
            cleanup(&named);
            return Err((1, "the new recovery key was not typed back: nothing was rotated and the master key is unchanged (the paper just made is void)".to_string()));
        }
        proved = Some(if sealed { "sealed_file" } else { "paper" });
    }
    let lock = recovery::make_lock(&k, &params, kit_no, new, to);
    Ok(TheftKit { secret, k, params, id, no: kit_no, proved, written: named, sealed_file: sealed, lock })
}

/// Step 4 (D1): the secret and K sealed under the NEW system root's `kit-wrap` - read from the system key file with the NEW master, in this
/// process - and handed over; then, when the kit was typed back, proven kept.
fn theft_handoff(a: &Args, new: &SecretKey, kit: &TheftKit) -> Result<(), String> {
    let kf = db::keyfile::read_v2(&db::Paths::of(&a.data_dir().join(auth::SYSTEM_NAME)), new).map_err(|e| format!("the system key file (under the new master key): {}", e))?;
    let purpose = db::purpose_key(kf.field_root.key(), &kf.db_id, "kit-wrap");
    let sealed = recovery::wrap_secret(&purpose, &kit.id, &kit.secret, &kit.k);
    let (no, ops, memory) = (kit.no.to_string(), kit.params.ops.to_string(), kit.params.memory.to_string());
    let (salt, b64) = (crypto::to_hex(&kit.params.salt), text::encode::base64url_encode(&sealed));
    note(
        a,
        "kit-handoff",
        &[("kit-id", &kit.id), ("kit-no", &no), ("salt", &salt), ("ops", &ops), ("memory", &memory), ("sealed-b64", &b64), ("where", if kit.written.is_some() { "file" } else { "terminal" }), ("sealed-file", if kit.sealed_file { "true" } else { "false" })],
    )?;
    if let Some(via) = kit.proved {
        let nonce = kitcli::note_verb(a, "kit-note", "nonce", &[]).ok().and_then(|n| n.str("nonce").map(str::to_string)).ok_or("no nonce was given")?;
        let bytes: Vec<u8> = (0..nonce.len() / 2).map(|i| u8::from_str_radix(&nonce[i * 2..i * 2 + 2], 16).unwrap_or(0)).collect();
        let proof = crypto::to_hex(&recovery::proof(&kit.k, &kit.id, &bytes));
        note(a, "kit-kept", &[("kit-id", &kit.id), ("nonce", &nonce), ("proof", &proof), ("source", via)])?;
    }
    Ok(())
}

/// Step 5: the old master leaves the machine - `F.next` renamed over `F` (development), `tfmd.master.next` sealed again as `tfmd.master`
/// (installed) - and only when the key that lands is the rotation's new key.
fn theft_credential_finish(a: &Args, installed: bool, new_id: &str) -> Result<(), String> {
    if installed {
        return finish_installed(new_id);
    }
    let f = key_file_path(a);
    let next = next_key_path(&f);
    if next.exists() && rotation::key_file_is(&next, new_id) {
        std::fs::rename(&next, &f).map_err(|e| format!("{}: {}", f.display(), db::master::reason(&e)))?;
        if let Some(d) = f.parent() {
            kitcli::sync_dir(&if d.as_os_str().is_empty() { PathBuf::from(".") } else { d.to_path_buf() });
        }
    }
    if !rotation::key_file_is(&f, new_id) {
        return Err(format!("the key file {} does not hold the new master key (id {})", f.display(), new_id));
    }
    Ok(())
}

/// The new master key of a rotation under way, loaded from where it waits (`F.next`, or the credential `tfmd.master.next`) or, once the credential
/// was finished, from where it is in use.
fn theft_load_new(a: &Args, installed: bool, key_id: &str) -> Result<SecretKey, String> {
    let candidates: Vec<Result<SecretKey, String>> = if installed {
        vec![open_credential(true), open_credential(false)]
    } else {
        let f = key_file_path(a);
        vec![db::master::load(&next_key_path(&f)), db::master::load(&f)]
    };
    candidates.into_iter().flatten().find(|k| rotation::id_text(k).eq_ignore_ascii_case(key_id)).ok_or_else(|| format!("the new master key (id {}) is not where it should be: neither the incoming key nor the key in use is it", key_id))
}

/// Waits (polling the status) until the rotation is at `kit`, or is no longer running.  Ok(Some(status)) at `kit` or later, Ok(None) when it
/// ended without getting there (abandoned).
fn wait_for_state(a: &Args, want: &[&str]) -> Result<Option<Json>, String> {
    for _ in 0..4800 {
        let j = note(a, "status", &[])?;
        match j.get("active").filter(|r| !matches!(r, Json::Null)) {
            None => return Ok(None),
            Some(r) => {
                if r.str("state").is_some_and(|s| want.contains(&s)) {
                    return Ok(Some(j.clone()));
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    Err("the rotation has not reached the next step in time: `tfmd key status` says where it stands; `tfmd key rotate --resume` goes on".to_string())
}

/// `tfmd key rotate --pause` alone: asks a running after-theft to wait at its next database boundary (exit 1 when none runs or it waits).
fn theft_pause_alone(a: &Args) -> i32 {
    match note(a, "pause", &[]) {
        Ok(_) => {
            oslayer::errln!("tfmd key: the rotation will wait at its next database boundary (never inside a database); `tfmd key rotate --resume` lets it go on");
            0
        }
        Err(m) => fail("key", &m),
    }
}

/// The checklist and the closing lines of an after-theft, as text.
fn theft_print_answer(a: &Args, json: bool, kit_via: Option<&'static str>, written: bool) -> i32 {
    let st = match note(a, "status", &[]) {
        Ok(j) => j,
        Err(m) => return fail("key", &m),
    };
    let mut answer = st.get("latest").cloned().unwrap_or(Json::Null);
    if let Json::Obj(members) = &mut answer {
        for (k, v) in members.iter_mut() {
            if k == "credential" {
                *v = Json::Bool(installed_form(a));
            }
            if let (true, Json::Obj(km)) = (k == "kit", &mut *v) {
                for (kk, vv) in km.iter_mut() {
                    if kk == "via" {
                        *vv = match (kit_via, written) {
                            (Some(via), _) => jx::s(via),
                            (None, true) => jx::s("file"),
                            (None, false) => jx::s("paper"),
                        };
                    }
                    if kk == "state" && kit_via.is_none() {
                        *vv = jx::s("made");
                    }
                }
            }
        }
    }
    if json {
        oslayer::outln!("{}", answer.to_text());
        return 0;
    }
    let finished = answer.str("state") == Some("finished");
    oslayer::outln!(
        "master key rotated after a theft: generation {} to {} (key id {} replaced {}); {} databases; a new recovery key was made (the old paper is void)",
        answer.num("from").unwrap_or(0),
        answer.num("to").unwrap_or(0),
        answer.str("key_id").unwrap_or(""),
        answer.str("old_key_id").unwrap_or(""),
        match answer.get("databases") {
            Some(Json::Arr(d)) => d.len(),
            _ => 0,
        }
    );
    if !finished {
        oslayer::outln!("The rotation is going on and waits at a database boundary: `tfmd key rotate --resume` lets it go on; `tfmd key status` says where it stands.");
        return 0;
    }
    if let Some(Json::Arr(bs)) = answer.get("backups") {
        for b in bs {
            oslayer::outln!("  {}\tbackup {}", b.str("db").unwrap_or(""), b.str("stamp").unwrap_or(""));
        }
    }
    oslayer::outln!("What is yours to do now (tfmd keeps this list and clears each item when it sees it done): every person with a second factor makes a new one; every provider key is replaced at the provider and here; every person signs in and changes the password; and the old backups are removed with `tfmd backup prune --retired` once the new ones are verified.");
    0
}

/// The long phases, to their end or to a pause: `continue` runs them where the system is (the server, or this very process); when another
/// runner in the server has them, this polls until the rotation ends or waits.
fn theft_run_to_end(a: &Args, json: bool, kit_via: Option<&'static str>, written: bool) -> i32 {
    loop {
        let r = match note(a, "continue", &[]) {
            Ok(r) => r,
            Err(m) => {
                oslayer::errln!("tfmd key: {}", m);
                oslayer::errln!("tfmd key: the rotation stopped part way: it is journaled, `tfmd key status` says where, and the next start of the server or `tfmd key rotate --resume` goes on");
                return 2;
            }
        };
        match r.str("run").unwrap_or("") {
            "finished" | "idle" | "paused" => return theft_print_answer(a, json, kit_via, written),
            "running" => {
                // a runner in the server has it: wait for the end, or for the next boundary it waits at
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    let st = match note(a, "status", &[]) {
                        Ok(j) => j,
                        Err(m) => {
                            oslayer::errln!("tfmd key: {}", m);
                            return 2;
                        }
                    };
                    match st.get("active").filter(|x| !matches!(x, Json::Null)) {
                        None => return theft_print_answer(a, json, kit_via, written),
                        Some(x) if x.get("paused") == Some(&Json::Bool(true)) => return theft_print_answer(a, json, kit_via, written),
                        Some(_) => {}
                    }
                }
            }
            "waiting" => {
                oslayer::errln!("tfmd key: the rotation waits: {}: `tfmd key status` says where it stands; `tfmd key rotate --resume` goes on", r.str("message").unwrap_or(""));
                return 2;
            }
            _ => {
                oslayer::errln!("tfmd key: the rotation stopped part way: {}: it is journaled, `tfmd key status` says where, and the next start of the server or `tfmd key rotate --resume` goes on", r.str("message").unwrap_or(""));
                return 2;
            }
        }
    }
}

/// `tfmd key rotate --after-theft [--pause] [--revoke-tokens]`.
fn run_after_theft(a: &Args, json: bool, installed: bool) -> i32 {
    let data = a.data_dir();
    let (pause, revoke) = (a.flag("pause"), a.flag("revoke-tokens"));
    if installed && !server_up(&data) {
        return fail("key", "the service is not running: an installed machine rotates its master key through the running service, which loads the new credential when the unit restarts. Start it (`systemctl start tfmd`) and run this again. Nothing was made");
    }
    if installed {
        if let Err(m) = check_unit_imports_next() {
            return fail("key", &m);
        }
    }
    let master = match kitcli::master_key(a) {
        Ok(k) => k,
        Err(m) => return fail("key", &format!("could not get this installation's master key: {}", m)),
    };
    let st = match note(a, "status", &[]) {
        Ok(j) => j,
        Err(m) => return fail("key", &m),
    };
    if let Some(r) = st.get("active").filter(|r| !matches!(r, Json::Null)) {
        return fail("key", &format!("a rotation (to generation {}) is {} already: `tfmd key status` says where it stands, `tfmd key rotate --resume` finishes it. Nothing was made", r.num("to").unwrap_or(0), r.str("state").unwrap_or("")));
    }
    // 1. the refusals, for EVERY database (row 16, s16 item 5), before the word
    let files = rotation::scan_key_files(&data);
    let me = rotation::id_text(&master);
    for k in files.iter().filter(|k| !k.v1) {
        if k.id() != me {
            return fail("key", &format!("{} is sealed under another master key (id {}) than this installation's ({}): it cannot be opened, so nothing is rotated. Nothing was made", k.path.display(), k.id(), me));
        }
    }
    match kitcli::opens_system(&data, &master) {
        Ok(true) => {}
        Ok(false) => return fail("key", "the master key is not the one that opens the system key file. Nothing was made"),
        Err(m) => return fail("key", &m),
    }
    let hook = std::env::var(db::backup::FREE_BYTES_ENV).ok().filter(|v| v.trim().parse::<u64>().is_ok());
    let mut kv: Vec<(&str, &str)> = Vec::new();
    if let Some(h) = hook.as_deref() {
        kv.push(("free-bytes", h));
    }
    match note(a, "refusals", &kv) {
        Ok(j) => {
            if let Some(m) = j.str("refused") {
                return fail("key", &format!("{}. Nothing was made", m));
            }
        }
        Err(m) => return fail("key", &m),
    }
    // the word (rows 9, 28)
    let sent = theft_sentence(st.num("databases").unwrap_or(0) as usize, st.num("new_kit_backups").unwrap_or(0), revoke);
    oslayer::errln!("{}", sent);
    if oslayer::is_terminal(0) {
        eprint!("Type ROTATE to go on: ");
    }
    match read_word() {
        Some(w) if w == "ROTATE" => {}
        _ => return fail("key", "the word ROTATE was not typed: nothing was made"),
    }
    // the status again, after the word and under the lock: a rotation that began while the word was awaited refuses this one
    let st = match note(a, "status", &[]) {
        Ok(j) => j,
        Err(m) => return fail("key", &m),
    };
    if let Some(r) = st.get("active").filter(|r| !matches!(r, Json::Null)) {
        return fail("key", &format!("a rotation (to generation {}) is {} already: `tfmd key status` says where it stands, `tfmd key rotate --resume` finishes it", r.num("to").unwrap_or(0), r.str("state").unwrap_or("")));
    }
    let to = st.num("next_generation").unwrap_or(0) as u32;
    if to < 2 {
        return fail("key", "the next master key generation could not be told");
    }
    let kit_no = st.num("new_kit_no").unwrap_or(1) as u32;
    let level = st.str("level").unwrap_or("stick").to_string();
    // a stale incoming key of an earlier attempt that never began is removed (through the guard)
    let f = key_file_path(a);
    let next = next_key_path(&f);
    if !installed && !rotation::remove_incoming(&data, &f, &next, false) {
        return fail("key", &format!("{} is a master key that is still needed (or cannot be read), so it is not replaced: `tfmd key status` says where a rotation stands. Nothing was made", next.display()));
    }
    if installed && !remove_installed_next(&data, false) {
        return fail("key", &format!("{} is a master key that is still needed (or cannot be read), so it is not replaced: `tfmd key status` says where a rotation stands. Nothing was made", credential_path(true)));
    }
    // the new master key: in this process' memory only until its credential is written
    let new = SecretKey::generate();
    let new_id = rotation::id_text(&new);
    // 1. the new kit, made HERE (K14, D1), per the owner's level
    let kit = match make_theft_kit(a, &new, &new_id, to, kit_no, &level, json) {
        Ok(k) => k,
        Err((c, m)) => {
            oslayer::errln!("tfmd key: {}", m);
            return c;
        }
    };
    let undo = |note_text: &str| {
        // nothing was rotated: the lock goes back to the kit in use FIRST (the guard keeps an incoming key that the lock names), then the
        // incoming key goes, through the guard
        let _ = note(a, "restore-lock", &[]);
        if installed {
            remove_installed_next(&data, false);
        } else {
            rotation::remove_incoming(&data, &f, &next, false);
        }
        // the paper just made is of a key nothing uses
        if let Some(w) = &kit.written {
            let _ = std::fs::remove_file(w);
        }
        note_text.to_string()
    };
    // the lock the new backups will carry: the NEW master under the NEW K, before the credential (a kill leaves a lock that opens to one of the two masters)
    if let Err(m) = write_lock_file(&data, &kit.lock) {
        if let Some(w) = &kit.written {
            let _ = std::fs::remove_file(w);
        }
        return fail("key", &format!("{}: nothing was rotated", undo(&format!("the recovery lock could not be written ({})", m))));
    }
    // 2. the new credential, read back
    let wrote = if installed { seal_credential(&new, true) } else { kitcli::write_key_file(&next, &new) };
    if let Err(m) = wrote {
        return fail("key", &format!("the new master key could not be written ({}): nothing was rotated ({})", m, undo("the lock went back")));
    }
    // 3. the system is told the generation, the id and the kind only
    let toarg = to.to_string();
    let no = kit.no.to_string();
    let mut kv: Vec<(&str, &str)> = vec![("to", &toarg), ("key-id", &new_id), ("kind", "after_theft"), ("new-kit-id", &kit.id), ("new-kit-no", &no), ("revoke", if revoke { "true" } else { "false" }), ("pause", if pause { "true" } else { "false" })];
    if installed {
        kv.push(("where", "unit"));
    }
    let was_up = server_up(&data);
    let began = match note(a, "begin", &kv) {
        Ok(j) => j,
        Err(m) => {
            undo("");
            return fail("key", &format!("{}: nothing was rotated", m));
        }
    };
    // 4. the one restart: every key file and the system database are done before the server listens
    let server = began.get("restart") == Some(&Json::Bool(true));
    if installed && (was_up || server) {
        if let Err(m) = restart_unit() {
            oslayer::errln!("tfmd key: {}: the rotation is journaled and waits; `tfmd key rotate --resume` goes on (type the new recovery key when asked)", m);
            return 2;
        }
    }
    if (server || was_up) && (installed || server) {
        wait_for_server(&data, installed, began.num("pid"));
    }
    let st = match wait_for_state(a, &["kit", "files", "values", "verifying", "backup", "removing"]) {
        Ok(Some(j)) => j,
        Ok(None) => {
            let gone = if installed { remove_installed_next(&data, false) } else { rotation::remove_incoming(&data, &f, &next, false) };
            oslayer::errln!("tfmd key: the rotation was abandoned before any key file was re-sealed: nothing changed, and the new key was {}", if gone { "removed" } else { "NOT removed (see above)" });
            return 2;
        }
        Err(m) => {
            oslayer::errln!("tfmd key: {}", m);
            return 2;
        }
    };
    // 4/5. the kit's secret sealed under the new system root and handed over, then the old master leaves the machine
    if st.get("active").and_then(|r| r.str("state")) == Some("kit") {
        if let Err(m) = theft_handoff(a, &new, &kit) {
            oslayer::errln!("tfmd key: the new recovery key could not be handed over ({}): the rotation is journaled and waits; `tfmd key rotate --resume` goes on (type the new recovery key when asked)", m);
            return 2;
        }
        if let Err(m) = theft_credential_finish(a, installed, &new_id) {
            oslayer::errln!("tfmd key: {}: the old key is not taken away and the rotation waits: it is journaled; `tfmd key rotate --resume` goes on", m);
            return 2;
        }
        if let Err(m) = note(a, "credential-done", &[]) {
            oslayer::errln!("tfmd key: {}", m);
            return 2;
        }
    }
    // 6. the long phases
    theft_run_to_end(a, json, kit.proved, kit.written.is_some())
}

/// `tfmd key rotate --resume`: a routine rotation that stopped is finished; an after-theft is gone on with from where it stands - at `kit` the
/// new kit is handed over (the recovery key typed again) and the credential finished, a waiting one is let go on, then the long phases run.
fn resume_run(a: &Args, json: bool, installed: bool) -> i32 {
    let st = match note(a, "status", &[]) {
        Ok(j) => j,
        Err(m) => return fail("key", &m),
    };
    let active = st.get("active").filter(|r| !matches!(r, Json::Null)).cloned();
    let Some(r) = active.filter(|r| r.str("kind") == Some("after_theft")) else {
        // nothing waits (s16 item 1, row 28): a FINISHED after-theft with no incoming key left is not run again, nothing is made
        let latest = st.get("latest").cloned().unwrap_or(Json::Null);
        let none_active = matches!(st.get("active"), None | Some(Json::Null));
        let leftover = if installed { std::fs::symlink_metadata(credential_path(true)).is_ok() } else { next_key_path(&key_file_path(a)).exists() };
        if none_active && latest.str("kind") == Some("after_theft") && latest.str("state") == Some("finished") && !leftover {
            return fail("key", "no rotation is waiting: the last after-theft rotation has finished, nothing was made (`tfmd key status` says where it stands)");
        }
        return finish_run(a, json, installed, None, None);
    };
    let key_id = r.str("key_id").unwrap_or("").to_string();
    if r.str("state") == Some("kit") {
        let new = match theft_load_new(a, installed, &key_id) {
            Ok(k) => k,
            Err(m) => return fail("key", &m),
        };
        // the new kit's secret is typed again when it was not handed over: it opens the lock this rotation wrote
        if r.get("kit_pending") == Some(&Json::Bool(true)) {
            let lock = match std::fs::read(a.data_dir().join(auth::kit::LOCK_FILE)).map_err(|e| e.to_string()).and_then(|b| recovery::read_lock(&b).map(|h| (b, h)).map_err(|e| e.message())) {
                Ok(x) => x,
                Err(m) => return fail("key", &format!("{}: {}", auth::kit::LOCK_FILE, m)),
            };
            oslayer::errln!("The new recovery key was not handed over before the rotation stopped: type it (the paper or the file you made) so it can be kept sealed.");
            let secret = match read_key() {
                Got::Key(s) => s,
                Got::Bad(_, m) => return fail("key", &m),
            };
            let k = match recovery::derive(&secret, &lock.1.params) {
                Ok(k) => k,
                Err(mib) => return fail("key", &format!("the recovery key cannot be derived here: {} MiB of memory are needed", mib)),
            };
            if !r.str("new_kit_id").is_some_and(|id| id.eq_ignore_ascii_case(&recovery::kit_id_text(&k))) || !recovery::open_lock(&lock.0, &k).is_ok_and(|m| crypto::ct_eq(m.as_bytes(), new.as_bytes())) {
                return fail("key", "that is not the new recovery key of this rotation: it does not open the lock the rotation wrote");
            }
            let kit = TheftKit { secret, k, params: lock.1.params, id: lock.1.kit_id_text(), no: lock.1.kit_no, proved: None, written: None, sealed_file: false, lock: lock.0 };
            if let Err(m) = theft_handoff(a, &new, &kit) {
                return fail("key", &format!("the new recovery key could not be handed over: {}", m));
            }
        }
        if let Err(m) = theft_credential_finish(a, installed, &key_id) {
            oslayer::errln!("tfmd key: {}: the old key is not taken away and the rotation waits: it is journaled; `tfmd key rotate --resume` goes on", m);
            return 2;
        }
        if let Err(m) = note(a, "credential-done", &[]) {
            oslayer::errln!("tfmd key: {}", m);
            return 2;
        }
    }
    if r.get("paused") == Some(&Json::Bool(true)) {
        if let Err(m) = note(a, "resume", &[]) {
            return fail("key", &m);
        }
    }
    theft_run_to_end(a, json, None, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_installed_credential_has_two_fixed_names_never_one_per_generation() {
        assert_eq!(credential_name(false), "tfmd.master");
        assert_eq!(credential_name(true), "tfmd.master.next");
    }

    /// R2b fix 3 item 4 (section 13 item 12): `DATA/recovery.lock`, made by root's `--after-theft`, is given to the data directory's owner
    /// BEFORE it is renamed into place - the service (another user) reads it at the kit handoff.
    #[test]
    fn the_recovery_lock_root_makes_is_given_to_the_data_directorys_owner_before_it_is_renamed_into_place() {
        use std::os::unix::fs::MetadataExt;
        let dir = std::path::PathBuf::from(format!("/home/don/vs/r2b-lockown-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let m = std::fs::metadata(&dir).unwrap();
        let lock = dir.join(auth::kit::LOCK_FILE);
        // the owner of a data directory is only given when root runs the command in a directory that is not root's
        assert_eq!(auth::kit::owner_to_give(&dir, Some(m.uid().max(1))), None);
        assert_eq!(auth::kit::owner_to_give(&dir, None), None);
        if m.uid() != 0 {
            assert_eq!(auth::kit::owner_to_give(&dir, Some(0)), Some((m.uid(), m.gid())));
        }
        // with the owner named, the file is theirs, 0600, and no `.new` is left
        write_lock_file_for(&dir, b"lock-one", Some((m.uid(), m.gid()))).unwrap();
        let f = std::fs::metadata(&lock).unwrap();
        assert_eq!((f.uid(), f.gid(), f.mode() & 0o777), (m.uid(), m.gid(), 0o600));
        assert!(!dir.join("recovery.lock.new").exists());
        if oslayer::effective_uid() == Some(0) {
            // root: really given away before the rename
            write_lock_file_for(&dir, b"lock-two", Some((4242, 4242))).unwrap();
            let f = std::fs::metadata(&lock).unwrap();
            assert_eq!((f.uid(), f.gid()), (4242, 4242));
        } else {
            // not root: giving a file to someone else fails, and the lock in place is untouched
            assert!(write_lock_file_for(&dir, b"lock-two", Some((m.uid() + 1, m.gid()))).is_err());
            assert_eq!(std::fs::read(&lock).unwrap(), b"lock-one");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn the_installed_form_seals_the_new_credential_through_systemd_creds_reads_it_back_and_restarts_the_unit() {
        use std::os::unix::fs::PermissionsExt;
        let _seams = kitcli::SEAM_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("tfmd-rotcli-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script = |name: &str, body: &str| {
            let p = dir.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{}\n", body)).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        // a stand-in for `systemd-creds`: "encrypt ... - OUT" copies standard input to OUT, "decrypt ... IN -" prints IN
        let creds = script("creds.sh", "case \"$1\" in encrypt) shift; for a; do out=\"$a\"; done; cat > \"$out\" ;; decrypt) shift; for a; do case \"$a\" in --name=*|-) ;; *) in=\"$a\" ;; esac; done; cat \"$in\" ;; esac");
        // a stand-in for `systemctl`: every call is logged, `show` answers what `show.out` holds
        let systemctl = script("systemctl.sh", &format!("echo \"$@\" >> {d}/systemctl.args; if [ \"$1\" = show ] && [ -f {d}/show.out ]; then cat {d}/show.out; fi", d = dir.display()));
        std::env::set_var("TFMD_SYSTEMD_CREDS", &creds);
        std::env::set_var("TFMD_SYSTEMCTL", &systemctl);
        std::env::set_var("TFMD_INSTALL_ROOT", &dir);
        let hex = |k: &SecretKey| format!("{}\n", crypto::to_hex(k.as_bytes()));
        let key = SecretKey::generate();
        seal_credential(&key, true).unwrap();
        let made = std::path::PathBuf::from(credential_path(true));
        assert!(made.ends_with("etc/credstore.encrypted/tfmd.master.next"), "{}", made.display());
        assert_eq!(std::fs::read_to_string(&made).unwrap(), hex(&key), "what the stand-in sealed reads back as the key");
        assert!(!std::path::Path::new(&format!("{}.new", made.display())).exists(), "no .new is left");
        assert!(credential_path(false).ends_with("etc/credstore.encrypted/tfmd.master"));
        // item 6: reset-failed comes before restart
        restart_unit().unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("systemctl.args")).unwrap(), "reset-failed tfmd\nrestart tfmd\n");

        // item 3: the finish seals `.next` again as `tfmd.master`, then removes it; a wrong key finishes nothing
        let (old, new) = (SecretKey::generate(), SecretKey::generate());
        let (cur, nxt) = (std::path::PathBuf::from(credential_path(false)), std::path::PathBuf::from(credential_path(true)));
        std::fs::write(&cur, hex(&old)).unwrap();
        std::fs::write(&nxt, hex(&new)).unwrap();
        assert!(finish_installed(&rotation::id_text(&SecretKey::generate())).is_err(), "not the record's key");
        assert!(nxt.exists() && std::fs::read_to_string(&cur).unwrap() == hex(&old), "nothing changed");
        finish_installed(&rotation::id_text(&new)).unwrap();
        assert_eq!(std::fs::read_to_string(&cur).unwrap(), hex(&new));
        assert!(!nxt.exists() && !std::path::Path::new(&format!("{}.new", cur.display())).exists());
        // a kill between the rename and the removal: both names hold the new key, the resume completes it
        std::fs::write(&nxt, hex(&new)).unwrap();
        finish_installed(&rotation::id_text(&new)).unwrap();
        assert!(!nxt.exists() && std::fs::read_to_string(&cur).unwrap() == hex(&new));
        // already finished: `tfmd.master` is the new key, `.next` absent
        finish_installed(&rotation::id_text(&new)).unwrap();
        assert!(finish_installed(&rotation::id_text(&old)).is_err());

        // item 4 and section 12 item 1, installed: the abandon removes `.next` only through the guard
        let data = dir.join("data");
        let m = SecretKey::generate();
        drop(auth::System::create(&data, &m, auth::Config { moderate_hash: false, ..auth::Config::default() }).unwrap());
        db::share::forget_dir(&data);
        std::fs::write(&nxt, hex(&SecretKey::generate())).unwrap();
        assert!(remove_installed_next(&data, false) && !nxt.exists(), "nothing names it: removed");
        std::fs::write(&nxt, hex(&m)).unwrap();
        std::fs::write(&cur, hex(&SecretKey::generate())).unwrap();
        assert!(!remove_installed_next(&data, false) && nxt.exists(), "the system key file is sealed under it: kept");
        std::fs::write(&cur, hex(&m)).unwrap();
        assert!(remove_installed_next(&data, false) && !nxt.exists(), "byte for byte the credential in use: removed");
        std::fs::write(&nxt, "damaged\n").unwrap();
        assert!(!remove_installed_next(&data, false) && nxt.exists(), "damaged is never removed");
        std::fs::write(&nxt, hex(&SecretKey::generate())).unwrap();
        assert!(!remove_installed_next(&data, true) && nxt.exists(), "an active record keeps it");
        let _ = std::fs::remove_file(&nxt);

        // item 5: a unit that does not import `tfmd.master.next` refuses the rotation, naming the two lines
        let unit = dir.join("etc/systemd/system/tfmd.service");
        std::fs::create_dir_all(unit.parent().unwrap()).unwrap();
        std::fs::write(&unit, "[Service]\nLoadCredentialEncrypted=tfmd.master:/etc/credstore.encrypted/tfmd.master\n").unwrap();
        let refused = check_unit_imports_next().unwrap_err();
        assert!(refused.contains("ImportCredential=tfmd.master") && refused.contains("ImportCredential=tfmd.master.next") && refused.contains("daemon-reload"), "{}", refused);
        std::fs::write(&unit, "[Service]\nImportCredential=tfmd.master\nImportCredential=tfmd.master.next\n").unwrap();
        check_unit_imports_next().unwrap();
        std::fs::write(&unit, "[Service]\n").unwrap();
        std::fs::write(dir.join("show.out"), "ImportCredential=tfmd.master tfmd.master.next\n").unwrap();
        check_unit_imports_next().unwrap();

        for v in ["TFMD_SYSTEMD_CREDS", "TFMD_SYSTEMCTL", "TFMD_INSTALL_ROOT"] {
            std::env::remove_var(v);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Section 13 item 13, installed: `tfmd.master.next.new` and `tfmd.master.new` are tidied through the guard.
    #[cfg(debug_assertions)]
    #[test]
    fn the_installed_temporary_credentials_are_tidied_through_the_guard_after_twenty_seconds() {
        use std::os::unix::fs::PermissionsExt;
        let _seams = kitcli::SEAM_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::path::PathBuf::from(format!("/home/don/vs/r1f5-tn{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("etc/credstore.encrypted")).unwrap();
        let creds = dir.join("creds.sh");
        std::fs::write(&creds, "#!/bin/sh\nfor a; do case \"$a\" in decrypt|--name=*|-) ;; *) in=\"$a\" ;; esac; done\ncat \"$in\"\n").unwrap();
        std::fs::set_permissions(&creds, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("TFMD_SYSTEMD_CREDS", &creds);
        std::env::set_var("TFMD_INSTALL_ROOT", &dir);
        let hex = |k: &SecretKey| format!("{}\n", crypto::to_hex(k.as_bytes()));
        let age = |p: &std::path::Path, secs: u64| {
            let f = std::fs::OpenOptions::new().write(true).open(p).unwrap();
            f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(secs)).unwrap();
        };
        let data = dir.join("data");
        let m = SecretKey::generate();
        drop(auth::System::create(&data, &m, auth::Config { moderate_hash: false, ..auth::Config::default() }).unwrap());
        db::share::forget_dir(&data);
        let (cur, nxt) = (std::path::PathBuf::from(credential_path(false)), std::path::PathBuf::from(credential_path(true)));
        let (cur_new, nxt_new) = (std::path::PathBuf::from(format!("{}.new", cur.display())), std::path::PathBuf::from(format!("{}.new", nxt.display())));
        std::fs::write(&cur, hex(&SecretKey::generate())).unwrap();
        // young: kept
        std::fs::write(&nxt_new, hex(&SecretKey::generate())).unwrap();
        assert!(!tidy_installed_new(&data, false) && nxt_new.exists(), "younger than 20 s");
        // old and nothing names it: removed
        age(&nxt_new, 30);
        assert!(tidy_installed_new(&data, false) && !nxt_new.exists());
        // the system key file is sealed under it: kept
        std::fs::write(&nxt_new, hex(&m)).unwrap();
        age(&nxt_new, 30);
        assert!(!tidy_installed_new(&data, false) && nxt_new.exists());
        // ... unless another credential holds the same key (a finish killed after the rename): removed
        std::fs::write(&cur, hex(&m)).unwrap();
        assert!(tidy_installed_new(&data, false) && !nxt_new.exists());
        // `tfmd.master.new` likewise; a damaged one is kept
        std::fs::write(&cur_new, "damaged\n").unwrap();
        age(&cur_new, 30);
        assert!(!tidy_installed_new(&data, false) && cur_new.exists());
        std::fs::write(&cur_new, hex(&SecretKey::generate())).unwrap();
        age(&cur_new, 30);
        assert!(tidy_installed_new(&data, false) && !cur_new.exists());
        for v in ["TFMD_SYSTEMD_CREDS", "TFMD_INSTALL_ROOT"] {
            std::env::remove_var(v);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Section 12 item 2: a second `tfmd key rotate` (or `--resume`) is refused at once, nothing made, the first one's `F.next` untouched.
    #[test]
    fn a_second_rotate_is_refused_at_once_while_the_first_holds_the_lock_and_makes_nothing() {
        use std::collections::{HashMap, HashSet};
        let _seams = kitcli::SEAM_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("tfmd-rotlock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (data, keys) = (root.join("data"), root.join("keys"));
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&keys).unwrap();
        let (f, next) = (keys.join("master.key"), keys.join("master.key.next"));
        kitcli::write_key_file(&f, &SecretKey::generate()).unwrap();
        let first = SecretKey::generate();
        kitcli::write_key_file(&next, &first).unwrap();
        let mine = std::fs::read(&next).unwrap();
        let args = |resume: bool| {
            let mut a = Args { pos: vec!["rotate".to_string()], opts: HashMap::new(), flags: HashSet::new() };
            a.opts.insert("data-dir".into(), vec![data.display().to_string()]);
            a.opts.insert("key-file".into(), vec![f.display().to_string()]);
            if resume {
                a.flags.insert("resume".into());
            }
            a
        };
        // the first one holds the lock (it is waiting at its word)
        let held = take_rotate_lock(&data).unwrap().expect("the first takes it");
        let again = take_rotate_lock(&data);
        assert!(again.as_ref().is_err_and(|m| m.contains("another `tfmd key rotate` is running")), "{:?}", again);
        for resume in [false, true] {
            oslayer::capture::begin(Vec::new(), "test");
            let code = run_rotate(&args(resume));
            let (out, err) = oslayer::capture::end();
            assert_eq!(code, 1, "{}", String::from_utf8_lossy(&err));
            assert!(out.is_empty() && String::from_utf8_lossy(&err).contains("another `tfmd key rotate` is running"), "{}", String::from_utf8_lossy(&err));
        }
        assert_eq!(std::fs::read(&next).unwrap(), mine, "the first one's F.next is untouched");
        let mut names: Vec<String> = std::fs::read_dir(&data).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert!(names.is_empty(), "no file, no record made in the data directory: {:?}", names);
        drop(held);
        assert!(take_rotate_lock(&data).unwrap().is_some(), "the lock ends with its holder");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_sentence_says_what_a_rotation_keeps_and_what_a_new_kit_voids() {
        let routine = sentence(3, false, 0);
        assert!(routine.contains("still opens every backup") && routine.contains("3 databases"));
        let strict = sentence(3, true, 7);
        assert!(strict.contains("void") && strict.contains("7 retained backups"));
    }

    #[test]
    fn every_sentence_of_row_11_says_that_people_sign_in_again_and_nothing_else_about_sessions() {
        for s in [sentence(3, false, 0), sentence(3, true, 7), theft_sentence(3, 2, false), theft_sentence(3, 2, true)] {
            assert!(s.contains("people sign in again"), "{}", s);
            assert_eq!(s.matches("session").count(), 0, "{}", s);
        }
    }
}
