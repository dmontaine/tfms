// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Substrings and delimited fields: describe sections 7 and 8, counted in characters.

use text::chars::*;
use text::fields::*;

#[test]
fn s7_1_read_table() {
    let s = "abcdefgh";
    let t = TStr::new(s);
    let cases: &[(i64, i64, &str)] = &[
        (2, 3, "bcd"),
        (2, 99, "bcdefgh"),
        (0, 3, "abc"),
        (-3, 2, "ab"),
        (8, 1, "h"),
        (9, 2, ""),
        (2, 0, ""),
        (2, -1, ""),
    ];
    for &(st, l, want) in cases {
        assert_eq!(t.sub(st, l), want, "[{st},{l}]");
        assert_eq!(substr(s, st, l), want, "[{st},{l}] free fn");
    }
}

#[test]
fn s7_1_last_n_table() {
    let t = TStr::new("abcdefgh");
    for &(n, want) in &[(3, "fgh"), (99, "abcdefgh"), (0, ""), (-1, "")] {
        assert_eq!(t.last(n), want, "[{n}]");
        assert_eq!(last_chars("abcdefgh", n), want);
    }
}

#[test]
fn s7_1_substrings_count_characters() {
    let s = "aé€😀b";
    let t = TStr::new(s);
    assert_eq!(t.char_len(), 5);
    assert_eq!(t.sub(2, 1), "é");
    assert_eq!(t.sub(3, 1), "€");
    assert_eq!(t.sub(4, 1), "😀");
    assert_eq!(t.sub(2, 3), "é€😀");
    assert_eq!(t.last(2), "😀b");
    assert_eq!(t.sub(5, 9), "b");
    assert_eq!(t.sub(6, 1), "");
    // going backwards after going forwards
    assert_eq!(t.sub(5, 1), "b");
    assert_eq!(t.sub(1, 1), "a");
    assert_eq!(t.sub(4, 1), "😀");
    assert_eq!(char_len(s), 5);
}

#[test]
fn s7_2_overlay_table() {
    let z = "abcdef";
    let cases: &[(i64, i64, &str, &str)] = &[
        (2, 3, "X", "aX  ef"),
        (2, 1, "XYZ", "aXcdef"),
        (2, 1, "", "a cdef"),
        (2, 99, "X", "aX    "),
        (0, 1, "X", "Xbcdef"),
        (-5, 2, "X", "X cdef"),
        (7, 1, "X", "abcdef"),
        (2, 0, "X", "abcdef"),
        (2, -1, "X", "abcdef"),
    ];
    for &(st, l, new, want) in cases {
        assert_eq!(overlay(z, st, l, new), want, "z[{st},{l}] = {new:?}");
    }
    assert_eq!(overlay("", 1, 1, "X"), "");
}

#[test]
fn s7_2_overlay_last_table() {
    let z = "abcdef";
    assert_eq!(overlay_last(z, 2, "XY"), "abcdXY");
    assert_eq!(overlay_last(z, 0, "XY"), "abcdeX");
    assert_eq!(overlay_last(z, 99, "XY"), "XY    ");
    assert_eq!(overlay_last("", 2, "XY"), "");
}

#[test]
fn s7_2_overlay_keeps_the_character_length() {
    let r = overlay("héllo", 2, 3, "€");
    assert_eq!(char_len(&r), 5);
    assert_eq!(r, "h€  o");
    assert_eq!(overlay("aé", 2, 1, "xyz"), "ax");
}

#[test]
fn s4_splice_changes_the_length() {
    assert_eq!(splice("abcdef", 2, 3, "X"), "aXef");
    assert_eq!(splice("abcdef", 2, 0, "XY"), "aXYbcdef");
    assert_eq!(splice("abcdef", 0, 2, "X"), "Xcdef");
    assert_eq!(splice("abcdef", 99, 2, "X"), "abcdefX");
    assert_eq!(splice("abcdef", 5, 99, "X"), "abcdX");
    assert_eq!(splice("aé€", 2, 1, "xyz"), "axyz€");
    assert_eq!(splice("abc", 2, -3, "X"), "aXbc");
}

