// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A value sealed under a SYSTEM key that has a generation (`cleanroom/shared/key-rotation-names.md` section 15 D6): a TOTP secret (associated
//! data: the user's name) or an AI provider's key (the provider's name).
//!
//! Generation 1 has no prefix and the bare name as associated data (as every build before rotation wrote it).  A generation G of 2 or more is
//! stored as `G:` + the same base64url text, and the associated data is the name followed by `u32 BE G`: a value cannot be moved to another
//! generation's slot, and no cursor decides which key opens a row - the prefix does.

use crate::totp;
use crypto::SecretKey;

/// The generation a stored text is of: the number before the first `:` (which no base64url text holds), else 1 (no prefix).
pub fn generation_of(stored: &str) -> u32 {
    match stored.split_once(':') {
        Some((g, _)) => g.parse::<u32>().ok().filter(|g| *g >= 2).unwrap_or(0),
        None => 1,
    }
}

fn associated(name: &str, gen: u32) -> Vec<u8> {
    let mut ad = name.as_bytes().to_vec();
    if gen >= 2 {
        ad.extend_from_slice(&gen.to_be_bytes());
    }
    ad
}

/// Seals `plain` under `key` as generation `gen` for the row named `name`.
pub fn seal(key: &SecretKey, gen: u32, name: &str, plain: &[u8]) -> String {
    let body = totp::b64_encode(&crypto::seal(key, &associated(name, gen), plain));
    if gen >= 2 {
        format!("{}:{}", gen, body)
    } else {
        body
    }
}

/// As `seal` with the nonce given (the known answers only).
pub fn seal_with_nonce(key: &SecretKey, gen: u32, name: &str, plain: &[u8], nonce: &[u8; crypto::NONCE_BYTES]) -> String {
    let body = totp::b64_encode(&[nonce.as_slice(), &crypto::seal_with_nonce(key, nonce, &associated(name, gen), plain)].concat());
    if gen >= 2 {
        format!("{}:{}", gen, body)
    } else {
        body
    }
}

/// Opens a stored text with the key of the generation it names (`key_of` gives the key of a generation the system holds, else None).
/// None when the text is malformed, names a generation no key is held for, or does not open.
pub fn open(stored: &str, name: &str, key_of: impl Fn(u32) -> Option<SecretKey>) -> Option<Vec<u8>> {
    let gen = generation_of(stored);
    if gen == 0 {
        return None;
    }
    let body = if gen >= 2 { stored.split_once(':')?.1 } else { stored };
    let sealed = totp::b64_decode(body)?;
    crypto::open(&key_of(gen)?, &associated(name, gen), &sealed).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use text::json::Json;

    fn kat() -> Json {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cleanroom/shared/kat/kat.json");
        text::json::parse(&std::fs::read_to_string(p).expect("kat.json")).expect("kat.json is JSON")
    }

    fn member<'a>(j: &'a Json, k: &str) -> &'a Json {
        match j {
            Json::Obj(o) => o.iter().find(|(n, _)| n == k).map(|(_, v)| v).unwrap_or_else(|| panic!("no member {}", k)),
            _ => panic!("not an object"),
        }
    }

    fn txt<'a>(j: &'a Json, k: &str) -> &'a str {
        match member(j, k) {
            Json::Str(s) => s,
            _ => panic!("{} is not text", k),
        }
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()).collect()
    }

    #[test]
    fn the_known_answer_totp_and_provider_values_of_generation_two_are_reproduced_and_open() {
        let k = kat();
        let r = member(&k, "r2_system_rows");
        let nonce: [u8; 24] = unhex(txt(r, "nonce_hex")).try_into().unwrap();
        let totp_key = SecretKey::from_slice(&unhex(txt(r, "totp_key_hex"))).unwrap();
        let ai_key = SecretKey::from_slice(&unhex(txt(r, "ai_key_hex"))).unwrap();
        for (row, key) in [("totp", &totp_key), ("provider", &ai_key)] {
            let v = member(r, row);
            let (name, plain) = if row == "totp" { (txt(v, "user"), txt(v, "secret")) } else { (txt(v, "name"), txt(v, "key")) };
            let stored = seal_with_nonce(key, 2, name, plain.as_bytes(), &nonce);
            assert_eq!(stored, txt(v, "stored"), "{} reproduced byte for byte", row);
            assert_eq!(generation_of(&stored), 2);
            let opened = open(&stored, name, |g| (g == 2).then(|| key.clone())).expect("opens");
            assert_eq!(opened, plain.as_bytes());
            // the G-less associated data refuses it, another name refuses it, and a generation with no key is not opened
            let body = stored.split_once(':').unwrap().1;
            assert!(crypto::open(key, name.as_bytes(), &totp::b64_decode(body).unwrap()).is_err());
            assert!(open(&stored, "someone-else", |g| (g == 2).then(|| key.clone())).is_none());
            assert!(open(&stored, name, |_| None).is_none());
        }
    }

    #[test]
    fn generation_one_has_no_prefix_and_reads_as_before() {
        let key = SecretKey::generate();
        let stored = seal(&key, 1, "ada", b"JBSWY3DPEHPK3PXP");
        assert!(!stored.contains(':') && generation_of(&stored) == 1);
        assert_eq!(open(&stored, "ada", |g| (g == 1).then(|| key.clone())).unwrap(), b"JBSWY3DPEHPK3PXP");
        // what every earlier build wrote: base64url of crypto::seal with the bare name
        let old = totp::b64_encode(&crypto::seal(&key, b"ada", b"JBSWY3DPEHPK3PXP"));
        assert_eq!(open(&old, "ada", |g| (g == 1).then(|| key.clone())).unwrap(), b"JBSWY3DPEHPK3PXP");
        assert_eq!(generation_of("1:abc"), 0, "a prefix of 1 is malformed");
        assert_eq!(generation_of("x:abc"), 0);
    }
}
