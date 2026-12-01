// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A small IPP client for the machine's own CUPS (printing a report, report design section 3a).
//!
//! * LOOPBACK ONLY: the address is `127.0.0.1`, `::1` or `localhost` (a port may follow); anything else is refused
//!   BEFORE a socket is opened, a name is never looked up (`localhost` means the two loopback addresses), and the
//!   connected peer is checked to be a loopback address too.  There is no TLS: the bytes stay on the machine.
//! * No exec of `lp` and no driver: tfmd hands the PDF to CUPS (`application/pdf`), which owns the printers.
//! * Three operations, IPP/1.1 over HTTP/1.1 `POST /printers/QUEUE`: Print-Job, Get-Job-Attributes (a job's state),
//!   Get-Printer-Attributes (the queue's options: copies, sides, media, whether it accepts jobs).
//! * Replies are read with every length checked; collections in a reply are skipped; a reply over 8 MiB or an
//!   attribute count over 20000 is refused.  A job is refused over 64 MiB before it is sent.
//!
//! What is not here: the Unix socket CUPS also listens on (`/run/cups/cups.sock`), authentication (CUPS must allow the
//! local user to print), TLS, `Create-Job` with several documents, and cancelling a job.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::Duration;

pub const IPP_PORT: u16 = 631;
/// The largest document sent.
pub const MAX_JOB: usize = limits::PRINT_JOB_BYTES;
const MAX_REPLY: usize = 8 * 1024 * 1024;
const MAX_ATTRS: usize = 20000;

const OP_PRINT_JOB: u16 = 0x0002;
const OP_GET_JOB_ATTRS: u16 = 0x0009;
const OP_GET_PRINTER_ATTRS: u16 = 0x000B;

/// Where CUPS is: the loopback only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub port: u16,
    addrs: Vec<SocketAddr>,
}

impl Endpoint {
    /// `localhost:631`.
    pub fn local() -> Endpoint {
        Endpoint::parse("localhost").expect("localhost is loopback")
    }