fn f(s: &str, d: &str, occ: i64) -> String {
    field(s, d, occ, Count::N(1)).text
}

#[test]
fn s8_field_table() {
    assert_eq!(f("a,b,c", ",", 2), "b");
    assert_eq!(field("a,b,c", ",", 2, Count::N(2)).text, "b,c");
    assert_eq!(field("a,b,c", ",", 1, Count::ToEnd).text, "a,b,c");
    assert_eq!(field("a,b,c", ",", 2, Count::ToEnd).text, "b,c");
    assert_eq!(f("a,b,c", ",", 4), "");
    assert_eq!(f("a,b,c", ",", 0), "a");
    assert_eq!(f("a,b,c", ",", -3), "a");
    assert_eq!(field("a,b,c", ",", 1, Count::N(0)).text, "a");
    assert_eq!(f("abc", "", 2), "abc");
    assert_eq!(f("a\u{1e}b\u{1d}c", "\u{1e}", 2), "b\u{1d}c");
}

#[test]
fn s8_field_delimiter_is_a_whole_string() {
    assert_eq!(f("a,b,c", ",;", 2), "");
    assert_eq!(f("a,;b,;c", ",;", 2), "b");
    assert_eq!(f("a€b€c", "€", 2), "b");
    assert_eq!(f("aéb", "é", 2), "b");
    assert_eq!(f("a€xb", "€y", 2), "");
}

#[test]
fn s8_col1_col2() {
    let s = "alpha,beta,gamma";
    let r = field(s, ",", 2, Count::N(1));
    assert_eq!((r.col1, r.col2), (6, 11));
    let r = field(s, ",", 3, Count::N(1));
    assert_eq!((r.col1, r.col2), (11, 17));
    let r = field(s, ",", 1, Count::N(1));
    assert_eq!((r.col1, r.col2), (0, 6));
    let r = field(s, ",", 4, Count::N(1));
    assert_eq!((r.col1, r.col2), (0, 0));
    let r = field(s, "", 1, Count::N(1));
    assert_eq!((r.col1, r.col2), (0, 17));
    // positions are characters
    let r = field("éé,€€,x", ",", 2, Count::N(1));
    assert_eq!((r.col1, r.col2), (3, 6));
}

#[test]
fn s8_fieldstore_table() {
    let cases: &[(&str, i64, i64, &str, &str, &str)] = &[
        ("a,b,c", 2, 1, "X", "a,X,c", "replace one"),
        ("a,b,c", 2, 0, "X", "a,X,b,c", "insert"),
        ("a,b,c", 5, 1, "X", "a,b,c,,X", "pad"),
        ("a,b,c", 0, 1, "X", "X,b,c", "start 0"),
        ("a,b,c", 2, 1, "X,Y", "a,X,c", "cut"),
        ("a,b,c", 2, 2, "X", "a,X,", "pad new"),
        ("a,b,c", 2, 3, "X,Y", "a,X,Y,", "beyond the end"),
        ("a,b,c", 2, -1, "X", "a,X,c", "delete one"),
        ("a,b,c", 2, -2, "X", "a,X", "delete two"),
        ("a,b,c", 2, 1, "", "a,,c", "empty new"),
        ("", 3, 1, "X", ",,X", "empty string"),
    ];
    for &(s, st, n, new, want, why) in cases {
        assert_eq!(fieldstore(s, ",", st, n, new).unwrap(), want, "{why}");
    }
}

#[test]
fn s8_fieldstore_whole_string_delimiter_and_groupstore() {
    assert_eq!(fieldstore("a::b::c", "::", 2, 1, "X").unwrap(), "a::X::c");
    assert_eq!(fieldstore("a€b€c", "€", 3, 1, "é").unwrap(), "a€b€é");
    assert_eq!(groupstore("X", "a,b,c", 2, 1, ",").unwrap(), "a,X,c");
    assert_eq!(fieldstore("a,b", "", 1, 1, "X").unwrap(), "a,b");
}

#[test]
fn s8_fieldstore_refuses_absurd_padding() {
    assert_eq!(fieldstore("a", ",", i64::MAX, 1, "X").unwrap_err(), text::Error::TooLarge);
}
