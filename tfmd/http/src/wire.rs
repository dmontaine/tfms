// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! HTTP/1.1 on the wire: reading one request under limits and deadlines, writing one response.

use crate::gate::BodyGuard;
use crate::{reason, timefmt, Conn, Limits, Request};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const MAX_REQUEST_LINE: usize = limits::HTTP_REQUEST_LINE_BYTES;
const MAX_HEADERS: usize = limits::HTTP_HEADERS;

/// Why no request came out of the connection.
pub(crate) enum Fail {
    /// The client closed, went idle, or the server is stopping: nothing to answer.
    Silent,
    /// The request is refused with this status; the connection closes after the answer.
    Refuse { status: u16, code: &'static str, detail: &'static str },
    /// The body allowance had no room for the request within its wait: `503 server.busy`, given before the body is read (names row 120).
    Busy,
}

fn refuse<T>(status: u16, code: &'static str, detail: &'static str) -> Result<T, Fail> {
    Err(Fail::Refuse { status, code, detail })
}

pub(crate) struct Parsed {
    pub req: Request,
    pub keep_alive: bool,
    pub head_only: bool,
    /// What the request drew from the body allowance: given back when this drops (the answer sent, or the connection gone).
    pub _guard: BodyGuard,
}

enum Wait {
    Data,
    Closed,
    Timeout,
    Stopping,
}

/// How long a request already being received may take once the server is stopping.
const STOP_GRACE: Duration = Duration::from_secs(2);

