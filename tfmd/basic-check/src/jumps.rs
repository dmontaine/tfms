// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! GOTO, GOSUB and statement labels are removed (batch 2a, section 1).  This finds every one of them and,
//! where a labelled block is a subroutine in all but name (reached only by GOSUB, left only by RETURN, never
//! run into from the code above it), attaches the rewrite: the label becomes `LOCAL SUBROUTINE name`, the
//! block gets its `END`, and every `GOSUB name` becomes `CALL name`.  Everything else is reported with the
//! reason and left alone.

use crate::analysis::Analysis;
use crate::checks::mk;
use crate::diag::{Diagnostic, Edit, Fix};
use crate::SourceInfo;
use basic_syntax::codes::Severity;
use basic_syntax::tables::{self, FUNCTIONS};
use basic_syntax::walk::walk_stmts;
use basic_syntax::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Goto,
    Gosub,
    OnGosub,
    GosubCall,
    CallLabel,
}

struct Site<'a> {
    stmt: &'a Stmt,
    kind: Kind,
    /// The labels it names, with where each is written.
    labels: Vec<(String, Span)>,
}

/// Indentation of the line holding `pos`, and whether `pos` is the first thing on it.
pub fn line_indent(src: &str, pos: usize) -> (String, bool) {
    let ls = src[..pos.min(src.len())].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let before = &src[ls..pos.min(src.len())];
    let indent: String = before.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    (indent, before.trim().is_empty())
}

/// Offset of the end of the line holding `pos` (before its newline).
/// The length in bytes of the statement word at `pos`: `gosub`, or `go sub` as two words with the white space between them.
pub fn gosub_word_len(src: &str, pos: usize) -> usize {
    let rest = src.get(pos..).unwrap_or("");
    let is_word = |s: &str, w: &str| s.len() >= w.len() && s.is_char_boundary(w.len()) && s[..w.len()].eq_ignore_ascii_case(w);
    if is_word(rest, "gosub") {
        return 5;
    }
    if is_word(rest, "go") {
        let after = &rest[2..];
        let gap = after.len() - after.trim_start_matches([' ', '\t']).len();
        if is_word(&after[gap..], "sub") {
            return 2 + gap + 3;
        }
    }
    5
}

pub fn line_end(src: &str, pos: usize) -> usize {
    src[pos.min(src.len())..].find('\n').map(|i| pos + i).unwrap_or(src.len())
}

fn label_of(e: &Expr) -> Option<(String, Span)> {
    match e {
        Expr::Name(n, s) | Expr::Num(n, s) => Some((n.clone(), *s)),
        _ => None,
    }
}

fn sites<'a>(program: &'a Program) -> Vec<Site<'a>> {
    let mut out = Vec::new();
    walk_stmts(&program.body, &mut |s| {
        let StmtKind::Generic { verb, items, .. } = &s.kind else { return };
        match verb.as_str() {
            "goto" => {
                let labels: Vec<_> = items.iter().filter_map(|i| if let Item::Expr(e) = i { label_of(e) } else { None }).collect();
                out.push(Site { stmt: s, kind: Kind::Goto, labels });
            }
            "gosub" => match items.first() {
                Some(Item::Expr(Expr::Call(..))) => out.push(Site { stmt: s, kind: Kind::GosubCall, labels: vec![] }),
                _ => {
                    let labels: Vec<_> = items.iter().filter_map(|i| if let Item::Expr(e) = i { label_of(e) } else { None }).collect();
                    out.push(Site { stmt: s, kind: Kind::Gosub, labels });
                }
            },
            "on" => {
                let kw = items.iter().position(|i| matches!(i, Item::Kw(k) if k == "goto" || k == "gosub"));
                if let Some(k) = kw {
                    let gosub = matches!(&items[k], Item::Kw(w) if w == "gosub");
                    let labels: Vec<_> = items[k + 1..].iter().filter_map(|i| if let Item::Expr(e) = i { label_of(e) } else { None }).collect();
                    out.push(Site { stmt: s, kind: if gosub { Kind::OnGosub } else { Kind::Goto }, labels });
                }
            }
            "return" => {
                if let Some(k) = items.iter().position(|i| matches!(i, Item::Kw(k) if k == "to")) {
                    let labels: Vec<_> = items[k + 1..].iter().filter_map(|i| if let Item::Expr(e) = i { label_of(e) } else { None }).collect();
                    out.push(Site { stmt: s, kind: Kind::Goto, labels });
                }
            }
            "inputtrap" => {
                let labels: Vec<_> = items.iter().filter_map(|i| if let Item::Expr(e) = i { label_of(e) } else { None }).collect();
                out.push(Site { stmt: s, kind: Kind::Goto, labels });
            }
            "call" => {
                if let Some(Item::Expr(Expr::Name(n, sp))) = items.first() {
                    out.push(Site { stmt: s, kind: Kind::CallLabel, labels: vec![(n.clone(), *sp)] });
                }
            }
            _ => {}
        }
    });
    out
}

