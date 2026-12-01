// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd mcp --stdio`: the MCP tools over standard input and output, for a developer's local
//! agent (agents design section 2). It is a thin pipe: each line on standard input is one
//! JSON-RPC message, which it sends to the RUNNING server as the same `POST /mcp` (the headers
//! mirror the body as the transport requires), and each answer is written as one line on
//! standard output. It never opens a database file and holds no credential but the API token in
//! the environment variable `TFMD_TOKEN` (never an argument, so it is not in the process list).
//! Every rule (the person's `ai` flag, `ai_enabled`, the developer role, scopes, masking, audit,
//! limits) is the server's; this process adds none and can bypass none. The server's audit entry
//! says "via mcp stdio".

use std::io::{BufRead, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use text::json::{self, Json};

/// The server's default socket (as `tfmd serve` makes it).
pub const DEFAULT_SOCKET: &str = "/run/tfmd/tfmd.sock";

const USAGE: &str = "Usage:
  TFMD_TOKEN=tfmd_... tfmd mcp --stdio [--socket PATH | --port N]
Serves the MCP tools (those the token's scopes open; writes only ask a person) on standard input and output for an AI agent: one JSON-RPC message per line.
The API token comes from the environment (TFMD_TOKEN). The server is reached over its Unix socket (--socket,
else $TFMD_SOCKET, else /run/tfmd/tfmd.sock) or on 127.0.0.1:N (--port). The server must be running and the
token's person needs the ai flag, in a database with ai_enabled (see the agents guide).";

/// Where the server is.
#[derive(Clone, Debug)]
pub enum Target {
    Unix(PathBuf),
    Tcp(u16),
}

impl Target {
    fn describe(&self) -> String {
        match self {
            Target::Unix(p) => p.display().to_string(),
            Target::Tcp(p) => format!("127.0.0.1:{}", p),
        }
    }
}

/// Standard base64 (RFC 4648 section 4), for the `=?base64?...?=` form of `Mcp-Name`.
fn b64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(A[(n >> 18) as usize & 63] as char);
        out.push(A[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { A[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { A[n as usize & 63] as char } else { '=' });
    }
    out
}

/// A name or uri as a header value: as is when it is plain visible ASCII, else the base64 sentinel form.
fn header_value(v: &str) -> String {
    let plain = !v.is_empty() && v.bytes().all(|b| (0x20..=0x7E).contains(&b)) && v.trim() == v && !(v.starts_with("=?base64?") && v.ends_with("?="));
    if plain {
        v.to_string()
    } else {
        format!("=?base64?{}?=", b64(v.as_bytes()))
    }
}

fn get_str<'a>(j: &'a Json, k: &str) -> Option<&'a str> {
    match j {
        Json::Obj(items) => items.iter().find(|(n, _)| n == k).and_then(|(_, v)| if let Json::Str(s) = v { Some(s.as_str()) } else { None }),
        _ => None,
    }
}

fn get<'a>(j: &'a Json, k: &str) -> Option<&'a Json> {
    match j {
        Json::Obj(items) => items.iter().find(|(n, _)| n == k).map(|(_, v)| v),
        _ => None,
    }
}

/// A JSON-RPC error line for a failure of this process; `data` is the server's problem document when the server refused.
fn error_line(id: Option<&Json>, code: i64, message: &str, data: Option<Json>) -> String {
    let mut items = vec![("jsonrpc".to_string(), Json::Str("2.0".into()))];
    if let Some(i) = id {
        items.push(("id".into(), i.clone()));
    }
    let mut err = vec![("code".to_string(), Json::Num(code.to_string())), ("message".to_string(), Json::Str(message.into()))];
    if let Some(d) = data {
        err.push(("data".into(), d));
    }
    items.push(("error".into(), Json::Obj(err)));
    Json::Obj(items).to_text()
}

/// Sends one POST to the server; returns the status and the body.
fn post(target: &Target, token: &str, headers: &[(String, String)], body: &str) -> Result<(u16, Vec<u8>), String> {
    let mut req = String::from("POST /mcp HTTP/1.1\r\nHost: tfmd\r\nConnection: close\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\nX-Tfmd-Transport: stdio\r\n");
    req.push_str(&format!("Authorization: Bearer {}\r\n", token));
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    req.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    let mut raw = Vec::new();
    let io = |e: std::io::Error| e.to_string();
    match target {
        Target::Unix(p) => {
            let mut s = UnixStream::connect(p).map_err(io)?;
            s.write_all(req.as_bytes()).and_then(|_| s.write_all(body.as_bytes())).map_err(io)?;
            s.read_to_end(&mut raw).map_err(io)?;
        }
        Target::Tcp(port) => {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", *port)).map_err(io)?;
            s.write_all(req.as_bytes()).and_then(|_| s.write_all(body.as_bytes())).map_err(io)?;
            s.read_to_end(&mut raw).map_err(io)?;
        }
    }
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or("the server's answer is malformed")?;
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let status: u16 = head.split(' ').nth(1).and_then(|s| s.parse().ok()).ok_or("the server's answer has no status")?;
    Ok((status, raw[split + 4..].to_vec()))
}

