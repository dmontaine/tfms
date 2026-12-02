// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! What the move does to the VALUES of a file's records: the stored forms of dates and times (stage
//! S3 of `cleanroom/shared/storage-step-plan.md`) and the keys (stage S4).  A `date` is `YYYYMMDD`, a
//! `time` `HHMMSSCC`, a `datetime` `YYYYMMDDHHMMSSCC` in UTC.  The move reads every value of such a
//! field in the ISO form storage format 1 kept and writes the digits:
//!
//! * a value that is valid ISO is converted (mechanical; a time with more than two fraction digits
//!   refuses the whole move - WebMV never rounds);
//! * a value that is not valid ISO stays exactly as it is, and is counted (and counted again when
//!   it happens to be a valid value of the new form: eight digits that were not a date);
//! * the indexes of those fields are made again from the rewritten records (an index entry is a
//!   function of the value, and the value changed), and so are the indexes of stored computed
//!   fields of a file whose dates changed;
//! * the stored computed fields of such a file are computed again from the rewritten values.
//!
//! And, for every record, in this order (`MovedFile::transform`):
//!
//! 1. the record id is written in NFC (`nfc_id`), BEFORE anything is sealed again: a sealed value
//!    is bound to its record id, so a value sealed under an id in NFD is opened with that id and
//!    sealed again under the NFC one;
//! 2. every encrypted field is opened in the clear: a format-1 value (`e1:`) with the key format 1
//!    derived (the database's name, the file's old keyspace number, the field's position; a renamed
//!    database is tried under the name its key file records, too); a value that does not open
//!    refuses the whole move, it is never quarantined and never dropped; a value found in the clear
//!    in an encrypted field is counted (a field that is encrypted must hold none);
//! 3. the dates, times and datetimes are rewritten, and a ref by id is written in NFC;
//! 4. every encrypted field is sealed in format 2 (`e2:`, bound to the file's id, the field's id and
//!    the NEW record id) and OPENED AGAIN in memory, and must give what was sealed, before the
//!    record is written.
//!
//! Everything here is a function of one record (and the keys), so the build and the verification
//! each make it again from the old file.

use crate::layout::MovedFile;
use catalog::model::FieldDef;
use catalog::rec;
use catalog::state::BlindKeys;
use catalog::value::{self, Validity};
use catalog::{FieldType, IndexSpec, State};
use crypto::SecretKey;
use record::enc::Bound;
use store::RawRow;

/// What the move needs to open and seal the encrypted fields of a file: the root every field key
/// derives from (the master key's), the names the database may have been keyed under (its name
/// now and the one its key file records: a renamed database keeps its old keys), and the seed the
/// new ids derive from (the database's key).
#[derive(Debug, Clone, Default)]
pub struct MoveKeys {
    root: Option<SecretKey>,
    names: Vec<String>,
    seed: Option<SecretKey>,
    /// The old switches the system database holds for this database (`(old key, old value)`): the
    /// move takes them into the database's own settings record.
    held: Vec<(String, String)>,
}

impl MoveKeys {
    /// No keys: the move refuses what it would have to open.
    pub fn none() -> MoveKeys {
        MoveKeys::default()
    }

    pub fn new(root: Option<SecretKey>, names: Vec<String>) -> MoveKeys {
        let mut seen: Vec<String> = Vec::new();
        for n in names {
            if !seen.contains(&n) {
                seen.push(n);
            }
        }
        MoveKeys { root, names: seen, seed: None, held: Vec::new() }
    }

    /// The old switches the system database holds for the database that is moved.
    pub fn with_held(mut self, held: Vec<(String, String)>) -> MoveKeys {
        self.held = held;
        self
    }

    pub fn held(&self) -> &[(String, String)] {
        &self.held
    }

    /// The ids of the moved database and of its files are derived from `seed` (the database's key:
    /// secret, random, one per database), so moving a COPY of the same database again - a restore -
    /// gives the same ids, and the values sealed after the move open in the restored database.
    pub fn with_seed(mut self, seed: SecretKey) -> MoveKeys {
        self.seed = Some(seed);
        self
    }

