// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The string layer of WebMV (E2a): characters, marks, dynamic arrays, substrings, exact decimals,
//! text functions, regular expressions, web encodings and JSON.  Standard library only.
//!
//! E2b adds the Unicode layer on the pinned tables of [`tables`]: [`normalize`] (NFC, NFD),
//! [`casefold`], [`collate`] (SORTKEY, UCA), [`width`], [`grapheme`], [`idcheck`] and
//! [`layout`] (FMT, FOLD); [`unicode_pending`] keeps the entry points the workspace calls.

pub mod casefold;
pub mod chars;
pub mod collate;
pub mod compare;
pub mod darray;
pub mod decimal;
pub mod encode;
pub mod error;
pub mod fields;
pub mod grapheme;
pub mod idcheck;
pub mod json;
pub mod layout;
pub mod locate;
pub mod matches;
pub mod multi;
pub mod natural;
pub mod normalize;
pub mod regex;
pub mod tables;
pub mod textfn;
pub mod unicode_pending;
pub mod width;
pub mod wmvenv;

pub use decimal::Decimal;
pub use error::{Error, Result};
pub use natural::{natural_compare, natural_key};

/// Item mark (0x1C).
pub const IM: u8 = 0x1C;
/// Field mark (0x1D).
pub const FM: u8 = 0x1D;
/// Value mark (0x1E).
pub const VM: u8 = 0x1E;
/// Subvalue mark (0x1F).
pub const SM: u8 = 0x1F;
/// Text mark (0x1A).
pub const TM: u8 = 0x1A;

/// The largest string any operation may build (the maximum record, 64 MB).
pub const MAX_STRING_BYTES: usize = limits::STRING_BYTES;

/// True for the five marks.
pub fn is_mark(b: u8) -> bool {
    matches!(b, TM | IM | FM | VM | SM)
}

/// A value the layer can carry: text, or binary bytes that are never interpreted as text,
/// never split on marks (design section 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Binary(Vec<u8>),
}

impl Value {
    pub fn is_binary(&self) -> bool {
        matches!(self, Value::Binary(_))
    }
    /// The text of a text value; a binary value is refused.
    pub fn as_text(&self) -> Result<&str> {
        match self {
            Value::Text(s) => Ok(s),
            Value::Binary(_) => Err(Error::BinaryValue),
        }
    }
    /// Text from bytes received at a boundary: invalid UTF-8 is refused, naming the offset.
    pub fn text_from_bytes(b: Vec<u8>) -> Result<Value> {
        match String::from_utf8(b) {
            Ok(s) => Ok(Value::Text(s)),
            Err(e) => Err(Error::InvalidUtf8 { offset: e.utf8_error().valid_up_to() }),
        }
    }
    /// The bytes of either kind.
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Value::Text(s) => s.as_bytes(),
            Value::Binary(b) => b,
        }
    }
    /// Base64 form of the value's bytes (the JSON carrier of a binary value).
    pub fn to_base64(&self) -> String {
        encode::base64_encode(self.as_bytes())
    }
}

/// Convert the notation used in the design's tables (`^` field mark, `]` value mark, `\` subvalue
/// mark, `{T}` text mark, `{I}` item mark) into real marks.  A convenience for tests and tools.
pub fn marks(notation: &str) -> String {
    notation
        .replace("{T}", "\u{1a}")
        .replace("{I}", "\u{1c}")
        .replace('^', "\u{1d}")
        .replace(']', "\u{1e}")
        .replace('\\', "\u{1f}")
}
