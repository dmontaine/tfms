// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

use crypto::*;

#[test]
fn seal_open_roundtrip_and_binding() {
    let k = SecretKey::generate();
    let s = seal(&k, b"ad", b"hello");
    assert_eq!(open(&k, b"ad", &s).unwrap(), b"hello");
    assert_eq!(open(&k, b"other", &s), Err(CryptoError::Authentication));
    assert_eq!(open(&SecretKey::generate(), b"ad", &s), Err(CryptoError::Authentication));
    let mut t = s.clone();
    let n = t.len();
    t[n - 1] ^= 1;
    assert_eq!(open(&k, b"ad", &t), Err(CryptoError::Authentication));
    assert_eq!(open(&k, b"ad", &s[..10]), Err(CryptoError::Malformed));
    // fresh nonce each time
    assert_ne!(seal(&k, b"ad", b"hello"), s);
}

#[test]
fn key_wrapping() {
    let master = SecretKey::generate();
    let db = SecretKey::generate();
    let w = wrap_key(&master, &db);
    assert_eq!(unwrap_key(&master, &w).unwrap().as_bytes(), db.as_bytes());
    assert!(unwrap_key(&SecretKey::generate(), &w).is_err());
    let mut bad = w.clone();
    bad[30] ^= 0x80;
    assert!(unwrap_key(&master, &bad).is_err());
}

#[test]
fn keyed_hash_properties() {
    let k1 = SecretKey::generate();
    let k2 = SecretKey::generate();
    assert_eq!(keyed_hash(&k1, b"x"), keyed_hash(&k1, b"x"));
    assert_ne!(keyed_hash(&k1, b"x"), keyed_hash(&k1, b"y"));
    assert_ne!(keyed_hash(&k1, b"x"), keyed_hash(&k2, b"x"));
    // BLAKE2b-256 of the empty string (RFC 7693 family test value)
    assert_eq!(
        to_hex(&hash(b"")),
        "0e5751c026e543b2e8ab2eb06099daa1d1e5df47778f7787faab45cdf12fe3a8"
    );
    assert_eq!(blake2b(None, b"", 8), Err(CryptoError::BadLength));
}

#[test]
fn a_derived_nonce_gives_the_same_sealed_bytes_for_the_same_message_and_only_then() {
    let k = SecretKey::generate();
    let a = seal_deterministic(&k, b"ad", b"plain");
    assert_eq!(a, seal_deterministic(&k, b"ad", b"plain"));
    assert_ne!(a, seal_deterministic(&k, b"ad", b"plaiN"));
    assert_ne!(a, seal_deterministic(&k, b"aD", b"plain"));
    assert_ne!(a, seal_deterministic(&SecretKey::generate(), b"ad", b"plain"));
    assert_eq!(open(&k, b"ad", &a).unwrap(), b"plain");
    assert_eq!(open(&k, b"aD", &a), Err(CryptoError::Authentication));
    // ordinary sealing stays random
    assert_ne!(seal(&k, b"ad", b"plain"), seal(&k, b"ad", b"plain"));
}

#[test]
fn wipe_zeroes() {
    let mut b = vec![7u8; 40];
    wipe(&mut b);
    assert!(b.iter().all(|&x| x == 0));
}