    pub fn is_none(&self) -> bool {
        self.root.is_none()
    }

    /// The names the format-1 keys may have been derived under.
    pub fn names(&self) -> &[String] {
        &self.names
    }

    fn id_key(&self) -> SecretKey {
        match &self.seed {
            Some(s) => s.clone(),
            // Ids made from a constant would be the same in every database: only this crate's own tests may
            // read a layout without the database's key.
            #[cfg(test)]
            // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
            None => SecretKey::from_bytes(&crypto::hash(b"tfmd move ids without a seed (tests)")),
            #[cfg(not(test))]
            None => panic!("the ids of a moved database derive from its key: MoveKeys::with_seed was not called"),
        }
    }

    /// The id of the database after the move.
    pub fn db_id(&self) -> String {
        crate::keys::db_id_of(&self.id_key())
    }

    /// The id of the file that had format-1 keyspace `v1_ks`.
    pub fn file_id(&self, v1_ks: u32) -> String {
        // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
        crypto::to_hex(&crypto::keyed_hash(&self.id_key(), format!("tfmd move file id v1\0{}", v1_ks).as_bytes())[..16])
    }

    /// The keys one encrypted field may have been sealed with (format 1: derived from the name,
    /// the file's key number and the field's position).
    pub fn v1_candidates(&self, v1_ks: u32, pos: u32) -> Vec<SecretKey> {
        match &self.root {
            Some(r) => self.names.iter().map(|n| crate::field_key_v1(r, n, v1_ks, pos)).collect(),
            None => Vec::new(),
        }
    }

    /// The format-2 key of a field in a database whose id is `db_id` (as the NEW file says it, not as this
    /// layout made it): what the verification opens the new file's values with.
    pub fn v2_key_in(&self, db_id: &str, file_id: &str, key_fid: u32) -> Option<SecretKey> {
        self.root.as_ref().map(|r| crate::field_key_v2(r, db_id, file_id, key_fid))
    }

    /// The format-2 key of the field whose key id is `key_fid` in the file `file_id`.
    pub fn v2_key(&self, file_id: &str, key_fid: u32) -> Option<SecretKey> {
        self.root.as_ref().map(|r| crate::field_key_v2(r, &self.db_id(), file_id, key_fid))
    }
}

/// A record id in NFC (ASCII ids, and bytes that are not UTF-8, are never touched).
pub fn nfc_id(id: &[u8]) -> Vec<u8> {
    if id.is_ascii() {
        return id.to_vec();
    }
    match std::str::from_utf8(id) {
        Ok(s) => text::normalize::nfc(s).into_bytes(),
        Err(_) => id.to_vec(),
    }
}

/// A record id in NFD (the spelling a format-1 value may have been sealed under).
fn nfd_id(id: &[u8]) -> Vec<u8> {
    if id.is_ascii() {
        return id.to_vec();
    }
    match std::str::from_utf8(id) {
        Ok(s) => text::normalize::nfd(s).into_bytes(),
        Err(_) => id.to_vec(),
    }
}

/// A date, time or datetime field of a moved file whose stored values the move rewrites.
#[derive(Debug, Clone)]
pub struct TemporalField {
    pub def: FieldDef,
    pub encrypted: bool,
}

/// An encrypted position of a moved file: what its values are sealed under now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncField {
    pub pos: u32,
    /// The id the format-2 key and the sealed values are bound to.
    pub key_fid: u32,
    /// The field's name, or `position N` when no field describes it.
    pub name: String,
}

/// What the move did, or would do, to the values of one temporal field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FieldCount {
    /// Values converted from ISO to the digits.
    pub rewritten: u64,
    /// Values that are not valid ISO: they stay exactly as they are.
    pub invalid: u64,
    /// Of those, the ones that read as valid values of the new form (eight digits that were not a date).
    pub became_valid: u64,
    /// The first records with an invalid value.
    pub invalid_ids: Vec<String>,
    /// Records holding a time with more than two fraction digits (they refuse the move).
    pub too_fine: u64,
    pub too_fine_ids: Vec<String>,
}

