// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Field-level encryption hooks. A field the catalog marks encrypted is stored as
//! `0x01 "e2:" base64url(nonce || ciphertext || tag)` - plain text without marks, so the record
//! still splits into fields. The file's id, the field's id and the record id are the associated
//! data, so a ciphertext moved to another record, field or file refuses to decrypt (`seal_v2`,
//! `open_v2`). Storage format 1 made `e1:` values bound to the record id and the field position
//! (`seal_field`, `open_field`): they are read only by the move and by the read-only opener of
//! the audit's old bodies. A blind index is a keyed hash of the normalised value, for exact-match
//! lookup.

use crate::FIELD_MARK;
use crypto::SecretKey;
use std::fmt;

const PREFIX: &[u8] = b"\x01e1:";

#[derive(Debug, PartialEq, Eq)]
pub enum FieldError {
    /// The field is not in the encrypted form.
    NotEncrypted,
    /// The stored text is not valid base64 or is too short.
    Malformed,
    /// Wrong key, or the ciphertext belongs to another record or field, or was altered.
    Authentication,
    /// Field numbers start at 1.
    BadFieldNumber,
    /// The value is of a key generation this database holds no (usable) key for (`key.generation_retired`,
    /// key-rotation-names.md row 30): never "corrupt" - the key was retired.
    Retired(u32),
}

impl fmt::Display for FieldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FieldError::NotEncrypted => f.write_str("field is not encrypted"),
            FieldError::Malformed => f.write_str("encrypted field is malformed"),
            FieldError::Authentication => f.write_str("field cannot be decrypted for this record and field"),
            FieldError::BadFieldNumber => f.write_str("field numbers start at 1"),
            FieldError::Retired(g) => write!(f, "the value was sealed under field key generation {}, which is retired", g),
        }
    }
}

impl std::error::Error for FieldError {}

