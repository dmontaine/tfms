// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The formatter: one canonical layout.  Lower-case words, three spaces per level, one statement per
//! line, clauses closed by `end` (or inline when every clause holds one simple statement), `<` written
//! with spaces only as a comparison.  Layout only: parse -> format -> parse gives the same tree.

use crate::ast::*;

const INDENT: &str = "   ";

/// Format a parsed program.  Do not use it on a tree with syntax errors.
pub fn format_program(p: &Program) -> String {
    let mut f = Fmt { out: String::new(), keep_open: false, last_in_clause: false };
    f.block(&p.body, 0);
    respell(&f.out)
}

/// Format one expression (used by diagnostics and fixes).
pub fn format_expr(e: &Expr) -> String {
    respell(&expr(e))
}

/// The tree keeps the built-ins under their canonical dotted names; written text spells them with `_` (the dot is
/// only "a member of").  Names are found by the lexer, so strings and comments are left alone.
fn respell(text: &str) -> String {
    use crate::lexer::{lex, Tok};
    let lexed = lex(text);
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for l in &lexed.lines {
        for t in &l.toks {
            match &t.tok {
                Tok::Name(n) if crate::tables::DOTTED_BUILTINS.contains(&n.as_str()) && t.span.end <= text.len() => edits.push((t.span.start, t.span.end, n.replace('.', "_"))),
                Tok::Dir(n, _) if crate::tables::DOTTED_BUILTINS.contains(&n.as_str()) => edits.push((t.span.start + 1, t.span.start + 1 + n.len(), n.replace('.', "_"))),
                _ => {}
            }
        }
    }
    if edits.is_empty() {
        return text.to_string();
    }
    edits.sort();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (s, e, r) in edits {
        if s < at || e > text.len() || !text.is_char_boundary(s) || !text.is_char_boundary(e) {
            continue;
        }
        out.push_str(&text[at..s]);
        out.push_str(&r);
        at = e;
    }
    out.push_str(&text[at..]);
    out
}

struct Fmt {
    out: String,
    /// The next statement is the last of a clause body that another clause follows (an `else` is coming on its own line):
    /// it is written as a block, never on one line, so that the `else` cannot be read as its own (convert-safety CS5).
    keep_open: bool,
    /// The block about to be written is a clause body that another clause follows (turned into `keep_open` for its last statement).
    last_in_clause: bool,
}

fn ident_like(s: &str) -> bool {
    !s.is_empty() && s.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '$' | '%' | '_'))
}

fn string_lit(s: &str, d: char) -> String {
    // the quote that is not in the text; a text with both doubles its single quotes (`'O''Brien'`); a backslash is never a delimiter
    let _ = d;
    if !s.contains('\'') {
        format!("'{}'", s)
    } else if !s.contains('"') {
        format!("\"{}\"", s)
    } else {
        format!("'{}'", s.replace('\'', "''"))
    }
}

fn args(a: &[Expr]) -> String {
    a.iter().map(expr).collect::<Vec<_>>().join(", ")
}

/// `$'text {expr} text'`: braces in the text are doubled; the delimiter is the original unless the body holds it.
fn interp(parts: &[InterpPart], d: char) -> String {
    let mut body = String::new();
    for p in parts {
        match p {
            InterpPart::Text(t) => body.push_str(&t.replace('{', "{{").replace('}', "}}")),
            InterpPart::Expr(e) => {
                body.push('{');
                body.push_str(&expr(e));
                body.push('}');
            }
        }
    }
    let delim = if !body.contains(d) {
        d
    } else if !body.contains('\'') {
        '\''
    } else {
        '"'
    };
    let delim = if delim == '\\' { '\'' } else { delim };
    let body = if body.contains(delim) { body.replace(delim, &format!("{delim}{delim}")) } else { body };
    format!("${}{}{}", delim, body, delim)
}

fn coll_key(k: &str) -> String {
    if ident_like(k) && k == k.to_ascii_lowercase() {
        k.to_string()
    } else {
        string_lit(k, '\'')
    }
}

/// The marker a comment line is written with: `//` (a `*` or `!` comment is written `//`; a `rem` stays).
fn comment_marker(m: &str) -> &str {
    if m == "*" || m == "!" {
        "//"
    } else {
        m
    }
}

