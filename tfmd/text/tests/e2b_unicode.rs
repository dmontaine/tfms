// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! E2b: normalisation, case folding, collation, display width, graphemes, id hygiene, FMT and
//! FOLD - the rules of design sections 2, 5, 7 and 8 with examples.  The official CollationTest
//! files are not in the distribution's package, so the collation checks are derived from the
//! UCA rules (the order of the elements read from allkeys.txt, compared level by level by an
//! independent reference that does not use the crate's code).

use text::collate::{sortkey, sortkey_with, Variable};
use text::grapheme::{glen, gtrunc};
use text::idcheck::{check_id_hygiene, normalize_id};
use text::layout::{fmt, fmt_status, fold};
use text::normalize::{nfc, nfd};
use text::width::display_width;
use text::{marks, Error};

// ---------------------------------------------------------------------------------------------
// normalisation
// ---------------------------------------------------------------------------------------------

#[test]
fn nfc_nfd_examples() {
    assert_eq!(nfc("e\u{301}"), "\u{e9}");
    assert_eq!(nfd("\u{e9}"), "e\u{301}");
    assert_eq!(nfc("\u{212B}"), "\u{C5}", "singleton: angstrom sign");
    assert_eq!(nfd("\u{C5}"), "A\u{30A}");
    // canonical ordering: dot below (220) before dot above (230)
    assert_eq!(nfd("a\u{307}\u{323}"), "a\u{323}\u{307}");
    assert_eq!(nfc("a\u{307}\u{323}"), "\u{1EA1}\u{307}");
    // composition exclusion: DEVANAGARI LETTER QA stays decomposed
    assert_eq!(nfc("\u{958}"), "\u{915}\u{93C}");
    // Hangul by arithmetic
    assert_eq!(nfd("\u{D55C}"), "\u{1112}\u{1161}\u{11AB}");
    assert_eq!(nfc("\u{1112}\u{1161}\u{11AB}"), "\u{D55C}");
    assert_eq!(nfc("\u{AC00}\u{11A8}"), "\u{AC01}");
    // plain text is untouched
    assert_eq!(nfc("hello"), "hello");
    assert_eq!(nfd("plain ascii 123"), "plain ascii 123");
    // data is never normalised by chance: only the functions do it
    let typed_both = ["caf\u{e9}", "cafe\u{301}"];
    assert_ne!(typed_both[0], typed_both[1]);
    assert_eq!(nfc(typed_both[1]), typed_both[0]);
}

#[test]
fn nfc_fast_path_agrees_with_the_full_algorithm() {
    // every pair of characters below U+0300 is unchanged by NFC (the fast path's claim)
    for a in 0u32..0x300 {
        for b in (0u32..0x300).step_by(7) {
            let s: String = [char::from_u32(a).unwrap(), char::from_u32(b).unwrap()].iter().collect();
            let full: String = {
                let d = text::normalize::nfd_chars(&s);
                // recompose by the slow route: NFC of the decomposition then of the original
                nfc(&d.into_iter().collect::<String>())
            };
            assert_eq!(nfc(&s), full, "U+{a:04X} U+{b:04X}");
        }
    }
}

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
}

const SAMPLE: &[char] = &[
    'a', 'e', 'o', 'A', 'Z', 'z', '0', '5', ' ', '-', '_', '.', '$', 'ß', 'æ', 'œ', 'ø', 'ł', 'đ', 'þ', 'ı', 'é', 'ñ', 'ü', '\u{301}',
    '\u{308}', '\u{323}', '\u{307}', '日', '本', '한', 'ᄒ', 'ᅡ', 'ᆫ', 'Å', '\u{212B}', '\u{958}', 'ǆ', 'ﬁ', 'Σ', 'ς', '😀',
];

fn random_string(g: &mut Lcg, max: usize) -> String {
    let n = (g.next() % max as u64) as usize;
    (0..n).map(|_| SAMPLE[(g.next() % SAMPLE.len() as u64) as usize]).collect()
}

#[test]
fn normalization_properties_over_random_strings() {
    let mut g = Lcg(7);
    for _ in 0..20_000 {
        let s = random_string(&mut g, 10);
        let (c, d) = (nfc(&s), nfd(&s));
        assert_eq!(nfc(&d), c, "{s:?}");
        assert_eq!(nfd(&c), d, "{s:?}");
        assert_eq!(nfc(&c), c);
        assert_eq!(nfd(&d), d);
    }
}

