// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The known answers of master-key rotation, step R1 (`cleanroom/shared/kat/kat.json`, made by `make-kat.py`): the fingerprint of three
//! made-up master keys and the whole key files of version 2, byte for byte - under m1, re-sealed under m2 as generation 2 (what a routine
//! rotation does to every key file), and the other cases opened and written again.

use crypto::SecretKey;
use db::keyfile::{self, KeyFile, Slot, Slots, SystemKeys};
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

fn int(j: &Json, k: &str) -> u64 {
    match get(j, k) {
        Json::Num(s) => s.parse().expect("a number"),
        _ => panic!("{} is not a number", k),
    }
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()).collect()
}

fn master(k: &Json, which: &str) -> SecretKey {
    SecretKey::from_slice(&unhex(text(get(get(k, "master_fingerprint"), which), "master_hex"))).expect("32 bytes")
}

fn nonce(c: &Json) -> [u8; 24] {
    <[u8; 24]>::try_from(unhex(text(c, "nonce_hex")).as_slice()).expect("24 bytes")
}

/// Slot key byte i = tag + i (mod 256), as the vector says.
fn made_up(tag: u8) -> SecretKey {
    let mut b = [0u8; 32];
    for (i, x) in b.iter_mut().enumerate() {
        *x = tag.wrapping_add(i as u8);
    }
    SecretKey::from_bytes(&b)
}

fn plain_m1(k: &Json) -> KeyFile {
    let c = get(get(k, "key_file_v2"), "plain_m1");
    let m1 = master(k, "m1");
    KeyFile {
        name: text(c, "name").to_string(),
        master_gen: int(c, "master_gen") as u32,
        master_fp: keyfile::fingerprint(&m1),
        db_id: text(c, "db_id").to_string(),
        db_key: Slots::first(made_up(64)),
        field_root: Slots::first(made_up(96)),
        system: None,
    }
}

#[test]
fn the_fingerprint_of_each_known_master_is_the_vector() {
    let k = kat();
    for which in ["m0", "m1", "m2"] {
        let v = get(get(&k, "master_fingerprint"), which);
        let m = SecretKey::from_slice(&unhex(text(v, "master_hex"))).expect("32 bytes");
        let fp = keyfile::fingerprint(&m);
        assert_eq!(crypto::to_hex(&fp), text(v, "key_file_hex"), "{}: the 16 bytes a key file holds", which);
        assert_eq!(keyfile::fingerprint_text(&fp), text(v, "text_lower"), "{}: the text", which);
        // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
        assert_eq!(crypto::to_hex(&crypto::keyed_hash(&m, b"tfmd master key fingerprint v1")), text(v, "digest32_hex"), "{}: the whole digest", which);
    }
}

#[test]
fn a_key_file_made_from_the_vectors_parts_is_the_vectors_bytes() {
    let k = kat();
    let c = get(get(&k, "key_file_v2"), "plain_m1");
    let kf = plain_m1(&k);
    let m1 = master(&k, "m1");
    let bytes = kf.encode_with_nonce(&m1, &nonce(c));
    assert_eq!(crypto::to_hex(&bytes), text(c, "file_hex"));
    assert_eq!(bytes.len() as u64, int(c, "file_len"));
    let back = KeyFile::decode(&bytes, &m1).expect("opens with m1");
    assert!(back.same_as(&kf));
    assert!(KeyFile::decode(&bytes, &master(&k, "m2")).is_err(), "m2 does not open a file sealed under m1");
}

