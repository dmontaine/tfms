// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The full primary header (format section 3.2) as values, readable in either byte order.

use crate::order::*;

pub const HEADER_LEN: usize = 462;

/// Magic numbers of the SD files tfmd reads.
pub const SD_PRIMARY: u16 = 0x209A;
pub const SD_OVERFLOW: u16 = 0x209B;
pub const SD_CONVERTING: u16 = 0x209D;

/// Flags an import keeps: no-resize, case-insensitive ids, trusted, data collection.
pub const KEPT_FLAGS: u16 = 0x0138;
pub const FLAG_NO_RESIZE: u16 = 0x0008;
pub const FLAG_FOLD_IDS: u16 = 0x0010;

/// Where trigger modes and the trigger name sit: bytes 45 to 78.
pub const TRIGGER_AT: usize = 45;
pub const TRIGGER_LEN: usize = 34;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub magic: u16,
    pub group_size: i32,
    pub modulus: i32,
    pub min_modulus: i32,
    pub big_record_size: i32,
    pub split_load: i16,
    pub merge_load: i16,
    /// The 48-bit load (both parts).
    pub load: i64,
    pub mod_value: i32,
    pub longest_id: i16,
    pub free_chain: i32,
    pub flags: u16,
    pub index_map: u32,
    pub version: u8,
    /// Bytes 45-78: trigger modes, then the trigger name field.
    pub trigger: [u8; TRIGGER_LEN],
    pub created: i32,
    pub record_count: i64,
    pub hash_type: u8,
    pub next_seq: i32,
}

impl Header {
    /// Read the header from at least 462 bytes in the given order.
    pub fn parse(b: &[u8], o: Order) -> Option<Header> {
        if b.len() < HEADER_LEN {
            return None;
        }
        let mut trigger = [0u8; TRIGGER_LEN];
        trigger.copy_from_slice(&b[TRIGGER_AT..TRIGGER_AT + TRIGGER_LEN]);
        let load_low = o.u32(b, 22) as i64;
        let load_high = o.i16(b, 32) as i64;
        Some(Header {
            magic: o.u16(b, 0),
            group_size: o.i32(b, 2),
            modulus: o.i32(b, 6),
            min_modulus: o.i32(b, 10),
            big_record_size: o.i32(b, 14),
            split_load: o.i16(b, 18),
            merge_load: o.i16(b, 20),
            load: load_low + (load_high << 32),
            mod_value: o.i32(b, 26),
            longest_id: o.i16(b, 30),
            free_chain: o.i32(b, 34),
            flags: o.u16(b, 38),
            index_map: o.u32(b, 40),
            version: b[44],
            trigger,
            created: o.i32(b, 436),
            record_count: o.i64(b, 440),
            hash_type: b[449],
            next_seq: o.i32(b, 458),
        })
    }

    pub fn fold_ids(&self) -> bool {
        self.flags & FLAG_FOLD_IDS != 0
    }

    /// The trigger name: the bytes of its field up to the first zero.
    pub fn trigger_name(&self) -> &[u8] {
        let f = &self.trigger[1..];
        let end = f.iter().position(|&b| b == 0).unwrap_or(f.len());
        &f[..end]
    }
}
