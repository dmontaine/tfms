// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Reading fields, values and subvalues out of a stored record by position.

use crate::model::Shape;
use record::{FIELD_MARK, SUBVALUE_MARK, VALUE_MARK};

/// Field `pos` (1-based) of the record data; empty when the record has fewer fields.
pub fn field_slice(data: &[u8], pos: u32) -> &[u8] {
    if pos == 0 {
        return &[];
    }
    data.split(|&b| b == FIELD_MARK).nth(pos as usize - 1).unwrap_or(&[])
}

pub fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// The values of a field, each as its subvalues: `[[sv, sv], [sv]]`. A single-valued field is
/// one value of one subvalue (the whole text, marks and all).
pub fn nested(field: &[u8], shape: Shape) -> Vec<Vec<String>> {
    if field.is_empty() {
        return Vec::new();
    }
    match shape {
        Shape::Single => vec![vec![text(field)]],
        Shape::Multi => field.split(|&b| b == VALUE_MARK).map(|v| vec![text(v)]).collect(),
        Shape::Multi2 => field.split(|&b| b == VALUE_MARK).map(|v| v.split(|&b| b == SUBVALUE_MARK).map(text).collect()).collect(),
    }
}

/// Every non-empty leaf of a field, flattened, with the (value, subvalue) position (1-based).
pub fn leaves(field: &[u8], shape: Shape) -> Vec<(u32, u32, String)> {
    let mut out = Vec::new();
    for (vi, v) in nested(field, shape).into_iter().enumerate() {
        for (si, s) in v.into_iter().enumerate() {
            if !s.is_empty() {
                out.push((vi as u32 + 1, si as u32 + 1, s));
            }
        }
    }
    out
}

/// Replaces field `pos` of the record data (growing it with empty fields as needed).
pub fn set_field(data: &[u8], pos: u32, new: &[u8]) -> Vec<u8> {
    let mut fields: Vec<&[u8]> = data.split(|&b| b == FIELD_MARK).collect();
    if data.is_empty() {
        fields.clear();
    }
    while fields.len() < pos as usize {
        fields.push(&[]);
    }
    fields[pos as usize - 1] = new;
    fields.join(&FIELD_MARK)
}