    /// `HOST`, `HOST:PORT` or `[::1]:PORT`; HOST is `127.0.0.1`, `::1` or `localhost` (any case) and nothing else.
    pub fn parse(spec: &str) -> Result<Endpoint, String> {
        let spec = spec.trim();
        let (host, port) = if let Some(rest) = spec.strip_prefix('[') {
            let (h, after) = rest.split_once(']').ok_or_else(|| format!("{:?} is not an address", spec))?;
            let p = match after.strip_prefix(':') {
                Some(p) => Some(p),
                None if after.is_empty() => None,
                None => return Err(format!("{:?} is not an address", spec)),
            };
            (h, p)
        } else if spec.matches(':').count() == 1 {
            let (h, p) = spec.split_once(':').unwrap_or((spec, ""));
            (h, Some(p))
        } else {
            (spec, None)
        };
        let port = match port {
            None => IPP_PORT,
            Some(p) => p.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| format!("{:?} is not a port", p))?,
        };
        let h = host.to_ascii_lowercase();
        let addrs = match h.as_str() {
            "localhost" => vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port), SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), port)],
            "127.0.0.1" => vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)],
            "::1" => vec![SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), port)],
            _ => return Err(format!("printing reaches CUPS on the loopback only (127.0.0.1, ::1 or localhost), not {:?}", host)),
        };
        Ok(Endpoint { port, addrs })
    }

    fn connect(&self) -> Result<TcpStream, String> {
        let mut last = String::from("no address");
        for a in &self.addrs {
            // belt and braces: nothing but a loopback address is ever connected to
            if !a.ip().is_loopback() {
                return Err("not a loopback address".to_string());
            }
            match TcpStream::connect_timeout(a, Duration::from_secs(5)) {
                Ok(s) => {
                    if !s.peer_addr().map(|p| p.ip().is_loopback()).unwrap_or(false) {
                        return Err("the connection is not to a loopback address".to_string());
                    }
                    return Ok(s);
                }
                Err(e) => last = e.to_string(),
            }
        }
        Err(format!("cannot reach CUPS on {} ({}): is it running? (systemctl status cups)", self.addrs.iter().map(|a| a.to_string()).collect::<Vec<_>>().join(" or "), last))
    }

    fn host_header(&self) -> String {
        format!("localhost:{}", self.port)
    }

    fn uri(&self, queue: &str) -> String {
        if self.port == IPP_PORT {
            format!("ipp://localhost/printers/{}", queue)
        } else {
            format!("ipp://localhost:{}/printers/{}", self.port, queue)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Int(i32),
    Bool(bool),
    Text(String),
    Range(i32, i32),
    Other(u8, Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Attr {
    pub name: String,
    pub vals: Vec<Val>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub tag: u8,
    pub attrs: Vec<Attr>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub groups: Vec<Group>,
}

impl Reply {
    pub fn attr(&self, group_tag: u8, name: &str) -> Option<&Attr> {
        self.groups.iter().filter(|g| g.tag == group_tag).flat_map(|g| g.attrs.iter()).find(|a| a.name == name)
    }
    fn int(&self, group_tag: u8, name: &str) -> Option<i32> {
        match self.attr(group_tag, name)?.vals.first()? {
            Val::Int(i) => Some(*i),
            _ => None,
        }
    }
    fn texts(&self, group_tag: u8, name: &str) -> Vec<String> {
        self.attr(group_tag, name).map(|a| a.vals.iter().filter_map(|v| if let Val::Text(t) = v { Some(t.clone()) } else { None }).collect()).unwrap_or_default()
    }
}

const G_OPERATION: u8 = 0x01;
const G_JOB: u8 = 0x02;
const G_PRINTER: u8 = 0x04;

fn status_name(s: u16) -> &'static str {
    match s {
        0x0400 => "client-error-bad-request",
        0x0401 => "client-error-forbidden",
        0x0402 => "client-error-not-authenticated",
        0x0403 => "client-error-not-authorized",
        0x0404 => "client-error-not-possible",
        0x0405 => "client-error-timeout",
        0x0406 => "client-error-not-found",
        0x0407 => "client-error-gone",
        0x0408 => "client-error-request-entity-too-large",
        0x040A => "client-error-document-format-not-supported",
        0x040B => "client-error-attributes-or-values-not-supported",
        0x040E => "client-error-conflicting-attributes",
        0x0500 => "server-error-internal-error",
        0x0501 => "server-error-operation-not-supported",
        0x0502 => "server-error-service-unavailable",
        0x0504 => "server-error-device-error",
        0x0505 => "server-error-temporary-error",
        0x0506 => "server-error-not-accepting-jobs",
        0x0507 => "server-error-busy",
        0x0508 => "server-error-job-canceled",
        _ => "error",
    }
}

// ------------------------------------------------------------------------------------------------- building

struct Msg(Vec<u8>);

impl Msg {
    fn new(op: u16) -> Msg {
        let mut b = vec![1, 1];
        b.extend_from_slice(&op.to_be_bytes());
        b.extend_from_slice(&1u32.to_be_bytes());
        Msg(b)
    }
    fn group(&mut self, tag: u8) {
        self.0.push(tag);
    }
    fn attr(&mut self, tag: u8, name: &str, value: &[u8]) {
        self.0.push(tag);
        self.0.extend_from_slice(&(name.len() as u16).to_be_bytes());
        self.0.extend_from_slice(name.as_bytes());
        self.0.extend_from_slice(&(value.len() as u16).to_be_bytes());
        self.0.extend_from_slice(value);
    }
    fn text(&mut self, tag: u8, name: &str, v: &str) {
        self.attr(tag, name, v.as_bytes());
    }
    fn int(&mut self, name: &str, v: i32) {
        self.attr(0x21, name, &v.to_be_bytes());
    }
    fn keywords(&mut self, name: &str, vs: &[&str]) {
        for (i, v) in vs.iter().enumerate() {
            self.attr(0x44, if i == 0 { name } else { "" }, v.as_bytes());
        }
    }
    fn end(mut self) -> Vec<u8> {
        self.0.push(0x03);
        self.0
    }
}

/// A name or text value IPP can carry: printable, at most 255 bytes.
fn clean_text(s: &str, fallback: &str) -> String {
    let mut o: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    while o.len() > 255 {
        o.pop();
    }
    let o = o.trim().to_string();
    if o.is_empty() {
        fallback.to_string()
    } else {
        o
    }
}

fn operation_group(m: &mut Msg, uri: &str, user: &str) {
    m.group(G_OPERATION);
    m.text(0x47, "attributes-charset", "utf-8");
    m.text(0x48, "attributes-natural-language", "en");
    m.text(0x45, "printer-uri", uri);
    m.text(0x42, "requesting-user-name", &clean_text(user, "tfmd"));
}

// ------------------------------------------------------------------------------------------------- parsing

struct Rd<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.p.checked_add(n).filter(|e| *e <= self.b.len()).ok_or("the reply from CUPS is cut short")?;
        let s = &self.b[self.p..end];
        self.p = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, String> {
        let s = self.take(2)?;
        Ok(u16::from_be_bytes([s[0], s[1]]))
    }
}

/// Reads an IPP reply (the body of the HTTP answer).
pub fn parse_reply(body: &[u8]) -> Result<Reply, String> {
    let mut r = Rd { b: body, p: 0 };
    let version = r.take(2)?;
    if version[0] != 1 && version[0] != 2 {
        return Err(format!("the reply is IPP version {}.{}, not one this client reads", version[0], version[1]));
    }
    let status = r.u16()?;
    r.take(4)?;
    let mut groups: Vec<Group> = Vec::new();
    let mut depth = 0usize;
    let mut count = 0usize;
    loop {
        let tag = r.u8()?;
        if tag == 0x03 {
            break;
        }
        if tag < 0x10 {
            groups.push(Group { tag, attrs: Vec::new() });
            continue;
        }
        let nlen = r.u16()? as usize;
        let name = r.take(nlen)?;
        let vlen = r.u16()? as usize;
        let value = r.take(vlen)?;
        count += 1;
        if count > MAX_ATTRS {
            return Err("the reply from CUPS has too many attributes".to_string());
        }
        match tag {
            0x34 => {
                depth += 1;
                continue;
            }
            0x37 => {
                depth = depth.saturating_sub(1);
                continue;
            }
            _ => {}
        }
        if depth > 0 {
            continue;
        }
        let val = match tag {
            0x21 | 0x23 if value.len() == 4 => Val::Int(i32::from_be_bytes([value[0], value[1], value[2], value[3]])),
            0x22 if value.len() == 1 => Val::Bool(value[0] != 0),
            0x33 if value.len() == 8 => Val::Range(i32::from_be_bytes([value[0], value[1], value[2], value[3]]), i32::from_be_bytes([value[4], value[5], value[6], value[7]])),
            0x41 | 0x42 | 0x44 | 0x45 | 0x46 | 0x47 | 0x48 | 0x49 => Val::Text(String::from_utf8_lossy(value).into_owned()),
            t => Val::Other(t, value.to_vec()),
        };
        let Some(g) = groups.last_mut() else { return Err("the reply from CUPS has an attribute outside a group".to_string()) };
        if nlen == 0 {
            match g.attrs.last_mut() {
                Some(a) => a.vals.push(val),
                None => return Err("the reply from CUPS has a value without an attribute".to_string()),
            }
        } else {
            g.attrs.push(Attr { name: String::from_utf8_lossy(name).into_owned(), vals: vec![val] });
        }
    }
    Ok(Reply { status, groups })
}

// ------------------------------------------------------------------------------------------------- http

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

fn read_all(s: &mut TcpStream, limit: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut buf = [0u8; 16384];
    loop {
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                out.extend_from_slice(&buf[..n]);
                if out.len() > limit {
                    return Err("the answer from CUPS is too large".to_string());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            // a server that answered and closed with our body unread resets the connection: what came is its answer
            Err(e) if !out.is_empty() && matches!(e.kind(), std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::BrokenPipe) => break,
            Err(e) => return Err(format!("reading the answer of CUPS: {}", e)),
        }
    }
    Ok(out)
}

fn dechunk(mut b: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let eol = find(b, b"\r\n").ok_or("a chunked answer of CUPS is cut short")?;
        let size_text = std::str::from_utf8(&b[..eol]).map_err(|_| "a chunk size of CUPS is not text")?;
        let size = usize::from_str_radix(size_text.split(';').next().unwrap_or("").trim(), 16).map_err(|_| "a chunk size of CUPS is not a number")?;
        b = &b[eol + 2..];
        if size == 0 {
            return Ok(out);
        }
        if b.len() < size + 2 {
            return Err("a chunked answer of CUPS is cut short".to_string());
        }
        out.extend_from_slice(&b[..size]);
        b = &b[size + 2..];
    }
}

