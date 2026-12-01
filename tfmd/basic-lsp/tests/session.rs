// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Scripted sessions over in-memory pipes: the whole client side is written as framed messages, the server
//! runs to the end of the input, and the replies are read back.

use basic_lsp::rpc::{as_arr, as_i64, as_str, get};
use std::io::Cursor;
use text::json::{parse, Json};

struct Script {
    input: Vec<u8>,
    next: i64,
}

fn frame(body: &str) -> Vec<u8> {
    format!("Content-Length: {}\r\n\r\n{}", body.len(), body).into_bytes()
}

fn j(text: &str) -> Json {
    parse(text).unwrap_or_else(|e| panic!("bad test json {}: {:?}", text, e))
}

impl Script {
    fn new() -> Script {
        Script { input: Vec::new(), next: 0 }
    }
    fn raw(&mut self, bytes: &[u8]) {
        self.input.extend_from_slice(bytes);
    }
    fn request(&mut self, method: &str, params: &str) -> i64 {
        self.next += 1;
        let body = format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"method\":\"{}\",\"params\":{}}}", self.next, method, params);
        self.input.extend(frame(&body));
        self.next
    }
    fn notify(&mut self, method: &str, params: &str) {
        let body = format!("{{\"jsonrpc\":\"2.0\",\"method\":\"{}\",\"params\":{}}}", method, params);
        self.input.extend(frame(&body));
    }
    fn start(&mut self) {
        self.request("initialize", "{\"processId\":null,\"rootUri\":null,\"capabilities\":{}}");
        self.notify("initialized", "{}");
    }
    fn open(&mut self, uri: &str, text: &str) {
        let p = format!("{{\"textDocument\":{{\"uri\":\"{}\",\"languageId\":\"tfmd-basic\",\"version\":1,\"text\":{}}}}}", uri, Json::Str(text.to_string()).to_text());
        self.notify("textDocument/didOpen", &p);
    }
    fn finish(&mut self) {
        self.request("shutdown", "null");
        self.notify("exit", "null");
    }
    fn run(&self) -> (Vec<Json>, i32) {
        let mut out: Vec<u8> = Vec::new();
        let code = basic_lsp::run(Cursor::new(self.input.clone()), &mut out);
        (read_frames(&out), code)
    }
}

fn read_frames(mut b: &[u8]) -> Vec<Json> {
    let mut v = Vec::new();
    while !b.is_empty() {
        let s = std::str::from_utf8(b).expect("utf-8 output");
        let end = s.find("\r\n\r\n").expect("header end");
        let head = &s[..end];
        let len: usize = head.strip_prefix("Content-Length: ").expect("Content-Length first").trim().parse().unwrap();
        let body = &s[end + 4..end + 4 + len];
        v.push(j(body));
        b = &b[end + 4 + len..];
    }
    v
}

fn reply(out: &[Json], id: i64) -> &Json {
    out.iter().find(|m| get(m, "id").and_then(as_i64) == Some(id)).unwrap_or_else(|| panic!("no reply to {}", id))
}

fn result(out: &[Json], id: i64) -> &Json {
    let r = reply(out, id);
    get(r, "result").unwrap_or_else(|| panic!("reply {} is an error: {}", id, r.to_text()))
}

fn error_code(out: &[Json], id: i64) -> i64 {
    get(get(reply(out, id), "error").expect("an error"), "code").and_then(as_i64).unwrap()
}

/// The last diagnostics published for a document.
fn published<'a>(out: &'a [Json], uri: &str) -> &'a [Json] {
    out.iter()
        .rev()
        .find(|m| get(m, "method").and_then(as_str) == Some("textDocument/publishDiagnostics") && get(get(m, "params").unwrap(), "uri").and_then(as_str) == Some(uri))
        .and_then(|m| get(get(m, "params").unwrap(), "diagnostics").and_then(as_arr))
        .unwrap_or_else(|| panic!("nothing published for {}", uri))
}

fn labels(list: &Json) -> Vec<String> {
    as_arr(list).unwrap().iter().map(|i| as_str(get(i, "label").unwrap()).unwrap().to_string()).collect()
}

