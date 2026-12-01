// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A project directory: where `$include` records and called programs are found.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub struct Project {
    pub root: Option<PathBuf>,
    /// The sources of the other programs of a deployment (lower-case name to text), for the signatures of the
    /// programs a program calls when they are not files (named arguments, defaults and BYREF look there first).
    pub sources: Option<std::sync::Arc<std::collections::BTreeMap<String, String>>>,
}

/// The pieces of an `$include` argument: optional file, then the record.
pub fn split_include(args: &str) -> Option<(Option<String>, String)> {
    let words: Vec<String> = args.split_whitespace().map(|w| w.trim_matches(|c| c == '\'' || c == '"' || c == ',').to_string()).filter(|w| !w.is_empty()).collect();
    match words.len() {
        1 => Some((None, words[0].clone())),
        2 => Some((Some(words[0].clone()), words[1].clone())),
        _ => None,
    }
}

fn record_candidates(rec: &str) -> Vec<String> {
    let lower = rec.to_ascii_lowercase();
    let mut v = vec![rec.to_string()];
    if lower != rec {
        v.push(lower.clone());
    }
    for ext in ["bas", "h", "inc"] {
        v.push(format!("{}.{}", lower, ext));
    }
    v
}

impl Project {
    pub fn new(root: Option<PathBuf>) -> Project {
        Project { root, sources: None }
    }

    /// A project made of program sources held in memory (a deployment).
    pub fn from_sources(sources: std::sync::Arc<std::collections::BTreeMap<String, String>>) -> Project {
        Project { root: None, sources: Some(sources) }
    }

    /// Find an include record.  `from_dir` is the directory of the including file.
    pub fn resolve_include(&self, from_dir: Option<&Path>, args: &str) -> Option<PathBuf> {
        let (file, record) = split_include(args)?;
        let mut dirs: Vec<PathBuf> = Vec::new();
        match &file {
            Some(f) => {
                if let Some(r) = &self.root {
                    dirs.push(r.join(f));
                }
                if let Some(d) = from_dir {
                    dirs.push(d.join(f));
                    if let Some(p) = d.parent() {
                        dirs.push(p.join(f));
                    }
                }
            }
            None => {
                if let Some(d) = from_dir {
                    dirs.push(d.to_path_buf());
                }
                if let Some(r) = &self.root {
                    dirs.push(r.clone());
                    dirs.push(r.join("syscom"));
                    dirs.push(r.join("include"));
                }
            }
        }
        for d in dirs {
            for c in record_candidates(&record) {
                let p = d.join(&c);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    }

    /// The text of an included file or a `use` module, and the path it is known by: a file of the project directory, or - for a
    /// deployment, whose programs are held in memory - the program of that name.  `tfmd check` and `tfmd deploy` compile from
    /// memory, and must find a module as `tfmd basic run --project` finds it on disk.
    pub fn module_source(&self, from_dir: Option<&Path>, args: &str) -> Option<(PathBuf, String)> {
        if let Some(p) = self.resolve_include(from_dir, args) {
            return crate::read_source(&p).map(|t| (p, t));
        }
        let sources = self.sources.as_ref()?;
        let (file, record) = split_include(args)?;
        if file.is_some() {
            return None;
        }
        let key = record.to_ascii_lowercase();
        let key = key.strip_suffix(".bas").unwrap_or(&key).to_string();
        sources.get(&key).map(|t| (PathBuf::from(format!("{}.bas", key)), t.clone()))
    }

    /// Find a called program by name (`name.bas` or a record `name` in the root or `bp`).
    pub fn find_program(&self, from_dir: Option<&Path>, name: &str) -> Option<PathBuf> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(d) = from_dir {
            dirs.push(d.to_path_buf());
        }
        if let Some(r) = &self.root {
            dirs.push(r.clone());
            dirs.push(r.join("bp"));
        }
        for d in dirs {
            for c in [format!("{}.bas", name), name.to_string()] {
                let p = d.join(&c);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    }
}