fn expr(e: &Expr) -> String {
    match e {
        Expr::Num(n, _) => n.clone(),
        Expr::Str(s, d, _) => string_lit(s, d.0),
        Expr::Name(n, _) => n.clone(),
        Expr::At(n, _) => format!("@{}", n),
        Expr::AtCall(a, _) => format!("@({})", args(a)),
        Expr::Call(n, a, _) => format!("{}({})", n, args(a)),
        Expr::Field(b, a, _) => format!("{}<{}>", expr(b), args(a)),
        Expr::Catalog { rec, file, field, .. } => format!("{}<{}::{}>", expr(rec), file, field),
        Expr::Substr(b, a, _) => format!("{}[{}]", expr(b), args(a)),
        Expr::Star(_) => "*".into(),
        Expr::Coll(b, a, _) => format!("{}{{{}}}", expr(b), args(a)),
        Expr::Member(b, m, a, _) => match a {
            Some(a) => format!("{}..{}({})", expr(b), crate::tables::spelled(m), args(a)),
            None => format!("{}..{}", expr(b), crate::tables::spelled(m)),
        },
        Expr::Arrow(b, m, a, _) => match a {
            Some(a) => format!("{}->{}({})", expr(b), m, args(a)),
            None => format!("{}->{}", expr(b), m),
        },
        Expr::Dot(b, m, a, _) => match a {
            Some(a) => format!("{}.{}({})", expr(b), m, args(a)),
            None => format!("{}.{}", expr(b), m),
        },
        Expr::Unary(op, x, _) => match op {
            UnOp::Neg => format!("-{}", expr(x)),
            UnOp::Plus => format!("+{}", expr(x)),
            UnOp::Not => format!("not {}", expr(x)),
        },
        Expr::Binary(op, l, r, _) => format!("{} {} {}", expr(l), op.text(), expr(r)),
        Expr::Format(l, r, _) => format!("{} {}", expr(l), expr(r)),
        Expr::IfExpr(c, a, b, _) => format!("if {} then {} else {}", expr(c), expr(a), expr(b)),
        Expr::Paren(x, _) => format!("({})", expr(x)),
        Expr::Mat(n, _) => format!("mat {}", n),
        Expr::DictField(n, _) => format!("{{{}}}", n),
        Expr::Interp(parts, d, _) => interp(parts, d.0),
        Expr::ListLit(a, _) => format!("[{}]", args(a)),
        Expr::CollLit(a, _) => {
            if a.is_empty() {
                "{}".into()
            } else {
                format!("{{{}}}", a.iter().map(|(k, v)| format!("{}: {}", coll_key(k), expr(v))).collect::<Vec<_>>().join(", "))
            }
        }
        Expr::Is { value, what, negated, .. } => format!("{} is {}{}", expr(value), if *negated { "not " } else { "" }, what),
        Expr::Between { value, low, high, negated, .. } => {
            format!("{} {}between {} and {}", expr(value), if *negated { "not " } else { "" }, expr(low), expr(high))
        }
        Expr::In { value, items, negated, .. } => {
            let list = if items.len() == 1 && !matches!(items[0], Expr::Paren(..)) { expr(&items[0]) } else { format!("({})", args(items)) };
            format!("{} {}in {}", expr(value), if *negated { "not " } else { "" }, list)
        }
        Expr::Over { value, var, coll, filter, .. } => {
            let mut s = String::new();
            if let Some(v) = value {
                s.push_str(&format!("{} for {} in {}", expr(v), var, expr(coll)));
            } else {
                s.push_str(&format!("{} in {}", var, expr(coll)));
            }
            if let Some(f) = filter {
                s.push_str(&format!(" where {}", expr(f)));
            }
            s
        }
        Expr::Quant { word, cmp, .. } => format!("{} {}", word, expr(cmp)),
        Expr::Like { value, pattern, regex, negated, .. } => {
            format!("{} {}{} {}", expr(value), if *negated { "not " } else { "" }, if *regex { "matches regex" } else { "like" }, expr(pattern))
        }
        Expr::Error(_) => "?".into(),
    }
}

