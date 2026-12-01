// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The error type of the string layer.  Every failure is loud and has a stable name.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A string that is not a number was used where a number is required.
    NonNumeric,
    /// A decimal result needs more than 38 digits.
    Overflow,
    /// A decimal value has more than 28 decimal places and cannot be held.
    TooManyDecimals,
    DivideByZero,
    /// A mathematical function outside its domain (square root of a negative ...).
    Domain(&'static str),
    /// Kept for callers written before E2b; no longer returned (the Unicode tables exist).
    NotYetAvailable(&'static str),
    /// Kept for callers written before E2b; LOCATE order code `U` now works.
    CollationNotAvailable,
    /// A record id or key holds a character id hygiene refuses (design section 2).
    IdHygiene { ch: char, why: &'static str },
    IllegalMode(char),
    NullArgument(&'static str),
    BadOrder(String),
    InvalidArgument(String),
    /// A MATCHES pattern has more elements than the limit (the number is the limit).
    PatternTooLong(usize),
    /// A result would exceed the maximum string size.
    TooLarge,
    Regex(String),
    Json(String),
    Encoding(String),
    /// A binary value was used as text.
    BinaryValue,
    InvalidUtf8 { offset: usize },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NonNumeric => write!(f, "Non-numeric where numeric required"),
            Error::Overflow => write!(f, "Numeric overflow (more than 38 digits)"),
            Error::TooManyDecimals => write!(f, "Number has more than 28 decimal places"),
            Error::DivideByZero => write!(f, "Division by zero"),
            Error::Domain(w) => write!(f, "Argument outside the domain of {w}"),
            Error::NotYetAvailable(w) => write!(f, "{w} is not yet available (needs the Unicode tables)"),
            Error::CollationNotAvailable => write!(f, "Collation not available"),
            Error::IdHygiene { ch, why } => {
                write!(f, "Character U+{:04X} is not allowed in an id: {why}", *ch as u32)
            }
            Error::IllegalMode(c) => write!(f, "Illegal mode '{c}'"),
            Error::NullArgument(w) => write!(f, "Null string as argument to {w}"),
            Error::BadOrder(s) => write!(f, "Bad order code: {s}"),
            Error::InvalidArgument(s) => write!(f, "Invalid argument: {s}"),
            Error::PatternTooLong(n) => write!(f, "The MATCHES pattern has more than {n} elements"),
            Error::TooLarge => write!(f, "Operation exceeds the maximum string size"),
            Error::Regex(s) => write!(f, "Bad regular expression: {s}"),
            Error::Json(s) => write!(f, "Bad JSON: {s}"),
            Error::Encoding(s) => write!(f, "Bad encoding: {s}"),
            Error::BinaryValue => write!(f, "A binary value cannot be used as text"),
            Error::InvalidUtf8 { offset } => write!(f, "Invalid UTF-8 at byte {offset}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