// ---------------------------------------------------------------------------------------------
// case folding
// ---------------------------------------------------------------------------------------------

#[test]
fn full_case_folding_examples() {
    use text::casefold::fold as cf;
    assert_eq!(cf("Stra\u{DF}e"), "strasse");
    assert_eq!(cf("STRASSE"), "strasse");
    assert_eq!(cf("\u{3A3}\u{3C3}\u{3C2}"), "\u{3C3}\u{3C3}\u{3C3}", "sigma, small sigma, final sigma");
    assert_eq!(cf("\u{130}"), "i\u{307}", "capital I with dot: the full folding, not the Turkic one");
    assert_eq!(cf("\u{1E9E}"), "ss");
    assert_eq!(cf("\u{FB01}"), "fi");
    assert_eq!(cf("\u{13A0}"), "\u{13A0}", "Cherokee capitals are the folded form");
    assert_eq!(cf("\u{AB70}"), "\u{13A0}");
    assert_eq!(cf("Hello World"), "hello world");
    assert!(text::compare::eq_nocase("Stra\u{DF}e", "STRASSE"));
    assert_eq!(text::compare::compare("Stra\u{DF}e", "STRASSE", "LI"), 0);
}

// ---------------------------------------------------------------------------------------------
// collation
// ---------------------------------------------------------------------------------------------

fn sorted(items: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = items.iter().map(|s| s.to_string()).collect();
    v.sort_by_key(|s| sortkey(s));
    v
}

/// The strings must already be in collation order, each strictly before the next.
fn assert_ascending(items: &[&str]) {
    for w in items.windows(2) {
        assert!(sortkey(w[0]) < sortkey(w[1]), "{:?} should sort before {:?}", w[0], w[1]);
    }
}

#[test]
fn collation_the_designs_latin_letters() {
    // sz: ss, then the sharp s (a tertiary difference), then longer
    assert_ascending(&["ss", "\u{DF}", "sss", "st"]);
    // ae ligature sorts as "ae": a tertiary difference after it, and before "af"
    assert_ascending(&["ad", "ae", "\u{E6}", "af"]);
    assert_ascending(&["od", "oe", "\u{153}", "of"]);
    // o with stroke, l with stroke, d with stroke: after the plain letter, before the next one
    assert_ascending(&["o", "\u{F8}", "p"]);
    assert_ascending(&["l", "\u{142}", "m"]);
    assert_ascending(&["d", "\u{111}", "e"]);
    // thorn is a letter of its own after z; dotless i after i
    assert_ascending(&["z", "\u{FE}"]);
    assert_ascending(&["i", "\u{131}", "j"]);
}

#[test]
fn collation_accents_case_digits_punctuation() {
    // an accent never beats a later letter
    assert_ascending(&["e", "\u{E9}", "f"]);
    assert_ascending(&["\u{E9}a", "eb"]);
    // secondary differences compared forwards (not the French backwards order)
    assert_ascending(&["resume", "resum\u{E9}", "r\u{E9}sume", "r\u{E9}sum\u{E9}"]);
    // lower case before upper case of the same letter; the letter dominates the case
    assert_ascending(&["a", "A", "ab", "Ab", "ac"]);
    // digits before letters, by value of the character
    assert_ascending(&["1", "9", "a", "A", "z"]);
    // punctuation and spaces before digits; the non-ignorable default counts them
    assert_ascending(&[" ", "-", "0"]);
    assert_ascending(&["a b", "ab"]);
    assert_ascending(&["a-c", "ab"]);
    // canonically equivalent spellings of one string collate equal
    assert_eq!(sortkey("caf\u{e9}"), sortkey("cafe\u{301}"));
    // prefixes sort first
    assert_ascending(&["", "a", "aa", "aaa"]);
    assert_eq!(sorted(&["b", "B", "a", "\u{E1}", "A"]), vec!["a", "A", "\u{E1}", "b", "B"]);
}

#[test]
fn collation_shifted_ignores_punctuation_until_last() {
    let k = |s: &str| sortkey_with(s, Variable::Shifted);
    assert!(k("ab") < k("a-c"), "shifted: b before c, the hyphen is ignored");
    assert!(k("a-b") != k("ab"));
    assert!(k("a b") < k("ab"), "equal at levels 1-3, then the variable element is compared");
    assert!(sortkey("a-c") < sortkey("ab"), "non-ignorable: the hyphen sorts before b");
}