fn pos(j: &Json) -> (i64, i64) {
    (as_i64(get(j, "line").unwrap()).unwrap(), as_i64(get(j, "character").unwrap()).unwrap())
}

/// Apply LSP text edits (ASCII text) to a text.
fn apply(text: &str, edits: &[Json]) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let off = |p: (i64, i64)| -> usize { lines[..p.0 as usize].iter().map(|l| l.len() + 1).sum::<usize>() + p.1 as usize };
    let mut es: Vec<(usize, usize, String)> = edits
        .iter()
        .map(|e| {
            let r = get(e, "range").unwrap();
            (off(pos(get(r, "start").unwrap())), off(pos(get(r, "end").unwrap())), as_str(get(e, "newText").unwrap()).unwrap().to_string())
        })
        .collect();
    es.sort();
    let mut out = text.to_string();
    for (a, b, t) in es.into_iter().rev() {
        out.replace_range(a..b, &t);
    }
    out
}

const URI: &str = "file:///tmp/tfmd-lsp-test/main.bas";

#[test]
fn a_whole_session() {
    let src = "total = 1\nprint totl\n";
    let mut s = Script::new();
    s.start();
    s.open(URI, src);
    // a code action over the error
    let act = s.request(
        "textDocument/codeAction",
        &format!("{{\"textDocument\":{{\"uri\":\"{}\"}},\"range\":{{\"start\":{{\"line\":1,\"character\":6}},\"end\":{{\"line\":1,\"character\":6}}}},\"context\":{{\"diagnostics\":[]}}}}", URI),
    );
    // hover on the statement and on the misspelt name
    let h_print = s.request("textDocument/hover", &format!("{{\"textDocument\":{{\"uri\":\"{}\"}},\"position\":{{\"line\":1,\"character\":2}}}}", URI));
    let h_diag = s.request("textDocument/hover", &format!("{{\"textDocument\":{{\"uri\":\"{}\"}},\"position\":{{\"line\":1,\"character\":8}}}}", URI));
    let h_none = s.request("textDocument/hover", &format!("{{\"textDocument\":{{\"uri\":\"{}\"}},\"position\":{{\"line\":0,\"character\":7}}}}", URI));
    let init_id = 1;
    s.finish();
    let (out, code) = s.run();
    assert_eq!(code, 0);

    // initialize: the capabilities the server offers
    let caps = get(result(&out, init_id), "capabilities").unwrap();
    assert_eq!(get(caps, "hoverProvider"), Some(&Json::Bool(true)));
    assert_eq!(get(caps, "documentFormattingProvider"), Some(&Json::Bool(true)));
    assert_eq!(get(get(result(&out, init_id), "serverInfo").unwrap(), "name").and_then(as_str), Some("tfmd-basic-lsp"));

    // the diagnostic: B0111 on `totl`, line 1, characters 6 to 10, an error from tfmd-basic
    let ds = published(&out, URI);
    let d = ds.iter().find(|d| get(d, "code").and_then(as_str) == Some("B0111")).expect("B0111");
    let r = get(d, "range").unwrap();
    assert_eq!(pos(get(r, "start").unwrap()), (1, 6));
    assert_eq!(pos(get(r, "end").unwrap()), (1, 10));
    assert_eq!(get(d, "severity").and_then(as_i64), Some(1));
    assert_eq!(get(d, "source").and_then(as_str), Some("tfmd-basic"));
    let msg = as_str(get(d, "message").unwrap()).unwrap();
    assert!(msg.contains("TOTL") && msg.contains("help: replace TOTL by TOTAL"), "{}", msg);
    assert_eq!(as_str(get(get(d, "codeDescription").unwrap(), "href").unwrap()), Some("tfmd-explain:B0111"));
    assert_eq!(as_str(get(get(d, "data").unwrap(), "explain").unwrap()), Some("tfmd basic explain B0111"));

    // the code action carries the machine fix as a workspace edit
    let acts = as_arr(result(&out, act)).unwrap();
    let fix = acts.iter().find(|a| get(a, "kind").and_then(as_str) == Some("quickfix")).expect("a quick fix");
    let edits = as_arr(get(get(get(fix, "edit").unwrap(), "changes").unwrap(), URI).unwrap()).unwrap();
    assert_eq!(apply(src, edits), "total = 1\nprint total\n");

    // hover on `print`: the reference entry; on the misspelt name: the code's explanation
    let hp = as_str(get(get(result(&out, h_print), "contents").unwrap(), "value").unwrap()).unwrap();
    assert!(hp.contains("print item [: item ...]") && hp.contains("Example"), "{}", hp);
    let hd = as_str(get(get(result(&out, h_diag), "contents").unwrap(), "value").unwrap()).unwrap();
    assert!(hd.contains("B0111") && hd.contains("tfmd basic explain B0111"), "{}", hd);
    assert_eq!(result(&out, h_none), &Json::Null);
}

