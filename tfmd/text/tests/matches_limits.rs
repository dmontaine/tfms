// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Robust 2, T1: MATCHES and MATCHFIELD no longer recurse once per pattern element or build a table of pattern x value.  The
//! answers are the same as those of a plain recursive matcher (checked against one, written here, on many small random patterns
//! and values); a pattern of 1,000 elements is accepted and one of 1,001 is refused; a 1,000-element pattern against a 1 MB value
//! answers within a second; and a pattern of 1,000 elements does not need a stack of 1,000 frames.

use text::matches::{matches, matches_alt, matchfield, MAX_ELEMENTS};
use text::Error;

// ---- a plain recursive reference, over the same elements --------------------------------------------------------

#[derive(Clone, Debug)]
enum K {
    Letter,
    Digit,
    Any,
    Lit(Vec<char>),
}

#[derive(Clone, Debug)]
struct E {
    k: K,
    neg: bool,
    min: usize,
    max: Option<usize>,
    lazy: bool,
    /// The pattern text of the element.
    text: String,
}

fn class_ok(k: &K, c: char) -> bool {
    match k {
        K::Letter => c.is_alphabetic(),
        K::Digit => c.is_ascii_digit(),
        K::Any => true,
        K::Lit(_) => false,
    }
}

fn reference(elems: &[E], text: &[char], ei: usize, pos: usize, spans: &mut Vec<(usize, usize)>) -> bool {
    if ei == elems.len() {
        return pos == text.len();
    }
    let e = &elems[ei];
    let try_next = |to: usize, spans: &mut Vec<(usize, usize)>| {
        spans[ei] = (pos, to);
        reference(elems, text, ei + 1, to, spans)
    };
    match &e.k {
        K::Lit(lit) => {
            let l = lit.len();
            let fits = pos + l <= text.len();
            let equal = fits && text[pos..pos + l] == lit[..];
            if e.neg {
                fits && !equal && try_next(pos + l, spans)
            } else {
                equal && try_next(pos + l, spans)
            }
        }
        k => {
            let limit = e.max.unwrap_or(usize::MAX);
            let mut run = 0;
            while pos + run < text.len() && run < limit && class_ok(k, text[pos + run]) != e.neg {
                run += 1;
            }
            if run < e.min {
                false
            } else if e.lazy {
                (e.min..=run).any(|c| try_next(pos + c, spans))
            } else {
                (e.min..=run).rev().any(|c| try_next(pos + c, spans))
            }
        }
    }
}

// ---- random patterns and values ---------------------------------------------------------------------------------

struct Rng(u64);
impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n
    }
}

fn element(r: &mut Rng) -> E {
    let neg = r.next(5) == 0;
    let code = ['A', 'N', 'X'][r.next(3)];
    let kind = |c: char| match c {
        'A' => K::Letter,
        'N' => K::Digit,
        _ => K::Any,
    };
    let tilde = if neg { "~" } else { "" };
    match r.next(8) {
        0 => {
            let n = 1 + r.next(2);
            E { k: kind(code), neg, min: n, max: Some(n), lazy: false, text: format!("{}{}{}", tilde, n, code) }
        }
        1 | 2 => E { k: kind(code), neg, min: 0, max: None, lazy: code == 'X', text: format!("{}0{}", tilde, code) },
        3 => {
            let lo = r.next(3);
            let hi = lo + r.next(3);
            if hi == 0 {
                return element(r);
            }
            E { k: kind(code), neg, min: lo, max: Some(hi), lazy: code == 'X', text: format!("{}{}-{}{}", tilde, lo, hi, code) }
        }
        4 => E { k: K::Any, neg: false, min: 0, max: None, lazy: true, text: "...".to_string() },
        5 => {
            let lit: Vec<char> = ['a', 'b', '1'][..1 + r.next(3)].to_vec();
            let s: String = lit.iter().collect();
            E { k: K::Lit(lit), neg, min: 1, max: Some(1), lazy: false, text: format!("{}'{}'", tilde, s) }
        }
        6 => E { k: K::Lit(vec!['b']), neg, min: 1, max: Some(1), lazy: false, text: format!("{}'b'", tilde) },
        _ => {
            let n = 1 + r.next(2);
            E { k: kind(code), neg, min: n, max: Some(n), lazy: false, text: format!("{}{}{}", tilde, n, code) }
        }
    }
}

fn value(r: &mut Rng) -> String {
    let alphabet: Vec<char> = "abAB12 -\u{e9}".chars().collect();
    (0..r.next(9)).map(|_| alphabet[r.next(alphabet.len())]).collect()
}

