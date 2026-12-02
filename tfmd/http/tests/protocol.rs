// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The HTTP server by itself: parsing, limits, malformed requests, slow clients, keep-alive,
//! overload, a panicking handler, streams and the stop.

use http::{Handler, Limits, Listener, Request, Response, Running, Server};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Echo;

impl Handler for Echo {
    fn handle(&self, req: &Request) -> Response {
        match req.path.as_str() {
            "/panic" => panic!("a handler may not take the server down"),
            "/stream" => Response::new(200).stream(
                "text/event-stream",
                Box::new(|sink| {
                    let _ = sink.send(b"data: one\n\n");
                    while !sink.stopping() {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }),
            ),
            _ => Response::new(200).json(format!(
                "{{\"method\":\"{}\",\"path\":\"{}\",\"query\":\"{}\",\"body\":{},\"host\":\"{}\"}}",
                req.method,
                req.path,
                req.query,
                req.body.len(),
                req.header("host").unwrap_or("")
            )),
        }
    }
}

fn start(l: Limits) -> (Running, SocketAddr) {
    let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = tcp.local_addr().unwrap();
    (Server::start(Arc::new(Echo), vec![Listener::Tcp(tcp)], l).unwrap(), addr)
}

fn small() -> Limits {
    Limits {
        max_header: 1024,
        max_body: 1000,
        header_timeout: Duration::from_millis(400),
        body_timeout: Duration::from_millis(400),
        idle_timeout: Duration::from_millis(500),
        write_timeout: Duration::from_secs(2),
        workers: 4,
        queue: 8,
        max_streams: 4,
        ..Limits::default()
    }
}

/// Sends the bytes and reads everything until the server closes the connection.
fn exchange(addr: SocketAddr, bytes: &[u8]) -> String {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s.write_all(bytes).unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

fn status(resp: &str) -> u16 {
    resp.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0)
}

fn code(resp: &str) -> String {
    let i = resp.find("\"code\":\"").map(|i| i + 8);
    i.map(|i| resp[i..].split('"').next().unwrap().to_string()).unwrap_or_default()
}

#[test]
fn a_good_request_is_answered() {
    let (srv, a) = start(small());
    let r = exchange(a, b"GET /x/y?a=1&b=2 HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n");
    assert_eq!(status(&r), 200, "{}", r);
    assert!(r.contains("\"path\":\"/x/y\"") && r.contains("\"query\":\"a=1&b=2\"") && r.contains("\"host\":\"h\""));
    assert!(r.contains("Content-Length: ") && r.contains("Date: ") && r.contains("Connection: close"));
    srv.stop();
}

#[test]
fn malformed_requests_are_refused_with_a_problem_document() {
    let (srv, a) = start(small());
    let cases: Vec<(&str, Vec<u8>, u16, &str)> = vec![
        ("no method or version", b"GARBAGE\r\n\r\n".to_vec(), 400, "http.bad_request"),
        ("a lower-case protocol", b"GET / http/1.1\r\nHost: h\r\n\r\n".to_vec(), 400, "http.bad_request"),
        ("four parts", b"GET / HTTP/1.1 x\r\nHost: h\r\n\r\n".to_vec(), 400, "http.bad_request"),
        ("a target without a slash", b"GET x HTTP/1.1\r\nHost: h\r\n\r\n".to_vec(), 400, "http.bad_request"),
        ("a space in the target", b"GET /a b HTTP/1.1\r\nHost: h\r\n\r\n".to_vec(), 400, "http.bad_request"),
        ("no Host in HTTP/1.1", b"GET / HTTP/1.1\r\n\r\n".to_vec(), 400, "http.bad_request"),
        ("two Host headers (RFC 9112 3.2)", b"GET /health HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n".to_vec(), 400, "request.invalid"),
        ("two Host headers, the same value, in HTTP/1.0", b"GET /health HTTP/1.0\r\nHost: a\r\nhost: a\r\n\r\n".to_vec(), 400, "request.invalid"),
        ("a header with no colon", b"GET / HTTP/1.1\r\nHost: h\r\nNoColon\r\n\r\n".to_vec(), 400, "http.bad_request"),
        ("a bad header name", b"GET / HTTP/1.1\r\nHost: h\r\nBad Name: x\r\n\r\n".to_vec(), 400, "http.bad_request"),
        ("a folded header", b"GET / HTTP/1.1\r\nHost: h\r\nX: a\r\n b\r\n\r\n".to_vec(), 400, "http.bad_request"),
        ("a bare line feed in a header", b"GET / HTTP/1.1\r\nHost: h\r\nX: a\nY: b\r\n\r\n".to_vec(), 400, "http.bad_request"),
        ("a NUL byte", b"GET / HTTP/1.1\r\nHost: h\r\nX: a\0b\r\n\r\n".to_vec(), 400, "http.bad_request"),
        ("a control character in a value", b"GET / HTTP/1.1\r\nHost: h\r\nX: a\x01b\r\n\r\n".to_vec(), 400, "http.bad_request"),
        ("a bad Content-Length", b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: abc\r\n\r\n".to_vec(), 400, "http.bad_request"),
        ("a negative Content-Length", b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: -1\r\n\r\n".to_vec(), 400, "http.bad_request"),
        ("two different Content-Lengths", b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nab".to_vec(), 400, "http.bad_request"),
        ("Content-Length and chunked", b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n".to_vec(), 400, "http.bad_request"),
        ("another transfer encoding", b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: gzip\r\n\r\n".to_vec(), 501, "http.not_implemented"),
        ("an unknown version", b"GET / HTTP/2.5\r\nHost: h\r\n\r\n".to_vec(), 505, "http.version"),
        ("TRACE", b"TRACE / HTTP/1.1\r\nHost: h\r\n\r\n".to_vec(), 501, "http.not_implemented"),
        ("a bad chunk size", b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n".to_vec(), 400, "http.bad_request"),
        ("a chunk without its line break", b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabcXY".to_vec(), 400, "http.bad_request"),
    ];
    for (why, bytes, st, cd) in cases {
        let r = exchange(a, &bytes);
        assert_eq!(status(&r), st, "{}: {}", why, r);
        assert_eq!(code(&r), cd, "{}: {}", why, r);
        assert!(r.contains("application/problem+json") && r.contains("Connection: close"), "{}: {}", why, r);
    }
    // The refusal of two Host headers names the header.
    let r = exchange(a, b"GET /health HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n");
    assert!(r.contains("more than one Host header"), "{}", r);
    // The server is still serving after all of them.
    assert_eq!(status(&exchange(a, b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n")), 200);
    srv.stop();
}

#[test]
fn oversized_headers_and_uris_are_refused() {
    let (srv, a) = start(small());
    let big = format!("GET / HTTP/1.1\r\nHost: h\r\nX-Big: {}\r\n\r\n", "a".repeat(2000));
    let r = exchange(a, big.as_bytes());
    assert_eq!((status(&r), code(&r).as_str()), (431, "http.headers_too_large"), "{}", r);
    // Headers that never end are cut off at the limit, not buffered for ever.
    let endless = format!("GET / HTTP/1.1\r\nHost: h\r\nX: {}", "b".repeat(5000));
    assert_eq!(status(&exchange(a, endless.as_bytes())), 431);
    let many: String = (0..150).map(|i| format!("X-{}: v\r\n", i)).collect();
    let (srv2, a2) = start(Limits { max_header: 100_000, ..small() });
    let r = exchange(a2, format!("GET / HTTP/1.1\r\nHost: h\r\n{}\r\n", many).as_bytes());
    assert_eq!(status(&r), 431, "{}", r);
    let uri = format!("GET /{} HTTP/1.1\r\nHost: h\r\n\r\n", "a".repeat(9000));
    let r = exchange(a2, uri.as_bytes());
    assert_eq!((status(&r), code(&r).as_str()), (414, "http.uri_too_long"), "{}", r);
    // Robust 2, S2: a request line far over the limit is answered 414 and the connection closed cleanly - never reset before the
    // answer - whatever the header limit is and however much the client has already sent (a 60 KB `?where=`, a run of brackets).
    for (what, target) in [("60 KB where", format!("/a/records?where={}", "x".repeat(60_000))), ("brackets", format!("/a/records?where={}", "%28".repeat(10_000))), ("1 MB", format!("/{}", "a".repeat(1 << 20)))] {
        for (name, srv_addr) in [("small head limit", a), ("large head limit", a2)] {
            let r = exchange(srv_addr, format!("GET {} HTTP/1.1\r\nHost: h\r\n\r\n", target).as_bytes());
            assert_eq!((status(&r), code(&r).as_str()), (414, "http.uri_too_long"), "{} / {}: {}", what, name, r.chars().take(200).collect::<String>());
            assert!(r.contains("Connection: close"), "{}", what);
        }
    }
    // a body over its limit that the client keeps sending: the answer arrives
    let big = format!("POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5000000\r\n\r\n{}", "b".repeat(300_000));
    let r = exchange(a, big.as_bytes());
    assert_eq!(status(&r), 413, "{}", r.chars().take(200).collect::<String>());
    srv.stop();
    srv2.stop();
}

#[test]
fn oversized_bodies_are_refused_before_they_are_read() {
    let (srv, a) = start(small());
    let r = exchange(a, b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 1001\r\n\r\n");
    assert_eq!((status(&r), code(&r).as_str()), (413, "http.body_too_large"), "{}", r);
    let r = exchange(a, b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 99999999999\r\n\r\n");
    assert_eq!(status(&r), 413);
    // Chunked: the limit applies to the total, chunk by chunk.
    let chunk = "a".repeat(600);
    let body = format!("POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n258\r\n{c}\r\n258\r\n{c}\r\n0\r\n\r\n", c = chunk);
    let r = exchange(a, body.as_bytes());
    assert_eq!((status(&r), code(&r).as_str()), (413, "http.body_too_large"), "{}", r);
    // At the limit it is accepted.
    let ok = format!("POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 1000\r\nConnection: close\r\n\r\n{}", "x".repeat(1000));
    let r = exchange(a, ok.as_bytes());
    assert!(status(&r) == 200 && r.contains("\"body\":1000"), "{}", r);
    srv.stop();
}

#[test]
fn chunked_bodies_with_trailers_and_extensions_are_decoded() {
    let (srv, a) = start(small());
    let r = exchange(a, b"POST /c HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5;ext=1\r\nhello\r\n4\r\n abc\r\n0\r\nTrailer: x\r\n\r\n");
    assert!(status(&r) == 200 && r.contains("\"body\":9"), "{}", r);
    srv.stop();
}

#[test]
fn expect_continue_gets_an_interim_answer() {
    let (srv, a) = start(small());
    let mut s = TcpStream::connect(a).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(b"POST / HTTP/1.1\r\nHost: h\r\nExpect: 100-continue\r\nContent-Length: 4\r\nConnection: close\r\n\r\n").unwrap();
    let mut buf = [0u8; 64];
    let n = s.read(&mut buf).unwrap();
    assert!(String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 100 Continue"));
    s.write_all(b"abcd").unwrap();
    let mut rest = String::new();
    s.read_to_string(&mut rest).unwrap();
    assert!(rest.starts_with("HTTP/1.1 200") && rest.contains("\"body\":4"), "{}", rest);
    srv.stop();
}

#[test]
fn keep_alive_serves_many_requests_on_one_connection_and_pipelining_works() {
    let (srv, a) = start(small());
    let mut s = TcpStream::connect(a).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    for i in 0..3 {
        s.write_all(format!("GET /k{} HTTP/1.1\r\nHost: h\r\n\r\n", i).as_bytes()).unwrap();
        let mut buf = vec![0u8; 4096];
        let n = s.read(&mut buf).unwrap();
        let r = String::from_utf8_lossy(&buf[..n]).into_owned();
        assert!(status(&r) == 200 && r.contains(&format!("\"path\":\"/k{}\"", i)) && r.contains("Connection: keep-alive"), "{}", r);
    }
    // Two requests in one write: two answers, then the connection closes on request.
    s.write_all(b"GET /p1 HTTP/1.1\r\nHost: h\r\n\r\nGET /p2 HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n").unwrap();
    let mut all = String::new();
    s.read_to_string(&mut all).unwrap();
    assert_eq!(all.matches("HTTP/1.1 200").count(), 2, "{}", all);
    assert!(all.find("/p1").unwrap() < all.find("/p2").unwrap());
    // HTTP/1.0 closes by default; HEAD answers without a body.
    let r = exchange(a, b"GET / HTTP/1.0\r\n\r\n");
    assert!(status(&r) == 200 && r.contains("Connection: close"), "{}", r);
    let r = exchange(a, b"HEAD /h HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n");
    let (head, body) = r.split_once("\r\n\r\n").unwrap();
    assert!(head.contains("Content-Length: ") && body.is_empty(), "{}", r);
    srv.stop();
}

#[test]
fn an_idle_connection_is_closed_after_the_idle_time() {
    let (srv, a) = start(small());
    let mut s = TcpStream::connect(a).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n").unwrap();
    let mut buf = vec![0u8; 4096];
    assert!(s.read(&mut buf).unwrap() > 0);
    let t0 = Instant::now();
    let n = s.read(&mut buf).unwrap_or(0);
    let waited = t0.elapsed();
    assert_eq!(n, 0, "the connection should have been closed");
    assert!(waited >= Duration::from_millis(400) && waited < Duration::from_secs(3), "closed after {:?}", waited);
    srv.stop();
}

#[test]
fn a_slow_client_times_out_in_the_headers_and_in_the_body() {
    let (srv, a) = start(small());
    // Headers dribbled in too slowly: 408, even though bytes keep arriving.
    let mut s = TcpStream::connect(a).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let t0 = Instant::now();
    for b in b"GET / HTTP/1.1\r\nHost: h\r\nX-Slow: ".iter() {
        if s.write_all(&[*b]).is_err() {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
        if t0.elapsed() > Duration::from_millis(900) {
            break;
        }
    }
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    assert_eq!(status(&out), 408, "{}", out);
    assert!(t0.elapsed() < Duration::from_secs(3));
    // The body promised and not sent.
    let t1 = Instant::now();
    let r = exchange(a, b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 10\r\n\r\nabc");
    assert_eq!((status(&r), code(&r).as_str()), (408, "http.timeout"), "{}", r);
    assert!(t1.elapsed() < Duration::from_secs(3));
    // A connection that says nothing at all is closed without an answer.
    let t2 = Instant::now();
    let r = exchange(a, b"");
    assert_eq!(r, "");
    assert!(t2.elapsed() < Duration::from_secs(3));
    srv.stop();
}

#[test]
fn a_busy_server_answers_503_instead_of_queueing_for_ever() {
    let (srv, a) = start(Limits { workers: 1, queue: 1, header_timeout: Duration::from_secs(3), ..small() });
    // One slow client holds the only worker, one more waits in the queue.
    let mut hold = TcpStream::connect(a).unwrap();
    hold.write_all(b"GET / HTTP/1.1\r\nHost: h\r\nX-Part").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let mut queued = TcpStream::connect(a).unwrap();
    queued.write_all(b"GET / HTTP/1.1\r\nHost: h\r\n").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let r = exchange(a, b"GET / HTTP/1.1\r\nHost: h\r\n\r\n");
    assert_eq!((status(&r), code(&r).as_str()), (503, "server.busy"), "{}", r);
    assert!(r.contains("Retry-After"));
    drop(hold);
    drop(queued);
    srv.stop();
}

#[test]
fn a_panicking_handler_is_a_500_and_the_server_goes_on() {
    let (srv, a) = start(small());
    let r = exchange(a, b"GET /panic HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n");
    assert_eq!((status(&r), code(&r).as_str()), (500, "server.internal"), "{}", r);
    assert_eq!(status(&exchange(a, b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n")), 200);
    srv.stop();
}

#[test]
fn a_stream_has_its_own_thread_and_ends_when_the_server_stops() {
    let (srv, a) = start(Limits { workers: 1, ..small() });
    let mut s = TcpStream::connect(a).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(b"GET /stream HTTP/1.1\r\nHost: h\r\n\r\n").unwrap();
    let mut buf = vec![0u8; 4096];
    let n = s.read(&mut buf).unwrap();
    let head = String::from_utf8_lossy(&buf[..n]).into_owned();
    assert!(head.starts_with("HTTP/1.1 200") && head.contains("text/event-stream"), "{}", head);
    // The only worker is free while the stream is open.
    assert_eq!(status(&exchange(a, b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n")), 200);
    let t0 = Instant::now();
    srv.stop();
    assert!(t0.elapsed() < Duration::from_secs(3));
    let mut rest = Vec::new();
    // The stream is closed by the server: the read ends.
    assert!(s.read_to_end(&mut rest).is_ok());
}

#[test]
fn the_unix_socket_serves_too_and_marks_its_peer() {
    let path = std::path::PathBuf::from(format!("/tmp/tfmd-http-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let l = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let srv = Server::start(Arc::new(Echo), vec![Listener::Unix(l, path.clone())], small()).unwrap();
    let mut s = std::os::unix::net::UnixStream::connect(&path).unwrap();
    s.write_all(b"GET /u HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n").unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    assert!(status(&out) == 200 && out.contains("\"path\":\"/u\""), "{}", out);
    srv.stop();
    let _ = std::fs::remove_file(&path);
}

fn retry_after(resp: &str) -> Option<u64> {
    let lower = resp.to_ascii_lowercase();
    let i = lower.find("retry-after:")? + 12;
    lower[i..].lines().next()?.trim().parse().ok()
}

#[test]
fn every_refusal_for_a_full_queue_is_the_registry_problem_with_an_integer_retry_after_and_none_is_reset() {
    // fix 1 items 6 and 7: workers 1, queue 1, both held; many clients send whole requests with bodies, some while the overflow thread is
    // busy with silent connections - each reads `503 server.busy` (JSON, the registry's shape) with `Retry-After` 2 to 5, never a reset
    let (srv, a) = start(Limits { workers: 1, queue: 1, header_timeout: Duration::from_secs(8), ..small() });
    let mut hold = TcpStream::connect(a).unwrap();
    hold.write_all(b"GET / HTTP/1.1\r\nHost: h\r\nX-Part").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let mut queued = TcpStream::connect(a).unwrap();
    queued.write_all(b"GET / HTTP/1.1\r\nHost: h\r\n").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    // (one at a time, with a pause: the overflow thread must have taken the first silent connection before the ninth arrives, so that the eight
    // places behind it are all taken when the requests come; sent at once, the thread's wake-up races the acceptor, and a request may take the
    // place the thread frees and wait behind the silent ones - the same 503 for every request is what this test is about)
    let silent: Vec<TcpStream> = (0..9)
        .map(|_| {
            let s = TcpStream::connect(a).unwrap();
            std::thread::sleep(Duration::from_millis(30));
            s
        })
        .collect();
    let body = "x".repeat(900);
    let req = format!("POST /p HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", body.len(), body);
    let mut threads = Vec::new();
    for _ in 0..12 {
        let req = req.clone();
        threads.push(std::thread::spawn(move || {
            let mut s = TcpStream::connect(a).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            s.write_all(req.as_bytes()).unwrap();
            let mut out = Vec::new();
            let r = s.read_to_end(&mut out);
            (r.is_ok(), String::from_utf8_lossy(&out).into_owned())
        }));
    }
    for t in threads {
        let (ok, r) = t.join().unwrap();
        assert!(ok, "the connection was reset or timed out: {}", r);
        assert_eq!((status(&r), code(&r).as_str()), (503, "server.busy"), "{}", r);
        let ra = retry_after(&r).unwrap_or(0);
        assert!((2..=5).contains(&ra), "Retry-After {} in {}", ra, r);
        assert!(r.to_ascii_lowercase().contains("application/problem+json") || r.to_ascii_lowercase().contains("application/json"), "{}", r);
    }
    drop(silent);
    drop(hold);
    drop(queued);
    srv.stop();
}

#[test]
fn the_administration_socket_is_served_outside_the_worker_pool() {
    // fix 1 item 9b: the only worker and the one queue place are held by slow clients; a request on the administration socket is answered
    let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = tcp.local_addr().unwrap();
    let path = std::path::PathBuf::from(format!("/tmp/tfmd-http-admin-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let l = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let srv = Server::start(Arc::new(Echo), vec![Listener::Tcp(tcp), Listener::UnixAdmin(l, path.clone())], Limits { workers: 1, queue: 1, header_timeout: Duration::from_secs(8), ..small() }).unwrap();
    let mut hold = TcpStream::connect(a).unwrap();
    hold.write_all(b"GET / HTTP/1.1\r\nHost: h\r\nX-Part").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let mut queued = TcpStream::connect(a).unwrap();
    queued.write_all(b"GET / HTTP/1.1\r\nHost: h\r\n").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let r = exchange(a, b"GET / HTTP/1.1\r\nHost: h\r\n\r\n");
    assert_eq!(status(&r), 503, "the pool is full: {}", r);
    let mut s = std::os::unix::net::UnixStream::connect(&path).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(b"GET /admin HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n").unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    assert!(status(&out) == 200 && out.contains("\"path\":\"/admin\""), "{}", out);
    drop(hold);
    drop(queued);
    srv.stop();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn queries_and_percent_escapes_decode() {
    assert_eq!(http::percent_decode("a%20b%2Fc").unwrap(), b"a b/c");
    assert!(http::percent_decode("%zz").is_none());
    assert!(http::percent_decode("%4").is_none());
    let q = http::parse_query("a=1&b=x%26y&c=p+q&d&=e");
    assert_eq!(q[0], ("a".to_string(), "1".to_string()));
    assert_eq!(q[1], ("b".to_string(), "x&y".to_string()));
    assert_eq!(q[2], ("c".to_string(), "p q".to_string()));
    assert_eq!(q[3], ("d".to_string(), String::new()));
}