#[test]
fn completion_offers_what_runs_and_the_names_of_the_file() {
    let mut s = Script::new();
    s.start();
    s.open("file:///tmp/tfmd-lsp-test/a.bas", "pri");
    s.open("file:///tmp/tfmd-lsp-test/b.bas", "cr");
    s.open("file:///tmp/tfmd-lsp-test/c.bas", "const rate = 2\nenum status\n   open, paid\nend enum\nmyvar = 1\nlocal subroutine tally(a)\nend\nprint my");
    s.open("file:///tmp/tfmd-lsp-test/d.bas", "x = upc");
    let at = |s: &mut Script, uri: &str, l: i64, c: i64| s.request("textDocument/completion", &format!("{{\"textDocument\":{{\"uri\":\"{}\"}},\"position\":{{\"line\":{},\"character\":{}}}}}", uri, l, c));
    let a = at(&mut s, "file:///tmp/tfmd-lsp-test/a.bas", 0, 3);
    let b = at(&mut s, "file:///tmp/tfmd-lsp-test/b.bas", 0, 2);
    let c = at(&mut s, "file:///tmp/tfmd-lsp-test/c.bas", 7, 8);
    let c_all = at(&mut s, "file:///tmp/tfmd-lsp-test/c.bas", 7, 0);
    let d = at(&mut s, "file:///tmp/tfmd-lsp-test/d.bas", 0, 7);
    s.finish();
    let (out, _) = s.run();
    let la = labels(result(&out, a));
    assert!(la.contains(&"print".to_string()), "{:?}", la);
    assert!(!la.contains(&"crt".to_string()));
    let lb = labels(result(&out, b));
    assert!(!lb.contains(&"crt".to_string()), "a removed statement is never offered: {:?}", lb);
    let lc = labels(result(&out, c));
    assert!(lc.contains(&"myvar".to_string()), "{:?}", lc);
    let all = labels(result(&out, c_all));
    for want in ["rate", "status.open", "status.paid", "tally", "myvar", "print", "len", "then"] {
        assert!(all.contains(&want.to_string()), "{} missing", want);
    }
    // a function that is removed, a function that does not run yet and a removed statement are not offered
    for not in ["crt", "display", "goto", "minimum", "length", "getenv", "cat", "andalso"] {
        assert!(!all.contains(&not.to_string()), "{} offered", not);
    }
    assert!(labels(result(&out, d)).contains(&"upcase".to_string()));
    // an item replaces the word being typed
    let first = &as_arr(result(&out, a)).unwrap()[0];
    let te = get(first, "textEdit").unwrap();
    assert_eq!(pos(get(get(te, "range").unwrap(), "start").unwrap()), (0, 0));
    assert_eq!(pos(get(get(te, "range").unwrap(), "end").unwrap()), (0, 3));
}

