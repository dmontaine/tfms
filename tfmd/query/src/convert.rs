// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd query convert`: rewrites a sentence written before the interface step into the new words, and nothing else.  Every change is
//! one-for-one, so the converted sentence gives the rows the old one gave:
//!
//! | The old sentence | Becomes |
//! |---|---|
//! | `WITH` | `WHERE` |
//! | `a->b` | `a.b` |
//! | `SORT` | `LIST` |
//! | `BY.DSND k`, `BY.EXP k`, `BY.EXP.DSND k` | `BY k DESC`, `BY k EXPLODE`, `BY k EXPLODE DESC` |
//! | `PER.EXP k` | `PER k EXPLODE` |
//! | `BREAK-ON`, `DET-SUPP`, `ID-SUPP`, `SAMPLE n` | `BREAK ON`, `NO DETAIL`, `NO ID`, `LIMIT n` |
//! | `IN ("a", "b")` | `IN ["a", "b"]` |
//! | `REL->(c AND c)` | `any(x.c AND x.c for x in REL)` (the binding is the group's singular: `line` for `lines`, `x` when that clashes) |
//! | a bare list or group-column comparison | `ANY` in front |
//! | a bare group column `QTY` | `lines.QTY` |
//! | `IS MISSING` | `IS EMPTY` |
//!
//! A sentence already in the new words comes back byte for byte.  With a catalog (`convert_with`) the converter also finds the lists and
//! the group columns; without one it makes only the changes that need no catalog.

use crate::ast::*;
use crate::error::QueryError;
use crate::parse::{default_binding, parse_legacy, Edit};
use crate::resolve::{Params, Resolver};
use crate::OpenHost;
use catalog::State;
use std::rc::Rc;

/// The converted sentence and what was changed (one note per change, empty when nothing was).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversion {
    pub sentence: String,
    pub notes: Vec<String>,
}

/// Converts `src` with no catalog (an error when it is not a sentence).
pub fn convert(src: &str) -> Result<Conversion, QueryError> {
    convert_with(src, None)
}

fn note_of(src: &str, e: &Edit) -> String {
    let at = e.start + 1;
    if e.start == e.end {
        format!("at character {at}: added `{}`", e.with.trim())
    } else if e.with.is_empty() {
        format!("at character {at}: removed `{}`", &src[e.start..e.end])
    } else {
        format!("at character {at}: `{}` is now `{}`", &src[e.start..e.end], e.with)
    }
}

