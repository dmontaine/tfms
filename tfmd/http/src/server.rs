// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Listeners, the acceptor threads, the worker pool and the graceful stop.

use crate::wire::{self, Fail};
use crate::{Body, Conn, Handler, Limits, Response, Sink};
use std::io;
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::{UnixListener, UnixStream};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Where the server listens.
pub enum Listener {
    /// The Unix socket and its path (so a stop can wake the acceptor).
    Unix(UnixListener, PathBuf),
    /// The administration socket: its connections are marked `admin` (and nothing else is).
    UnixAdmin(UnixListener, PathBuf),
    Tcp(TcpListener),
}

pub struct Server;

/// The stack of one worker thread: 32 MiB (the default thread has 2 MiB, too little for a program nested to its limit in a debug build).
const WORKER_STACK_BYTES: usize = 32 << 20;

/// A started server. `stop` ends it gracefully.
pub struct Running {
    stop: Arc<AtomicBool>,
    acceptors: Vec<JoinHandle<()>>,
    workers: Vec<JoinHandle<()>>,
    wakers: Vec<Box<dyn Fn() + Send>>,
    streams: Arc<AtomicUsize>,
}

impl Server {
    pub fn start(handler: Arc<dyn Handler>, listeners: Vec<Listener>, limits: Limits) -> io::Result<Running> {
        let stop = Arc::new(AtomicBool::new(false));
        let streams = Arc::new(AtomicUsize::new(0));
        let limits = Arc::new(limits);
        let (tx, rx) = sync_channel::<Box<dyn Conn>>(limits.queue);
        let rx = Arc::new(Mutex::new(rx));
        let mut workers = Vec::new();
        for i in 0..limits.workers {
            let (rx, handler, limits, stop, streams) = (rx.clone(), handler.clone(), limits.clone(), stop.clone(), streams.clone());
            // A worker runs the parsers (the query language, BASIC) on input from outside.  Each holds its own nesting limit
            // (`limits::QUERY_DEPTH`, `limits::BASIC_DEPTH`) and counts it on the way down; the stack is the room those limits are
            // sized for, a debug build included (address space only: pages are used as they are touched).
            workers.push(std::thread::Builder::new().name(format!("http-worker-{}", i)).stack_size(WORKER_STACK_BYTES).spawn(move || worker(rx, handler, limits, stop, streams))?);
        }
        let mut acceptors = Vec::new();
        let mut wakers: Vec<Box<dyn Fn() + Send>> = Vec::new();
        for l in listeners {
            let tx = tx.clone();
            let stop2 = stop.clone();
            let is_admin = matches!(l, Listener::UnixAdmin(..));
            match l {
                Listener::Unix(l, path) | Listener::UnixAdmin(l, path) => {
                    let admin = is_admin;
                    wakers.push(Box::new(move || {
                        let _ = UnixStream::connect(&path);
                    }));
                    acceptors.push(std::thread::Builder::new().name("http-accept-unix".into()).spawn(move || {
                        for c in l.incoming() {
                            if stop2.load(Ordering::SeqCst) {
                                break;
                            }
                            if let Ok(c) = c {
                                if admin {
                                    hand_over(&tx, Box::new(crate::conn::AdminUnix(c)));
                                } else {
                                    hand_over(&tx, Box::new(c));
                                }
                            }
                        }
                    })?);
                }
                Listener::Tcp(l) => {
                    let addr = l.local_addr()?;
                    wakers.push(Box::new(move || {
                        let _ = TcpStream::connect_timeout(&addr, Duration::from_secs(1));
                    }));
                    acceptors.push(std::thread::Builder::new().name("http-accept-tcp".into()).spawn(move || {
                        for c in l.incoming() {
                            if stop2.load(Ordering::SeqCst) {
                                break;
                            }
                            if let Ok(c) = c {
                                hand_over(&tx, Box::new(c));
                            }
                        }
                    })?);
                }
            }
        }
        drop(tx);
        Ok(Running { stop, acceptors, workers, wakers, streams })
    }
}

/// Queues the connection for a worker; with every worker busy and the queue full, answers 503.
fn hand_over(tx: &SyncSender<Box<dyn Conn>>, conn: Box<dyn Conn>) {
    if let Err(TrySendError::Full(mut c)) | Err(TrySendError::Disconnected(mut c)) = tx.try_send(conn) {
        let r = Response::problem(503, "server.busy", "the server is busy; try again shortly");
        if let Body::Bytes(b) = &r.body {
            let _ = c.set_write_timeout(Some(Duration::from_millis(200)));
            let mut out = wire::head_text(503, &[r.headers[0].clone(), ("Retry-After".into(), "1".into())], Some(b.len()), false);
            out.extend_from_slice(b);
            let _ = wire::write_all(c.as_mut(), &out);
        }
        c.shutdown_both();
    }
}