/// One HTTP exchange: POSTs `body` to `path` and returns the body of a `200` answer.
fn post(ep: &Endpoint, path: &str, body: &[u8]) -> Result<Vec<u8>, String> {
    let mut s = ep.connect()?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(60)));
    let head = format!("POST {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: tfmd\r\nContent-Type: application/ipp\r\nAccept: application/ipp\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", path, ep.host_header(), body.len());
    let sent = s.write_all(head.as_bytes()).and_then(|_| s.write_all(body)).and_then(|_| s.flush());
    // a server that refuses early may close before the whole body went: its answer is still read
    let raw = read_all(&mut s, MAX_REPLY + 65536);
    let raw = match (raw, sent) {
        (Ok(r), _) if !r.is_empty() => r,
        (Err(e), _) => return Err(e),
        (_, Err(e)) => return Err(format!("sending to CUPS: {}", e)),
        (Ok(_), Ok(())) => return Err("CUPS closed the connection without an answer".to_string()),
    };
    let mut rest: &[u8] = &raw;
    loop {
        let end = find(rest, b"\r\n\r\n").ok_or("the answer of CUPS has no end of headers")?;
        let head = String::from_utf8_lossy(&rest[..end]).into_owned();
        let after = &rest[end + 4..];
        let mut lines = head.split("\r\n");
        let status_line = lines.next().unwrap_or("");
        let code: u16 = status_line.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or_else(|| format!("CUPS answered {:?}, which is not HTTP", status_line))?;
        if code == 100 {
            rest = after;
            continue;
        }
        let mut chunked = false;
        let mut length: Option<usize> = None;
        for l in lines {
            if let Some((k, v)) = l.split_once(':') {
                let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
                if k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked") {
                    chunked = true;
                }
                if k == "content-length" {
                    length = v.parse().ok();
                }
            }
        }
        match code {
            200 => {}
            401 | 403 => return Err(format!("CUPS refused the request (HTTP {}): it must allow this user to print on the local queue", code)),
            426 => return Err("CUPS asks for an encrypted connection, which tfmd does not use on the loopback".to_string()),
            404 => return Err("CUPS has no such queue (HTTP 404)".to_string()),
            c => return Err(format!("CUPS answered HTTP {}", c)),
        }
        let data = if chunked {
            dechunk(after)?
        } else if let Some(n) = length {
            if after.len() < n {
                return Err("the answer of CUPS is cut short".to_string());
            }
            after[..n].to_vec()
        } else {
            after.to_vec()
        };
        return Ok(data);
    }
}

