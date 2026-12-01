// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Tree traversal helpers shared by the checker, the linter and the tests.

use crate::ast::*;

/// Visit `e` and every expression below it, parents first.
pub fn walk_expr<'a>(e: &'a Expr, f: &mut dyn FnMut(&'a Expr)) {
    f(e);
    for c in e.children() {
        walk_expr(c, f);
    }
}

/// The expressions that belong to the statement itself (not to statements nested in it).
pub fn stmt_exprs(s: &Stmt) -> Vec<&Expr> {
    let mut v: Vec<&Expr> = Vec::new();
    fn items<'a>(it: &'a [Item], v: &mut Vec<&'a Expr>) {
        for i in it {
            if let Item::Expr(e) = i {
                v.push(e);
            }
        }
    }
    match &s.kind {
        StmtKind::Assign { target, value, .. } => {
            v.push(target);
            v.push(value);
        }
        StmtKind::ExprStmt(e) => v.push(e),
        StmtKind::Generic { items: it, .. } => items(it, &mut v),
        StmtKind::Block { items: it, closer, .. } => {
            items(it, &mut v);
            items(closer, &mut v);
        }
        StmtKind::Case { subject, arms, .. } => {
            if let Some(s) = subject {
                v.push(s);
            }
            for a in arms {
                for t in &a.tests {
                    match t {
                        CaseTest::Bool(e) | CaseTest::Value(e) | CaseTest::Is(_, e) => v.push(e),
                        CaseTest::Range(a, b) => {
                            v.push(a);
                            v.push(b);
                        }
                        CaseTest::Else => {}
                    }
                }
            }
        }
        StmtKind::Try { catches, .. } => {
            for c in catches {
                items(&c.items, &mut v);
            }
        }
        StmtKind::Local { decls } => {
            for d in decls {
                if let Some(i) = &d.init {
                    v.push(i);
                }
            }
        }
        StmtKind::Enum { members, .. } => {
            for m in members {
                if let Some(x) = &m.value {
                    v.push(x);
                }
            }
        }
        StmtKind::Const { value, .. } => v.push(value),
        StmtKind::Header { params, .. } | StmtKind::Routine { params, .. } => {
            for p in params {
                if let Some(d) = &p.default {
                    v.push(d);
                }
            }
        }
        StmtKind::Common { vars, .. } => v.extend(vars.iter()),
        _ => {}
    }
    v
}

/// The statement lists nested directly in `s`.
pub fn child_blocks(s: &Stmt) -> Vec<&[Stmt]> {
    let mut v: Vec<&[Stmt]> = Vec::new();
    match &s.kind {
        StmtKind::Generic { clauses, items, .. } => {
            for c in clauses {
                v.push(&c.body);
            }
            for i in items {
                if let Item::Stmt(inner) = i {
                    v.extend(child_blocks(inner));
                }
            }
        }
        StmtKind::Block { body, .. } | StmtKind::Routine { body, .. } => v.push(body),
        StmtKind::Case { leading, arms, .. } => {
            v.push(leading);
            for a in arms {
                v.push(&a.body);
            }
        }
        StmtKind::Try { body, catches, finally } => {
            v.push(body);
            for c in catches {
                v.push(&c.body);
            }
            if let Some(f) = finally {
                v.push(f);
            }
        }
        _ => {}
    }
    v
}

/// Statements nested in an item (a loop condition that is itself a statement).
pub fn item_stmts(s: &Stmt) -> Vec<&Stmt> {
    let mut v = Vec::new();
    if let StmtKind::Generic { items, .. } = &s.kind {
        for i in items {
            if let Item::Stmt(inner) = i {
                v.push(&**inner);
            }
        }
    }
    v
}

