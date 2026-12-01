// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! MATCHES and MATCHFIELD: the pattern language of the BASIC `MATCHES` operator (design 7).
//!
//! Elements, written one after another: `nA` exactly n letters (Unicode letters), `nN` n digits
//! (ASCII), `nX` n characters of any kind; `0A`, `0N` take any number including none (as many as
//! possible, backing off), `0X` and `...` any number (as few as possible); `n-mA` between n and
//! m; `'lit'` or `"lit"` literal text; `~` before an element negates it; a digit sequence not
//! followed by A, N, X or `n-m` + code letter is literal text; any other single character is
//! itself.  A pattern may hold value marks: alternatives tried in order.  The whole string must
//! be consumed.  Characters are counted, the value has no length limit and NUL is an ordinary
//! character.  A pattern (each alternative) has at most [`MAX_ELEMENTS`] elements, refused with
//! `Error::PatternTooLong` (the BASIC run-time error `value.pattern_too_long`).
//!
//! How it matches (robust 2, T1): no recursion per element and no table of pattern x value.  Whether a
//! value matches is found by walking the elements one after another over the SET of positions the
//! value can have reached, kept as a few intervals (a run of letters or digits or any characters
//! reaches a whole interval at once), so the time is bounded by elements x value and the memory by
//! the value.  `MATCHFIELD` needs the pieces: it walks the elements with an explicit stack in the
//! order the language tries them (as many as possible, or as few) and remembers the (element,
//! position) pairs that failed, at most [`MAX_FAILED`] of them; a pattern and value that need more
//! are refused with `Error::InvalidArgument`.

use crate::error::{Error, Result};
use crate::VM;

/// The most elements of a MATCHES pattern (each alternative): the limits registry's "MATCHES pattern".
pub const MAX_ELEMENTS: usize = limits::MATCHES_ELEMENTS;

/// The most failed (element, position) pairs `matchfield` remembers.
const MAX_FAILED: usize = 4_000_000;

#[derive(Debug, Clone)]
enum Kind {
    Letter,
    Digit,
    Any,
    Lit(Vec<char>),
}

#[derive(Debug, Clone)]
struct Elem {
    kind: Kind,
    neg: bool,
    min: usize,
    max: Option<usize>,
    lazy: bool,
}

fn code_letter(c: char) -> Option<Kind> {
    match c.to_ascii_uppercase() {
        'A' => Some(Kind::Letter),
        'N' => Some(Kind::Digit),
        'X' => Some(Kind::Any),
        _ => None,
    }
}

fn parse_alt(p: &[char]) -> Result<Vec<Elem>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < p.len() {
        let mut neg = false;
        if p[i] == '~' {
            neg = true;
            i += 1;
            if i >= p.len() {
                return Err(Error::InvalidArgument("MATCHES pattern ends with ~".into()));
            }
        }
        let c = p[i];
        if c == '\'' || c == '"' {
            let Some(rel) = p[i + 1..].iter().position(|&x| x == c) else {
                return Err(Error::InvalidArgument("MATCHES pattern has an unterminated literal".into()));
            };
            let lit: Vec<char> = p[i + 1..i + 1 + rel].to_vec();
            out.push(Elem { kind: Kind::Lit(lit), neg, min: 1, max: Some(1), lazy: false });
            i += rel + 2;
        } else if c.is_ascii_digit() {
            let mut j = i;
            let mut n: usize = 0;
            while j < p.len() && p[j].is_ascii_digit() {
                n = n.saturating_mul(10).saturating_add(p[j] as usize - '0' as usize);
                j += 1;
            }
            // n-m + code letter
            if j < p.len() && p[j] == '-' {
                let mut k = j + 1;
                let mut m: usize = 0;
                let mut any = false;
                while k < p.len() && p[k].is_ascii_digit() {
                    m = m.saturating_mul(10).saturating_add(p[k] as usize - '0' as usize);
                    k += 1;
                    any = true;
                }
                if any && k < p.len() {
                    if let Some(kind) = code_letter(p[k]) {
                        let lazy = matches!(kind, Kind::Any);
                        out.push(Elem { kind, neg, min: n, max: Some(m.max(n)), lazy });
                        i = k + 1;
                        continue;
                    }
                }
            }
            if j < p.len() {
                if let Some(kind) = code_letter(p[j]) {
                    let lazy = matches!(kind, Kind::Any);
                    let (min, max) = if n == 0 { (0, None) } else { (n, Some(n)) };
                    out.push(Elem { kind, neg, min, max, lazy: lazy && n == 0 });
                    i = j + 1;
                    continue;
                }
            }
            out.push(Elem { kind: Kind::Lit(p[i..j].to_vec()), neg, min: 1, max: Some(1), lazy: false });
            i = j;
        } else if c == '.' && p[i..].starts_with(&['.', '.', '.']) {
            out.push(Elem { kind: Kind::Any, neg, min: 0, max: None, lazy: true });
            i += 3;
        } else {
            out.push(Elem { kind: Kind::Lit(vec![c]), neg, min: 1, max: Some(1), lazy: false });
            i += 1;
        }
    }
    Ok(out)
}

