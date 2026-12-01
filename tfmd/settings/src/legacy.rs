// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The settings as storage format 1 kept them, read ONLY by the move (`db::migrate`).  Format 1 held
//! every one in ONE keyspace (4, `SETTINGS`) under a dotted key whose value was a text:
//!
//! | key | what it was | where it goes |
//! |---|---|---|
//! | `setting.elevate.window_secs`, `setting.session.idle_secs`, `setting.session.absolute_secs`, `setting.http.max_body`, `setting.deployments.keep`, `setting.bulk.undo_days`, `setting.bulk.max_records`, `setting.table.count_cap`, `setting.table.min_count` | a system setting, in digits | the system settings record |
//! | `setting.db.NAME.FLAG` (`users_read_raw`, `developers_promote`, `apps_enabled`, `apps_paused`, `ai_enabled`, `api_enabled`: `1` or `0`; `report.printers`: JSON) | a switch of database NAME, kept in the SYSTEM database | held, then the settings record of database NAME |
//! | `setting.signin.fail.USER`, `setting.elev.fail.USER` (`count,until`), `setting.totp.signin.USER`, `setting.totp.elev.USER` | security state | the state records |
//! | `catalog.version`, `catalog.index_format` (8 bytes), `catalog.timezone`, `archive.seq` (8 bytes) | a database's own state | `CATALOG_STATE`, the database's settings record (`time_zone`), `JOURNAL_STATE` |
//!
//! The system database also held, in keyspace 20, the AI helper's limits (`limits`, a JSON object)
//! and each database's helper record (`db.NAME`, JSON): the first goes to the system settings
//! record, the second is held for database NAME like the switches.  Any other key is unknown to this
//! build and is kept whole in `QUARANTINE`.

use crate::{find, Def, Overrides, Scope, Value};
use text::json::{self, Json};

/// A system setting's key in format 1 (after `setting.`) and its name now.
pub const OLD_SYSTEM: &[(&str, &str)] = &[
    ("elevate.window_secs", "elevate_window_seconds"),
    ("session.idle_secs", "session_idle_seconds"),
    ("session.absolute_secs", "session_absolute_seconds"),
    ("http.max_body", "http_max_body"),
    ("deployments.keep", "deployments_keep"),
    ("bulk.undo_days", "bulk_undo_days"),
    ("bulk.max_records", "bulk_max_records"),
    ("table.count_cap", "table_count_cap"),
    ("table.min_count", "table_min_count"),
];

/// A database switch's key in format 1 (after `setting.db.NAME.`) and its name now.
pub const OLD_DB: &[(&str, &str)] = &[
    ("report.printers", "report_printers"),
    ("users_read_raw", "users_read_raw"),
    ("developers_promote", "developers_promote"),
    ("apps_enabled", "apps_enabled"),
    ("apps_paused", "apps_paused"),
    ("ai_enabled", "ai_enabled"),
    ("api_enabled", "api_enabled"),
];

/// The AI helper's limits in format 1 (keys of the `limits` object) and their names now.
pub const OLD_AI_LIMITS: &[(&str, &str)] = &[
    ("tokens_per_day", "ai_tokens_per_day"),
    ("request_bytes", "ai_request_bytes"),
    ("reply_bytes", "ai_reply_bytes"),
    ("timeout_secs", "ai_timeout_seconds"),
    ("max_answer_tokens", "ai_max_answer_tokens"),
    ("check_rounds", "ai_check_rounds"),
    ("egress_base", "ai_egress_base"),
];

