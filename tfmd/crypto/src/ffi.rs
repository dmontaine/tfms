// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The only module with `unsafe`: hand-written declarations of the libsodium functions used, and
//! safe wrappers that check every length before the call.

use std::os::raw::{c_char, c_int, c_uchar, c_ulonglong, c_void};
use std::sync::Once;

pub const KEY_BYTES: usize = 32;
pub const NONCE_BYTES: usize = 24;
pub const TAG_BYTES: usize = 16;

extern "C" {
    fn sodium_init() -> c_int;
    fn randombytes_buf(buf: *mut c_void, size: usize);
    fn sodium_memzero(pnt: *mut c_void, len: usize);
    fn crypto_aead_xchacha20poly1305_ietf_encrypt(
        c: *mut c_uchar,
        clen_p: *mut c_ulonglong,
        m: *const c_uchar,
        mlen: c_ulonglong,
        ad: *const c_uchar,
        adlen: c_ulonglong,
        nsec: *const c_uchar,
        npub: *const c_uchar,
        k: *const c_uchar,
    ) -> c_int;
    fn crypto_aead_xchacha20poly1305_ietf_decrypt(
        m: *mut c_uchar,
        mlen_p: *mut c_ulonglong,
        nsec: *mut c_uchar,
        c: *const c_uchar,
        clen: c_ulonglong,
        ad: *const c_uchar,
        adlen: c_ulonglong,
        npub: *const c_uchar,
        k: *const c_uchar,
    ) -> c_int;
    fn crypto_pwhash_str_alg(
        out: *mut c_char,
        passwd: *const c_char,
        passwdlen: c_ulonglong,
        opslimit: c_ulonglong,
        memlimit: usize,
        alg: c_int,
    ) -> c_int;
    fn crypto_pwhash_str_verify(hash: *const c_char, passwd: *const c_char, passwdlen: c_ulonglong) -> c_int;
    fn crypto_pwhash(
        out: *mut c_uchar,
        outlen: c_ulonglong,
        passwd: *const c_char,
        passwdlen: c_ulonglong,
        salt: *const c_uchar,
        opslimit: c_ulonglong,
        memlimit: usize,
        alg: c_int,
    ) -> c_int;
    fn crypto_pwhash_opslimit_moderate() -> usize;
    fn crypto_pwhash_memlimit_moderate() -> usize;
    fn crypto_pwhash_opslimit_interactive() -> usize;
    fn crypto_pwhash_memlimit_interactive() -> usize;
    fn crypto_hash_sha256(out: *mut c_uchar, input: *const c_uchar, inlen: c_ulonglong) -> c_int;
    fn crypto_generichash(
        out: *mut c_uchar,
        outlen: usize,
        input: *const c_uchar,
        inlen: c_ulonglong,
        key: *const c_uchar,
        keylen: usize,
    ) -> c_int;
}

static INIT: Once = Once::new();

/// Initialises libsodium once; every wrapper calls it first.
pub fn init() {
    INIT.call_once(|| {
        // SAFETY: sodium_init takes no arguments and is safe to call at any time; it is made
        // once here, before any other libsodium call.
        let rc = unsafe { sodium_init() };
        assert!(rc >= 0, "libsodium failed to initialise");
    });
}

pub fn random(buf: &mut [u8]) {
    init();
    // SAFETY: `buf` is a valid writable region of exactly `buf.len()` bytes.
    unsafe { randombytes_buf(buf.as_mut_ptr() as *mut c_void, buf.len()) }
}

/// Overwrites `buf` with zeros in a way the optimiser may not remove.
pub fn wipe(buf: &mut [u8]) {
    init();
    // SAFETY: `buf` is a valid writable region of exactly `buf.len()` bytes.
    unsafe { sodium_memzero(buf.as_mut_ptr() as *mut c_void, buf.len()) }
}

/// Output: ciphertext followed by the 16-byte tag. `key` and `nonce` lengths are enforced by type.
pub fn aead_encrypt(
    key: &[u8; KEY_BYTES],
    nonce: &[u8; NONCE_BYTES],
    ad: &[u8],
    plain: &[u8],
) -> Vec<u8> {
    init();
    let mut out = vec![0u8; plain.len() + TAG_BYTES];
    let mut clen: c_ulonglong = 0;
    // SAFETY: `out` has room for plain.len()+16 bytes as the function requires; `plain`, `ad` are
    // valid for their lengths; nsec is documented as unused and may be null; `nonce` is 24 bytes
    // and `key` 32 bytes by their array types.
    let rc = unsafe {
        crypto_aead_xchacha20poly1305_ietf_encrypt(
            out.as_mut_ptr(),
            &mut clen,
            plain.as_ptr(),
            plain.len() as c_ulonglong,
            ad.as_ptr(),
            ad.len() as c_ulonglong,
            std::ptr::null(),
            nonce.as_ptr(),
            key.as_ptr(),
        )
    };
    assert_eq!(rc, 0, "aead encrypt cannot fail");
    out.truncate(clen as usize);
    out
}

/// None when the tag does not verify (wrong key, nonce, associated data, or altered bytes).
pub fn aead_decrypt(
    key: &[u8; KEY_BYTES],
    nonce: &[u8; NONCE_BYTES],
    ad: &[u8],
    sealed: &[u8],
) -> Option<Vec<u8>> {
    init();
    if sealed.len() < TAG_BYTES {
        return None;
    }
    let mut out = vec![0u8; sealed.len() - TAG_BYTES];
    let mut mlen: c_ulonglong = 0;
    // SAFETY: `out` has room for sealed.len()-16 bytes as the function requires; `sealed` and
    // `ad` are valid for their lengths; nsec is documented as unused and may be null; `nonce`
    // is 24 bytes and `key` 32 bytes by their array types.
    let rc = unsafe {
        crypto_aead_xchacha20poly1305_ietf_decrypt(
            out.as_mut_ptr(),
            &mut mlen,
            std::ptr::null_mut(),
            sealed.as_ptr(),
            sealed.len() as c_ulonglong,
            ad.as_ptr(),
            ad.len() as c_ulonglong,
            nonce.as_ptr(),
            key.as_ptr(),
        )
    };
    if rc != 0 {
        wipe(&mut out);
        return None;
    }
    out.truncate(mlen as usize);
    Some(out)
}