fn call(ep: &Endpoint, queue: &str, body: &[u8]) -> Result<Reply, String> {
    let r = parse_reply(&post(ep, &format!("/printers/{}", queue), body)?)?;
    if r.status >= 0x0100 {
        let msg = r.texts(G_OPERATION, "status-message").into_iter().next().unwrap_or_default();
        return Err(format!("CUPS refused: {}{}", status_name(r.status), if msg.is_empty() { String::new() } else { format!(" ({})", msg) }));
    }
    Ok(r)
}

// ------------------------------------------------------------------------------------------------- operations

/// What a queue offers.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PrinterInfo {
    pub make_model: String,
    pub accepting: bool,
    /// 3 idle, 4 processing, 5 stopped.
    pub state: i32,
    pub state_reasons: Vec<String>,
    pub copies: Option<(i32, i32)>,
    pub sides: Vec<String>,
    pub media: Vec<String>,
    pub media_default: String,
    pub formats: Vec<String>,
}

impl PrinterInfo {
    pub fn state_word(&self) -> &'static str {
        match self.state {
            3 => "idle",
            4 => "processing",
            5 => "stopped",
            _ => "unknown",
        }
    }
}

/// What a job is doing.
#[derive(Debug, Clone, PartialEq)]
pub struct JobStatus {
    pub id: i32,
    /// The IPP job-state: 3 pending, 4 held, 5 processing, 6 stopped, 7 canceled, 8 aborted, 9 completed.
    pub state: i32,
    pub reasons: Vec<String>,
    pub message: String,
    pub sheets: Option<i32>,
}

