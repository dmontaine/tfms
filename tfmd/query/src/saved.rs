// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Saved select lists (query design section 7): `SELECT ... TO name SAVE` keeps a list of ids
//! in the database itself (the `LIST_HEADERS` and `LIST_CHUNKS` keyspaces, not the catalog),
//! bound to its file, until it is deleted. A list belongs to its owner (a user). The header is a
//! record (audited when it is written or deleted); the ids are kept in chunks that are part of
//! the same commit.  A header's key is `owner NUL name`, a chunk's `owner NUL name NUL number`.

use crate::lists::ListData;
use catalog::jx::Get;
use std::sync::Arc;
use store::{ks, Direction};
use text::json::{self, Json};
use txn::Session;

const CHUNK: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub owner: String,
    pub name: String,
    pub file: String,
    pub count: usize,
    pub created_ms: u64,
    /// The id of the held result this list was kept from: a kept list keeps its id and gains its name.
    pub id: String,
}

fn header_key(owner: &str, name: &str) -> Vec<u8> {
    let mut k = owner.as_bytes().to_vec();
    k.push(0);
    k.extend_from_slice(name.to_ascii_lowercase().as_bytes());
    k
}

fn chunk_prefix(owner: &str, name: &str) -> Vec<u8> {
    let mut k = header_key(owner, name);
    k.push(0);
    k
}

/// A list name: 1 to 128 characters, no control characters, no dot (the dot means "a member
/// of", so a name holds none; the move to storage format 2 renamed the saved lists that had one).
pub fn valid_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > limits::LIST_NAME_CHARS || name.chars().any(|c| c.is_control()) {
        return Err(format!("a list name has 1 to {} characters and no control characters", limits::LIST_NAME_CHARS));
    }
    if name.contains('.') {
        return Err(format!("{} holds a dot: the dot means only \"a member of\", so a list name has none (write {})", name, name.replace('.', "_")));
    }
    Ok(())
}

fn parse_header(owner: &str, name: &str, v: &[u8]) -> Option<Saved> {
    let j = json::parse(std::str::from_utf8(v).ok()?).ok()?;
    let num = |k: &str| match j.get(k) {
        Some(Json::Num(n)) => n.parse::<u64>().ok(),
        _ => None,
    };
    let file = match j.get("file") {
        Some(Json::Str(s)) => s.clone(),
        _ => return None,
    };
    let id = match j.get("id") {
        Some(Json::Str(s)) => s.clone(),
        _ => String::new(),
    };
    Some(Saved { owner: owner.to_string(), name: name.to_string(), file, count: num("count")? as usize, created_ms: num("created_ms").unwrap_or(0), id })
}

/// The kept list of `owner` that is named `key` or has the result id `key` (what a kept list is called by, before and after a restart).
pub fn find(r: &dyn store::Rd, owner: &str, key: &str) -> Result<Option<Saved>, String> {
    Ok(names(r, Some(owner))?.into_iter().find(|s| s.name.eq_ignore_ascii_case(key) || (!s.id.is_empty() && s.id == key)))
}

/// Keeps `data` as the saved list `name` of `owner`, replacing one of that name; `result_id` is the id of the held result it was kept
/// from (a kept list keeps its id and gains its name). Joins the session's transaction (the caller commits).
pub fn save(s: &mut Session, owner: &str, name: &str, data: &ListData, result_id: &str) -> Result<(), String> {
    valid_name(name)?;
    if owner.contains('\0') {
        return Err("an owner name holds a NUL".into());
    }
    remove_chunks(s, owner, name)?;
    let prefix = chunk_prefix(owner, name);
    for (n, chunk) in data.ids.chunks(CHUNK).enumerate() {
        let mut v = Vec::new();
        for id in chunk {
            v.extend_from_slice(&(id.len() as u32).to_be_bytes());
            v.extend_from_slice(id);
        }
        let mut k = prefix.clone();
        k.extend_from_slice(&(n as u32).to_be_bytes());
        s.put_raw(ks::LIST_CHUNKS, &k, Some(&v)).map_err(|e| e.to_string())?;
    }
    let created = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let header = Json::Obj(vec![("file".into(), Json::Str(data.file.clone())), ("count".into(), Json::Num(data.ids.len().to_string())), ("created_ms".into(), Json::Num(created.to_string())), ("id".into(), Json::Str(result_id.to_string()))]);
    s.write(ks::LIST_HEADERS, &header_key(owner, name), header.to_text().as_bytes()).map_err(|e| e.to_string())
}