/// What a key of format 1's settings keyspace is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    /// A system setting.
    System(&'static Def),
    /// A switch of database `database`, kept in the system database.
    Database { database: String, def: &'static Def },
    SigninFail(String),
    ElevFail(String),
    Totp { purpose: String, user: String },
    CatalogVersion,
    CatalogIndexFormat,
    CatalogTimezone,
    ArchiveSeq,
    Unknown,
}

/// Names a key of format 1's settings keyspace.
pub fn classify(key: &str) -> Key {
    match key {
        "catalog.version" => return Key::CatalogVersion,
        "catalog.index_format" => return Key::CatalogIndexFormat,
        "catalog.timezone" => return Key::CatalogTimezone,
        "archive.seq" => return Key::ArchiveSeq,
        _ => {}
    }
    let Some(rest) = key.strip_prefix("setting.") else { return Key::Unknown };
    if let Some((_, new)) = OLD_SYSTEM.iter().find(|(old, _)| *old == rest) {
        return find(new).map_or(Key::Unknown, Key::System);
    }
    if let Some(r) = rest.strip_prefix("db.") {
        for (flag, new) in OLD_DB {
            if let Some(db) = r.strip_suffix(&format!(".{}", flag)) {
                if !db.is_empty() {
                    return find(new).map_or(Key::Unknown, |def| Key::Database { database: db.to_string(), def });
                }
            }
        }
        return Key::Unknown;
    }
    if let Some(u) = rest.strip_prefix("signin.fail.") {
        return if u.is_empty() { Key::Unknown } else { Key::SigninFail(u.to_string()) };
    }
    if let Some(u) = rest.strip_prefix("elev.fail.") {
        return if u.is_empty() { Key::Unknown } else { Key::ElevFail(u.to_string()) };
    }
    if let Some(r) = rest.strip_prefix("totp.") {
        if let Some((purpose, user)) = r.split_once('.') {
            if matches!(purpose, "signin" | "elev") && !user.is_empty() {
                return Key::Totp { purpose: purpose.to_string(), user: user.to_string() };
            }
        }
    }
    Key::Unknown
}

/// Reads the value format 1 stored for `def`: a switch was `1` or `0`, a number its digits, a text itself.
/// Nothing is guessed: a value that is none of these, or lies outside the setting's range, is an error.
pub fn old_value(def: &Def, raw: &[u8]) -> Result<Value, String> {
    let text = std::str::from_utf8(raw).map_err(|_| format!("{} holds bytes that are not text", def.name))?;
    match def.ty {
        crate::Ty::Bool => match text {
            "1" => Ok(Value::Bool(true)),
            "0" => Ok(Value::Bool(false)),
            other => Err(format!("{} is {:?}: format 1 stored a switch as 1 or 0", def.name, other)),
        },
        _ => def.parse(text).map_err(|m| format!("{} is {:?}: {}", def.name, text, m)),
    }
}

/// `count,until` of an elevation lock in format 1.
pub fn old_elevate(raw: &[u8]) -> Option<(u32, u64)> {
    let t = std::str::from_utf8(raw).ok()?;
    let (c, u) = t.split_once(',')?;
    Some((c.parse().ok()?, u.parse().ok()?))
}

/// A sign-in failure count of format 1.
pub fn old_count(raw: &[u8]) -> Option<u32> {
    std::str::from_utf8(raw).ok()?.parse().ok()
}

/// A second-factor step of format 1.
pub fn old_step(raw: &[u8]) -> Option<u64> {
    std::str::from_utf8(raw).ok()?.parse().ok()
}

/// What a key of the AI helper's keyspace (20) of format 1 is, among the two that are settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiKey {
    Limits,
    Database(String),
    /// Providers, standing texts and usage: not settings.
    Other,
}

pub fn classify_ai(key: &str) -> AiKey {
    if key == "limits" {
        AiKey::Limits
    } else if let Some(db) = key.strip_prefix("db.").filter(|d| !d.is_empty()) {
        AiKey::Database(db.to_string())
    } else {
        AiKey::Other
    }
}

/// The system settings the helper's `limits` record held, each checked.  Err lists every problem.
pub fn ai_limits(raw: &[u8]) -> Result<Vec<(&'static Def, Value)>, Vec<String>> {
    let Some(Json::Obj(items)) = std::str::from_utf8(raw).ok().and_then(|t| json::parse(t).ok()) else {
        return Err(vec!["the AI helper's limits are not a JSON object".to_string()]);
    };
    let mut out = Vec::new();
    let mut problems = Vec::new();
    for (k, v) in &items {
        let Some((_, new)) = OLD_AI_LIMITS.iter().find(|(old, _)| old == k) else {
            problems.push(format!("the AI helper's limits name {:?}, which is not a limit", k));
            continue;
        };
        let def = find(new).expect("in the table");
        match def.from_json(v) {
            Ok(v) => out.push((def, v)),
            Err(m) => problems.push(format!("the AI helper's limit {}: {}", k, m)),
        }
    }
    if problems.is_empty() {
        Ok(out)
    } else {
        Err(problems)
    }
}

