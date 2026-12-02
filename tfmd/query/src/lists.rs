// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Server objects of the query layer: select lists (ids bound to their file, with an expiry)
//! and materialised results (sorted, grouped or aggregated answers held for paging after the
//! snapshot that made them has gone).
//!
//! List 0 is not here: it belongs to one run or console session (`RunCtx`) and never crosses
//! an API call (query design section 7).

use crate::error::{QResult, QueryError};
use crate::result::ResultSet;
use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A list of ids of one file.
#[derive(Debug, Clone)]
pub struct ListData {
    pub file: String,
    pub ids: Arc<Vec<Vec<u8>>>,
}

struct Entry {
    data: ListData,
    expires: Instant,
}

pub struct Lists {
    ttl: Duration,
    inner: Mutex<HashMap<(String, String), Entry>>,
}

impl Lists {
    /// Lists last `ttl` (the design's default is 24 hours).
    pub fn new(ttl: Duration) -> Lists {
        Lists { ttl, inner: Mutex::new(HashMap::new()) }
    }

    fn purge(m: &mut HashMap<(String, String), Entry>) {
        let now = Instant::now();
        m.retain(|_, e| e.expires > now);
    }

    pub fn put(&self, owner: &str, name: &str, data: ListData) {
        let mut m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Lists::purge(&mut m);
        m.insert((owner.to_string(), name.to_ascii_lowercase()), Entry { data, expires: Instant::now() + self.ttl });
    }

    pub fn get(&self, owner: &str, name: &str) -> Option<ListData> {
        let mut m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Lists::purge(&mut m);
        m.get(&(owner.to_string(), name.to_ascii_lowercase())).map(|e| e.data.clone())
    }

    pub fn drop_list(&self, owner: &str, name: &str) -> bool {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).remove(&(owner.to_string(), name.to_ascii_lowercase())).is_some()
    }

    pub fn names(&self, owner: &str) -> Vec<(String, String, usize)> {
        let mut m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Lists::purge(&mut m);
        let mut v: Vec<(String, String, usize)> = m.iter().filter(|((o, _), _)| o == owner).map(|((_, n), e)| (n.clone(), e.data.file.clone(), e.data.ids.len())).collect();
        v.sort();
        v
    }
}

/// What is held in memory for paging, counted in cells: the held query results of every database and the held tables of every session
/// together (self-configuration 2b names rows 113, 124).  One budget serves the whole server; each holder takes cells before it holds
/// anything and gives them back when it lets go.
#[derive(Debug)]
pub struct HeldBudget {
    cap: AtomicU64,
    cells: AtomicU64,
    results: AtomicU64,
    tables: AtomicU64,
    refused: AtomicU64,
    table_fallbacks: AtomicU64,
}

/// What `GET /system/usage` says of the held results and tables (names row 129).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldUsage {
    pub cells: u64,
    pub cap: u64,
    pub results: u64,
    pub tables: u64,
    pub refused: u64,
    pub table_fallbacks: u64,
}

/// Which holder takes cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    Result,
    Table,
}

impl HeldBudget {
    pub fn new(cap: u64) -> Arc<HeldBudget> {
        Arc::new(HeldBudget { cap: AtomicU64::new(cap), cells: AtomicU64::new(0), results: AtomicU64::new(0), tables: AtomicU64::new(0), refused: AtomicU64::new(0), table_fallbacks: AtomicU64::new(0) })
    }

    pub fn set_cap(&self, cap: u64) {
        self.cap.store(cap, Ordering::SeqCst);
    }

    pub fn cap(&self) -> u64 {
        self.cap.load(Ordering::SeqCst)
    }

    /// Takes `cells` for one more holder of the kind; false (and nothing taken) when they would pass the cap.  A holder of no cells is always
    /// taken.
    pub fn take(&self, holder: Holder, cells: u64) -> bool {
        let mut cur = self.cells.load(Ordering::SeqCst);
        loop {
            if cells > 0 && cur.saturating_add(cells) > self.cap() {
                return false;
            }
            match self.cells.compare_exchange(cur, cur + cells, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => break,
                Err(c) => cur = c,
            }
        }
        match holder {
            Holder::Result => self.results.fetch_add(1, Ordering::SeqCst),
            Holder::Table => self.tables.fetch_add(1, Ordering::SeqCst),
        };
        true
    }

    /// Gives back what a holder of the kind took.
    pub fn give_back(&self, holder: Holder, cells: u64) {
        let _ = self.cells.try_update(Ordering::SeqCst, Ordering::SeqCst, |c| Some(c.saturating_sub(cells)));
        let n = match holder {
            Holder::Result => &self.results,
            Holder::Table => &self.tables,
        };
        let _ = n.try_update(Ordering::SeqCst, Ordering::SeqCst, |c| Some(c.saturating_sub(1)));
    }

    /// Counts a result the budget had no room for (the caller answers busy).
    pub fn note_refused(&self) {
        self.refused.fetch_add(1, Ordering::SeqCst);
    }

