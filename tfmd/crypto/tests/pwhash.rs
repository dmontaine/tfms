// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Password hashing (Argon2id through libsodium) and constant-time comparison.

#[test]
fn a_password_hash_verifies_only_its_password() {
    let h = crypto::password_hash(b"correct horse", false);
    assert!(h.starts_with("$argon2id$"), "{}", h);
    assert!(crypto::password_verify(&h, b"correct horse"));
    assert!(!crypto::password_verify(&h, b"correct horsf"));
    assert!(!crypto::password_verify(&h, b""));
    // The salt is random: the same password hashes differently each time.
    assert_ne!(h, crypto::password_hash(b"correct horse", false));
}

#[test]
fn something_that_is_not_a_hash_never_verifies() {
    for bad in ["", "plain", "$argon2id$", "$argon2id$v=19$m=1,t=1,p=1$AAAA$AAAA", "a\0b"] {
        assert!(!crypto::password_verify(bad, b"x"), "{:?}", bad);
    }
    assert!(!crypto::password_verify(&"x".repeat(500), b"x"));
}

#[test]
fn the_moderate_limits_are_costlier_than_the_interactive_ones() {
    let t0 = std::time::Instant::now();
    let a = crypto::password_hash(b"pw", false);
    let fast = t0.elapsed();
    let t1 = std::time::Instant::now();
    let b = crypto::password_hash(b"pw", true);
    let slow = t1.elapsed();
    assert!(slow > fast, "moderate {:?} should cost more than interactive {:?}", slow, fast);
    // The limits are in the text, so verification needs no setting.
    assert!(crypto::password_verify(&a, b"pw") && crypto::password_verify(&b, b"pw"));
    assert!(b.contains("m=262144"), "moderate is 256 MiB: {}", b);
}

#[test]
fn constant_time_equality() {
    assert!(crypto::ct_eq(b"abc", b"abc"));
    assert!(!crypto::ct_eq(b"abc", b"abd"));
    assert!(!crypto::ct_eq(b"abc", b"ab"));
    assert!(crypto::ct_eq(b"", b""));
}
