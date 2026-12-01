// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The helper's outbound call: one plain HTTP/1.1 POST over a TCP stream (the standard library only; tfmd
//! has no TLS of its own, so an https provider is reached through the loopback Caddy listener, see
//! `ai.rs`).  A deadline covers connecting, writing and reading; the reply is read only up to the
//! reply-size limit.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq, Eq)]
pub enum ClientError {
    /// Could not connect (the text says to what, never with a key).
    Connect(String),
    /// The time limit ran out.
    Timeout,
    /// The reply is larger than the limit.
    TooLarge,
    /// The reply is not an HTTP answer.
    Protocol(String),
}

/// Where one request goes.
pub struct Target {
    pub host: String,
    pub port: u16,
    /// The path of the request, from `/`.
    pub path: String,
    /// The `Host` header.
    pub host_header: String,
}

fn left(deadline: Instant) -> Result<Duration, ClientError> {
    let now = Instant::now();
    if now >= deadline {
        return Err(ClientError::Timeout);
    }
    Ok(deadline - now)
}

fn io_err(e: std::io::Error) -> ClientError {
    match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => ClientError::Timeout,
        _ => ClientError::Protocol(format!("the connection failed: {}", e.kind())),
    }
}

/// POSTs `body` (JSON) with the extra `headers` and returns the status and the body of the answer.
pub fn post(t: &Target, headers: &[(String, String)], body: &[u8], timeout: Duration, max_reply: usize) -> Result<(u16, Vec<u8>), ClientError> {
    let deadline = Instant::now() + timeout;
    let addrs: Vec<_> = (t.host.as_str(), t.port).to_socket_addrs().map_err(|_| ClientError::Connect(format!("{}:{} is not an address", t.host, t.port)))?.collect();
    let mut stream = None;
    for a in &addrs {
        match TcpStream::connect_timeout(a, left(deadline)?) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(_) => continue,
        }
    }
    let mut s = stream.ok_or_else(|| ClientError::Connect(format!("nothing answers at {}:{}", t.host, t.port)))?;
    let _ = s.set_nodelay(true);
    let mut head = format!("POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nAccept: application/json\r\nUser-Agent: tfmd\r\nConnection: close\r\nContent-Length: {}\r\n", t.path, t.host_header, body.len());
    for (k, v) in headers {
        if k.contains(['\r', '\n', ':']) || v.contains(['\r', '\n']) {
            return Err(ClientError::Protocol("a header holds a line break".into()));
        }
        head.push_str(&format!("{}: {}\r\n", k, v));
    }
    head.push_str("\r\n");
    s.set_write_timeout(Some(left(deadline)?)).map_err(io_err)?;
    s.write_all(head.as_bytes()).and_then(|_| s.write_all(body)).map_err(io_err)?;
    // Read the whole answer (the server closes), up to the limit.
    let cap = max_reply + 16 * 1024;
    let mut raw: Vec<u8> = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        s.set_read_timeout(Some(left(deadline)?)).map_err(io_err)?;
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if raw.len() > cap {
                    return Err(ClientError::TooLarge);
                }
                // A complete answer with a length ends without waiting for the close.
                if complete(&raw) {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(io_err(e)),
        }
    }
    let (status, body) = parse(&raw)?;
    if body.len() > max_reply {
        return Err(ClientError::TooLarge);
    }
    Ok((status, body))
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn header_of(head: &str, name: &str) -> Option<String> {
    head.lines().skip(1).find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
    })
}

/// True once `raw` holds a whole answer whose length is known.
fn complete(raw: &[u8]) -> bool {
    let Some(end) = find(raw, b"\r\n\r\n") else { return false };
    let head = String::from_utf8_lossy(&raw[..end]).into_owned();
    let body = &raw[end + 4..];
    if header_of(&head, "transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked")) {
        return find(body, b"\r\n0\r\n\r\n").is_some() || body.starts_with(b"0\r\n\r\n");
    }
    match header_of(&head, "content-length").and_then(|v| v.parse::<usize>().ok()) {
        Some(n) => body.len() >= n,
        None => false,
    }
}

fn parse(raw: &[u8]) -> Result<(u16, Vec<u8>), ClientError> {
    let end = find(raw, b"\r\n\r\n").ok_or_else(|| ClientError::Protocol("the answer is not HTTP".into()))?;
    let head = String::from_utf8_lossy(&raw[..end]).into_owned();
    let status = head.lines().next().and_then(|l| l.split_whitespace().nth(1)).and_then(|s| s.parse::<u16>().ok()).ok_or_else(|| ClientError::Protocol("the answer has no status".into()))?;
    let body = &raw[end + 4..];
    if header_of(&head, "transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked")) {
        return Ok((status, dechunk(body)?));
    }
    let body = match header_of(&head, "content-length").and_then(|v| v.parse::<usize>().ok()) {
        Some(n) if n <= body.len() => &body[..n],
        _ => body,
    };
    Ok((status, body.to_vec()))
}

fn dechunk(mut b: &[u8]) -> Result<Vec<u8>, ClientError> {
    let bad = || ClientError::Protocol("a chunked answer is malformed".into());
    let mut out = Vec::new();
    loop {
        let eol = find(b, b"\r\n").ok_or_else(bad)?;
        let size_text = String::from_utf8_lossy(&b[..eol]).into_owned();
        let size = usize::from_str_radix(size_text.split(';').next().unwrap_or("").trim(), 16).map_err(|_| bad())?;
        b = &b[eol + 2..];
        if size == 0 {
            return Ok(out);
        }
        if b.len() < size + 2 {
            return Err(bad());
        }
        out.extend_from_slice(&b[..size]);
        b = &b[size + 2..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_with_a_length_or_chunks_are_read() {
        let a = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";
        assert!(complete(a));
        assert_eq!(parse(a).unwrap(), (200, b"hello".to_vec()));
        let c = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n";
        assert!(complete(c));
        assert_eq!(parse(c).unwrap(), (200, b"abcde".to_vec()));
        assert!(!complete(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nshort"));
    }
}
