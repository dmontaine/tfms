// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The converter's safety net (convert-safety CS7): a set of rewrites is refused when, after it, a statement or label it did not touch
//! sits inside a different enclosing block than before.
//!
//! The two programs (before and after) are read into their statements.  A statement the edits do not touch is looked for at the
//! place its text moved to; the blocks around it are compared by where they begin and what statement they are (an `if`, a `read`, a
//! `for` ...).  A block that only the rewrite made (a routine made from a label, a `try` made from a `delete`, an `if` made from a
//! `read`, a `transaction` wrapped round a pair) is allowed; a block that was there before, and is the same statement now, and holds a
//! statement it did not hold (or no longer holds one it did) is the damage this net is for: the `else` that was handed to the wrong
//! statement is the case that found it (2 Dec 2026).

use basic_syntax::walk::child_blocks;
use basic_syntax::{Stmt, StmtKind};
use std::collections::HashSet;

struct Node {
    start: usize,
    end: usize,
    /// It holds statements of its own (a block, the clauses of an `if`, a routine ...).
    container: bool,
    /// What statement it is: the verb of a statement with clauses or a block, else the kind of statement.
    kind: String,
    /// The nodes (indexes) that hold it, outermost first.
    anc: Vec<usize>,
}

fn kind_of(s: &Stmt) -> String {
    match &s.kind {
        StmtKind::Generic { verb, .. } | StmtKind::Block { verb, .. } => verb.clone(),
        StmtKind::Routine { kind, .. } => format!("routine {}", kind),
        StmtKind::Case { .. } => "case".into(),
        StmtKind::Try { .. } => "try".into(),
        _ => "other".into(),
    }
}

fn collect(stmts: &[Stmt], anc: &mut Vec<usize>, out: &mut Vec<Node>) {
    for s in stmts {
        let kids = child_blocks(s);
        let idx = out.len();
        out.push(Node { start: s.span.start, end: s.span.end, container: !kids.is_empty(), kind: kind_of(s), anc: anc.clone() });
        anc.push(idx);
        for k in kids {
            collect(k, anc, out);
        }
        anc.pop();
    }
}

fn nodes(src: &str, legacy_dots: bool) -> Vec<Node> {
    // (read as the converter reads: an old program, a line-leading `else` continues the one-line statement above it)
    let parsed = basic_syntax::parse_with_opts(src, legacy_dots, true);
    let mut out = Vec::new();
    collect(&parsed.program.body, &mut Vec::new(), &mut out);
    out
}

/// Where the offset `o` of the old text is in the new one, given the edits `(start, end, replacement length)` in order of place;
/// None when it lies inside a replaced piece.
fn map_offset(edits: &[(usize, usize, usize)], o: usize) -> Option<usize> {
    let mut delta: isize = 0;
    for (s, e, r) in edits {
        if *s > o {
            break;
        }
        if s < e {
            // a replacement: inside it, or after it
            if o < *e && o > *s {
                return None;
            }
            if *e <= o {
                delta += *r as isize - (*e - *s) as isize;
            }
        } else if *e < o {
            // an insertion strictly before
            delta += *r as isize;
        }
    }
    Some((o as isize + delta) as usize)
}

/// Does an edit touch the text `start..end` (inside it or at either edge)?
fn touched(edits: &[(usize, usize, usize)], start: usize, end: usize) -> bool {
    let i = edits.partition_point(|(_, e, _)| *e < start);
    edits.get(i).is_some_and(|(s, _, _)| *s <= end)
}

/// Does `after` hold an `else` on its own line right after a one-line `if` inside a block `if`'s THEN part (B0275 as an error: the
/// WebMV reading differs from the converter's) that `before` did not hold?  The converter's output never contains the form.
pub fn adds_ambiguous_else(before: &str, after: &str, legacy_dots: bool) -> Option<String> {
    let count = |s: &str| basic_syntax::parse_with_opts(s, legacy_dots, false).errors.iter().filter(|e| e.code == "B0275").count();
    if count(after) > count(before) {
        Some("the rewrite would leave an `else` on its own line right after a one-line `if` inside an `if` block, which reads two ways".to_string())
    } else {
        None
    }
}

/// Why `after` (made from `before` by `edits`) changes the program's structure, or None when it does not.
pub fn changed(before: &str, after: &str, legacy_dots: bool, edits: &[(usize, usize, usize)]) -> Option<String> {
    let b = nodes(before, legacy_dots);
    let c = nodes(after, legacy_dots);
    // the nodes of the new text by where they begin (the outermost first)
    let mut c_at: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for (i, n) in c.iter().enumerate() {
        c_at.entry(n.start).or_insert(i);
    }
    // the blocks of the old text that were there, by where they begin in the new text and what they are
    let mut b_blocks: HashSet<(usize, &str)> = HashSet::new();
    for n in b.iter().filter(|n| n.container) {
        if let Some(m) = map_offset(edits, n.start) {
            b_blocks.insert((m, n.kind.as_str()));
        }
    }
    let c_blocks: HashSet<(usize, &str)> = c.iter().filter(|n| n.container).map(|n| (n.start, n.kind.as_str())).collect();
    for n in &b {
        if touched(edits, n.start, n.end) {
            continue;
        }
        let Some(m) = map_offset(edits, n.start) else { continue };
        let Some(&ci) = c_at.get(&m) else { continue };
        let before_blocks: HashSet<(usize, &str)> = n.anc.iter().filter(|a| b[**a].container).filter_map(|a| map_offset(edits, b[*a].start).map(|m| (m, b[*a].kind.as_str()))).collect();
        let after_blocks: HashSet<(usize, &str)> = c[ci].anc.iter().filter(|a| c[**a].container).map(|a| (c[*a].start, c[*a].kind.as_str())).collect();
        // now inside a block that was there before, as the same statement, and did not hold it ...
        let moved_in = after_blocks.iter().any(|a| !before_blocks.contains(a) && b_blocks.contains(a));
        // ... or no longer inside a block that is still there
        let moved_out = before_blocks.iter().any(|a| !after_blocks.contains(a) && c_blocks.contains(a));
        if moved_in || moved_out {
            let text: String = before.get(n.start..n.end).unwrap_or("").lines().next().unwrap_or("").trim().chars().take(40).collect();
            return Some(format!(
                "the rewrite would change the program's structure: `{}` would {}",
                text,
                if moved_in { "move into a block it is not in now" } else { "leave a block it is in now" }
            ));
        }
    }
    None
}