/// The database settings the helper's record of one database held, each checked.
pub fn ai_database(raw: &[u8]) -> Result<Vec<(&'static Def, Value)>, String> {
    let Some(Json::Obj(items)) = std::str::from_utf8(raw).ok().and_then(|t| json::parse(t).ok()) else {
        return Err("the AI helper's record of the database is not a JSON object".to_string());
    };
    let mut out = Vec::new();
    for (k, v) in &items {
        let (name, value) = match (k.as_str(), v) {
            ("enabled", Json::Bool(b)) => ("helper_enabled", Value::Bool(*b)),
            ("provider" | "allow_outside", Json::Null) => continue,
            ("provider", Json::Str(s)) => ("helper_provider", Value::Text(s.clone())),
            ("allow_outside", Json::Str(s)) => ("helper_allow_outside", Value::Text(s.clone())),
            (other, _) => return Err(format!("the AI helper's record of the database holds {:?}, which is not what it keeps", other)),
        };
        let def = find(name).expect("in the table");
        match def.from_json(&value.to_json()) {
            Ok(v) => out.push((def, v)),
            Err(m) => return Err(format!("the AI helper's record of the database: {}", m)),
        }
    }
    Ok(out)
}

// ---- what the system database holds for a database that has not moved ---------------------------------

/// The old rows of one database's switches, held in the system database until that database has
/// moved: `(old key, old value)` - `setting.db.NAME.FLAG` of keyspace 4, and `ai.db.NAME` for the
/// helper's record of keyspace 20.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub database: String,
    pub rows: Vec<(String, String)>,
}

const HELD_TAG: &str = "held/1";

pub fn held_prefix() -> String {
    format!("{{\"kind\":\"{}\"", HELD_TAG)
}

pub fn encode_held(h: &Held) -> Vec<u8> {
    let rows = h.rows.iter().map(|(k, v)| Json::Obj(vec![("key".into(), Json::Str(k.clone())), ("value".into(), Json::Str(v.clone()))])).collect();
    Json::Obj(vec![("kind".into(), Json::Str(HELD_TAG.into())), ("database".into(), Json::Str(h.database.clone())), ("rows".into(), Json::Arr(rows))]).to_text().into_bytes()
}

pub fn decode_held(bytes: &[u8]) -> Option<Held> {
    let Json::Obj(items) = json::parse(std::str::from_utf8(bytes).ok()?).ok()? else { return None };
    let get = |k: &str| items.iter().find(|(n, _)| n == k).map(|(_, v)| v);
    if get("kind") != Some(&Json::Str(HELD_TAG.into())) {
        return None;
    }
    let Some(Json::Str(database)) = get("database") else { return None };
    let Some(Json::Arr(rows)) = get("rows") else { return None };
    let mut out = Vec::new();
    for r in rows {
        let Json::Obj(m) = r else { return None };
        let g = |k: &str| m.iter().find(|(n, _)| n == k).and_then(|(_, v)| if let Json::Str(s) = v { Some(s.clone()) } else { None });
        out.push((g("key")?, g("value")?));
    }
    Some(Held { database: database.clone(), rows: out })
}

/// The database a held old key is about, and its new setting: None for a key that is not a switch.
fn held_setting(key: &str, raw: &str) -> Result<Vec<(&'static Def, Value)>, String> {
    if let Some(db) = key.strip_prefix("ai.db.") {
        let _ = db;
        return ai_database(raw.as_bytes());
    }
    match classify(key) {
        Key::Database { def, .. } => old_value(def, raw.as_bytes()).map(|v| vec![(def, v)]),
        _ => Err(format!("{} is not a switch of a database", key)),
    }
}

/// The settings record a database takes from the rows held for it: its overrides, and what could not
/// be read (each problem names the old key).  A row of the same setting twice is a problem.
pub fn db_overrides(rows: &[(String, String)]) -> (Overrides, Vec<String>) {
    let mut o = Overrides::new();
    let mut seen: Vec<&'static str> = Vec::new();
    let mut problems = Vec::new();
    for (k, v) in rows {
        match held_setting(k, v) {
            Ok(list) => {
                for (def, val) in list {
                    if seen.contains(&def.name) {
                        problems.push(format!("{}: {} is held twice", k, def.name));
                        continue;
                    }
                    seen.push(def.name);
                    debug_assert_eq!(def.scope, Scope::Database);
                    o.set(def, val);
                }
            }
            Err(m) => problems.push(format!("{}: {}", k, m)),
        }
    }
    (o, problems)
}