/// What the move did, or would do, to the values of one encrypted position.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EncCount {
    /// Format-1 values opened and sealed again in format 2.
    pub resealed: u64,
    /// Values found in the clear in an encrypted field: they are sealed now.
    pub plaintext: u64,
    pub plaintext_ids: Vec<String>,
    /// Format-1 values that do not open (they refuse the move).
    pub unopened: u64,
    pub unopened_ids: Vec<String>,
}

/// What the move did to the records of one file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileCounts {
    /// One per temporal field of the file, in the order of `MovedFile::temporal`.
    pub fields: Vec<FieldCount>,
    /// One per encrypted position of the file, in the order of `MovedFile::enc`.
    pub enc: Vec<EncCount>,
    pub records: u64,
    /// Records whose stored computed values changed when computed again.
    pub recomputed: u64,
    /// Records whose stored computed values could not be computed again (they keep the old value,
    /// converted if it was a date).
    pub recompute_failed: u64,
    pub first_recompute_error: Option<String>,
    /// Record ids that were not in NFC and are written in NFC now, with the first few.
    pub ids_normalised: u64,
    pub id_examples: Vec<String>,
    /// Values of a ref by id that were not in NFC and are written in NFC now.
    pub refs_normalised: u64,
    /// Values that look sealed (`e1:`, `e2:`) at a position that is not encrypted: carried exactly as
    /// they are (the move does not know what they are), with the first few records.
    pub stray: u64,
    pub stray_examples: Vec<String>,
}

impl FileCounts {
    pub fn new(f: &MovedFile) -> FileCounts {
        FileCounts { fields: vec![FieldCount::default(); f.temporal.len()], enc: vec![EncCount::default(); f.enc.len()], ..FileCounts::default() }
    }
}

fn note_id(v: &mut Vec<String>, id: &[u8]) {
    if v.len() < 3 {
        v.push(String::from_utf8_lossy(id).into_owned());
    }
}

/// Rewrites the leaf values of one field of `data` (in the clear) as described above; None when
/// nothing changes.
fn rewrite_leaves(f: &FieldDef, id: &[u8], data: &[u8], c: &mut FieldCount) -> Option<Vec<u8>> {
    let ty = &f.ty;
    let (mut was_invalid, mut was_fine) = (false, false);
    let out = catalog::rules::map_field_leaves(f, data, |x| {
        if x.is_empty() {
            return None;
        }
        if let Some(n) = value::from_iso(ty, x) {
            c.rewritten += 1;
            return Some(n);
        }
        if value::iso_fraction_digits(ty, x).is_some_and(|d| d > 2) {
            was_fine = true;
        } else {
            c.invalid += 1;
            was_invalid = true;
            if ty.validity(x) == Validity::Value {
                c.became_valid += 1;
            }
        }
        None
    });
    if was_invalid {
        note_id(&mut c.invalid_ids, id);
    }
    if was_fine {
        c.too_fine += 1;
        note_id(&mut c.too_fine_ids, id);
    }
    out
}

impl MovedFile {
    /// True when the move rewrites values of this file's records (dates, encrypted fields, refs by id).
    pub fn rewrites_values(&self) -> bool {
        !self.temporal.is_empty() || !self.enc.is_empty() || !self.id_refs.is_empty()
    }