/// Visit every statement, parents first, including statements used as conditions.
pub fn walk_stmts<'a>(stmts: &'a [Stmt], f: &mut dyn FnMut(&'a Stmt)) {
    for s in stmts {
        f(s);
        for inner in item_stmts(s) {
            walk_stmts(std::slice::from_ref(inner), f);
        }
        for b in child_blocks(s) {
            // statements nested as conditions were visited above; avoid visiting their clause bodies twice
            if let StmtKind::Generic { .. } = &s.kind {
                let is_cond_block = item_stmts(s).iter().any(|i| child_blocks(i).iter().any(|cb| std::ptr::eq(*cb, b)));
                if is_cond_block {
                    continue;
                }
            }
            walk_stmts(b, f);
        }
    }
}

/// Apply `f` to every expression slot of the statements (parents before children are NOT visited
/// separately: `f` receives each top-level expression of a statement and recurses itself).
pub fn map_stmt_exprs(stmts: &mut [Stmt], f: &mut dyn FnMut(&mut Expr)) {
    fn items(it: &mut [Item], f: &mut dyn FnMut(&mut Expr)) {
        for i in it {
            match i {
                Item::Expr(e) => f(e),
                Item::Stmt(s) => map_stmt_exprs(std::slice::from_mut(&mut **s), f),
                _ => {}
            }
        }
    }
    for s in stmts {
        match &mut s.kind {
            StmtKind::Assign { target, value, .. } => {
                f(target);
                f(value);
            }
            StmtKind::ExprStmt(e) => f(e),
            StmtKind::Generic { items: it, clauses, .. } => {
                items(it, f);
                for c in clauses {
                    map_stmt_exprs(&mut c.body, f);
                }
            }
            StmtKind::Block { items: it, body, closer, .. } => {
                items(it, f);
                map_stmt_exprs(body, f);
                items(closer, f);
            }
            StmtKind::Case { subject, leading, arms } => {
                if let Some(s) = subject {
                    f(s);
                }
                map_stmt_exprs(leading, f);
                for a in arms {
                    for t in &mut a.tests {
                        match t {
                            CaseTest::Bool(e) | CaseTest::Value(e) | CaseTest::Is(_, e) => f(e),
                            CaseTest::Range(a, b) => {
                                f(a);
                                f(b);
                            }
                            CaseTest::Else => {}
                        }
                    }
                    map_stmt_exprs(&mut a.body, f);
                }
            }
            StmtKind::Try { body, catches, finally } => {
                map_stmt_exprs(body, f);
                for c in catches {
                    items(&mut c.items, f);
                    map_stmt_exprs(&mut c.body, f);
                }
                if let Some(fb) = finally {
                    map_stmt_exprs(fb, f);
                }
            }
            StmtKind::Local { decls } => {
                for d in decls {
                    if let Some(i) = &mut d.init {
                        f(i);
                    }
                }
            }
            StmtKind::Enum { members, .. } => {
                for m in members {
                    if let Some(x) = &mut m.value {
                        f(x);
                    }
                }
            }
            StmtKind::Const { value, .. } => f(value),
            StmtKind::Header { params, .. } => {
                for p in params {
                    if let Some(d) = &mut p.default {
                        f(d);
                    }
                }
            }
            StmtKind::Routine { params, body, .. } => {
                for p in params {
                    if let Some(d) = &mut p.default {
                        f(d);
                    }
                }
                map_stmt_exprs(body, f);
            }
            StmtKind::Common { vars, .. } => {
                for v in vars {
                    f(v);
                }
            }
            _ => {}
        }
    }
}

/// The program with every parenthesis removed from every expression: two programs with equal results
/// mean the same thing even where one was given redundant parentheses.
pub fn strip_program_parens(p: &Program) -> Program {
    let mut q = p.clone();
    map_stmt_exprs(&mut q.body, &mut |e| *e = e.strip_parens());
    q
}

/// Visit every expression of every statement (and everything below each).
pub fn walk_all_exprs<'a>(stmts: &'a [Stmt], f: &mut dyn FnMut(&'a Stmt, &'a Expr)) {
    walk_stmts(stmts, &mut |s| {
        for e in stmt_exprs(s) {
            walk_expr(e, &mut |x| f(s, x));
        }
    });
}
