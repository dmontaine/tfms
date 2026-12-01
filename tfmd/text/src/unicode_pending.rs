// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The E2b entry points the rest of the workspace calls (design sections 2, 5, 7 and 8).  The
//! name is historical: before the Unicode tables existed each function returned
//! `Error::NotYetAvailable`.  They are real now and keep their signatures; the work is in
//! [`crate::normalize`], [`crate::casefold`], [`crate::collate`], [`crate::width`],
//! [`crate::grapheme`], [`crate::idcheck`] and [`crate::layout`].
//!
//! Only `check_id_hygiene`, `normalize_id` and `fold` can fail; the rest always return `Ok`.

use crate::error::Result;

/// NFC().
pub fn nfc(s: &str) -> Result<String> {
    Ok(crate::normalize::nfc(s))
}
/// NFD().
pub fn nfd(s: &str) -> Result<String> {
    Ok(crate::normalize::nfd(s))
}
/// Normalise a record id or index key (NFC) after checking id hygiene.
pub fn normalize_id(id: &str) -> Result<String> {
    crate::idcheck::normalize_id(id)
}
/// Id hygiene: refuse control characters, bidirectional controls, invisible characters, a
/// variation selector or combining mark with no base, naming the character.
pub fn check_id_hygiene(id: &str) -> Result<()> {
    crate::idcheck::check_id_hygiene(id)
}
/// Full case folding from CaseFolding.txt (statuses C and F).
pub fn case_fold(s: &str) -> Result<String> {
    Ok(crate::casefold::fold(s))
}
/// SORTKEY(text): the UCA collation key with the root table (non-ignorable variable weighting).
pub fn sortkey(s: &str) -> Result<Vec<u8>> {
    Ok(crate::collate::sortkey(s))
}
/// Display width in columns (wide 2, combining 0, ...).
pub fn display_width(s: &str) -> Result<usize> {
    Ok(crate::width::display_width(s))
}
/// FMT with display-column widths (and the `C` character-count option); an unreadable format
/// leaves the value unchanged (use [`crate::layout::fmt_status`] for the STATUS).
pub fn fmt(value: &str, format: &str) -> Result<String> {
    Ok(crate::layout::fmt(value, format))
}
/// FOLD by display columns.
pub fn fold(s: &str, width: usize, delim: Option<&str>) -> Result<String> {
    crate::layout::fold(s, width, delim)
}
/// GLEN(): length in grapheme clusters.
pub fn glen(s: &str) -> Result<usize> {
    Ok(crate::grapheme::glen(s))
}
/// GTRUNC(s, n): the first n grapheme clusters.
pub fn gtrunc(s: &str, n: usize) -> Result<String> {
    Ok(crate::grapheme::gtrunc(s, n).to_string())
}