    /// The record `data` of `old_id` as format 2 holds it: `(the id in NFC, the data)`, with every
    /// value in the form of format 2 and every encrypted field sealed again (see the module's
    /// description for the order).  `counts` is told what was done.  Err is the name of an
    /// encrypted field whose value does not open with any key the move has (and the dry run
    /// refuses the move).
    pub fn transform(&self, old_id: &[u8], data: &[u8], keys: &MoveKeys, mut counts: Option<&mut FileCounts>) -> Result<(Vec<u8>, Vec<u8>), String> {
        let mut scratch = FileCounts::new(self);
        let counts_ref: &mut FileCounts = match counts.as_deref_mut() {
            Some(c) => c,
            None => &mut scratch,
        };
        counts_ref.records += 1;
        let new_id = nfc_id(old_id);
        if new_id != old_id {
            counts_ref.ids_normalised += 1;
            note_id(&mut counts_ref.id_examples, old_id);
        }
        let mut cur: Vec<u8> = data.to_vec();
        let mut failed: Option<String> = None;
        // a value that looks sealed where nothing is encrypted is carried as it is, and counted
        for (i, cell) in data.split(|&b| b == record::FIELD_MARK).enumerate() {
            if record::enc::is_encrypted(cell) && !self.enc.iter().any(|e| e.pos as usize == i + 1) {
                counts_ref.stray += 1;
                note_id(&mut counts_ref.stray_examples, old_id);
            }
        }
        // 2. every encrypted field in the clear (a value is opened with the id it was sealed under)
        for (i, e) in self.enc.iter().enumerate() {
            let slice = rec::field_slice(&cur, e.pos).to_vec();
            if slice.is_empty() {
                continue;
            }
            let c = &mut counts_ref.enc[i];
            if record::enc::is_v1(&slice) {
                // A value is bound to the id its writer used: the id as stored, or (a record stored in NFD and
                // written under either spelling) its NFC or NFD form.
                let spellings = [old_id.to_vec(), nfc_id(old_id), nfd_id(old_id)];
                let opened = keys.v1_candidates(self.old_ks, e.pos).iter().find_map(|k| spellings.iter().find_map(|id| record::enc::open_field(k, id, e.pos as usize, &slice).ok()));
                match opened {
                    Some(plain) => {
                        cur = rec::set_field(&cur, e.pos, &plain);
                        c.resealed += 1;
                    }
                    None => {
                        c.unopened += 1;
                        note_id(&mut c.unopened_ids, old_id);
                        failed.get_or_insert_with(|| e.name.clone());
                    }
                }
            } else {
                // stored in the clear in a field that is encrypted: sealed below
                c.plaintext += 1;
                note_id(&mut c.plaintext_ids, old_id);
            }
        }
        if let Some(name) = failed {
            return Err(name);
        }
        // 3. dates, times and datetimes
        for (i, tf) in self.temporal.iter().enumerate() {
            if let Some(n) = rewrite_leaves(&tf.def, old_id, &cur, &mut counts_ref.fields[i]) {
                cur = n;
            }
        }
        // 3. a ref by id holds the id in NFC, as the record it points at now has it
        for fid in &self.id_refs {
            let Some(f) = self.def.as_ref().and_then(|d| d.field_by_id(*fid)) else { continue };
            let mut n = 0u64;
            let out = catalog::rules::map_field_leaves(f, &cur, |x| {
                let nfc = nfc_id(x.as_bytes());
                (nfc != x.as_bytes()).then(|| {
                    n += 1;
                    String::from_utf8_lossy(&nfc).into_owned()
                })
            });
            if let Some(o) = out {
                cur = o;
                counts_ref.refs_normalised += n;
            }
        }
        // 4. sealed in format 2 under the NEW id, and opened again before it is kept
        for e in &self.enc {
            let plain = rec::field_slice(&cur, e.pos).to_vec();
            if plain.is_empty() {
                continue;
            }
            let Some(key) = keys.v2_key(&self.row.id, e.key_fid) else { return Err(e.name.clone()) };
            let bound = Bound { file_id: &self.row.id, fid: e.key_fid };
            let sealed = record::enc::seal_v2_deterministic(&key, bound, &new_id, &plain);
            match record::enc::open_v2(&key, bound, &new_id, &sealed) {
                Ok(back) if back == plain => {}
                _ => return Err(format!("{} (sealed again, and it does not open)", e.name)),
            }
            cur = rec::set_field(&cur, e.pos, &sealed);
        }
        Ok((new_id, cur))
    }