/// Reads at least one more byte into `buf`, or says why not. The wait is cut into short slices
/// so a stop is noticed: an idle connection is dropped at once, a request part-way in gets a
/// short grace period to arrive.
fn fill(conn: &mut dyn Conn, buf: &mut Vec<u8>, deadline: Instant, stop: &AtomicBool, idle: bool) -> Wait {
    let mut tmp = [0u8; 16 * 1024];
    let mut stop_deadline: Option<Instant> = None;
    loop {
        let now = Instant::now();
        let mut deadline = deadline;
        if stop.load(Ordering::SeqCst) {
            if idle {
                return Wait::Stopping;
            }
            deadline = deadline.min(*stop_deadline.get_or_insert(now + STOP_GRACE));
        }
        if now >= deadline {
            return Wait::Timeout;
        }
        let slice = (deadline - now).min(Duration::from_millis(100));
        if conn.set_read_timeout(Some(slice.max(Duration::from_millis(1)))).is_err() {
            return Wait::Closed;
        }
        match conn.read(&mut tmp) {
            Ok(0) => return Wait::Closed,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                return Wait::Data;
            }
            Err(e) => match e.kind() {
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted => {}
                _ => return Wait::Closed,
            },
        }
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn is_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// Reads and validates one request. `buf` carries bytes already read (pipelining) and is left
/// holding any bytes after this request.
/// What the connection itself says about its peer (not what the request says).
#[derive(Clone, Copy)]
pub(crate) struct Chan {
    pub via_unix: bool,
    pub peer_uid: Option<u32>,
    pub admin: bool,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn read_request(
    conn: &mut dyn Conn,
    buf: &mut Vec<u8>,
    lim: &Limits,
    stop: &AtomicBool,
    first: bool,
    peer: &str,
    chan: Chan,
) -> Result<Parsed, Fail> {
    if buf.is_empty() {
        let idle = if first { lim.header_timeout } else { lim.idle_timeout };
        match fill(conn, buf, Instant::now() + idle, stop, true) {
            Wait::Data => {}
            _ => return Err(Fail::Silent),
        }
    }
    let deadline = Instant::now() + lim.header_timeout;
    let head_end = loop {
        if let Some(i) = find(buf, b"\r\n\r\n") {
            if find(buf, b"\r\n").is_some_and(|l| l > MAX_REQUEST_LINE) {
                return refuse(414, "http.uri_too_long", "The request line is too long. Send a shorter path and query.");
            }
            if i + 4 > lim.max_header + 4 {
                return refuse(431, "http.headers_too_large", "The request headers are larger than the server accepts. Send fewer or shorter headers.");
            }
            break i;
        }
        // a request line over its limit is a 414 whatever the size of the head so far (a long `?where=` is the common case)
        if buf.len() > MAX_REQUEST_LINE && find(buf, b"\r\n").is_none() {
            return refuse(414, "http.uri_too_long", "The request line is too long. Send a shorter path and query.");
        }
        if buf.len() > lim.max_header + 4 {
            return refuse(431, "http.headers_too_large", "The request headers are larger than the server accepts. Send fewer or shorter headers.");
        }
        match fill(conn, buf, deadline, stop, false) {
            Wait::Data => {}
            Wait::Timeout => return refuse(408, "http.timeout", "The request did not arrive in time. Send it again."),
            _ => return Err(Fail::Silent),
        }
    };
    let head: Vec<u8> = buf[..head_end].to_vec();
    buf.drain(..head_end + 4);
    if head.contains(&0) {
        return refuse(400, "http.bad_request", "The request holds a NUL byte. Remove it and send the request again.");
    }
    let text = match std::str::from_utf8(&head) {
        Ok(t) => t,
        Err(_) => return refuse(400, "http.bad_request", "The request headers are not valid text. Send plain ASCII or UTF-8 headers."),
    };
    let mut lines = text.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    if request_line.len() > MAX_REQUEST_LINE {
        return refuse(414, "http.uri_too_long", "The request line is too long. Send a shorter path and query.");
    }
    let mut parts = request_line.split(' ');
    let (method, target, version) = match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(m), Some(t), Some(v), None) => (m, t, v),
        _ => return refuse(400, "http.bad_request", "The request line is malformed. Send a method, a path and a version, as in GET / HTTP/1.1."),
    };
    if !is_token(method) {
        return refuse(400, "http.bad_request", "The method is malformed. Use a plain method name such as GET or POST.");
    }
    let http10 = match version {
        "HTTP/1.1" => false,
        "HTTP/1.0" => true,
        v if v.starts_with("HTTP/") => return refuse(505, "http.version", "Only HTTP/1.0 and HTTP/1.1 are served. Send the request as HTTP/1.1."),
        _ => return refuse(400, "http.bad_request", "The protocol version is malformed. Send HTTP/1.1."),
    };
    if matches!(method, "TRACE" | "CONNECT") {
        return refuse(501, "http.not_implemented", "The method is not implemented. Use GET, HEAD, POST, PUT, PATCH, DELETE or OPTIONS.");
    }
    if !target.starts_with('/') || target.bytes().any(|b| b <= 0x20 || b == 0x7F) {
        return refuse(400, "http.bad_request", "The request target is malformed. Send a path that starts with a slash.");
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            return refuse(400, "http.bad_request", "Folded header lines are not accepted. Put each header on one line.");
        }
        if line.contains('\r') || line.contains('\n') {
            return refuse(400, "http.bad_request", "A header line holds a bare line break. End each header line with a carriage return and a line feed.");
        }
        let Some((name, value)) = line.split_once(':') else {
            return refuse(400, "http.bad_request", "A header line has no colon. Write each header as a name, a colon and a value.");
        };
        if !is_token(name) {
            return refuse(400, "http.bad_request", "A header name is malformed. Use letters, digits and hyphens in header names.");
        }
        let value = value.trim_matches(|c| c == ' ' || c == '\t');
        if value.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7F) {
            return refuse(400, "http.bad_request", "A header value holds a control character. Remove it and send the request again.");
        }
        headers.push((name.to_ascii_lowercase(), value.to_string()));
        if headers.len() > MAX_HEADERS {
            return refuse(431, "http.headers_too_large", "There are too many request headers. Send fewer headers.");
        }
    }
    let get = |n: &str| headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
    // RFC 9112 3.2: a request with more than one Host field is answered 400 (two hosts are a way to confuse a proxy or a cache)
    if headers.iter().filter(|(k, _)| k == "host").count() > 1 {
        return refuse(400, "request.invalid", "The request has more than one Host header. Send exactly one Host header.");
    }
    if !http10 && get("host").is_none() {
        return refuse(400, "http.bad_request", "The Host header is missing. Send a Host header with the request.");
    }
    let mut keep_alive = !http10;
    if let Some(c) = get("connection") {
        for tok in c.split(',').map(|t| t.trim().to_ascii_lowercase()) {
            match tok.as_str() {
                "close" => keep_alive = false,
                "keep-alive" => keep_alive = true,
                _ => {}
            }
        }
    }
    let cls: Vec<&str> = headers.iter().filter(|(k, _)| k == "content-length").map(|(_, v)| v.as_str()).collect();
    let te = get("transfer-encoding");
    if te.is_some() && !cls.is_empty() {
        return refuse(400, "http.bad_request", "Both Content-Length and Transfer-Encoding are present. Send only one of them.");
    }
    if let Some(t) = te {
        if !t.eq_ignore_ascii_case("chunked") {
            return refuse(501, "http.not_implemented", "Only the chunked transfer encoding is accepted. Send the body as chunked or with a Content-Length.");
        }
    }
    let mut length: Option<usize> = None;
    for c in &cls {
        if c.is_empty() || !c.bytes().all(|b| b.is_ascii_digit()) || c.len() > 18 {
            return refuse(400, "http.bad_request", "Content-Length is not a number. Send the length of the body in bytes.");
        }
        let n: usize = c.parse().unwrap_or(usize::MAX);
        if length.is_some_and(|l| l != n) {
            return refuse(400, "http.bad_request", "Content-Length appears twice with different values. Send it once.");
        }
        length = Some(n);
    }
    if length.is_some_and(|n| n > lim.max_body) {
        return refuse(413, "http.body_too_large", "The request body is larger than the server accepts. Send less in one request.");
    }
    // a body of more than 1 MiB draws its declared length from the body allowance BEFORE it is read (and before the client is told to send it);
    // when the allowance has not enough it waits, reading nothing, then the request is refused busy
    let mut guard = lim.bodies.guard();
    if te.is_none() {
        if let Some(n) = length.filter(|n| *n as u64 > limits::BODY_COUNTED_FROM) {
            if !guard.draw(n as u64, stop) {
                return Err(Fail::Busy);
            }
        }
    }
    let body_deadline = Instant::now() + lim.body_timeout;
    let expect_continue = get("expect").is_some_and(|e| e.eq_ignore_ascii_case("100-continue"));
    let wants_body = te.is_some() || length.is_some_and(|n| n > 0);
    if expect_continue && wants_body {
        let _ = conn.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
        let _ = conn.flush();
    }
    let body = if te.is_some() {
        read_chunked(conn, buf, lim, body_deadline, stop, &mut guard)?
    } else {
        let n = length.unwrap_or(0);
        while buf.len() < n {
            match fill(conn, buf, body_deadline, stop, false) {
                Wait::Data => {}
                Wait::Timeout => return refuse(408, "http.timeout", "The request body did not arrive in time. Send the request again."),
                _ => return Err(Fail::Silent),
            }
        }
        buf.drain(..n).collect()
    };
    let head_only = method == "HEAD";
    let req = Request {
        method: if head_only { "GET".to_string() } else { method.to_string() },
        path: path.to_string(),
        query: query.to_string(),
        headers,
        body,
        peer: peer.to_string(),
        via_unix: chan.via_unix,
        peer_uid: chan.peer_uid,
        admin: chan.admin,
        client: crate::ClientProbe::default(),
    };
    Ok(Parsed { req, keep_alive, head_only, _guard: guard })
}

