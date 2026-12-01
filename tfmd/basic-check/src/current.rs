// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The current language for every program (names rows 3, 4, 6 and the write of a made record, decided 30 Nov 2026): two refusals
//! that need the whole statement tree and no catalog.  `rollback` written outside a `transaction` block (B0265), and `write order`
//! of a variable that holds only values made by `new(...)` (B0266: the record has no id yet, `write order to id` makes it).

use crate::analysis::Analysis;
use crate::checks::mk;
use crate::diag::Diagnostic;
use basic_syntax::codes::Severity;
use basic_syntax::walk::walk_stmts;
use basic_syntax::*;
use std::collections::{BTreeMap, BTreeSet};

pub fn check(info: &crate::SourceInfo, program: &Program, a: &Analysis) -> Vec<Diagnostic> {
    let mut out = Vec::new();

    // ---- rollback outside a transaction block (textually)
    let mut blocks: Vec<(usize, usize)> = Vec::new();
    walk_stmts(&program.body, &mut |s| {
        if let StmtKind::Block { verb, .. } = &s.kind {
            if verb == "transaction" || verb == "begin transaction" {
                blocks.push((s.span.start, s.span.end));
            }
        }
    });
    walk_stmts(&program.body, &mut |s| {
        if let StmtKind::Generic { verb, .. } = &s.kind {
            if verb == "rollback" && !blocks.iter().any(|(b, e)| s.span.start >= *b && s.span.end <= *e) {
                out.push(mk(
                    info.file,
                    s.span,
                    "B0265",
                    Severity::Error,
                    "`rollback` is written outside a transaction: it undoes the work of a `transaction` ... `end transaction` block, so write it inside one (outside, there is nothing to undo)",
                ));
            }
        }
    });

    // ---- `write order` where every value of `order` is made by new(...)
    let mut made: BTreeMap<String, (usize, usize)> = BTreeMap::new(); // name -> (assignments by new, all assignments)
    walk_stmts(&program.body, &mut |s| {
        if let StmtKind::Assign { target: Expr::Name(n, _), value, .. } = &s.kind {
            let e = made.entry(n.clone()).or_default();
            e.1 += 1;
            if matches!(value, Expr::Call(f, args, _) if f == "new" && args.len() == 1) {
                e.0 += 1;
            }
        }
    });
    // a name a parameter, a loop or another statement also gives a value is not known to hold a made record
    let mut other: BTreeSet<String> = a.params.iter().cloned().collect();
    walk_stmts(&program.body, &mut |s| {
        if let StmtKind::Block { verb, items, .. } = &s.kind {
            if verb == "for" {
                for i in items {
                    if let Item::Expr(Expr::Name(n, _)) = i {
                        other.insert(n.clone());
                    }
                }
            }
        }
        if let StmtKind::Generic { verb, items, .. } = &s.kind {
            if let Some(v) = basic_syntax::tables::verb(verb) {
                for i in crate::analysis::target_indexes(v, items) {
                    if let Item::Expr(Expr::Name(n, _)) = &items[i] {
                        other.insert(n.clone());
                    }
                }
            }
        }
    });
    walk_stmts(&program.body, &mut |s| {
        if let StmtKind::Generic { verb, items, .. } = &s.kind {
            if verb == "write" && items.len() == 1 {
                if let Item::Expr(Expr::Name(n, _)) = &items[0] {
                    if made.get(n).is_some_and(|(m, all)| m == all && *m > 0) && !other.contains(n) {
                        out.push(mk(
                            info.file,
                            s.span,
                            "B0266",
                            Severity::Error,
                            format!("{} was made by new(...) and has no id yet: `write {}` needs one, so write `write {} to id` (the id is the value that names the record)", n.to_uppercase(), n, n),
                        ));
                    }
                }
            }
        }
    });
    out
}
