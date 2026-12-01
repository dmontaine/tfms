// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Names stage 7: the converter's own rewrites, the ones that no diagnostic of the checker asks for (the checker still accepts the old
//! spelling, so it has nothing to say): a variable named like a statement word of the language (`to = 4`), the `*` comment, `dcount`,
//! and the report of a day number once `$LEGACY_FORMS` is gone.  Each is a pure function from the program's text to the new text
//! (and the edits it made), so the converter runs it where it belongs among its passes.

use crate::convert::{AppliedEdit, Report};
use basic_syntax::lexer::{lex, Tok};
use basic_syntax::walk::{walk_all_exprs, walk_stmts};
use basic_syntax::{parse, BinOp, Expr, StmtKind};
use std::collections::BTreeSet;

/// Apply edits (start, end, replacement) to `text`; the edits must not overlap.
fn apply(text: &str, mut edits: Vec<(usize, usize, String)>) -> String {
    edits.sort_by_key(|e| e.0);
    let mut out = String::with_capacity(text.len() + 16);
    let mut at = 0;
    for (s, e, r) in edits {
        if s < at || e > text.len() || s > e {
            continue;
        }
        out.push_str(&text[at..s]);
        out.push_str(&r);
        at = e;
    }
    out.push_str(&text[at..]);
    out
}

/// Words that stand where an expression may begin: a name written after one of them is a value, not a keyword.
const NOT_AN_END: &[&str] = &[
    "then", "else", "step", "to", "in", "by", "where", "for", "is", "and", "or", "not", "each", "case", "until", "while", "if", "from", "on", "as", "of", "like", "matches", "between", "do",
    "loop", "repeat", "return", "stop", "print", "crt", "display", "call", "go", "goto", "gosub", "select", "readnext", "read", "write", "delete", "open", "input", "let", "using", "with",
    "limit", "catch", "throw", "add", "remove", "end", "next", "any", "every", "no", "regex",
];

/// Can the token end an expression (so that a word written right after it is a keyword of the statement, not a value)?
fn ends_expression(t: &Tok) -> bool {
    match t {
        Tok::Num(_) | Tok::Str(..) | Tok::UStr(_) | Tok::IStr(..) | Tok::At(_) => true,
        Tok::P(c) => matches!(c, ')' | ']' | '}'),
        Tok::Name(n) => !NOT_AN_END.contains(&n.as_str()) && basic_syntax::tables::verb(n).is_none(),
        _ => false,
    }
}

/// A variable that is named like a word that begins no statement of its own (`to = 4`, `in = 5`, `for = 7`) cannot be read as an
/// assignment by the language, so the checker's finding for a reserved name never sees it.  Where a line begins `WORD =`, every
/// place the word stands as a value (not as the keyword of a statement: `for i = 1 to 5`, `for each x in y`) gains `_`.
pub fn statement_words(src: &str) -> (String, Vec<AppliedEdit>) {
    let lexed = lex(src);
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut applied: Vec<AppliedEdit> = Vec::new();
    for w in ["to", "in", "for"] {
        let assigned = lexed.lines.iter().any(|l| {
            l.toks.len() >= 2
                && matches!(&l.toks[0].tok, Tok::Name(n) if n == w)
                && l.toks[0].raw.eq_ignore_ascii_case(w)
                && matches!(&l.toks[1].tok, Tok::P('=') | Tok::Op("+=" | "-=" | ":=" | "*=" | "/="))
                && !matches!(l.toks.get(2).map(|t| &t.tok), Some(Tok::P('=')))
        });
        if !assigned {
            continue;
        }
        let new = format!("{}_", w);
        if lexed.lines.iter().any(|l| l.toks.iter().any(|t| t.raw.eq_ignore_ascii_case(&new))) {
            continue;
        }
        let mut first: Option<(u32, u32)> = None;
        for l in &lexed.lines {
            for (i, t) in l.toks.iter().enumerate() {
                if !matches!(&t.tok, Tok::Name(n) if n == w) || !t.raw.eq_ignore_ascii_case(w) {
                    continue;
                }
                let value = if i == 0 {
                    matches!(l.toks.get(1).map(|x| &x.tok), Some(Tok::P('=') | Tok::Op("+=" | "-=" | ":=" | "*=" | "/=")))
                } else {
                    let p = &l.toks[i - 1].tok;
                    !matches!(p, Tok::Op("..") | Tok::P('.')) && !ends_expression(p)
                };
                if value {
                    edits.push((t.span.start, t.span.end, format!("{}_", t.raw)));
                    first.get_or_insert((t.span.line, t.span.col));
                }
            }
        }
        if let Some((line, col)) = first {
            applied.push(AppliedEdit { code: "B0229", line, col, description: format!("write {}", new), original: w.to_string(), replacement: new });
        }
    }
    if edits.is_empty() {
        return (src.to_string(), applied);
    }
    (apply(src, edits), applied)
}

