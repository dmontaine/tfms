// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The diagnostics model: file, line, column, stable code, severity, message and a suggested fix
//! written as edits to the source.

use crate::json::J;
use basic_syntax::codes::Severity;

/// A replacement of `start..end` (byte offsets) by `replacement`.  `start == end` inserts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub replacement: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fix {
    pub description: String,
    /// Shared: a rename that touches a name in a thousand places is a thousand diagnostics holding the one list.
    pub edits: std::sync::Arc<[Edit]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    pub file: String,
    pub line: u32,
    pub col: u32,
    /// Byte range of the construct.
    pub start: usize,
    pub end: usize,
    pub code: &'static str,
    pub severity: Severity,
    pub message: String,
    /// A mechanical fix that preserves the meaning, when there is one.
    pub fix: Option<Fix>,
    /// Why the fixer will not touch this finding, when it declines.
    pub fix_declined: Option<String>,
    /// The source line with the span, once [`attach_source`] has seen the text: lets a diagnostic be shown in the
    /// terminal form where the source is no longer at hand (a deployment, a CALLed program).
    pub snippet: Option<Snippet>,
}

/// The line a diagnostic points at: its text, the column of the span (characters from the line start) and its width.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snippet {
    pub text: String,
    pub col: usize,
    pub width: usize,
}

/// Give every diagnostic of `ds` the source line it points at (`src` is the text they were found in).
pub fn attach_source(ds: &mut [Diagnostic], src: &str) {
    for d in ds.iter_mut() {
        d.snippet = d.snippet_of(src);
    }
}

impl Diagnostic {
    fn snippet_of(&self, src: &str) -> Option<Snippet> {
        let start = self.start.min(src.len());
        let ls = src.get(..start).and_then(|h| h.rfind('\n')).map(|i| i + 1).unwrap_or(0);
        let le = src.get(start..).and_then(|t| t.find('\n')).map(|i| start + i).unwrap_or(src.len());
        let line = src.get(ls..le)?.trim_end_matches('\r');
        let col = src.get(ls..start).map(|p| p.chars().count()).unwrap_or(0);
        let end = self.end.clamp(start, le.max(start));
        let width = src.get(start..end).map(|p| p.chars().count()).unwrap_or(1).max(1);
        Some(Snippet { text: line.to_string(), col, width })
    }

    pub fn text(&self) -> String {
        let mut s = format!("{}:{}:{}: {}[{}]: {}", self.file, self.line, self.col, self.severity.text(), self.code, self.message);
        if let Some(f) = &self.fix {
            s.push_str(&format!("\n    fix: {}", f.description));
        }
        if let Some(d) = &self.fix_declined {
            s.push_str(&format!("\n    not fixed automatically: {}", d));
        }
        s
    }

    /// The line that says how to put it right: the fix, the reason there is none, or what the code's explanation begins with.
    pub fn help(&self) -> Option<String> {
        if let Some(f) = &self.fix {
            return Some(f.description.clone());
        }
        if let Some(d) = &self.fix_declined {
            return Some(d.clone());
        }
        let c = crate::codes::lookup(self.code)?;
        let first = crate::codes::with_cli(c.explanation);
        let first = first.split(".  ").next().unwrap_or("").trim_end_matches('.').to_string();
        if first.is_empty() {
            None
        } else {
            Some(format!("{} (`{} explain {}` says more)", first, crate::codes::CLI, self.code))
        }
    }

    /// The terminal form: `error[CODE]: message`, `--> file:line:column`, the source line with a caret under the
    /// span, then `help:` with the fix.  `src` is the text the diagnostic was found in.
    pub fn render(&self, src: &str) -> String {
        self.render_with(self.snippet_of(src).as_ref())
    }

    /// The terminal form from what the diagnostic carries ([`attach_source`]); without a source line the line and caret are left out.
    pub fn terminal(&self) -> String {
        self.render_with(self.snippet.as_ref())
    }

    fn render_with(&self, sn: Option<&Snippet>) -> String {
        let mut s = format!("{}[{}]: {}\n", self.severity.text(), self.code, self.message);
        let w = self.line.to_string().len().max(1);
        s.push_str(&format!("{:>w$}--> {}:{}:{}\n", "", self.file, self.line, self.col, w = w));
        if let Some(sn) = sn {
            s.push_str(&format!("{:>w$} |\n", "", w = w));
            s.push_str(&format!("{:>w$} | {}\n", self.line, sn.text, w = w));
            s.push_str(&format!("{:>w$} | {}{}\n", "", " ".repeat(sn.col), "^".repeat(sn.width), w = w));
        }
        if let Some(h) = self.help() {
            s.push_str(&format!("help: {}\n", h));
        }
        s
    }

