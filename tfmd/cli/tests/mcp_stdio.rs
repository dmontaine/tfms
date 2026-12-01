// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The real `tfmd mcp --stdio` process against a real `tfmd serve`: lines in, lines out; the
//! token only from the environment; nothing on standard output that is not a JSON-RPC message;
//! no database file opened by the pipe (it has no dependency that could).

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn tfmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tfmd"))
}

fn run(args: &[&str], dir: &Path, key: &Path) -> (i32, String, String) {
    let o = tfmd().args(args).arg("--data-dir").arg(dir).arg("--key-file").arg(key).output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

const META: &str = r#"{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"cli-test","version":"1"},"io.modelcontextprotocol/clientCapabilities":{}}"#;

fn line(id: u64, method: &str, params: &str) -> String {
    let sep = if params.is_empty() { "" } else { "," };
    format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"method\":\"{}\",\"params\":{{{}{}\"_meta\":{}}}}}\n", id, method, params, sep, META)
}

/// Runs `tfmd mcp` with these arguments, the given environment token (or none), feeds `input` and
/// returns (exit code, stdout, stderr).
fn mcp(args: &[&str], token: Option<&str>, input: &str) -> (i32, String, String) {
    let mut cmd = tfmd();
    cmd.arg("mcp").args(args).env_remove("TFMD_TOKEN").env_remove("TFMD_SOCKET").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(t) = token {
        cmd.env("TFMD_TOKEN", t);
    }
    let mut child = cmd.spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let o = child.wait_with_output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

#[test]
fn the_stdio_pipe_serves_the_tools_with_the_environment_token_and_nothing_else() {
    let dir = PathBuf::from(format!("/tmp/tfmd-mcp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let key = dir.join("master.key");
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key).unwrap();
    f.write_all(format!("{}\n", "ef".repeat(32)).as_bytes()).unwrap();
    drop(f);
    let (data, sock) = (dir.join("data"), dir.join("tfmd.sock"));
    // A developer, a database, the two switches, a read token (the default scope).
    assert_eq!(run(&["db", "create", "main"], &data, &key).0, 0);
    std::fs::write(dir.join("bob.pw"), "bobs-long-password\n").unwrap();
    let pw = dir.join("bob.pw");
    assert_eq!(run(&["user", "add", "bob", "--password-file", pw.to_str().unwrap()], &data, &key).0, 0);
    assert_eq!(run(&["user", "role", "bob", "developer", "--db", "main"], &data, &key).0, 0);
    assert_eq!(run(&["user", "api", "bob", "on"], &data, &key).0, 0);
    assert_eq!(run(&["db", "api", "main", "on"], &data, &key).0, 0);
    let (code, tok, terr) = run(&["token", "create", "--user", "bob", "--db", "main", "--role", "developer"], &data, &key);
    assert_eq!(code, 0, "{}", terr);
    assert!(terr.contains("with scopes read;"), "{}", terr);
    let token = tok.trim().to_string();
    let (code, tlist, _) = run(&["token", "list"], &data, &key);
    assert!(code == 0 && tlist.trim_end().ends_with("active\tread"), "{}", tlist);

    // No server yet: each request with an id gets a JSON-RPC error line saying so; stdout holds nothing else.
    let (code, out, err) = mcp(&["--stdio", "--socket", sock.to_str().unwrap()], Some(&token), &line(1, "tools/list", ""));
    assert_eq!(code, 0, "{}", err);
    assert_eq!(out.lines().count(), 1);
    assert!(out.contains("could not be reached") && out.contains("\"id\":1"), "{}", out);

    // Serve, with the switches still off: a refusal comes back as a JSON-RPC error that names the server's code.
    let mut child = tfmd().args(["serve", "--port", "0", "--socket"]).arg(&sock).arg("--data-dir").arg(&data).arg("--key-file").arg(&key).stderr(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    let mut errs = BufReader::new(child.stderr.take().unwrap());
    let t0 = Instant::now();
    loop {
        let mut l = String::new();
        if errs.read_line(&mut l).unwrap() == 0 || t0.elapsed() > Duration::from_secs(20) {
            panic!("tfmd serve did not start");
        }
        if l.contains("\"msg\":\"listening\"") {
            break;
        }
    }
    let s = sock.to_str().unwrap();
    let (code, out, _) = mcp(&["--stdio", "--socket", s], Some(&token), &line(1, "tools/list", ""));
    assert_eq!(code, 0);
    assert!(out.contains("permission.denied") && out.contains("\\\"gate\\\":\\\"ai\\\"") || out.contains("\"gate\":\"ai\""), "the closed switch is the one 403 with reason gate: {}", out);

    // Switch them on (through the running server, as local administration does).
    assert_eq!(run(&["user", "ai", "bob", "on"], &data, &key).0, 0);
    assert_eq!(run(&["db", "ai", "main", "on"], &data, &key).0, 0);
    let input = format!(
        "{}{}\n{}{}",
        line(1, "tools/list", ""),
        "",
        line(2, "tools/call", r#""name":"list_databases","arguments":{}"#),
        line(3, "tools/call", r#""name":"get_record","arguments":{"db":"main"}"#),
    );
    let (code, out, err) = mcp(&["--stdio", "--socket", s], Some(&token), &input);
    assert_eq!(code, 0, "{}", err);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{}", out);
    for l in &lines {
        let j = text::json::parse(l).unwrap_or_else(|e| panic!("not JSON ({}): {}", e, l));
        assert!(l.contains("\"jsonrpc\":\"2.0\""), "{}", l);
        drop(j);
    }
    assert!(lines[0].contains("\"name\":\"get_catalog\"") && lines[1].contains("\\\"main\\\"") && lines[2].contains("\"isError\":true"), "{}", out);
    // A notification gets no line.
    let (code, out, _) = mcp(&["--stdio", "--socket", s], Some(&token), "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\",\"params\":{}}\n");
    assert_eq!((code, out.as_str()), (0, ""));
    // The same over the loopback port is not asked for here; the socket named by the environment works as well.
    let o = {
        let mut cmd = tfmd();
        cmd.args(["mcp", "--stdio"]).env("TFMD_TOKEN", &token).env("TFMD_SOCKET", s).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut c = cmd.spawn().unwrap();
        c.stdin.take().unwrap().write_all(line(1, "tools/list", "").as_bytes()).unwrap();
        c.wait_with_output().unwrap()
    };
    assert!(String::from_utf8_lossy(&o.stdout).contains("list_databases"));

    // The token comes only from the environment: none is an error and nothing is written to stdout;
    // there is no argument for it; a wrong one is refused by the server, as a JSON-RPC error line.
    let (code, out, err) = mcp(&["--stdio", "--socket", s], None, &line(1, "tools/list", ""));
    assert_eq!((code, out.as_str()), (1, ""), "{}", err);
    assert!(err.contains("TFMD_TOKEN"), "{}", err);
    let (code, out, _) = mcp(&["--stdio", "--socket", s], Some("  "), &line(1, "tools/list", ""));
    assert_eq!((code, out.as_str()), (1, ""));
    for bad in [vec!["--stdio", "--token", "x"], vec!["--stdio", "--data-dir", "/tmp"], vec!["--stdio", "--key-file", "/tmp/k"]] {
        let (code, out, err) = mcp(&bad, Some(&token), &line(1, "tools/list", ""));
        assert_eq!((code, out.as_str()), (2, ""), "{:?}: {}", bad, err);
    }
    let (code, out, _) = mcp(&[], Some(&token), "");
    assert_eq!((code, out.as_str()), (2, ""), "--stdio is required");
    let (code, out, _) = mcp(&["--stdio", "--socket", s], Some("tfmd_000000000000_wrong"), &line(1, "tools/list", ""));
    assert_eq!(code, 0);
    assert!(out.contains("401") && out.contains("auth.token_invalid") && out.lines().count() == 1, "{}", out);
    assert!(!out.contains("tfmd_000000000000_wrong") && !out.contains(&token));

    // The pipe has no way to open a database file: its only dependency is the JSON text crate.
    let manifest = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../mcpcli/Cargo.toml")).unwrap();
    let deps: Vec<&str> = manifest.split("[dependencies]").nth(1).unwrap().lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(deps, vec!["text = { path = \"../text\" }"], "mcpcli depends on nothing that reads a database");

    let _ = Command::new("kill").arg("-TERM").arg(child.id().to_string()).status();
    let _ = child.wait();
    let mut rest = String::new();
    errs.read_to_string(&mut rest).unwrap();
    assert!(!rest.contains(&token), "the token was logged");
    let _ = std::fs::remove_dir_all(&dir);
}