#[test]
fn a_routine_rotation_re_seals_the_same_keys_under_the_new_master_as_the_vectors_generation_2() {
    let k = kat();
    let (m1, m2) = (master(&k, "m1"), master(&k, "m2"));
    let c = get(get(&k, "key_file_v2"), "rewrapped_m2");
    let old = plain_m1(&k);
    let new = old.resealed(&m2, int(c, "master_gen") as u32);
    assert_eq!(crypto::to_hex(&new.encode_with_nonce(&m2, &nonce(c))), text(c, "file_hex"));
    // every key is what it was
    assert!(new.db_key.key().as_bytes() == old.db_key.key().as_bytes() && new.field_root.key().as_bytes() == old.field_root.key().as_bytes());
    assert_eq!((new.master_gen, new.db_key_gen(), new.field_root_gen()), (2, 1, 1));
    // the file a rotation really writes (a fresh nonce) opens with the new master only, and the old master opens nothing of it
    let real = new.encode(&m2);
    assert!(KeyFile::decode(&real, &m2).is_ok());
    assert!(KeyFile::decode(&real, &m1).is_err());
    assert_eq!(keyfile::header_of(&real), Some(("main".to_string(), 2, keyfile::fingerprint(&m2))));
}

#[test]
fn the_cases_with_next_and_kept_slots_and_the_system_file_open_and_read_back_byte_for_byte() {
    let k = kat();
    let m2 = master(&k, "m2");
    for case in ["next_kept_m2", "system_m2"] {
        let c = get(get(&k, "key_file_v2"), case);
        let bytes = unhex(text(c, "file_hex"));
        let kf = KeyFile::decode(&bytes, &m2).unwrap_or_else(|e| panic!("{}: {}", case, e));
        assert_eq!(kf.master_gen as u64, int(c, "master_gen"), "{}", case);
        assert_eq!(kf.encode_with_nonce(&m2, &nonce(c)), bytes, "{}: written again it is the same bytes", case);
    }
    let sys = KeyFile::decode(&unhex(text(get(get(&k, "key_file_v2"), "system_m2"), "file_hex")), &m2).unwrap();
    let s: &SystemKeys = sys.system.as_ref().expect("the system file holds the system keys");
    assert_eq!((s.token.gen(), s.totp.gen(), s.ai.gen()), (1, 1, 1));
    assert_eq!(s.token.key().as_bytes(), made_up(128).as_bytes());
    assert_eq!(s.totp.key().as_bytes(), made_up(144).as_bytes());
    assert_eq!(s.ai.key().as_bytes(), made_up(160).as_bytes());
    let nk = KeyFile::decode(&unhex(text(get(get(&k, "key_file_v2"), "next_kept_m2"), "file_hex")), &m2).unwrap();
    assert!(nk.db_key.next.is_some() && nk.db_key.kept.len() == 2 && nk.field_root.kept.len() == 1);
    let _: Option<&Slot> = nk.db_key.next.as_ref();
}

#[test]
fn rewrap_writes_a_file_the_new_master_opens_keeps_the_old_one_as_prev_and_names_the_new_generation() {
    let dir = std::env::temp_dir().join(format!("tfmd-kat-rewrap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let paths = db::Paths::of(&dir.join("main"));
    let (m1, m2) = (SecretKey::generate(), SecretKey::generate());
    let kf = KeyFile::create("main", &m1, &"ab".repeat(16), false);
    keyfile::write_new(&paths, &m1, &kf).unwrap();
    let old_bytes = std::fs::read(&paths.key).unwrap();
    let wrote = keyfile::rewrap(&paths, &m1, &m2, 2).unwrap();
    assert_eq!((wrote.master_gen, wrote.master_fp), (2, keyfile::fingerprint(&m2)));
    let now = keyfile::read_v2(&paths, &m2).unwrap();
    assert!(now.db_key.key().as_bytes() == kf.db_key.key().as_bytes() && now.field_root.key().as_bytes() == kf.field_root.key().as_bytes());
    assert!(keyfile::read_v2(&paths, &m1).is_err());
    assert_eq!(std::fs::read(keyfile::prev_path(&paths)).unwrap(), old_bytes, "NAME.key.prev holds the old bytes");
    assert!(!keyfile::new_path(&paths).exists());
    keyfile::drop_prev(&paths);
    assert!(!keyfile::prev_path(&paths).exists());
    let _ = std::fs::remove_dir_all(&dir);
}
