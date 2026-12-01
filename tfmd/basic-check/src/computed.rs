// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Names computed while the program runs (names stage 5, rows 29, 30 and 194).  A written name is checked when the program
//! compiles; a computed one - `order{f}`, `catalog{fname}`, `form{'qty_' : i}`, a `{...}` in `execute $'LIST {fname}'` - only when
//! it runs.  The cost is said where it is paid: the language server marks each such place with a hint, and `tfmd basic check`
//! counts them per program.

use crate::checks::mk;
use crate::diag::Diagnostic;
use basic_syntax::codes::Severity;
use basic_syntax::sentence::{holes, Hole};
use basic_syntax::walk::{walk_all_exprs, walk_stmts};
use basic_syntax::*;

/// The code of the hint and of the count (one code: the same fact, shown where it is and counted).
pub const CODE: &str = "B0257";

/// The places of `src` whose name is computed, by position.
pub fn places(src: &str, allow_dotted: bool) -> Vec<Span> {
    let parsed = parse_with(src, allow_dotted);
    let mut out: Vec<Span> = Vec::new();
    // `x{k}` where a key is not written out: the name is whatever `k` holds
    walk_all_exprs(&parsed.program.body, &mut |_, e| {
        if let Expr::Coll(_, args, sp) = e {
            if !args.is_empty() && args.iter().any(|a| !matches!(a, Expr::Str(..) | Expr::Num(..))) {
                out.push(*sp);
            }
        }
    });
    // each `{...}` of a sentence written in `execute $'...'` that stands where a name goes
    walk_stmts(&parsed.program.body, &mut |s| {
        if let StmtKind::Generic { verb, items, .. } = &s.kind {
            if verb != "execute" {
                return;
            }
            if let Some(Expr::Interp(parts, _, _)) = items.iter().find_map(|i| if let Item::Expr(e) = i { Some(e) } else { None }) {
                let roles = holes(parts);
                let exprs = parts.iter().filter_map(|p| if let InterpPart::Expr(e) = p { Some(e) } else { None });
                for (e, r) in exprs.zip(roles) {
                    if matches!(r, Hole::File | Hole::Name) {
                        out.push(e.span());
                    }
                }
            }
        }
    });
    out.sort_by_key(|s| s.start);
    out.dedup_by_key(|s| s.start);
    out
}

/// One hint (severity 4 in the language server) on each computed name.
pub fn hints(file: &str, src: &str, allow_dotted: bool) -> Vec<Diagnostic> {
    places(src, allow_dotted)
        .into_iter()
        .map(|sp| {
            mk(
                file,
                sp,
                CODE,
                Severity::Hint,
                "checked when the program runs: this name is looked up while the program runs, so a wrong one stops it with name.invalid, file.unknown or field.unknown",
            )
        })
        .collect()
}

/// The one finding that carries the count (`N places checked when the program runs`), when there is any such place.
pub fn count(file: &str, src: &str, allow_dotted: bool) -> Option<Diagnostic> {
    let ps = places(src, allow_dotted);
    let first = *ps.first()?;
    Some(mk(file, first, CODE, Severity::Info, format!("{} places checked when the program runs (a computed name is looked up while the program runs, not when it is compiled)", ps.len())))
}