fn is_terminator(s: &Stmt) -> bool {
    match &s.kind {
        StmtKind::Generic { verb, items, clauses } => {
            clauses.is_empty() && matches!(verb.as_str(), "stop" | "end" | "abort" | "quit" | "chain" | "goto" | "return") && !(verb == "return" && items.iter().any(|i| matches!(i, Item::Kw(k) if k == "to")) && false)
        }
        _ => false,
    }
}

/// A statement that always leaves by RETURN: a plain `return`, or an `if` with an `else` whose every branch ends in one.
fn always_returns(s: &Stmt) -> bool {
    match &s.kind {
        StmtKind::Generic { verb, items, clauses } if verb == "return" => clauses.is_empty() && !items.iter().any(|i| matches!(i, Item::Kw(k) if k == "to")),
        StmtKind::Generic { verb, clauses, .. } if verb == "if" => {
            clauses.iter().any(|c| c.kind == ClauseKind::Else)
                && clauses.iter().all(|c| c.body.iter().rev().find(|x| !matches!(x.kind, StmtKind::Comment { .. })).is_some_and(always_returns))
        }
        _ => false,
    }
}

/// The last statement of an exit block that starts after the label at `body[i]` (CS9): the first plain `stop`, `end` or `chain` of the
/// main program, reached with no jump, return or other label or declaration before it (a nested `return` or `end` makes it no exit block).
fn exit_block_end(body: &[Stmt], i: usize) -> Option<usize> {
    let mut last = None;
    for (k, s) in body.iter().enumerate().skip(i + 1) {
        match &s.kind {
            StmtKind::Label(_) | StmtKind::Routine { .. } | StmtKind::Header { .. } | StmtKind::Directive { .. } | StmtKind::Common { .. } => return None,
            StmtKind::Generic { verb, clauses, .. } if matches!(verb.as_str(), "stop" | "end" | "chain") && clauses.is_empty() => {
                last = Some(k);
                break;
            }
            StmtKind::Generic { verb, .. } if matches!(verb.as_str(), "return" | "goto" | "on") => return None,
            _ => {}
        }
    }
    let j = last?;
    // a `return` or an `end` inside the block (in an `if`, a loop) is another way out
    let mut other_way = false;
    walk_stmts(&body[i + 1..j], &mut |s| {
        if let StmtKind::Generic { verb, .. } = &s.kind {
            if matches!(verb.as_str(), "return" | "end") {
                other_way = true;
            }
        }
    });
    if other_way {
        None
    } else {
        Some(j)
    }
}

/// The routine name a label becomes: the label itself when nothing else uses the word, else `sub.label`.
fn routine_name(label: &str, a: &Analysis) -> String {
    let numeric = label.chars().all(|c| c.is_ascii_digit());
    let taken = a.assigned.contains_key(label)
        || a.declared.contains(label)
        || a.equates.contains_key(label)
        || a.functions.contains(label)
        || a.matrices.contains(label)
        || FUNCTIONS.contains(&label)
        || crate::routines::is_builtin_name(label)
        || a.stmt_assigned.contains(label)
        || a.consts.contains(label)
        || tables::verb(label).is_some()
        || tables::RESERVED.contains(&label)
        || tables::OPERATOR_WORDS.contains(&label);
    if numeric || taken {
        format!("sub.{}", label)
    } else {
        label.to_string()
    }
}

