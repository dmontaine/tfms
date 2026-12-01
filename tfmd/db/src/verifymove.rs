// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The part of the move's verification that does not trust the transform (`MovedFile::transform`,
//! `Layout::route`): it reads the OLD file and the NEW file and compares what they hold by its own rules.
//!
//! * `verify_records` - for every record of every file: the new file holds a record under the id in NFC;
//!   each cell that is not a date, time or datetime, a ref by id, an encrypted field or a stored computed
//!   field is the same bytes; a date, time or datetime is checked with a SMALL CONVERTER OF ITS OWN written
//!   here (`iso_digits`, not `catalog::value::from_iso`); a ref by id is the NFC of the old text; the number
//!   of records of each file is the number the old keyspace held.
//! * `verify_indexes` - every ready index of every file, blind ones included, is compared with what a scan of
//!   the NEW file's records gives (the logic `tfmd catalog verify-indexes` uses).
//!
//! (The encrypted fields are checked by `migrate::verify_encrypted`, which opens the old and the new values.)

use crate::dates::{nfc_id, MoveKeys};
use crate::layout::{Layout, MovedFile};
use crate::migrate::for_each_row;
use crate::{Error, Result};
use catalog::state::{blind_hash_key, BlindKeys};
use catalog::{FieldType, IndexSpec, IndexState};
use record::{FIELD_MARK, SUBVALUE_MARK, VALUE_MARK};
use std::collections::{BTreeMap, BTreeSet};
use store::{ks, Keyspace, RawFile};

fn fail(m: String) -> Error {
    Error::Move(format!("verification: {}", m))
}

// ---- a converter of ISO text to the stored digits, apart from the one the move uses ----------------------

fn digits(b: &[u8]) -> Option<u32> {
    if b.is_empty() || b.len() > 9 || !b.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(b).ok()?.parse().ok()
}

fn days_in(y: u32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
    }
}

fn iso_date(s: &str) -> Option<String> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let (y, m, d) = (digits(&b[..4])?, digits(&b[5..7])?, digits(&b[8..])?);
    if !(1..=12).contains(&m) || d < 1 || d > days_in(y, m) {
        return None;
    }
    Some(format!("{:04}{:02}{:02}", y, m, d))
}

fn iso_time(s: &str) -> Option<String> {
    let (hms, frac) = match s.split_once('.') {
        Some((a, f)) => (a, f),
        None => (s, ""),
    };
    let b = hms.as_bytes();
    if b.len() != 8 || b[2] != b':' || b[5] != b':' {
        return None;
    }
    let (h, mi, se) = (digits(&b[..2])?, digits(&b[3..5])?, digits(&b[6..])?);
    if h > 23 || mi > 59 || se > 59 {
        return None;
    }
    if !frac.is_empty() && !frac.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    // hundredths: a trailing zero is not a digit; more than two digits is not carried (the move refuses it)
    let trimmed = frac.trim_end_matches('0');
    if trimmed.len() > 2 {
        return None;
    }
    let cc = format!("{:0<2}", trimmed);
    Some(format!("{:02}{:02}{:02}{}", h, mi, se, cc))
}

/// The stored digits of the ISO text `s` of a `date`, `time` or `datetime`; None when it is not one of the
/// plain forms this reads (the check then accepts the text unchanged, or digits of the right length).
pub(crate) fn iso_digits(ty: &FieldType, s: &str) -> Option<String> {
    match ty {
        FieldType::Date => iso_date(s),
        FieldType::Time => iso_time(s),
        FieldType::DateTime => {
            let s = s.strip_suffix('Z').unwrap_or(s);
            let (d, t) = s.split_once('T')?;
            Some(format!("{}{}", iso_date(d)?, iso_time(t)?))
        }
        _ => None,
    }
}

// ---- the records -----------------------------------------------------------------------------------------

enum Kind {
    Temporal(FieldType),
    IdRef,
    /// Checked elsewhere (an encrypted field) or recomputed by the move (a stored computed field).
    Skip,
}

fn marks_and_leaves(cell: &[u8]) -> (Vec<u8>, Vec<&[u8]>) {
    let mut marks = Vec::new();
    let mut leaves = Vec::new();
    let mut from = 0;
    for (i, &b) in cell.iter().enumerate() {
        if b == VALUE_MARK || b == SUBVALUE_MARK {
            marks.push(b);
            leaves.push(&cell[from..i]);
            from = i + 1;
        }
    }
    leaves.push(&cell[from..]);
    (marks, leaves)
}

