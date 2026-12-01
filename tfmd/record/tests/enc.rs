// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Test group 6 (field part): field ciphertext is bound to its record and field; blind indexes.

use crypto::SecretKey;
use record::enc::*;
use record::{FIELD_MARK, SUBVALUE_MARK, VALUE_MARK};

fn rec() -> Vec<u8> {
    let mut d = b"Ann".to_vec();
    d.push(FIELD_MARK);
    d.extend_from_slice(b"123-45-6789");
    d.push(VALUE_MARK);
    d.extend_from_slice(b"second value");
    d.push(SUBVALUE_MARK);
    d.extend_from_slice("sub \u{e9}".as_bytes());
    d.push(FIELD_MARK);
    d.extend_from_slice(b"Paris");
    d
}

#[test]
fn field_round_trip_leaves_other_fields_alone() {
    let k = SecretKey::generate();
    let r = rec();
    let e = encrypt_field(&k, b"cust1", 2, &r).unwrap();
    assert_ne!(e, r);
    let fields: Vec<&[u8]> = e.split(|&b| b == FIELD_MARK).collect();
    assert_eq!(fields.len(), 3, "the encrypted form holds no marks");
    assert_eq!(fields[0], b"Ann");
    assert_eq!(fields[2], b"Paris");
    assert!(is_encrypted(fields[1]));
    assert!(!e.windows(11).any(|w| w == b"123-45-6789"));
    assert_eq!(decrypt_field(&k, b"cust1", 2, &e).unwrap(), r);
    assert_eq!(open_field(&k, b"cust1", 2, fields[1]).unwrap().len(), r.split(|&b| b == FIELD_MARK).nth(1).unwrap().len());
    // two encryptions of the same text differ (fresh nonce)
    assert_ne!(encrypt_field(&k, b"cust1", 2, &r).unwrap(), e);
}

#[test]
fn ciphertext_moved_to_another_record_or_field_refuses() {
    let k = SecretKey::generate();
    let r = rec();
    let e = encrypt_field(&k, b"cust1", 2, &r).unwrap();
    assert_eq!(decrypt_field(&k, b"cust2", 2, &e), Err(FieldError::Authentication), "another record");
    assert_eq!(decrypt_field(&k, b"cust1", 3, &e), Err(FieldError::NotEncrypted), "another field (plain text there)");
    // the ciphertext copied into field 3 of the same record, and read as field 3
    let c = e.split(|&b| b == FIELD_MARK).nth(1).unwrap().to_vec();
    let mut moved = e.clone();
    moved.push(FIELD_MARK);
    moved.extend_from_slice(&c);
    assert_eq!(decrypt_field(&k, b"cust1", 4, &moved), Err(FieldError::Authentication), "another field number");
    assert_eq!(decrypt_field(&SecretKey::generate(), b"cust1", 2, &e), Err(FieldError::Authentication), "wrong key");
    // altered text
    let mut bad2 = e.clone();
    let pos = bad2.iter().position(|&b| b == FIELD_MARK).unwrap() + 12;
    bad2[pos] = if bad2[pos] == b'A' { b'B' } else { b'A' };
    assert!(matches!(decrypt_field(&k, b"cust1", 2, &bad2), Err(FieldError::Authentication) | Err(FieldError::Malformed)));
    assert_eq!(decrypt_field(&k, b"cust1", 0, &e), Err(FieldError::BadFieldNumber));
}

#[test]
fn encrypting_beyond_the_last_field_creates_it_and_masks_work() {
    let k = SecretKey::generate();
    let e = encrypt_field(&k, b"x", 5, b"a").unwrap();
    assert_eq!(e.iter().filter(|&&b| b == FIELD_MARK).count(), 4);
    assert_eq!(decrypt_field(&k, b"x", 5, &e).unwrap(), b"a\x1d\x1d\x1d\x1d");
    let m = mask_field(2, &rec(), b"*****").unwrap();
    assert_eq!(m.split(|&b| b == FIELD_MARK).nth(1).unwrap(), b"*****");
}