fn items(it: &[Item]) -> String {
    let mut out = String::new();
    for i in it {
        match i {
            Item::Comma => out.push(','),
            Item::Colon => out.push(':'),
            other => {
                if !out.is_empty() {
                    out.push(' ');
                }
                match other {
                    Item::Expr(e) => out.push_str(&expr(e)),
                    Item::Kw(k) => out.push_str(k),
                    Item::Stmt(s) => out.push_str(&inline_stmt(s)),
                    _ => {}
                }
            }
        }
    }
    out
}

fn params(ps: &[Param]) -> String {
    let parts: Vec<String> = ps
        .iter()
        .map(|p| {
            let mut s = String::new();
            if let Some(b) = &p.by {
                s.push_str(b);
                s.push(' ');
            }
            if p.is_mat {
                s.push_str("mat ");
            }
            s.push_str(&p.name);
            if let Some(d) = &p.default {
                s.push_str(" = ");
                s.push_str(&expr(d));
            }
            if let Some(t) = &p.ty {
                s.push_str(" as ");
                s.push_str(t);
            }
            if let Some(d) = &p.dir {
                s.push(' ');
                s.push_str(d);
            }
            s
        })
        .collect();
    format!("({})", parts.join(", "))
}

fn case_test(t: &CaseTest) -> String {
    match t {
        CaseTest::Bool(e) | CaseTest::Value(e) => expr(e),
        CaseTest::Range(a, b) => format!("{} to {}", expr(a), expr(b)),
        CaseTest::Is(op, e) => format!("is {} {}", op.text(), expr(e)),
        CaseTest::Else => "else".to_string(),
    }
}

fn is_simple(s: &Stmt) -> bool {
    match &s.kind {
        StmtKind::Assign { .. } | StmtKind::ExprStmt(_) => true,
        StmtKind::Generic { clauses, items, verb } => clauses.is_empty() && verb != "end" && !items.iter().any(|i| matches!(i, Item::Stmt(_))),
        _ => false,
    }
}

/// A statement written on one line (for conditions and inline clauses).
fn inline_stmt(s: &Stmt) -> String {
    match &s.kind {
        StmtKind::Assign { target, op, value } => format!("{} {} {}", expr(target), op, expr(value)),
        StmtKind::ExprStmt(e) => expr(e),
        StmtKind::Generic { verb, items: it, clauses } => {
            let mut line = verb.clone();
            let body = items(it);
            if !body.is_empty() {
                line.push(' ');
                line.push_str(&body);
            }
            for c in clauses {
                line.push(' ');
                line.push_str(c.kind.text());
                if let Some(first) = c.body.first() {
                    line.push(' ');
                    line.push_str(&inline_stmt(first));
                }
            }
            line
        }
        _ => String::new(),
    }
}

fn can_inline(clauses: &[Clause]) -> bool {
    if clauses.is_empty() || !clauses.iter().all(|c| c.body.len() == 1 && is_simple(&c.body[0])) {
        return false;
    }
    // a statement that can take an `else` of its own (`write`, `delete`, `read` ...) before another clause on the same line would take it
    // (convert-safety CS5: `read r from f, k then write r to f, k else release f, k` is not the block it came from)
    let all_but_last = &clauses[..clauses.len() - 1];
    !all_but_last.iter().any(|c| matches!(&c.body[0].kind, StmtKind::Generic { verb, .. } if crate::tables::verb(verb).is_some_and(|v| v.takes_clauses())))
}