pub fn check(info: &SourceInfo, program: &Program, a: &Analysis) -> Vec<Diagnostic> {
    let file = info.file;
    let src = info.src;
    let body = &program.body;
    let all_sites = sites(program);
    let mut out: Vec<Diagnostic> = Vec::new();

    // every label statement, and which are directly in the main program
    let mut all_labels: Vec<(&Stmt, String)> = Vec::new();
    walk_stmts(body, &mut |s| {
        if let StmtKind::Label(n) = &s.kind {
            all_labels.push((s, n.clone()));
        }
    });
    let mut top_idx: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, s) in body.iter().enumerate() {
        if let StmtKind::Label(n) = &s.kind {
            top_idx.entry(n.clone()).or_default().push(i);
        }
    }

    // where the labels that are not directly in the main program are (so a report says where the label is, never that it is not there)
    let mut elsewhere: BTreeMap<String, String> = BTreeMap::new();
    for s in body.iter() {
        let place = match &s.kind {
            StmtKind::Label(_) => continue,
            StmtKind::Routine { name, kind, .. } if !name.is_empty() => format!("the {} {}", kind, name.to_uppercase()),
            _ => "a nested block (an IF, FOR, LOOP or CASE)".to_string(),
        };
        let mut inner: Vec<String> = Vec::new();
        walk_stmts(std::slice::from_ref(s), &mut |x| {
            if let StmtKind::Label(n) = &x.kind {
                inner.push(n.clone());
            }
        });
        for n in inner {
            elsewhere.entry(n).or_insert_with(|| place.clone());
        }
    }
    let why_elsewhere = |n: &str, place: &str| -> String {
        format!(
            "the label {} is inside {}: a block entered by GOSUB there shares that routine's variables, so it is not made a routine mechanically - write it as its own subroutine, passing the variables it uses (byref the ones it changes), or as an `if` / `loop`",
            n.to_uppercase(),
            place
        )
    };

    // sites that name each label
    let refs_of = |name: &str| -> Vec<&Site> { all_sites.iter().filter(|s| s.labels.iter().any(|(n, _)| n == name)).collect() };

    // the verdict on each top-level label: Ok(index of the closing RETURN) or the reason it stays
    let mut verdict: BTreeMap<String, Result<usize, String>> = BTreeMap::new();
    let falls: std::cell::RefCell<BTreeSet<String>> = std::cell::RefCell::new(BTreeSet::new());
    // the labels that are exit blocks (reached by GOTO, never left): made subroutines that stop
    let exits: std::cell::RefCell<BTreeSet<String>> = std::cell::RefCell::new(BTreeSet::new());
    for (name, idxs) in &top_idx {
        let refs = refs_of(name);
        let r: Result<usize, String> = (|| {
            if idxs.len() > 1 {
                return Err(format!("the label {} is defined more than once", name.to_uppercase()));
            }
            let i = idxs[0];
            if refs.is_empty() {
                return Err("unreferenced".into());
            }
            // an exit block (CS9): reached only by plain GOTOs (and by falling into it), it ends on every path in STOP / END / CHAIN, and
            // nothing jumps into its middle: it is a subroutine that never returns
            let exit_end = if refs.iter().all(|s| s.kind == Kind::Goto && s.labels.len() == 1 && matches!(&s.stmt.kind, StmtKind::Generic { verb, .. } if verb == "goto")) {
                exit_block_end(body, i)
            } else {
                None
            };
            if exit_end.is_none() {
                if let Some(g) = refs.iter().find(|s| s.kind == Kind::Goto) {
                    return Err(format!("the label {} is also reached by a GOTO (line {})", name.to_uppercase(), g.stmt.span.line));
                }
            }
            // the block runs to the first plain RETURN of the main program after the label
            let mut j = exit_end;
            if exit_end.is_some() {
                exits.borrow_mut().insert(name.clone());
            }
            // (a block whose last statement is an `if` / `else` that returns on both sides has no RETURN of its own at the end of the
            // block: it ends where that statement does, up to the next label or declaration)
            let ends_returning = |lo: usize, hi: usize| -> Option<usize> {
                let idx = (lo..hi).rev().find(|x| !matches!(body[*x].kind, StmtKind::Comment { .. }))?;
                always_returns(&body[idx]).then_some(idx)
            };
            for (k, s) in body.iter().enumerate().skip(if exit_end.is_some() { body.len() } else { i + 1 }) {
                match &s.kind {
                    StmtKind::Label(_) | StmtKind::Routine { .. } | StmtKind::Header { .. } | StmtKind::Directive { .. } | StmtKind::Common { .. } => {
                        if let Some(idx) = ends_returning(i + 1, k) {
                            j = Some(idx);
                            break;
                        }
                        return Err(format!("the block of {} runs into another label or declaration before a RETURN (line {})", name.to_uppercase(), s.span.line));
                    }
                    StmtKind::Generic { verb, items, clauses } if verb == "return" && clauses.is_empty() && items.is_empty() => {
                        j = Some(k);
                        break;
                    }
                    StmtKind::Generic { verb, .. } if verb == "end" => {
                        return Err(format!("the block of {} ends in END, not RETURN", name.to_uppercase()));
                    }
                    _ => {}
                }
            }
            if j.is_none() {
                j = ends_returning(i + 1, body.len());
            }
            let Some(j) = j else { return Err(format!("the block of {} never reaches a RETURN", name.to_uppercase())) };
            // the code above must not run on into the label
            // (a block the code above runs on into is entered by falling through as well as by GOSUB: the fall-through is written as
            // `call` and `return` before the block - a RETURN with no GOSUB to answer ended the program, and still does)
            let prev = body[..i].iter().rev().find(|s| !matches!(s.kind, StmtKind::Comment { .. }));
            match prev {
                None => {
                    falls.borrow_mut().insert(name.clone());
                }
                Some(p) if !is_terminator(p) && !always_returns(p) => {
                    falls.borrow_mut().insert(name.clone());
                }
                _ => {}
            }
            // nothing jumps into or out of the block
            let (lo, hi) = (body[i].span.end, body[j].span.end);
            if let Some(g) = all_sites.iter().find(|s| s.kind == Kind::Goto && s.stmt.span.start >= lo && s.stmt.span.start < hi) {
                return Err(format!("a GOTO inside the block of {} (line {}) jumps out of it", name.to_uppercase(), g.stmt.span.line));
            }
            Ok(j)
        })();
        verdict.insert(name.clone(), r);
    }

    // a block that GOSUBs a block which cannot be made a routine cannot be made one either (its CALL would name nothing): the reason
    // says which block it is and why that one stays, so a person has one place to decide (found again until nothing changes)
    loop {
        let mut changed = false;
        let names: Vec<String> = verdict.keys().cloned().collect();
        for m in names {
            let Ok(j) = verdict[&m] else { continue };
            let i = top_idx[&m][0];
            let (lo, hi) = (body[i].span.end, body[j].span.end);
            let bad = all_sites.iter().filter(|s| s.kind == Kind::Gosub && s.stmt.span.start >= lo && s.stmt.span.start < hi).find_map(|s| {
                let (n, _) = s.labels.first()?;
                match verdict.get(n) {
                    Some(Err(e)) if e != "unreferenced" => Some((n.clone(), e.clone())),
                    _ => None,
                }
            });
            if let Some((n, e)) = bad {
                verdict.insert(m.clone(), Err(format!("the block of {} calls the block of {} with GOSUB, and that one stays: {}", m.to_uppercase(), n.to_uppercase(), e)));
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    // labels that share an ON ... GOSUB are converted together or not at all
    let mut comp: BTreeMap<String, String> = top_idx.keys().map(|n| (n.clone(), n.clone())).collect();
    fn root(comp: &BTreeMap<String, String>, n: &str) -> String {
        let mut cur = n.to_string();
        while let Some(p) = comp.get(&cur) {
            if *p == cur {
                break;
            }
            cur = p.clone();
        }
        cur
    }
    for s in &all_sites {
        if s.kind == Kind::OnGosub {
            let known: Vec<&str> = s.labels.iter().map(|(n, _)| n.as_str()).filter(|n| top_idx.contains_key(*n)).collect();
            for w in known.windows(2) {
                let (x, y) = (root(&comp, w[0]), root(&comp, w[1]));
                if x != y {
                    comp.insert(y, x);
                }
            }
        }
    }
    let mut comp_members: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for n in top_idx.keys() {
        comp_members.entry(root(&comp, n)).or_default().push(n.clone());
    }
    // a component converts when every member does; an ON ... GOSUB naming a label that is not defined here blocks it
    let mut blocked: BTreeMap<String, String> = BTreeMap::new();
    for (r, members) in &comp_members {
        let mut why: Option<String> = None;
        for m in members {
            match &verdict[m] {
                Ok(_) => {}
                Err(e) if e == "unreferenced" => {}
                Err(e) => {
                    why = Some(if members.len() > 1 { format!("{} (it shares an ON ... GOSUB with {})", e, members.join(", ").to_uppercase()) } else { e.clone() });
                    break;
                }
            }
        }
        for s in &all_sites {
            if s.kind == Kind::OnGosub && s.labels.iter().any(|(n, _)| root(&comp, n) == *r) {
                if let Some((n, _)) = s.labels.iter().find(|(n, _)| !top_idx.contains_key(n)) {
                    why = Some(format!("the ON ... GOSUB names {}, which is not a label of the main program", n.to_uppercase()));
                }
                let on_first = line_indent(src, s.stmt.span.start).1;
                if !on_first {
                    why = Some("the ON ... GOSUB shares its line with other statements".into());
                }
            }
        }
        if let Some(w) = why {
            blocked.insert(r.clone(), w);
        }
    }
    // a GOSUB of something that is not a main-program label
    let bad_site = |s: &Site| -> Option<String> {
        match s.kind {
            Kind::Gosub => {
                let (n, _) = s.labels.first()?;
                if !top_idx.contains_key(n) {
                    return Some(match elsewhere.get(n) {
                        Some(place) => why_elsewhere(n, place),
                        None if a.functions.contains(n.as_str()) || body.iter().any(|x| matches!(&x.kind, StmtKind::Routine { name, .. } if name == n)) => {
                            format!("{} is a routine, not a labelled block: write `call {}` (a GOSUB to a routine has no meaning in the current language)", n.to_uppercase(), n)
                        }
                        None => format!("the label {} is not defined anywhere in the program: write the block, or remove the GOSUB", n.to_uppercase()),
                    });
                }
                None
            }
            _ => None,
        }
    };

    // the fix of each component
    let mut fixes: BTreeMap<String, Fix> = BTreeMap::new();
    for (r, members) in &comp_members {
        if blocked.contains_key(r) {
            continue;
        }
        let live: Vec<&String> = members.iter().filter(|m| verdict[*m].is_ok()).collect();
        if live.is_empty() {
            continue;
        }
        let names: BTreeMap<&str, String> = live.iter().map(|m| (m.as_str(), routine_name(m, a))).collect();
        let mut edits: Vec<Edit> = Vec::new();
        for m in &live {
            let Ok(j) = verdict[*m] else { continue };
            let i = top_idx[*m][0];
            let ls = &body[i];
            let is_exit = exits.borrow().contains(m.as_str());
            // a label with statements on its own line (`lbl: x = 1`): the routine's body starts on the next line, so the `shared` line
            // the next pass writes after the header cannot land after a `return` of this line
            let rest_start = ls.span.end;
            let rest = &src[rest_start.min(src.len())..line_end(src, rest_start)];
            let (end_at, tail) = if rest.trim().is_empty() {
                (ls.span.end, String::new())
            } else {
                let (ind, _) = line_indent(src, ls.span.start);
                (rest_start + (rest.len() - rest.trim_start().len()), format!("\n{}   ", ind))
            };
            if falls.borrow().contains(m.as_str()) {
                let (ind, _) = line_indent(src, ls.span.start);
                let at = src[..ls.span.start].rfind('\n').map(|k| k + 1).unwrap_or(0);
                // (the label may stand after other text on its line: then the insertion goes right before it)
                let at = if src[at..ls.span.start].trim().is_empty() { at } else { ls.span.start };
                // (an exit block never returns: the fall-through is a plain call)
                let text = if is_exit { format!("{}call {}\n\n", ind, names[m.as_str()]) } else { format!("{}call {}\n{}return\n\n", ind, names[m.as_str()], ind) };
                edits.push(Edit { start: at, end: at, replacement: text });
            }
            edits.push(Edit { start: ls.span.start, end: end_at, replacement: format!("local subroutine {}{}", names[m.as_str()], tail) });
            let at = line_end(src, body[j].span.end);
            let (ind, _) = line_indent(src, ls.span.start);
            edits.push(Edit { start: at, end: at, replacement: format!("\n{}end subroutine", ind) });
            // an exit block that runs to the program's END: the routine ends in `stop` (a routine is not closed by `end`)
            if is_exit && matches!(&body[j].kind, StmtKind::Generic { verb, .. } if verb == "end") {
                edits.push(Edit { start: body[j].span.start, end: body[j].span.end, replacement: "stop".into() });
            }
            for s in refs_of(m) {
                match s.kind {
                    Kind::Goto if is_exit => {
                        edits.push(Edit { start: s.stmt.span.start, end: s.stmt.span.end, replacement: format!("call {}", names[m.as_str()]) });
                    }
                    Kind::Gosub => {
                        edits.push(Edit { start: s.stmt.span.start, end: s.stmt.span.end, replacement: format!("call {}", names[m.as_str()]) });
                    }
                    Kind::CallLabel if names[m.as_str()] != **m => {
                        let (_, sp) = &s.labels[0];
                        edits.push(Edit { start: sp.start, end: sp.end, replacement: names[m.as_str()].clone() });
                    }
                    _ => {}
                }
            }
        }
        // each ON ... GOSUB naming this component, once
        let mut done: BTreeSet<usize> = BTreeSet::new();
        for s in &all_sites {
            if s.kind != Kind::OnGosub || !s.labels.iter().any(|(n, _)| root(&comp, n) == *r) || !done.insert(s.stmt.span.start) {
                continue;
            }
            let StmtKind::Generic { items, clauses, .. } = &s.stmt.kind else { continue };
            let Some(sel) = items.iter().find_map(|i| if let Item::Expr(e) = i { Some(e) } else { None }) else { continue };
            let sel_text = &src[sel.span().start..sel.span().end];
            let (ind, _) = line_indent(src, s.stmt.span.start);
            let calls: Vec<String> = s.labels.iter().map(|(n, _)| names.get(n.as_str()).cloned().unwrap_or_else(|| n.clone())).collect();
            let else_clause = clauses.iter().find(|c| c.kind == ClauseKind::Else);
            let text = if calls.len() == 1 && else_clause.is_none() {
                format!("call {}", calls[0])
            } else {
                let mut t = format!("begin case {}", sel_text);
                let n = calls.len();
                for (k, c) in calls.iter().enumerate() {
                    let test = if else_clause.is_some() || n == 1 {
                        format!("{}", k + 1)
                    } else if k == 0 {
                        "is <= 1".to_string()
                    } else if k == n - 1 {
                        format!("is >= {}", n)
                    } else {
                        format!("{}", k + 1)
                    };
                    t.push_str(&format!("\n{}   case {}\n{}      call {}", ind, test, ind, c));
                }
                if let Some(ec) = else_clause {
                    t.push_str(&format!("\n{}   case else", ind));
                    if let (Some(f), Some(l)) = (ec.body.first(), ec.body.last()) {
                        let body_text = src[f.span.start..l.span.end].trim_end();
                        t.push_str(&format!("\n{}      {}", ind, body_text));
                    }
                }
                t.push_str(&format!("\n{}end case", ind));
                t
            };
            edits.push(Edit { start: s.stmt.span.start, end: s.stmt.span.end, replacement: text });
        }
        let names_list: Vec<String> = live.iter().map(|m| names[m.as_str()].clone()).collect();
        fixes.insert(
            r.clone(),
            Fix {
                description: format!("make {} a LOCAL SUBROUTINE and CALL it (the block is only ever GOSUBed and ends in RETURN)", names_list.join(", ")),
                edits: edits.into(),
            },
        );
    }

    // ---- diagnostics
    for s in &all_sites {
        let sp = s.stmt.span;
        match s.kind {
            Kind::Goto => {
                let mut d = mk(
                    file,
                    sp,
                    "B0174",
                    Severity::Error,
                    "GOTO (and ON ... GOTO, RETURN TO, an input trap that names a label) is removed: put the code in a LOCAL SUBROUTINE and CALL it, or use LOOP ... REPEAT with EXIT and CONTINUE for a loop; `wmv basic convert` lists it for a person to change",
                );
                d.fix_declined = Some("a jump needs a person: it is a loop, an exit or a state machine, and the converter cannot tell which".into());
                // a plain GOTO to an exit block: the block became a subroutine that stops, the jump is a call of it
                if let Some((n, _)) = s.labels.first() {
                    if s.labels.len() == 1 && exits.borrow().contains(n) && matches!(verdict.get(n), Some(Ok(_))) {
                        let r = root(&comp, n);
                        if let (None, Some(f)) = (blocked.get(&r), fixes.get(&r)) {
                            d.fix = Some(f.clone());
                            d.fix_declined = None;
                        }
                    }
                }
                out.push(d);
            }
            Kind::Gosub | Kind::OnGosub => {
                let mut d = mk(file, sp, "B0175", Severity::Error, "GOSUB is removed: make the labelled block a LOCAL SUBROUTINE and CALL it; `wmv basic convert` rewrites a block that is only entered by GOSUB and left by RETURN");
                let key = s.labels.iter().find_map(|(n, _)| top_idx.contains_key(n).then(|| root(&comp, n)));
                match (&key, bad_site(s)) {
                    (_, Some(why)) => d.fix_declined = Some(why),
                    (Some(k), None) => match (blocked.get(k), fixes.get(k)) {
                        (Some(why), _) => d.fix_declined = Some(why.clone()),
                        (None, Some(f)) => d.fix = Some(f.clone()),
                        (None, None) => d.fix_declined = Some("the labelled block cannot be found".into()),
                    },
                    (None, None) => d.fix_declined = Some("the label is not in the main program".into()),
                }
                out.push(d);
            }
            Kind::GosubCall => {
                let mut d = mk(file, sp, "B0175", Severity::Error, "GOSUB is removed: CALL the LOCAL SUBROUTINE; `wmv basic convert` rewrites it");
                // the word is `gosub` (5 bytes) or `go sub` (two words, with whatever white space is between them)
                let word = gosub_word_len(src, sp.start);
                d.fix = Some(Fix { description: "write CALL instead of GOSUB".into(), edits: vec![Edit { start: sp.start, end: sp.start + word, replacement: "call".into() }].into() });
                out.push(d);
            }
            Kind::CallLabel => {}
        }
    }
    for (s, name) in &all_labels {
        let sp = s.span;
        let mut d = mk(file, sp, "B0176", Severity::Error, "a label is removed: labels existed only for GOTO and GOSUB; a block entered by GOSUB becomes a LOCAL SUBROUTINE, and `wmv basic convert` rewrites it");
        match (top_idx.get(name), verdict.get(name)) {
            (Some(idxs), Some(v)) if idxs.len() == 1 && body[idxs[0]].span.start == sp.start => match v {
                Ok(_) => {
                    let r = root(&comp, name);
                    match (blocked.get(&r), fixes.get(&r)) {
                        (Some(why), _) => d.fix_declined = Some(why.clone()),
                        (None, Some(f)) => d.fix = Some(f.clone()),
                        (None, None) => d.fix_declined = Some("the labelled block cannot be found".into()),
                    }
                }
                Err(e) if e == "unreferenced" => {
                    // nothing jumps here: the label can simply go
                    let (_, first) = line_indent(src, sp.start);
                    let le = line_end(src, sp.end);
                    let alone = first && src[sp.end..le].trim().is_empty();
                    let (start, end) = if alone {
                        let ls = src[..sp.start].rfind('\n').map(|i| i + 1).unwrap_or(0);
                        (ls, (le + 1).min(src.len()))
                    } else {
                        (sp.start, sp.end)
                    };
                    d.fix = Some(Fix { description: "remove the label: nothing jumps to it".into(), edits: vec![Edit { start, end, replacement: String::new() }].into() });
                }
                Err(e) => d.fix_declined = Some(e.clone()),
            },
            _ => {
                // a label inside a routine or a nested block, or defined twice
                let refs = all_sites.iter().filter(|x| x.labels.iter().any(|(n, _)| n == name)).count();
                if refs == 0 {
                    d.fix = Some(Fix { description: "remove the label: nothing jumps to it".into(), edits: vec![Edit { start: sp.start, end: sp.end, replacement: String::new() }].into() });
                } else if let Some(place) = elsewhere.get(name) {
                    d.fix_declined = Some(why_elsewhere(name, place));
                } else {
                    d.fix_declined = Some(format!("the label {} is defined more than once: a person must say which block each GOSUB means", name.to_uppercase()));
                }
            }
        }
        out.push(d);
    }
    out
}
