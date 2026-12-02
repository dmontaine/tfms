// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Two bounds the server keeps on what it holds in memory (self-configuration stage 2b): the allowance of request bodies over
//! 1 MiB (`BodyAllowance`) and the count of open streams (`StreamGate`).  Both are shared: the server draws from them, and the API
//! reads them (for `GET /system/usage`) and sets them (from the settings and the machine).

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Default, Debug)]
struct BodyState {
    in_use: u64,
    counted: u64,
    waiting: u64,
    peak: u64,
}

/// The bytes of request bodies over `limits::BODY_COUNTED_FROM` that may be in memory at once.  A request draws its length before its
/// body is read; when the allowance has not enough it waits (reading nothing) up to the wait, then is refused.  With no counted body in
/// memory one is always admitted, whatever its size.
#[derive(Debug)]
pub struct BodyAllowance {
    allowance: AtomicU64,
    wait_ms: AtomicU64,
    refused: AtomicU64,
    state: Mutex<BodyState>,
    cv: Condvar,
}

/// What `GET /system/usage` says of the bodies (names row 123).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BodyUsage {
    pub in_use_bytes: u64,
    pub allowance_bytes: u64,
    pub counted: u64,
    pub waiting: u64,
    pub refused: u64,
    pub peak_in_use_bytes: u64,
}

impl BodyAllowance {
    /// An allowance of `bytes`; the wait is `limits::BODY_WAIT_SECS`.
    pub fn new(bytes: u64) -> Arc<BodyAllowance> {
        Arc::new(BodyAllowance {
            allowance: AtomicU64::new(bytes),
            wait_ms: AtomicU64::new(limits::BODY_WAIT_SECS * 1000),
            refused: AtomicU64::new(0),
            state: Mutex::new(BodyState::default()),
            cv: Condvar::new(),
        })
    }

    /// An allowance nothing ever waits for (a library's default: only the server sets a real one).
    pub fn unlimited() -> Arc<BodyAllowance> {
        BodyAllowance::new(u64::MAX / 4)
    }

    pub fn set_allowance(&self, bytes: u64) {
        self.allowance.store(bytes, Ordering::SeqCst);
        // a larger allowance may let a waiter in
        self.cv.notify_all();
    }

    pub fn allowance(&self) -> u64 {
        self.allowance.load(Ordering::SeqCst)
    }

    /// How long a counted body waits for room (the tests shorten it).
    pub fn set_wait(&self, wait: Duration) {
        self.wait_ms.store(wait.as_millis() as u64, Ordering::SeqCst);
    }

    pub fn wait(&self) -> Duration {
        Duration::from_millis(self.wait_ms.load(Ordering::SeqCst))
    }

    pub fn usage(&self) -> BodyUsage {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        BodyUsage { in_use_bytes: s.in_use, allowance_bytes: self.allowance(), counted: s.counted, waiting: s.waiting, refused: self.refused.load(Ordering::SeqCst), peak_in_use_bytes: s.peak }
    }

    /// A guard that holds nothing yet, for the request about to be read.
    pub fn guard(self: &Arc<BodyAllowance>) -> BodyGuard {
        BodyGuard { pool: self.clone(), drawn: 0 }
    }
}

/// What a request has drawn from the allowance; it is given back when this drops (the answer sent, or the connection gone).
#[derive(Debug)]
pub struct BodyGuard {
    pool: Arc<BodyAllowance>,
    drawn: u64,
}

impl BodyGuard {
    /// Bytes drawn so far.
    pub fn drawn(&self) -> u64 {
        self.drawn
    }