#[test]
fn collation_implicit_weights_cjk_hangul_unassigned() {
    // Latin < Tangut < core Han < Han extension A < unassigned
    assert_ascending(&["z", "\u{17000}", "\u{4E00}", "\u{4E01}", "\u{3400}", "\u{0378}"]);
    // Hangul syllables sort through their jamo
    assert_ascending(&["\u{AC00}", "\u{B098}", "\u{D55C}"]);
    assert_eq!(sortkey("\u{D55C}"), sortkey("\u{1112}\u{1161}\u{11AB}"));
}

#[test]
fn collation_key_layout() {
    // three levels, each a run of 16-bit weights, separated by 0000
    let k = sortkey("a");
    assert_eq!(k.len(), 2 + 2 + 2 + 2 + 2);
    assert_eq!(&k[2..4], &[0, 0]);
    assert_eq!(sortkey(""), vec![0, 0, 0, 0]);
    assert_eq!(sortkey_with("", Variable::Shifted), vec![0; 6]);
    // a control character is completely ignorable
    assert_eq!(sortkey("a\u{1}b"), sortkey("ab"));
}

/// The reference: collation elements read straight from allkeys.txt for single characters.
fn reference_elements() -> std::collections::HashMap<char, Vec<(u32, u32, u32, bool)>> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../thirdparty/unicode/ucd-17.0.0/allkeys.txt");
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("pinned Unicode data (thirdparty/unicode/ucd-17.0.0): {path}: {e}"));
    let mut m = std::collections::HashMap::new();
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') || line.starts_with('@') {
            continue;
        }
        let body = line.split('#').next().unwrap();
        let (k, v) = body.split_once(';').unwrap();
        let cps: Vec<&str> = k.split_whitespace().collect();
        if cps.len() != 1 {
            continue;
        }
        let ch = char::from_u32(u32::from_str_radix(cps[0], 16).unwrap()).unwrap();
        let mut ces = Vec::new();
        for part in v.split('[').skip(1) {
            let part = part.split(']').next().unwrap();
            let var = part.starts_with('*');
            let w: Vec<u32> = part[1..].split('.').map(|x| u32::from_str_radix(x, 16).unwrap()).collect();
            ces.push((w[0], w[1], w[2], var));
        }
        m.insert(ch, ces);
    }
    m
}

/// UCA comparison level by level, non-ignorable or shifted, on already-decomposed strings
/// whose characters are single table entries.
fn reference_compare(
    m: &std::collections::HashMap<char, Vec<(u32, u32, u32, bool)>>,
    a: &str,
    b: &str,
    shifted: bool,
) -> std::cmp::Ordering {
    let levels = |s: &str| -> [Vec<u32>; 4] {
        let mut l: [Vec<u32>; 4] = Default::default();
        let mut after_var = false;
        for c in s.chars() {
            for &(p, s2, t, var) in &m[&c] {
                if shifted && var {
                    l[3].push(p);
                    after_var = true;
                } else if shifted && p == 0 && after_var {
                    // ignored
                } else {
                    if p != 0 {
                        l[0].push(p);
                    }
                    if s2 != 0 {
                        l[1].push(s2);
                    }
                    if t != 0 {
                        l[2].push(t);
                    }
                    if shifted && p != 0 {
                        l[3].push(0xFFFF);
                        after_var = false;
                    }
                }
            }
        }
        l
    };
    let (x, y) = (levels(a), levels(b));
    for i in 0..4 {
        let o = x[i].cmp(&y[i]);
        if o != std::cmp::Ordering::Equal {
            return o;
        }
    }
    std::cmp::Ordering::Equal
}

#[test]
fn collation_matches_a_level_by_level_reference_on_random_strings() {
    let m = reference_elements();
    // characters that are single table entries and already NFD, plus combining marks that
    // follow a base (one mark per base, so canonical reordering never matters)
    let alphabet: Vec<char> = SAMPLE
        .iter()
        .copied()
        .filter(|c| nfd(&c.to_string()) == c.to_string() && m.contains_key(c))
        .collect();
    assert!(alphabet.len() > 25);
    let mut g = Lcg(99);
    let mut compared = 0;
    for _ in 0..30_000 {
        let mk = |g: &mut Lcg| -> String {
            let n = (g.next() % 6) as usize;
            (0..n).map(|_| alphabet[(g.next() % alphabet.len() as u64) as usize]).collect()
        };
        let (a, b) = (mk(&mut g), mk(&mut g));
        // two combining marks in a row would be reordered by NFD: skip those samples
        let ordered = |s: &str| nfd(s) == s;
        if !ordered(&a) || !ordered(&b) {
            continue;
        }
        for shifted in [false, true] {
            let var = if shifted { Variable::Shifted } else { Variable::NonIgnorable };
            let got = sortkey_with(&a, var).cmp(&sortkey_with(&b, var));
            let want = reference_compare(&m, &a, &b, shifted);
            assert_eq!(got, want, "{a:?} vs {b:?} shifted={shifted}");
        }
        compared += 1;
    }
    println!("collation reference: {compared} pairs, both weightings");
    assert!(compared > 20_000);
}

