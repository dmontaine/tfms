// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! W0, no terminal applications (names table `shared/w0-no-terminal-names.md`, rows T4 and T5): every terminal statement,
//! function, `@` name and screen position is the compile error B0276.  WebMV is used through the web and the API, so a
//! program gets its input from its parameters, the records it reads and a form's values.

use crate::checks::mk;
use crate::diag::Diagnostic;
use basic_syntax::codes::Severity;
use basic_syntax::Span;

/// What a person is told to do instead, also the reason the converter gives for a line it leaves for a person.
pub const WHY: &str = "WebMV has no terminal: a value the program needs becomes a parameter (`--arg` / a job's args / an API call); a person's answer becomes a form";

/// The message of a program that is a screen as a whole (said once per program by `wmv basic convert`).
pub const SCREEN_PROGRAM: &str = "this program is a screen: rebuild it as a form";

/// The statement, function or `@` name in the words of a person who has not met it.
fn what(name: &str) -> &'static str {
    match name {
        "data" | "cleardata" => "answers stacked for keyboard input",
        "prompt" => "the keyboard input prompt",
        "screen" | "save.screen" | "restore.screen" => "a screen",
        "echo" => "terminal echo",
        "break" | "set.break.handler" | "remove.break.handler" => "the terminal's break key",
        "terminfo" => "the terminal's description",
        "crtwide" | "crthigh" => "the terminal's size",
        "term.type" | "tty" => "the terminal's kind",
        "data.pending" => "stacked keyboard answers",
        "sys.bell" => "the terminal's bell",
        _ => "keyboard input",
    }
}

fn shown(name: &str) -> String {
    basic_syntax::tables::spelled(name).to_uppercase()
}

fn diag(file: &str, span: Span, text: String) -> Diagnostic {
    let mut d = mk(file, span, "B0276", Severity::Error, format!("{}: WebMV has no terminal. A value the program needs is a parameter (`subroutine name(a, b)`), a person's answer is a form", text));
    d.fix_declined = Some(WHY.to_string());
    d
}

/// B0276 for a terminal statement (`input`, `data`, `screen` ...).
pub fn statement(file: &str, span: Span, verb: &str) -> Diagnostic {
    diag(file, span, format!("{} ({}) is not part of WebMV", shown(verb), what(verb)))
}

/// B0276 for a terminal function (`keyin()` ...).
pub fn function(file: &str, span: Span, name: &str) -> Diagnostic {
    diag(file, span, format!("{}() ({}) is not part of WebMV", shown(name), what(name)))
}

/// B0276 for a terminal `@` name (`@crtwide` ...).
pub fn at_name(file: &str, span: Span, name: &str) -> Diagnostic {
    diag(file, span, format!("@{} ({}) is not part of WebMV", shown(name), what(name)))
}

/// B0276 for a screen position `@(x, y)` or `@(-n)`.
pub fn position(file: &str, span: Span) -> Diagnostic {
    diag(file, span, "@(x, y) (a screen position) is not part of WebMV".to_string())
}

/// Does this B0276 finding make the program a screen (a position on a screen, a SCREEN dialogue, a saved screen)?
pub fn is_screen_use(message: &str) -> bool {
    message.contains("a screen position") || message.contains("(a screen)")
}
