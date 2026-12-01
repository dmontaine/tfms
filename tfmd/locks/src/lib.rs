// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The lock manager. Locks belong to sessions, never to threads or processes. Record locks are
//! shared or update; a file lock is exclusive and excludes other sessions' record locks in that
//! file. Writes are checked mandatorily. Waiters queue first-in first-out, every wait has a
//! timeout, a wait that would close a cycle is refused at once, and a session's locks go when
//! the session ends. A waiting file lock has writer preference: record locks requested on that
//! file after it queue behind it (a session already holding a record lock in the file excepted).
//! Locks live only in memory.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub type SessionId = u64;
pub type FileId = u32;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Target {
    Record(FileId, Vec<u8>),
    File(FileId),
}

/// How a target is held. `Exclusive` is the file lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Shared,
    Update,
    Exclusive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockError {
    /// Refused at once: another session holds a conflicting lock (the holder is named).
    Locked { holder: SessionId },
    /// The wait ran out.
    Timeout,
    /// Waiting would close a cycle of sessions waiting on each other.
    Deadlock,
    /// The session ended while it waited.
    SessionEnded,
    /// The session already has a request waiting.
    Busy,
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LockError::Locked { holder } => write!(f, "locked by session {}", holder),
            LockError::Timeout => f.write_str("lock wait timed out"),
            LockError::Deadlock => f.write_str("deadlock"),
            LockError::SessionEnded => f.write_str("session ended"),
            LockError::Busy => f.write_str("session already waiting for a lock"),
        }
    }
}

impl std::error::Error for LockError {}

/// One lock as the console lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockInfo {
    pub target: Target,
    pub session: SessionId,
    pub mode: Mode,
    /// True for a request still waiting (not yet held).
    pub waiting: bool,
}

/// What a write must give back when it is done: the lock it took implicitly, if any.
#[derive(Debug)]
#[must_use]
pub struct WriteToken {
    session: SessionId,
    target: Target,
    previous: Option<Mode>,
    took: bool,
}

#[derive(Default)]
struct Res {
    holders: HashMap<SessionId, Mode>,
    queue: VecDeque<Waiter>,
}

#[derive(Clone)]
struct Waiter {
    session: SessionId,
    mode: Mode,
    ticket: u64,
}

struct Pending {
    target: Target,
    mode: Mode,
    ticket: u64,
}

#[derive(Default)]
struct State {
    res: HashMap<Target, Res>,
    /// Targets each session holds.
    held: HashMap<SessionId, HashSet<Target>>,
    /// Number of record locks each session holds in each file.
    file_records: HashMap<FileId, HashMap<SessionId, usize>>,
    /// The one request each waiting session has pending.
    waiting: HashMap<SessionId, Pending>,
    next_ticket: u64,
}

pub struct LockManager {
    state: Mutex<State>,
    changed: Condvar,
}

impl Default for LockManager {
    fn default() -> Self {
        LockManager::new()
    }
}

fn compatible(a: Mode, b: Mode) -> bool {
    a == Mode::Shared && b == Mode::Shared
}

