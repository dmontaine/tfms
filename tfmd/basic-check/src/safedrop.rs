// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The B0240 rewrite "drop the `end` before `else`", made safe (convert-safety CS6).  Dropping the `end` makes the `else` follow the
//! last statement of the THEN branch directly, and a statement that can take an ELSE of its own must not be the one before it:
//!
//! * a last statement that is a one-line `if` is written as a block (`if c then` / the statements / `end if`) in the same fix, so the
//!   `else` that follows belongs to the outer `if` (a one-line `if` followed by an `else` on its own line is B0275);
//! * any other statement that can take an ELSE (`write`, `delete`, `execute`, `select...`, `read...`, `locate`, `open`, ...) makes the drop
//!   DECLINED, and the finding says which statement - unless another rewrite of this pass is changing that very statement (B0258's
//!   `read`, the `delete` that becomes a `try`), when the converter's safety net (`structure`) judges the two together.

use crate::diag::{Diagnostic, Edit, Fix};
use basic_syntax::tables;
use basic_syntax::walk::child_blocks;
use basic_syntax::{ClauseKind, Program, Stmt, StmtKind};

/// The statement whose clause the `end` at `at` closes, and the index of that clause (the deepest statement that holds `at`).
fn owner(stmts: &[Stmt], at: usize) -> Option<(&Stmt, usize)> {
    for s in stmts {
        if !(s.span.start <= at && at < s.span.end) {
            continue;
        }
        for b in child_blocks(s) {
            if let Some(found) = owner(b, at) {
                return Some(found);
            }
        }
        if let StmtKind::Generic { clauses, .. } = &s.kind {
            // the clause the `end` closes: the last one whose body ends before it
            let mut k = None;
            for (i, c) in clauses.iter().enumerate() {
                if i + 1 < clauses.len() && !c.inline.0 && c.closer.0 == 0 && c.body.iter().all(|b| b.span.end <= at) {
                    k = Some(i);
                }
            }
            if let Some(k) = k {
                return Some((s, k));
            }
        }
    }
    None
}

fn last_statement(body: &[Stmt]) -> Option<&Stmt> {
    body.iter().rev().find(|s| !matches!(s.kind, StmtKind::Comment { .. }))
}

/// The one-line `if` written as a block, keeping the text of each statement; None when it cannot be done mechanically.
pub(crate) fn block_form(src: &str, l: &Stmt) -> Option<String> {
    let StmtKind::Generic { verb, clauses, .. } = &l.kind else { return None };
    if verb != "if" || clauses.is_empty() || !clauses.iter().all(|c| c.inline.0 && !c.body.is_empty()) || clauses[0].kind != ClauseKind::Then {
        return None;
    }
    let first = clauses[0].body.first()?;
    let header = src.get(l.span.start..first.span.start)?.trim_end();
    if !header.to_ascii_lowercase().ends_with("then") {
        return None;
    }
    let line_start = src[..l.span.start].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let indent: String = src[line_start..l.span.start].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let inner = format!("{}   ", indent);
    let mut out = header.to_string();
    for (i, c) in clauses.iter().enumerate() {
        if i > 0 {
            out.push('\n');
            out.push_str(&indent);
            out.push_str(c.kind.text());
        }
        for st in &c.body {
            out.push('\n');
            out.push_str(&inner);
            out.push_str(src.get(st.span.start..st.span.end)?);
        }
    }
    out.push('\n');
    out.push_str(&indent);
    out.push_str("end if");
    Some(out)
}

/// Does a statement take an ELSE (or any clause) of its own in the old language?
fn takes_else(l: &Stmt) -> Option<String> {
    match &l.kind {
        StmtKind::Generic { verb, .. } if verb != "if" => tables::verb(verb).filter(|v| v.takes_clauses()).map(|_| verb.to_uppercase()),
        _ => None,
    }
}

