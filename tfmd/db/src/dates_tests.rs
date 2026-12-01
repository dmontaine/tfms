// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The rewrite of dates, times and datetimes on a hand-made format-1 file: a catalog row, a
//! definition and records as format 1 kept them (ISO values, an encrypted date, a multivalued
//! date, invalid values), read through `Layout` the way the move reads them.

use super::*;
use crate::layout::{Layout, Routed};
use crate::migrate::for_each_row;
use catalog::value::{invalid_entry, valid_entry};
use record::{FIELD_MARK, VALUE_MARK};
use std::sync::atomic::{AtomicU32, Ordering};
use store::{Access, Batch, RawFile, SqlStore, Store};

static N: AtomicU32 = AtomicU32::new(0);

const DEF: &str = r#"{"name":"T","fields":[
{"id":1,"pos":1,"name":"NAME","type":"text"},
{"id":2,"pos":2,"name":"DAY","type":"date","unique":true},
{"id":3,"pos":3,"name":"AT","type":"time"},
{"id":4,"pos":4,"name":"STAMP","type":"datetime"},
{"id":5,"pos":5,"name":"SECRET","type":"date"},
{"id":6,"pos":6,"name":"DAYS","type":"date","shape":"multi"}],
"indexes":[{"field":2,"state":"ready"},{"field":5,"state":"ready"},{"field":6,"state":"building"}],"next_field_id":7}"#;

struct Old {
    dir: std::path::PathBuf,
    key: SecretKey,
    root: SecretKey,
}

impl Drop for Old {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn rec(fields: &[&[u8]]) -> Vec<u8> {
    fields.join(&FIELD_MARK)
}

impl Old {
    fn path(&self) -> std::path::PathBuf {
        self.dir.join("t.tfmd")
    }

    fn sealed(&self, id: &str, pos: u32, plain: &str) -> Vec<u8> {
        // a value as storage format 1 sealed it: the key from the database's name, the file's keyspace number and the position
        let k = crate::field_key_v1(&self.root, "t", 16, pos);
        record::enc::seal_field(&k, id.as_bytes(), pos as usize, plain.as_bytes()).unwrap()
    }

    fn raw(&self) -> RawFile {
        RawFile::open(&self.path(), &self.key, Access::ReadOnly).unwrap()
    }

    fn keys(&self) -> MoveKeys {
        MoveKeys::new(Some(self.root.clone()), vec!["t".to_string()]).with_seed(self.key.clone())
    }