thread_local! {
    /// The oldest-found generation a live read of this thread met that no key of this database opens (see `note_retired`).
    static RETIRED_SEEN: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

/// A read path that met a value of a retired generation (`FieldError::Retired`) says so here, because the layers it runs through (a
/// query's cells, a record's presentation) have no way to return the error: the layer that answers the request takes it with
/// `take_retired` and answers `key.generation_retired` (row 30) instead of the masked value.  One slot per thread; the first generation met stays.
pub fn note_retired(gen: u32) {
    RETIRED_SEEN.with(|c| {
        if c.get().is_none() {
            c.set(Some(gen));
        }
    });
}

/// The retired generation this thread's reads met since the last `take_retired`, and clears it.
pub fn take_retired() -> Option<u32> {
    RETIRED_SEEN.with(|c| c.take())
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn b64_encode(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(B64[(n >> 18) as usize & 63]);
        out.push(B64[(n >> 12) as usize & 63]);
        if c.len() > 1 {
            out.push(B64[(n >> 6) as usize & 63]);
        }
        if c.len() > 2 {
            out.push(B64[n as usize & 63]);
        }
    }
    out
}

fn b64_decode(s: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for &c in s {
        let v = B64.iter().position(|&x| x == c)? as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    // Leftover bits must be zero (canonical form) and fewer than 6.
    if acc != 0 || s.len() % 4 == 1 {
        return None;
    }
    Some(out)
}

/// Associated data: length-prefixed record id, then the field number.
fn assoc(record_id: &[u8], field_no: usize) -> Vec<u8> {
    let mut ad = Vec::with_capacity(record_id.len() + 12);
    ad.extend_from_slice(&(record_id.len() as u32).to_be_bytes());
    ad.extend_from_slice(record_id);
    ad.extend_from_slice(&(field_no as u32).to_be_bytes());
    ad
}

/// The encrypted stored form of one field's text (marks inside it are fine: it is encrypted whole).
pub fn seal_field(key: &SecretKey, record_id: &[u8], field_no: usize, plain: &[u8]) -> Result<Vec<u8>, FieldError> {
    if field_no == 0 {
        return Err(FieldError::BadFieldNumber);
    }
    let sealed = crypto::seal(key, &assoc(record_id, field_no), plain);
    let mut out = PREFIX.to_vec();
    out.extend_from_slice(&b64_encode(&sealed));
    Ok(out)
}

/// The text of a field from its stored encrypted form.
pub fn open_field(key: &SecretKey, record_id: &[u8], field_no: usize, stored: &[u8]) -> Result<Vec<u8>, FieldError> {
    if field_no == 0 {
        return Err(FieldError::BadFieldNumber);
    }
    let body = stored.strip_prefix(PREFIX).ok_or(FieldError::NotEncrypted)?;
    let sealed = b64_decode(body).ok_or(FieldError::Malformed)?;
    crypto::open(key, &assoc(record_id, field_no), &sealed).map_err(|e| match e {
        crypto::CryptoError::Malformed => FieldError::Malformed,
        _ => FieldError::Authentication,
    })
}

/// True if the text is in the encrypted stored form (either version).
pub fn is_encrypted(field_text: &[u8]) -> bool {
    field_text.starts_with(PREFIX) || field_text.starts_with(PREFIX2) || field_text.starts_with(PREFIX3)
}

/// True for the form storage format 1 made (`e1:`): bound to the record id and the position.
pub fn is_v1(field_text: &[u8]) -> bool {
    field_text.starts_with(PREFIX)
}

/// True for the form of storage format 2 (`e2:`): bound to the file, the field and the record id.
pub fn is_v2(field_text: &[u8]) -> bool {
    field_text.starts_with(PREFIX2)
}

// ---- version 2 ---------------------------------------------------------------------------------------

const PREFIX2: &[u8] = b"\x01e2:";

/// What a version-2 value is bound to besides the record id: the file (its id, never its name or
/// number) and the field (its id, never its name or position).  A value copied to another record,
/// another field or another file does not open.
#[derive(Debug, Clone, Copy)]
pub struct Bound<'a> {
    pub file_id: &'a str,
    pub fid: u32,
}

/// Associated data: the version, the length-prefixed file id, the field id, the length-prefixed record id.
fn assoc2(b: Bound, record_id: &[u8]) -> Vec<u8> {
    let mut ad = Vec::with_capacity(b.file_id.len() + record_id.len() + 16);
    ad.extend_from_slice(b"e2");
    ad.extend_from_slice(&(b.file_id.len() as u32).to_be_bytes());
    ad.extend_from_slice(b.file_id.as_bytes());
    ad.extend_from_slice(&b.fid.to_be_bytes());
    ad.extend_from_slice(&(record_id.len() as u32).to_be_bytes());
    ad.extend_from_slice(record_id);
    ad
}

fn wrap2(sealed: Vec<u8>) -> Vec<u8> {
    let mut out = PREFIX2.to_vec();
    out.extend_from_slice(&b64_encode(&sealed));
    out
}

/// The version-2 stored form of one field's text, with a fresh random nonce.
pub fn seal_v2(key: &SecretKey, b: Bound, record_id: &[u8], plain: &[u8]) -> Vec<u8> {
    wrap2(crypto::seal(key, &assoc2(b, record_id), plain))
}

/// As `seal_v2`, with a derived nonce (`crypto::seal_deterministic`): what the storage move writes.
pub fn seal_v2_deterministic(key: &SecretKey, b: Bound, record_id: &[u8], plain: &[u8]) -> Vec<u8> {
    wrap2(crypto::seal_deterministic(key, &assoc2(b, record_id), plain))
}

/// The text of a field from its version-2 stored form.
pub fn open_v2(key: &SecretKey, b: Bound, record_id: &[u8], stored: &[u8]) -> Result<Vec<u8>, FieldError> {
    let body = stored.strip_prefix(PREFIX2).ok_or(FieldError::NotEncrypted)?;
    let sealed = b64_decode(body).ok_or(FieldError::Malformed)?;
    crypto::open(key, &assoc2(b, record_id), &sealed).map_err(|e| match e {
        crypto::CryptoError::Malformed => FieldError::Malformed,
        _ => FieldError::Authentication,
    })
}

/// The record data with field `field_no` (1-based) replaced by its version-2 encrypted form.
pub fn encrypt_field_v2(key: &SecretKey, b: Bound, record_id: &[u8], field_no: usize, data: &[u8]) -> Result<Vec<u8>, FieldError> {
    map_field(data, field_no, true, |p| Ok(seal_v2(key, b, record_id, p)))
}

/// The record data with field `field_no` decrypted back to its text (version 2).
pub fn decrypt_field_v2(key: &SecretKey, b: Bound, record_id: &[u8], field_no: usize, data: &[u8]) -> Result<Vec<u8>, FieldError> {
    map_field(data, field_no, false, |s| open_v2(key, b, record_id, s))
}

// ---- version 3 and the one dispatcher (key-rotation-names.md section 15 item 1) --------------------------------------------------------

const PREFIX3: &[u8] = b"\x01e3:";

/// True for the form of a field root of generation 2 or more (`e3:G:`): the generation is named in the text and bound into the data.
pub fn is_v3(field_text: &[u8]) -> bool {
    field_text.starts_with(PREFIX3)
}

/// The key generation a stored value was sealed under: 1 for `e2`, G for `e3:G:`; None for anything else (plain text, `e1`, malformed `e3`).
pub fn value_generation(stored: &[u8]) -> Option<u32> {
    if stored.starts_with(PREFIX2) {
        Some(1)
    } else if stored.starts_with(PREFIX3) {
        parse_e3(stored).map(|(g, _)| g)
    } else {
        None
    }
}

/// `\x01e3:G:BODY` strictly: G in decimal ASCII with no sign and no leading zero, a u32 of 2 or more (`e3:1:` is malformed: generation 1 is
/// `e2` for ever), then the base64url body.  Returns G and the body.
fn parse_e3(stored: &[u8]) -> Option<(u32, &[u8])> {
    let rest = stored.strip_prefix(PREFIX3)?;
    let colon = rest.iter().position(|&b| b == b':')?;
    let digits = &rest[..colon];
    if digits.is_empty() || digits.len() > 10 || !digits.iter().all(u8::is_ascii_digit) || digits[0] == b'0' {
        return None;
    }
    let g: u32 = std::str::from_utf8(digits).ok()?.parse().ok()?;
    (g >= 2).then_some((g, &rest[colon + 1..]))
}

/// Associated data of an `e3` value: the version, the generation, the length-prefixed file id, the field id, the length-prefixed record id.
fn assoc3(gen: u32, b: Bound, record_id: &[u8]) -> Vec<u8> {
    let mut ad = Vec::with_capacity(b.file_id.len() + record_id.len() + 20);
    ad.extend_from_slice(b"e3");
    ad.extend_from_slice(&gen.to_be_bytes());
    ad.extend_from_slice(&(b.file_id.len() as u32).to_be_bytes());
    ad.extend_from_slice(b.file_id.as_bytes());
    ad.extend_from_slice(&b.fid.to_be_bytes());
    ad.extend_from_slice(&(record_id.len() as u32).to_be_bytes());
    ad.extend_from_slice(record_id);
    ad
}

fn wrap3(gen: u32, sealed: Vec<u8>) -> Vec<u8> {
    let mut out = PREFIX3.to_vec();
    out.extend_from_slice(gen.to_string().as_bytes());
    out.push(b':');
    out.extend_from_slice(&b64_encode(&sealed));
    out
}

/// The keys of ONE encrypted field as a database holds them: the generation in use (the only one that seals), and the older generations
/// kept for READING (an audit body, a value still waiting for its re-seal).  Never opened by trying keys: a value names its generation.
#[derive(Clone)]
pub struct FieldRing {
    pub current: (u32, SecretKey),
    pub kept: Vec<(u32, SecretKey)>,
    /// True while the older generations may still be read on the live path (a database in phase 2 of a rotation); false once the database
    /// is `done`: the live read path then accepts only the current generation (section 15 item 1).
    pub accept_kept: bool,
}

impl fmt::Debug for FieldRing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FieldRing(current {}, kept {:?})", self.current.0, self.kept.iter().map(|(g, _)| *g).collect::<Vec<_>>())
    }
}

