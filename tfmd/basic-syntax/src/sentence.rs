// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Names computed in a query sentence (names stage 5, rows 188-191): `execute $'LIST {fname} BY {sort_field}'`.
//!
//! A sentence written in `execute` with `{...}` holes is not "built-up text" when every hole stands where the query language
//! expects a NAME (a file, a field, a saved list): the names are only looked up, never read as code.  A hole where a value goes
//! (`WHERE amount > {lim}`, a quoted text, `LIMIT {n}`) is refused, and the refusal says to pass the value with `using`.  The
//! compiler and the checker both ask [`holes`], so they agree on which is which.

use crate::ast::InterpPart;

/// What the query language expects where a hole stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hole {
    /// The file of the sentence (right after its verb, or after `from`): a name that must be a file of the catalog.
    File,
    /// Any other name (a field, a saved list).
    Name,
    /// A value: a comparison's right side, a quoted text, a list after `in`, a limit.
    Value,
    /// The sentence's own first word: words of the query language are written, never computed.
    Word,
}

/// Words after which the next thing is a value.
const VALUE_AFTER: &[&str] = &["=", "==", "<>", "!=", "<", ">", "<=", ">=", "~=", "~", "like", "matches", "contains", "starts", "ends", "between", "in", "limit", "offset", "top", "skip", "sample"];

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Word(String),
    Sym(String),
    Open,
    Close,
    Comma,
    Lit,
}

fn tokens(text: &str) -> (Vec<Tok>, bool) {
    let cs: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '\'' || c == '"' {
            let q = c;
            i += 1;
            while i < cs.len() && cs[i] != q {
                i += 1;
            }
            if i >= cs.len() {
                // an open quote: the hole is inside a text
                return (out, true);
            }
            i += 1;
            out.push(Tok::Lit);
        } else if c.is_alphanumeric() || c == '_' || c == '\0' || c == '.' {
            let s = i;
            while i < cs.len() && (cs[i].is_alphanumeric() || matches!(cs[i], '_' | '\0' | '.' | '-')) {
                i += 1;
            }
            out.push(Tok::Word(cs[s..i].iter().collect::<String>().to_ascii_lowercase()));
        } else if c == '(' || c == '[' {
            out.push(Tok::Open);
            i += 1;
        } else if c == ')' || c == ']' {
            out.push(Tok::Close);
            i += 1;
        } else if c == ',' {
            out.push(Tok::Comma);
            i += 1;
        } else {
            let s = i;
            while i < cs.len() && !cs[i].is_alphanumeric() && !cs[i].is_whitespace() && !matches!(cs[i], '_' | '\0' | '\'' | '"' | '(' | ')' | '[' | ']' | ',') {
                i += 1;
            }
            if i == s {
                i += 1;
            }
            out.push(Tok::Sym(cs[s..i].iter().collect()));
        }
    }
    (out, false)
}

/// The role of a hole that follows `before` (the sentence so far, earlier holes written as NUL).
fn role(before: &str) -> Hole {
    let (toks, in_quote) = tokens(before);
    if in_quote {
        return Hole::Value;
    }
    // a hole glued to the end of a word is a part of that word: a name's fragment
    if before.chars().last().is_some_and(|c| c.is_alphanumeric() || c == '_') {
        return Hole::Name;
    }
    // the words and brackets before the hole say whether a value is due
    let mut value_next = false;
    let mut between = false;
    let mut lists: Vec<bool> = Vec::new();
    let mut prev_in = false;
    for t in &toks {
        match t {
            Tok::Word(w) => {
                value_next = VALUE_AFTER.contains(&w.as_str());
                if w == "between" {
                    between = true;
                } else if w == "and" && between {
                    between = false;
                    value_next = true;
                }
                prev_in = w == "in";
            }
            Tok::Sym(s) => {
                value_next = VALUE_AFTER.contains(&s.as_str());
                prev_in = false;
            }
            Tok::Open => {
                lists.push(prev_in);
                value_next = prev_in;
                prev_in = false;
            }
            Tok::Comma => {
                value_next = lists.last().copied().unwrap_or(false);
                prev_in = false;
            }
            Tok::Close => {
                lists.pop();
                value_next = false;
                prev_in = false;
            }
            Tok::Lit => {
                value_next = false;
                prev_in = false;
            }
        }
    }
    if toks.is_empty() {
        return Hole::Word;
    }
    if value_next {
        return Hole::Value;
    }
    match toks.last() {
        Some(Tok::Word(w)) if toks.len() == 1 || w == "from" || w == "join" || w == "into" => Hole::File,
        _ => Hole::Name,
    }
}

/// The role of each `{...}` hole of an interpolated sentence, in order.
pub fn holes(parts: &[InterpPart]) -> Vec<Hole> {
    let mut before = String::new();
    let mut out = Vec::new();
    for p in parts {
        match p {
            InterpPart::Text(t) => before.push_str(t),
            InterpPart::Expr(_) => {
                out.push(role(&before));
                before.push('\0');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roles(sentence: &str) -> Vec<Hole> {
        // each `@` stands for a hole
        let mut parts = Vec::new();
        for (i, piece) in sentence.split('@').enumerate() {
            if i > 0 {
                parts.push(InterpPart::Expr(crate::ast::Expr::Name("x".into(), crate::ast::Span::default())));
            }
            parts.push(InterpPart::Text(piece.to_string()));
        }
        holes(&parts)
    }

    #[test]
    fn names_and_values_are_told_apart() {
        assert_eq!(roles("LIST @ BY @"), vec![Hole::File, Hole::Name]);
        assert_eq!(roles("LIST orders @ @ BY @"), vec![Hole::Name, Hole::Name, Hole::Name]);
        assert_eq!(roles("LIST orders WHERE @ > @"), vec![Hole::Name, Hole::Value]);
        assert_eq!(roles("LIST orders WHERE status = '@'"), vec![Hole::Value]);
        assert_eq!(roles("LIST orders WHERE amount BETWEEN @ AND @ AND @ = 1"), vec![Hole::Value, Hole::Value, Hole::Name]);
        assert_eq!(roles("LIST orders WHERE status IN (@, @) BY @"), vec![Hole::Value, Hole::Value, Hole::Name]);
        assert_eq!(roles("LIST orders WHERE status IN [@, @] BY @"), vec![Hole::Value, Hole::Value, Hole::Name]);
        assert_eq!(roles("LIST orders LIMIT @"), vec![Hole::Value]);
        assert_eq!(roles("@ orders"), vec![Hole::Word]);
        assert_eq!(roles("LIST orders FROM @"), vec![Hole::File]);
    }
}