impl JobStatus {
    /// queued, printing, done or failed.
    pub fn word(&self) -> &'static str {
        match self.state {
            3 | 4 => "queued",
            5 | 6 => "printing",
            9 => "done",
            7 | 8 => "failed",
            _ => "unknown",
        }
    }
    /// The word with what the printer said.
    pub fn describe(&self) -> String {
        let mut s = self.word().to_string();
        match self.state {
            4 => s.push_str(" (held)"),
            6 => s.push_str(" (stopped)"),
            7 => s.push_str(" (canceled)"),
            8 => s.push_str(" (aborted)"),
            _ => {}
        }
        let rs: Vec<&str> = self.reasons.iter().map(String::as_str).filter(|r| *r != "none").collect();
        if !rs.is_empty() {
            s.push_str(&format!(": {}", rs.join(", ")));
        }
        if !self.message.is_empty() {
            s.push_str(&format!(" - {}", self.message));
        }
        s
    }
    pub fn finished(&self) -> bool {
        matches!(self.state, 7 | 8 | 9)
    }
}

/// What the job asks of the queue.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct JobOpts {
    pub copies: u32,
    pub sides: Option<String>,
    pub media: Option<String>,
}

pub struct Client {
    pub ep: Endpoint,
    pub user: String,
}

impl Client {
    pub fn new(ep: Endpoint, user: &str) -> Client {
        Client { ep, user: user.to_string() }
    }

    pub fn printer_info(&self, queue: &str) -> Result<PrinterInfo, String> {
        let mut m = Msg::new(OP_GET_PRINTER_ATTRS);
        operation_group(&mut m, &self.ep.uri(queue), &self.user);
        m.keywords("requested-attributes", &["printer-make-and-model", "printer-is-accepting-jobs", "printer-state", "printer-state-reasons", "copies-supported", "sides-supported", "media-supported", "media-default", "document-format-supported"]);
        let r = call(&self.ep, queue, &m.end())?;
        let copies = match r.attr(G_PRINTER, "copies-supported").and_then(|a| a.vals.first()) {
            Some(Val::Range(a, b)) => Some((*a, *b)),
            Some(Val::Int(a)) => Some((*a, *a)),
            _ => None,
        };
        Ok(PrinterInfo {
            make_model: r.texts(G_PRINTER, "printer-make-and-model").into_iter().next().unwrap_or_default(),
            accepting: !matches!(r.attr(G_PRINTER, "printer-is-accepting-jobs").and_then(|a| a.vals.first()), Some(Val::Bool(false))),
            state: r.int(G_PRINTER, "printer-state").unwrap_or(0),
            state_reasons: r.texts(G_PRINTER, "printer-state-reasons"),
            copies,
            sides: r.texts(G_PRINTER, "sides-supported"),
            media: r.texts(G_PRINTER, "media-supported"),
            media_default: r.texts(G_PRINTER, "media-default").into_iter().next().unwrap_or_default(),
            formats: r.texts(G_PRINTER, "document-format-supported"),
        })
    }

