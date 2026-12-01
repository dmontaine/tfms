// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Which group a record id belongs to (format section 8).

/// The hash value of an id (0 to 2^31 - 1). With `fold`, a-z count as A-Z.
pub fn hash_value(id: &[u8], fold: bool) -> u32 {
    let mut h: u32 = 0;
    for &b in id {
        let b = if fold { b.to_ascii_uppercase() } else { b };
        // The byte is taken as a signed 8-bit value and sign-extended.
        h ^= b as i8 as i32 as u32;
        h = h.rotate_right(5);
    }
    let p = h.wrapping_mul(0x5646_A2C3);
    p.reverse_bits() & 0x7FFF_FFFF
}

/// The group (1 to `modulus`) of an id.
pub fn group_of(id: &[u8], fold: bool, modulus: u32, mod_value: u32) -> u32 {
    let v = hash_value(id, fold);
    let g = v % mod_value + 1;
    if g > modulus {
        v % (mod_value / 2) + 1
    } else {
        g
    }
}

/// The smallest power of two that is at least `n` (and at least 1).
pub fn mod_value_for(n: u32) -> u32 {
    n.max(1).next_power_of_two()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_hash_values() {
        assert_eq!(hash_value(b"", false), 0);
        assert_eq!(hash_value(b"A", false), 1638052131);
        assert_eq!(hash_value(b"a", false), 303549272);
        assert_eq!(hash_value(b"1", false), 1128620663);
        assert_eq!(hash_value(b"ABC", false), 1638058064);
        assert_eq!(hash_value(&[0xE9], false), 1018863001);
        assert_eq!(hash_value(b"Customer 12345", false), 805846744);
        assert_eq!(hash_value(b"a", true), hash_value(b"A", false));
    }

    #[test]
    fn known_groups() {
        assert_eq!(group_of(b"r1", true, 3, 4), 2);
        assert_eq!(group_of(b"k100", true, 3, 4), 3);
        assert_eq!(group_of(b"k100", true, 11, 16), 7);
        assert_eq!(group_of(b"A", true, 3, 4), 2);
    }

    #[test]
    fn power_of_two() {
        assert_eq!(mod_value_for(1), 1);
        assert_eq!(mod_value_for(77), 128);
        assert_eq!(mod_value_for(16), 16);
    }
}