    /// What a format-2 value of this file's field 5 is sealed under and bound to.
    fn v2(&self, f: &crate::layout::MovedFile) -> (SecretKey, String, u32) {
        (self.keys().v2_key(&f.row.id, f.row.key_fid(5)).unwrap(), f.row.id.clone(), f.row.key_fid(5))
    }
}

/// A format-1 file with the file T (keyspace 16, field 5 encrypted) and five records.
fn old_file() -> Old {
    let dir = std::env::temp_dir().join(format!("tfmd-dates-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    let o = Old { dir, key: SecretKey::generate(), root: crate::field_root(&SecretKey::generate()) };
    let sql = SqlStore::create(&o.path(), &o.key).unwrap();
    let mut b = Batch::new();
    b.put(1, b"T", &rec(&[b"16", b"0", b"0", b"0", b"", b"0", b"5"]));
    b.put(5, b"T", DEF.as_bytes());
    let many = format!("2026-04-03{}2026-04-04", VALUE_MARK as char);
    let rows: Vec<(&str, Vec<Vec<u8>>)> = vec![
        ("R1", vec![b"alpha".to_vec(), b"2026-04-01".to_vec(), b"07:05:00.5".to_vec(), b"2026-04-01T05:05:00Z".to_vec(), o.sealed("R1", 5, "2026-04-02"), many.into_bytes()]),
        ("R2", vec![b"beta".to_vec(), b"11/12/26".to_vec(), b"25:99".to_vec(), b"yesterday".to_vec(), o.sealed("R2", 5, "2026-02-30"), b"20260405".to_vec()]),
        ("R3", vec![b"gamma".to_vec(), b"20260401".to_vec(), b"07050000".to_vec(), b"".to_vec(), b"".to_vec(), b"".to_vec()]),
        ("R4", vec![b"delta".to_vec(), b"".to_vec(), b"23:59:59.99".to_vec(), b"2026-12-31T23:59:59.01Z".to_vec(), o.sealed("R4", 5, "2024-02-29"), b"2026-04-03".to_vec()]),
    ];
    for (id, f) in &rows {
        let refs: Vec<&[u8]> = f.iter().map(|x| x.as_slice()).collect();
        b.put(16, id.as_bytes(), &rec(&refs));
    }
    // the old index of DAY: the entries format 1 made (the ISO text is the key)
    let ik = catalog::legacy::v1_index_ks(16, 2);
    for (id, e) in [("R1", valid_entry(b"2026-04-01")), ("R2", invalid_entry("11/12/26")), ("R3", invalid_entry("20260401"))] {
        b.put(ik, &txn::index_key(&e, id.as_bytes()), b"");
    }
    sql.batch(b).unwrap();
    drop(sql);
    o
}

fn rows_of(raw: &RawFile, ks: u32) -> Vec<store::RawRow> {
    let mut v = Vec::new();
    for_each_row(raw, ks, &mut |r| {
        v.push(r.clone());
        Ok(())
    })
    .unwrap();
    v
}

#[test]
fn a_record_is_rewritten_value_by_value_and_what_is_not_valid_stays() {
    let o = old_file();
    let raw = o.raw();
    let lay = Layout::read_with(&raw, false, &o.keys()).unwrap();
    assert!(lay.refusals.is_empty(), "{:?}", lay.refusals);
    let f = &lay.files[0];
    assert_eq!(f.temporal.iter().map(|t| t.def.name.as_str()).collect::<Vec<_>>(), vec!["DAY", "AT", "STAMP", "SECRET", "DAYS"]);
    assert_eq!(f.rebuild, vec![2, 5, 6], "the indexes on dates are made again");
    let mut counts = FileCounts::new(f);
    let mut got: Vec<(String, Vec<Vec<u8>>)> = Vec::new();
    for r in rows_of(&raw, 16) {
        let (new_id, out) = f.transform(&r.key, &r.value, &o.keys(), Some(&mut counts)).unwrap();
        assert_eq!(new_id, r.key, "ids that are NFC already stay as they are");
        got.push((String::from_utf8_lossy(&r.key).into_owned(), out.split(|&b| b == FIELD_MARK).map(|x| x.to_vec()).collect()));
    }
    let text = |id: &str, n: usize| -> String { String::from_utf8_lossy(&got.iter().find(|g| g.0 == id).unwrap().1[n]).into_owned() };
    // R1: ISO to digits, a fraction of one digit is hundredths, a list value by value
    assert_eq!((text("R1", 1).as_str(), text("R1", 2).as_str(), text("R1", 3).as_str()), ("20260401", "07050050", "2026040105050000"));
    assert_eq!(text("R1", 5), format!("20260403{}20260404", VALUE_MARK as char));
    // R2: nothing in it is valid ISO: every value stays exactly as it was (the digits of DAYS were no date before, and are one now)
    assert_eq!((text("R2", 1).as_str(), text("R2", 2).as_str(), text("R2", 3).as_str(), text("R2", 5).as_str()), ("11/12/26", "25:99", "yesterday", "20260405"));
    // R4: the two-digit fractions are kept
    assert_eq!((text("R4", 2).as_str(), text("R4", 3).as_str()), ("23595999", "2026123123595901"));
    // the encrypted dates were opened, rewritten and sealed again in format 2, bound to the file, the field and the record
    let (key, file_id, fid) = o.v2(f);
    let opened = |id: &str| String::from_utf8(record::enc::open_v2(&key, record::enc::Bound { file_id: &file_id, fid }, id.as_bytes(), &got.iter().find(|g| g.0 == id).unwrap().1[4]).unwrap()).unwrap();
    assert_eq!((opened("R1").as_str(), opened("R2").as_str(), opened("R4").as_str()), ("20260402", "2026-02-30", "20240229"));
    // the counts say it: DAY has one rewritten, two not valid (11/12/26 and the eight digits, which read as a date now)
    let c = &counts.fields[0];
    assert_eq!((c.rewritten, c.invalid, c.became_valid), (1, 2, 1), "{:?}", c);
    assert_eq!(c.invalid_ids, vec!["R2", "R3"]);
    let secret = &counts.fields[3];
    assert_eq!((secret.rewritten, secret.invalid), (2, 1), "{:?}", secret);
    assert_eq!((counts.enc[0].resealed, counts.enc[0].unopened, counts.enc[0].plaintext), (3, 0, 0), "{:?}", counts.enc);
    let days = &counts.fields[4];
    assert_eq!((days.rewritten, days.invalid, days.became_valid), (3, 1, 1), "{:?}", days);
}

#[test]
fn the_indexes_of_those_fields_are_made_again_from_the_rewritten_values() {
    let o = old_file();
    let raw = o.raw();
    let lay = Layout::read_with(&raw, false, &o.keys()).unwrap();
    let f = &lay.files[0];
    let dayks = catalog::index_ks(f.new_ks, 2);
    // the old index rows of those fields go away; the new ones come with the records
    for r in rows_of(&raw, catalog::legacy::v1_index_ks(16, 2)) {
        assert_eq!(lay.route(r), Routed::Consumed);
    }
    let mut rows: Vec<store::RawRow> = Vec::new();
    for r in rows_of(&raw, 16) {
        match lay.route(r) {
            Routed::Many(v) => rows.extend(v),
            Routed::Put(x) => rows.push(x),
            other => panic!("{:?}", other),
        }
    }
    let day: Vec<(Vec<u8>, Vec<u8>)> = rows.iter().filter(|r| r.ks == dayks).map(|r| catalog::decode_index_key(&r.key).unwrap()).collect();
    // R1 is a valid date now; R3's eight digits moved from the invalid section to the valid one; R2 stays invalid
    assert!(day.contains(&(valid_entry(b"20260401"), b"R1".to_vec())) && day.contains(&(valid_entry(b"20260401"), b"R3".to_vec())));
    assert!(day.contains(&(invalid_entry("11/12/26"), b"R2".to_vec())));
    assert_eq!(day.len(), 3, "R4 has no date: {:?}", day);
    // the multivalued DAYS: one entry per value
    let daysks = catalog::index_ks(f.new_ks, 6);
    assert_eq!(rows.iter().filter(|r| r.ks == daysks).count(), 2 + 1 + 1, "R1 holds two, R2 one that became valid, R4 one");
    // the blind index of the encrypted date holds the hash of the NEW key of each value
    let sks = catalog::index_ks(f.new_ks, 5);
    let (k5, _, _) = o.v2(f);
    let want = catalog::blind_entry(&catalog::state::blind_hash_key(&k5), &FieldType::Date.key("20260402", false).unwrap());
    assert!(rows.iter().filter(|r| r.ks == sks).any(|r| catalog::decode_index_key(&r.key).unwrap() == (want.clone(), b"R1".to_vec())));
    // every row an index of this file holds is one a catalog reading the new file would make itself
    assert!(rows.iter().filter(|r| r.ks == dayks).all(|r| r.value.is_empty()));
}

#[test]
fn a_blind_index_on_an_encrypted_field_finds_after_the_move_what_a_scan_finds() {
    let o = old_file();
    let raw = o.raw();
    let lay = Layout::read_with(&raw, false, &o.keys()).unwrap();
    let f = &lay.files[0];
    let sks = catalog::index_ks(f.new_ks, 5);
    let mut rows: Vec<store::RawRow> = Vec::new();
    for r in rows_of(&raw, 16) {
        match lay.route(r) {
            Routed::Many(v) => rows.extend(v),
            Routed::Put(x) => rows.push(x),
            other => panic!("{:?}", other),
        }
    }
    let (k5, file_id, fid) = o.v2(f);
    let hash = catalog::state::blind_hash_key(&k5);
    let search = |value: &str| -> Vec<String> {
        let e = catalog::blind_entry(&hash, &FieldType::Date.key(value, false).unwrap());
        let mut ids: Vec<String> = rows.iter().filter(|r| r.ks == sks).filter_map(|r| catalog::decode_index_key(&r.key)).filter(|(v, _)| *v == e).map(|(_, id)| String::from_utf8(id).unwrap()).collect();
        ids.sort();
        ids
    };
    // the scan: open every stored value of the new records
    let mut scan: Vec<(String, String)> = Vec::new();
    for r in rows.iter().filter(|r| r.ks == f.new_ks) {
        let cell = rec::field_slice(&r.value, 5);
        if cell.is_empty() {
            continue;
        }
        let plain = record::enc::open_v2(&k5, Bound { file_id: &file_id, fid }, &r.key, cell).unwrap();
        scan.push((String::from_utf8_lossy(&r.key).into_owned(), String::from_utf8(plain).unwrap()));
    }
    for (id, v) in &scan {
        if FieldType::Date.key(v, false).is_some() {
            assert!(search(v).contains(id), "{} is found by its value {}", id, v);
        }
    }
    assert_eq!(search("20260402"), vec!["R1"]);
    assert_eq!(search("20240229"), vec!["R4"]);
    assert!(search("19000101").is_empty(), "a value nobody has finds nothing");
}

/// Writes `data` as record `id` of keyspace `k` of the file at `path` (a hand-corrupted new file).
fn put_row(path: &std::path::Path, key: &SecretKey, k: u32, id: &[u8], data: &[u8]) {
    let s = SqlStore::open(path, Some(key)).unwrap();
    let mut b = Batch::new();
    b.put(k, id, data);
    Store::batch(&s, b).unwrap();
}

#[test]
fn the_verification_refuses_a_clear_date_and_a_clear_text_cell_the_transform_got_wrong() {
    let o = old_file();
    let raw = o.raw();
    let keys = o.keys();
    let mut lay = Layout::read_with(&raw, false, &keys).unwrap();
    lay.audit_entries = 0;
    let (new_ks, new) = (lay.files[0].new_ks, o.dir.join("new.tfmd"));
    crate::migrate::build_data(&new, &raw, &o.key, &lay).unwrap();
    drop(raw);
    // as the build made it, it verifies
    crate::migrate::verify(&o.path(), &new, &o.key, false, &keys, 0).unwrap();
    let r1 = RawFile::open(&new, &o.key, Access::ReadOnly).unwrap().get(new_ks, b"R1").unwrap().unwrap();
    // (the faults are written into the NEW file, as a transform that got a cell wrong would have made them)
    // a CLEAR date, DAY (position 2), that is another date
    put_row(&new, &o.key, new_ks, b"R1", &rec::set_field(&r1, 2, b"20260402"));
    let e = crate::migrate::verify(&o.path(), &new, &o.key, false, &keys, 0).err().expect("a wrong date is refused").to_string();
    assert!(e.contains("record R1 field 2"), "{}", e);
    // a CLEAR text cell, NAME (position 1), that is another text
    put_row(&new, &o.key, new_ks, b"R1", &rec::set_field(&r1, 1, b"alphX"));
    let e = crate::migrate::verify(&o.path(), &new, &o.key, false, &keys, 0).err().expect("a wrong text is refused").to_string();
    assert!(e.contains("record R1 field 1"), "{}", e);
    // (put right again, it verifies)
    put_row(&new, &o.key, new_ks, b"R1", &r1);
    crate::migrate::verify(&o.path(), &new, &o.key, false, &keys, 0).unwrap();
    // an index entry that is not what the records give
    let ik = catalog::index_ks(new_ks, 2);
    put_row(&new, &o.key, ik, &txn::index_key(&valid_entry(b"20991231"), b"R1"), b"");
    let e = crate::migrate::verify(&o.path(), &new, &o.key, false, &keys, 0).err().expect("a wrong index is refused").to_string();
    assert!(e.contains("index of T.DAY"), "{}", e);
}

const REF_DEF: &str = r#"{"name":"T","fields":[
{"id":1,"pos":1,"name":"NAME","type":"text"},
{"id":2,"pos":2,"name":"BOSS","type":"text","ref":{"file":"T","reverse":"REPORTS"}}],
"indexes":[],"next_field_id":3}"#;

#[test]
fn an_encrypted_ref_by_id_that_is_not_in_nfc_is_written_in_nfc_counted_and_verified() {
    let dir = std::env::temp_dir().join(format!("tfmd-dates-ref-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    let o = Old { dir, key: SecretKey::generate(), root: crate::field_root(&SecretKey::generate()) };
    let sql = SqlStore::create(&o.path(), &o.key).unwrap();
    let mut b = Batch::new();
    b.put(1, b"T", &rec(&[b"16", b"0", b"0", b"0", b"", b"0", b"2"]));
    b.put(5, b"T", REF_DEF.as_bytes());
    let nfd = "Cafe\u{301}";
    b.put(16, b"R1", &rec(&[b"one", o.sealed("R1", 2, nfd).as_slice()]));
    sql.batch(b).unwrap();
    drop(sql);
    let raw = o.raw();
    let mut lay = Layout::read_with(&raw, false, &o.keys()).unwrap();
    lay.audit_entries = 0;
    let f = &lay.files[0];
    assert_eq!(f.id_refs, vec![2]);
    // the transform writes the NFC of the value, and counts it
    let r1 = rows_of(&raw, 16).remove(0);
    let mut counts = FileCounts::new(f);
    let (_, out) = f.transform(&r1.key, &r1.value, &o.keys(), Some(&mut counts)).unwrap();
    assert_eq!(counts.refs_normalised, 1);
    let (k, file_id, _) = (o.keys().v2_key(&f.row.id, f.row.key_fid(2)).unwrap(), f.row.id.clone(), 0);
    let plain = record::enc::open_v2(&k, Bound { file_id: &file_id, fid: f.row.key_fid(2) }, b"R1", rec::field_slice(&out, 2)).unwrap();
    assert_eq!(plain, "Caf\u{e9}".as_bytes());
    // and the verification's expectation is the NFC of the old text: the whole move verifies
    let new = o.dir.join("new.tfmd");
    crate::migrate::build_data(&new, &raw, &o.key, &lay).unwrap();
    drop(raw);
    crate::migrate::verify(&o.path(), &new, &o.key, false, &o.keys(), 0).unwrap();
}

#[test]
fn the_verification_compares_an_encrypted_date_by_what_it_holds() {
    let o = old_file();
    let raw = o.raw();
    let lay = Layout::read_with(&raw, false, &o.keys()).unwrap();
    let f = &lay.files[0];
    let r1 = rows_of(&raw, 16).into_iter().find(|r| r.key == b"R1").unwrap();
    // two builds of one record are the same bytes (the move seals with a derived nonce: a restore of the same
    // database is moved to the same values), and are equal as compared
    let (a, b) = (f.move_record(&r1.key, &r1.value, &o.keys(), None).unwrap().remove(0), f.move_record(&r1.key, &r1.value, &o.keys(), None).unwrap().remove(0));
    assert_eq!(a.value, b.value, "sealing in the move is deterministic");
    assert_eq!(f.comparable(&a.key, &a.value, &o.keys()).unwrap(), f.comparable(&b.key, &b.value, &o.keys()).unwrap());
    // a record whose encrypted date is another is not equal
    let r4 = rows_of(&raw, 16).into_iter().find(|r| r.key == b"R4").unwrap();
    // (R4's sealed value is bound to R4: put under the id R1 it does not open, and the move refuses it - it never
    // carries a value it could not open)
    assert!(f.move_record(b"R1", &r4.value, &o.keys(), None).is_err());
}

#[test]
fn an_encrypted_value_that_does_not_open_is_counted_and_never_guessed() {
    let o = old_file();
    let raw = o.raw();
    let lay = Layout::read_with(&raw, false, &o.keys()).unwrap();
    let f = &lay.files[0];
    let r1 = rows_of(&raw, 16).into_iter().find(|r| r.key == b"R1").unwrap();
    // the same record under another key (a database that was keyed under another name)
    let wrong = MoveKeys::new(Some(o.root.clone()), vec!["other".to_string()]);
    let mut counts = FileCounts::new(f);
    assert_eq!(f.transform(&r1.key, &r1.value, &wrong, Some(&mut counts)), Err("SECRET".to_string()));
    assert_eq!((counts.enc[0].unopened, counts.enc[0].unopened_ids.clone()), (1, vec!["R1".to_string()]));
    // with the name in the key file as a second candidate it opens
    let both = MoveKeys::new(Some(o.root.clone()), vec!["other".to_string(), "t".to_string()]);
    assert!(f.transform(&r1.key, &r1.value, &both, None).is_ok());
    // no keys at all: the layout refuses the file (nothing is rewritten)
    let none = Layout::read_with(&raw, false, &MoveKeys::none()).unwrap();
    assert!(none.refusals.iter().any(|r| r.starts_with("T.SECRET") && r.contains("master key")), "{:?}", none.refusals);
}