fn remove_chunks(s: &mut Session, owner: &str, name: &str) -> Result<(), String> {
    let prefix = chunk_prefix(owner, name);
    let end = store::prefix_end(&prefix);
    let rows = s.range(ks::LIST_CHUNKS, Some(&prefix), end.as_deref(), Direction::Forward, None).map_err(|e| e.to_string())?;
    for (k, _) in rows {
        s.put_raw(ks::LIST_CHUNKS, &k, None).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The saved list `name` of `owner`.
pub fn load(r: &dyn store::Rd, owner: &str, name: &str) -> Result<Option<ListData>, String> {
    let Some(h) = r.get(ks::LIST_HEADERS, &header_key(owner, name)).map_err(|e| e.to_string())? else { return Ok(None) };
    let Some(info) = parse_header(owner, name, &h) else { return Err(format!("the saved list {} is damaged", name)) };
    let prefix = chunk_prefix(owner, name);
    let end = store::prefix_end(&prefix);
    let mut ids: Vec<Vec<u8>> = Vec::with_capacity(info.count);
    for (_, v) in r.range(ks::LIST_CHUNKS, Some(&prefix), end.as_deref(), Direction::Forward, None).map_err(|e| e.to_string())? {
        let mut i = 0;
        while i + 4 <= v.len() {
            let n = u32::from_be_bytes([v[i], v[i + 1], v[i + 2], v[i + 3]]) as usize;
            i += 4;
            let id = v.get(i..i + n).ok_or_else(|| format!("the saved list {} is damaged", name))?;
            ids.push(id.to_vec());
            i += n;
        }
    }
    if ids.len() != info.count {
        return Err(format!("the saved list {} is damaged: {} ids, its header says {}", name, ids.len(), info.count));
    }
    Ok(Some(ListData { file: info.file, ids: Arc::new(ids) }))
}

/// The saved lists of `owner` (every owner's when None), by owner then name.
pub fn names(r: &dyn store::Rd, owner: Option<&str>) -> Result<Vec<Saved>, String> {
    let mut prefix = Vec::new();
    if let Some(o) = owner {
        prefix.extend_from_slice(o.as_bytes());
        prefix.push(0);
    }
    let end = store::prefix_end(&prefix);
    let mut out = Vec::new();
    for (k, v) in r.range(ks::LIST_HEADERS, Some(&prefix), end.as_deref(), Direction::Forward, None).map_err(|e| e.to_string())? {
        let rest = &k[..];
        let Some(z) = rest.iter().position(|b| *b == 0) else { continue };
        let (o, n) = (String::from_utf8_lossy(&rest[..z]).into_owned(), String::from_utf8_lossy(&rest[z + 1..]).into_owned());
        if let Some(s) = parse_header(&o, &n, &v) {
            out.push(s);
        }
    }
    Ok(out)
}

/// Deletes the saved list; false when there was none.
pub fn delete(s: &mut Session, owner: &str, name: &str) -> Result<bool, String> {
    let hk = header_key(owner, name);
    if s.read(ks::LIST_HEADERS, &hk).map_err(|e| e.to_string())?.is_none() {
        return Ok(false);
    }
    remove_chunks(s, owner, name)?;
    s.delete(ks::LIST_HEADERS, &hk).map_err(|e| e.to_string())?;
    Ok(true)
}