impl State {
    /// Sessions other than `s` whose held locks conflict with `s` taking `mode` on `target`.
    fn conflicting_holders(&self, s: SessionId, target: &Target, mode: Mode) -> Vec<SessionId> {
        let mut out: Vec<SessionId> = Vec::new();
        if let Some(r) = self.res.get(target) {
            for (&h, &m) in &r.holders {
                if h != s && !compatible(m, mode) {
                    out.push(h);
                }
            }
        }
        match target {
            Target::Record(f, _) => {
                if let Some(r) = self.res.get(&Target::File(*f)) {
                    for &h in r.holders.keys() {
                        if h != s {
                            out.push(h);
                        }
                    }
                }
            }
            Target::File(f) => {
                if let Some(m) = self.file_records.get(f) {
                    for (&h, &n) in m {
                        if h != s && n > 0 {
                            out.push(h);
                        }
                    }
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Sessions queued ahead of `ticket` on the target (all of them: the queue is strict FIFO).
    fn ahead(&self, target: &Target, ticket: Option<u64>) -> Vec<SessionId> {
        match self.res.get(target) {
            Some(r) => r
                .queue
                .iter()
                .take_while(|w| Some(w.ticket) != ticket)
                .map(|w| w.session)
                .collect(),
            None => Vec::new(),
        }
    }

    /// Writer preference: file locks waiting on the file of a record request, queued before it
    /// (`ticket` None is a request not yet queued, behind all of them). A session that already
    /// holds a record lock in the file, and an upgrade, are not held back: they must be able to
    /// finish, or the file lock they hold up could never be granted.
    fn file_waiters_ahead(&self, s: SessionId, target: &Target, ticket: Option<u64>, upgrade: bool) -> Vec<SessionId> {
        let Target::Record(f, _) = target else { return Vec::new() };
        if upgrade || self.file_records.get(f).is_some_and(|m| m.contains_key(&s)) {
            return Vec::new();
        }
        match self.res.get(&Target::File(*f)) {
            Some(r) => r
                .queue
                .iter()
                .filter(|w| w.session != s && ticket.is_none_or(|t| w.ticket < t))
                .map(|w| w.session)
                .collect(),
            None => Vec::new(),
        }
    }

    /// Everything `s` would wait for on this request.
    fn blockers(&self, s: SessionId, target: &Target, mode: Mode, ticket: Option<u64>, upgrade: bool) -> Vec<SessionId> {
        let mut v = self.conflicting_holders(s, target, mode);
        v.extend(self.file_waiters_ahead(s, target, ticket, upgrade));
        if !upgrade {
            v.extend(self.ahead(target, ticket).into_iter().filter(|&x| x != s));
        }
        v.sort_unstable();
        v.dedup();
        v
    }

    /// True if, starting from the sessions in `start`, following what each waiting session waits
    /// for reaches `s`.
    fn reaches(&self, s: SessionId, start: &[SessionId]) -> bool {
        let mut seen: HashSet<SessionId> = HashSet::new();
        let mut stack: Vec<SessionId> = start.to_vec();
        while let Some(x) = stack.pop() {
            if x == s {
                return true;
            }
            if !seen.insert(x) {
                continue;
            }
            if let Some(p) = self.waiting.get(&x) {
                let upgrade = self.res.get(&p.target).is_some_and(|r| r.holders.contains_key(&x));
                stack.extend(self.blockers(x, &p.target, p.mode, Some(p.ticket), upgrade));
            }
        }
        false
    }

    fn grant(&mut self, s: SessionId, target: &Target, mode: Mode) {
        let r = self.res.entry(target.clone()).or_default();
        let had = r.holders.insert(s, mode).is_some();
        if !had {
            self.held.entry(s).or_default().insert(target.clone());
            if let Target::Record(f, _) = target {
                *self.file_records.entry(*f).or_default().entry(s).or_insert(0) += 1;
            }
        }
    }

    fn drop_lock(&mut self, s: SessionId, target: &Target) -> bool {
        let mut removed = false;
        if let Some(r) = self.res.get_mut(target) {
            removed = r.holders.remove(&s).is_some();
            if r.holders.is_empty() && r.queue.is_empty() {
                self.res.remove(target);
            }
        }
        if removed {
            if let Some(h) = self.held.get_mut(&s) {
                h.remove(target);
                if h.is_empty() {
                    self.held.remove(&s);
                }
            }
            if let Target::Record(f, _) = target {
                if let Some(m) = self.file_records.get_mut(f) {
                    if let Some(n) = m.get_mut(&s) {
                        *n -= 1;
                        if *n == 0 {
                            m.remove(&s);
                        }
                    }
                    if m.is_empty() {
                        self.file_records.remove(f);
                    }
                }
            }
        }
        removed
    }

    fn remove_waiter(&mut self, s: SessionId, target: &Target) {
        if let Some(r) = self.res.get_mut(target) {
            r.queue.retain(|w| w.session != s);
            if r.holders.is_empty() && r.queue.is_empty() {
                self.res.remove(target);
            }
        }
        self.waiting.remove(&s);
    }
}

impl LockManager {
    pub fn new() -> LockManager {
        LockManager { state: Mutex::new(State::default()), changed: Condvar::new() }
    }

    fn st(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Takes a lock, waiting up to `timeout` (`Duration::ZERO` never waits). A session that
    /// already holds the target at `mode` or stronger keeps it; a shared holder asking for
    /// update is upgraded when nobody else holds it, else waits.
    pub fn acquire(&self, s: SessionId, target: Target, mode: Mode, timeout: Duration) -> Result<(), LockError> {
        let mode = match (&target, mode) {
            (Target::File(_), _) => Mode::Exclusive,
            (Target::Record(..), Mode::Exclusive) => Mode::Update,
            (_, m) => m,
        };
        let deadline = Instant::now() + timeout;
        let mut g = self.st();
        if g.waiting.contains_key(&s) {
            return Err(LockError::Busy);
        }
        let current = g.res.get(&target).and_then(|r| r.holders.get(&s).copied());
        if let Some(c) = current {
            if c == Mode::Exclusive || c == Mode::Update || mode == Mode::Shared {
                return Ok(());
            }
        }
        let upgrade = current.is_some();
        let blockers = g.blockers(s, &target, mode, None, upgrade);
        if blockers.is_empty() {
            g.grant(s, &target, mode);
            return Ok(());
        }
        if timeout.is_zero() {
            return Err(LockError::Locked { holder: blockers[0] });
        }
        if g.reaches(s, &blockers) {
            return Err(LockError::Deadlock);
        }
        let ticket = g.next_ticket;
        g.next_ticket += 1;
        let w = Waiter { session: s, mode, ticket };
        {
            let r = g.res.entry(target.clone()).or_default();
            if upgrade {
                r.queue.push_front(w);
            } else {
                r.queue.push_back(w);
            }
        }
        g.waiting.insert(s, Pending { target: target.clone(), mode, ticket });
        loop {
            let now = Instant::now();
            if now >= deadline {
                g.remove_waiter(s, &target);
                drop(g);
                self.changed.notify_all();
                return Err(LockError::Timeout);
            }
            let (ng, _) = self.changed.wait_timeout(g, deadline - now).unwrap_or_else(|e| e.into_inner());
            g = ng;
            if !g.waiting.get(&s).is_some_and(|p| p.ticket == ticket) {
                return Err(LockError::SessionEnded);
            }
            let first = g.res.get(&target).and_then(|r| r.queue.front()).is_some_and(|w| w.ticket == ticket);
            if first
                && g.conflicting_holders(s, &target, mode).is_empty()
                && g.file_waiters_ahead(s, &target, Some(ticket), upgrade).is_empty()
            {
                if let Some(r) = g.res.get_mut(&target) {
                    r.queue.pop_front();
                }
                g.waiting.remove(&s);
                g.grant(s, &target, mode);
                drop(g);
                self.changed.notify_all();
                return Ok(());
            }
        }
    }

    pub fn lock_record(&self, s: SessionId, file: FileId, id: &[u8], mode: Mode, timeout: Duration) -> Result<(), LockError> {
        self.acquire(s, Target::Record(file, id.to_vec()), mode, timeout)
    }

    pub fn lock_file(&self, s: SessionId, file: FileId, timeout: Duration) -> Result<(), LockError> {
        self.acquire(s, Target::File(file), Mode::Exclusive, timeout)
    }

    /// Releases one lock; true if the session held it.
    pub fn release(&self, s: SessionId, target: &Target) -> bool {
        let r = self.st().drop_lock(s, target);
        if r {
            self.changed.notify_all();
        }
        r
    }

    /// Releases everything the session holds and cancels its wait; waiting calls return
    /// `SessionEnded`.
    pub fn end_session(&self, s: SessionId) {
        let mut g = self.st();
        if let Some(p) = g.waiting.get(&s) {
            let t = p.target.clone();
            g.remove_waiter(s, &t);
        }
        let targets: Vec<Target> = g.held.get(&s).map(|h| h.iter().cloned().collect()).unwrap_or_default();
        for t in targets {
            g.drop_lock(s, &t);
        }
        drop(g);
        self.changed.notify_all();
    }

    /// The mode in which `s` holds the target, if it does.
    pub fn held_mode(&self, s: SessionId, target: &Target) -> Option<Mode> {
        self.st().res.get(target).and_then(|r| r.holders.get(&s).copied())
    }

    pub fn held_by(&self, s: SessionId) -> Vec<(Target, Mode)> {
        let g = self.st();
        g.held
            .get(&s)
            .map(|h| h.iter().filter_map(|t| g.res.get(t).and_then(|r| r.holders.get(&s)).map(|m| (t.clone(), *m))).collect())
            .unwrap_or_default()
    }

    /// Mandatory check for a WRITE or DELETE of one record: allowed when the session holds the
    /// update lock (or the file lock), or when nobody else holds any lock that conflicts, in
    /// which case the update lock is taken implicitly and the token must be given to `finish_write`.
    pub fn begin_write(&self, s: SessionId, file: FileId, id: &[u8]) -> Result<WriteToken, LockError> {
        self.begin_write_wait(s, file, id, Duration::ZERO)
    }

    /// As `begin_write`, but when another session holds a conflicting lock it waits up to `wait`
    /// (queued, deadlock-checked, as `acquire` does) for it to go: `Timeout` when it does not,
    /// `Deadlock` when waiting would close a cycle.  `Duration::ZERO` refuses at once (`Locked`).
    pub fn begin_write_wait(&self, s: SessionId, file: FileId, id: &[u8], wait: Duration) -> Result<WriteToken, LockError> {
        match self.try_begin_write(s, file, id) {
            Err(LockError::Locked { .. }) if !wait.is_zero() => {}
            other => return other,
        }
        let target = Target::Record(file, id.to_vec());
        let previous = self.held_mode(s, &target);
        self.acquire(s, target.clone(), Mode::Update, wait)?;
        Ok(WriteToken { session: s, target, previous, took: true })
    }

    fn try_begin_write(&self, s: SessionId, file: FileId, id: &[u8]) -> Result<WriteToken, LockError> {
        let target = Target::Record(file, id.to_vec());
        let mut g = self.st();
        if g.res.get(&Target::File(file)).is_some_and(|r| r.holders.get(&s) == Some(&Mode::Exclusive)) {
            return Ok(WriteToken { session: s, target, previous: None, took: false });
        }
        let previous = g.res.get(&target).and_then(|r| r.holders.get(&s).copied());
        if previous == Some(Mode::Update) {
            return Ok(WriteToken { session: s, target, previous, took: false });
        }
        let blockers = g.conflicting_holders(s, &target, Mode::Update);
        if let Some(&h) = blockers.first() {
            return Err(LockError::Locked { holder: h });
        }
        g.grant(s, &target, Mode::Update);
        Ok(WriteToken { session: s, target, previous, took: true })
    }

    /// Gives back what `begin_write` took: a lock taken from nothing is released, a shared lock
    /// upgraded for the write goes back to shared.
    pub fn finish_write(&self, t: WriteToken) {
        if !t.took {
            return;
        }
        match t.previous {
            None => {
                self.release(t.session, &t.target);
            }
            Some(m) => {
                let mut g = self.st();
                g.grant(t.session, &t.target, m);
                drop(g);
                self.changed.notify_all();
            }
        }
    }

    /// Every lock and every waiting request, for the console.
    pub fn list(&self) -> Vec<LockInfo> {
        let g = self.st();
        let mut v = Vec::new();
        for (t, r) in &g.res {
            for (&s, &m) in &r.holders {
                v.push(LockInfo { target: t.clone(), session: s, mode: m, waiting: false });
            }
            for w in &r.queue {
                v.push(LockInfo { target: t.clone(), session: w.session, mode: w.mode, waiting: true });
            }
        }
        v.sort_by(|a, b| (a.session, a.waiting).cmp(&(b.session, b.waiting)));
        v
    }
}