    pub fn json(&self) -> J {
        J::obj(vec![
            ("file", J::s(&self.file)),
            ("line", J::Num(self.line as i64)),
            ("column", J::Num(self.col as i64)),
            ("start", J::Num(self.start as i64)),
            ("end", J::Num(self.end as i64)),
            ("code", J::s(self.code)),
            ("severity", J::s(self.severity.text())),
            ("message", J::s(&self.message)),
            (
                "fix",
                match &self.fix {
                    None => J::Null,
                    Some(f) => J::obj(vec![
                        ("description", J::s(&f.description)),
                        (
                            "edits",
                            J::Arr(
                                f.edits
                                    .iter()
                                    .map(|e| J::obj(vec![("start", J::Num(e.start as i64)), ("end", J::Num(e.end as i64)), ("replacement", J::s(&e.replacement))]))
                                    .collect(),
                            ),
                        ),
                    ]),
                },
            ),
            ("fix_declined", match &self.fix_declined { Some(d) => J::s(d), None => J::Null }),
            ("help", match self.help() { Some(h) => J::s(&h), None => J::Null }),
        ])
    }
}

pub fn diagnostics_json(ds: &[Diagnostic]) -> String {
    J::Arr(ds.iter().map(|d| d.json()).collect()).pretty()
}

/// Apply the fixes of `ds` to `src`.  A fix is applied whole or not at all: when one of its edits
/// overlaps an edit already accepted, the fix is skipped.  Returns the new text and the number of
/// fixes applied.
pub fn apply_fixes(src: &str, ds: &[Diagnostic]) -> (String, usize) {
    let (t, n, _) = apply_fixes_mapped(src, ds);
    (t, n)
}

/// `apply_fixes`, and what it did to the text: for each accepted edit, in order of place, `(start, end, replacement length)` in the
/// old text (what the converter reads to map a line of the new text back to the line it came from).
pub fn apply_fixes_mapped(src: &str, ds: &[Diagnostic]) -> (String, usize, Vec<(usize, usize, usize)>) {
    use std::collections::{BTreeMap, BTreeSet};
    let mut accepted: Vec<Edit> = Vec::new();
    // the accepted replacements (never overlapping each other) by start, and the accepted insertions' offsets: a conflict is
    // found by a search, not by comparing with every edit accepted so far
    let mut replaced: BTreeMap<usize, usize> = BTreeMap::new();
    let mut inserted: BTreeSet<usize> = BTreeSet::new();
    // the lists of the fixes accepted that replace something: the same list again overlaps itself (a rename's every occurrence carries it)
    let mut taken: std::collections::HashSet<*const Edit> = std::collections::HashSet::new();
    let mut applied = 0;
    for d in ds {
        let Some(f) = &d.fix else { continue };
        let replaces = f.edits.iter().any(|e| e.start != e.end);
        if replaces && taken.contains(&f.edits.as_ptr()) {
            continue;
        }
        // insertions never conflict (nested wrappers each get their own bracket); two replacements
        // conflict when their ranges overlap, and an insertion inside a replaced range conflicts too
        let conflict = f.edits.iter().any(|e| {
            if e.start == e.end {
                // inside a replaced range
                replaced.range(..e.start).next_back().is_some_and(|(_, end)| *end > e.start)
            } else {
                // overlapping a replaced range (the last one starting before our end is the only candidate), or an insertion inside ours
                replaced.range(..e.end).next_back().is_some_and(|(_, end)| *end > e.start) || inserted.range(e.start + 1..e.end).next().is_some()
            }
        });
        if conflict {
            continue;
        }
        for e in f.edits.iter() {
            if e.start == e.end {
                inserted.insert(e.start);
            } else {
                replaced.insert(e.start, e.end);
            }
        }
        if replaces {
            taken.insert(f.edits.as_ptr());
        }
        accepted.extend(f.edits.iter().cloned());
        applied += 1;
    }
    // apply from the end; at one offset write closing brackets before opening ones
    accepted.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then(a.end.cmp(&b.end))
            .then_with(|| bracket_rank(&a.replacement).cmp(&bracket_rank(&b.replacement)))
    });
    let mut out = src.to_string();
    for e in accepted.iter().rev() {
        out.replace_range(e.start..e.end, &e.replacement);
    }
    let placed = accepted.iter().map(|e| (e.start, e.end, e.replacement.len())).collect();
    (out, applied, placed)
}

fn bracket_rank(s: &str) -> u8 {
    if s.starts_with(')') {
        0
    } else {
        1
    }
}