fn temporal_leaf_ok(ty: &FieldType, old: &[u8], new: &[u8]) -> bool {
    if let Some(d) = std::str::from_utf8(old).ok().and_then(|s| iso_digits(ty, s)) {
        return new == d.as_bytes();
    }
    // not a plain ISO value: it stays as it was, or (an ISO form this does not read, an offset) it is digits of the right length
    let want = match ty {
        FieldType::DateTime => 16,
        _ => 8,
    };
    new == old || (new.len() == want && new.iter().all(u8::is_ascii_digit))
}

fn cell_ok(kind: &Kind, old: &[u8], new: &[u8]) -> bool {
    let (om, ol) = marks_and_leaves(old);
    let (nm, nl) = marks_and_leaves(new);
    if om != nm || ol.len() != nl.len() {
        return false;
    }
    ol.iter().zip(nl.iter()).all(|(o, n)| match kind {
        Kind::Temporal(ty) => temporal_leaf_ok(ty, o, n),
        Kind::IdRef => *n == nfc_id(o).as_slice(),
        Kind::Skip => true,
    })
}

fn kinds_of(f: &MovedFile) -> BTreeMap<u32, Kind> {
    let mut m: BTreeMap<u32, Kind> = BTreeMap::new();
    for e in &f.enc {
        m.insert(e.pos, Kind::Skip);
    }
    if let Some(d) = &f.def {
        for x in d.fields.iter().filter(|x| x.pos > 0) {
            if f.recompute && x.is_stored_computed() {
                m.insert(x.pos, Kind::Skip);
            }
        }
    }
    for t in f.temporal.iter().filter(|t| !t.encrypted) {
        m.entry(t.def.pos).or_insert(Kind::Temporal(t.def.ty.clone()));
    }
    if let Some(d) = &f.def {
        for fid in &f.id_refs {
            if let Some(x) = d.field_by_id(*fid) {
                m.entry(x.pos).or_insert(Kind::IdRef);
            }
        }
    }
    m
}

/// True when `new` is what the move makes of the PLAIN text `old` of the encrypted field at `pos` of `f`:
/// the same text, with a date, time or datetime in its new form (checked by this module's own converter)
/// and a ref by id in NFC.
pub(crate) fn plain_ok(f: &MovedFile, pos: u32, old: &[u8], new: &[u8]) -> bool {
    if let Some(t) = f.temporal.iter().find(|t| t.def.pos == pos) {
        return cell_ok(&Kind::Temporal(t.def.ty.clone()), old, new);
    }
    if let Some(d) = &f.def {
        if f.id_refs.iter().any(|fid| d.field_by_id(*fid).is_some_and(|x| x.pos == pos)) {
            return cell_ok(&Kind::IdRef, old, new);
        }
    }
    old == new
}

fn rows_of(file: &RawFile, k: Keyspace) -> Result<u64> {
    Ok(file.keyspaces()?.iter().find(|c| c.ks == k).map_or(0, |c| c.rows))
}

/// Every record of every file, old against new (see the module's description).
pub(crate) fn verify_records(old: &RawFile, new: &RawFile, layout: &Layout) -> Result<()> {
    for f in &layout.files {
        let (o, n) = (rows_of(old, f.old_ks)?, rows_of(new, f.new_ks)?);
        if o != n {
            return Err(fail(format!("{} held {} record(s) and holds {}", f.name, o, n)));
        }
        let kinds = kinds_of(f);
        for_each_row(old, f.old_ks, &mut |r| {
            let new_id = nfc_id(&r.key);
            let nv = new.get(f.new_ks, &new_id)?.ok_or_else(|| fail(format!("{} lacks the record {}", f.name, String::from_utf8_lossy(&new_id))))?;
            let (oc, nc): (Vec<&[u8]>, Vec<&[u8]>) = (r.value.split(|&b| b == FIELD_MARK).collect(), nv.split(|&b| b == FIELD_MARK).collect());
            if oc.len() != nc.len() {
                return Err(fail(format!("{} record {} held {} field(s) and holds {}", f.name, String::from_utf8_lossy(&new_id), oc.len(), nc.len())));
            }
            for (i, (o, n)) in oc.iter().zip(nc.iter()).enumerate() {
                let pos = i as u32 + 1;
                let ok = match kinds.get(&pos) {
                    Some(Kind::Skip) => true,
                    Some(k) => cell_ok(k, o, n),
                    None => o == n,
                };
                if !ok {
                    return Err(fail(format!("{} record {} field {} is not what the old file held (or its form in format 2)", f.name, String::from_utf8_lossy(&new_id), pos)));
                }
            }
            Ok(())
        })?;
    }
    Ok(())
}