/// Converts `src`; with the catalog `st` the lists, the group columns and the names that would clash with a binding are known.
pub fn convert_with(src: &str, st: Option<&State>) -> Result<Conversion, QueryError> {
    let first = parse_legacy(src, None)?;
    // a sentence with no old word in it is in the new words already: it comes back byte for byte, whatever the catalog says
    let was_old = first.old;
    let mut legacy = first;
    let host = OpenHost;
    let params = Params::new();
    let mut extra_front: Vec<Edit> = Vec::new();
    let mut extra_back: Vec<Edit> = Vec::new();
    if let Some(st) = st {
        let res = Resolver::new(st, &host, &params, 0);
        res.legacy.set(true);
        if let Ok(base) = res.base_meta(&legacy.query.file) {
            // the binding of each rewritten group: the singular of its name, unless a name of the files in play is the same
            let file = legacy.query.file.clone();
            let binder = |scope: &[Path], rel: &Path| -> String {
                let want = default_binding(&rel.text());
                let mut taken: Vec<String> = Vec::new();
                if let Ok(b) = res.base_meta(&file) {
                    if let Ok(cur) = res.scope_meta(&b, scope) {
                        taken.extend(res.names_of(&cur));
                        if let Ok(t) = res.scope_meta(&cur, std::slice::from_ref(rel)) {
                            taken.extend(res.names_of(&t));
                        }
                    }
                }
                if taken.iter().any(|n| n.eq_ignore_ascii_case(&want)) || want.eq_ignore_ascii_case(&rel.text()) {
                    "x".to_string()
                } else {
                    want
                }
            };
            legacy = parse_legacy(src, Some(&binder))?;
            let mut plain: Vec<usize> = Vec::new();
            for n in &legacy.notes {
                let meta: Rc<catalog::FileMeta> = match res.scope_meta(&base, &n.scope) {
                    Ok(m) => m,
                    Err(_) => continue,
                };
                let before = res.rewrites.borrow().len();
                let resolved = res.path(&meta, &n.path);
                let rewrote = res.rewrites.borrow().len() > before;
                if resolved.is_err() {
                    continue;
                }
                if let Some((start, ne)) = n.plain_test {
                    if !ne && res.expr_many(&meta, &Expr::Path(n.path.clone())).unwrap_or(false) {
                        plain.push(start);
                    }
                }
                let _ = rewrote;
            }
            let mut seen: Vec<(usize, String)> = Vec::new();
            for (at, group) in res.rewrites.borrow().iter() {
                if seen.iter().any(|(a, g)| a == at && g == group) {
                    continue;
                }
                seen.push((*at, group.clone()));
                extra_back.push(Edit { start: *at, end: *at, with: format!("{}.", group) });
            }
            if !extra_back.is_empty() {
                legacy.old = true;
            }
            if legacy.old {
                plain.sort_unstable();
                plain.dedup();
                for start in plain {
                    extra_front.push(Edit { start, end: start, with: "ANY ".into() });
                }
            }
        }
    }
    // Without a catalog a bare name may be a group's column or a list: the sentence is converted as far as the words go, and each such name
    // says it needs the catalog (`--db NAME`), so a sentence the engine would refuse is never handed back in silence.
    if !was_old {
        extra_front.clear();
        extra_back.clear();
        legacy.edits.clear();
    }
    let mut needs: Vec<String> = Vec::new();
    if st.is_none() && legacy.old {
        let mut seen: Vec<String> = Vec::new();
        for n in &legacy.notes {
            let [step] = n.path.steps.as_slice() else { continue };
            if step.name.eq_ignore_ascii_case("ID") || seen.iter().any(|s| s.eq_ignore_ascii_case(&step.name)) {
                continue;
            }
            seen.push(step.name.clone());
            let what = if n.plain_test.is_some() { "a group's column, or a list compared with ANY" } else { "a group's column" };
            needs.push(format!("at character {}: {} may be {}: this needs --db NAME to be written out (the catalog says which)", step.at + 1, step.name, what));
        }
    }
    let mut edits: Vec<Edit> = Vec::new();
    edits.extend(extra_front);
    edits.extend(legacy.edits.clone());
    edits.extend(extra_back);
    if edits.is_empty() {
        return Ok(Conversion { sentence: src.to_string(), notes: Vec::new() });
    }
    let mut notes: Vec<String> = edits.iter().map(|e| note_of(src, e)).collect();
    notes.extend(needs);
    // Apply from the end so earlier offsets stay right; of edits at one place the later is applied first (so it ends up after).
    let mut order: Vec<usize> = (0..edits.len()).collect();
    order.sort_by_key(|i| std::cmp::Reverse((edits[*i].start, *i)));
    let mut out = src.to_string();
    for i in order {
        let e = &edits[i];
        out.replace_range(e.start..e.end, &e.with);
    }
    Ok(Conversion { sentence: out, notes })
}

/// A refusal of an old form at a typed command carries the converted sentence, ready to run: the same text `query convert` gives.
pub fn refusal(err: QueryError, src: &str, st: Option<&State>) -> QueryError {
    if !matches!(err.code, "query.removed_keyword" | "query.path" | "query.syntax") {
        return err;
    }
    match convert_with(src, st) {
        Ok(c) if c.sentence != src => {
            let mut e = err;
            e.message = format!("{} The same sentence in the new words: {}", e.message.trim_end_matches('.'), c.sentence);
            e.suggestions.push(c.sentence.clone());
            e.converted = Some(c.sentence);
            e
        }
        _ => err,
    }
}