/// `* a comment` at the start of a statement is `// a comment`.
pub fn star_comments(src: &str) -> (String, Vec<AppliedEdit>) {
    let lexed = lex(src);
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut applied: Vec<AppliedEdit> = Vec::new();
    for l in &lexed.lines {
        let Some(c) = &l.comment else { continue };
        if c.marker == "*" && src.as_bytes().get(c.span.start) == Some(&b'*') {
            edits.push((c.span.start, c.span.start + 1, "//".to_string()));
            applied.push(AppliedEdit { code: "B0184", line: c.span.line, col: c.span.col, description: "write //".into(), original: "*".into(), replacement: "//".into() });
        }
    }
    if edits.is_empty() {
        return (src.to_string(), applied);
    }
    (apply(src, edits), applied)
}

/// `dcount(x, mark)` -> `count(x, mark)` for the four marks; any other delimiter -> `count(split(x, delimiter))`.
pub fn dcount(src: &str) -> (String, Vec<AppliedEdit>) {
    let mut text = src.to_string();
    let mut applied: Vec<AppliedEdit> = Vec::new();
    // (a call inside another one's argument is written on the next round)
    for _round in 0..4 {
        if !text.to_ascii_lowercase().contains("dcount") {
            break;
        }
        let parsed = parse(&text);
        let mut found: Vec<(usize, usize, String, u32, u32)> = Vec::new();
        walk_all_exprs(&parsed.program.body, &mut |_, e| {
            if let Expr::Call(n, args, sp) = e {
                if n == "dcount" && args.len() == 2 {
                    let a = &args[0].span();
                    let b = &args[1].span();
                    let (Some(x), Some(d)) = (text.get(a.start..a.end), text.get(b.start..b.end)) else { return };
                    let mark = d.trim().trim_start_matches('@').to_ascii_lowercase();
                    let rep = match mark.as_str() {
                        "fm" | "vm" | "sm" | "tm" => format!("count({}, {})", x, mark),
                        "am" => format!("count({}, fm)", x),
                        "svm" => format!("count({}, sm)", x),
                        _ => format!("count(split({}, {}))", x, d),
                    };
                    found.push((sp.start, sp.end, rep, sp.line, sp.col));
                }
            }
        });
        found.sort_by_key(|f| f.0);
        // the outermost of nested calls only
        let mut kept: Vec<(usize, usize, String, u32, u32)> = Vec::new();
        for f in found {
            if kept.last().is_some_and(|k| f.0 < k.1) {
                continue;
            }
            kept.push(f);
        }
        if kept.is_empty() {
            break;
        }
        for k in &kept {
            applied.push(AppliedEdit { code: "B0252", line: k.3, col: k.4, description: "write count".into(), original: text.get(k.0..k.1).unwrap_or("").chars().take(60).collect(), replacement: k.2.chars().take(60).collect() });
        }
        text = apply(&text, kept.into_iter().map(|k| (k.0, k.1, k.2)).collect());
    }
    (text, applied)
}

/// With `$LEGACY_FORMS` gone a date is a date, not a count of days: every `+` or `-` that has a date on one side is listed, with its line.
pub fn day_numbers(text: &str) -> Vec<Report> {
    let parsed = parse(text);
    let date_call = |e: &Expr| match e {
        Expr::Call(n, args, _) => match n.as_str() {
            "date" | "today" => true,
            "parse" => matches!(args.get(1), Some(Expr::Str(s, _, _)) if s.eq_ignore_ascii_case("date")),
            "iconv" => matches!(args.get(1), Some(Expr::Str(s, _, _)) if s.to_ascii_uppercase().starts_with('D')),
            _ => false,
        },
        _ => false,
    };
    let mut dates: BTreeSet<String> = BTreeSet::new();
    for _ in 0..3 {
        walk_stmts(&parsed.program.body, &mut |s| {
            if let StmtKind::Assign { target: Expr::Name(n, _), op, value } = &s.kind {
                if op == "=" && is_date(value, &dates, &date_call) {
                    dates.insert(n.clone());
                }
            }
        });
    }
    let mut out = Vec::new();
    walk_all_exprs(&parsed.program.body, &mut |_, e| {
        if let Expr::Binary(BinOp::Add | BinOp::Sub, l, r, sp) = e {
            if is_date(l, &dates, &date_call) || is_date(r, &dates, &date_call) {
                out.push(Report {
                    code: "B0263".into(),
                    line: sp.line,
                    col: sp.col,
                    kind: "day number".into(),
                    why: "a date was a count of days under $LEGACY_FORMS and is a date now: write add_days(d, n) for d + n and days_between(a, b) for a - b, and check what this sum or difference meant".into(),
                });
            }
        }
    });
    out
}

fn is_date(e: &Expr, dates: &BTreeSet<String>, date_call: &dyn Fn(&Expr) -> bool) -> bool {
    match e {
        Expr::Name(n, _) => dates.contains(n),
        Expr::Paren(x, _) => is_date(x, dates, date_call),
        Expr::Binary(BinOp::Add | BinOp::Sub, l, r, _) => is_date(l, dates, date_call) != is_date(r, dates, date_call),
        _ => date_call(e),
    }
}
