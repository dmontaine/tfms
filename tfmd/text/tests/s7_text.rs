// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Text functions, COMPARE and MATCHES: describe sections 10 and 11, counted in characters.

use text::compare::{compare, eq_nocase, fold_full};
use text::matches::{matchfield, matches, matches_alt};
use text::textfn::*;
use text::Error;

#[test]
fn s11_1_len_space_str_char_seq() {
    assert_eq!(len(""), 0);
    assert_eq!(len("a\u{1d}b"), 3);
    assert_eq!(len("é"), 1);
    assert_eq!(len("€"), 1);
    assert_eq!(len("😀"), 1);
    assert_eq!(bytelen("é"), 2);
    assert_eq!(bytelen("😀"), 4);
    assert_eq!(space(3).unwrap(), "   ");
    assert_eq!(space(0).unwrap(), "");
    assert_eq!(space(-2).unwrap(), "");
    assert_eq!(str_repeat("ab", 3).unwrap(), "ababab");
    assert_eq!(str_repeat("ab", 0).unwrap(), "");
    assert_eq!(str_repeat("", 5).unwrap(), "");
    assert_eq!(str_repeat("1.5", 2).unwrap(), "1.51.5");
    assert_eq!(char_of(65).unwrap(), "A");
    assert_eq!(char_of(233).unwrap(), "é");
    assert_eq!(char_of(0x20AC).unwrap(), "€");
    assert_eq!(char_of(0x1F600).unwrap(), "😀");
    assert_eq!(char_of(0x1D).unwrap(), "\u{1d}");
    assert!(char_of(-1).is_err());
    assert!(char_of(0xD800).is_err());
    assert!(char_of(0x110000).is_err());
    assert_eq!(seq("AB"), 65);
    assert_eq!(seq("é"), 233);
    assert_eq!(seq("😀"), 0x1F600);
    assert_eq!(seq(""), 0);
}

#[test]
fn s11_1_huge_results_are_refused_not_allocated() {
    assert_eq!(space(i64::MAX).unwrap_err(), Error::TooLarge);
    assert_eq!(str_repeat("abc", i64::MAX).unwrap_err(), Error::TooLarge);
}

#[test]
fn s11_2_index() {
    assert_eq!(index("banana", "an", 2), 4);
    assert_eq!(index("banana", "an", 3), 0);
    assert_eq!(index("banana", "an", 0), 0);
    assert_eq!(index("banana", "an", -1), 0);
    assert_eq!(index("aaaa", "aa", 2), 3);
    assert_eq!(index("abc", "", 2), 2);
    assert_eq!(index("abc", "", 9), 9);
    assert_eq!(index("", "", 1), 1);
    assert_eq!(index("aéb", "b", 1), 3);
    assert_eq!(index("€€x€", "€", 3), 4);
    assert_eq!(index("bANana", "an", 2), 0);
}

#[test]
fn s11_3_change() {
    assert_eq!(change_n("banana", "a", "X", 2, 1), "bXnXna");
    assert_eq!(change_n("banana", "a", "X", 1, 2), "banXna");
    assert_eq!(change_n("banana", "a", "X", 1, 0), "bXnana");
    assert_eq!(change("banana", "a", "X"), "bXnXnX");
    assert_eq!(change("aaa", "aa", "b"), "ba");
    assert_eq!(change("banana", "A", "X"), "banana");
    assert_eq!(change("banana", "", "X"), "banana");
    assert_eq!(change("a€b€c", "€", "é"), "aébéc");
    assert_eq!(swap("aXbX", "X", ""), "ab");
    assert_eq!(change_n("banana", "a", "X", -1, 1), "bXnXnX");
    assert_eq!(change_n("banana", "a", "X", 0, 3), "bananX");
}

#[test]
fn s11_3_convert() {
    assert_eq!(convert("abc", "x", "aabbcc"), "xx");
    assert_eq!(convert("aa", "xy", "aaa"), "xxx");
    assert_eq!(convert("abc", "xyz", "aabbcc"), "xxyyzz");
    assert_eq!(convert("é", "e", "café"), "cafe");
    assert_eq!(convert("e", "é", "cafe"), "café");
    assert_eq!(convert("\u{1d}", "|", "a\u{1d}b"), "a|b");
    assert_eq!(convert("", "x", "abc"), "abc");
}

