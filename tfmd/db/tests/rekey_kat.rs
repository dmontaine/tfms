// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The known answers of rotation step R2 (`cleanroom/shared/kat/kat.json`, made by `make-kat.py`, key-rotation-names.md section 15): one value
//! sealed as `e2` (field root generation 1) and as `e3` (generation 2) with the vector's fixed nonce, the field keys, the blind index entries
//! of generation 1 and 2, and the bytes of `NAME.rotate.intent`.  Each is reproduced EXACTLY and opened.

use crypto::SecretKey;
use record::enc::{self, Bound, FieldError, FieldRing};
use text::json::{self, Json};

fn kat() -> Json {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cleanroom/shared/kat/kat.json");
    json::parse(&std::fs::read_to_string(p).expect("kat.json")).expect("kat.json is JSON")
}

fn get<'a>(j: &'a Json, k: &str) -> &'a Json {
    match j {
        Json::Obj(o) => o.iter().find(|(n, _)| n == k).map(|(_, v)| v).unwrap_or_else(|| panic!("no member {}", k)),
        _ => panic!("not an object"),
    }
}

fn text<'a>(j: &'a Json, k: &str) -> &'a str {
    match get(j, k) {
        Json::Str(s) => s,
        _ => panic!("{} is not text", k),
    }
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()).collect()
}

fn key(s: &str) -> SecretKey {
    SecretKey::from_slice(&unhex(s)).expect("32 bytes")
}

#[test]
fn an_e2_value_and_an_e3_value_are_reproduced_byte_for_byte_and_open() {
    let k = kat();
    let v = get(&k, "r2_values");
    let (root1, root2) = (key(text(v, "root_g1_hex")), key(text(v, "root_g2_hex")));
    let (db_id, file_id) = (text(v, "db_id"), text(v, "file_id"));
    let fid: u32 = match get(v, "key_fid") {
        Json::Num(n) => n.parse().unwrap(),
        _ => panic!(),
    };
    let rid = text(v, "record_id").as_bytes();
    let plain = text(v, "plaintext").as_bytes();
    let nonce = <[u8; 24]>::try_from(unhex(text(v, "nonce_hex")).as_slice()).unwrap();
    let (k1, k2) = (db::field_key_v2(&root1, db_id, file_id, fid), db::field_key_v2(&root2, db_id, file_id, fid));
    assert_eq!(crypto::to_hex(k1.as_bytes()), text(v, "field_key_g1_hex"));
    assert_eq!(crypto::to_hex(k2.as_bytes()), text(v, "field_key_g2_hex"));
    let b = Bound { file_id, fid };
    let e2 = enc::seal_at(&k1, 1, b, rid, plain, Some(&nonce));
    let e3 = enc::seal_at(&k2, 2, b, rid, plain, Some(&nonce));
    assert_eq!(e2, text(v, "e2_text").as_bytes(), "generation 1 is `e2`, as ever");
    assert_eq!(e3, text(v, "e3_text").as_bytes(), "generation 2 is `e3:2:`");
    assert_eq!(e2, unhex(text(v, "e2_hex")));
    assert_eq!(e3, unhex(text(v, "e3_hex")));
    // the dispatcher opens each by the generation it names
    let ring = FieldRing { current: (2, k2.clone()), kept: vec![(1, k1.clone())], accept_kept: true };
    assert_eq!(enc::open_value(&ring, b, rid, &e3).unwrap(), plain);
    assert_eq!(enc::open_value(&ring, b, rid, &e2).unwrap(), plain);
    assert_eq!((enc::value_generation(&e2), enc::value_generation(&e3)), (Some(1), Some(2)));
    // once the database is `done` the live path accepts only the current generation
    let done = FieldRing { accept_kept: false, ..ring.clone() };
    assert_eq!(enc::open_value(&done, b, rid, &e3).unwrap(), plain);
    assert_eq!(enc::open_value(&done, b, rid, &e2), Err(FieldError::Retired(1)));
    // a value cannot be moved to another generation's slot, record, field or file
    let other_ring = FieldRing { current: (2, k1.clone()), kept: Vec::new(), accept_kept: false };
    assert_eq!(enc::open_value(&other_ring, b, rid, &e3), Err(FieldError::Authentication), "the generation-1 key does not open an e3 value");
    assert_eq!(enc::open_value(&ring, b, b"O1002", &e3), Err(FieldError::Authentication));
    assert_eq!(enc::open_value(&ring, Bound { file_id, fid: fid + 1 }, rid, &e3), Err(FieldError::Authentication));
    let renumbered: Vec<u8> = String::from_utf8(e3.clone()).unwrap().replacen("e3:2:", "e3:3:", 1).into_bytes();
    assert_eq!(enc::open_value(&FieldRing { current: (3, k2.clone()), kept: Vec::new(), accept_kept: false }, b, rid, &renumbered), Err(FieldError::Authentication), "G is inside the associated data");
    // `e3:1:` and the other malformed forms are refused, never read as generation 1
    for bad in ["\u{1}e3:1:AAAA", "\u{1}e3:02:AAAA", "\u{1}e3::AAAA", "\u{1}e3:+2:AAAA", "\u{1}e3:2", "\u{1}e3:4294967296:AAAA"] {
        assert_eq!(enc::open_value(&ring, b, rid, bad.as_bytes()), Err(FieldError::Malformed), "{:?}", bad);
        assert_eq!(enc::value_generation(bad.as_bytes()), None);
    }
    assert!(enc::is_encrypted(&e3) && enc::is_v3(&e3) && !enc::is_v2(&e3));
}