/// A chunked body draws from the body allowance in steps (of 1 MiB) from the moment it grows past 1 MiB.
fn read_chunked(conn: &mut dyn Conn, buf: &mut Vec<u8>, lim: &Limits, deadline: Instant, stop: &AtomicBool, guard: &mut BodyGuard) -> Result<Vec<u8>, Fail> {
    let mut body = Vec::new();
    // One line (up to its CRLF) from the buffer, reading more as needed.
    fn line(conn: &mut dyn Conn, buf: &mut Vec<u8>, deadline: Instant, stop: &AtomicBool) -> Result<String, Fail> {
        loop {
            if let Some(i) = find(buf, b"\r\n") {
                let l: Vec<u8> = buf.drain(..i + 2).take(i).collect();
                return String::from_utf8(l).map_err(|_| Fail::Refuse { status: 400, code: "http.bad_request", detail: "a chunk header is not text" });
            }
            if buf.len() > 4096 {
                return refuse(400, "http.bad_request", "A chunk header is too long. Send shorter chunk headers.");
            }
            match fill(conn, buf, deadline, stop, false) {
                Wait::Data => {}
                Wait::Timeout => return refuse(408, "http.timeout", "The request body did not arrive in time. Send the request again."),
                _ => return Err(Fail::Silent),
            }
        }
    }
    loop {
        let l = line(conn, buf, deadline, stop)?;
        let size_text = l.split(';').next().unwrap_or("").trim();
        if size_text.is_empty() || size_text.len() > 15 || !size_text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return refuse(400, "http.bad_request", "A chunk size is malformed. Send each chunk size as hexadecimal digits.");
        }
        let size = usize::from_str_radix(size_text, 16).unwrap_or(usize::MAX);
        if size == 0 {
            // Trailers, up to the empty line.
            loop {
                if line(conn, buf, deadline, stop)?.is_empty() {
                    return Ok(body);
                }
            }
        }
        if body.len().saturating_add(size) > lim.max_body {
            return refuse(413, "http.body_too_large", "The request body is larger than the server accepts. Send less in one request.");
        }
        // the body so far plus this chunk is held in memory: past 1 MiB it is counted, in steps of 1 MiB
        let need = (body.len() + size) as u64;
        if need > limits::BODY_COUNTED_FROM && need > guard.drawn() {
            let step = limits::BODY_COUNTED_FROM;
            let target = need.div_ceil(step) * step;
            if !guard.draw(target - guard.drawn(), stop) {
                return Err(Fail::Busy);
            }
        }
        while buf.len() < size + 2 {
            match fill(conn, buf, deadline, stop, false) {
                Wait::Data => {}
                Wait::Timeout => return refuse(408, "http.timeout", "The request body did not arrive in time. Send the request again."),
                _ => return Err(Fail::Silent),
            }
        }
        body.extend_from_slice(&buf[..size]);
        if &buf[size..size + 2] != b"\r\n" {
            return refuse(400, "http.bad_request", "A chunk is not followed by a line break. End each chunk with a carriage return and a line feed.");
        }
        buf.drain(..size + 2);
    }
}

/// The status line and headers of a response.
pub(crate) fn head_text(status: u16, headers: &[(String, String)], length: Option<usize>, keep_alive: bool) -> Vec<u8> {
    let mut h = format!("HTTP/1.1 {} {}\r\nDate: {}\r\n", status, reason(status), timefmt::http_date(timefmt::now_ms()));
    for (k, v) in headers {
        if k.bytes().any(|b| b < 0x21 || b == b':' || b == 0x7F) || v.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7F) {
            continue;
        }
        h.push_str(k);
        h.push_str(": ");
        h.push_str(v);
        h.push_str("\r\n");
    }
    if let Some(n) = length {
        h.push_str(&format!("Content-Length: {}\r\n", n));
    }
    h.push_str(if keep_alive { "Connection: keep-alive\r\n\r\n" } else { "Connection: close\r\n\r\n" });
    h.into_bytes()
}

pub(crate) fn write_all(conn: &mut dyn Conn, bytes: &[u8]) -> io::Result<()> {
    conn.write_all(bytes)?;
    conn.flush()
}