impl FieldRing {
    /// A ring of one key (generation `gen`) and nothing kept.
    pub fn single(gen: u32, key: SecretKey) -> FieldRing {
        FieldRing { current: (gen, key), kept: Vec::new(), accept_kept: false }
    }

    pub fn generation(&self) -> u32 {
        self.current.0
    }

    /// The key a value of generation `gen` opens with, when this ring may use one on the live path.
    pub fn key_for(&self, gen: u32) -> Option<&SecretKey> {
        if gen == self.current.0 {
            return Some(&self.current.1);
        }
        if !self.accept_kept {
            return None;
        }
        self.kept.iter().find(|(g, _)| *g == gen).map(|(_, k)| k)
    }

    /// Every generation this ring may open, current first.
    pub fn generations(&self) -> Vec<u32> {
        let mut v = vec![self.current.0];
        if self.accept_kept {
            v.extend(self.kept.iter().map(|(g, _)| *g));
        }
        v
    }
}

/// Seals `plain` under generation `gen` with the given nonce (`None`: a fresh random one): `e2` for generation 1, `e3:G:` for 2 and more.
pub fn seal_at(key: &SecretKey, gen: u32, b: Bound, record_id: &[u8], plain: &[u8], nonce: Option<&[u8; crypto::NONCE_BYTES]>) -> Vec<u8> {
    let sealed_with = |ad: Vec<u8>| match nonce {
        None => crypto::seal(key, &ad, plain),
        Some(n) => {
            let mut v = n.to_vec();
            v.extend_from_slice(&crypto::seal_with_nonce(key, n, &ad, plain));
            v
        }
    };
    if gen <= 1 {
        wrap2(sealed_with(assoc2(b, record_id)))
    } else {
        wrap3(gen, sealed_with(assoc3(gen, b, record_id)))
    }
}