#[test]
fn the_blind_entries_of_generation_1_and_2_are_reproduced() {
    let k = kat();
    let v = get(&k, "r2_values");
    let e = get(&k, "r2_blind_entries");
    let (root1, root2) = (key(text(v, "root_g1_hex")), key(text(v, "root_g2_hex")));
    let (db_id, file_id) = (text(v, "db_id"), text(v, "file_id"));
    let fid: u32 = match get(v, "key_fid") {
        Json::Num(n) => n.parse().unwrap(),
        _ => panic!(),
    };
    let typed = unhex(text(e, "typed_key_hex"));
    let (h1, h2) = (catalog::state::blind_hash_key(&db::field_key_v2(&root1, db_id, file_id, fid)), catalog::state::blind_hash_key(&db::field_key_v2(&root2, db_id, file_id, fid)));
    assert_eq!(crypto::to_hex(h1.as_bytes()), text(e, "blind_key_g1_hex"));
    assert_eq!(crypto::to_hex(h2.as_bytes()), text(e, "blind_key_g2_hex"));
    assert_eq!(crypto::to_hex(&catalog::blind_entry_gen(1, &h1, &typed)), text(e, "entry_g1_hex"));
    assert_eq!(crypto::to_hex(&catalog::blind_entry_gen(2, &h2, &typed)), text(e, "entry_g2_hex"));
    assert_eq!(catalog::blind_entry(&h1, &typed), unhex(text(e, "entry_g1_hex")), "generation 1 is `[3] || H`, as built");
    // a lookup computes the entry of every generation the database may read
    let ring = FieldRing { current: (2, db::field_key_v2(&root2, db_id, file_id, fid)), kept: vec![(1, db::field_key_v2(&root1, db_id, file_id, fid))], accept_kept: true };
    let both = catalog::blind_entries(&catalog::BlindKeys::new(ring.clone()), &typed);
    assert_eq!(both, vec![unhex(text(e, "entry_g2_hex")), unhex(text(e, "entry_g1_hex"))]);
    let only_current = catalog::blind_entries(&catalog::BlindKeys::new(FieldRing { accept_kept: false, ..ring }), &typed);
    assert_eq!(only_current, vec![unhex(text(e, "entry_g2_hex"))]);
}

#[test]
fn the_intent_is_reproduced_byte_for_byte() {
    let k = kat();
    let want = text(get(&k, "r2_intent"), "text");
    let it = db::rekey::Intent {
        db: "main".into(),
        db_id: "0123456789abcdef0123456789abcdef".into(),
        state: "swapping".into(),
        db_key_from: 1,
        db_key_to: 2,
        db_key_id_from: "00112233445566ff".into(),
        db_key_id_to: "8899aabbccddeeff".into(),
        field_root_from: 1,
        field_root_to: 2,
        archive_seq: 42,
        archive_hash: "ab".repeat(32),
        audit_head: "cd".repeat(32),
    };
    assert_eq!(it.to_text(), want);
    assert_eq!(db::rekey::Intent::parse(want), Some(it));
    let building = want.replace("\"swapping\"", "\"building\"");
    assert_eq!(db::rekey::Intent::parse(&building).map(|i| i.state), Some("building".to_string()));
}