    /// The record after `transform`, with the stored computed fields computed again from the
    /// rewritten values (when the file has any and `st` can compute them).  A value that cannot be
    /// computed keeps what it held.
    pub fn recompute_values(&self, st: Option<&State>, id: &[u8], data: Vec<u8>, counts: Option<&mut FileCounts>) -> Vec<u8> {
        if !self.recompute || id.is_empty() || data.is_empty() {
            return data;
        }
        let Some(st) = st else { return data };
        let Some(meta) = st.files.get(&self.name) else { return data };
        match catalog::computed::apply_stored(st, meta, id, &data) {
            Ok(Some(d)) => {
                if let Some(c) = counts {
                    c.recomputed += 1;
                }
                d
            }
            Ok(None) => data,
            Err(e) => {
                if let Some(c) = counts {
                    c.recompute_failed += 1;
                    c.first_recompute_error.get_or_insert(e);
                }
                data
            }
        }
    }

    /// The rows of the indexes the move makes again, for the record `data` (already rewritten and
    /// sealed) of `id` (the new id): each entry is a function of the value, and the value changed
    /// (or, for a blind index, the key that hashes it did).
    pub fn index_rows(&self, id: &[u8], data: &[u8], keys: &MoveKeys) -> Vec<RawRow> {
        let Some(def) = &self.def else { return Vec::new() };
        let mut rows = Vec::new();
        for fid in &self.rebuild {
            let Some(f) = def.field_by_id(*fid) else { continue };
            let Some(state) = def.indexes.get(fid) else { continue };
            let encrypted = self.row.encrypted.contains(&f.pos);
            let key_fid = self.row.key_fid(f.pos);
            let blind = if encrypted { keys.v2_key(&self.row.id, key_fid).map(BlindKeys::gen1) } else { None };
            let spec = IndexSpec {
                field_id: f.id,
                pos: f.pos,
                ty: f.ty.clone(),
                shape: f.shape,
                ci: f.ci,
                natural: f.natural,
                ks: catalog::index_ks(self.new_ks, f.id),
                state: *state,
                encrypted,
                blind,
                file_id: self.row.id.clone(),
                key_fid,
            };
            for e in catalog::index_values_for(&spec, id, data) {
                rows.push(RawRow { ks: spec.ks, key: txn::index_key(&e, id), value: Vec::new() });
            }
        }
        rows
    }

    /// The record row the new file holds for the old row `(id, data)` (under its NFC id), and the
    /// index rows made again for it.
    ///
    /// Err (the name of the encrypted field) when a value does not open or cannot be sealed: the record
    /// is never carried as it was, the move is refused.
    pub fn move_record(&self, id: &[u8], data: &[u8], keys: &MoveKeys, st: Option<&State>) -> Result<Vec<RawRow>, String> {
        let (new_id, rewritten) = self.transform(id, data, keys, None).map_err(|f| format!("the encrypted field {} does not open with the keys the move has", f))?;
        let now = self.recompute_values(st, &new_id, rewritten, None);
        let mut rows = vec![RawRow { ks: self.new_ks, key: new_id.clone(), value: now.clone() }];
        rows.extend(self.index_rows(&new_id, &now, keys));
        Ok(rows)
    }

    /// The value of a record row of this file as the verification compares it: every encrypted
    /// field is replaced by what it holds, opened with its format-2 key and the id of the record it is
    /// in (so a value that is not sealed in format 2, or is sealed for another record, is an error).
    pub fn comparable(&self, id: &[u8], data: &[u8], keys: &MoveKeys) -> Result<Vec<u8>, String> {
        let mut cur = data.to_vec();
        for e in &self.enc {
            let slice = rec::field_slice(&cur, e.pos).to_vec();
            if slice.is_empty() {
                continue;
            }
            let key = keys.v2_key(&self.row.id, e.key_fid).ok_or_else(|| format!("no key for the encrypted field {}", e.name))?;
            let plain = record::enc::open_v2(&key, Bound { file_id: &self.row.id, fid: e.key_fid }, id, &slice)
                .map_err(|x| format!("the encrypted field {} of record {} does not open as a format-2 value ({})", e.name, String::from_utf8_lossy(id), x))?;
            cur = rec::set_field(&cur, e.pos, &plain);
        }
        Ok(cur)
    }
}