    /// Counts a table that did not fit and is paged by keyset instead.
    pub fn note_table_fallback(&self) {
        self.table_fallbacks.fetch_add(1, Ordering::SeqCst);
    }

    pub fn usage(&self) -> HeldUsage {
        HeldUsage {
            cells: self.cells.load(Ordering::SeqCst),
            cap: self.cap(),
            results: self.results.load(Ordering::SeqCst),
            tables: self.tables.load(Ordering::SeqCst),
            refused: self.refused.load(Ordering::SeqCst),
            table_fallbacks: self.table_fallbacks.load(Ordering::SeqCst),
        }
    }
}

struct Held {
    owner: String,
    rs: Arc<ResultSet>,
    expires: Instant,
    cells: usize,
}

/// Answers held for paging.
pub struct Results {
    ttl: Duration,
    budget: Arc<HeldBudget>,
    seq: AtomicU64,
    state: RandomState,
    inner: Mutex<HashMap<String, Held>>,
}

impl Results {
    /// Results of their own budget of `max_cells` (the command line, tests).
    pub fn new(ttl: Duration, max_cells: usize) -> Results {
        Results::with_budget(ttl, HeldBudget::new(max_cells as u64))
    }

    /// Results that draw their cells from the server's one budget.
    pub fn with_budget(ttl: Duration, budget: Arc<HeldBudget>) -> Results {
        Results { ttl, budget, seq: AtomicU64::new(1), state: RandomState::new(), inner: Mutex::new(HashMap::new()) }
    }

    /// The cells all held results (and tables) together may hold, and how long one waits to be fetched.
    pub fn caps(&self) -> (usize, Duration) {
        (self.budget.cap() as usize, self.ttl)
    }

    /// Lets go of what has expired, giving its cells back.
    fn sweep(&self, m: &mut HashMap<String, Held>) {
        let now = Instant::now();
        m.retain(|_, h| {
            let keep = h.expires > now;
            if !keep {
                self.budget.give_back(Holder::Result, h.cells as u64);
            }
            keep
        });
    }

    fn make_id(&self) -> String {
        let mut out = String::new();
        for salt in 0..2u64 {
            let mut h = self.state.build_hasher();
            h.write_u64(self.seq.fetch_add(1, Ordering::Relaxed));
            h.write_u64(salt);
            h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
            out.push_str(&format!("{:016x}", h.finish()));
        }
        out
    }

    /// Holds `rs` for its owner; `server.busy` when the cells would pass the server's budget (the answer is not shortened and not held: the
    /// caller says the server is busy).
    pub fn put(&self, owner: &str, rs: ResultSet) -> QResult<String> {
        let cells = rs.cells();
        let mut m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        self.sweep(&mut m);
        if !self.budget.take(Holder::Result, cells as u64) {
            self.budget.note_refused();
            return Err(QueryError::new(
                "server.busy",
                format!("the held results are full: holding this answer would pass {} cells for the whole server; fetch or let the earlier ones expire, or narrow the query", self.budget.cap()),
            ));
        }
        let id = self.make_id();
        m.insert(id.clone(), Held { owner: owner.to_string(), rs: Arc::new(rs), expires: Instant::now() + self.ttl, cells });
        Ok(id)
    }

    /// The held result of `owner` (another owner's id is as good as unknown).
    pub fn get(&self, owner: &str, id: &str) -> Option<Arc<ResultSet>> {
        let mut m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        self.sweep(&mut m);
        m.get(id).filter(|h| h.owner == owner).map(|h| h.rs.clone())
    }

    /// The held results of `owner`: (id, file it selected from or "", rows, seconds left).
    pub fn list(&self, owner: &str) -> Vec<(String, String, u64, u64)> {
        let mut m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        self.sweep(&mut m);
        let mut v: Vec<(String, String, u64, u64)> =
            m.iter().filter(|(_, h)| h.owner == owner).map(|(id, h)| (id.clone(), h.rs.selected.as_ref().map(|s| s.file.clone()).unwrap_or_default(), h.rs.row_count, h.expires.saturating_duration_since(now).as_secs())).collect();
        v.sort();
        v
    }

    pub fn drop_result(&self, owner: &str, id: &str) -> bool {
        let mut m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if m.get(id).is_some_and(|h| h.owner == owner) {
            if let Some(h) = m.remove(id) {
                self.budget.give_back(Holder::Result, h.cells as u64);
            }
            return true;
        }
        false
    }

    pub fn ttl_secs(&self) -> u64 {
        self.ttl.as_secs()
    }
}

impl Drop for Results {
    /// A database that is closed lets go of what it held.
    fn drop(&mut self) {
        let m = self.inner.get_mut().unwrap_or_else(|e| e.into_inner());
        for h in m.values() {
            self.budget.give_back(Holder::Result, h.cells as u64);
        }
    }
}
