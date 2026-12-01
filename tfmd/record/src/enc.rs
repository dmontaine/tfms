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
}

impl fmt::Display for FieldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            FieldError::NotEncrypted => "field is not encrypted",
            FieldError::Malformed => "encrypted field is malformed",
            FieldError::Authentication => "field cannot be decrypted for this record and field",
            FieldError::BadFieldNumber => "field numbers start at 1",
        })
    }
}

impl std::error::Error for FieldError {}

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
    field_text.starts_with(PREFIX) || field_text.starts_with(PREFIX2)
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
