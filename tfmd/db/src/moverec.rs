// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The move record: what a database keeps of its move from storage format 1, in the write-once
//! record `move` of the `MOVE_RECORD` keyspace.
//!
//! The audit journal is copied by the move, not rewritten (its hash chain is over the stored
//! bytes): an entry made before the move keeps its format-1 body - a file NUMBER of format 1
//! (the keyspace the file had) and, for a record of a file with encrypted fields, format-1 sealed
//! values (`e1:`, bound to the database's name, the file's old keyspace number and the field's
//! position).  This record holds what is needed to read them:
//!
//! * `audit_last_v1` - the number of the last entry that is a format-1 entry (the move's own
//!   entries come after it, and every later one is a format-2 entry);
//! * for each file: its id (what its name and number have become), its name and keyspace in
//!   format 1, its keyspace now, and its fields' positions with their field ids and key ids;
//! * `v1_names` - the names the format-1 keys may have been derived under (the database's name
//!   when it was moved, and the one its key file records, which differs after a rename).
//!
//! `MoveRecord::open_v1` is the read-only opener of the old sealed values.  Nothing here writes.

use crate::keys::field_key_v1;
use catalog::jx::{self, Get};
use crypto::SecretKey;
use record::enc::FieldError;
use text::json::Json;

pub const KIND: &str = "move/1";

/// One field's position, ids and whether it was encrypted at the move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovedField {
    pub pos: u32,
    /// The field's id; 0 for a position no field described.
    pub fid: u32,
    pub encrypted: bool,
    /// The id a sealed value is bound to (format 2).
    pub key_fid: u32,
}

/// One file as the move saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovedFileRec {
    /// The file's id (`file/1.id`).
    pub id: String,
    /// The name the file had in format 1 (it may have a dot, which format 2 writes `_`).
    pub v1_name: String,
    /// The keyspace its records had in format 1: what the old audit entries call the file.
    pub v1_ks: u32,
    /// The keyspace its records have now.
    pub ks: u32,
    pub fields: Vec<MovedField>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveRecord {
    pub v1_names: Vec<String>,
    pub audit_last_v1: u64,
    pub files: Vec<MovedFileRec>,
    /// The old switches the system database held for this database, which the move took into its
    /// settings record: `(old key, old value)`.  A restore from the old files makes the same
    /// settings record from them (the move cannot find them again once the system database has
    /// released its holding record).
    pub held: Vec<(String, String)>,
}

impl MoveRecord {
    /// The record as it is stored (it starts `{"kind":"move/1"`, which the keyspace checks).
    pub fn to_text(&self) -> String {
        let files = self
            .files
            .iter()
            .map(|f| {
                jx::obj(vec![
                    ("id", jx::s(&f.id)),
                    ("v1_name", jx::s(&f.v1_name)),
                    ("v1_ks", jx::n(f.v1_ks as u64)),
                    ("ks", jx::n(f.ks as u64)),
                    (
                        "fields",
                        Json::Arr(
                            f.fields
                                .iter()
                                .map(|x| jx::obj(vec![("pos", jx::n(x.pos as u64)), ("fid", jx::n(x.fid as u64)), ("encrypted", jx::b(x.encrypted)), ("key_fid", jx::n(x.key_fid as u64))]))
                                .collect(),
                        ),
                    ),
                ])
            })
            .collect();
        let held = self.held.iter().map(|(k, v)| jx::obj(vec![("key", jx::s(k)), ("value", jx::s(v))])).collect();
        jx::obj(vec![("kind", jx::s(KIND)), ("v1_names", jx::arr_s(self.v1_names.iter().map(|s| s.as_str()))), ("audit_last_v1", jx::n(self.audit_last_v1)), ("files", Json::Arr(files)), ("held", Json::Arr(held))]).to_text()
    }

    pub fn parse(bytes: &[u8]) -> Option<MoveRecord> {
        let j = text::json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
        if j.str("kind") != Some(KIND) {
            return None;
        }
        let mut files = Vec::new();
        if let Some(Json::Arr(a)) = j.get("files") {
            for x in a {
                let mut fields = Vec::new();
                if let Some(Json::Arr(fs)) = x.get("fields") {
                    for y in fs {
                        fields.push(MovedField { pos: y.num("pos")? as u32, fid: y.num("fid")? as u32, encrypted: y.boolean("encrypted")?, key_fid: y.num("key_fid")? as u32 });
                    }
                }
                files.push(MovedFileRec { id: x.str("id")?.to_string(), v1_name: x.str("v1_name")?.to_string(), v1_ks: x.num("v1_ks")? as u32, ks: x.num("ks")? as u32, fields });
            }
        }
        let mut held = Vec::new();
        if let Some(Json::Arr(a)) = j.get("held") {
            for x in a {
                held.push((x.str("key")?.to_string(), x.str("value")?.to_string()));
            }
        }
        Some(MoveRecord { v1_names: j.strs("v1_names")?, audit_last_v1: j.num("audit_last_v1")?, files, held })
    }

    /// The file that had the format-1 keyspace `v1_ks`.
    pub fn file_by_v1_ks(&self, v1_ks: u32) -> Option<&MovedFileRec> {
        self.files.iter().find(|f| f.v1_ks == v1_ks)
    }

    /// The id of the file an audit entry is about, when the entry is a format-1 entry (number
    /// `seq` is not after `audit_last_v1`): its `file` is a format-1 keyspace number.  None for a
    /// later entry (its number is the file's keyspace now) or a number no moved file had.
    pub fn file_of_old_entry(&self, seq: u64, entry_file: u32) -> Option<&MovedFileRec> {
        if seq > self.audit_last_v1 {
            return None;
        }
        self.file_by_v1_ks(entry_file)
    }

    /// Opens a sealed value of storage format 1 (`e1:`) - a field of a record in the audit's old
    /// before / after bodies - with the keys format 1 derived: `v1_ks` is the file's keyspace in
    /// format 1 and `pos` the field's position.  The name the keys were derived under is tried
    /// in turn (a renamed database).  Read-only: nothing seals with a format-1 key any more.
    pub fn open_v1(&self, root: &SecretKey, v1_ks: u32, pos: u32, record_id: &[u8], stored: &[u8]) -> Result<Vec<u8>, FieldError> {
        let mut last = FieldError::Authentication;
        // the id the writer used: as the entry holds it, or in NFC or NFD (a record stored in NFD)
        let ids = [record_id.to_vec(), crate::dates::nfc_id(record_id), std::str::from_utf8(record_id).map(|s| text::normalize::nfd(s).into_bytes()).unwrap_or_default()];
        for name in &self.v1_names {
            for id in &ids {
                match record::enc::open_field(&field_key_v1(root, name, v1_ks, pos), id, pos as usize, stored) {
                    Ok(p) => return Ok(p),
                    Err(e) => last = e,
                }
            }
        }
        Err(last)
    }
}
