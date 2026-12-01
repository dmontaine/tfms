// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The regular-expression engine (Pike VM, linear time).

use std::time::Instant;
use text::regex::Regex;

fn re(p: &str) -> Regex {
    Regex::new(p).unwrap_or_else(|e| panic!("{p:?}: {e}"))
}

fn find<'a>(p: &str, t: &'a str) -> Option<&'a str> {
    re(p).find(t).map(|(a, z)| &t[a..z])
}

#[test]
fn s7_regex_literals_and_dot() {
    assert_eq!(find("abc", "xxabcxx"), Some("abc"));
    assert_eq!(find("a.c", "abc"), Some("abc"));
    assert_eq!(find("a.c", "a\nc"), None);
    assert_eq!(find("(?s)a.c", "a\nc"), Some("a\nc"));
    assert_eq!(find("a\\.c", "abc a.c"), Some("a.c"));
    assert_eq!(find("", "abc"), Some(""));
    assert!(!re("x").is_match("abc"));
}

#[test]
fn s7_regex_classes() {
    assert_eq!(find("[a-c]+", "xxabcabcxx"), Some("abcabc"));
    assert_eq!(find("[^a-c]+", "abcxyzabc"), Some("xyz"));
    assert_eq!(find("\\d+", "ab123cd"), Some("123"));
    assert_eq!(find("\\D+", "12ab34"), Some("ab"));
    assert_eq!(find("\\w+", "  hello_1 "), Some("hello_1"));
    assert_eq!(find("\\s+", "a \t b"), Some(" \t "));
    assert_eq!(find("[[:alpha:]]+", "12abc34"), Some("abc"));
    assert_eq!(find("[[:digit:][:space:]]+", "ab1 2 3cd"), Some("1 2 3"));
    assert_eq!(find("[]a]+", "x]a]y"), Some("]a]"));
    assert_eq!(find("[a\\-z]+", "b-az"), Some("-az"));
    assert_eq!(find("[\\d.]+", "v1.25x"), Some("1.25"));
    assert_eq!(find("[\\x41-\\x43]+", "xxABCD"), Some("ABC"));
}

#[test]
fn s7_regex_anchors_and_boundaries() {
    assert!(re("^abc$").is_match("abc"));
    assert!(!re("^abc$").is_match("abcd"));
    assert!(!re("^b").is_match("ab"));
    assert!(re("(?m)^b").is_match("a\nb"));
    assert!(re("(?m)a$").is_match("a\nb"));
    assert!(!re("a$").is_match("a\nb"));
    assert_eq!(find("\\bcat\\b", "concat cat cats"), Some("cat"));
    assert_eq!(re("\\bcat\\b").find("concat cat cats"), Some((7, 10)));
    assert!(re("\\Bcat").is_match("concat"));
}

#[test]
fn s7_regex_alternation_and_groups() {
    assert_eq!(find("cat|dog", "hotdog"), Some("dog"));
    assert_eq!(find("(cat|dog)s?", "dogs"), Some("dogs"));
    assert_eq!(find("a(b|c)*d", "abcbcd"), Some("abcbcd"));
    assert_eq!(find("(?:ab)+", "ababab"), Some("ababab"));
    // leftmost-first alternation, like Perl
    assert_eq!(find("a|ab", "ab"), Some("a"));
    assert_eq!(find("ab|a", "ab"), Some("ab"));
}

#[test]
fn s7_regex_quantifiers_greedy_and_lazy() {
    assert_eq!(find("a*", "aaa"), Some("aaa"));
    assert_eq!(find("a+?", "aaa"), Some("a"));
    assert_eq!(find("a{2}", "aaaa"), Some("aa"));
    assert_eq!(find("a{2,}", "aaaa"), Some("aaaa"));
    assert_eq!(find("a{2,3}", "aaaa"), Some("aaa"));
    assert_eq!(find("a{2,3}?", "aaaa"), Some("aa"));
    assert_eq!(find("<.+>", "<a><b>"), Some("<a><b>"));
    assert_eq!(find("<.+?>", "<a><b>"), Some("<a>"));
    assert_eq!(find("colou?r", "color"), Some("color"));
    assert_eq!(find("a{,2}", "a{,2}"), Some("a{,2}"));
    assert_eq!(find("x{0}y", "xy"), Some("y"));
}

#[test]
fn s7_regex_captures() {
    let r = re("(\\d+)-(\\d+)");
    let c = r.captures("tel 555-1234 ok").unwrap();
    assert_eq!(c[0], Some((4, 12)));
    assert_eq!(c[1], Some((4, 7)));
    assert_eq!(c[2], Some((8, 12)));
    assert_eq!(r.group_count(), 2);
    let r = re("(a)|(b)");
    let c = r.captures("b").unwrap();
    assert_eq!(c[1], None);
    assert_eq!(c[2], Some((0, 1)));
    assert!(r.captures("c").is_none());
    // a repeated group keeps its last iteration
    let c = re("(a|b)+").captures("abab").unwrap();
    assert_eq!(c[1], Some((3, 4)));
}