fn class_ok(kind: &Kind, c: char) -> bool {
    match kind {
        Kind::Letter => c.is_alphabetic(),
        Kind::Digit => c.is_ascii_digit(),
        Kind::Any => true,
        Kind::Lit(_) => false,
    }
}

/// A set of positions of the value, as sorted, disjoint, inclusive intervals.
type Reach = Vec<(usize, usize)>;

fn push_interval(out: &mut Reach, lo: usize, hi: usize) {
    if let Some(last) = out.last_mut() {
        if lo <= last.1.saturating_add(1) {
            last.1 = last.1.max(hi);
            return;
        }
    }
    out.push((lo, hi));
}

/// The runs of the value (half-open, sorted) whose characters a kind of element accepts: made once per kind, so that where a run
/// ends is found by a search, not by a walk over the characters, element after element.
type Blocks = Vec<(usize, usize)>;

fn blocks_of(kind: &Kind, neg: bool, text: &[char]) -> Blocks {
    let mut out: Blocks = Vec::new();
    let mut start: Option<usize> = None;
    for (i, &c) in text.iter().enumerate() {
        if class_ok(kind, c) != neg {
            start.get_or_insert(i);
        } else if let Some(s) = start.take() {
            out.push((s, i));
        }
    }
    if let Some(s) = start {
        out.push((s, text.len()));
    }
    out
}

/// Where the run that holds position `p` ends: `p` itself when the character there is not accepted (or there is none).
fn block_end(blocks: &Blocks, p: usize) -> usize {
    let i = blocks.partition_point(|&(_, e)| e <= p);
    match blocks.get(i) {
        Some(&(s, e)) if s <= p => e,
        _ => p,
    }
}

/// The positions reached after element `e` from the positions in `layer`.
fn step(e: &Elem, text: &[char], layer: &Reach, cache: &mut std::collections::HashMap<(u8, bool), Blocks>) -> Reach {
    let n = text.len();
    let mut out: Reach = Vec::new();
    match &e.kind {
        Kind::Lit(lit) => {
            let l = lit.len();
            for &(a, b) in layer {
                let mut p = a;
                while p <= b && p + l <= n {
                    let equal = text[p..p + l] == lit[..];
                    if equal != e.neg {
                        push_interval(&mut out, p + l, p + l);
                    }
                    p += 1;
                }
            }
        }
        kind => {
            let max = e.max.unwrap_or(usize::MAX);
            let blocks = cache.entry((kind_tag(kind), e.neg)).or_insert_with(|| blocks_of(kind, e.neg, text));
            for &(a, b) in layer {
                let mut p = a;
                while p <= b && p <= n {
                    // `end`: the first position from `p` whose character is not acceptable (or the end of the value)
                    let end = block_end(blocks, p);
                    // starts s in [p, end] with s + min <= end reach [s + min, min(end, s + max)]; together one interval
                    if end >= p.saturating_add(e.min) {
                        let s_end = b.min(end).min(end - e.min);
                        let lo = p + e.min;
                        let hi = end.min(s_end.saturating_add(max));
                        if lo <= hi {
                            push_interval(&mut out, lo, hi);
                        }
                    }
                    p = end + 1;
                }
            }
        }
    }
    out
}

/// Does the whole value match this alternative?
fn matches_alt_one(elems: &[Elem], text: &[char]) -> bool {
    let mut layer: Reach = vec![(0, 0)];
    let mut cache = std::collections::HashMap::new();
    for e in elems {
        layer = step(e, text, &layer, &mut cache);
        if layer.is_empty() {
            return false;
        }
    }
    layer.iter().any(|&(lo, hi)| lo <= text.len() && text.len() <= hi)
}

/// One element at one position, being tried: its candidates are the lengths `lo..=hi` of what it takes, in the order the language
/// tries them (the fewest first for a lazy element, the most first for the others).
struct Frame {
    ei: usize,
    pos: usize,
    lo: usize,
    count: usize,
    next: usize,
    lazy: bool,
}

fn kind_tag(kind: &Kind) -> u8 {
    match kind {
        Kind::Letter => 0,
        Kind::Digit => 1,
        _ => 2,
    }
}

