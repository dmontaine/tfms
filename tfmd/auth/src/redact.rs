// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! What the system database's audit trail may show of a stored record. A credential has no place
//! in an audit trail: an entry says that a password or second factor was set or changed, never
//! its value.
//!
//! This is an allow-list keyed by record kind (the keyspace). A field of a user or token record
//! that is not named here is shown as `(withheld)`, so a field added later cannot leak by
//! default. The credential fields are shown as `(secret)` when the write left them as they were
//! and `(secret changed)` when it did not. The same function runs when an entry is written
//! (`System::open` installs it on the audit journal) and when one is read (the audit routes), so
//! entries written before it existed are redacted in what is returned; stored entries are never
//! rewritten, because the hash chain is over them.

use crate::jx::Get;
use crate::system::TOKENS_KS;
use journal::audit::{Action, Entry};
use store::ks;
use text::json::{self, Json};

/// Fields of a user record that may appear as they are.
const USER_SHOWN: [&str; 12] = ["name", "display", "state", "created", "last_signin", "admin", "ai", "api", "kind", "owner", "locked_until", "grants"];
/// Credential fields of a user record: the sign-in hash, the admin hash, the sealed second factor.
const USER_SECRET: [&str; 3] = ["hash", "admin_hash", "totp"];
/// Fields of a token record that may appear as they are.
const TOKEN_SHOWN: [&str; 9] = ["id", "name", "user", "db", "role", "created", "expires", "revoked", "scopes"];
/// Credential fields of a token record: the keyed hash of its secret.
const TOKEN_SECRET: [&str; 1] = ["hash"];

pub const SECRET: &str = "(secret)";
pub const SECRET_CHANGED: &str = "(secret changed)";
pub const WITHHELD: &str = "(withheld)";

fn withheld() -> Option<Vec<u8>> {
    Some(WITHHELD.as_bytes().to_vec())
}

/// One side of a record, reduced to what may be shown; `other` is the opposite side (to tell a
/// credential that was left alone from one that changed).
fn side(this: &[u8], other: Option<&[u8]>, shown: &[&str], secret: &[&str]) -> Option<Vec<u8>> {
    let parse = |b: &[u8]| std::str::from_utf8(b).ok().and_then(|t| json::parse(t).ok());
    let Some(Json::Obj(items)) = parse(this) else { return withheld() };
    let other = other.and_then(parse);
    let out: Vec<(String, Json)> = items
        .iter()
        .map(|(k, v)| {
            let shown_value = if shown.contains(&k.as_str()) {
                v.clone()
            } else if secret.contains(&k.as_str()) {
                match v {
                    Json::Null => Json::Null,
                    Json::Str(s) if s.starts_with("(secret") => v.clone(),
                    _ => match other.as_ref().and_then(|o| o.get(k)) {
                        Some(o) if o == v => Json::Str(SECRET.to_string()),
                        _ => Json::Str(SECRET_CHANGED.to_string()),
                    },
                }
            } else {
                Json::Str(WITHHELD.to_string())
            };
            (k.clone(), shown_value)
        })
        .collect();
    Some(Json::Obj(out).to_text().into_bytes())
}

fn record(e: &mut Entry, shown: &[&str], secret: &[&str]) {
    let (b, a) = (e.before.take(), e.after.take());
    e.before = b.as_deref().and_then(|x| side(x, a.as_deref(), shown, secret));
    e.after = a.as_deref().and_then(|x| side(x, b.as_deref(), shown, secret));
}

/// The entry as an audit trail may hold or show it. Idempotent. Only the changes of stored
/// records are rewritten; the events (sign-ins, grants, token and password changes) already
/// carry plain text.
pub fn redact_entry(mut e: Entry) -> Entry {
    if !matches!(e.action, Action::Write | Action::Delete) || e.file == 0 {
        return e;
    }
    match e.file {
        ks::USERS => record(&mut e, &USER_SHOWN, &USER_SECRET),
        TOKENS_KS => record(&mut e, &TOKEN_SHOWN, &TOKEN_SECRET),
        _ => {
            e.before = e.before.as_ref().and(withheld());
            e.after = e.after.as_ref().and(withheld());
        }
    }
    e
}
