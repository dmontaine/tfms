// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Request bodies in memory (self-configuration stage 2b, `cleanroom/shared/selfconfig-2b-names.md` rows 118-123 and 130-131): a body over
//! 1 MiB draws its declared length from the body allowance before it is read; the next waits, reading nothing, then is answered
//! `503 server.busy` before its body is read; one body is always admitted when none is held; a body of 1 MiB or less is never counted;
//! the streams open are counted and refused at the bound.

use http::{BodyAllowance, Handler, Limits, Listener, Request, Response, Running, Server};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MIB: u64 = 1 << 20;

struct Echo;

impl Handler for Echo {
    fn handle(&self, req: &Request) -> Response {
        if req.path == "/stream" {
            return Response::new(200).stream(
                "text/event-stream",
                Box::new(|sink| {
                    let _ = sink.send(b"data: one\n\n");
                    while !sink.stopping() && sink.client_open() {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }),
            );
        }
        Response::new(200).json(format!("{{\"body\":{}}}", req.body.len()))
    }
}

fn start(bodies: Arc<BodyAllowance>) -> (Running, SocketAddr, Limits) {
    let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = tcp.local_addr().unwrap();
    let limits = Limits { max_body: 16 << 20, body_timeout: Duration::from_secs(30), bodies, ..Limits::default() };
    (Server::start(Arc::new(Echo), vec![Listener::Tcp(tcp)], limits.clone()).unwrap(), addr, limits)
}

fn post_head(len: u64) -> Vec<u8> {
    format!("POST /up HTTP/1.1\r\nHost: h\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", len).into_bytes()
}

fn connect(a: SocketAddr) -> TcpStream {
    let s = TcpStream::connect(a).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s
}

fn read_all(s: &mut TcpStream) -> String {
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

fn status(resp: &str) -> u16 {
    resp.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0)
}

fn retry_after(resp: &str) -> Option<u64> {
    let lower = resp.to_ascii_lowercase();
    let i = lower.find("retry-after:")? + 12;
    lower[i..].lines().next()?.trim().parse().ok()
}

/// Waits until `f` is true (the server has drawn, or given back, on its own thread).
fn until(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(10), "never became true: {}", what);
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_second_large_body_waits_then_is_busy_before_its_body_is_read_and_the_first_is_served_whole() {
    let allowance = BodyAllowance::new(4 * MIB);
    allowance.set_wait(Duration::from_millis(700));
    let (srv, a, _) = start(allowance.clone());
    // the first declares 3 MiB and sends only a part of it: it holds 3 MiB of the 4 MiB allowance
    let mut first = connect(a);
    first.write_all(&post_head(3 * MIB)).unwrap();
    first.write_all(&vec![b'x'; MIB as usize]).unwrap();
    until("the first has drawn", || allowance.usage().in_use_bytes == 3 * MIB);
    let u = allowance.usage();
    assert_eq!((u.counted, u.waiting, u.refused, u.allowance_bytes), (1, 0, 0, 4 * MIB));
    // a body of 1 MiB or less is never counted and never waits, whatever is held
    let mut small = connect(a);
    small.write_all(&post_head(MIB)).unwrap();
    small.write_all(&vec![b's'; MIB as usize]).unwrap();
    let r = read_all(&mut small);
    assert!(status(&r) == 200 && r.contains("\"body\":1048576"), "{}", r);
    assert_eq!(allowance.usage().counted, 1, "the small body drew nothing");
    // the second declares 3 MiB and sends NO body: 3 + 3 passes 4, so it waits (reading nothing) and then is answered busy - the answer comes
    // although not one byte of its body was ever sent, which is "before its body is read"
    let mut second = connect(a);
    second.write_all(&post_head(3 * MIB)).unwrap();
    let t = Instant::now();
    until("the second waits", || allowance.usage().waiting == 1);
    let r = read_all(&mut second);
    assert!(t.elapsed() >= Duration::from_millis(500) && t.elapsed() < Duration::from_secs(8), "{:?}", t.elapsed());
    assert_eq!(status(&r), 503, "{}", r);
    assert!(r.contains("\"code\":\"server.busy\"") && r.contains("Connection: close"), "{}", r);
    assert!((2..=5).contains(&retry_after(&r).expect("Retry-After")), "{}", r);
    let u = allowance.usage();
    assert_eq!((u.in_use_bytes, u.counted, u.waiting, u.refused), (3 * MIB, 1, 0, 1));
    // the first is untouched: it finishes, is answered whole, and gives its 3 MiB back
    first.write_all(&vec![b'x'; 2 * MIB as usize]).unwrap();
    let r = read_all(&mut first);
    assert!(status(&r) == 200 && r.contains(&format!("\"body\":{}", 3 * MIB)), "{}", &r[..r.len().min(300)]);
    until("the first gave its bytes back", || allowance.usage().in_use_bytes == 0);
    let u = allowance.usage();
    assert_eq!((u.counted, u.peak_in_use_bytes), (0, 3 * MIB));
    // and a second one now goes in at once
    let mut again = connect(a);
    again.write_all(&post_head(3 * MIB)).unwrap();
    again.write_all(&vec![b'y'; 3 * MIB as usize]).unwrap();
    assert_eq!(status(&read_all(&mut again)), 200);
    srv.stop();
}

#[test]
fn a_waiting_body_goes_in_when_the_one_before_it_has_been_answered() {
    let allowance = BodyAllowance::new(4 * MIB);
    allowance.set_wait(Duration::from_secs(8));
    let (srv, a, _) = start(allowance.clone());
    let mut first = connect(a);
    first.write_all(&post_head(3 * MIB)).unwrap();
    first.write_all(&vec![b'x'; MIB as usize]).unwrap();
    until("the first has drawn", || allowance.usage().in_use_bytes == 3 * MIB);
    let mut second = connect(a);
    second.write_all(&post_head(3 * MIB)).unwrap();
    until("the second waits", || allowance.usage().waiting == 1);
    // the first completes: its bytes come back, the second is let in and reads its body
    first.write_all(&vec![b'x'; 2 * MIB as usize]).unwrap();
    assert_eq!(status(&read_all(&mut first)), 200);
    second.write_all(&vec![b'z'; 3 * MIB as usize]).unwrap();
    let r = read_all(&mut second);
    assert!(status(&r) == 200 && r.contains(&format!("\"body\":{}", 3 * MIB)), "{}", &r[..r.len().min(300)]);
    assert_eq!(allowance.usage().refused, 0);
    srv.stop();
}

#[test]
fn with_no_counted_body_in_memory_one_is_admitted_whatever_its_size() {
    // row 121: a pinned allowance (2 MiB) under what one body needs (5 MiB) never refuses a lone upload - declared or chunked
    let allowance = BodyAllowance::new(2 * MIB);
    allowance.set_wait(Duration::from_millis(300));
    let (srv, a, _) = start(allowance.clone());
    let mut s = connect(a);
    s.write_all(&post_head(5 * MIB)).unwrap();
    s.write_all(&vec![b'x'; 5 * MIB as usize]).unwrap();
    let r = read_all(&mut s);
    assert!(status(&r) == 200 && r.contains(&format!("\"body\":{}", 5 * MIB)), "{}", &r[..r.len().min(300)]);
    assert_eq!(allowance.usage().peak_in_use_bytes, 5 * MIB);
    // a chunked body draws in steps as it grows past 1 MiB, and a lone one is never refused either
    let mut c = connect(a);
    c.write_all(b"POST /up HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n").unwrap();
    for _ in 0..5 {
        c.write_all(format!("{:x}\r\n", MIB).as_bytes()).unwrap();
        c.write_all(&vec![b'c'; MIB as usize]).unwrap();
        c.write_all(b"\r\n").unwrap();
    }
    c.write_all(b"0\r\n\r\n").unwrap();
    let r = read_all(&mut c);
    assert!(status(&r) == 200 && r.contains(&format!("\"body\":{}", 5 * MIB)), "{}", &r[..r.len().min(300)]);
    until("everything is given back", || allowance.usage().in_use_bytes == 0);
    assert_eq!(allowance.usage().refused, 0);
    srv.stop();
}

#[test]
fn a_chunked_body_that_grows_past_a_megabyte_draws_and_waits_like_a_declared_one() {
    let allowance = BodyAllowance::new(4 * MIB);
    allowance.set_wait(Duration::from_millis(600));
    let (srv, a, _) = start(allowance.clone());
    let mut first = connect(a);
    first.write_all(&post_head(3 * MIB)).unwrap();
    first.write_all(&vec![b'x'; MIB as usize]).unwrap();
    until("the first has drawn", || allowance.usage().in_use_bytes == 3 * MIB);
    // a chunked body of 1 MiB or less is not counted; its next chunk takes it past 1 MiB, and that draw (2 MiB of 4, with 3 held) waits and fails
    let mut c = connect(a);
    c.write_all(b"POST /up HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n").unwrap();
    c.write_all(format!("{:x}\r\n", MIB).as_bytes()).unwrap();
    c.write_all(&vec![b'c'; MIB as usize]).unwrap();
    c.write_all(b"\r\n").unwrap();
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(allowance.usage().counted, 1, "up to 1 MiB it is not counted");
    c.write_all(format!("{:x}\r\n", MIB).as_bytes()).unwrap();
    let r = read_all(&mut c);
    assert_eq!(status(&r), 503, "{}", r);
    assert!(r.contains("server.busy") && retry_after(&r).is_some(), "{}", r);
    assert_eq!(allowance.usage().refused, 1);
    first.write_all(&vec![b'x'; 2 * MIB as usize]).unwrap();
    assert_eq!(status(&read_all(&mut first)), 200);
    srv.stop();
}

#[test]
fn the_open_streams_are_counted_and_one_past_the_bound_is_refused_busy() {
    let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = tcp.local_addr().unwrap();
    let limits = Limits { max_streams: 2, ..Limits::default() };
    let gate = limits.streams.clone();
    let srv = Server::start(Arc::new(Echo), vec![Listener::Tcp(tcp)], limits).unwrap();
    let open = |a: SocketAddr| {
        let mut s = connect(a);
        s.write_all(b"GET /stream HTTP/1.1\r\nHost: h\r\n\r\n").unwrap();
        let mut buf = vec![0u8; 4096];
        let n = s.read(&mut buf).unwrap();
        (s, String::from_utf8_lossy(&buf[..n]).into_owned())
    };
    let (s1, h1) = open(a);
    let (s2, h2) = open(a);
    assert!(h1.starts_with("HTTP/1.1 200") && h2.starts_with("HTTP/1.1 200"));
    assert!(gate.full());
    let u = gate.usage();
    assert_eq!((u.open, u.max, u.refused, u.peak_open), (2, 2, 0, 2));
    let (_s3, h3) = open(a);
    assert!(h3.starts_with("HTTP/1.1 503") && h3.contains("server.busy") && retry_after(&h3).is_some(), "{}", h3);
    assert_eq!(gate.usage().refused, 1);
    drop((s1, s2));
    until("the streams close", || gate.open() == 0);
    assert!(!gate.full());
    srv.stop();
}
