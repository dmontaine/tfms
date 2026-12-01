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

struct Held {
    owner: String,
    rs: Arc<ResultSet>,
    expires: Instant,
    cells: usize,
}

/// Answers held for paging.
pub struct Results {
    ttl: Duration,
    max_cells: usize,
    seq: AtomicU64,
    state: RandomState,
    inner: Mutex<HashMap<String, Held>>,
}

impl Results {
    pub fn new(ttl: Duration, max_cells: usize) -> Results {
        Results { ttl, max_cells, seq: AtomicU64::new(1), state: RandomState::new(), inner: Mutex::new(HashMap::new()) }
    }

    /// The cells all held results together may hold, and how long one waits to be fetched.
    pub fn caps(&self) -> (usize, Duration) {
        (self.max_cells, self.ttl)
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

    /// Holds `rs` for its owner; an error when holding it would pass the memory bound.
    pub fn put(&self, owner: &str, rs: ResultSet) -> QResult<String> {
        let cells = rs.cells();
        let mut m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        m.retain(|_, h| h.expires > now);
        let held: usize = m.values().map(|h| h.cells).sum();
        if held + cells > self.max_cells {
            return Err(QueryError::new("query.limit", format!("held results would pass {} cells: fetch or let the earlier ones expire, or narrow the query", self.max_cells)));
        }
        let id = self.make_id();
        m.insert(id.clone(), Held { owner: owner.to_string(), rs: Arc::new(rs), expires: now + self.ttl, cells });
        Ok(id)
    }

    /// The held result of `owner` (another owner's id is as good as unknown).
    pub fn get(&self, owner: &str, id: &str) -> Option<Arc<ResultSet>> {
        let mut m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        m.retain(|_, h| h.expires > now);
        m.get(id).filter(|h| h.owner == owner).map(|h| h.rs.clone())
    }

    /// The held results of `owner`: (id, file it selected from or "", rows, seconds left).
    pub fn list(&self, owner: &str) -> Vec<(String, String, u64, u64)> {
        let mut m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        m.retain(|_, h| h.expires > now);
        let mut v: Vec<(String, String, u64, u64)> =
            m.iter().filter(|(_, h)| h.owner == owner).map(|(id, h)| (id.clone(), h.rs.selected.as_ref().map(|s| s.file.clone()).unwrap_or_default(), h.rs.row_count, h.expires.saturating_duration_since(now).as_secs())).collect();
        v.sort();
        v
    }

    pub fn drop_result(&self, owner: &str, id: &str) -> bool {
        let mut m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if m.get(id).is_some_and(|h| h.owner == owner) {
            m.remove(id);
            return true;
        }
        false
    }

    pub fn ttl_secs(&self) -> u64 {
        self.ttl.as_secs()
    }
}