#[test]
fn blind_index_exact_match_lookup() {
    let k = SecretKey::generate();
    let a = blind_index(&k, b"123-45-6789");
    assert_eq!(a, blind_index(&k, b"  123-45-6789 "));
    assert_eq!(blind_index(&k, "\u{c9}MILE".as_bytes()), blind_index(&k, "\u{e9}mile".as_bytes()));
    assert_ne!(a, blind_index(&k, b"123-45-6780"));
    assert_ne!(a, blind_index(&SecretKey::generate(), b"123-45-6789"));
    // a lookup table of blind index -> record id, as the index layer would hold it
    let mut table = std::collections::BTreeMap::new();
    for (id, ssn) in [("c1", "111-11-1111"), ("c2", "222-22-2222"), ("c3", "333-33-3333")] {
        table.insert(blind_index(&k, ssn.as_bytes()).to_vec(), id);
    }
    assert_eq!(table.get(&blind_index(&k, b"222-22-2222").to_vec()), Some(&"c2"));
    assert_eq!(table.get(&blind_index(&k, b"444-44-4444").to_vec()), None);
}

const FILE: &str = "0123456789abcdef0123456789abcdef";

#[test]
fn a_version_2_value_is_marked_e2_and_bound_to_file_field_and_record() {
    let k = SecretKey::generate();
    let b = Bound { file_id: FILE, fid: 7 };
    let s = seal_v2(&k, b, b"cust1", b"123-45-6789");
    assert!(s.starts_with(b"\x01e2:") && is_v2(&s) && !is_v1(&s) && is_encrypted(&s));
    assert_eq!(open_v2(&k, b, b"cust1", &s).unwrap(), b"123-45-6789");
    // another record, another field id, another file, another key: none opens it
    assert_eq!(open_v2(&k, b, b"cust2", &s), Err(FieldError::Authentication), "another record");
    assert_eq!(open_v2(&k, Bound { file_id: FILE, fid: 8 }, b"cust1", &s), Err(FieldError::Authentication), "another field");
    assert_eq!(open_v2(&k, Bound { file_id: &"f".repeat(32), fid: 7 }, b"cust1", &s), Err(FieldError::Authentication), "another file");
    assert_eq!(open_v2(&SecretKey::generate(), b, b"cust1", &s), Err(FieldError::Authentication), "another key");
    // a version-1 value is not a version-2 value, and the other way round
    let v1 = seal_field(&k, b"cust1", 2, b"x").unwrap();
    assert_eq!(open_v2(&k, b, b"cust1", &v1), Err(FieldError::NotEncrypted));
    assert_eq!(open_field(&k, b"cust1", 2, &s), Err(FieldError::NotEncrypted));
    assert!(is_v1(&v1) && is_encrypted(&v1) && !is_v2(&v1));
    // a record id that holds its own length-prefix bytes does not run into the field id
    let t = seal_v2(&k, Bound { file_id: FILE, fid: 1 }, b"\x00\x00\x00\x01\x00", b"y");
    assert!(open_v2(&k, Bound { file_id: FILE, fid: 1 }, b"\x00\x00\x00\x01\x00", &t).is_ok());
    assert!(open_v2(&k, Bound { file_id: FILE, fid: 0x0100 }, b"\x00\x00\x01\x00", &t).is_err());
}

#[test]
fn a_version_2_field_round_trips_inside_a_record_and_the_move_seals_the_same_bytes_every_time() {
    let k = SecretKey::generate();
    let b = Bound { file_id: FILE, fid: 3 };
    let r = rec();
    let e = encrypt_field_v2(&k, b, b"cust1", 2, &r).unwrap();
    assert_ne!(e, r);
    assert_eq!(decrypt_field_v2(&k, b, b"cust1", 2, &e).unwrap(), r);
    assert_eq!(decrypt_field_v2(&k, b, b"cust2", 2, &e), Err(FieldError::Authentication));
    // ordinary sealing is random; the move's is derived (a restore of a database moves to the same bytes)
    assert_ne!(seal_v2(&k, b, b"x", b"a"), seal_v2(&k, b, b"x", b"a"));
    assert_eq!(seal_v2_deterministic(&k, b, b"x", b"a"), seal_v2_deterministic(&k, b, b"x", b"a"));
    assert_ne!(seal_v2_deterministic(&k, b, b"x", b"a"), seal_v2_deterministic(&k, b, b"y", b"a"));
    assert_ne!(seal_v2_deterministic(&k, b, b"x", b"a"), seal_v2_deterministic(&k, b, b"x", b"b"));
    assert_eq!(open_v2(&k, b, b"x", &seal_v2_deterministic(&k, b, b"x", b"a")).unwrap(), b"a");
}