#[test]
fn locate_order_code_u_uses_the_collation_order() {
    use text::locate::{locate, At};
    let list = "a\u{1e}\u{E9}\u{1e}f\u{1e}z";
    let r = locate("\u{E9}", list, At::Values { field: 1, start: 1 }, "AU").unwrap();
    assert!(r.found);
    assert_eq!(r.pos, 2);
    // "eb" belongs after the accented e (primary b beats the accent) and before f
    let r = locate("eb", list, At::Values { field: 1, start: 1 }, "AU").unwrap();
    assert!(!r.found);
    assert_eq!(r.pos, 3);
    // N: case-insensitive
    let r = locate("F", list, At::Values { field: 1, start: 1 }, "AUN").unwrap();
    assert!(r.found);
    assert_eq!(r.pos, 3);
    // descending
    let desc = "z\u{1e}f\u{1e}\u{E9}\u{1e}a";
    let r = locate("\u{E9}", desc, At::Values { field: 1, start: 1 }, "DU").unwrap();
    assert!(r.found);
    assert_eq!(r.pos, 3);
}

// ---------------------------------------------------------------------------------------------
// display width
// ---------------------------------------------------------------------------------------------

#[test]
fn display_width_examples() {
    assert_eq!(display_width(""), 0);
    assert_eq!(display_width("abc"), 3);
    assert_eq!(display_width("\u{65E5}\u{672C}"), 4, "wide");
    assert_eq!(display_width("\u{FF21}"), 2, "fullwidth A");
    assert_eq!(display_width("\u{FF71}"), 1, "halfwidth katakana");
    assert_eq!(display_width("e\u{301}"), 1, "combining mark");
    assert_eq!(display_width("a\u{200B}b"), 2, "zero width space");
    assert_eq!(display_width("a\u{AD}b"), 2, "soft hyphen");
    assert_eq!(display_width("\u{B1}\u{3B1}"), 2, "ambiguous width counts 1");
    assert_eq!(display_width("\u{1F600}"), 2, "emoji presentation");
    assert_eq!(display_width("\u{2764}"), 1, "text-style heart");
    assert_eq!(display_width("\u{2764}\u{FE0F}"), 2, "emoji presentation sequence");
    assert_eq!(display_width("\u{2764}\u{FE0E}"), 1, "text presentation sequence");
    assert_eq!(display_width("\u{1F1E9}\u{1F1EA}"), 2, "flag");
    assert_eq!(display_width("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}"), 2, "ZWJ family");
    assert_eq!(display_width("1\u{FE0F}\u{20E3}"), 2, "keycap");
    assert_eq!(display_width("\u{D55C}"), 2, "Hangul syllable");
    assert_eq!(display_width("\u{1112}\u{1161}\u{11AB}"), 2, "the same as jamo");
    assert_eq!(display_width("tab\there"), 7, "control characters take no column");
    assert_eq!(display_width(&marks("a]b")), 3, "a mark is one column");
}

// ---------------------------------------------------------------------------------------------
// graphemes
// ---------------------------------------------------------------------------------------------

#[test]
fn glen_and_gtrunc_examples() {
    assert_eq!(glen(""), 0);
    assert_eq!(glen("abc"), 3);
    assert_eq!(glen("e\u{301}x"), 2);
    assert_eq!(glen("\r\n"), 1);
    assert_eq!(glen("\u{1F1E9}\u{1F1EA}\u{1F1EB}\u{1F1F7}"), 2, "two flags");
    assert_eq!(glen("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}"), 1, "family");
    assert_eq!(glen("\u{D55C}\u{AE00}"), 2);
    assert_eq!(glen("\u{1112}\u{1161}\u{11AB}\u{1100}"), 2, "jamo");
    assert_eq!(glen("\u{915}\u{94D}\u{937}"), 1, "Devanagari conjunct (GB9c)");
    assert_eq!(gtrunc("e\u{301}xyz", 2), "e\u{301}x");
    assert_eq!(gtrunc("abc", 0), "");
    assert_eq!(gtrunc("abc", 10), "abc");
    assert_eq!(gtrunc("\u{1F1E9}\u{1F1EA}\u{1F1EB}\u{1F1F7}", 1), "\u{1F1E9}\u{1F1EA}");
}

