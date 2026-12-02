// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Cryptography for WebMV on libsodium: random keys, key wrapping, XChaCha20-Poly1305 with
//! associated data, keyed BLAKE2b, and wiping of key memory.

mod ffi;

use std::fmt;

pub use ffi::{KEY_BYTES, NONCE_BYTES, TAG_BYTES};

#[derive(Debug, PartialEq, Eq)]
pub enum CryptoError {
    /// The ciphertext is too short to hold a nonce and a tag.
    Malformed,
    /// The tag did not verify: wrong key, wrong associated data, or altered bytes.
    Authentication,
    /// A hash length or key length outside what BLAKE2b allows.
    BadLength,
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CryptoError::Malformed => "ciphertext is malformed",
            CryptoError::Authentication => "authentication failed",
            CryptoError::BadLength => "length out of range",
        })
    }
}

impl std::error::Error for CryptoError {}

/// A 256-bit key. Its memory is wiped when it is dropped; it does not print its value.
pub struct SecretKey([u8; KEY_BYTES]);

impl SecretKey {
    pub fn generate() -> SecretKey {
        let mut k = [0u8; KEY_BYTES];
        ffi::random(&mut k);
        SecretKey(k)
    }

    pub fn from_bytes(b: &[u8; KEY_BYTES]) -> SecretKey {
        SecretKey(*b)
    }

    /// None unless `b` is exactly 32 bytes.
    pub fn from_slice(b: &[u8]) -> Option<SecretKey> {
        let a: [u8; KEY_BYTES] = b.try_into().ok()?;
        Some(SecretKey(a))
    }

    pub fn as_bytes(&self) -> &[u8; KEY_BYTES] {
        &self.0
    }
}

impl Clone for SecretKey {
    fn clone(&self) -> SecretKey {
        SecretKey(self.0)
    }
}

impl Drop for SecretKey {
    fn drop(&mut self) {
        ffi::wipe(&mut self.0);
    }
}

impl fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretKey(..)")
    }
}

/// Overwrites a buffer with zeros (not optimised away).
pub fn wipe(buf: &mut [u8]) {
    ffi::wipe(buf);
}

pub fn random_bytes(n: usize) -> Vec<u8> {
    let mut v = vec![0u8; n];
    ffi::random(&mut v);
    v
}

/// Encrypts `plain` under `key` with a fresh random nonce, binding `ad`. Output: nonce, ciphertext, tag.
pub fn seal(key: &SecretKey, ad: &[u8], plain: &[u8]) -> Vec<u8> {
    let mut nonce = [0u8; NONCE_BYTES];
    ffi::random(&mut nonce);
    let mut out = Vec::with_capacity(NONCE_BYTES + plain.len() + TAG_BYTES);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ffi::aead_encrypt(&key.0, &nonce, ad, plain));
    out
}

/// FOR THE STORAGE MOVE AND REPLAY ONLY; every ordinary write uses `seal` (random nonce).
/// SIV-style: no nonce is used for two different messages under one key, and the only thing it
/// reveals is that two messages with the same key and associated data are equal.
///
/// As `seal`, with the nonce DERIVED (keyed hash of the associated data and the plaintext, under a
/// key derived from `key`): the same key, associated data and plaintext always give the same
/// sealed bytes, and a nonce repeats only for the very same message, which then gives the very same
/// ciphertext.  The storage move uses it so that moving a copy of a database again (a restore)
/// gives byte-equal values, and so that a verification can compare what it made with what was written.
pub fn seal_deterministic(key: &SecretKey, ad: &[u8], plain: &[u8]) -> Vec<u8> {
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    let nonce_key = SecretKey::from_bytes(&keyed_hash(key, b"tfmd deterministic nonce key v1"));
    let mut d = Vec::with_capacity(8 + ad.len() + plain.len());
    d.extend_from_slice(&(ad.len() as u64).to_be_bytes());
    d.extend_from_slice(ad);
    d.extend_from_slice(plain);
    let h = keyed_hash(&nonce_key, &d);
    let nonce: [u8; NONCE_BYTES] = h[..NONCE_BYTES].try_into().expect("a nonce is shorter than a hash");
    let mut out = Vec::with_capacity(NONCE_BYTES + plain.len() + TAG_BYTES);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ffi::aead_encrypt(&key.0, &nonce, ad, plain));
    out
}

