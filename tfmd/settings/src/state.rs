// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The records of the security STATE that is not configuration (`settings-design.md` 2): the
//! failures of a person's sign-in in a row and when the lock-out ends (`SIGNIN_STATE`), the same for
//! elevation (`ELEVATE_STATE`), and the last second-factor step accepted for a person and purpose
//! (`TOTP_STEPS`).  They change on every sign-in, so they are not on the user's record (the user's
//! audit history would churn) and not in the settings records (they are no choice of the
//! administrator).  One record per person (and purpose); a person with nothing to remember has none.

use text::json::{self, Json};

/// The failures in a row and when a lock ends, for sign-in or for elevation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Lock {
    pub failures: u32,
    /// When the lock ends, in milliseconds since the epoch; 0 for none.
    pub locked_until: u64,
}

impl Lock {
    pub fn is_clear(&self) -> bool {
        self.failures == 0 && self.locked_until == 0
    }
}

/// What a lock record says it is: sign-in or elevation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockKind {
    Signin,
    Elevate,
}

impl LockKind {
    fn tag(self) -> &'static str {
        match self {
            LockKind::Signin => "signin-state/1",
            LockKind::Elevate => "elevate-state/1",
        }
    }
}

/// The start of a stored lock record of `kind` (the keyspace's check).
pub fn lock_prefix(kind: LockKind) -> String {
    format!("{{\"kind\":\"{}\"", kind.tag())
}

pub fn encode_lock(kind: LockKind, l: &Lock) -> Vec<u8> {
    Json::Obj(vec![("kind".into(), Json::Str(kind.tag().into())), ("failures".into(), Json::Num(l.failures.to_string())), ("locked_until".into(), Json::Num(l.locked_until.to_string()))]).to_text().into_bytes()
}

pub fn decode_lock(kind: LockKind, bytes: &[u8]) -> Option<Lock> {
    let Json::Obj(items) = json::parse(std::str::from_utf8(bytes).ok()?).ok()? else { return None };
    let get = |k: &str| items.iter().find(|(n, _)| n == k).map(|(_, v)| v);
    if get("kind") != Some(&Json::Str(kind.tag().into())) {
        return None;
    }
    let num = |k: &str| match get(k) {
        Some(Json::Num(n)) => n.parse::<u64>().ok(),
        _ => None,
    };
    Some(Lock { failures: u32::try_from(num("failures")?).ok()?, locked_until: num("locked_until")? })
}

const TOTP_TAG: &str = "totp-step/1";

/// The start of a stored second-factor step record (the keyspace's check).
pub fn totp_prefix() -> String {
    format!("{{\"kind\":\"{}\"", TOTP_TAG)
}

pub fn encode_totp(step: u64) -> Vec<u8> {
    Json::Obj(vec![("kind".into(), Json::Str(TOTP_TAG.into())), ("step".into(), Json::Num(step.to_string()))]).to_text().into_bytes()
}

pub fn decode_totp(bytes: &[u8]) -> Option<u64> {
    let Json::Obj(items) = json::parse(std::str::from_utf8(bytes).ok()?).ok()? else { return None };
    let get = |k: &str| items.iter().find(|(n, _)| n == k).map(|(_, v)| v);
    if get("kind") != Some(&Json::Str(TOTP_TAG.into())) {
        return None;
    }
    match get("step") {
        Some(Json::Num(n)) => n.parse().ok(),
        _ => None,
    }
}

/// The key of a second-factor step: the purpose (`signin` or `elev`), a `/`, the person (a user's
/// name has no `/`).
pub fn totp_key(purpose: &str, user: &str) -> Vec<u8> {
    format!("{}/{}", purpose, user).into_bytes()
}

/// True when `key` is of the shape `totp_key` makes.
pub fn is_totp_key(key: &[u8]) -> bool {
    match key.iter().position(|b| *b == b'/') {
        Some(i) => matches!(&key[..i], b"signin" | b"elev") && i + 1 < key.len() && !key[i + 1..].contains(&b'/'),
        None => false,
    }
}

/// The record of the catalog's own state (`CATALOG_STATE`): the count of catalog changes (another
/// process that changed the catalog is noticed by comparing it) and the format of the text indexes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CatalogState {
    pub version: u64,
    /// The format of the text indexes: absent is 1 (keys of the bytes of the text), 2 the Unicode collation.
    pub index_format: Option<u64>,
}

const CATALOG_TAG: &str = "catalog-state/1";

/// The key of the one record of `CATALOG_STATE`.
pub const CATALOG_KEY: &[u8] = b"state";

pub fn catalog_prefix() -> String {
    format!("{{\"kind\":\"{}\"", CATALOG_TAG)
}

pub fn encode_catalog(c: &CatalogState) -> Vec<u8> {
    let mut items = vec![("kind".to_string(), Json::Str(CATALOG_TAG.into())), ("version".to_string(), Json::Num(c.version.to_string()))];
    if let Some(f) = c.index_format {
        items.push(("index_format".to_string(), Json::Num(f.to_string())));
    }
    Json::Obj(items).to_text().into_bytes()
}

pub fn decode_catalog(bytes: &[u8]) -> Option<CatalogState> {
    let Json::Obj(items) = json::parse(std::str::from_utf8(bytes).ok()?).ok()? else { return None };
    let get = |k: &str| items.iter().find(|(n, _)| n == k).map(|(_, v)| v);
    if get("kind") != Some(&Json::Str(CATALOG_TAG.into())) {
        return None;
    }
    let num = |k: &str| match get(k) {
        Some(Json::Num(n)) => n.parse::<u64>().ok(),
        _ => None,
    };
    Some(CatalogState { version: num("version")?, index_format: num("index_format") })
}
