// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The pinned Unicode tables (E2b).  One tool (`unicode-gen`, run by hand, never by the build)
//! writes these files from ONE Unicode version; they are checked in, so a build does not need
//! the Unicode package.  An upgrade is a recorded event because it changes index order (design
//! section 2).  Each file is a set of sorted `static` arrays searched by binary search:
//!
//! * `normalization.rs` - canonical combining classes, full decompositions, primary composites
//! * `casefold.rs`      - full case folding (`CaseFolding.txt`, statuses C and F)
//! * `collation.rs`     - the DUCET (`allkeys.txt`) and the implicit-weight data
//! * `width.rs`         - East Asian Wide / Fullwidth, zero-width ranges, emoji properties
//! * `graphemes.rs`     - grapheme cluster break classes, Extended_Pictographic, InCB
//! * `invisible.rs`     - the classes id hygiene refuses

pub mod assigned;
pub mod casefold;
pub mod collation;
pub mod graphemes;
pub mod invisible;
pub mod normalization;
pub mod width;

/// The Unicode version the tables were generated from.
pub const UNICODE_VERSION: &str = "17.0.0";

/// True: the tables are generated and the E2b functions are real.
pub const AVAILABLE: bool = true;

/// True when Unicode 17.0.0 assigns `c`: any general category but Cn (unassigned, noncharacters included), Co (private use), Cs.
pub fn is_assigned(c: char) -> bool {
    let cp = c as u32;
    let t = &assigned::ASSIGNED;
    let i = t.partition_point(|r| r.1 < cp);
    i < t.len() && t[i].0 <= cp
}

/// True when `cp` lies in one of the sorted, non-overlapping `(lo, hi)` ranges.
pub fn in_ranges(table: &[(u32, u32)], cp: u32) -> bool {
    let i = table.partition_point(|r| r.1 < cp);
    i < table.len() && table[i].0 <= cp
}
