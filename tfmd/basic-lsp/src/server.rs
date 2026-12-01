// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The language server's state and its handlers.  [`Server::handle`] takes one message body and returns
//! the messages to send, so a session can be scripted without a process or a pipe.  Nothing is written to disk.

use crate::pos::{floor_boundary, read_position, uri_to_path, Lines};
use crate::reference;
use crate::rpc::*;
use basic_check::analysis::{analyze, Analysis};
use basic_check::calls::{program_sig, Sig};
use basic_check::{check_source, fix_source, format_source, lint_source, Diagnostic, Options, Project};
use basic_syntax::codes::Severity;
use basic_syntax::tables;
use basic_syntax::{format_expr, parse, walk, Expr, Param, Parsed, StmtKind};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use text::json::Json;

type RpcResult = Result<Json, (i64, String)>;

fn bad<T>(msg: &str) -> Result<T, (i64, String)> {
    Err((INVALID_PARAMS, msg.to_string()))
}

#[derive(PartialEq, Clone, Copy)]
enum Phase {
    Uninit,
    Ready,
    Shutdown,
}

struct Doc {
    text: String,
    version: i64,
    path: Option<PathBuf>,
    /// The findings last published for the text.
    diags: Vec<Diagnostic>,
}

pub struct Server {
    phase: Phase,
    root: Option<PathBuf>,
    lint: bool,
    docs: BTreeMap<String, Doc>,
    /// The program sources found on disk, per project directory (lower-case name to text).
    disk: HashMap<PathBuf, BTreeMap<String, String>>,
    /// Set by `exit`: the process exit code.
    pub exit: Option<i32>,
}

impl Default for Server {
    fn default() -> Server {
        Server::new()
    }
}

const SOURCE: &str = "tfmd-basic";
const MAX_PROGRAMS: usize = 5000;

fn program_ext(p: &Path) -> bool {
    match p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()) {
        None => true,
        Some(e) => matches!(e.as_str(), "bas" | "b" | "bp" | "basic"),
    }
}

fn program_name(p: &Path) -> Option<String> {
    p.file_stem().map(|s| s.to_string_lossy().to_ascii_lowercase())
}

fn find_root_up(path: &Path) -> Option<PathBuf> {
    let mut d = path.parent();
    while let Some(dir) = d {
        if dir.join("programs").is_dir() {
            return Some(dir.to_path_buf());
        }
        d = dir.parent();
    }
    None
}

fn scan_programs(dir: &Path) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for f in basic_check::collect_files(dir, false).into_iter().take(MAX_PROGRAMS) {
        if !program_ext(&f) {
            continue;
        }
        if let (Some(name), Some(src)) = (program_name(&f), basic_check::read_source(&f)) {
            m.insert(name, src);
        }
    }
    m
}

fn severity_number(s: Severity) -> i64 {
    match s {
        Severity::Error => 1,
        Severity::Warning => 2,
        Severity::Lint | Severity::Info => 3,
        Severity::Hint => 4,
    }
}

fn kind_wanted(only: &[String], kind: &str) -> bool {
    only.is_empty() || only.iter().any(|o| kind == o || kind.starts_with(&format!("{}.", o)))
}

/// The characters a name or a `@` / `$` word is made of.
fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '$' | '@')
}

fn param_text(p: &Param) -> String {
    let mut s = String::new();
    if let Some(b) = &p.by {
        s.push_str(b);
        s.push(' ');
    }
    if p.is_mat {
        s.push_str("mat ");
    }
    s.push_str(&p.name);
    if let Some(t) = &p.ty {
        s.push_str(" as ");
        s.push_str(t);
    }
    if let Some(d) = &p.dir {
        s.push(' ');
        s.push_str(d);
    }
    if let Some(d) = &p.default {
        s.push_str(" = ");
        s.push_str(&format_expr(d));
    }
    s
}

fn params_text(params: &[Param]) -> String {
    params.iter().map(param_text).collect::<Vec<_>>().join(", ")
}

fn sig_text(name: &str, sig: &Sig) -> String {
    format!("{}{} {}({})", if sig.local { "local " } else { "" }, if sig.is_function { "function" } else { "subroutine" }, name, params_text(&sig.params))
}

/// Constants and enum members of a program: (name as used, detail).
fn constants(parsed: &Parsed) -> Vec<(String, String, bool)> {
    let mut v = Vec::new();
    walk::walk_stmts(&parsed.program.body, &mut |s| match &s.kind {
        StmtKind::Const { name, value } => v.push((name.clone(), format!("const {} = {}", name, format_expr(value)), false)),
        StmtKind::Enum { name, members, .. } => {
            let mut next: i64 = 0;
            for m in members {
                let val = match &m.value {
                    Some(Expr::Num(n, _)) => n.parse::<i64>().ok(),
                    Some(_) => None,
                    None => Some(next),
                };
                if let Some(x) = val {
                    next = x + 1;
                }
                let full = format!("{}.{}", name, m.name);
                let shown = match val {
                    Some(x) => format!("enum member {} = {}", full, x),
                    None => format!("enum member {}", full),
                };
                v.push((full, shown, true));
            }
        }
        _ => {}
    });
    v
}