impl Running {
    /// True once a stop has begun.
    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// The flag a signal handler may set to ask for a stop (then the owner calls `stop`).
    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        self.stop.clone()
    }

    /// Stops accepting, lets requests in flight finish, ends idle connections and streams, and
    /// returns when every thread has gone (streams get 5 seconds).
    pub fn stop(self) {
        self.stop.store(true, Ordering::SeqCst);
        for w in &self.wakers {
            w();
        }
        for a in self.acceptors {
            let _ = a.join();
        }
        for w in self.workers {
            let _ = w.join();
        }
        let until = Instant::now() + Duration::from_secs(5);
        while self.streams.load(Ordering::SeqCst) > 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn worker(rx: Arc<Mutex<Receiver<Box<dyn Conn>>>>, handler: Arc<dyn Handler>, limits: Arc<Limits>, stop: Arc<AtomicBool>, streams: Arc<AtomicUsize>) {
    loop {
        let conn = {
            let g = rx.lock().unwrap_or_else(|e| e.into_inner());
            g.recv()
        };
        match conn {
            Ok(c) => {
                if stop.load(Ordering::SeqCst) {
                    c.shutdown_both();
                    continue;
                }
                serve(c, &handler, &limits, &stop, &streams);
            }
            Err(_) => return,
        }
    }
}

/// After a refusal the client may still be sending (a request line or a body larger than the limit): closing at once with
/// that data unread makes the kernel reset the connection, and the client loses the answer.  Read what it sends, for a short
/// time and a bounded amount, until it closes or has read the answer; then the close is clean.
fn linger(conn: &mut dyn Conn) {
    let end = Instant::now() + Duration::from_secs(2);
    let mut left: usize = 8 << 20;
    let mut buf = [0u8; 16 * 1024];
    let _ = conn.set_read_timeout(Some(Duration::from_millis(200)));
    while left > 0 && Instant::now() < end {
        match conn.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => left = left.saturating_sub(n),
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => break,
            Err(_) => break,
        }
    }
}

fn serve(mut conn: Box<dyn Conn>, handler: &Arc<dyn Handler>, lim: &Arc<Limits>, stop: &Arc<AtomicBool>, streams: &Arc<AtomicUsize>) {
    let _ = conn.set_write_timeout(Some(lim.write_timeout));
    let peer = conn.peer_text();
    let chan = wire::Chan { via_unix: conn.is_unix(), peer_uid: conn.peer_uid(), admin: conn.admin_channel() };
    let mut buf: Vec<u8> = Vec::new();
    let mut first = true;
    loop {
        let parsed = match wire::read_request(conn.as_mut(), &mut buf, lim, stop, first, &peer, chan) {
            Ok(p) => p,
            Err(Fail::Silent) => break,
            Err(Fail::Refuse { status, code, detail }) => {
                handler.protocol_error(&peer, status, code);
                let r = Response::problem(status, code, detail);
                if let Body::Bytes(b) = &r.body {
                    let mut out = wire::head_text(status, &r.headers, Some(b.len()), false);
                    out.extend_from_slice(b);
                    let _ = wire::write_all(conn.as_mut(), &out);
                }
                linger(conn.as_mut());
                break;
            }
        };
        first = false;
        let resp = match catch_unwind(AssertUnwindSafe(|| handler.handle(&parsed.req))) {
            Ok(r) => r,
            Err(_) => Response::problem(500, "server.internal", "an internal error occurred"),
        };
        let keep = parsed.keep_alive && !stop.load(Ordering::SeqCst);
        match resp.body {
            Body::Bytes(b) => {
                let head = wire::head_text(resp.status, &resp.headers, Some(b.len()), keep);
                let mut out = head;
                if !parsed.head_only && resp.status != 204 && resp.status != 304 {
                    out.extend_from_slice(&b);
                }
                if wire::write_all(conn.as_mut(), &out).is_err() {
                    break;
                }
            }
            Body::Stream(f) => {
                if streams.load(Ordering::SeqCst) >= lim.max_streams {
                    let r = Response::problem(503, "server.busy", "too many open streams");
                    if let Body::Bytes(b) = &r.body {
                        let mut out = wire::head_text(503, &r.headers, Some(b.len()), false);
                        out.extend_from_slice(b);
                        let _ = wire::write_all(conn.as_mut(), &out);
                    }
                    break;
                }
                let mut headers = resp.headers.clone();
                headers.push(("Cache-Control".into(), "no-store".into()));
                let head = wire::head_text(resp.status, &headers, None, false);
                if wire::write_all(conn.as_mut(), &head).is_err() {
                    break;
                }
                let Ok(clone) = conn.try_clone_conn() else { break };
                let mut sink = Sink { conn: clone, stop: stop.clone() };
                let counter = streams.clone();
                counter.fetch_add(1, Ordering::SeqCst);
                let spawned = std::thread::Builder::new().name("http-stream".into()).spawn(move || {
                    let c2 = counter.clone();
                    let _ = catch_unwind(AssertUnwindSafe(|| f(&mut sink)));
                    sink.conn.shutdown_both();
                    c2.fetch_sub(1, Ordering::SeqCst);
                });
                if spawned.is_err() {
                    streams.fetch_sub(1, Ordering::SeqCst);
                }
                // The stream thread owns the connection from here; this worker is free.
                return;
            }
        }
        if !keep {
            break;
        }
    }
    conn.shutdown_both();
}