/// The ISO date, datetime and time literals in a program, a form, a saved query or a job: text a
/// person wrote that means a date, time or datetime, which a query now reads as the same value
/// (`2026-04-01` is `20260401`).  At most `limit` distinct ones, in the order they appear.
pub fn iso_literals(text: &str, limit: usize) -> Vec<String> {
    let b = text.as_bytes();
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    let at = |i: usize, c: u8| b.get(i) == Some(&c);
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < b.len() && out.len() < limit {
        let starts_run = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'-' || b[i - 1] == b':');
        // YYYY-MM-DD, then an optional THH:MM:SS[.f][Z]
        if starts_run && (0..4).all(|k| digit(i + k)) && at(i + 4, b'-') && digit(i + 5) && digit(i + 6) && at(i + 7, b'-') && digit(i + 8) && digit(i + 9) && !digit(i + 10) {
            let mut end = i + 10;
            if at(end, b'T') && digit(end + 1) && digit(end + 2) && at(end + 3, b':') && digit(end + 4) && digit(end + 5) && at(end + 6, b':') && digit(end + 7) && digit(end + 8) {
                end += 9;
                if at(end, b'.') && digit(end + 1) {
                    end += 1;
                    while digit(end) {
                        end += 1;
                    }
                }
                if at(end, b'Z') {
                    end += 1;
                }
            }
            let s = text[i..end].to_string();
            if value::date_from_iso(&s[..10]).is_some() && !out.contains(&s) {
                out.push(s);
            }
            i = end;
            continue;
        }
        // HH:MM:SS[.f]
        if starts_run && digit(i) && digit(i + 1) && at(i + 2, b':') && digit(i + 3) && digit(i + 4) && at(i + 5, b':') && digit(i + 6) && digit(i + 7) && !digit(i + 8) {
            let mut end = i + 8;
            if at(end, b'.') && digit(end + 1) {
                end += 1;
                while digit(end) {
                    end += 1;
                }
            }
            let s = text[i..end].to_string();
            if value::parse_time_iso(&s).is_some() && !out.contains(&s) && !at(end, b':') {
                out.push(s);
            }
            i = end;
            continue;
        }
        i += 1;
    }
    out
}

/// The type a temporal `FieldDef` has, for a message.
pub fn type_word(ty: &FieldType) -> &'static str {
    match ty {
        FieldType::Date => "date",
        FieldType::Time => "time",
        _ => "datetime",
    }
}

#[cfg(test)]
#[path = "dates_tests.rs"]
mod moved;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_literals_are_found_whole_and_only_as_such() {
        assert_eq!(iso_literals("if d > '2026-04-01' then", 5), vec!["2026-04-01"]);
        assert_eq!(iso_literals("WITH OWHEN >= \"2026-04-09T22:30:15Z\" AND ODATE = \"2026-04-09\"", 5), vec!["2026-04-09T22:30:15Z", "2026-04-09"]);
        assert_eq!(iso_literals("t = '07:05:00' and u = '07:05:00.5'", 5), vec!["07:05:00", "07:05:00.5"]);
        // not a date, not whole, and a repeat is told once
        assert!(iso_literals("v = 2026-13-45 and 12026-04-01 and 2026-04-011", 5).is_empty());
        assert_eq!(iso_literals("'2026-04-01' '2026-04-01'", 5).len(), 1);
        assert!(iso_literals("20260401 and 07050000", 5).is_empty(), "the stored forms are not literals to read");
        assert_eq!(iso_literals("a 2026-01-01 b 2026-01-02 c 2026-01-03", 2).len(), 2, "at most the limit");
    }
}