/// The deepest `if` statement that holds the offset `at` and whose last clause is an ELSE.
fn if_with_else(stmts: &[Stmt], at: usize) -> Option<&Stmt> {
    for s in stmts {
        if !(s.span.start <= at && at < s.span.end) {
            continue;
        }
        for b in child_blocks(s) {
            if let Some(found) = if_with_else(b, at) {
                return Some(found);
            }
        }
        if let StmtKind::Generic { verb, clauses, .. } = &s.kind {
            if verb == "if" && clauses.last().is_some_and(|c| c.kind == ClauseKind::Else) {
                return Some(s);
            }
        }
    }
    None
}

/// B0275 (an `else` on its own line after a one-line statement): a one-line `if` is written as a block, so the converter's output
/// never holds the form; any other statement is left, and said (convert-safety 3b).
pub fn block_line_elses(src: &str, program: &Program, out: &mut [Diagnostic]) {
    for d in out.iter_mut().filter(|d| d.code == "B0275" && d.fix.is_none()) {
        let fixed = if_with_else(&program.body, d.start).and_then(|l| block_form(src, l).map(|t| (l.span.start, l.span.end, t)));
        match fixed {
            Some((start, end, replacement)) => d.fix = Some(Fix { description: "write the one-line `if` and its `else` as a block".into(), edits: vec![Edit { start, end, replacement }].into() }),
            None => d.fix_declined = Some("the statement above is not a one-line `if` the converter can write as a block: write it as a block (`if ... then`, the statements, `end if`) so the `else` is plain".into()),
        }
    }
}

/// Applies CS6 to the drop findings of `out` (called once, when the checker has every other finding).
pub fn make_safe(src: &str, program: &Program, out: &mut [Diagnostic]) {
    let drops: Vec<usize> = (0..out.len()).filter(|i| out[*i].code == "B0240" && out[*i].fix.as_ref().is_some_and(|f| f.description.starts_with("drop the `end` before"))).collect();
    for i in drops {
        let Some((s, k)) = owner(&program.body, out[i].start) else { continue };
        let StmtKind::Generic { clauses, .. } = &s.kind else { continue };
        let Some(l) = last_statement(&clauses[k].body) else { continue };
        // one-line `if`: block form in the same fix
        if let StmtKind::Generic { verb, clauses: inner, .. } = &l.kind {
            if verb == "if" {
                if !inner.last().is_some_and(|c| c.inline.0) {
                    continue;
                }
                match block_form(src, l) {
                    Some(text) => {
                        let Some(f) = &out[i].fix else { continue };
                        let mut edits: Vec<Edit> = f.edits.iter().cloned().collect();
                        edits.push(Edit { start: l.span.start, end: l.span.end, replacement: text });
                        out[i].fix = Some(Fix { description: "drop the `end` before `else`, and write the one-line `if` above it as a block".into(), edits: edits.into() });
                    }
                    None => {
                        out[i].fix = None;
                        out[i].fix_declined = Some("the last statement of the THEN branch is a one-line IF that the `else` could be read as belonging to; write it as a block (`if ... then` / ... / `end if`) and the `end` before `else` goes".into());
                    }
                }
                continue;
            }
        }
        let Some(word) = takes_else(l) else { continue };
        // another rewrite is turning this very statement into one that takes no ELSE (a `read ... else` becomes `has` and `read(...)`, a
        // `delete ... else` a `try`): the safety net judges the two together.  A statement with no THEN or ELSE of its own to rewrite
        // (a `write`, a bare `delete`, an `execute`) is not one of them, whatever else is renamed inside it (the file variable).
        let StmtKind::Generic { verb, clauses: own, .. } = &l.kind else { continue };
        let rewritable = (verb.starts_with("read") || verb.starts_with("matread") || verb.starts_with("delete")) && own.iter().any(|c| matches!(c.kind, ClauseKind::Then | ClauseKind::Else));
        let rewritten = rewritable && out.iter().enumerate().any(|(j, d)| j != i && d.code != "B0240" && d.fix.as_ref().is_some_and(|f| f.edits.iter().any(|e| e.start == l.span.start && e.end >= l.span.end)));
        if rewritten {
            continue;
        }
        out[i].fix = None;
        out[i].fix_declined = Some(format!("the last statement of the THEN branch is {}, which can take this ELSE of its own: dropping the `end` could hand it the ELSE, so a person decides", word));
    }
}