/// Handles one input line: Some(output line) or None (a notification the server accepted).
pub fn handle_line(target: &Target, token: &str, line: &str) -> Option<String> {
    let Ok(msg) = json::parse(line) else {
        return Some(error_line(None, -32700, "Parse error: the line is not valid JSON.", None));
    };
    let id = get(&msg, "id").cloned();
    // The headers mirror the body; the body stays the source of truth (the server compares them).
    let mut headers: Vec<(String, String)> = Vec::new();
    let method = get_str(&msg, "method");
    if let Some(m) = method {
        headers.push(("Mcp-Method".into(), header_value(m)));
        let params = get(&msg, "params");
        let named = match m {
            "tools/call" => params.and_then(|p| get_str(p, "name")),
            "resources/read" => params.and_then(|p| get_str(p, "uri")),
            _ => None,
        };
        if let Some(n) = named {
            headers.push(("Mcp-Name".into(), header_value(n)));
        }
        if let Some(v) = params.and_then(|p| get(p, "_meta")).and_then(|m| get_str(m, "io.modelcontextprotocol/protocolVersion")) {
            headers.push(("MCP-Protocol-Version".into(), header_value(v)));
        }
    }
    let (status, body) = match post(target, token, &headers, line) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("tfmd mcp: cannot reach the server at {}: {}", target.describe(), e);
            return id.as_ref().map(|i| error_line(Some(i), -32000, "The tfmd server could not be reached: is it running, and may this user connect to its socket?", None));
        }
    };
    if status == 202 {
        return None;
    }
    let text = String::from_utf8_lossy(&body).into_owned();
    // A JSON-RPC answer goes through as it is (one line: the server writes none with line breaks).
    if let Ok(j) = json::parse(&text) {
        if get(&j, "jsonrpc").is_some() {
            return Some(j.to_text());
        }
        // The server refused before it spoke JSON-RPC (not signed in, ai off...): say so as a JSON-RPC error whose data is the
        // server's problem document (type, title, status, code, detail, instance, reason, gate ...).
        let code = get_str(&j, "code").unwrap_or("refused");
        let detail = get_str(&j, "detail").unwrap_or("The server refused the request.");
        let message = format!("The tfmd server refused the request (HTTP {}, {}): {}", status, code, detail);
        let data = if get_str(&j, "code").is_some() { Some(j.clone()) } else { None };
        return Some(error_line(id.as_ref(), -32000, &message, data));
    }
    Some(error_line(id.as_ref(), -32000, &format!("The tfmd server answered HTTP {} without a JSON-RPC message.", status), None))
}

/// Reads lines from `input`, writes answers to `output`, until the input ends.
pub fn proxy(input: impl BufRead, mut output: impl Write, target: &Target, token: &str) -> std::io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(out) = handle_line(target, token, &line) {
            output.write_all(out.as_bytes())?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
    Ok(())
}

pub fn run(raw: &[Vec<u8>]) -> i32 {
    let args: Vec<String> = raw.iter().map(|a| String::from_utf8_lossy(a).into_owned()).collect();
    let (mut stdio, mut socket, mut port) = (false, None, None);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--stdio" => stdio = true,
            "--socket" => {
                i += 1;
                match args.get(i) {
                    Some(p) => socket = Some(PathBuf::from(p)),
                    None => {
                        eprintln!("tfmd mcp: --socket needs a path\n{}", USAGE);
                        return 2;
                    }
                }
            }
            "--port" => {
                i += 1;
                match args.get(i).and_then(|p| p.parse::<u16>().ok()) {
                    Some(p) => port = Some(p),
                    None => {
                        eprintln!("tfmd mcp: --port needs a port number\n{}", USAGE);
                        return 2;
                    }
                }
            }
            "--help" | "help" => {
                println!("{}", USAGE);
                return 0;
            }
            other => {
                eprintln!("tfmd mcp: unknown argument {} (the token is read from TFMD_TOKEN, never from an argument)\n{}", other, USAGE);
                return 2;
            }
        }
        i += 1;
    }
    if !stdio {
        eprintln!("tfmd mcp: say --stdio\n{}", USAGE);
        return 2;
    }
    let token = match std::env::var("TFMD_TOKEN") {
        Ok(t) if !t.trim().is_empty() => t.trim().to_string(),
        _ => {
            eprintln!("tfmd mcp: the API token must be in the environment variable TFMD_TOKEN");
            return 1;
        }
    };
    let target = match (port, socket) {
        (Some(p), _) => Target::Tcp(p),
        (None, Some(s)) => Target::Unix(s),
        (None, None) => Target::Unix(PathBuf::from(std::env::var("TFMD_SOCKET").unwrap_or_else(|_| DEFAULT_SOCKET.to_string()))),
    };
    let stdin = std::io::stdin();
    match proxy(stdin.lock(), std::io::stdout().lock(), &target, &token) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("tfmd mcp: {}", e);
            1
        }
    }
}