struct Word {
    start: usize,
    end: usize,
    text: String,
}

/// The name under (or just before) a byte offset.
fn word_at(text: &str, off: usize) -> Option<Word> {
    let off = floor_boundary(text, off);
    let mut start = off;
    for (i, c) in text[..off].char_indices().rev() {
        if is_word(c) && c != '@' && c != '$' {
            start = i;
        } else {
            break;
        }
    }
    let mut end = off;
    for (i, c) in text[off..].char_indices() {
        if is_word(c) && c != '@' && c != '$' {
            end = off + i + c.len_utf8();
        } else {
            break;
        }
    }
    // a dot at either end is punctuation
    while end > start && text.as_bytes()[end - 1] == b'.' {
        end -= 1;
    }
    while start < end && text.as_bytes()[start] == b'.' {
        start += 1;
    }
    if start >= end {
        return None;
    }
    Some(Word { start, end, text: text[start..end].to_string() })
}

fn line_start(text: &str, off: usize) -> usize {
    text[..off].rfind('\n').map(|i| i + 1).unwrap_or(0)
}

fn last_word(s: &str) -> &str {
    let s = s.trim_end();
    // (the character found may have several bytes: the word starts after all of them)
    let start = s.char_indices().rev().find(|(_, c)| !is_word(*c)).map(|(i, c)| i + c.len_utf8()).unwrap_or(0);
    &s[start..]
}

fn first_word(s: &str) -> &str {
    let s = s.trim_start();
    let end = s.find(|c: char| !is_word(c)).unwrap_or(s.len());
    &s[..end]
}

impl Server {
    pub fn new() -> Server {
        Server { phase: Phase::Uninit, root: None, lint: true, docs: BTreeMap::new(), disk: HashMap::new(), exit: None }
    }

    /// The exit code for a stream that ends without `exit`.
    pub fn eof_code(&self) -> i32 {
        if self.phase == Phase::Shutdown {
            0
        } else {
            1
        }
    }