#[test]
fn s7_regex_unicode_is_character_based() {
    assert_eq!(find("é+", "caféé!"), Some("éé"));
    assert_eq!(find("\\w+", "naïve café"), Some("naïve"));
    assert_eq!(find("[а-я]+", "abc привет"), Some("привет"));
    assert_eq!(find("^.$", "€"), Some("€"));
    assert_eq!(find("^.$", "😀"), Some("😀"));
    assert_eq!(find("^..$", "😀😀"), Some("😀😀"));
    assert_eq!(re("é").find("aé"), Some((1, 3)));
    assert_eq!(find("[^a]", "é"), Some("é"));
    assert_eq!(find("\\u{20AC}", "5€"), Some("€"));
    assert!(re("(?i)é").is_match("É"));
    assert!(re("(?i)[а-я]+").is_match("ПРИВЕТ"));
    assert!(re("(?i)abc").is_match("xAbCx"));
    assert!(!re("abc").is_match("xAbCx"));
    assert!(re("(?i:a)b").is_match("Ab"));
    assert!(!re("(?i:a)b").is_match("AB"));
}

#[test]
fn s7_regex_find_all_replace_split() {
    let r = re("\\d+");
    assert_eq!(r.find_all("a1b22c333"), vec![(1, 2), (3, 5), (6, 9)]);
    assert_eq!(r.replace_all("a1b22c333", "#"), "a#b#c#");
    assert_eq!(re("(\\w+)@(\\w+)").replace_all("bob@example, al@x", "$2:$1"), "example:bob, x:al");
    assert_eq!(re("a").replace_all("banana", "$$"), "b$n$n$");
    assert_eq!(re("a*").replace_all("baab", "-"), "-b-b-");
    assert_eq!(re(",").split("a,b,,c"), vec!["a", "b", "", "c"]);
    assert_eq!(re("\\s*").split("a b"), vec!["a", "b"]);
    assert_eq!(re("x").find_all("é"), vec![]);
    assert_eq!(re("").find_all("éa").len(), 3);
}

#[test]
fn s7_regex_errors_are_loud() {
    for bad in ["(", ")", "a)", "[a", "*a", "a**", "a{3,2}", "\\", "(?=x)", "(?<n>x)", "\\k", "[z-a]", "a{99999}", "(?z)", "[[:nope:]]"] {
        assert!(Regex::new(bad).is_err(), "{bad:?} should be refused");
    }
    // a `{` that is not a quantifier is a literal
    assert!(Regex::new("a{").is_ok());
    assert!(Regex::new("a{x}").is_ok());
}

#[test]
fn s7_regex_nesting_and_size_are_bounded() {
    let deep = "(".repeat(300) + &")".repeat(300);
    assert!(Regex::new(&deep).is_err());
    assert!(Regex::new("((a{100}){100}){100}").is_err());
    let ok = "(".repeat(50) + "a" + &")".repeat(50);
    assert!(Regex::new(&ok).is_ok());
}

/// Patterns that make a backtracking engine take exponential time.
#[test]
fn s7_regex_linear_time_on_catastrophic_patterns() {
    let t = Instant::now();
    let a200k = "a".repeat(200_000);
    assert!(!re("(a*)*b").is_match(&a200k));
    assert!(!re("(a|aa)+$b").is_match(&a200k));
    assert!(re("(a+)+$").is_match(&a200k));
    let x = "x".repeat(60_000) + "z";
    assert!(!re("(x+x+)+y").is_match(&x));
    assert!(!re("^(x|x?)+y$").is_match(&x));
    // the classic a?^n a^n
    let n = 40;
    let pat = "a?".repeat(n) + &"a".repeat(n);
    assert!(re(&pat).is_match(&"a".repeat(n)));
    assert!(!re(&pat).is_match(&"a".repeat(n - 1)));
    // nested counted repeats
    assert!(!re("(a{1,20}){1,20}b").is_match(&"a".repeat(2000)));
    let e = t.elapsed();
    assert!(e.as_secs() < 20, "took {e:?}");
}

#[test]
fn s7_regex_cost_grows_linearly_with_the_input() {
    let r = re("(a|aa)+$b");
    let time = |n: usize| {
        let s = "a".repeat(n);
        let t = Instant::now();
        assert!(!r.is_match(&s));
        t.elapsed().as_secs_f64()
    };
    let small = time(50_000).max(1e-4);
    let big = time(200_000);
    // 4x the input; a quadratic engine would take 16x
    assert!(big < small * 12.0 + 0.05, "small {small} big {big}");
}
