// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Expression findings shared by the compiler checks and the linter: AND / OR mixed without
//! parentheses, `**` chains, and unary minus with `**`.  Each carries the parentheses that preserve
//! SD's own grouping (left to right), or a reason the fixer declines.

use crate::analysis::Analysis;
use crate::diag::Edit;
use basic_syntax::walk::{stmt_exprs, walk_expr, walk_stmts};
use basic_syntax::*;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindingKind {
    MixedLogic,
    PowChain,
    PowUnary,
}

#[derive(Clone, Debug)]
pub struct ExprFinding {
    pub kind: FindingKind,
    pub span: Span,
    pub message: String,
    pub edits: Vec<Edit>,
    pub declined: Option<String>,
}

const DECLINE: &str = "the expression spans an EQUATE / $DEFINE / $INCLUDE substitution, so the grouping cannot be shown from this text; add the parentheses by hand";

fn wrap(span: Span, edits: &mut Vec<Edit>) {
    edits.push(Edit { start: span.start, end: span.start, replacement: "(".into() });
    edits.push(Edit { start: span.end, end: span.end, replacement: ")".into() });
}

fn fixed_text(src: &str, whole: Span, edits: &[Edit]) -> String {
    let base = whole.start;
    let mut text = src[whole.start..whole.end].to_string();
    let mut es: Vec<&Edit> = edits.iter().filter(|e| e.start >= whole.start && e.end <= whole.end).collect();
    es.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| (!a.replacement.starts_with(')')).cmp(&(!b.replacement.starts_with(')')))));
    for e in es.iter().rev() {
        text.replace_range(e.start - base..e.end - base, &e.replacement);
    }
    text
}

fn logic_op_via_equate(e: &Expr, a: &Analysis) -> Option<BinOp> {
    if let Expr::Name(n, _) = e {
        if let Some(Some(Expr::Binary(op, ..))) = a.equates.get(n) {
            if op.is_logic() {
                return Some(*op);
            }
        }
    }
    None
}

fn touches_substitution(e: &Expr, a: &Analysis) -> bool {
    let mut hit = false;
    walk_expr(e, &mut |x| {
        if let Expr::Name(n, _) = x {
            if a.equates.contains_key(n) {
                hit = true;
            }
        }
    });
    hit
}

fn scan(e: &Expr, src: &str, a: &Analysis, out: &mut Vec<ExprFinding>, covered: &mut HashSet<*const Expr>) {
    match e {
        Expr::Binary(op, l, r, _) if op.is_logic() && !covered.contains(&(e as *const Expr)) => {
            let mut nodes: Vec<&Expr> = vec![e];
            let mut cur = e;
            while let Expr::Binary(_, l2, _, _) = cur {
                match &**l2 {
                    Expr::Binary(lop, ..) if lop.is_logic() => {
                        nodes.push(l2);
                        cur = l2;
                    }
                    _ => break,
                }
            }
            let mut edits = Vec::new();
            let mut mixed = false;
            let mut via_subst = false;
            for i in 0..nodes.len() {
                let Expr::Binary(nop, nl, nr, _) = nodes[i] else { continue };
                if i + 1 < nodes.len() {
                    if let Expr::Binary(cop, ..) = nodes[i + 1] {
                        if cop != nop {
                            mixed = true;
                            wrap(nodes[i + 1].span(), &mut edits);
                        }
                    }
                }
                for operand in [nl, nr] {
                    if let Some(sop) = logic_op_via_equate(operand, a) {
                        if sop != *nop {
                            mixed = true;
                            via_subst = true;
                        }
                    }
                }
            }
            for n in &nodes {
                covered.insert(*n as *const Expr);
            }
            if mixed {
                let declined = if via_subst || touches_substitution(e, a) { Some(DECLINE.to_string()) } else { None };
                let fixed = fixed_text(src, e.span(), &edits);
                let message = if via_subst {
                    "AND and OR meet through an EQUATE or $DEFINE substitution; SD groups left to right (equal precedence), which is rarely what was meant".to_string()
                } else {
                    format!("AND and OR mixed without parentheses: SD gives them equal precedence and groups left to right, so this means {}", fixed)
                };
                out.push(ExprFinding { kind: FindingKind::MixedLogic, span: e.span(), message, edits: if declined.is_some() { Vec::new() } else { edits }, declined });
            }
            let _ = (l, r);
        }
        Expr::Binary(BinOp::Pow, l, r, _) => {
            let node_ptr = e as *const Expr;
            if matches!(&**l, Expr::Binary(BinOp::Pow, ..)) && !covered.contains(&node_ptr) {
                let mut nodes: Vec<&Expr> = vec![e];
                let mut cur = e;
                while let Expr::Binary(_, l2, _, _) = cur {
                    if matches!(&**l2, Expr::Binary(BinOp::Pow, ..)) {
                        nodes.push(l2);
                        cur = l2;
                    } else {
                        break;
                    }
                }
                let mut edits = Vec::new();
                for n in nodes.iter().skip(1) {
                    wrap(n.span(), &mut edits);
                }
                for n in &nodes {
                    covered.insert(*n as *const Expr);
                }
                let declined = if touches_substitution(e, a) { Some(DECLINE.to_string()) } else { None };
                let fixed = fixed_text(src, e.span(), &edits);
                out.push(ExprFinding {
                    kind: FindingKind::PowChain,
                    span: e.span(),
                    message: format!("a ** b ** c groups left to right in SD (2**3**2 is 64), unlike most languages; this means {}", fixed),
                    edits: if declined.is_some() { Vec::new() } else { edits },
                    declined,
                });
            }
            let mut edits = Vec::new();
            for operand in [l, r] {
                if matches!(&**operand, Expr::Unary(..)) {
                    wrap(operand.span(), &mut edits);
                }
            }
            if !edits.is_empty() {
                let declined = if touches_substitution(e, a) { Some(DECLINE.to_string()) } else { None };
                let fixed = fixed_text(src, e.span(), &edits);
                out.push(ExprFinding {
                    kind: FindingKind::PowUnary,
                    span: e.span(),
                    message: format!("unary minus binds to its item before **, so -2**2 is 4 in SD; this means {}", fixed),
                    edits: if declined.is_some() { Vec::new() } else { edits },
                    declined,
                });
            }
        }
        _ => {}
    }
    for c in e.children() {
        scan(c, src, a, out, covered);
    }
}

/// Every expression finding of the program, in source order.
pub fn expr_findings(program: &Program, src: &str, a: &Analysis) -> Vec<ExprFinding> {
    let mut out = Vec::new();
    let mut covered: HashSet<*const Expr> = HashSet::new();
    walk_stmts(&program.body, &mut |s| {
        for e in stmt_exprs(s) {
            scan(e, src, a, &mut out, &mut covered);
        }
    });
    out.sort_by_key(|f| f.span.start);
    out
}