#[test]
fn s11_4_trim_family() {
    assert_eq!(trim("  a  b  "), "a b");
    assert_eq!(trimb("  a  b  "), "  a  b");
    assert_eq!(trimf("  a  b  "), "a  b  ");
    assert_eq!(trim(" a \u{1d} b "), "a \u{1d} b");
    assert_eq!(trim("\u{9}a "), "\u{9}a");
    assert_eq!(trimw("\u{9}a \n b"), "a b");
    assert_eq!(trim(""), "");
    assert_eq!(trim("   "), "");
    assert_eq!(trim("é  é"), "é é");
}

#[test]
fn s11_4_trim_modes() {
    let s = "xxaxxbxx";
    let t = |ch: &str, m: Option<char>| trim_mode(s, ch, m).unwrap();
    assert_eq!(t("x", Some('A')), "ab");
    assert_eq!(t("x", Some('B')), "axxb");
    assert_eq!(t("x", Some('C')), "xaxbx");
    assert_eq!(t("x", Some('L')), "axxbxx");
    assert_eq!(t("x", Some('T')), "xxaxxb");
    assert_eq!(t("x", Some('R')), "axb");
    assert_eq!(t("x", None), "axb");
    // only the first character of the trim string is used
    assert_eq!(t("xa", Some('A')), "ab");
    assert_eq!(trim_mode("  a  b  ", "q", Some('D')).unwrap(), "a b");
    assert_eq!(trim_mode("  a  b  ", "q", Some('E')).unwrap(), "  a  b");
    assert_eq!(trim_mode("  a  b  ", "q", Some('F')).unwrap(), "a  b  ");
    assert_eq!(trim_mode("  a  b  ", "", Some('D')).unwrap(), "a b");
}

#[test]
fn s11_4_trim_mode_letters_in_either_case_and_characters_not_bytes() {
    assert_eq!(trim_mode("xxaxxbxx", "x", Some('a')).unwrap(), "ab");
    assert_eq!(trim_mode("xxaxxbxx", "x", Some('r')).unwrap(), "axb");
    assert_eq!(trim_mode("ééaéé", "é", Some('T')).unwrap(), "ééa");
    assert_eq!(trim_mode("aéé", "é", None).unwrap(), "a");
}

#[test]
fn s11_4_trim_errors() {
    assert_eq!(trim_mode("a", "x", Some('Q')).unwrap_err(), Error::IllegalMode('Q'));
    assert_eq!(trim_mode("a", "", Some('A')).unwrap_err(), Error::NullArgument("TRIM"));
    assert_eq!(trim_mode("a", "", None).unwrap_err(), Error::NullArgument("TRIM"));
}

#[test]
fn s11_5_case_functions_are_unicode() {
    assert_eq!(upcase("abcé"), "ABCÉ");
    assert_eq!(upcase("straße"), "STRASSE");
    assert_eq!(downcase("ÀÉÎ"), "àéî");
    assert_eq!(downcase("ΟΔΟΣ"), "οδος");
    assert_eq!(swapcase("aBc1é"), "AbC1É");
    assert_eq!(upcase("a\u{1d}b"), "A\u{1d}B");
    assert_eq!(upcase("я"), "Я");
    assert!(alpha("abcé"));
    assert!(alpha("漢字"));
    assert!(!alpha(""));
    assert!(!alpha("ab1"));
    assert!(!alpha("a b"));
}

#[test]
fn s5_compare_function() {
    assert_eq!(compare("a2", "a10", "R"), -1);
    assert_eq!(compare("10", "9", "R"), 1);
    assert_eq!(compare("-5", "3", "R"), 1);
    assert_eq!(compare("1.5", "10", "R"), 1);
    assert_eq!(compare(" 5", "5", "R"), 0);
    assert_eq!(compare("", " ", "R"), 0);
    assert_eq!(compare("a2", "a10", "r"), 1);
    assert_eq!(compare("a2", "a10", ""), 1);
    assert_eq!(compare("10", "9", ""), -1);
    assert_eq!(compare("a", "b", ""), -1);
    assert_eq!(compare("b", "a", ""), 1);
    assert_eq!(compare("a", "a", ""), 0);
    assert_eq!(compare("a", "B", "L"), 1);
    assert_eq!(compare("a", "B", "LI"), -1);
    assert_eq!(compare("a", "A", "LI"), 0);
    assert_eq!(compare("é", "a", ""), 1);
    assert_eq!(compare("é", "É", "LI"), 0);
    assert_eq!(compare("é", "É", ""), 1);
    assert_eq!(compare("Straße", "STRASSE", "LI"), 0);
}