    /// One message body in; the messages to send out.
    pub fn handle(&mut self, body: &[u8]) -> Vec<Json> {
        let text = match std::str::from_utf8(body) {
            Ok(t) => t,
            Err(_) => return vec![error_response(&Json::Null, PARSE_ERROR, "Parse error: the message is not UTF-8")],
        };
        let msg = match text::json::parse(text) {
            Ok(m) => m,
            Err(e) => return vec![error_response(&Json::Null, PARSE_ERROR, &format!("Parse error: {}", e))],
        };
        let id = match get(&msg, "id") {
            Some(i @ Json::Num(_)) | Some(i @ Json::Str(_)) => Some(i.clone()),
            Some(Json::Null) | None => None,
            Some(_) => return vec![error_response(&Json::Null, INVALID_REQUEST, "Invalid Request: id must be a number or a string")],
        };
        let mut out = Vec::new();
        // a defect in a handler is answered, never fatal
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.dispatch(&msg, id.clone(), &mut out)));
        if r.is_err() {
            out.clear();
            if let Some(id) = id {
                out.push(error_response(&id, INTERNAL_ERROR, "Internal error: the request could not be processed"));
            } else {
                out.push(log_message(1, "internal error while handling a notification"));
            }
        }
        out
    }

    fn dispatch(&mut self, msg: &Json, id: Option<Json>, out: &mut Vec<Json>) {
        if !matches!(msg, Json::Obj(_)) {
            out.push(error_response(&Json::Null, INVALID_REQUEST, "Invalid Request: a message is a JSON object"));
            return;
        }
        let Some(method) = get(msg, "method").and_then(as_str) else {
            // a response to a request of ours (there are none) is ignored; anything else is invalid
            if get(msg, "result").is_some() || get(msg, "error").is_some() {
                return;
            }
            out.push(error_response(&id.unwrap_or(Json::Null), INVALID_REQUEST, "Invalid Request: no method"));
            return;
        };
        let params = get(msg, "params").cloned().unwrap_or(Json::Null);
        match id {
            Some(id) => {
                let r = if self.phase == Phase::Uninit && method != "initialize" {
                    Err((SERVER_NOT_INITIALIZED, "the server is not initialized".to_string()))
                } else if self.phase == Phase::Shutdown {
                    Err((INVALID_REQUEST, "the server is shut down; send exit".to_string()))
                } else {
                    self.request(method, &params)
                };
                out.push(match r {
                    Ok(v) => response(&id, v),
                    Err((c, m)) => error_response(&id, c, &m),
                });
            }
            None => {
                if method == "exit" {
                    self.exit = Some(self.eof_code());
                    return;
                }
                if self.phase != Phase::Ready {
                    return;
                }
                if let Err((_, m)) = self.notification(method, &params, out) {
                    out.push(log_message(2, &format!("{}: {}", method, m)));
                }
            }
        }
    }

    // ---- requests --------------------------------------------------------------------------------------------

    fn request(&mut self, method: &str, p: &Json) -> RpcResult {
        match method {
            "initialize" => self.initialize(p),
            "shutdown" => {
                self.phase = Phase::Shutdown;
                Ok(Json::Null)
            }
            "textDocument/hover" => self.hover(p),
            "textDocument/completion" => self.completion(p),
            "textDocument/documentSymbol" => self.document_symbol(p),
            "textDocument/formatting" => self.formatting(p),
            "textDocument/codeAction" => self.code_action(p),
            "tfmd/explain" => {
                let code = get(p, "code").and_then(as_str).ok_or((INVALID_PARAMS, "params.code is required".to_string()))?;
                match basic_check::describe::explain(code).or_else(|| basic_check::describe::explain_removed(code)) {
                    Some(t) => Ok(obj(vec![("text", s(&t))])),
                    None => bad("unknown code"),
                }
            }
            _ => Err((METHOD_NOT_FOUND, format!("method not found: {}", method))),
        }
    }

    fn initialize(&mut self, p: &Json) -> RpcResult {
        if self.phase != Phase::Uninit {
            return Err((INVALID_REQUEST, "already initialized".to_string()));
        }
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(folders) = get(p, "workspaceFolders").and_then(as_arr) {
            for f in folders {
                if let Some(path) = get(f, "uri").and_then(as_str).and_then(uri_to_path) {
                    candidates.push(path);
                }
            }
        }
        if let Some(path) = get(p, "rootUri").and_then(as_str).and_then(uri_to_path) {
            candidates.push(path);
        }
        if let Some(path) = get(p, "rootPath").and_then(as_str) {
            candidates.push(PathBuf::from(path));
        }
        // the project root is the folder that holds `programs/`; failing that, the first folder named
        self.root = candidates.iter().find(|c| c.join("programs").is_dir()).cloned().or_else(|| candidates.first().cloned());
        if let Some(b) = get(p, "initializationOptions").and_then(|o| get(o, "lint")).and_then(as_bool) {
            self.lint = b;
        }
        self.phase = Phase::Ready;
        Ok(obj(vec![
            (
                "capabilities",
                obj(vec![
                    ("textDocumentSync", obj(vec![("openClose", Json::Bool(true)), ("change", n(2)), ("save", obj(vec![("includeText", Json::Bool(false))]))])),
                    ("hoverProvider", Json::Bool(true)),
                    ("completionProvider", obj(vec![("triggerCharacters", Json::Arr(vec![s("."), s("@"), s("$")])), ("resolveProvider", Json::Bool(false))])),
                    ("codeActionProvider", obj(vec![("codeActionKinds", Json::Arr(vec![s("quickfix"), s("source.fixAll")]))])),
                    ("documentSymbolProvider", Json::Bool(true)),
                    ("documentFormattingProvider", Json::Bool(true)),
                ]),
            ),
            ("serverInfo", obj(vec![("name", s("tfmd-basic-lsp")), ("version", s(env!("CARGO_PKG_VERSION")))])),
        ]))
    }

    // ---- notifications ---------------------------------------------------------------------------------------

    fn notification(&mut self, method: &str, p: &Json, out: &mut Vec<Json>) -> Result<(), (i64, String)> {
        match method {
            "textDocument/didOpen" => {
                let td = get(p, "textDocument").ok_or((INVALID_PARAMS, "textDocument is required".to_string()))?;
                let uri = get(td, "uri").and_then(as_str).ok_or((INVALID_PARAMS, "textDocument.uri is required".to_string()))?;
                let text = get(td, "text").and_then(as_str).ok_or((INVALID_PARAMS, "textDocument.text is required".to_string()))?;
                let version = get(td, "version").and_then(as_i64).unwrap_or(0);
                let path = uri_to_path(uri);
                self.docs.insert(uri.to_string(), Doc { text: text.to_string(), version, path, diags: Vec::new() });
                self.refresh(uri, out);
            }
            "textDocument/didChange" => {
                let td = get(p, "textDocument").ok_or((INVALID_PARAMS, "textDocument is required".to_string()))?;
                let uri = get(td, "uri").and_then(as_str).ok_or((INVALID_PARAMS, "textDocument.uri is required".to_string()))?;
                let changes = get(p, "contentChanges").and_then(as_arr).ok_or((INVALID_PARAMS, "contentChanges is required".to_string()))?;
                let Some(doc) = self.docs.get_mut(uri) else { return bad("the document is not open") };
                for c in changes {
                    let new_text = get(c, "text").and_then(as_str).ok_or((INVALID_PARAMS, "a change has no text".to_string()))?;
                    match get(c, "range") {
                        None | Some(Json::Null) => doc.text = new_text.to_string(),
                        Some(r) => {
                            let a = get(r, "start").and_then(read_position).ok_or((INVALID_PARAMS, "bad range".to_string()))?;
                            let b = get(r, "end").and_then(read_position).ok_or((INVALID_PARAMS, "bad range".to_string()))?;
                            let lines = Lines::new(&doc.text);
                            let mut x = lines.offset(&doc.text, a.0, a.1);
                            let mut y = lines.offset(&doc.text, b.0, b.1);
                            if x > y {
                                std::mem::swap(&mut x, &mut y);
                            }
                            doc.text.replace_range(x..y, new_text);
                        }
                    }
                }
                if let Some(v) = get(td, "version").and_then(as_i64) {
                    doc.version = v;
                }
                self.refresh(uri, out);
            }
            "textDocument/didClose" => {
                let uri = get(p, "textDocument").and_then(|t| get(t, "uri")).and_then(as_str).ok_or((INVALID_PARAMS, "textDocument.uri is required".to_string()))?;
                if self.docs.remove(uri).is_some() {
                    out.push(notification("textDocument/publishDiagnostics", obj(vec![("uri", s(uri)), ("diagnostics", Json::Arr(vec![]))])));
                }
            }
            "textDocument/didSave" => {
                let uri = get(p, "textDocument").and_then(|t| get(t, "uri")).and_then(as_str).ok_or((INVALID_PARAMS, "textDocument.uri is required".to_string()))?;
                if let Some(t) = get(p, "text").and_then(as_str) {
                    if let Some(d) = self.docs.get_mut(uri) {
                        d.text = t.to_string();
                    }
                }
                // what is saved is what the other programs now find on disk
                let saved = self.docs.get(uri).and_then(|d| d.path.clone().zip(Some(d.text.clone())));
                if let Some((path, text)) = saved {
                    for (dir, map) in self.disk.iter_mut() {
                        if path.starts_with(dir) && program_ext(&path) {
                            if let Some(name) = program_name(&path) {
                                map.insert(name, text.clone());
                            }
                        }
                    }
                }
                self.refresh(uri, out);
                // the programs that call this one see its new signature
                let others: Vec<String> = self.docs.keys().filter(|k| k.as_str() != uri).cloned().collect();
                for o in others {
                    self.refresh(&o, out);
                }
            }
            "workspace/didChangeWatchedFiles" => {
                self.disk.clear();
                let all: Vec<String> = self.docs.keys().cloned().collect();
                for u in all {
                    self.refresh(&u, out);
                }
            }
            _ => {}
        }
        Ok(())
    }

    // ---- checking --------------------------------------------------------------------------------------------

    /// The project the checker sees for a file: the programs of the workspace's `programs/` folder, with the
    /// text of every open document laid over what is on disk.
    fn project_for(&mut self, path: Option<&Path>) -> Project {
        let root = self.root.clone().or_else(|| path.and_then(find_root_up));
        let Some(root) = root else { return Project::default() };
        let programs = root.join("programs");
        if !programs.is_dir() {
            return Project::new(Some(root));
        }
        if !self.disk.contains_key(&programs) {
            let m = scan_programs(&programs);
            self.disk.insert(programs.clone(), m);
        }
        let mut map = self.disk.get(&programs).cloned().unwrap_or_default();
        for d in self.docs.values() {
            if let Some(p) = &d.path {
                if p.starts_with(&programs) && program_ext(p) {
                    if let Some(name) = program_name(p) {
                        map.insert(name, d.text.clone());
                    }
                }
            }
        }
        Project { root: Some(root), sources: Some(Arc::new(map)) }
    }

    fn options(&mut self, uri: &str) -> Option<(String, String, Options)> {
        let (text, path) = {
            let d = self.docs.get(uri)?;
            (d.text.clone(), d.path.clone())
        };
        let project = self.project_for(path.as_deref());
        let name = path.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| uri.to_string());
        Some((name, text, Options { project, path, ..Default::default() }))
    }

    fn diagnose(&mut self, uri: &str) -> Vec<Diagnostic> {
        let Some((name, text, opts)) = self.options(uri) else { return Vec::new() };
        let mut v = check_source(&name, &text, &opts);
        // each computed name is marked: it is checked when the program runs (names stage 5, row 29)
        let hints = basic_check::computed::hints(&name, &text, opts.allow_dotted_names);
        if !hints.is_empty() {
            v.extend(hints);
            v.sort_by(|a, b| a.start.cmp(&b.start).then(a.code.cmp(b.code)));
        }
        if self.lint {
            // a lint finding on the same text as a compile error is the same finding: the error stands
            let found: Vec<(usize, usize)> = v.iter().map(|d| (d.start, d.end)).collect();
            v.extend(lint_source(&name, &text, &opts).into_iter().filter(|d| d.severity == Severity::Lint && !found.contains(&(d.start, d.end))));
            v.sort_by(|a, b| a.start.cmp(&b.start).then(a.code.cmp(b.code)));
        }
        v
    }

    fn refresh(&mut self, uri: &str, out: &mut Vec<Json>) {
        if !self.docs.contains_key(uri) {
            return;
        }
        let diags = self.diagnose(uri);
        let Some(doc) = self.docs.get_mut(uri) else { return };
        let lines = Lines::new(&doc.text);
        let list: Vec<Json> = diags.iter().map(|d| diag_json(d, &doc.text, &lines)).collect();
        doc.diags = diags;
        out.push(notification("textDocument/publishDiagnostics", obj(vec![("uri", s(uri)), ("version", n(doc.version)), ("diagnostics", Json::Arr(list))])));
    }

    /// The parse and the name binding of an open document.
    fn analysed(&mut self, uri: &str) -> Option<(String, Parsed, Analysis, Project)> {
        let (_, text, opts) = self.options(uri)?;
        let parsed = parse(&text);
        let a = analyze(&parsed.program, opts.path.as_deref(), &opts.project);
        Some((text, parsed, a, opts.project))
    }

    fn doc_uri<'a>(&self, p: &'a Json) -> Result<&'a str, (i64, String)> {
        let uri = get(p, "textDocument").and_then(|t| get(t, "uri")).and_then(as_str).ok_or((INVALID_PARAMS, "textDocument.uri is required".to_string()))?;
        if !self.docs.contains_key(uri) {
            return bad("the document is not open");
        }
        Ok(uri)
    }

    // ---- hover -----------------------------------------------------------------------------------------------

    fn hover(&mut self, p: &Json) -> RpcResult {
        let uri = self.doc_uri(p)?.to_string();
        let (line, ch) = get(p, "position").and_then(read_position).ok_or((INVALID_PARAMS, "position is required".to_string()))?;
        let (text, diags) = {
            let d = &self.docs[&uri];
            (d.text.clone(), d.diags.clone())
        };
        let lines = Lines::new(&text);
        let off = lines.offset(&text, line, ch);
        let mut sections: Vec<String> = Vec::new();
        let mut range: Option<(usize, usize)> = None;
        let mut shown_codes: BTreeSet<String> = BTreeSet::new();
        // a finding under the cursor: its code's explanation
        for d in &diags {
            if (d.start <= off && off < d.end) || (d.start == d.end && off == d.start) {
                if shown_codes.insert(d.code.to_string()) {
                    if let Some(h) = reference::code_hover(d.code) {
                        sections.push(h);
                    }
                }
                range.get_or_insert((d.start, d.end));
            }
        }
        if let Some(w) = word_at(&text, off) {
            let lower = w.text.to_ascii_lowercase();
            // a built-in is spelled with `_` (date_add); the tables keep its canonical name
            let lower = tables::canonical(&lower).map(String::from).unwrap_or(lower);
            let mut got: Option<String> = None;
            if reference::is_code(&w.text) {
                let code = w.text.to_ascii_uppercase();
                if shown_codes.insert(code.clone()) {
                    got = reference::code_hover(&code);
                }
                if got.is_some() {
                    range = Some((w.start, w.end));
                }
            } else {
                got = self.name_hover(&uri, &text, &w, &lower);
                if got.is_some() {
                    range = Some((w.start, w.end));
                }
            }
            if let Some(g) = got {
                sections.insert(0, g);
            }
        }
        if sections.is_empty() {
            return Ok(Json::Null);
        }
        let (rs, re) = range.unwrap_or((off, off));
        Ok(obj(vec![("contents", obj(vec![("kind", s("markdown")), ("value", s(&sections.join("\n\n---\n\n")))])), ("range", lines.range(&text, rs, re))]))
    }

    fn name_hover(&mut self, uri: &str, text: &str, w: &Word, lower: &str) -> Option<String> {
        let ls = line_start(text, w.start);
        let before = &text[ls..w.start];
        let after = &text[w.end..];
        let call_paren = after.starts_with('(');
        let prev = last_word(before).to_ascii_lowercase();
        // routines, constants and enum members the file or the project declares come first
        if let Some((_, parsed, a, project)) = self.analysed(uri) {
            if let Some(sig) = a.routines.get(lower) {
                return Some(format!("```tfmd-basic\n{}\n```\n\nA routine of this file.", sig_text(lower, sig)));
            }
            if let Some((_, detail, _)) = constants(&parsed).into_iter().find(|(n, _, _)| n == lower) {
                return Some(format!("```tfmd-basic\n{}\n```", detail));
            }
            if prev == "call" || (call_paren && !tables::FUNCTIONS.contains(&lower)) {
                let dir = self.docs.get(uri).and_then(|d| d.path.clone()).and_then(|p| p.parent().map(|x| x.to_path_buf()));
                if let Some(sig) = program_sig(&project, dir.as_deref(), lower) {
                    return Some(format!("```tfmd-basic\n{}\n```\n\nA program of the project.", sig_text(lower, &Sig { local: false, ..sig })));
                }
            }
        }
        if call_paren {
            if let Some(h) = reference::function_hover(lower) {
                return Some(h);
            }
        }
        // a statement word: first on its line (after a label), or after THEN / ELSE
        let b = before.trim();
        let at_start = b.is_empty()
            || matches!(prev.as_str(), "then" | "else" | "do" | "repeat")
            || (b.ends_with(':') && b[..b.len() - 1].chars().all(is_word));
        let phrase = if prev == "begin" || prev == "local" { Some(format!("{} {}", prev, lower)) } else { None };
        if let Some(ph) = phrase {
            if let Some(h) = reference::statement_hover(&ph) {
                return Some(h);
            }
        }
        if at_start {
            if lower == "begin" || lower == "local" {
                let next = first_word(after).to_ascii_lowercase();
                if let Some(h) = reference::statement_hover(&format!("{} {}", lower, next)) {
                    return Some(h);
                }
            }
            if let Some(h) = reference::statement_hover(lower) {
                return Some(h);
            }
        }
        if !call_paren {
            return reference::function_hover(lower).filter(|_| tables::FUNCTIONS.contains(&lower) && tables::function_status(lower) == "removed");
        }
        None
    }

    // ---- completion ------------------------------------------------------------------------------------------

    fn completion(&mut self, p: &Json) -> RpcResult {
        let uri = self.doc_uri(p)?.to_string();
        let (line, ch) = get(p, "position").and_then(read_position).ok_or((INVALID_PARAMS, "position is required".to_string()))?;
        let text = self.docs[&uri].text.clone();
        let lines = Lines::new(&text);
        let off = lines.offset(&text, line, ch);
        let mut pstart = off;
        for (i, c) in text[..off].char_indices().rev() {
            if is_word(c) {
                pstart = i;
            } else {
                break;
            }
        }
        let prefix = text[pstart..off].to_ascii_lowercase();
        let before = &text[line_start(&text, pstart)..pstart];
        let after_call = last_word(before).eq_ignore_ascii_case("call");
        let range = lines.range(&text, pstart, off);
        let mut items: Vec<Json> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut add = |label: &str, kind: i64, detail: &str, group: &str| {
            if !label.starts_with(prefix.as_str()) || !seen.insert(label.to_string()) {
                return;
            }
            items.push(obj(vec![
                ("label", s(label)),
                ("kind", n(kind)),
                ("detail", s(detail)),
                ("sortText", s(&format!("{}{}", group, label))),
                ("textEdit", obj(vec![("range", range.clone()), ("newText", s(label))])),
            ]));
        };
        if prefix.starts_with('@') {
            for (name, _) in tables::AT_VARS {
                add(&format!("@{}", name), 6, "system variable", "1");
            }
        } else if prefix.starts_with('$') {
            if before.trim().is_empty() {
                for (name, meaning) in tables::DIRECTIVES {
                    if !meaning.starts_with("REMOVED") {
                        add(&format!("${}", name), 14, meaning, "1");
                    }
                }
            }
        } else if after_call {
            if let Some((_, _, a, project)) = self.analysed(&uri) {
                for (name, sig) in &a.routines {
                    add(name, 3, &sig_text(name, sig), "1");
                }
                if let Some(src) = &project.sources {
                    for name in src.keys() {
                        add(name, 3, "program of the project", "2");
                    }
                }
            }
        } else {
            if let Some((_, parsed, a, _)) = self.analysed(&uri) {
                let mut declared: BTreeSet<&String> = BTreeSet::new();
                declared.extend(a.assigned.keys());
                declared.extend(a.params.iter());
                declared.extend(a.declared.iter());
                declared.extend(a.matrices.iter());
                for name in declared {
                    if !a.consts.contains(name) && !a.equates.contains_key(name) {
                        add(name, 6, "variable", "1");
                    }
                }
                for (name, sig) in &a.routines {
                    add(name, 3, &sig_text(name, sig), "1");
                }
                for name in a.equates.keys() {
                    add(name, 21, "constant", "1");
                }
                for (name, detail, member) in constants(&parsed) {
                    add(&name, if member { 20 } else { 21 }, &detail, "1");
                }
            }
            for v in tables::VERBS {
                if tables::statement_status(v.name) == "runs" {
                    let detail = reference::STATEMENTS.iter().find(|e| e.name == v.name).map(|e| e.signature).unwrap_or(v.category);
                    add(&tables::spelled(v.name), 14, detail, "2");
                }
            }
            for st in ["begin case", "begin transaction", "loop", "for", "for each", "try", "catch", "finally", "enum", "const", "local", "local subroutine", "local function", "subroutine", "function", "program", "test", "common", "class"] {
                let detail = tables::STRUCTURED.iter().find(|(n, _)| *n == st).map(|(_, d)| *d).unwrap_or("statement");
                add(st, 14, detail, "2");
            }
            for f in tables::FUNCTIONS_RUN {
                let detail = reference::FUNCTIONS.iter().find(|e| e.name == *f).map(|e| e.signature).unwrap_or("function");
                add(&tables::spelled(f), 3, detail, "3");
            }
            for k in ["and", "or", "not", "matches", "between", "as", "do", "else", "from", "in", "locked", "next", "on", "repeat", "setting", "then", "to", "until", "while", "step", "each", "case", "end", "error"] {
                add(k, 14, "keyword", "4");
            }
        }
        Ok(Json::Arr(items))
    }

    // ---- symbols ---------------------------------------------------------------------------------------------

    fn document_symbol(&mut self, p: &Json) -> RpcResult {
        let uri = self.doc_uri(p)?.to_string();
        let text = self.docs[&uri].text.clone();
        let parsed = parse(&text);
        let lines = Lines::new(&text);
        Ok(Json::Arr(symbols(&parsed.program.body, &text, &lines, false)))
    }

    // ---- formatting ------------------------------------------------------------------------------------------

    fn formatting(&mut self, p: &Json) -> RpcResult {
        let uri = self.doc_uri(p)?.to_string();
        let text = self.docs[&uri].text.clone();
        match format_source(&uri, &text) {
            // a file with syntax errors is left as it is
            Err(_) => Ok(Json::Null),
            Ok(t) if t == text => Ok(Json::Arr(vec![])),
            Ok(t) => {
                let lines = Lines::new(&text);
                Ok(Json::Arr(vec![obj(vec![("range", lines.range(&text, 0, text.len())), ("newText", s(&t))])]))
            }
        }
    }

    // ---- code actions ----------------------------------------------------------------------------------------

    fn code_action(&mut self, p: &Json) -> RpcResult {
        let uri = self.doc_uri(p)?.to_string();
        let doc = &self.docs[&uri];
        let lines = Lines::new(&doc.text);
        let r = get(p, "range").ok_or((INVALID_PARAMS, "range is required".to_string()))?;
        let a = get(r, "start").and_then(read_position).ok_or((INVALID_PARAMS, "bad range".to_string()))?;
        let b = get(r, "end").and_then(read_position).ok_or((INVALID_PARAMS, "bad range".to_string()))?;
        let (mut rs, mut re) = (lines.offset(&doc.text, a.0, a.1), lines.offset(&doc.text, b.0, b.1));
        if rs > re {
            std::mem::swap(&mut rs, &mut re);
        }
        let only: Vec<String> = get(p, "context")
            .and_then(|c| get(c, "only"))
            .and_then(as_arr)
            .map(|v| v.iter().filter_map(|x| as_str(x).map(|s| s.to_string())).collect())
            .unwrap_or_default();
        let mut actions: Vec<Json> = Vec::new();
        if kind_wanted(&only, "quickfix") {
            for d in &doc.diags {
                let Some(fix) = &d.fix else { continue };
                if !(d.start <= re && rs <= d.end) {
                    continue;
                }
                let edits: Vec<Json> =
                    fix.edits.iter().map(|e| obj(vec![("range", lines.range(&doc.text, e.start, e.end)), ("newText", s(&e.replacement))])).collect();
                actions.push(obj(vec![
                    ("title", s(&fix.description)),
                    ("kind", s("quickfix")),
                    ("diagnostics", Json::Arr(vec![diag_json(d, &doc.text, &lines)])),
                    ("isPreferred", Json::Bool(true)),
                    ("edit", obj(vec![("changes", obj(vec![(uri.as_str(), Json::Arr(edits))]))])),
                ]));
            }
        }
        // "fix all" is `lint --fix`: the mechanical fixes only (a did-you-mean rename is a guess a person confirms)
        if kind_wanted(&only, "source.fixAll") {
            let text = doc.text.clone();
            if let Some((name, _, opts)) = self.options(&uri) {
                let r = fix_source(&name, &text, &opts);
                if r.applied > 0 && r.text != text {
                    let whole = obj(vec![("range", lines.range(&text, 0, text.len())), ("newText", s(&r.text))]);
                    actions.push(obj(vec![
                        ("title", s(&format!("Apply the mechanical tfmd BASIC fixes in this file ({})", r.applied))),
                        ("kind", s("source.fixAll")),
                        ("edit", obj(vec![("changes", obj(vec![(uri.as_str(), Json::Arr(vec![whole]))]))])),
                    ]));
                }
            }
        }
        Ok(Json::Arr(actions))
    }
}