// ---------------------------------------------------------------------------------------------
// id hygiene and the key normaliser
// ---------------------------------------------------------------------------------------------

fn refused(id: &str) -> (char, &'static str) {
    match check_id_hygiene(id) {
        Err(Error::IdHygiene { ch, why }) => (ch, why),
        other => panic!("{id:?} should be refused, got {other:?}"),
    }
}

#[test]
fn id_hygiene_refuses_and_names_the_character() {
    assert_eq!(refused("a\u{200B}b").0, '\u{200B}');
    assert_eq!(refused("a\u{200D}b").0, '\u{200D}', "joiner");
    assert_eq!(refused("a\u{200C}b").0, '\u{200C}');
    assert_eq!(refused("a\u{AD}b").0, '\u{AD}', "soft hyphen");
    assert_eq!(refused("a\u{2060}").0, '\u{2060}', "word joiner");
    assert_eq!(refused("a\u{E0041}").0, '\u{E0041}', "tag character");
    assert_eq!(refused("a\u{202E}b"), ('\u{202E}', "bidirectional control"));
    assert_eq!(refused("\u{2067}x").0, '\u{2067}');
    assert_eq!(refused("a\u{200F}").0, '\u{200F}');
    assert_eq!(refused("a\u{1E}b"), ('\u{1E}', "control character"), "a value mark");
    assert_eq!(refused("a\u{1D}b").0, '\u{1D}');
    assert_eq!(refused("a\nb").0, '\n');
    assert_eq!(refused("a\u{7F}").0, '\u{7F}');
    assert_eq!(refused("a\u{85}").0, '\u{85}');
    assert_eq!(refused("a\u{2028}").0, '\u{2028}');
    assert_eq!(refused("\u{FE0F}").0, '\u{FE0F}', "variation selector alone");
    assert_eq!(refused("\u{301}a").0, '\u{301}', "combining mark alone");
    assert_eq!(refused("\u{2764}\u{FE0F}\u{FE0F}").0, '\u{FE0F}', "two selectors");
    // the message names the character
    let e = check_id_hygiene("a\u{200B}b").unwrap_err();
    assert!(e.to_string().contains("U+200B"), "{e}");
    assert!(e.to_string().contains("invisible"), "{e}");
}

#[test]
fn id_hygiene_accepts_ordinary_ids() {
    for id in [
        "CUST-001",
        "with space",
        "\u{65E5}\u{672C}\u{8A9E}",
        "caf\u{e9}",
        "cafe\u{301}",
        "\u{2764}\u{FE0F}",
        "\u{D55C}\u{AE00}",
        "\u{915}\u{94D}\u{937}",
        "a.b/c@d",
        "",
    ] {
        check_id_hygiene(id).unwrap_or_else(|e| panic!("{id:?}: {e}"));
    }
}

#[test]
fn normalize_id_is_nfc_after_the_check() {
    assert_eq!(normalize_id("cafe\u{301}").unwrap(), "caf\u{e9}");
    assert_eq!(normalize_id("caf\u{e9}").unwrap(), "caf\u{e9}");
    assert_eq!(normalize_id("\u{212B}").unwrap(), "\u{C5}");
    assert!(matches!(normalize_id("a\u{200B}"), Err(Error::IdHygiene { .. })));
}

// ---------------------------------------------------------------------------------------------
// FMT and FOLD
// ---------------------------------------------------------------------------------------------