// ---- the indexes -----------------------------------------------------------------------------------------

/// Every ready index of every file, against a scan of the new file.
pub(crate) fn verify_indexes(old: &RawFile, new: &RawFile, layout: &Layout, keys: &MoveKeys) -> Result<()> {
    let db_id = new.get(ks::DB_ID, b"db_id")?.and_then(|v| String::from_utf8(v).ok()).ok_or_else(|| fail("the new file holds no database id".into()))?;
    // text indexes made before the Unicode collation are in the old key format: the move carries them as they are
    let old_format = old.get(catalog::legacy::V1_SETTINGS, catalog::legacy::V1_INDEX_FORMAT)?.and_then(|v| <[u8; 8]>::try_from(v.as_slice()).ok()).map_or(1, u64::from_be_bytes);
    for f in &layout.files {
        let bytes = new.get(ks::FILES, f.name.as_bytes())?.ok_or_else(|| fail(format!("the file record of {} is missing", f.name)))?;
        let Some((nrow, Some(ndef))) = catalog::filerec::decode(f.name.as_bytes(), &bytes) else { continue };
        for (fid, state) in &ndef.indexes {
            let Some(fd) = ndef.field_by_id(*fid) else { continue };
            if *state != IndexState::Ready || (catalog::state::is_text_keyed(&fd.ty) && old_format < catalog::state::INDEX_FORMAT) {
                continue;
            }
            let encrypted = nrow.encrypted.contains(&fd.pos);
            let key_fid = nrow.key_fid(fd.pos);
            let blind = if encrypted {
                let open = keys.v2_key_in(&db_id, &nrow.id, key_fid).ok_or_else(|| fail("no key to read a blind index with".into()))?;
                Some(BlindKeys { hash: blind_hash_key(&open), open })
            } else {
                None
            };
            let ik = catalog::index_ks(nrow.ks, *fid);
            let spec = IndexSpec { field_id: *fid, pos: fd.pos, ty: fd.ty.clone(), shape: fd.shape, ci: fd.ci, natural: fd.natural, ks: ik, state: *state, encrypted, blind, file_id: nrow.id.clone(), key_fid };
            let mut want: BTreeSet<Vec<u8>> = BTreeSet::new();
            for_each_row(new, nrow.ks, &mut |r| {
                for e in catalog::index_values_for(&spec, &r.key, &r.value) {
                    want.insert(txn::index_key(&e, &r.key));
                }
                Ok(())
            })?;
            let mut have: BTreeSet<Vec<u8>> = BTreeSet::new();
            for_each_row(new, ik, &mut |r| {
                have.insert(r.key.clone());
                Ok(())
            })?;
            if want != have {
                return Err(fail(format!(
                    "the index of {}.{} holds {} entr(ies) and a scan of the records gives {} ({} differ)",
                    f.name,
                    fd.name,
                    have.len(),
                    want.len(),
                    want.symmetric_difference(&have).count()
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_converter_reads_the_plain_iso_forms() {
        assert_eq!(iso_digits(&FieldType::Date, "2026-04-09").as_deref(), Some("20260409"));
        assert_eq!(iso_digits(&FieldType::Date, "2026-02-30"), None);
        assert_eq!(iso_digits(&FieldType::Date, "2024-02-29").as_deref(), Some("20240229"));
        assert_eq!(iso_digits(&FieldType::Time, "07:05:00").as_deref(), Some("07050000"));
        assert_eq!(iso_digits(&FieldType::Time, "07:05:00.5").as_deref(), Some("07050050"));
        assert_eq!(iso_digits(&FieldType::Time, "07:05:00.250").as_deref(), Some("07050025"));
        assert_eq!(iso_digits(&FieldType::Time, "07:05:00.123"), None, "three digits are not carried");
        assert_eq!(iso_digits(&FieldType::Time, "25:00:00"), None);
        assert_eq!(iso_digits(&FieldType::DateTime, "2026-04-09T22:30:15.250Z").as_deref(), Some("2026040922301525"));
        assert_eq!(iso_digits(&FieldType::DateTime, "2026-04-09T22:30:15").as_deref(), Some("2026040922301500"));
        assert_eq!(iso_digits(&FieldType::DateTime, "yesterday"), None);
    }
}