impl Fmt {
    fn line(&mut self, depth: usize, text: &str) {
        for _ in 0..depth {
            self.out.push_str(INDENT);
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    /// Append a trailing comment to the last line written.
    fn trailing(&mut self, _marker: &str, text: &str) {
        if self.out.ends_with('\n') {
            self.out.pop();
        }
        // `//` is the one spelling of a comment after code
        self.out.push_str(" //");
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn block(&mut self, stmts: &[Stmt], depth: usize) {
        let mut first = true;
        // the last statement that is not a comment: an `else` that follows the clause comes right after it
        let followed = std::mem::take(&mut self.last_in_clause);
        let last = stmts.iter().rposition(|s| !matches!(s.kind, StmtKind::Comment { .. }));
        for (at, s) in stmts.iter().enumerate() {
            self.keep_open = followed && Some(at) == last;
            if let StmtKind::Comment { marker, text, trailing: true } = &s.kind {
                if self.out.is_empty() {
                    let _ = marker;
                    self.line(depth, &format!("//{}", text));
                } else {
                    self.trailing(marker, text);
                }
                first = false;
                continue;
            }
            if s.blank_before.0 && !first && !self.out.ends_with("\n\n") {
                self.out.push('\n');
            }
            first = false;
            self.stmt(s, depth);
        }
    }

    fn body_depth(&mut self, body: &[Stmt], depth: usize) {
        self.block(body, depth + 1);
    }

    fn stmt(&mut self, s: &Stmt, depth: usize) {
        let keep_open = std::mem::take(&mut self.keep_open);
        match &s.kind {
            // `//` is the one spelling of a comment line now: a `*` or `!` comment is written `//` (a `rem` stays)
            StmtKind::Comment { marker, text, .. } => {
                self.line(depth, &format!("{}{}", comment_marker(marker), text))
            }
            StmtKind::Label(l) => self.line(0, &format!("{}:", l)),
            StmtKind::Directive { name, args } => {
                if args.is_empty() {
                    self.line(0, &format!("${}", name))
                } else {
                    self.line(0, &format!("${} {}", name, args))
                }
            }
            StmtKind::Assign { target, op, value } => self.line(depth, &format!("{} {} {}", expr(target), op, expr(value))),
            StmtKind::ExprStmt(e) => self.line(depth, &expr(e)),
            StmtKind::Generic { verb, items: it, clauses } => self.generic(verb, it, clauses, depth, keep_open),
            StmtKind::Block { verb, items: it, body, closer } => {
                let head = items(it);
                let head = if head.is_empty() { verb.clone() } else { format!("{} {}", verb, head) };
                self.line(depth, &head);
                self.body_depth(body, depth);
                match verb.as_str() {
                    "for" => {
                        let c = items(closer);
                        if c.is_empty() {
                            self.line(depth, "next")
                        } else {
                            self.line(depth, &format!("next {}", c))
                        }
                    }
                    "loop" => self.line(depth, "repeat"),
                    "begin transaction" | "transaction" => self.line(depth, "end transaction"),
                    _ => self.line(depth, "end"),
                }
            }
            StmtKind::Case { subject, leading, arms } => {
                match subject {
                    Some(s) => self.line(depth, &format!("begin case {}", expr(s))),
                    None => self.line(depth, "begin case"),
                }
                self.block(leading, depth + 1);
                for a in arms {
                    let tests: Vec<String> = a.tests.iter().map(case_test).collect();
                    self.line(depth + 1, &format!("case {}", tests.join(", ")));
                    self.block(&a.body, depth + 2);
                }
                self.line(depth, "end case");
            }
            StmtKind::Try { body, catches, finally } => {
                self.line(depth, "try");
                self.body_depth(body, depth);
                for c in catches {
                    let h = items(&c.items);
                    self.line(depth, &if h.is_empty() { "catch".to_string() } else { format!("catch {}", h) });
                    self.body_depth(&c.body, depth);
                }
                match finally {
                    Some(f) => {
                        self.line(depth, "finally");
                        self.body_depth(f, depth);
                        self.line(depth, "end try");
                    }
                    None if catches.iter().any(|c| c.var().is_some()) => self.line(depth, "end try"),
                    None => self.line(depth, "end"),
                }
            }
            StmtKind::Local { decls } => {
                let parts: Vec<String> = decls
                    .iter()
                    .map(|d| {
                        let mut s = d.name.clone();
                        if let Some(t) = &d.ty {
                            s.push_str(" as ");
                            s.push_str(t);
                        }
                        if let Some(i) = &d.init {
                            s.push_str(" = ");
                            s.push_str(&expr(i));
                        }
                        s
                    })
                    .collect();
                self.line(depth, &format!("local {}", parts.join(", ")));
            }
            StmtKind::Const { name, value } => self.line(depth, &format!("const {} = {}", name, expr(value))),
            StmtKind::Enum { name, members, tail } => {
                self.line(depth, &format!("enum {}", name));
                for m in members {
                    for (mk, mt) in &m.notes {
                        self.line(depth + 1, &format!("{}{}", comment_marker(mk), mt));
                    }
                    match &m.value {
                        Some(v) => self.line(depth + 1, &format!("{} = {}", m.name, expr(v))),
                        None => self.line(depth + 1, &m.name),
                    }
                }
                for (mk, mt) in tail {
                    self.line(depth + 1, &format!("{}{}", comment_marker(mk), mt));
                }
                self.line(depth, "end enum");
            }
            StmtKind::Header { kind, name, params: ps, flags } => {
                let mut l = kind.clone();
                if !name.is_empty() {
                    l.push(' ');
                    if kind == "test" && !ident_like(name) {
                        l.push_str(&string_lit(name, '\''));
                    } else {
                        l.push_str(name);
                    }
                }
                if !ps.is_empty() {
                    l.push_str(&params(ps));
                }
                for f in flags {
                    l.push(' ');
                    l.push_str(f);
                }
                self.line(depth, &l);
            }
            StmtKind::Routine { prefix, kind, name, params: ps, flags, body } => {
                let mut l = String::new();
                for p in prefix {
                    l.push_str(p);
                    l.push(' ');
                }
                l.push_str(kind);
                if !name.is_empty() {
                    l.push(' ');
                    l.push_str(name);
                }
                if !ps.is_empty() {
                    l.push_str(&params(ps));
                }
                for f in flags {
                    l.push(' ');
                    l.push_str(f);
                }
                self.line(depth, &l);
                self.body_depth(body, depth);
                // the one routine grammar closes with its own word; a `local` routine or a class member keeps the bare `end`
                if matches!(kind.as_str(), "function" | "subroutine") && prefix.iter().all(|p| p == "safe") {
                    self.line(depth, &format!("end {}", kind));
                } else {
                    self.line(depth, "end");
                }
            }
            StmtKind::Common { name, vars, lifetime } => {
                let mut l = String::from("common");
                if let Some(n) = name {
                    l.push_str(&format!(" /{}/", n));
                }
                if !vars.is_empty() {
                    l.push(' ');
                    l.push_str(&args(vars));
                }
                if let Some(t) = lifetime {
                    l.push(' ');
                    l.push_str(t);
                }
                self.line(depth, &l);
            }
            StmtKind::Error { text } => self.line(depth, text),
        }
    }

    fn generic(&mut self, verb: &str, it: &[Item], clauses: &[Clause], depth: usize, keep_open: bool) {
        // `use pricing (with_vat as list_with_vat, vat as vat_rate)`
        if verb == "use" && it.len() > 1 {
            if let Some(Item::Expr(m)) = it.first() {
                let mut tail = String::new();
                for i in &it[1..] {
                    match i {
                        Item::Expr(e) => tail.push_str(&expr(e)),
                        Item::Kw(k) => tail.push_str(&format!(" {} ", k)),
                        Item::Comma => tail.push_str(", "),
                        _ => {}
                    }
                }
                self.line(depth, &format!("use {} ({})", expr(m), tail));
                return;
            }
        }
        let body = items(it);
        let mut head = verb.to_string();
        if !body.is_empty() {
            head.push(' ');
            head.push_str(&body);
        }
        if clauses.is_empty() {
            self.line(depth, &head);
            return;
        }
        if can_inline(clauses) && !keep_open {
            for c in clauses {
                head.push(' ');
                head.push_str(c.kind.text());
                head.push(' ');
                head.push_str(&inline_stmt(&c.body[0]));
            }
            self.line(depth, &head);
            return;
        }
        let mut pending = head;
        let mut pending_depth = depth;
        for (ci, c) in clauses.iter().enumerate() {
            if pending.is_empty() {
                // the block before closed by this clause's own word (`else`)
                pending.push_str(c.kind.text());
            } else {
                pending.push(' ');
                pending.push_str(c.kind.text());
            }
            self.line(pending_depth, &pending);
            // another clause follows on a line of its own: the last statement of this body is written as a block
            self.last_in_clause = ci + 1 < clauses.len() && c.closer.0 == 2;
            self.body_depth(&c.body, depth);
            self.last_in_clause = false;
            pending = match c.closer.0 {
                1 => "end if".to_string(),
                2 => String::new(),
                _ => "end".to_string(),
            };
            pending_depth = depth;
        }
        // the closing END of the last clause
        self.line(pending_depth, &pending);
    }
}
