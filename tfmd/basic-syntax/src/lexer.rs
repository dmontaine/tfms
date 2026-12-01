// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The lexer: source text to logical lines of tokens.  A logical line joins physical lines joined by
//! `~` or a trailing comma.  Comments are kept (the formatter writes them back).

use crate::ast::{ParseError, Removed, Span, TextEdit};

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    /// A name folded to lower case (ASCII only; other characters are kept so the checker can refuse them).
    Name(String),
    Num(String),
    Str(String, char),
    /// A string with no closing delimiter.
    UStr(String),
    /// An interpolated string `$'... {expr} ...'` (text between the quotes, braces unprocessed, and the delimiter).
    IStr(String, char),
    /// `@name`, without the `@`.
    At(String),
    /// `$name` at the start of a line and the rest of the line, trimmed.
    Dir(String, String),
    /// One punctuation character.  Multi-character operators are combined by the parser where the
    /// characters touch, because `<` and `>` also bracket field references.
    P(char),
    /// `**` `//` `->` `..` `::` `+=` `-=` `*=` `/=` `:=`.
    Op(&'static str),
    Bad(char),
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
    /// White space (or the start of the line) came before this token.
    pub space_before: bool,
    /// The token's text as written (names keep their case).
    pub raw: String,
}

#[derive(Clone, Debug)]
pub struct LineComment {
    pub marker: String,
    pub text: String,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub toks: Vec<Token>,
    pub comment: Option<LineComment>,
    pub first_line: u32,
    pub blank_before: bool,
}

pub struct Lexed {
    pub lines: Vec<Line>,
    pub errors: Vec<ParseError>,
    /// Old comment spellings (`!`, `;*`, a trailing `rem`) and a `//` that used to divide.
    pub removed: Vec<Removed>,
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || (!c.is_ascii() && c.is_alphabetic())
}
fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '$' | '%' | '_') || (!c.is_ascii() && c.is_alphanumeric())
}

pub fn lex(src: &str) -> Lexed {
    let src_trim = src.strip_prefix('\u{feff}').unwrap_or(src);
    let bom = src.len() - src_trim.len();
    let mut lines: Vec<Line> = Vec::new();
    let mut errors = Vec::new();
    let mut removed: Vec<Removed> = Vec::new();
    let mut cur: Option<Line> = None;
    let mut continuing = false;
    let mut pending_blank = false;
    let mut offset = bom;
    for (idx, phys) in src_trim.split('\n').enumerate() {
        let line_no = idx as u32 + 1;
        let base = offset;
        offset += phys.len() + 1;
        let text = phys.strip_suffix('\r').unwrap_or(phys);
        let mut body = text;
        let mut tilde = false;
        let trimmed = body.trim_end();
        if trimmed.ends_with('~') {
            body = &trimmed[..trimmed.len() - 1];
            tilde = true;
        }
        if !continuing {
            cur = Some(Line { toks: Vec::new(), comment: None, first_line: line_no, blank_before: pending_blank });
        }
        let line = cur.as_mut().expect("line in progress");
        lex_physical(body, base, line_no, 0, continuing, line, &mut errors, &mut removed);
        // a trailing comma continues the line, even when `;*` and a comment follow it
        let comma_end = line.toks.iter().rev().find(|t| t.tok != Tok::P(';')).is_some_and(|t| t.tok == Tok::P(','));
        continuing = tilde || comma_end;
        if comma_end {
            while matches!(line.toks.last(), Some(Token { tok: Tok::P(';'), .. })) {
                line.toks.pop();
            }
        }
        if continuing {
            continue;
        }
        let done = cur.take().expect("line in progress");
        if done.toks.is_empty() && done.comment.is_none() {
            pending_blank = true;
        } else {
            pending_blank = false;
            lines.push(done);
        }
    }
    if let Some(done) = cur.take() {
        if !done.toks.is_empty() || done.comment.is_some() {
            lines.push(done);
        }
    }
    Lexed { lines, errors, removed }
}