#[test]
fn symbols_of_a_program() {
    let src = "program demo\nconst rate = 2\nenum status\n   open, paid = 5\nend enum\nprint 'a'\nlocal subroutine tally(a, b)\n   print a\nend\nlocal function twice(n)\n   return n * 2\nend\n";
    let mut s = Script::new();
    s.start();
    s.open(URI, src);
    let r = s.request("textDocument/documentSymbol", &format!("{{\"textDocument\":{{\"uri\":\"{}\"}}}}", URI));
    s.finish();
    let (out, _) = s.run();
    let syms = as_arr(result(&out, r)).unwrap();
    let names: Vec<&str> = syms.iter().map(|x| as_str(get(x, "name").unwrap()).unwrap()).collect();
    assert_eq!(names, vec!["demo", "rate", "status", "tally", "twice"]);
    let kinds: Vec<i64> = syms.iter().map(|x| as_i64(get(x, "kind").unwrap()).unwrap()).collect();
    assert_eq!(kinds, vec![2, 14, 10, 12, 12]);
    // the enum carries its members; a selection lies inside its range
    let en = &syms[2];
    let members = as_arr(get(en, "children").unwrap()).unwrap();
    assert_eq!(members.len(), 2);
    assert_eq!(as_str(get(&members[1], "detail").unwrap()), Some("5"));
    let tally = &syms[3];
    assert_eq!(pos(get(get(tally, "selectionRange").unwrap(), "start").unwrap()), (6, 17));
    assert_eq!(pos(get(get(tally, "range").unwrap(), "end").unwrap()).0, 8, "the range reaches the closing END");
}

#[test]
fn malformed_messages_get_the_protocols_errors() {
    let mut s = Script::new();
    // before initialize
    let early = s.request("textDocument/hover", "{}");
    s.raw(&frame("{this is not json"));
    s.raw(&frame("[1, 2]"));
    s.raw(&frame("{\"jsonrpc\":\"2.0\",\"id\":900}"));
    s.raw(b"Content-Length: banana\r\n\r\n");
    s.raw(b"X-Junk\r\n\r\n");
    s.start();
    let nomethod = s.request("no/such/method", "{}");
    let noparams = s.request("textDocument/hover", "{}");
    let notopen = s.request("textDocument/hover", "{\"textDocument\":{\"uri\":\"file:///nowhere.bas\"},\"position\":{\"line\":0,\"character\":0}}");
    let again = s.request("initialize", "{}");
    // a notification with bad parameters is logged, not fatal
    s.notify("textDocument/didOpen", "{\"textDocument\":42}");
    s.notify("textDocument/didChange", "{\"textDocument\":{\"uri\":\"file:///nowhere.bas\"},\"contentChanges\":[]}");
    s.notify("$/cancelRequest", "{\"id\":1}");
    s.notify("no/such/notification", "null");
    s.open(URI, "print 1\n");
    // a position far beyond the text and a change range beyond it are clamped
    let far = s.request("textDocument/hover", &format!("{{\"textDocument\":{{\"uri\":\"{}\"}},\"position\":{{\"line\":99,\"character\":99}}}}", URI));
    s.notify(
        "textDocument/didChange",
        &format!("{{\"textDocument\":{{\"uri\":\"{}\",\"version\":2}},\"contentChanges\":[{{\"range\":{{\"start\":{{\"line\":50,\"character\":0}},\"end\":{{\"line\":60,\"character\":0}}}},\"text\":\"print 2\\n\"}}]}}", URI),
    );
    let tail = s.request("shutdown", "null");
    let after = s.request("textDocument/hover", "{}");
    s.notify("exit", "null");
    let (out, code) = s.run();
    assert_eq!(code, 0);
    assert_eq!(error_code(&out, early), -32002);
    let nulls: Vec<i64> = out.iter().filter(|m| get(m, "id") == Some(&Json::Null)).map(|m| get(get(m, "error").unwrap(), "code").and_then(as_i64).unwrap()).collect();
    assert_eq!(nulls, vec![-32700, -32600, -32600, -32600], "parse error, a non-object, two bad headers");
    assert_eq!(error_code(&out, 900), -32600, "a message with an id and no method");
    assert_eq!(error_code(&out, nomethod), -32601);
    assert_eq!(error_code(&out, noparams), -32602);
    assert_eq!(error_code(&out, notopen), -32602);
    assert_eq!(error_code(&out, again), -32600);
    assert_eq!(result(&out, far), &Json::Null);
    assert_eq!(result(&out, tail), &Json::Null);
    assert_eq!(error_code(&out, after), -32600);
    let logs = out.iter().filter(|m| get(m, "method").and_then(as_str) == Some("window/logMessage")).count();
    assert!(logs >= 2, "bad notifications are logged: {}", logs);
}