#[test]
fn s5_case_insensitive_uses_folding() {
    assert!(eq_nocase("Straße", "STRASSE"));
    assert!(eq_nocase("ΟΔΟΣ", "οδος"));
    assert!(eq_nocase("é", "É"));
    assert!(!eq_nocase("é", "e"));
    assert_eq!(fold_full("ABC"), "abc");
    assert_eq!(fold_full("ß"), "ss");
}

fn mt(s: &str, p: &str) -> bool {
    matches(s, p).unwrap()
}

#[test]
fn s11_6_matches_measured_cases() {
    assert!(mt("ab12", "2a2n"));
    assert!(!mt("a1b2", "0a0n"));
    assert!(mt("abc", "~3n"));
    assert!(mt("ab", "1x1x"));
    assert!(mt("a.b", "1a.1a"));
    assert!(mt("1", "1N0N"));
    assert!(!mt("abc", ""));
    assert!(mt("", ""));
    assert!(mt("", "0a"));
    assert!(mt("abc", "3A"));
    assert!(mt("abc", "3a"));
    assert!(!mt("abc", "ABC"));
    assert!(mt("abc", "'abc'"));
    assert!(mt("abc", "\"abc\""));
    assert!(!mt("abc", "'ABC'"));
    assert!(mt("a1", "1A1N"));
    assert!(mt("abc123", "0A0N"));
    assert!(mt("hello world", "...'world'"));
    assert!(mt("x-1", "1A'-'1N"));
    assert!(mt("abcd", "2-5A"));
    assert!(!mt("a", "2-5A"));
    assert!(!mt("abcdef", "2-5A"));
}

#[test]
fn s11_6_matches_alternatives_and_inmat() {
    assert_eq!(matches_alt("12", "2a\u{1e}2n").unwrap(), Some(2));
    assert_eq!(matches_alt("ab", "2a\u{1e}2n").unwrap(), Some(1));
    assert_eq!(matches_alt("a1", "2a\u{1e}2n").unwrap(), None);
}

#[test]
fn s11_6_matches_digit_run_without_code_letter_is_literal() {
    // `12x` reads as twelve characters of any kind
    assert!(!mt("12x", "12x"));
    assert!(mt("123", "123"));
    assert!(mt("12-", "12-"));
}

#[test]
fn s11_6_matches_counts_characters_and_has_no_nul_cut() {
    assert!(mt("é", "1x"));
    assert!(mt("é", "1a"));
    assert!(mt("€", "1x"));
    assert!(mt("日本語", "3a"));
    assert!(!mt("é1", "2a"));
    assert!(!mt("ab\u{0}cd", "2a"));
    assert!(mt("ab\u{0}cd", "5x"));
    assert!(mt("ab\u{0}cd", "2a1x2a"));
    let long = "x".repeat(10_000);
    assert!(mt(&long, "0x"));
    assert!(mt(&long, "10000x"));
}

#[test]
fn s11_6_matches_no_exponential_blowup() {
    let s = "a".repeat(400);
    let t = std::time::Instant::now();
    assert!(!mt(&s, "0A0A0A0A0A'b'"));
    assert!(t.elapsed().as_secs() < 5);
}

#[test]
fn s11_6_matchfield() {
    assert_eq!(matchfield("ab12", "2a2n", 1).unwrap(), "ab");
    assert_eq!(matchfield("ab12", "2a2n", 2).unwrap(), "12");
    assert_eq!(matchfield("ab12", "2a2n", 0).unwrap(), "ab");
    assert_eq!(matchfield("ab12", "3a2n", 1).unwrap(), "");
    assert_eq!(matchfield("abc-12", "0a'-'0n", 1).unwrap(), "abc");
    assert_eq!(matchfield("abc-12", "0a'-'0n", 3).unwrap(), "12");
}

#[test]
fn s11_9_soundex() {
    for (w, c) in [("Robert", "R163"), ("Rupert", "R163"), ("Tymczak", "T522"), ("Pfister", "P236"), ("Ashcraft", "A261"), ("", "0000"), ("123", "0000"), ("a", "A000"), ("O'Brien", "O165")] {
        assert_eq!(soundex(w), c, "{w:?}");
    }
}

#[test]
fn s11_6_matches_pattern_errors() {
    assert!(matches("a", "'abc").is_err());
    assert!(matches("a", "~").is_err());
}
