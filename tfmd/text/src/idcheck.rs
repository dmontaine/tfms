// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Id hygiene and key normalisation (design section 2).
//!
//! A record id, an index key or a blind-index input may not contain
//! * a control character (general category Cc, line and paragraph separators) - this includes
//!   the five marks 0x1A and 0x1C-0x1F;
//! * a bidirectional control (the embeddings, overrides, isolates and marks that can make an id
//!   display differently from how it is stored);
//! * an invisible character (Default_Ignorable_Code_Point: zero-width space, the joiners, soft
//!   hyphen, word joiner, tags, fillers ...);
//! * a variation selector with no base character before it (an emoji presentation selector
//!   after a base is allowed);
//! * a combining mark at the start of the id (it would attach to whatever is displayed before).
//!
//! The error names the character.  [`normalize_id`] checks, then returns the NFC form.

use crate::error::{Error, Result};
use crate::normalize::nfc;
use crate::tables::invisible::ID_CLASSES;

const CONTROL: u8 = 1;
const BIDI: u8 = 2;
const INVISIBLE: u8 = 3;
const VARIATION: u8 = 4;
const MARK: u8 = 5;

/// The hygiene class of a character (0 when it is acceptable anywhere).
fn class(c: char) -> u8 {
    let cp = c as u32;
    if cp < 0x7F {
        return if cp < 0x20 { CONTROL } else { 0 };
    }
    let i = ID_CLASSES.partition_point(|r| r.1 < cp);
    if i < ID_CLASSES.len() && ID_CLASSES[i].0 <= cp {
        ID_CLASSES[i].2
    } else {
        0
    }
}

/// Check an id: Ok, or an error naming the first refused character.
pub fn check_id_hygiene(id: &str) -> Result<()> {
    let mut prev: Option<u8> = None;
    for c in id.chars() {
        let k = class(c);
        let why = match k {
            CONTROL => Some("control character"),
            BIDI => Some("bidirectional control"),
            INVISIBLE => Some("invisible character"),
            VARIATION if prev.is_none() || prev == Some(VARIATION) => {
                Some("variation selector with no base character")
            }
            MARK if prev.is_none() => Some("combining mark with no base character"),
            _ => None,
        };
        if let Some(why) = why {
            return Err(Error::IdHygiene { ch: c, why });
        }
        prev = Some(k);
    }
    Ok(())
}

/// The key form of an id: hygiene checked, then NFC.
pub fn normalize_id(id: &str) -> Result<String> {
    check_id_hygiene(id)?;
    Ok(nfc(id))
}