fn frame(e: &Elem, ei: usize, text: &[char], pos: usize, cache: &std::collections::HashMap<(u8, bool), Blocks>) -> Frame {
    match &e.kind {
        Kind::Lit(lit) => {
            let l = lit.len();
            let fits = pos + l <= text.len();
            let equal = fits && text[pos..pos + l] == lit[..];
            let ok = if e.neg { fits && !equal } else { equal };
            Frame { ei, pos, lo: l, count: usize::from(ok), next: 0, lazy: true }
        }
        kind => {
            let limit = e.max.unwrap_or(usize::MAX);
            // the longest run of acceptable characters from `pos`, found in the value's runs
            let run = cache.get(&(kind_tag(kind), e.neg)).map_or(0, |b| block_end(b, pos) - pos).min(limit);
            let count = if run < e.min { 0 } else { run - e.min + 1 };
            Frame { ei, pos, lo: e.min, count, next: 0, lazy: e.lazy }
        }
    }
}

/// The pieces the first way of matching takes (the order the language tries), with an explicit stack: no recursion per element.
fn run_alt(elems: &[Elem], text: &[char]) -> Result<Option<Vec<(usize, usize)>>> {
    let n = text.len();
    if elems.is_empty() {
        return Ok((n == 0).then(Vec::new));
    }
    let mut spans = vec![(0usize, 0usize); elems.len()];
    let mut failed: std::collections::HashSet<u64> = std::collections::HashSet::new();
    let key = |ei: usize, pos: usize| (ei as u64) * (n as u64 + 1) + pos as u64;
    let mut cache: std::collections::HashMap<(u8, bool), Blocks> = std::collections::HashMap::new();
    for e in elems {
        if !matches!(e.kind, Kind::Lit(_)) {
            cache.entry((kind_tag(&e.kind), e.neg)).or_insert_with(|| blocks_of(&e.kind, e.neg, text));
        }
    }
    let mut stack: Vec<Frame> = vec![frame(&elems[0], 0, text, 0, &cache)];
    while let Some(f) = stack.last_mut() {
        if f.next >= f.count {
            let k = key(f.ei, f.pos);
            stack.pop();
            failed.insert(k);
            if failed.len() > MAX_FAILED {
                return Err(Error::InvalidArgument("the MATCHES pattern and the value need more room than is allowed: shorten either".into()));
            }
            continue;
        }
        let take = if f.lazy { f.lo + f.next } else { f.lo + f.count - 1 - f.next };
        f.next += 1;
        let (ei, from) = (f.ei, f.pos);
        spans[ei] = (from, from + take);
        let (nei, np) = (ei + 1, from + take);
        if nei == elems.len() {
            if np == n {
                return Ok(Some(spans));
            }
            continue;
        }
        if failed.contains(&key(nei, np)) {
            continue;
        }
        stack.push(frame(&elems[nei], nei, text, np, &cache));
    }
    Ok(None)
}

fn alternatives(pattern: &str) -> Result<Vec<Vec<Elem>>> {
    pattern
        .split(VM as char)
        .map(|a| {
            let elems = parse_alt(&a.chars().collect::<Vec<_>>())?;
            if elems.len() > MAX_ELEMENTS {
                return Err(Error::PatternTooLong(MAX_ELEMENTS));
            }
            Ok(elems)
        })
        .collect()
}

/// `s MATCHES pattern`: the number (1-based) of the alternative that matched, or None.
pub fn matches_alt(s: &str, pattern: &str) -> Result<Option<usize>> {
    let text: Vec<char> = s.chars().collect();
    for (i, alt) in alternatives(pattern)?.iter().enumerate() {
        if matches_alt_one(alt, &text) {
            return Ok(Some(i + 1));
        }
    }
    Ok(None)
}

/// `s MATCHES pattern` as a truth value.
pub fn matches(s: &str, pattern: &str) -> Result<bool> {
    Ok(matches_alt(s, pattern)?.is_some())
}

/// `MATCHFIELD(s, pattern, k)`: the part of `s` matched by the k-th element (k below 1 is 1);
/// the null string when `s` does not match.
pub fn matchfield(s: &str, pattern: &str, k: i64) -> Result<String> {
    let text: Vec<char> = s.chars().collect();
    let k = k.max(1) as usize - 1;
    for alt in alternatives(pattern)? {
        // an alternative that does not match at all is known without the walk that finds the pieces
        if !matches_alt_one(&alt, &text) {
            continue;
        }
        if let Some(spans) = run_alt(&alt, &text)? {
            return Ok(match spans.get(k) {
                Some(&(a, z)) => text[a..z].iter().collect(),
                None => String::new(),
            });
        }
    }
    Ok(String::new())
}
