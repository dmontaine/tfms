// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The HTTP/1.1 server of tfmd, on the standard library only (server design section 1): a fixed
//! pool of worker threads, keep-alive, request limits, read / write / idle timeouts, streamed
//! responses (Server-Sent Events) on their own threads, and a graceful stop.

mod conn;
mod gate;
mod server;
pub mod timefmt;
mod wire;

pub use conn::Conn;
pub use gate::{BodyAllowance, BodyGuard, BodyUsage, StreamGate, StreamUsage};
pub use server::{busy_response, Listener, Running, Server};

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Limits and timeouts. The defaults are the design's; tests shorten the times.
#[derive(Debug, Clone)]
pub struct Limits {
    /// The request line and headers together (design: 32 KB).
    pub max_header: usize,
    /// The request body (design: 64 MB, the record limit).
    pub max_body: usize,
    /// The longest a client may take to send the request line and headers.
    pub header_timeout: Duration,
    /// The longest a client may take to send the body.
    pub body_timeout: Duration,
    /// How long a kept-alive connection may sit idle between requests.
    pub idle_timeout: Duration,
    /// How long one write to a client may block.
    pub write_timeout: Duration,
    /// Worker threads.
    pub workers: usize,
    /// Connections waiting for a worker, beyond which new ones get 503.
    pub queue: usize,
    /// Streamed responses (each has its own thread) allowed at once.
    pub max_streams: usize,
    /// The bytes of request bodies over 1 MiB in memory at once (shared with the API, which sets it from the machine and reports it).
    /// The default is no bound at all: only a server that sets one counts.
    pub bodies: Arc<BodyAllowance>,
    /// The streams open now (shared with the API, which refuses a stream route before it does any work when they are full).
    pub streams: Arc<StreamGate>,
}

impl Default for Limits {
    fn default() -> Limits {
        let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        let workers = (cpus * 4).max(16);
        Limits {
            max_header: limits::HTTP_HEAD_BYTES,
            max_body: limits::BODY_BYTES as usize,
            header_timeout: Duration::from_secs(limits::HTTP_HEADER_SECS),
            body_timeout: Duration::from_secs(limits::HTTP_BODY_SECS),
            idle_timeout: Duration::from_secs(limits::HTTP_IDLE_SECS),
            write_timeout: Duration::from_secs(limits::HTTP_WRITE_SECS),
            workers,
            queue: workers * limits::HTTP_QUEUE_PER_WORKER,
            max_streams: limits::HTTP_STREAMS,
            bodies: BodyAllowance::unlimited(),
            streams: StreamGate::new(limits::HTTP_STREAMS),
        }
    }
}

/// One request, parsed and validated.
#[derive(Debug, Clone)]
pub struct Request {
    /// `GET`, `POST` ... (`HEAD` is delivered as `GET` and its body is dropped).
    pub method: String,
    /// The path as sent, not decoded, without the query.
    pub path: String,
    /// The query string as sent (after the `?`), not decoded.
    pub query: String,
    /// Header names in lower case, in the order received.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// The client address: the peer's, or `unix` for the Unix socket.
    pub peer: String,
    /// True when the connection came in on the Unix socket (the reverse proxy).
    pub via_unix: bool,
    /// The user id of the process at the other end of a Unix-socket connection, as the kernel
    /// reports it (SO_PEERCRED); None on TCP. Never taken from anything the client sends.
    pub peer_uid: Option<u32>,
    /// True only when the connection was accepted on the administration listener.
    pub admin: bool,
    /// Whether the client has hung up, asked while the request is handled (a request that waits for a free slot looks at it).
    pub client: ClientProbe,
}

/// Asks whether the client of a request has closed its connection: without waiting and without reading, so nothing the client sent is
/// taken.  Valid while the request is being handled; afterwards it answers `false`.  (A client that only shut down its sending side and
/// waits for the answer looks closed too.)
#[derive(Clone, Default)]
pub struct ClientProbe(Option<Arc<dyn Fn() -> bool + Send + Sync>>);

impl ClientProbe {
    pub fn new(f: Arc<dyn Fn() -> bool + Send + Sync>) -> ClientProbe {
        ClientProbe(Some(f))
    }

    /// True when the client has gone.
    pub fn gone(&self) -> bool {
        self.0.as_ref().is_some_and(|f| f())
    }

    /// A handle that can be kept by something that runs on another thread for the length of the request.
    pub fn shared(&self) -> Option<Arc<dyn Fn() -> bool + Send + Sync>> {
        self.0.clone()
    }
}

