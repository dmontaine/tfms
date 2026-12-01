// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The table of assigned code points (`text::tables::is_assigned`, made by `unicode-gen` from the pinned Unicode 17.0.0
//! `UnicodeData.txt`): letters, a character assigned in 17.0 that 16.0 lacked, and the kinds it refuses.

use text::tables::is_assigned;

#[test]
fn assigned_unassigned_private_use_noncharacters_and_a_17_0_addition() {
    for c in ['a', 'Z', ' ', '\u{e9}', '\u{4e2d}', '\u{1F600}', '\u{0}', '\u{85}'] {
        assert!(is_assigned(c), "{:?}", c);
    }
    // U+20C1 SAUDI RIYAL SIGN: assigned in Unicode 17.0, not in 16.0
    assert!(is_assigned('\u{20C1}'));
    // unassigned (Cn): a hole in the BMP, an unassigned plane
    for c in ['\u{378}', '\u{FFFF}', '\u{50000}', '\u{E0080}', '\u{10FFFF}'] {
        assert!(!is_assigned(c), "{:?}", c);
    }
    // noncharacters
    for c in ['\u{FDD0}', '\u{FDEF}', '\u{FFFE}', '\u{1FFFE}', '\u{10FFFE}'] {
        assert!(!is_assigned(c), "{:?}", c);
    }
    // private use (Co): BMP and the two planes
    for c in ['\u{E000}', '\u{F8FF}', '\u{F0000}', '\u{100000}'] {
        assert!(!is_assigned(c), "{:?}", c);
    }
    // the table's source is the pinned file, whose SHA-256 is the one SHA256SUMS holds
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/tables/assigned.rs")).unwrap();
    let sums = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../thirdparty/unicode/ucd-17.0.0/SHA256SUMS")).unwrap();
    let line = sums.lines().find(|l| l.ends_with("UnicodeData.txt")).expect("UnicodeData.txt in SHA256SUMS");
    let sha = line.split_whitespace().next().unwrap();
    assert!(src.contains(&format!("{}  UnicodeData.txt", sha)), "assigned.rs names the pinned UnicodeData.txt's SHA-256");
}