#[test]
fn fmt_pads_by_display_columns() {
    assert_eq!(fmt("abc", "6L"), "abc   ");
    assert_eq!(fmt("abc", "6R"), "   abc");
    assert_eq!(fmt("abc", "6C"), " abc  ");
    assert_eq!(fmt("abc", "5*R"), "**abc");
    assert_eq!(fmt("abc", "5'#'L"), "abc##");
    assert_eq!(fmt("\u{E9}", "3L"), "\u{E9}  ", "columns, not bytes");
    assert_eq!(fmt("\u{65E5}\u{672C}", "6L"), "\u{65E5}\u{672C}  ", "wide characters are two columns");
    assert_eq!(fmt("e\u{301}", "3L"), "e\u{301}  ", "a combining mark takes no column");
    assert_eq!(fmt("\u{65E5}\u{672C}", "6LC"), "\u{65E5}\u{672C}    ", "the C option counts characters");
    assert_eq!(fmt("", "3L"), "   ");
    assert_eq!(fmt("abc", "0L"), "");
    assert_eq!(fmt("abc", "L"), "abc");
    assert_eq!(fmt("0", "5RZ"), "     ");
    assert_eq!(fmt("7", "5RZ"), "    7");
    assert_eq!(fmt(&marks("a]b"), "3L"), marks("a]b"));
}

#[test]
fn fmt_breaks_long_values_into_text_mark_pieces() {
    assert_eq!(fmt("abcdefgh", "5L"), "abcde\u{1a}fgh  ");
    assert_eq!(fmt("abcdefgh", "5R"), "abcde\u{1a}fgh  ");
    assert_eq!(fmt("abcdef", "3U"), "abc\u{1a}def");
    assert_eq!(fmt("the quick brown fox", "8T"), "the     \u{1a}quick   \u{1a}brown   \u{1a}fox     ");
    // a wide character is never cut: it moves to the next piece
    assert_eq!(fmt("ab\u{65E5}c", "3L"), "ab \u{1a}\u{65E5}c");
}

#[test]
fn fmt_unreadable_format_leaves_the_value_with_status_2() {
    for f in ["5X", "5Q", "5LQ", "x5L"] {
        let r = fmt_status("abc", f);
        assert_eq!((r.text.as_str(), r.status), ("abc", 2), "{f}");
    }
    assert_eq!(fmt_status("abc", "5L").status, 0);
}

#[test]
fn fold_breaks_by_columns_at_spaces() {
    assert_eq!(fold("abc def ghi", 5, None).unwrap(), "abc\u{1d}def\u{1d}ghi");
    assert_eq!(fold("abcdefgh", 3, None).unwrap(), "abc\u{1d}def\u{1d}gh");
    assert_eq!(fold("abcdefgh", 3, Some("")).unwrap(), "abc\u{1e}def\u{1e}gh");
    assert_eq!(fold("abcdefgh", 3, Some("|x")).unwrap(), "abc|def|gh");
    assert_eq!(fold("short", 10, None).unwrap(), "short");
    assert_eq!(fold("", 10, None).unwrap(), "");
    // by columns: four wide characters fit two to a piece of width 4; a mark stays with its base
    assert_eq!(fold("\u{65E5}\u{672C}\u{8A9E}\u{6587}", 4, Some("|")).unwrap(), "\u{65E5}\u{672C}|\u{8A9E}\u{6587}");
    assert_eq!(fold("e\u{301}e\u{301}e\u{301}", 2, Some("|")).unwrap(), "e\u{301}e\u{301}|e\u{301}");
    assert!(fold("abc", 0, None).is_err());
}

// ---------------------------------------------------------------------------------------------
// the entry points of unicode_pending are real
// ---------------------------------------------------------------------------------------------

#[test]
fn unicode_pending_entry_points_work() {
    use text::unicode_pending as u;
    assert_eq!(u::nfc("e\u{301}").unwrap(), "\u{e9}");
    assert_eq!(u::nfd("\u{e9}").unwrap(), "e\u{301}");
    assert_eq!(u::normalize_id("cafe\u{301}").unwrap(), "caf\u{e9}");
    assert!(u::check_id_hygiene("a\u{200B}").is_err());
    assert_eq!(u::case_fold("Stra\u{DF}e").unwrap(), "strasse");
    assert_eq!(u::sortkey("a").unwrap(), sortkey("a"));
    assert_eq!(u::display_width("\u{65E5}").unwrap(), 2);
    assert_eq!(u::fmt("x", "3L").unwrap(), "x  ");
    assert_eq!(u::fold("abcd", 2, Some("|")).unwrap(), "ab|cd");
    assert_eq!(u::glen("e\u{301}").unwrap(), 1);
    assert_eq!(u::gtrunc("e\u{301}x", 1).unwrap(), "e\u{301}");
    assert!(text::tables::AVAILABLE);
    assert_eq!(text::tables::UNICODE_VERSION, "17.0.0");
}