impl std::fmt::Debug for ClientProbe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "ClientProbe(connected)" } else { "ClientProbe(none)" })
    }
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// The decoded query parameters, in order.
    pub fn query_params(&self) -> Vec<(String, String)> {
        parse_query(&self.query)
    }

    pub fn query_param(&self, name: &str) -> Option<String> {
        self.query_params().into_iter().find(|(k, _)| k == name).map(|(_, v)| v)
    }
}

/// Splits and decodes `a=b&c=d` (`+` is a space).
pub fn parse_query(q: &str) -> Vec<(String, String)> {
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            let dec = |s: &str| String::from_utf8_lossy(&percent_decode(&s.replace('+', " ")).unwrap_or_default()).into_owned();
            (dec(k), dec(v))
        })
        .collect()
}

/// Decodes `%XX`; None for a malformed escape.
pub fn percent_decode(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    Some(out)
}

/// What a streamed response writes to: the connection, until the client leaves or the server stops.
pub struct Sink {
    conn: Box<dyn Conn>,
    stop: Arc<AtomicBool>,
}

impl Sink {
    /// Writes and flushes; an error means the client is gone.
    pub fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write;
        self.conn.write_all(bytes)?;
        self.conn.flush()
    }

    /// True once the server is shutting down: the stream should end.
    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// True while the client's side of the connection is still open (checked without blocking).
    pub fn client_open(&mut self) -> bool {
        self.conn.peer_open()
    }
}

pub type StreamFn = Box<dyn FnOnce(&mut Sink) + Send + 'static>;

pub enum Body {
    Bytes(Vec<u8>),
    /// Headers are sent at once, then `StreamFn` runs on its own thread until it returns.
    Stream(StreamFn),
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Body,
}

impl Response {
    pub fn new(status: u16) -> Response {
        Response { status, headers: Vec::new(), body: Body::Bytes(Vec::new()) }
    }

    pub fn header(mut self, name: &str, value: &str) -> Response {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    pub fn bytes(mut self, content_type: &str, body: Vec<u8>) -> Response {
        self.headers.push(("Content-Type".into(), content_type.into()));
        self.body = Body::Bytes(body);
        self
    }

    pub fn json(self, body: String) -> Response {
        self.bytes("application/json", body.into_bytes())
    }

    pub fn stream(mut self, content_type: &str, f: StreamFn) -> Response {
        self.headers.push(("Content-Type".into(), content_type.into()));
        self.body = Body::Stream(f);
        self
    }

    /// An RFC 9457 problem document, with a new request id as its `instance` and as the `X-Request-Id` header: every problem
    /// carries one, whatever made it (a refused request line, a body too large, a timeout, an unknown path).
    pub fn problem(status: u16, code: &str, detail: &str) -> Response {
        let id = new_request_id();
        let mut b = String::from("{\"type\":\"urn:tfmd:problem:");
        b.push_str(code);
        b.push_str("\",\"title\":");
        text_json_string(&mut b, reason(status));
        b.push_str(&format!(",\"status\":{},\"code\":", status));
        text_json_string(&mut b, code);
        b.push_str(",\"detail\":");
        text_json_string(&mut b, detail);
        b.push_str(",\"instance\":");
        text_json_string(&mut b, &id);
        b.push('}');
        Response::new(status).bytes("application/problem+json", b.into_bytes()).header("X-Request-Id", &id)
    }
}

/// A new request id: `req_` and 16 hex digits, unique for the life of the process (a counter mixed with the clock, the process
/// and a random seed); not a secret.  It names a request in the log and in the problem the caller got.
pub fn new_request_id() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(1);
    let mut h = RandomState::new().build_hasher();
    h.write_u64(N.fetch_add(1, Ordering::Relaxed));
    h.write_u64(timefmt::now_ms());
    h.write_u32(std::process::id());
    format!("req_{:016x}", h.finish())
}

/// The seconds a `503 server.busy` tells the client to wait: 2 and a random 0 to 3, so a refused burst does not come back as one burst.
pub fn retry_after_seconds() -> u64 {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut h = RandomState::new().build_hasher();
    h.write_u64(timefmt::now_ms());
    2 + h.finish() % 4
}

fn text_json_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 || c as u32 == 0x7F => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The standard reason phrase of a status code.
pub fn reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Content Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Content",
        423 => "Locked",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        _ => "Status",
    }
}

/// What the server calls for every well-formed request.
pub trait Handler: Send + Sync + 'static {
    fn handle(&self, req: &Request) -> Response;
    /// A request the server refused before the handler saw it (malformed, too large, too slow).
    fn protocol_error(&self, _peer: &str, _status: u16, _code: &str) {}
}
