// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The reference entries hover shows.  Everything is read from `describe`'s own sources: the statement and function
//! tables, the structured-statement syntax lines, the removed forms and their replacements and the diagnostic codes
//! come from basic-check and basic-syntax, and the signature, one-line meaning and example of each name come from
//! `basic_check::reference` (the table `tfmd basic describe --json` prints), so the editor and the JSON agree.

use basic_check::describe;
use basic_syntax::tables;

pub use basic_check::reference::{Entry, FUNCTIONS, STATEMENTS};

fn entry<'a>(list: &'a [Entry], name: &str) -> Option<&'a Entry> {
    list.iter().find(|e| e.name == name)
}

fn fence(code: &str) -> String {
    format!("```tfmd-basic\n{}\n```", code.trim_end())
}

fn entry_text(kind: &str, e: &Entry) -> String {
    format!("**{}** - {}\n\n{}\n\n{}\n\nExample:\n\n{}", tables::spelled(e.name), kind, fence(e.signature), e.line, fence(e.example))
}

/// The hover text of a statement word (lower case): its entry, with what `describe` holds about it.
pub fn statement_hover(name: &str) -> Option<String> {
    if let Some(r) = describe::explain_removed(name) {
        if tables::statement_status(name) == "removed" {
            return Some(format!("**{}** - removed statement\n\n{}", name, r.trim_end()));
        }
    }
    let v = tables::verb(name);
    let structured = tables::STRUCTURED.iter().find(|(n, _)| *n == name);
    if v.is_none() && structured.is_none() && entry(STATEMENTS, name).is_none() {
        return None;
    }
    let mut s = String::new();
    if let Some(e) = entry(STATEMENTS, name) {
        s.push_str(&entry_text("statement", e));
    } else if let Some((n, syntax)) = structured {
        s.push_str(&format!("**{}** - statement\n\n{}", n, fence(syntax)));
    } else {
        s.push_str(&format!("**{}** - statement", name));
    }
    if let Some(v) = v {
        s.push_str(&format!("\n\nCategory: {}.", v.category));
        let kws: Vec<&str> = v.keywords.split(' ').filter(|k| !k.is_empty()).collect();
        if !kws.is_empty() {
            s.push_str(&format!(" Keywords: {}.", kws.join(", ")));
        }
        if v.needs_clause() {
            s.push_str(" Needs a THEN or an ELSE clause.");
        } else if v.takes_clauses() {
            s.push_str(" Takes THEN / ELSE / LOCKED / ON ERROR clauses.");
        }
        match tables::statement_status(name) {
            "not_yet_available" => s.push_str("\n\nNot yet available: it parses, and stops the run with `sys.feature.not_yet_available` when reached."),
            "removed" => s.push_str("\n\nRemoved."),
            _ => {}
        }
    }
    Some(s)
}

/// The hover text of a function name (lower case).
pub fn function_hover(name: &str) -> Option<String> {
    let status = tables::function_status(name);
    let known = tables::FUNCTIONS.contains(&name) || tables::REMOVED_FUNCTIONS_2A.iter().any(|(n, _)| *n == name);
    if !known {
        return None;
    }
    if status == "removed" {
        let r = describe::explain_removed(name).unwrap_or_default();
        return Some(format!("**{}** - removed function\n\n{}", name, r.trim_end()));
    }
    let mut s = match entry(FUNCTIONS, name) {
        Some(e) => entry_text("function", e),
        None => format!("**{}** - function\n\n{}", name, fence(&format!("{}(...)", name))),
    };
    if status == "not_yet_available" {
        s.push_str("\n\nNot yet available: a program that reaches it stops with `sys.feature.not_yet_available`.");
    }
    Some(s)
}

/// The explanation of a diagnostic code, as markdown.
pub fn code_hover(code: &str) -> Option<String> {
    let c = basic_check::codes::lookup(code)?;
    let mut s = format!("**{}** ({}): {}\n\n{}", c.code, c.severity.text(), c.title, basic_check::codes::with_cli(c.explanation));
    if !c.bad.is_empty() {
        s.push_str(&format!("\n\nExample that produces it:\n\n{}\n\nCorrected:\n\n{}", fence(c.bad), fence(c.good)));
    }
    s.push_str(&format!("\n\n`{}`", explain_command(c.code)));
    Some(s)
}

/// The command that prints the same explanation.
pub fn explain_command(code: &str) -> String {
    format!("{} explain {}", basic_check::codes::CLI, code)
}

/// Does `w` look like a diagnostic code (`B` and four digits)?
pub fn is_code(w: &str) -> bool {
    let b = w.as_bytes();
    b.len() == 5 && (b[0] == b'B' || b[0] == b'b') && b[1..].iter().all(|c| c.is_ascii_digit())
}