    /// Sends the PDF; returns the job id.
    pub fn print_pdf(&self, queue: &str, job_name: &str, pdf: &[u8], o: &JobOpts) -> Result<i32, String> {
        if pdf.len() > MAX_JOB {
            return Err(format!("the document is {} MiB: over the {} MiB a print job may be", pdf.len() >> 20, MAX_JOB >> 20));
        }
        let mut m = Msg::new(OP_PRINT_JOB);
        operation_group(&mut m, &self.ep.uri(queue), &self.user);
        m.text(0x42, "job-name", &clean_text(job_name, "report"));
        m.text(0x49, "document-format", "application/pdf");
        m.group(G_JOB);
        m.int("copies", o.copies.clamp(1, 9999) as i32);
        if let Some(s) = &o.sides {
            m.text(0x44, "sides", s);
        }
        if let Some(md) = &o.media {
            m.text(0x44, "media", md);
        }
        let mut body = m.end();
        body.extend_from_slice(pdf);
        let r = call(&self.ep, queue, &body)?;
        r.int(G_JOB, "job-id").ok_or_else(|| "CUPS accepted the job but sent no job id".to_string())
    }

    pub fn job_status(&self, queue: &str, id: i32) -> Result<JobStatus, String> {
        let mut m = Msg::new(OP_GET_JOB_ATTRS);
        operation_group(&mut m, &self.ep.uri(queue), &self.user);
        m.int("job-id", id);
        m.keywords("requested-attributes", &["job-id", "job-state", "job-state-reasons", "job-state-message", "job-media-sheets-completed"]);
        let r = call(&self.ep, queue, &m.end())?;
        Ok(JobStatus {
            id: r.int(G_JOB, "job-id").unwrap_or(id),
            state: r.int(G_JOB, "job-state").unwrap_or(0),
            reasons: r.texts(G_JOB, "job-state-reasons"),
            message: r.texts(G_JOB, "job-state-message").into_iter().next().unwrap_or_default(),
            sheets: r.int(G_JOB, "job-media-sheets-completed"),
        })
    }
}

