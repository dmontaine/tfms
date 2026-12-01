// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A fake CUPS for the tests: a TcpListener on 127.0.0.1 that speaks enough HTTP and IPP (Print-Job,
//! Get-Job-Attributes, Get-Printer-Attributes) to be a printer queue.  It reads each request with its OWN reader
//! (independent of the client's), keeps what it was sent, and answers from its configuration.  Nothing is printed.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

#[derive(Clone)]
pub struct Config {
    pub accepting: bool,
    pub sides: Vec<&'static str>,
    pub media: Vec<&'static str>,
    pub copies_max: i32,
    /// The job-state answers of Get-Job-Attributes, in turn (the last repeats).
    pub job_states: Vec<i32>,
    pub job_reasons: &'static str,
    /// Answer every IPP request with this status.
    pub ipp_status: Option<u16>,
    /// Answer with this HTTP status instead.
    pub http_status: Option<u16>,
    pub chunked: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config { accepting: true, sides: vec!["one-sided", "two-sided-long-edge", "two-sided-short-edge"], media: vec!["iso_a4_210x297mm", "na_letter_8.5x11in"], copies_max: 99, job_states: vec![5, 9], job_reasons: "job-completed-successfully", ipp_status: None, http_status: None, chunked: false }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Request {
    pub path: String,
    pub op: u16,
    /// (group tag, attribute tag, name, value) of every attribute, additional values under the name of the first.
    pub attrs: Vec<(u8, u8, String, Vec<u8>)>,
    pub document: Vec<u8>,
}

impl Request {
    pub fn text(&self, name: &str) -> Option<String> {
        self.attrs.iter().find(|a| a.2 == name).map(|a| String::from_utf8_lossy(&a.3).into_owned())
    }
    pub fn int(&self, name: &str) -> Option<i32> {
        self.attrs.iter().find(|a| a.2 == name && a.3.len() == 4).map(|a| i32::from_be_bytes([a.3[0], a.3[1], a.3[2], a.3[3]]))
    }
    pub fn group_has(&self, group: u8, name: &str) -> bool {
        self.attrs.iter().any(|a| a.0 == group && a.2 == name)
    }
}

pub struct Fake {
    pub port: u16,
    pub log: Arc<Mutex<Vec<Request>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn attr(b: &mut Vec<u8>, tag: u8, name: &str, v: &[u8]) {
    b.push(tag);
    b.extend_from_slice(&(name.len() as u16).to_be_bytes());
    b.extend_from_slice(name.as_bytes());
    b.extend_from_slice(&(v.len() as u16).to_be_bytes());
    b.extend_from_slice(v);
}

fn header(status: u16) -> Vec<u8> {
    let mut b = vec![1, 1];
    b.extend_from_slice(&status.to_be_bytes());
    b.extend_from_slice(&1u32.to_be_bytes());
    b.push(0x01);
    attr(&mut b, 0x47, "attributes-charset", b"utf-8");
    attr(&mut b, 0x48, "attributes-natural-language", b"en");
    b
}

fn parse_request(body: &[u8]) -> Request {
    let mut r = Request { op: u16::from_be_bytes([body[2], body[3]]), ..Request::default() };
    let mut p = 8;
    let mut group = 0u8;
    loop {
        let tag = body[p];
        p += 1;
        if tag == 0x03 {
            break;
        }
        if tag < 0x10 {
            group = tag;
            continue;
        }
        let nl = u16::from_be_bytes([body[p], body[p + 1]]) as usize;
        p += 2;
        let name = String::from_utf8_lossy(&body[p..p + nl]).into_owned();
        p += nl;
        let vl = u16::from_be_bytes([body[p], body[p + 1]]) as usize;
        p += 2;
        let value = body[p..p + vl].to_vec();
        p += vl;
        let name = if nl == 0 { r.attrs.last().map(|a| a.2.clone()).unwrap_or_default() } else { name };
        r.attrs.push((group, tag, name, value));
    }
    r.document = body[p..].to_vec();
    r
}

fn answer(cfg: &Config, jobs: &mut i32, polls: &mut usize, r: &Request) -> Vec<u8> {
    if let Some(s) = cfg.ipp_status {
        let mut b = header(s);
        attr(&mut b, 0x41, "status-message", b"the fake refuses");
        b.push(0x03);
        return b;
    }
    let mut b = header(0);
    match r.op {
        0x000B => {
            b.push(0x04);
            attr(&mut b, 0x41, "printer-make-and-model", b"Fake Laser 9000");
            attr(&mut b, 0x22, "printer-is-accepting-jobs", &[u8::from(cfg.accepting)]);
            attr(&mut b, 0x23, "printer-state", &3i32.to_be_bytes());
            attr(&mut b, 0x44, "printer-state-reasons", b"none");
            let mut range = 1i32.to_be_bytes().to_vec();
            range.extend_from_slice(&cfg.copies_max.to_be_bytes());
            attr(&mut b, 0x33, "copies-supported", &range);
            for (i, s) in cfg.sides.iter().enumerate() {
                attr(&mut b, 0x44, if i == 0 { "sides-supported" } else { "" }, s.as_bytes());
            }
            for (i, s) in cfg.media.iter().enumerate() {
                attr(&mut b, 0x44, if i == 0 { "media-supported" } else { "" }, s.as_bytes());
            }
            attr(&mut b, 0x44, "media-default", b"iso_a4_210x297mm");
            // a collection the client must skip
            attr(&mut b, 0x34, "media-col-database", &[]);
            attr(&mut b, 0x4A, "", b"media-size");
            attr(&mut b, 0x34, "", &[]);
            attr(&mut b, 0x21, "", &21000i32.to_be_bytes());
            attr(&mut b, 0x37, "", &[]);
            attr(&mut b, 0x37, "", &[]);
            attr(&mut b, 0x49, "document-format-supported", b"application/pdf");
            attr(&mut b, 0x49, "", b"image/jpeg");
        }
        0x0002 => {
            *jobs += 1;
            b.push(0x02);
            attr(&mut b, 0x21, "job-id", &(40 + *jobs).to_be_bytes());
            attr(&mut b, 0x23, "job-state", &3i32.to_be_bytes());
            attr(&mut b, 0x44, "job-state-reasons", b"none");
        }
        0x0009 => {
            let st = cfg.job_states[(*polls).min(cfg.job_states.len() - 1)];
            *polls += 1;
            b.push(0x02);
            attr(&mut b, 0x21, "job-id", &r.int("job-id").unwrap_or(0).to_be_bytes());
            attr(&mut b, 0x23, "job-state", &st.to_be_bytes());
            attr(&mut b, 0x44, "job-state-reasons", cfg.job_reasons.as_bytes());
            attr(&mut b, 0x21, "job-media-sheets-completed", &2i32.to_be_bytes());
        }
        _ => {
            b[2] = 0x05;
            b[3] = 0x01;
        }
    }
    b.push(0x03);
    b
}

fn serve(mut s: TcpStream, cfg: &Config, jobs: &mut i32, polls: &mut usize, log: &Mutex<Vec<Request>>) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    let end = loop {
        if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        match s.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
        }
    };
    let head = String::from_utf8_lossy(&raw[..end]).into_owned();
    let path = head.lines().next().unwrap_or("").split_whitespace().nth(1).unwrap_or("").to_string();
    let len: usize = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0))).unwrap_or(0);
    let mut body = raw[end + 4..].to_vec();
    while body.len() < len {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => body.extend_from_slice(&buf[..n]),
        }
    }
    if let Some(h) = cfg.http_status {
        let _ = s.write_all(format!("HTTP/1.1 {} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", h).as_bytes());
        return;
    }
    let mut req = parse_request(&body);
    req.path = path;
    let reply = answer(cfg, jobs, polls, &req);
    log.lock().unwrap().push(req);
    if cfg.chunked {
        let mut out = b"HTTP/1.1 200 OK\r\nContent-Type: application/ipp\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec();
        for c in reply.chunks(37) {
            out.extend_from_slice(format!("{:x}\r\n", c.len()).as_bytes());
            out.extend_from_slice(c);
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(b"0\r\n\r\n");
        let _ = s.write_all(&out);
    } else {
        let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/ipp\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", reply.len()).as_bytes());
        let _ = s.write_all(&reply);
    }
}

impl Fake {
    pub fn start(cfg: Config) -> Fake {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let log = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (log2, stop2) = (log.clone(), stop.clone());
        let handle = std::thread::spawn(move || {
            let (mut jobs, mut polls) = (0, 0);
            for s in l.incoming() {
                if stop2.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(s) = s {
                    serve(s, &cfg, &mut jobs, &mut polls, &log2);
                }
            }
        });
        Fake { port, log, stop, handle: Some(handle) }
    }

    pub fn addr(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    pub fn requests(&self) -> Vec<Request> {
        self.log.lock().unwrap().clone()
    }
}
