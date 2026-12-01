// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The in-memory backend, for tests and for code above the store that needs no disk.

use crate::{Batch, Direction, Error, Keyspace, Op, Pair, Reader, Result, Snapshot, Store};
use std::collections::BTreeMap;
use std::ops::Bound;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

type Map = BTreeMap<(Keyspace, Vec<u8>), Vec<u8>>;

pub struct MemStore {
    data: RwLock<Arc<Map>>,
    limit_ms: AtomicU64,
}

impl Default for MemStore {
    fn default() -> Self {
        MemStore {
            data: RwLock::new(Arc::new(Map::new())),
            limit_ms: AtomicU64::new(crate::DEFAULT_SNAPSHOT_LIMIT.as_millis() as u64),
        }
    }
}

impl MemStore {
    pub fn new() -> MemStore {
        MemStore::default()
    }
}

/// A frozen map and the moment after which reading it is refused.
struct MemSnapshot {
    map: Arc<Map>,
    started: Instant,
    limit: Duration,
}

impl MemSnapshot {
    fn live(&self) -> Result<&Map> {
        if self.started.elapsed() > self.limit {
            return Err(Error::SnapshotExpired);
        }
        Ok(&self.map)
    }
}

fn range_of(
    m: &Map,
    ks: Keyspace,
    from: Option<&[u8]>,
    to: Option<&[u8]>,
    dir: Direction,
    limit: Option<usize>,
) -> Vec<Pair> {
    let lo = Bound::Included((ks, from.map(|f| f.to_vec()).unwrap_or_default()));
    let hi = match to {
        Some(t) => Bound::Excluded((ks, t.to_vec())),
        None if ks < Keyspace::MAX => Bound::Excluded((ks + 1, Vec::new())),
        None => Bound::Unbounded,
    };
    if let (Bound::Included(a), Bound::Excluded(b)) = (&lo, &hi) {
        if a >= b {
            return Vec::new();
        }
    }
    let it = m.range((lo, hi)).filter(|((k, _), _)| *k == ks).map(|((_, k), v)| (k.clone(), v.clone()));
    let n = limit.unwrap_or(usize::MAX);
    match dir {
        Direction::Forward => it.take(n).collect(),
        Direction::Reverse => {
            let mut v: Vec<Pair> = it.collect();
            v.reverse();
            v.truncate(n);
            v
        }
    }
}

impl Reader for MemSnapshot {
    fn get(&self, ks: Keyspace, key: &[u8]) -> Result<Option<Vec<u8>>> {
        Ok(self.live()?.get(&(ks, key.to_vec())).cloned())
    }
    fn range(&self, ks: Keyspace, from: Option<&[u8]>, to: Option<&[u8]>, dir: Direction, limit: Option<usize>) -> Result<Vec<Pair>> {
        Ok(range_of(self.live()?, ks, from, to, dir, limit))
    }
}

impl Snapshot for MemSnapshot {}

impl MemStore {
    fn current(&self) -> Arc<Map> {
        self.data.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The latest state as a view that never expires (a read of the store itself).
    fn latest(&self) -> MemSnapshot {
        MemSnapshot { map: self.current(), started: Instant::now(), limit: Duration::MAX }
    }
}

impl Reader for MemStore {
    fn get(&self, ks: Keyspace, key: &[u8]) -> Result<Option<Vec<u8>>> {
        self.latest().get(ks, key)
    }
    fn range(&self, ks: Keyspace, from: Option<&[u8]>, to: Option<&[u8]>, dir: Direction, limit: Option<usize>) -> Result<Vec<Pair>> {
        self.latest().range(ks, from, to, dir, limit)
    }
}

impl Store for MemStore {
    fn batch(&self, batch: Batch) -> Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        let mut g = self.data.write().unwrap_or_else(|e| e.into_inner());
        // Build the new map aside and swap it in: readers holding the old Arc never see half.
        let mut next: Map = (**g).clone();
        for op in batch.ops {
            match op {
                Op::Put { ks, key, value } => {
                    next.insert((ks, key), value);
                }
                Op::Delete { ks, key } => {
                    next.remove(&(ks, key));
                }
            }
        }
        *g = Arc::new(next);
        Ok(())
    }

    fn snapshot(&self) -> Result<Box<dyn Snapshot>> {
        let limit = Duration::from_millis(self.limit_ms.load(Ordering::Relaxed));
        Ok(Box::new(MemSnapshot { map: self.current(), started: Instant::now(), limit }))
    }

    fn set_snapshot_limit(&self, d: Duration) {
        self.limit_ms.store(d.as_millis().min(u128::from(u64::MAX)) as u64, Ordering::Relaxed);
    }
}