/// Reverses `seal`; fails unless key and `ad` are exactly those used to seal.
pub fn open(key: &SecretKey, ad: &[u8], sealed: &[u8]) -> Result<Vec<u8>, CryptoError> {
    if sealed.len() < NONCE_BYTES + TAG_BYTES {
        return Err(CryptoError::Malformed);
    }
    let nonce: [u8; NONCE_BYTES] = sealed[..NONCE_BYTES].try_into().unwrap();
    ffi::aead_decrypt(&key.0, &nonce, ad, &sealed[NONCE_BYTES..]).ok_or(CryptoError::Authentication)
}

// historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
const WRAP_AD: &[u8] = b"tfmd key wrap v1";

/// The database key wrapped by the master key, ready to store in `<database>.key`.
pub fn wrap_key(master: &SecretKey, db_key: &SecretKey) -> Vec<u8> {
    seal(master, WRAP_AD, &db_key.0)
}

/// The database key back from its wrapped form; `Authentication` for a wrong master key or an altered file.
pub fn unwrap_key(master: &SecretKey, wrapped: &[u8]) -> Result<SecretKey, CryptoError> {
    let mut plain = open(master, WRAP_AD, wrapped)?;
    let k = SecretKey::from_slice(&plain).ok_or(CryptoError::Malformed);
    wipe(&mut plain);
    k
}

/// Keyed BLAKE2b-256 (used for blind indexes). The key must be 16 to 64 bytes.
pub fn keyed_hash(key: &SecretKey, data: &[u8]) -> [u8; 32] {
    let v = ffi::blake2b(Some(&key.0), data, 32).expect("lengths are fixed and valid");
    v.try_into().unwrap()
}

/// Unkeyed BLAKE2b-256 (for hash chains in journals).
pub fn hash(data: &[u8]) -> [u8; 32] {
    let v = ffi::blake2b(None, data, 32).expect("lengths are fixed and valid");
    v.try_into().unwrap()
}

/// SHA-256 (PKCE `S256`).  Everything else here that hashes is BLAKE2b.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    ffi::sha256(data)
}

/// BLAKE2b of arbitrary output length 16..=64 with an optional key.
pub fn blake2b(key: Option<&[u8]>, data: &[u8], out_len: usize) -> Result<Vec<u8>, CryptoError> {
    ffi::blake2b(key, data, out_len).ok_or(CryptoError::BadLength)
}

pub fn to_hex(b: &[u8]) -> String {
    const D: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for &x in b {
        s.push(D[(x >> 4) as usize] as char);
        s.push(D[(x & 15) as usize] as char);
    }
    s
}

/// Argon2id hash of a password (libsodium text form). `moderate`: the "moderate" limits the
/// server uses; false: the "interactive" ones, for tests.
pub fn password_hash(password: &[u8], moderate: bool) -> String {
    ffi::pwhash(password, moderate).expect("libsodium could not hash (out of memory)")
}

/// The key of a sealed kit file (backups stage 6, row 30 / 116): Argon2id version 1.3, parallelism 1, a 32-byte output, the passphrase's
/// bytes with no terminator.  `None` when libsodium cannot allocate `memlimit` bytes.  The numbers are given, never a libsodium name.
pub fn kit_key(passphrase: &[u8], salt: &[u8; 16], ops: u64, memlimit: usize) -> Option<SecretKey> {
    let mut k = ffi::pwhash_raw(passphrase, salt, ops, memlimit)?;
    let key = SecretKey::from_bytes(&k);
    wipe(&mut k);
    Some(key)
}

/// XChaCha20-Poly1305 with a GIVEN nonce (the sealed kit file's, which is part of its frozen header): `ciphertext || tag`.
pub fn seal_with_nonce(key: &SecretKey, nonce: &[u8; NONCE_BYTES], ad: &[u8], plain: &[u8]) -> Vec<u8> {
    ffi::aead_encrypt(&key.0, nonce, ad, plain)
}

/// Reverses `seal_with_nonce` (`ciphertext || tag`); `Authentication` for a wrong key, nonce or associated data or altered bytes.
pub fn open_with_nonce(key: &SecretKey, nonce: &[u8; NONCE_BYTES], ad: &[u8], sealed: &[u8]) -> Result<Vec<u8>, CryptoError> {
    ffi::aead_decrypt(&key.0, nonce, ad, sealed).ok_or(CryptoError::Authentication)
}

/// Checks a password against a `password_hash` result.
pub fn password_verify(hash: &str, password: &[u8]) -> bool {
    ffi::pwhash_verify(hash, password)
}

/// Equal contents, in time that does not depend on where they differ.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}