/// SHA-256 (libsodium's own, already linked): what PKCE `S256` (RFC 7636) is defined over.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    init();
    let mut out = [0u8; 32];
    // SAFETY: `out` is 32 bytes, the size libsodium writes; `data` is valid for its length.
    unsafe { crypto_hash_sha256(out.as_mut_ptr(), data.as_ptr(), data.len() as c_ulonglong) };
    out
}

/// BLAKE2b with output length `out_len` (16..=64) and an optional key (16..=64 bytes).
pub fn blake2b(key: Option<&[u8]>, data: &[u8], out_len: usize) -> Option<Vec<u8>> {
    init();
    if !(16..=64).contains(&out_len) {
        return None;
    }
    if let Some(k) = key {
        if !(16..=64).contains(&k.len()) {
            return None;
        }
    }
    let mut out = vec![0u8; out_len];
    let (kp, kl) = match key {
        Some(k) => (k.as_ptr(), k.len()),
        None => (std::ptr::null(), 0),
    };
    // SAFETY: `out` is valid for out_len bytes; `data` for its length; the key pointer is either
    // null with length 0 or valid for kl bytes; lengths were range-checked above.
    let rc = unsafe {
        crypto_generichash(
            out.as_mut_ptr(),
            out_len,
            data.as_ptr(),
            data.len() as c_ulonglong,
            kp,
            kl,
        )
    };
    if rc != 0 {
        return None;
    }
    Some(out)
}

/// Bytes of a `crypto_pwhash_str` result, the terminating NUL included.
const PWHASH_STR_BYTES: usize = 128;
/// `crypto_pwhash_ALG_ARGON2ID13`.
const ALG_ARGON2ID13: c_int = 2;

/// Argon2id password hash in libsodium's text form (`$argon2id$...`); the cost parameters are
/// part of the text, so `pwhash_verify` needs no setting. `moderate` picks libsodium's
/// "moderate" limits, otherwise its "interactive" ones. None only if libsodium runs out of memory.
pub fn pwhash(password: &[u8], moderate: bool) -> Option<String> {
    init();
    // SAFETY: these four functions take no arguments and only return a constant.
    let (ops, mem) = unsafe {
        if moderate {
            (crypto_pwhash_opslimit_moderate(), crypto_pwhash_memlimit_moderate())
        } else {
            (crypto_pwhash_opslimit_interactive(), crypto_pwhash_memlimit_interactive())
        }
    };
    let mut out = [0 as c_char; PWHASH_STR_BYTES];
    // SAFETY: `out` is the 128 bytes the function documents as its output size; `password` is
    // valid for its length; the limits come from libsodium itself; ALG_ARGON2ID13 is a defined
    // algorithm constant.
    let rc = unsafe {
        crypto_pwhash_str_alg(out.as_mut_ptr(), password.as_ptr() as *const c_char, password.len() as c_ulonglong, ops as c_ulonglong, mem, ALG_ARGON2ID13)
    };
    if rc != 0 {
        return None;
    }
    let bytes: Vec<u8> = out.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect();
    String::from_utf8(bytes).ok()
}

/// Argon2id13 (libsodium's raw `crypto_pwhash`, 32-byte output) of `password` with a 16-byte `salt` and explicit cost numbers: the key of a
/// sealed kit file.  None when libsodium cannot allocate `memlimit` bytes (or refuses the numbers).
pub fn pwhash_raw(password: &[u8], salt: &[u8; 16], ops: u64, memlimit: usize) -> Option<[u8; KEY_BYTES]> {
    init();
    let mut out = [0u8; KEY_BYTES];
    // SAFETY: `out` is 32 bytes and `outlen` says 32; `password` is valid for its length (the pointer of an empty slice is not
    // dereferenced when the length is 0); `salt` is the 16 bytes (`crypto_pwhash_SALTBYTES`) the function reads; ALG_ARGON2ID13 is a
    // defined algorithm constant.
    let rc = unsafe { crypto_pwhash(out.as_mut_ptr(), KEY_BYTES as c_ulonglong, password.as_ptr() as *const c_char, password.len() as c_ulonglong, salt.as_ptr(), ops as c_ulonglong, memlimit, ALG_ARGON2ID13) };
    if rc != 0 {
        wipe(&mut out);
        return None;
    }
    Some(out)
}

/// True when `password` matches a hash made by `pwhash` (false for any other text).
pub fn pwhash_verify(hash: &str, password: &[u8]) -> bool {
    init();
    if hash.len() >= PWHASH_STR_BYTES || hash.as_bytes().contains(&0) {
        return false;
    }
    let mut z = [0 as c_char; PWHASH_STR_BYTES];
    for (d, s) in z.iter_mut().zip(hash.as_bytes()) {
        *d = *s as c_char;
    }
    // SAFETY: `z` is a NUL-terminated string within a buffer of the documented size (the copy
    // above leaves at least one trailing zero); `password` is valid for its length.
    let rc = unsafe { crypto_pwhash_str_verify(z.as_ptr(), password.as_ptr() as *const c_char, password.len() as c_ulonglong) };
    rc == 0
}