    /// Draws `n` more bytes.  Admitted when they fit, or when this request is the only one that holds any (so a pinned allowance under the
    /// body limit never refuses a lone upload).  Otherwise waits up to the allowance's wait (looking at `stop` ten times a second): false
    /// when it ran out, and nothing was drawn.
    pub fn draw(&mut self, n: u64, stop: &AtomicBool) -> bool {
        if n == 0 {
            return true;
        }
        let pool = self.pool.clone();
        let deadline = Instant::now() + pool.wait();
        let mut s = pool.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut waited = false;
        loop {
            if s.in_use.saturating_add(n) <= pool.allowance() || s.in_use == self.drawn {
                if self.drawn == 0 {
                    s.counted += 1;
                }
                s.in_use += n;
                self.drawn += n;
                s.peak = s.peak.max(s.in_use);
                if waited {
                    s.waiting -= 1;
                }
                return true;
            }
            if !waited {
                s.waiting += 1;
                waited = true;
            }
            let now = Instant::now();
            if now >= deadline || stop.load(Ordering::SeqCst) {
                s.waiting -= 1;
                drop(s);
                pool.refused.fetch_add(1, Ordering::SeqCst);
                return false;
            }
            let slice = (deadline - now).min(Duration::from_millis(100));
            s = pool.cv.wait_timeout(s, slice).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

impl Drop for BodyGuard {
    fn drop(&mut self) {
        if self.drawn == 0 {
            return;
        }
        let mut s = self.pool.state.lock().unwrap_or_else(|e| e.into_inner());
        s.in_use = s.in_use.saturating_sub(self.drawn);
        s.counted = s.counted.saturating_sub(1);
        drop(s);
        self.pool.cv.notify_all();
    }
}

/// The streams open now (the events route, the live change feed, the exports): each has a thread of its own, so they are counted and
/// bounded.  The API asks `full` before a route that answers a stream does any work (names row 130).
#[derive(Debug)]
pub struct StreamGate {
    open: AtomicUsize,
    max: AtomicUsize,
    refused: AtomicU64,
    peak: AtomicUsize,
}

/// What `GET /system/usage` says of the streams (names row 131).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamUsage {
    pub open: usize,
    pub max: usize,
    pub refused: u64,
    pub peak_open: usize,
}

impl StreamGate {
    pub fn new(max: usize) -> Arc<StreamGate> {
        Arc::new(StreamGate { open: AtomicUsize::new(0), max: AtomicUsize::new(max), refused: AtomicU64::new(0), peak: AtomicUsize::new(0) })
    }

    pub fn set_max(&self, max: usize) {
        self.max.store(max, Ordering::SeqCst);
    }

    pub fn open(&self) -> usize {
        self.open.load(Ordering::SeqCst)
    }

    /// True when the streams open are at the bound.
    pub fn full(&self) -> bool {
        self.open() >= self.max.load(Ordering::SeqCst)
    }

    /// Counts one refusal (the caller answers 503).
    pub fn note_refused(&self) {
        self.refused.fetch_add(1, Ordering::SeqCst);
    }

    /// Takes a place for a stream about to start; false when none is left (and the refusal is counted).
    pub(crate) fn try_open(&self) -> bool {
        let max = self.max.load(Ordering::SeqCst);
        let mut cur = self.open.load(Ordering::SeqCst);
        loop {
            if cur >= max {
                self.note_refused();
                return false;
            }
            match self.open.compare_exchange(cur, cur + 1, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => {
                    self.peak.fetch_max(cur + 1, Ordering::SeqCst);
                    return true;
                }
                Err(c) => cur = c,
            }
        }
    }

    pub(crate) fn close(&self) {
        self.open.fetch_sub(1, Ordering::SeqCst);
    }

    pub fn usage(&self) -> StreamUsage {
        StreamUsage { open: self.open(), max: self.max.load(Ordering::SeqCst), refused: self.refused.load(Ordering::SeqCst), peak_open: self.peak.load(Ordering::SeqCst) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draw_that_fits_is_counted_and_given_back_and_a_lone_one_is_always_admitted() {
        let a = BodyAllowance::new(10);
        a.set_wait(Duration::from_millis(100));
        let stop = AtomicBool::new(false);
        let mut g1 = a.guard();
        assert!(g1.draw(6, &stop));
        let mut g2 = a.guard();
        // 6 + 6 passes 10 and g1 holds some: g2 waits its 100 ms and is refused
        let t = Instant::now();
        assert!(!g2.draw(6, &stop));
        assert!(t.elapsed() >= Duration::from_millis(90));
        assert_eq!(a.usage().refused, 1);
        assert_eq!((a.usage().in_use_bytes, a.usage().counted, a.usage().waiting), (6, 1, 0));
        drop(g1);
        // alone: admitted although 50 passes the allowance of 10
        assert!(g2.draw(50, &stop));
        assert_eq!((a.usage().in_use_bytes, a.usage().peak_in_use_bytes), (50, 50));
        // and it may grow in steps while it is alone
        assert!(g2.draw(50, &stop));
        drop(g2);
        let u = a.usage();
        assert_eq!((u.in_use_bytes, u.counted, u.waiting), (0, 0, 0));
    }

    #[test]
    fn a_waiter_goes_in_when_room_is_given_back() {
        let a = BodyAllowance::new(10);
        a.set_wait(Duration::from_secs(5));
        let stop = Arc::new(AtomicBool::new(false));
        let mut g1 = a.guard();
        assert!(g1.draw(8, &stop));
        let (a2, stop2) = (a.clone(), stop.clone());
        let t = std::thread::spawn(move || {
            let mut g = a2.guard();
            let ok = g.draw(8, &stop2);
            (ok, g.drawn())
        });
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(a.usage().waiting, 1);
        drop(g1);
        assert_eq!(t.join().unwrap(), (true, 8));
        assert_eq!(a.usage().refused, 0);
    }

    #[test]
    fn streams_are_counted_and_refused_at_the_bound() {
        let g = StreamGate::new(2);
        assert!(!g.full());
        assert!(g.try_open() && g.try_open());
        assert!(g.full() && !g.try_open());
        g.close();
        assert!(!g.full());
        let u = g.usage();
        assert_eq!((u.open, u.max, u.refused, u.peak_open), (1, 2, 1, 2));
    }
}