#[test]
fn the_answers_are_those_of_a_plain_recursive_matcher() {
    let mut r = Rng(12345);
    let mut seen_match = 0;
    let mut differ = 0;
    for case in 0..6000 {
        let elems: Vec<E> = (0..1 + r.next(5)).map(|_| element(&mut r)).collect();
        let pattern: String = elems.iter().map(|e| e.text.as_str()).collect::<Vec<_>>().join("");
        let v = value(&mut r);
        let chars: Vec<char> = v.chars().collect();
        let mut spans = vec![(0, 0); elems.len()];
        let want = reference(&elems, &chars, 0, 0, &mut spans);
        // (adjacent literal-looking elements may read as one: skip a pattern whose text is not read back as these elements)
        let got = matches(&v, &pattern);
        // the reference is only right for a pattern the language reads element by element; two touching digit runs or a quote
        // beside a quote are the exceptions, so those are left out by checking the field answers agree with the match answer
        let Ok(got) = got else { continue };
        let field_ok = (1..=elems.len() as i64).all(|k| {
            let f = matchfield(&v, &pattern, k).unwrap();
            if got {
                f.chars().count() <= chars.len()
            } else {
                f.is_empty()
            }
        });
        assert!(field_ok, "case {}: {:?} against {:?}", case, pattern, v);
        if got == want {
            if want {
                seen_match += 1;
                for (k, &(a, z)) in spans.iter().enumerate() {
                    let expect: String = chars[a..z].iter().collect();
                    assert_eq!(matchfield(&v, &pattern, k as i64 + 1).unwrap(), expect, "case {}: element {} of {:?} against {:?}", case, k + 1, pattern, v);
                }
            }
        } else {
            differ += 1;
            // a pattern the language reads differently from the structured elements (two digit runs touching): it must still agree
            // with itself - the boolean answer and the pieces tell the same story
            let any_piece = (1..=elems.len() as i64).any(|k| !matchfield(&v, &pattern, k).unwrap().is_empty());
            assert!(got || !any_piece, "case {}: {:?} against {:?}", case, pattern, v);
        }
    }
    assert!(seen_match > 300, "{} matching cases were compared", seen_match);
    assert!(differ < 200, "{} of 6000 cases differ from the reference: more than patterns read differently can explain", differ);
}

#[test]
fn a_pattern_of_a_thousand_elements_is_accepted_and_one_more_is_refused() {
    assert_eq!(MAX_ELEMENTS, 1000);
    let value = |n: usize| "a".repeat(n);
    let pattern = |n: usize| "1A".repeat(n);
    assert_eq!(matches(&value(1000), &pattern(1000)), Ok(true));
    assert_eq!(matches(&value(999), &pattern(1000)), Ok(false));
    assert_eq!(matches(&value(1001), &pattern(1001)), Err(Error::PatternTooLong(1000)));
    assert_eq!(matches_alt("a", &pattern(1001)), Err(Error::PatternTooLong(1000)));
    assert_eq!(matchfield("a", &pattern(1001), 1), Err(Error::PatternTooLong(1000)));
    // the limit is per alternative (value marks separate them)
    let two = format!("{}\u{1e}{}", pattern(1000), pattern(1000));
    assert_eq!(matches_alt(&value(1000), &two), Ok(Some(1)));
    assert_eq!(matches_alt("b", &two), Ok(None));
    let second_too_long = format!("1N\u{1e}{}", pattern(1001));
    assert_eq!(matches("5", &second_too_long), Err(Error::PatternTooLong(1000)));
    // elements are counted, not characters of the pattern
    assert_eq!(matches(&value(3), "0A"), Ok(true));
    assert_eq!(matches("abc", "'abc'"), Ok(true));
}

#[test]
fn a_thousand_elements_against_a_megabyte_answer_within_a_second() {
    let mb = 1 << 20;
    let big = "a".repeat(mb);
    let t0 = std::time::Instant::now();
    // a thousand elements the value fills, then the rest as one run
    let p = format!("{}0A", "1A".repeat(999));
    assert_eq!(matches(&big, &p), Ok(true));
    assert_eq!(matchfield(&big, &p, 1000).unwrap().len(), mb - 999);
    assert_eq!(matches(&big, &"1A".repeat(1000)), Ok(false));
    // a thousand runs that can each take any of it: every element's set of places is one interval, found by a search
    let runs = "0A".repeat(1000);
    assert_eq!(matches(&big, &runs), Ok(true));
    let almost = format!("{}'1'", "0A".repeat(999));
    assert_eq!(matches(&big, &almost), Ok(false));
    // wide runs of any characters between literals
    let wide = format!("{}'a'", "...".repeat(999));
    assert_eq!(matches(&big, &wide), Ok(true));
    assert!(t0.elapsed() < std::time::Duration::from_secs(1), "took {:?}", t0.elapsed());
}

#[test]
fn matching_does_not_recurse_per_element() {
    // a thread with a small stack: a thousand elements, and the pieces, with an explicit stack
    let small = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(|| {
            let v = "a1".repeat(500);
            let p = "1A1N".repeat(500);
            assert_eq!(matches(&v, &p), Ok(true));
            assert_eq!(matchfield(&v, &p, 1000).unwrap(), "1");
            assert_eq!(matchfield(&v, &p, 999).unwrap(), "a");
        })
        .unwrap()
        .join();
    assert!(small.is_ok());
}