#[test]
fn exit_without_shutdown_is_a_failure_and_end_of_input_too() {
    let mut s = Script::new();
    s.start();
    s.notify("exit", "null");
    assert_eq!(s.run().1, 1);
    let mut s = Script::new();
    s.start();
    assert_eq!(s.run().1, 1);
    let mut s = Script::new();
    s.start();
    s.request("shutdown", "null");
    assert_eq!(s.run().1, 0, "end of input after shutdown");
}

#[test]
fn incremental_changes_and_utf16_columns() {
    // an emoji is two UTF-16 units and four bytes: the column of the error must count units
    let src = "total = 1\nprint '\u{1F600}':totl\n";
    let mut s = Script::new();
    s.start();
    s.open(URI, src);
    // fix it by replacing `totl` (line 1, units 11 to 15) with `total`
    s.notify(
        "textDocument/didChange",
        &format!("{{\"textDocument\":{{\"uri\":\"{}\",\"version\":2}},\"contentChanges\":[{{\"range\":{{\"start\":{{\"line\":1,\"character\":11}},\"end\":{{\"line\":1,\"character\":15}}}},\"text\":\"total\"}}]}}", URI),
    );
    s.notify("textDocument/didClose", &format!("{{\"textDocument\":{{\"uri\":\"{}\"}}}}", URI));
    s.finish();
    let (out, _) = s.run();
    let all: Vec<&Json> = out.iter().filter(|m| get(m, "method").and_then(as_str) == Some("textDocument/publishDiagnostics")).collect();
    assert_eq!(all.len(), 3, "open, change, close");
    let first = as_arr(get(get(all[0], "params").unwrap(), "diagnostics").unwrap()).unwrap();
    let d = first.iter().find(|d| get(d, "code").and_then(as_str) == Some("B0111")).expect("B0111");
    assert_eq!(pos(get(get(d, "range").unwrap(), "start").unwrap()), (1, 11));
    assert_eq!(pos(get(get(d, "range").unwrap(), "end").unwrap()), (1, 15));
    let second = as_arr(get(get(all[1], "params").unwrap(), "diagnostics").unwrap()).unwrap();
    assert!(second.iter().all(|d| get(d, "code").and_then(as_str) != Some("B0111")), "fixed by the change");
    assert_eq!(get(get(all[1], "params").unwrap(), "version").and_then(as_i64), Some(2));
    assert!(as_arr(get(get(all[2], "params").unwrap(), "diagnostics").unwrap()).unwrap().is_empty(), "closing clears the file's findings");
}

#[test]
fn formatting_and_the_fix_all_action() {
    let src = "a = 1\nb = 2\nc = 3\nx = a and b or c\nprint x\n";
    let mut s = Script::new();
    s.start();
    s.open(URI, "if 1 = 1 then print 'a' else print 'b'\n");
    s.open("file:///tmp/tfmd-lsp-test/bad.bas", "x = (\n");
    s.open("file:///tmp/tfmd-lsp-test/fix.bas", src);
    let fmt = s.request("textDocument/formatting", &format!("{{\"textDocument\":{{\"uri\":\"{}\"}},\"options\":{{\"tabSize\":3,\"insertSpaces\":true}}}}", URI));
    let bad = s.request("textDocument/formatting", "{\"textDocument\":{\"uri\":\"file:///tmp/tfmd-lsp-test/bad.bas\"},\"options\":{}}");
    let all = s.request(
        "textDocument/codeAction",
        "{\"textDocument\":{\"uri\":\"file:///tmp/tfmd-lsp-test/fix.bas\"},\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":0}},\"context\":{\"diagnostics\":[],\"only\":[\"source.fixAll\"]}}",
    );
    s.finish();
    let (out, _) = s.run();
    // formatting is the formatter's own output, as one edit; a file that does not parse is left alone
    let r = result(&out, fmt);
    let want = basic_check::format_source("x", "if 1 = 1 then print 'a' else print 'b'\n").unwrap();
    match as_arr(r).unwrap() {
        [] => assert_eq!(want, "if 1 = 1 then print 'a' else print 'b'\n"),
        [e] => assert_eq!(as_str(get(e, "newText").unwrap()), Some(want.as_str())),
        other => panic!("{} edits", other.len()),
    }
    assert_eq!(result(&out, bad), &Json::Null);
    let acts = as_arr(result(&out, all)).unwrap();
    assert_eq!(acts.len(), 1);
    assert_eq!(as_str(get(&acts[0], "kind").unwrap()), Some("source.fixAll"));
    let edits = as_arr(get(get(get(&acts[0], "edit").unwrap(), "changes").unwrap(), "file:///tmp/tfmd-lsp-test/fix.bas").unwrap()).unwrap();
    assert_eq!(apply(src, edits), "a = 1\nb = 2\nc = 3\nx = (a and b) or c\nprint x\n");
}