/// What a person asked for, checked against what the queue offers.  Returns the job's options and notes for the person.
pub fn plan(info: &PrinterInfo, copies: u32, duplex: bool, landscape: bool, media: Option<&str>) -> Result<(JobOpts, Vec<String>), String> {
    let mut notes = Vec::new();
    if !info.accepting {
        return Err(format!("the queue is not accepting jobs{}", if info.state_reasons.is_empty() { String::new() } else { format!(" ({})", info.state_reasons.join(", ")) }));
    }
    if !info.formats.is_empty() && !info.formats.iter().any(|f| f == "application/pdf") {
        return Err("the queue does not take PDF documents".to_string());
    }
    if copies == 0 || copies > 9999 {
        return Err("--copies is a number from 1 to 9999".to_string());
    }
    if let Some((lo, hi)) = info.copies {
        if (copies as i32) < lo || copies as i32 > hi {
            return Err(format!("the queue takes {} to {} copies", lo, hi));
        }
    }
    let mut o = JobOpts { copies, sides: None, media: None };
    if duplex {
        let want = if landscape { "two-sided-short-edge" } else { "two-sided-long-edge" };
        if !info.sides.is_empty() && !info.sides.iter().any(|s| s == want) {
            return Err(format!("the queue does not offer {} (it offers: {})", want, info.sides.join(", ")));
        }
        o.sides = Some(want.to_string());
    }
    if let Some(m) = media {
        if info.media.iter().any(|x| x == m) {
            o.media = Some(m.to_string());
        } else {
            notes.push(format!("the queue does not list the paper {}: it chooses the paper itself", m));
        }
    }
    Ok((o, notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_loopback_is_accepted() {
        assert!(Endpoint::parse("127.0.0.1").is_ok());
        assert!(Endpoint::parse("127.0.0.1:6631").is_ok());
        assert!(Endpoint::parse("localhost:631").is_ok());
        assert!(Endpoint::parse("LocalHost").is_ok());
        assert!(Endpoint::parse("::1").is_ok());
        assert!(Endpoint::parse("[::1]:631").is_ok());
        for bad in ["192.168.1.5", "10.0.0.1:631", "printer.example.com", "127.0.0.2", "0.0.0.0", "[::ffff:127.0.0.1]:631", "localhost.example.com", "evil.localhost", "127.0.0.1.evil", "", ":631", "[::1", "localhost:0", "localhost:x"] {
            assert!(Endpoint::parse(bad).is_err(), "{} must be refused", bad);
        }
    }

    #[test]
    fn a_reply_with_a_collection_is_read() {
        let mut b = vec![1, 1, 0, 0, 0, 0, 0, 1, 0x04];
        let attr = |b: &mut Vec<u8>, tag: u8, name: &str, v: &[u8]| {
            b.push(tag);
            b.extend_from_slice(&(name.len() as u16).to_be_bytes());
            b.extend_from_slice(name.as_bytes());
            b.extend_from_slice(&(v.len() as u16).to_be_bytes());
            b.extend_from_slice(v);
        };
        attr(&mut b, 0x34, "media-col-database", &[]);
        attr(&mut b, 0x4A, "", b"media-size");
        attr(&mut b, 0x34, "", &[]);
        attr(&mut b, 0x21, "", &5i32.to_be_bytes());
        attr(&mut b, 0x37, "", &[]);
        attr(&mut b, 0x37, "", &[]);
        attr(&mut b, 0x23, "printer-state", &3i32.to_be_bytes());
        b.push(0x03);
        let r = parse_reply(&b).unwrap();
        assert_eq!(r.status, 0);
        assert_eq!(r.int(G_PRINTER, "printer-state"), Some(3));
        assert!(r.attr(G_PRINTER, "media-col-database").is_none());
    }

    #[test]
    fn a_cut_reply_is_an_error_not_a_panic() {
        let b = [1u8, 1, 0, 0, 0, 0, 0, 1, 0x01, 0x47, 0, 5, b'a'];
        assert!(parse_reply(&b).is_err());
        assert!(parse_reply(&[]).is_err());
    }

    #[test]
    fn the_plan_checks_the_queue() {
        let info = PrinterInfo { accepting: true, state: 3, copies: Some((1, 99)), sides: vec!["one-sided".into(), "two-sided-long-edge".into()], media: vec!["iso_a4_210x297mm".into()], formats: vec!["application/pdf".into()], ..Default::default() };
        let (o, n) = plan(&info, 2, true, false, Some("iso_a4_210x297mm")).unwrap();
        assert_eq!((o.copies, o.sides.as_deref(), o.media.as_deref()), (2, Some("two-sided-long-edge"), Some("iso_a4_210x297mm")));
        assert!(n.is_empty());
        assert!(plan(&info, 100, false, false, None).is_err());
        assert!(plan(&info, 1, true, true, None).is_err());
        let (o, n) = plan(&info, 1, false, false, Some("iso_a3_297x420mm")).unwrap();
        assert!(o.media.is_none() && n.len() == 1);
        let mut off = info.clone();
        off.accepting = false;
        assert!(plan(&off, 1, false, false, None).is_err());
    }
}