/// THE seal of a stored value: under the generation in use (`e2` at generation 1, `e3:G:` after a rotation changed the root).
pub fn seal_value(ring: &FieldRing, b: Bound, record_id: &[u8], plain: &[u8]) -> Vec<u8> {
    seal_at(&ring.current.1, ring.current.0, b, record_id, plain, None)
}

/// THE open of a stored value: the generation the text names decides the key, never a trial of keys.  A value of a generation the ring may
/// not use is `FieldError::Retired(G)`; `e1` and plain text are `NotEncrypted`.
pub fn open_value(ring: &FieldRing, b: Bound, record_id: &[u8], stored: &[u8]) -> Result<Vec<u8>, FieldError> {
    let (gen, body, ad) = if let Some(body) = stored.strip_prefix(PREFIX2) {
        (1, body, assoc2(b, record_id))
    } else if stored.starts_with(PREFIX3) {
        let (g, body) = parse_e3(stored).ok_or(FieldError::Malformed)?;
        (g, body, assoc3(g, b, record_id))
    } else {
        return Err(FieldError::NotEncrypted);
    };
    let key = ring.key_for(gen).ok_or(FieldError::Retired(gen))?;
    let sealed = b64_decode(body).ok_or(FieldError::Malformed)?;
    crypto::open(key, &ad, &sealed).map_err(|e| match e {
        crypto::CryptoError::Malformed => FieldError::Malformed,
        _ => FieldError::Authentication,
    })
}

/// The record data with field `field_no` (1-based) replaced by its encrypted form under the generation in use.
pub fn encrypt_field_ring(ring: &FieldRing, b: Bound, record_id: &[u8], field_no: usize, data: &[u8]) -> Result<Vec<u8>, FieldError> {
    map_field(data, field_no, true, |p| Ok(seal_value(ring, b, record_id, p)))
}

/// The record data with field `field_no` decrypted back to its text, whatever generation it was sealed under (as the ring allows).
pub fn decrypt_field_ring(ring: &FieldRing, b: Bound, record_id: &[u8], field_no: usize, data: &[u8]) -> Result<Vec<u8>, FieldError> {
    map_field(data, field_no, false, |s| open_value(ring, b, record_id, s))
}

fn split_fields(data: &[u8]) -> Vec<&[u8]> {
    data.split(|&b| b == FIELD_MARK).collect()
}

fn join_fields(fields: &[Vec<u8>]) -> Vec<u8> {
    fields.join(&FIELD_MARK)
}

fn map_field(
    data: &[u8],
    field_no: usize,
    pad: bool,
    f: impl FnOnce(&[u8]) -> Result<Vec<u8>, FieldError>,
) -> Result<Vec<u8>, FieldError> {
    if field_no == 0 {
        return Err(FieldError::BadFieldNumber);
    }
    let mut fields: Vec<Vec<u8>> = split_fields(data).into_iter().map(|x| x.to_vec()).collect();
    if fields.len() < field_no {
        if !pad {
            return Err(FieldError::NotEncrypted);
        }
        fields.resize(field_no, Vec::new());
    }
    fields[field_no - 1] = f(&fields[field_no - 1])?;
    Ok(join_fields(&fields))
}

/// The record data with field `field_no` (1-based) replaced by its encrypted form. A field
/// beyond the end is created (empty text encrypted).
pub fn encrypt_field(key: &SecretKey, record_id: &[u8], field_no: usize, data: &[u8]) -> Result<Vec<u8>, FieldError> {
    map_field(data, field_no, true, |p| seal_field(key, record_id, field_no, p))
}

/// The record data with field `field_no` decrypted back to its text.
pub fn decrypt_field(key: &SecretKey, record_id: &[u8], field_no: usize, data: &[u8]) -> Result<Vec<u8>, FieldError> {
    map_field(data, field_no, false, |s| open_field(key, record_id, field_no, s))
}

/// The record data with field `field_no` replaced by `mask`, for roles not granted decryption.
pub fn mask_field(field_no: usize, data: &[u8], mask: &[u8]) -> Result<Vec<u8>, FieldError> {
    map_field(data, field_no, false, |_| Ok(mask.to_vec()))
}

/// Normalisation before blind indexing: surrounding ASCII white space removed, Unicode lower
/// case. (No normalisation form is applied: the standard library has none.)
pub fn normalise(value: &[u8]) -> Vec<u8> {
    let s = String::from_utf8_lossy(value);
    s.trim_matches(|c: char| c.is_ascii_whitespace()).to_lowercase().into_bytes()
}

/// The blind index of a value: keyed BLAKE2b-256 of the normalised value. Equal values give
/// equal indexes under one key; without the key the index reveals nothing usable.
pub fn blind_index(key: &SecretKey, value: &[u8]) -> [u8; 32] {
    crypto::keyed_hash(key, &normalise(value))
}