#[test]
fn hover_on_functions_removed_forms_and_codes() {
    let src = "x = len('abc')\ny = minimum(1, 2)\ncrt x\n* see B0111 for this\nprint y\n";
    let mut s = Script::new();
    s.start();
    s.open(URI, src);
    let h = |s: &mut Script, l: i64, c: i64| s.request("textDocument/hover", &format!("{{\"textDocument\":{{\"uri\":\"{}\"}},\"position\":{{\"line\":{},\"character\":{}}}}}", URI, l, c));
    let len = h(&mut s, 0, 6);
    let minimum = h(&mut s, 1, 6);
    let crt = h(&mut s, 2, 1);
    let code = h(&mut s, 3, 8);
    let ex = s.request("tfmd/explain", "{\"code\":\"B0111\"}");
    let unknown = s.request("tfmd/explain", "{\"code\":\"ZZZ\"}");
    s.finish();
    let (out, _) = s.run();
    let text = |id: i64| as_str(get(get(result(&out, id), "contents").unwrap(), "value").unwrap()).unwrap().to_string();
    assert!(text(len).contains("len(s)") && text(len).contains("function"));
    assert!(text(minimum).contains("removed") && text(minimum).contains("min"), "{}", text(minimum));
    assert!(text(crt).contains("removed") && text(crt).contains("print"), "{}", text(crt));
    assert!(text(code).contains("variable read but never assigned"));
    assert!(as_str(get(result(&out, ex), "text").unwrap()).unwrap().starts_with("B0111"));
    assert_eq!(error_code(&out, unknown), -32602);
}

#[test]
fn calls_resolve_against_the_projects_programs() {
    let root = std::env::temp_dir().join(format!("tfmd-lsp-test-{}", std::process::id()));
    let programs = root.join("programs");
    std::fs::create_dir_all(&programs).unwrap();
    std::fs::write(programs.join("greet.bas"), "subroutine greet(name, polite = 1)\nprint name\nreturn\nend\n").unwrap();
    let caller = "call greet('a', 1, 2)\n";
    let file_uri = format!("file://{}", programs.join("main.bas").display());
    let root_uri = format!("file://{}", root.display());

    let run = |with_root: bool| {
        let mut s = Script::new();
        let init = if with_root { format!("{{\"processId\":null,\"rootUri\":\"{}\",\"capabilities\":{{}}}}", root_uri) } else { "{\"rootUri\":null}".to_string() };
        s.request("initialize", &init);
        // the file is in a `programs` folder: the project is found from it even with no workspace folder
        s.open(&file_uri, caller);
        let h = s.request("textDocument/hover", &format!("{{\"textDocument\":{{\"uri\":\"{}\"}},\"position\":{{\"line\":0,\"character\":7}}}}", file_uri));
        let c = s.request("textDocument/completion", &format!("{{\"textDocument\":{{\"uri\":\"{}\"}},\"position\":{{\"line\":0,\"character\":5}}}}", file_uri));
        s.finish();
        let (out, _) = s.run();
        let codes: Vec<String> = published(&out, &file_uri).iter().map(|d| as_str(get(d, "code").unwrap()).unwrap().to_string()).collect();
        let hover = as_str(get(get(result(&out, h), "contents").unwrap(), "value").unwrap_or(&Json::Str(String::new()))).map(|s| s.to_string()).unwrap_or_default();
        (codes, hover, labels(result(&out, c)))
    };
    let (codes, hover, completion) = run(true);
    let (codes_found, ..) = run(false);
    std::fs::remove_dir_all(&root).ok();
    assert!(codes.contains(&"B0167".to_string()), "too many arguments for greet: {:?}", codes);
    assert!(codes_found.contains(&"B0167".to_string()), "found from the file's own folder: {:?}", codes_found);
    assert!(hover.contains("subroutine greet(name, polite = 1)"), "{}", hover);
    assert!(completion.contains(&"greet".to_string()), "{:?}", completion);
}