/// Lex the text of one expression found inside an interpolated string: `base` is its byte offset in the
/// whole source, `col0` the columns before it on its line.  The result is one logical line.
/// The source with every name `from` written as `to`, for each pair (the names of a used module under the names the program gives them:
/// `use pricing (with_vat as list_with_vat)`).  Strings, comments and the words after a dot of a member stay as they are.
pub fn rename_names(src: &str, pairs: &[(String, String)]) -> String {
    if pairs.is_empty() {
        return src.to_string();
    }
    let lexed = lex(src);
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for l in &lexed.lines {
        for t in &l.toks {
            if let Tok::Name(_) = &t.tok {
                // a run of letters and dots is one token (`x..with_vat`): each part of it that is a name to rename
                let mut changed = false;
                let parts: Vec<String> = t
                    .raw
                    .split('.')
                    .map(|seg| match pairs.iter().find(|(from, _)| seg.eq_ignore_ascii_case(from)) {
                        Some((_, to)) => {
                            changed = true;
                            to.clone()
                        }
                        None => seg.to_string(),
                    })
                    .collect();
                if changed {
                    edits.push((t.span.start, t.span.end, parts.join(".")));
                }
            }
        }
    }
    edits.sort_by_key(|e| e.0);
    let mut out = String::with_capacity(src.len());
    let mut at = 0usize;
    for (s, e, to) in edits {
        if s < at || e > src.len() {
            continue;
        }
        out.push_str(&src[at..s]);
        out.push_str(&to);
        at = e;
    }
    out.push_str(&src[at..]);
    out
}

pub fn lex_fragment(text: &str, base: usize, line_no: u32, col0: u32, errors: &mut Vec<ParseError>) -> Line {
    let mut line = Line { toks: Vec::new(), comment: None, first_line: line_no, blank_before: false };
    let mut dropped = Vec::new();
    lex_physical(text, base, line_no, col0, true, &mut line, errors, &mut dropped);
    line
}

/// Can a `//` after this token have been an integer division (an operand just before it)?
fn operand_end(t: Option<&Token>) -> bool {
    matches!(t.map(|t| &t.tok), Some(Tok::Name(_) | Tok::Num(_) | Tok::Str(..) | Tok::At(_) | Tok::P(')') | Tok::P(']') | Tok::P('}')))
}