fn log_message(kind: i64, message: &str) -> Json {
    notification("window/logMessage", obj(vec![("type", n(kind)), ("message", s(message))]))
}

/// A finding as an LSP diagnostic.
pub fn diag_json(d: &Diagnostic, text: &str, lines: &Lines) -> Json {
    let mut message = d.message.clone();
    if let Some(h) = d.help() {
        message.push_str("\nhelp: ");
        message.push_str(&h);
    }
    obj(vec![
        ("range", lines.range(text, d.start, d.end)),
        ("severity", n(severity_number(d.severity))),
        ("code", s(d.code)),
        ("codeDescription", obj(vec![("href", s(&format!("tfmd-explain:{}", d.code)))])),
        ("source", s(SOURCE)),
        ("message", s(&message)),
        ("data", obj(vec![("explain", s(&reference::explain_command(d.code))), ("fix", Json::Bool(d.fix.is_some()))])),
    ])
}

/// The furthest byte any statement of the list reaches.
fn reach(stmts: &[basic_syntax::Stmt]) -> usize {
    let mut e = 0;
    walk::walk_stmts(stmts, &mut |s| e = e.max(s.span.end));
    e
}

fn symbols(body: &[basic_syntax::Stmt], text: &str, lines: &Lines, in_class: bool) -> Vec<Json> {
    let mut v = Vec::new();
    for st in body {
        let start = st.span.start.min(text.len());
        let (name, kind, detail, children, end): (String, i64, String, Vec<Json>, usize) = match &st.kind {
            StmtKind::Header { kind, name, params, .. } => {
                let k = match kind.as_str() {
                    "subroutine" | "function" => 12,
                    _ => 2,
                };
                (name.clone(), k, format!("{} ({})", kind, params_text(params)), Vec::new(), st.span.end)
            }
            StmtKind::Routine { kind, name, params, body, .. } if !name.is_empty() => {
                let children = symbols(body, text, lines, false);
                (name.clone(), if in_class { 6 } else { 12 }, format!("{} ({})", kind, params_text(params)), children, st.span.end.max(reach(body)))
            }
            StmtKind::Block { verb, items, body, .. } if verb == "class" => {
                let name = match items.first() {
                    Some(basic_syntax::Item::Expr(Expr::Name(n, _))) => n.clone(),
                    _ => "class".to_string(),
                };
                (name, 5, "class".to_string(), symbols(body, text, lines, true), st.span.end.max(reach(body)))
            }
            StmtKind::Enum { name, members, .. } => {
                let mut next: i64 = 0;
                let mut kids = Vec::new();
                for m in members {
                    let val = match &m.value {
                        Some(Expr::Num(n, _)) => n.parse::<i64>().ok(),
                        Some(_) => None,
                        None => Some(next),
                    };
                    if let Some(x) = val {
                        next = x + 1;
                    }
                    // the member's own place: its name inside the enum's text
                    let hay = text[start..st.span.end.min(text.len())].to_ascii_lowercase();
                    let at = hay.find(&m.name).map(|i| start + i).unwrap_or(start);
                    let r = lines.range(text, at, at + m.name.len());
                    kids.push(obj(vec![
                        ("name", s(&m.name)),
                        ("detail", s(&val.map(|x| x.to_string()).unwrap_or_default())),
                        ("kind", n(22)),
                        ("range", r.clone()),
                        ("selectionRange", r),
                    ]));
                }
                (name.clone(), 10, "enum".to_string(), kids, st.span.end)
            }
            StmtKind::Const { name, value } => (name.clone(), 14, format!("= {}", format_expr(value)), Vec::new(), st.span.end),
            _ => continue,
        };
        let end = end.min(text.len()).max(start);
        let hay = text[start..end].to_ascii_lowercase();
        // the name is searched after the first word (`local subroutine NAME`, `const NAME`)
        let skip = hay.find(|c: char| c.is_whitespace()).unwrap_or(0);
        let at = hay[skip..].find(&name).map(|i| start + skip + i).unwrap_or(start);
        let sel_end = (at + name.len()).min(end.max(at));
        let mut fields = vec![
            ("name", s(&name)),
            ("detail", s(&detail)),
            ("kind", n(kind)),
            ("range", lines.range(text, start, end)),
            ("selectionRange", lines.range(text, at, sel_end)),
        ];
        if !children.is_empty() {
            fields.push(("children", Json::Arr(children)));
        }
        v.push(obj(fields));
    }
    v
}
