// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Same-key sets (round C-SK, `cleanroom/shared/csk-same-key-names.md`): a named set of two or more files whose records correspond
//! one to one.  Each member joins by its id or by one of its `unique` fields; from any member every other member is reached by the
//! name the set gives it, with the dot (`CREDIT.CEILING`).
//!
//! A set is one record in the `CATALOG_STATE` keyspace, key `same-key/SET`:
//!
//! ```text
//! {"kind":"same-key/1","name":"CUST","members":[{"file":"CUSTOMERS","as":"CUSTOMERS"},
//!                                               {"file":"CUSTOMER_CREDIT","as":"CREDIT","by_fid":1}]}
//! ```
//!
//! A member with no `by_fid` joins by its id; with one, by the field of that stable id (a rename follows it).

use crate::jx::{self, Get};
use std::collections::BTreeMap;
use store::ks;
use text::json::Json;

/// The key prefix of a set's record in `CATALOG_STATE`.
pub const PREFIX: &str = "same-key/";
pub const KIND: &str = "same-key/1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkMember {
    pub file: String,
    /// The name the set gives the member (default: the file's name).
    pub name: String,
    /// The stable id of the joining field; None: the member's record id.
    pub by: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkSet {
    pub name: String,
    pub members: Vec<SkMember>,
}

/// One other member as a file reaches it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reach {
    pub set: String,
    /// The name the other member answers to.
    pub name: String,
    pub file: String,
    /// The other member's joining field (None: its id).
    pub by: Option<u32>,
    /// The reaching file's own joining field (None: its id).
    pub from_by: Option<u32>,
}

impl SkSet {
    pub fn member(&self, file: &str) -> Option<&SkMember> {
        self.members.iter().find(|m| m.file == file)
    }
}

pub fn record_key(set: &str) -> Vec<u8> {
    format!("{}{}", PREFIX, set).into_bytes()
}

pub fn encode(s: &SkSet) -> String {
    let members: Vec<Json> = s
        .members
        .iter()
        .map(|m| {
            let mut v = vec![("file", jx::s(&m.file)), ("as", jx::s(&m.name))];
            if let Some(b) = m.by {
                v.push(("by_fid", jx::n(b as u64)));
            }
            jx::obj(v)
        })
        .collect();
    jx::obj(vec![("kind", jx::s(KIND)), ("name", jx::s(&s.name)), ("members", Json::Arr(members))]).to_text()
}

pub fn decode(key: &[u8], bytes: &[u8]) -> Option<SkSet> {
    let j = text::json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    if j.str("kind") != Some(KIND) {
        return None;
    }
    let name = j.str("name")?.to_string();
    if key != record_key(&name).as_slice() {
        return None;
    }
    let mut members = Vec::new();
    if let Some(Json::Arr(a)) = j.get("members") {
        for x in a {
            let file = x.str("file")?.to_string();
            members.push(SkMember { name: x.str("as").unwrap_or(&file).to_string(), file, by: x.num("by_fid").map(|n| n as u32) });
        }
    }
    Some(SkSet { name, members })
}

/// Every set of the database, by name.
pub fn list(r: &dyn store::Rd) -> store::Result<BTreeMap<String, SkSet>> {
    let from = PREFIX.as_bytes().to_vec();
    let to = store::prefix_end(&from);
    let mut out = BTreeMap::new();
    for (k, v) in r.range(ks::CATALOG_STATE, Some(&from), to.as_deref(), store::Direction::Forward, None)? {
        if let Some(s) = decode(&k, &v) {
            out.insert(s.name.clone(), s);
        }
    }
    Ok(out)
}

impl crate::state::State {
    /// Every other member reachable from `file` by the sets it belongs to.
    pub fn same_key_reaches(&self, file: &str) -> Vec<Reach> {
        let mut out = Vec::new();
        for set in self.same_key.values() {
            let Some(me) = set.member(file) else { continue };
            for m in set.members.iter().filter(|m| m.file != file) {
                out.push(Reach { set: set.name.clone(), name: m.name.clone(), file: m.file.clone(), by: m.by, from_by: me.by });
            }
        }
        out
    }

    /// The member `name` of a set `file` belongs to (names compare without regard to case).
    pub fn same_key_reach(&self, file: &str, name: &str) -> Option<Reach> {
        self.same_key_reaches(file).into_iter().find(|r| r.name.eq_ignore_ascii_case(name))
    }

    /// The sets a file belongs to.
    pub fn same_key_sets_of(&self, file: &str) -> Vec<&SkSet> {
        self.same_key.values().filter(|s| s.member(file).is_some()).collect()
    }
}
