// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Structured diagnostics, as the compiler's: file, line, column, a stable code, severity, a
//! message and, where there is one, a fix written in words.

use crate::loc;
use auth::jx;
use text::json::Json;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sev {
    Error,
    Warning,
}

impl Sev {
    pub fn name(self) -> &'static str {
        match self {
            Sev::Error => "error",
            Sev::Warning => "warning",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Diag {
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub code: &'static str,
    pub severity: Sev,
    pub message: String,
    pub fix: Option<String>,
    /// The source line of a program diagnostic, for the terminal form.
    pub snippet: Option<basic_check::diag::Snippet>,
    /// The id of the form control the diagnostic is about (W2b: the designer shows it at that control), when it is about one.
    pub control: Option<String>,
}

impl Diag {
    /// A diagnostic at a byte offset of `text`.
    pub fn at(file: &str, text: &str, at: usize, code: &'static str, message: impl Into<String>) -> Diag {
        let (line, column) = loc::line_col(text, at);
        Diag { file: file.to_string(), line, column, code, severity: Sev::Error, message: message.into(), fix: None, snippet: None, control: None }
    }

    /// A diagnostic about a whole file (position 1:1).
    pub fn file(file: &str, code: &'static str, message: impl Into<String>) -> Diag {
        Diag { file: file.to_string(), line: 1, column: 1, code, severity: Sev::Error, message: message.into(), fix: None, snippet: None, control: None }
    }

    /// Names the form control the diagnostic is about.
    pub fn control(mut self, id: impl Into<String>) -> Diag {
        self.control = Some(id.into());
        self
    }

    pub fn fix(mut self, f: impl Into<String>) -> Diag {
        self.fix = Some(f.into());
        self
    }

    pub fn warning(mut self) -> Diag {
        self.severity = Sev::Warning;
        self
    }

    pub fn is_error(&self) -> bool {
        self.severity == Sev::Error
    }

    pub fn text(&self) -> String {
        let mut s = format!("{}:{}:{}: {}[{}]: {}", self.file, self.line, self.column, self.severity.name(), self.code, self.message);
        if let Some(f) = &self.fix {
            s.push_str(&format!("\n    fix: {}", f));
        }
        s
    }

    /// The terminal form: `error[CODE]: message`, ` --> file:line:column`, the source line with a caret under the span
    /// (when the diagnostic has one) and `help:` with the fix.  `--json` keeps [`Diag::to_json`].
    pub fn terminal(&self) -> String {
        let mut s = format!("{}[{}]: {}\n", self.severity.name(), self.code, self.message);
        let w = self.line.to_string().len().max(1);
        s.push_str(&format!("{:>w$}--> {}:{}:{}\n", "", self.file, self.line, self.column, w = w));
        if let Some(sn) = &self.snippet {
            s.push_str(&format!("{:>w$} |\n{:>w$} | {}\n{:>w$} | {}{}\n", "", self.line, sn.text, "", " ".repeat(sn.col), "^".repeat(sn.width), w = w));
        }
        if let Some(f) = &self.fix {
            s.push_str(&format!("help: {}\n", f));
        }
        s
    }

    pub fn to_json(&self) -> Json {
        let mut m = vec![
            ("file", jx::s(&self.file)),
            ("line", jx::n(self.line as u64)),
            ("column", jx::n(self.column as u64)),
            ("code", jx::s(self.code)),
            ("severity", jx::s(self.severity.name())),
            ("message", jx::s(&self.message)),
            ("fix", self.fix.as_deref().map_or(Json::Null, jx::s)),
        ];
        if let Some(c) = &self.control {
            m.push(("control", jx::s(c)));
        }
        jx::obj(m)
    }

    /// A program diagnostic of the compiler, in this shape (file is given as the project path).
    pub fn from_basic(d: &basic_check::Diagnostic, project_path: &str) -> Diag {
        Diag {
            file: project_path.to_string(),
            line: d.line,
            column: d.col,
            code: d.code,
            severity: if matches!(d.severity, basic_syntax::codes::Severity::Error) { Sev::Error } else { Sev::Warning },
            message: d.message.clone(),
            fix: d.fix.as_ref().map(|f| f.description.clone()),
            snippet: d.snippet.clone(),
            control: None,
        }
    }
}

pub fn diags_json(ds: &[Diag]) -> Json {
    Json::Arr(ds.iter().map(Diag::to_json).collect())
}
