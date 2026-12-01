// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Structured query errors: a stable code, a message, the position in the sentence, and
//! suggestions. A change from SD's behaviour is always loud (E2's rule).

use catalog::jx;
use std::fmt;
use text::json::Json;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryError {
    pub code: &'static str,
    pub message: String,
    /// Byte offset and length in the sentence.
    pub pos: Option<(usize, usize)>,
    pub suggestions: Vec<String>,
    /// For a refused old form: the sentence in the new words (what `tfmd query convert` gives), ready to run.
    pub converted: Option<String>,
}

impl QueryError {
    pub fn new(code: &'static str, message: String) -> QueryError {
        QueryError { code, message, pos: None, suggestions: Vec::new(), converted: None }
    }

    pub fn at(mut self, at: usize, len: usize) -> QueryError {
        self.pos = Some((at, len));
        self
    }

    /// Positions of 0 come from trees and say nothing: they are dropped.
    pub fn at_known(mut self, at: usize, len: usize) -> QueryError {
        if at != 0 || len != 0 {
            self.pos = Some((at, len));
        }
        self
    }

    /// `query.param_missing` points at the parameter itself (`:s`), not at the start of the condition that holds it: the
    /// first `:name` in the sentence at or after the position given, else the first one anywhere.
    pub fn at_param_in(mut self, sentence: &str) -> QueryError {
        if self.code != "query.param_missing" {
            return self;
        }
        let name = match self.message.strip_prefix("parameter :").and_then(|m| m.split(' ').next()) {
            Some(n) if !n.is_empty() => n.to_string(),
            _ => return self,
        };
        let needle = format!(":{}", name);
        let from = self.pos.map_or(0, |(a, _)| a).min(sentence.len());
        let hits: Vec<usize> = sentence
            .match_indices(&needle)
            .map(|(i, _)| i)
            .filter(|i| !sentence[i + needle.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))
            .collect();
        if let Some(i) = hits.iter().copied().find(|i| *i >= from).or(hits.first().copied()) {
            self.pos = Some((i, needle.len()));
        }
        self
    }

    pub fn suggest(mut self, s: impl Into<String>) -> QueryError {
        self.suggestions.push(s.into());
        self
    }

    pub fn suggest_all(mut self, v: Vec<String>) -> QueryError {
        self.suggestions.extend(v);
        self
    }

    pub fn to_json(&self) -> Json {
        let mut items = vec![("code", jx::s(self.code)), ("message", jx::s(&self.message))];
        if let Some((at, len)) = self.pos {
            items.push(("position", jx::obj(vec![("offset", jx::n(at as u64)), ("length", jx::n(len as u64))])));
        }
        items.push(("suggestions", jx::arr_s(self.suggestions.iter().map(|s| s.as_str()))));
        if let Some(c) = &self.converted {
            items.push(("converted", jx::s(c)));
        }
        jx::obj(items)
    }

    /// The sentence with a caret line under the position, for a console.
    pub fn render(&self, sentence: &str) -> String {
        let mut o = format!("{}: {}\n", self.code, self.message);
        if let Some((at, len)) = self.pos {
            // a sentence nested past the limit may be megabytes long: the position is named, the sentence is not echoed
            if self.code == "query.too_deep" {
                o.push_str(&format!("  at byte {}\n", at));
            } else if at <= sentence.len() {
                o.push_str(&format!("  {}\n  {}{}\n", sentence, " ".repeat(sentence[..at.min(sentence.len())].chars().count()), "^".repeat(len.max(1))));
            }
        }
        for s in &self.suggestions {
            o.push_str(&format!("  suggestion: {}\n", s));
        }
        o
    }
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for QueryError {}

impl From<store::Error> for QueryError {
    fn from(e: store::Error) -> Self {
        match e {
            store::Error::SnapshotExpired => QueryError::new("query.snapshot_expired", "the query ran past the snapshot's lifetime: nothing was lost, run it again or narrow it".into()),
            e => QueryError::new("query.store", e.to_string()),
        }
    }
}

pub type QResult<T> = Result<T, QueryError>;

/// The nearest of `names` to `word` (edit distance at most a third of the length, at least 2).
pub fn nearest(word: &str, names: &[String]) -> Vec<String> {
    let w = word.to_ascii_uppercase();
    let mut scored: Vec<(usize, &String)> = names
        .iter()
        .map(|n| (distance(&w, &n.to_ascii_uppercase()), n))
        .filter(|(d, n)| *d <= (w.len() / 3).max(2) || n.to_ascii_uppercase().contains(&w) || w.contains(&n.to_ascii_uppercase()))
        .collect();
    scored.sort();
    scored.into_iter().take(3).map(|(_, n)| n.clone()).collect()
}

fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let c = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + c);
        }
        prev = cur;
    }
    prev[b.len()]
}