#[test]
fn the_reference_entries_are_true() {
    use basic_lsp::reference::{FUNCTIONS, STATEMENTS};
    use basic_syntax::tables;
    let opts = basic_check::Options::default();
    for e in STATEMENTS {
        let ok = tables::statement_status(e.name) == "runs";
        assert!(ok, "{} does not run", e.name);
    }
    for e in FUNCTIONS {
        assert_eq!(tables::function_status(e.name), "runs", "{} does not run", e.name);
        assert!(e.signature.starts_with(&tables::spelled(e.name)), "{}", e.signature);
    }
    for e in STATEMENTS.iter().chain(FUNCTIONS.iter()) {
        let ds = basic_check::check_source("example.bas", e.example, &opts);
        let errors: Vec<_> = ds.iter().filter(|d| d.severity == basic_syntax::codes::Severity::Error).map(|d| d.text()).collect();
        assert!(errors.is_empty(), "the example of {} has errors: {:?}\n{}", e.name, errors, e.example);
    }
}

/// Names stage 1, rows 27-28: `d.year` is an error that names `d..year`, and the quick fix writes `..` (the file is never written).
#[test]
fn a_dot_where_a_member_was_meant_is_an_error_with_a_quick_fix() {
    let src = "d = today()\nprint d.year\nend\n";
    let mut s = Script::new();
    s.start();
    s.open(URI, src);
    let act = s.request(
        "textDocument/codeAction",
        &format!("{{\"textDocument\":{{\"uri\":\"{}\"}},\"range\":{{\"start\":{{\"line\":1,\"character\":6}},\"end\":{{\"line\":1,\"character\":6}}}},\"context\":{{\"diagnostics\":[]}}}}", URI),
    );
    s.finish();
    let (out, code) = s.run();
    assert_eq!(code, 0);
    let ds = published(&out, URI);
    let d = ds.iter().find(|d| get(d, "code").and_then(as_str) == Some("B0223")).expect("B0223");
    assert_eq!(get(d, "severity").and_then(as_i64), Some(1));
    assert_eq!(pos(get(get(d, "range").unwrap(), "start").unwrap()).0, 1, "on the line of the dot");
    assert!(as_str(get(d, "message").unwrap()).unwrap().contains("d..year"));
    let acts = as_arr(result(&out, act)).unwrap();
    let fix = acts.iter().find(|a| get(a, "kind").and_then(as_str) == Some("quickfix")).expect("a quick fix");
    let edits = as_arr(get(get(get(fix, "edit").unwrap(), "changes").unwrap(), URI).unwrap()).unwrap();
    assert_eq!(apply(src, edits), "d = today()\nprint d..year\nend\n");
}

/// Names stage 5, rows 29 and 194: each computed name is marked with a hint (severity 4) saying it is checked when the program
/// runs; a name written out is not marked.
#[test]
fn a_computed_name_is_marked_with_a_hint() {
    let src = "order = read(orders, 'O1')\nf = 'amount'\nprint order{f}\nprint order{'status'}\nfname = 'orders'\nexecute $'LIST {fname}'\nend\n";
    let mut s = Script::new();
    s.start();
    s.open(URI, src);
    s.finish();
    let (out, code) = s.run();
    assert_eq!(code, 0);
    let ds = published(&out, URI);
    let hints: Vec<&Json> = ds.iter().filter(|d| get(d, "severity").and_then(as_i64) == Some(4)).collect();
    let lines: Vec<i64> = hints.iter().map(|d| pos(get(get(d, "range").unwrap(), "start").unwrap()).0).collect();
    assert_eq!(lines, vec![2, 5], "{:?}", ds);
    for h in hints {
        assert!(as_str(get(h, "message").unwrap()).unwrap().contains("checked when the program runs"));
    }
}