#[allow(clippy::too_many_arguments)]
fn lex_physical(text: &str, base: usize, line_no: u32, col0: u32, continuing: bool, line: &mut Line, errors: &mut Vec<ParseError>, removed: &mut Vec<Removed>) {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let n = chars.len();
    let mut i = 0usize;
    let mut stmt_start = !continuing;
    let mut at_line_start = !continuing;
    let mut space = true;
    let byte_at = |i: usize| -> usize { if i < n { chars[i].0 } else { text.len() } };
    let span_of = |a: usize, b: usize| -> Span { Span { start: base + byte_at(a), end: base + byte_at(b), line: line_no, col: col0 + a as u32 + 1 } };
    while i < n {
        let c = chars[i].1;
        if c == ' ' || c == '\t' || c == '\x0c' {
            i += 1;
            space = true;
            continue;
        }
        if stmt_start && (c == '*' || c == '!') {
            let end = n;
            if line.comment.is_none() {
                let t: String = chars[i + 1..end].iter().map(|x| x.1).collect();
                let after_semi = matches!(line.toks.last(), Some(Token { tok: Tok::P(';'), .. }));
                let has_code = line.toks.iter().any(|t| t.tok != Tok::P(';'));
                // `;*` and `;!` after code are the old trailing comment: `//` is the one form now
                if after_semi && has_code {
                    let semi = line.toks.last().expect("semicolon").span;
                    let sp = span_of(i, end);
                    removed.push(Removed {
                        code: "B0184",
                        span: Span { start: semi.start, end: sp.start + c.len_utf8(), line: semi.line, col: semi.col },
                        message: format!("`;{}` as a trailing comment is removed: write `//` after the code", c),
                        edits: vec![TextEdit { start: semi.start, end: sp.start + c.len_utf8(), replacement: "//".into() }],
                        why_not: None,
                        warning: false,
                    });
                    line.comment = Some(LineComment { marker: "//".into(), text: t, span: Span { start: semi.start, end: sp.end, line: semi.line, col: semi.col } });
                } else if c == '!' {
                    let sp = span_of(i, i + 1);
                    removed.push(Removed {
                        code: "B0184",
                        span: sp,
                        message: "`!` as a comment is removed: start the comment with `*` (or `rem`)".into(),
                        edits: vec![TextEdit { start: sp.start, end: sp.end, replacement: "*".into() }],
                        why_not: None,
                        warning: false,
                    });
                    line.comment = Some(LineComment { marker: "*".into(), text: t, span: span_of(i, end) });
                } else {
                    line.comment = Some(LineComment { marker: if has_code { "//".into() } else { c.to_string() }, text: t, span: span_of(i, end) });
                }
            }
            return;
        }
        // `//` starts a comment (it was integer division: `idiv(a, b)` is the one spelling now), except after COMMON,
        // where it still names the unnamed common block
        if c == '/' && i + 1 < n && chars[i + 1].1 == '/' && !(line.toks.len() == 1 && matches!(&line.toks[0].tok, Tok::Name(w) if w == "common")) {
            if line.comment.is_none() {
                let t: String = chars[i + 2..n].iter().map(|x| x.1).collect();
                let has_code = !line.toks.is_empty();
                if has_code && operand_end(line.toks.last()) {
                    let tail = t.trim();
                    let mut cs = tail.chars();
                    // `a // 2` and `a // (b + c)` read like a division; a word after `//` (`x = 1 // total`) is an ordinary
                    // comment.  The converter never rewrites a `//`: since batch 2a it IS the comment, and rewriting would
                    // turn real comments into division; it reports the line for a person.
                    let single_operand = !tail.is_empty() && !tail.chars().any(|c| c.is_whitespace()) && cs.next().is_some_and(|c| c.is_ascii_digit() || c == '(');
                    if single_operand {
                        let sp = span_of(i, i + 2);
                        removed.push(Removed {
                            code: "B0192",
                            span: sp,
                            message: "this `//` starts a comment now; it used to be integer division: write idiv(a, b) if division was meant".into(),
                            edits: vec![],
                            why_not: Some("a person must say whether this was a division or a comment".into()),
                            warning: true,
                        });
                    }
                }
                line.comment = Some(LineComment { marker: if has_code { "//".into() } else { "*".into() }, text: t, span: span_of(i, n) });
            }
            return;
        }
        // an interpolated string: `$'... {expr} ...'` or `$"..."` (`$` is not otherwise legal before a quote)
        if c == '$' && i + 1 < n && (chars[i + 1].1 == '\'' || chars[i + 1].1 == '"') {
            let q = chars[i + 1].1;
            let mut j = i + 2;
            let mut t = String::new();
            while j < n {
                if chars[j].1 == q {
                    if j + 1 < n && chars[j + 1].1 == q {
                        t.push(q);
                        j += 2;
                        continue;
                    }
                    break;
                }
                t.push(chars[j].1);
                j += 1;
            }
            let raw: String = chars[i..(j + 1).min(n)].iter().map(|x| x.1).collect();
            if j >= n {
                errors.push(ParseError { code: "B0002", span: span_of(i, n), message: "unclosed string: the closing delimiter is missing on this line".into() });
                line.toks.push(Token { tok: Tok::UStr(t), span: span_of(i, n), space_before: space, raw });
                i = n;
            } else {
                line.toks.push(Token { tok: Tok::IStr(t, q), span: span_of(i, j + 1), space_before: space, raw });
                i = j + 1;
            }
            stmt_start = false;
            at_line_start = false;
            space = false;
            continue;
        }
        if c == '$' && stmt_start && at_line_start && line.toks.is_empty() {
            let mut j = i + 1;
            while j < n && is_name_char(chars[j].1) {
                j += 1;
            }
            let name: String = chars[i + 1..j].iter().map(|x| x.1).collect::<String>().to_ascii_lowercase();
            let name = crate::tables::canonical(&name).map(String::from).unwrap_or(name);
            let mut rest: String = chars[j..n].iter().map(|x| x.1).collect();
            // a trailing `;*` or `;!` comment on a directive line
            // the new trailing comment `//` on a directive line
            if let Some(p) = rest.find(" //") {
                let ctext = rest[p + 3..].to_string();
                if line.comment.is_none() {
                    line.comment = Some(LineComment { marker: "//".into(), text: ctext, span: span_of(j, n) });
                }
                rest.truncate(p);
            } else if let Some(p) = rest.find(";*").or_else(|| rest.find(";!")) {
                let ctext = rest[p + 2..].to_string();
                if line.comment.is_none() {
                    let sp = span_of(j, n);
                    let from = base + byte_at(j) + p;
                    removed.push(Removed {
                        code: "B0184",
                        span: Span { start: from, end: from + 2, line: sp.line, col: sp.col + rest[..p].chars().count() as u32 },
                        message: "`;*` as a trailing comment is removed: write `//` after the code".into(),
                        edits: vec![TextEdit { start: from, end: from + 2, replacement: "//".into() }],
                        why_not: None,
                        warning: false,
                    });
                    line.comment = Some(LineComment { marker: "//".into(), text: ctext, span: sp });
                }
                rest.truncate(p);
            }
            let raw: String = chars[i..n].iter().map(|x| x.1).collect();
            line.toks.push(Token { tok: Tok::Dir(name, rest.trim().to_string()), span: span_of(i, n), space_before: space, raw });
            return;
        }
        let start = i;
        let tok;
        if c == ';' {
            i += 1;
            line.toks.push(Token { tok: Tok::P(';'), span: span_of(start, i), space_before: space, raw: ";".into() });
            stmt_start = true;
            at_line_start = false;
            space = false;
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && i + 1 < n && chars[i + 1].1.is_ascii_digit()) {
            let mut j = i;
            if c == '0' && j + 2 < n + 0 && (chars[j + 1].1 == 'x' || chars[j + 1].1 == 'X') && chars.get(j + 2).is_some_and(|x| x.1.is_ascii_hexdigit()) {
                j += 2;
                while j < n && chars[j].1.is_ascii_hexdigit() {
                    j += 1;
                }
            } else {
                while j < n && chars[j].1.is_ascii_digit() {
                    j += 1;
                }
                if j < n && chars[j].1 == '.' && j + 1 < n && chars[j + 1].1.is_ascii_digit() {
                    j += 1;
                    while j < n && chars[j].1.is_ascii_digit() {
                        j += 1;
                    }
                } else if c == '.' {
                    j = i + 1;
                    while j < n && chars[j].1.is_ascii_digit() {
                        j += 1;
                    }
                }
            }
            let t: String = chars[i..j].iter().map(|x| x.1).collect();
            let int_digits = t.split('.').next().map(|s| s.len()).unwrap_or(0);
            if !t.starts_with("0x") && !t.starts_with("0X") && int_digits > 15 {
                errors.push(ParseError { code: "B0010", span: span_of(i, j), message: format!("numeric literal {} has more than 15 integer digits", t) });
            }
            i = j;
            tok = Tok::Num(t);
            let label_pos = at_line_start && line.toks.is_empty();
            line.toks.push(Token { tok, span: span_of(start, i), space_before: space, raw: chars[start..i].iter().map(|x| x.1).collect() });
            space = false;
            if label_pos {
                // a numeric label: the statement may follow on the same line
                stmt_start = true;
            } else {
                stmt_start = false;
            }
            at_line_start = false;
            continue;
        }
        if c == '@' && i + 1 < n && chars[i + 1].1.is_ascii_alphabetic() {
            let mut j = i + 1;
            while j < n && (chars[j].1.is_ascii_alphanumeric() || matches!(chars[j].1, '.' | '$' | '_' | '%')) {
                j += 1;
            }
            let t: String = chars[i + 1..j].iter().map(|x| x.1).collect();
            i = j;
            line.toks.push(Token { tok: Tok::At(t.to_ascii_lowercase()), span: span_of(start, i), space_before: space, raw: format!("@{}", t) });
            stmt_start = false;
            at_line_start = false;
            space = false;
            continue;
        }
        // system-catalogue routine names start with `!` or `_`: `call !sort(...)`, `function !child(n)`
        let sys_name = (c == '!' || c == '_')
            && i + 1 < n
            && is_name_char(chars[i + 1].1)
            && matches!(line.toks.last(), Some(Token { tok: Tok::Name(w), .. }) if matches!(w.as_str(), "call" | "subroutine" | "function" | "gosub" | "deffun"));
        if is_name_start(c) || sys_name || (c == '$' && i + 1 < n && is_name_char(chars[i + 1].1)) {
            let mut j = i + 1;
            while j < n && is_name_char(chars[j].1) {
                j += 1;
            }
            let t: String = chars[i..j].iter().map(|x| x.1).collect();
            let lower = t.to_ascii_lowercase();
            if lower == "rem" && !(j < n && chars[j].1 == '(') {
                let ctext: String = chars[j..n].iter().map(|x| x.1).collect();
                if line.comment.is_none() {
                    let has_code = line.toks.iter().any(|t| t.tok != Tok::P(';'));
                    if has_code {
                        // a trailing REM is the old form: `//` is the one spelling after code
                        let from = match line.toks.last() {
                            Some(Token { tok: Tok::P(';'), span, .. }) => *span,
                            _ => span_of(i, i + 3),
                        };
                        let end = span_of(i, i + 3).end;
                        removed.push(Removed {
                            code: "B0184",
                            span: Span { start: from.start, end, line: from.line, col: from.col },
                            message: "`rem` after code is removed: write `//` after the code".into(),
                            edits: vec![TextEdit { start: from.start, end, replacement: "//".into() }],
                            why_not: None,
                            warning: false,
                        });
                        line.comment = Some(LineComment { marker: "//".into(), text: ctext, span: span_of(i, n) });
                    } else {
                        line.comment = Some(LineComment { marker: "rem".into(), text: ctext, span: span_of(i, n) });
                    }
                }
                return;
            }
            let is_label = at_line_start && line.toks.is_empty() && j < n && chars[j].1 == ':' && !(j + 1 < n && matches!(chars[j + 1].1, ':' | '='));
            i = j;
            // a built-in spelled with `_` (`date_add`) is the machine's canonical name (`date.add`); see `tables::DOTTED_BUILTINS`
            let lower = crate::tables::canonical(&lower).map(String::from).unwrap_or(lower);
            line.toks.push(Token { tok: Tok::Name(lower), span: span_of(start, i), space_before: space, raw: t });
            space = false;
            at_line_start = false;
            if is_label {
                let cs = i;
                i += 1;
                line.toks.push(Token { tok: Tok::P(':'), span: span_of(cs, i), space_before: false, raw: ":".into() });
                stmt_start = true;
            } else {
                stmt_start = false;
            }
            continue;
        }
        if c == '\'' || c == '"' || c == '\\' {
            // a doubled quote inside the string is one quote of the text (`'O''Brien'`), as in the query language;
            // a backslash string is removed (B0210: it still lexes, so the checker and the converter can name it)
            let mut j = i + 1;
            let mut t = String::new();
            while j < n {
                if chars[j].1 == c {
                    if c != '\\' && j + 1 < n && chars[j + 1].1 == c {
                        t.push(c);
                        j += 2;
                        continue;
                    }
                    break;
                }
                t.push(chars[j].1);
                j += 1;
            }
            let raw: String = chars[i..(j + 1).min(n)].iter().map(|x| x.1).collect();
            if j >= n {
                errors.push(ParseError { code: "B0002", span: span_of(i, n), message: "unclosed string: the closing delimiter is missing on this line".into() });
                i = n;
                line.toks.push(Token { tok: Tok::UStr(t), span: span_of(start, n), space_before: space, raw });
            } else {
                i = j + 1;
                line.toks.push(Token { tok: Tok::Str(t, c), span: span_of(start, i), space_before: space, raw });
            }
            stmt_start = false;
            at_line_start = false;
            space = false;
            continue;
        }
        // operators and punctuation
        let next = if i + 1 < n { Some(chars[i + 1].1) } else { None };
        let two: Option<&'static str> = match (c, next) {
            ('*', Some('*')) => Some("**"),
            ('/', Some('/')) if line.toks.len() == 1 && matches!(&line.toks[0].tok, Tok::Name(w) if w == "common") => Some("//"),
            ('-', Some('>')) => Some("->"),
            // `..` after something that is not a name (`f(x)..g`, `order.lines[1]..count`); inside a name it is part of the name
            ('.', Some('.')) => Some(".."),
            (':', Some(':')) => Some("::"),
            ('+', Some('=')) => Some("+="),
            ('-', Some('=')) => Some("-="),
            ('*', Some('=')) => Some("*="),
            ('/', Some('=')) => Some("/="),
            (':', Some('=')) => Some(":="),
            _ => None,
        };
        let raw;
        if let Some(op) = two {
            i += 2;
            tok = Tok::Op(op);
            raw = op.to_string();
        } else if "+-*/^=<>#&!:,()[]{}~_.".contains(c) || c == '@' {
            i += 1;
            tok = Tok::P(c);
            raw = c.to_string();
        } else {
            i += 1;
            errors.push(ParseError { code: "B0011", span: span_of(start, i), message: format!("illegal character {:?}", c) });
            tok = Tok::Bad(c);
            raw = c.to_string();
        }
        line.toks.push(Token { tok, span: span_of(start, i), space_before: space, raw });
        stmt_start = false;
        at_line_start = false;
        space = false;
    }
}
