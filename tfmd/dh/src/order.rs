// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Byte order of the multi-byte fields of a hashed file (format section 11).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Little,
    Big,
}

impl Order {
    pub fn u16(self, b: &[u8], at: usize) -> u16 {
        let a = [b[at], b[at + 1]];
        match self {
            Order::Little => u16::from_le_bytes(a),
            Order::Big => u16::from_be_bytes(a),
        }
    }

    pub fn i16(self, b: &[u8], at: usize) -> i16 {
        self.u16(b, at) as i16
    }

    pub fn u32(self, b: &[u8], at: usize) -> u32 {
        let a = [b[at], b[at + 1], b[at + 2], b[at + 3]];
        match self {
            Order::Little => u32::from_le_bytes(a),
            Order::Big => u32::from_be_bytes(a),
        }
    }

    pub fn i32(self, b: &[u8], at: usize) -> i32 {
        self.u32(b, at) as i32
    }

    pub fn i64(self, b: &[u8], at: usize) -> i64 {
        let mut a = [0u8; 8];
        a.copy_from_slice(&b[at..at + 8]);
        match self {
            Order::Little => i64::from_le_bytes(a),
            Order::Big => i64::from_be_bytes(a),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_orders() {
        let b = [0x20, 0x9A, 0, 0];
        assert_eq!(Order::Little.u16(&b, 0), 0x9A20);
        assert_eq!(Order::Big.u16(&b, 0), 0x209A);
        assert_eq!(Order::Big.i32(&[0xFF, 0xFF, 0xFF, 0xFE], 0), -2);
    }
}
