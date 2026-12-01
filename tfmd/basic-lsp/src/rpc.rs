// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! JSON-RPC 2.0 over the LSP base protocol: `Content-Length` framing and small JSON helpers
//! (the JSON value is `text::json::Json`).

use std::io::{BufRead, Read, Write};
use text::json::Json;

/// The largest message body accepted (a larger one is skipped and answered with an error).
pub const MAX_BODY: usize = 32 * 1024 * 1024;

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const INTERNAL_ERROR: i64 = -32603;
pub const SERVER_NOT_INITIALIZED: i64 = -32002;

/// What reading one frame gave.
pub enum Frame {
    Body(Vec<u8>),
    /// The header block was unusable (the reason); the stream is still in step, read on.
    Bad(String),
    /// A body larger than [`MAX_BODY`] was read and thrown away.
    TooBig(usize),
    Eof,
}

/// Read one message frame.
pub fn read_frame<R: BufRead>(r: &mut R) -> Frame {
    let mut len: Option<usize> = None;
    let mut bad: Option<String> = None;
    loop {
        let mut line = Vec::new();
        match r.read_until(b'\n', &mut line) {
            Ok(0) => return Frame::Eof,
            Ok(_) => {}
            Err(_) => return Frame::Eof,
        }
        while matches!(line.last(), Some(b'\n') | Some(b'\r')) {
            line.pop();
        }
        if line.is_empty() {
            break;
        }
        let text = String::from_utf8_lossy(&line).to_string();
        match text.split_once(':') {
            Some((k, v)) if k.trim().eq_ignore_ascii_case("content-length") => match v.trim().parse::<usize>() {
                Ok(n) => len = Some(n),
                Err(_) => bad = Some(format!("bad Content-Length: {}", v.trim())),
            },
            Some(_) => {}
            None => bad = Some(format!("malformed header line: {}", text)),
        }
    }
    if let Some(b) = bad {
        return Frame::Bad(b);
    }
    let Some(n) = len else { return Frame::Bad("missing Content-Length header".to_string()) };
    if n > MAX_BODY {
        let copied = std::io::copy(&mut r.by_ref().take(n as u64), &mut std::io::sink()).unwrap_or(0);
        if copied < n as u64 {
            return Frame::Eof;
        }
        return Frame::TooBig(n);
    }
    let mut body = vec![0u8; n];
    if r.read_exact(&mut body).is_err() {
        return Frame::Eof;
    }
    Frame::Body(body)
}

/// Write one message with its header, and flush.
pub fn write_message<W: Write>(w: &mut W, msg: &Json) -> std::io::Result<()> {
    let body = msg.to_text();
    write!(w, "Content-Length: {}\r\n\r\n", body.len())?;
    w.write_all(body.as_bytes())?;
    w.flush()
}

// ---- JSON helpers --------------------------------------------------------------------------------------------

pub fn s(v: &str) -> Json {
    Json::Str(v.to_string())
}

pub fn n(v: i64) -> Json {
    Json::Num(v.to_string())
}

pub fn obj(fields: Vec<(&str, Json)>) -> Json {
    Json::Obj(fields.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

pub fn get<'a>(j: &'a Json, key: &str) -> Option<&'a Json> {
    match j {
        Json::Obj(v) => v.iter().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}

pub fn as_str(j: &Json) -> Option<&str> {
    match j {
        Json::Str(s) => Some(s),
        _ => None,
    }
}

pub fn as_i64(j: &Json) -> Option<i64> {
    match j {
        Json::Num(n) => n.parse::<i64>().ok(),
        _ => None,
    }
}

pub fn as_arr(j: &Json) -> Option<&[Json]> {
    match j {
        Json::Arr(v) => Some(v),
        _ => None,
    }
}

pub fn as_bool(j: &Json) -> Option<bool> {
    match j {
        Json::Bool(b) => Some(*b),
        _ => None,
    }
}

pub fn response(id: &Json, result: Json) -> Json {
    obj(vec![("jsonrpc", s("2.0")), ("id", id.clone()), ("result", result)])
}

pub fn error_response(id: &Json, code: i64, message: &str) -> Json {
    obj(vec![("jsonrpc", s("2.0")), ("id", id.clone()), ("error", obj(vec![("code", n(code)), ("message", s(message))]))])
}

pub fn notification(method: &str, params: Json) -> Json {
    obj(vec![("jsonrpc", s("2.0")), ("method", s(method)), ("params", params)])
}
