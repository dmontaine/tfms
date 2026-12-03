// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Evaluating paths, conditions and aggregates against records: one snapshot, a per-query
//! cache of related records, and the truth tables of the design (ANY by default, EVERY needs a
//! value and is false on an empty set, NO when none does, missing and invalid never satisfy a
//! comparison).

use crate::ast::*;
use crate::error::{QResult, QueryError};
use crate::resolve::*;
use crate::Host;
use catalog::model::Shape;
use catalog::rules::{referable_values, Lookup, ReaderLookup};
use catalog::value::{self, FieldType, Num};
use catalog::{rec, FileMeta, State};
use std::cell::{Cell as StdCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;
use store::Direction;
use text::Decimal;

/// What a record shows for one expression: a cell, nested as the data is.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Null,
    Text(String),
    List(Vec<Cell>),
}

impl Cell {
    /// Every text in the cell, flattened.
    pub fn flat(&self, out: &mut Vec<String>) {
        match self {
            Cell::Null => {}
            Cell::Text(s) => out.push(s.clone()),
            Cell::List(v) => v.iter().for_each(|c| c.flat(out)),
        }
    }
    pub fn cells(&self) -> usize {
        match self {
            Cell::List(v) => 1 + v.iter().map(|c| c.cells()).sum::<usize>(),
            _ => 1,
        }
    }
}

/// One value of a path, classified by the field's type.
#[derive(Debug, Clone)]
pub enum Leaf {
    Val(String, Vec<u8>),
    Invalid(String),
    Missing,
}

#[derive(Debug, Clone, Default)]
pub struct EvalOpt {
    /// Only this value (0-based) of the fields of the base record that are in the group (or
    /// are the field at `pos` when it is in no group).
    pub vi: Option<VPin>,
    /// Only the i-th target of the first hop when it is the exploded relationship.
    pub pin: Option<(HopKey, usize)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VPin {
    pub group: Option<String>,
    pub pos: u32,
    pub i: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HopKey {
    pub rev: bool,
    pub file: String,
    pub field: u32,
}

pub fn hop_key(h: &Hop) -> HopKey {
    match h {
        Hop::Fwd { from, field, .. } => HopKey { rev: false, file: from.clone(), field: field.id },
        Hop::Rev { file, field, .. } => HopKey { rev: true, file: file.clone(), field: field.id },
        // (a same-key hop is one-to-one: nothing is ever exploded or pinned through it)
        Hop::SameKey { from, name, .. } => HopKey { rev: false, file: format!("{}>{}", from, name), field: u32::MAX },
    }
}

pub struct Target {
    pub meta: Rc<FileMeta>,
    pub id: Vec<u8>,
    pub data: Rc<Vec<u8>>,
}

pub enum TM {
    T(Target),
    Missing,
}

#[derive(Debug, Clone)]
pub struct Limits {
    pub max_seconds: u64,
    pub max_scanned: u64,
    pub max_cells: usize,
    pub probe_cap: usize,
    /// A scan of a file of more than this many records is a large query: it takes a heavy slot (names row 133).
    pub large_records: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { max_seconds: limits::QUERY_SECONDS, max_scanned: limits::QUERY_SCANNED, max_cells: limits::QUERY_CELLS, probe_cap: limits::QUERY_PROBE, large_records: limits::QUERY_LARGE_RECORDS }
    }
}

type KeyMap = HashMap<Vec<u8>, Vec<Vec<u8>>>;

/// After this many single-record reads of one file, the file is read whole once.
const PRELOAD_AFTER: u32 = 3000;
const MAX_PRELOAD_RECORDS: usize = 4_000_000;
const MAX_PRELOAD_BYTES: usize = 1_500_000_000;

enum Preload {
    Loaded(HashMap<Vec<u8>, Rc<Vec<u8>>>),
    /// Too big to hold: single reads go on.
    TooBig,
}

pub struct Run<'a> {
    pub r: &'a dyn store::Rd,
    pub st: &'a State,
    pub host: &'a dyn Host,
    pub limits: Limits,
    pub started: Instant,
    pub scanned: StdCell<u64>,
    cache: RefCell<HashMap<(u32, Vec<u8>), Option<Rc<Vec<u8>>>>>,
    keymaps: RefCell<HashMap<(String, u32, bool, bool), Rc<KeyMap>>>,
    preload: RefCell<HashMap<u32, Preload>>,
    misses: RefCell<HashMap<u32, u32>>,
    idmemo: RefCell<HashMap<(u32, u32, Vec<u8>), Rc<Vec<Vec<u8>>>>>,
    pub audited: RefCell<std::collections::BTreeSet<(String, Vec<u8>)>>,
    pub use_indexes: bool,
    pub metas: RefCell<HashMap<String, Rc<FileMeta>>>,
    pub index_used: RefCell<Vec<String>>,
    /// The value of each virtual computed field already evaluated in this query, by file, field
    /// and record id: a filter, a sort and a column that read it share one evaluation.
    computed: RefCell<HashMap<(String, u32, Vec<u8>), Vec<u8>>>,
    /// How many evaluations of computed fields this query has run (a test reads it).
    pub computed_runs: StdCell<u64>,
}

/// Values kept per query; past this the cache starts over (a bound on memory, not on correctness).
const MAX_COMPUTED_CACHE: usize = 500_000;

pub fn limit_err(m: String) -> QueryError {
    QueryError::new("query.limit", format!("{}: the query was stopped rather than return a shortened answer", m))
}

impl<'a> Run<'a> {
    pub fn new(r: &'a dyn store::Rd, st: &'a State, host: &'a dyn Host, limits: Limits, use_indexes: bool) -> Run<'a> {
        Run {
            r,
            st,
            host,
            limits,
            started: Instant::now(),
            scanned: StdCell::new(0),
            cache: RefCell::new(HashMap::new()),
            keymaps: RefCell::new(HashMap::new()),
            preload: RefCell::new(HashMap::new()),
            misses: RefCell::new(HashMap::new()),
            idmemo: RefCell::new(HashMap::new()),
            audited: RefCell::new(Default::default()),
            use_indexes,
            metas: RefCell::new(HashMap::new()),
            index_used: RefCell::new(Vec::new()),
            computed: RefCell::new(HashMap::new()),
            computed_runs: StdCell::new(0),
        }
    }

    pub fn meta(&self, name: &str) -> Option<Rc<FileMeta>> {
        let mut m = self.metas.borrow_mut();
        if let Some(x) = m.get(name) {
            return Some(x.clone());
        }
        let f = self.st.files.get(name)?.clone();
        let rc = Rc::new(f);
        m.insert(name.to_string(), rc.clone());
        Some(rc)
    }

    /// Checks the limits; called once per record examined.
    pub fn tick(&self) -> QResult<()> {
        let n = self.scanned.get() + 1;
        self.scanned.set(n);
        if n > self.limits.max_scanned {
            return Err(limit_err(format!("more than {} records were examined", self.limits.max_scanned)));
        }
        if n % 1024 == 0 && self.started.elapsed().as_secs() >= self.limits.max_seconds {
            return Err(limit_err(format!("the time limit of {} seconds passed", self.limits.max_seconds)));
        }
        Ok(())
    }

    /// The record as the caller may see it (encrypted fields decrypted or masked).
    pub fn present(&self, meta: &FileMeta, id: &[u8], stored: Vec<u8>) -> Rc<Vec<u8>> {
        if meta.row.encrypted.is_empty() {
            return Rc::new(stored);
        }
        Rc::new(self.host.present(&meta.row.name, meta.row.ks, id, &stored, &meta.row.encrypted))
    }

    pub fn fetch(&self, meta: &FileMeta, id: &[u8]) -> QResult<Option<Rc<Vec<u8>>>> {
        if let Some(Preload::Loaded(m)) = self.preload.borrow().get(&meta.row.ks) {
            return Ok(m.get(id).cloned());
        }
        let key = (meta.row.ks, id.to_vec());
        if let Some(v) = self.cache.borrow().get(&key) {
            return Ok(v.clone());
        }
        let v = self.r.get(meta.row.ks, id)?.map(|d| self.present(meta, id, d));
        {
            let mut c = self.cache.borrow_mut();
            if c.len() > 400_000 {
                c.clear();
            }
            c.insert(key, v.clone());
        }
        // Many single reads of one file cost far more than reading it whole: after a
        // few thousand, load it once (within a memory bound) and answer from memory.
        let n = {
            let mut m = self.misses.borrow_mut();
            let e = m.entry(meta.row.ks).or_insert(0u32);
            *e += 1;
            *e
        };
        if n == PRELOAD_AFTER {
            self.preload_file(meta)?;
        }
        Ok(v)
    }

    fn preload_file(&self, meta: &FileMeta) -> QResult<()> {
        let mut map: HashMap<Vec<u8>, Rc<Vec<u8>>> = HashMap::new();
        let mut from: Option<Vec<u8>> = None;
        let mut bytes = 0usize;
        loop {
            let page = self.r.range(meta.row.ks, from.as_deref(), None, Direction::Forward, Some(20_000))?;
            if page.is_empty() {
                break;
            }
            let n = page.len();
            let last = page.last().expect("not empty").0.clone();
            for (id, data) in page {
                self.tick()?;
                bytes += id.len() + data.len() + 64;
                if map.len() >= MAX_PRELOAD_RECORDS || bytes > MAX_PRELOAD_BYTES {
                    self.preload.borrow_mut().insert(meta.row.ks, Preload::TooBig);
                    return Ok(());
                }
                let d = self.present(meta, &id, data);
                map.insert(id, d);
            }
            let mut l = last;
            l.push(0);
            from = Some(l);
            if n < 20_000 {
                break;
            }
        }
        self.preload.borrow_mut().insert(meta.row.ks, Preload::Loaded(map));
        self.cache.borrow_mut().clear();
        Ok(())
    }

    /// Value key -> ids of the records of `file` holding it in field `field_id`, built by one
    /// scan when there is no ready index (bounded: the scan counts against the limits).
    fn keymap(&self, meta: &FileMeta, field: &catalog::FieldDef) -> QResult<Rc<KeyMap>> {
        let k = (meta.row.name.clone(), field.id, field.ci, field.natural);
        if let Some(m) = self.keymaps.borrow().get(&k) {
            return Ok(m.clone());
        }
        let mut map: KeyMap = HashMap::new();
        let mut from: Option<Vec<u8>> = None;
        loop {
            let page = self.r.range(meta.row.ks, from.as_deref(), None, Direction::Forward, Some(10_000))?;
            if page.is_empty() {
                break;
            }
            for (id, data) in &page {
                self.tick()?;
                let d = self.present(meta, id, data.clone());
                for (_, _, v) in rec::leaves(rec::field_slice(&d, field.pos), field.shape) {
                    if let Some(key) = field.key(&v) {
                        let e = map.entry(key).or_default();
                        if e.last() != Some(id) {
                            e.push(id.clone());
                        }
                    }
                }
            }
            let mut last = page.last().expect("not empty").0.clone();
            last.push(0);
            from = Some(last);
            if page.len() < 10_000 {
                break;
            }
        }
        let rc = Rc::new(map);
        self.keymaps.borrow_mut().insert(k, rc.clone());
        Ok(rc)
    }

    /// Ids of `meta`'s records whose field holds the value with key `key` (ordered by id).
    pub fn ids_by_value(&self, meta: &FileMeta, field: &catalog::FieldDef, key: &[u8]) -> QResult<Vec<Vec<u8>>> {
        let memo = (meta.row.ks, field.id, key.to_vec());
        if let Some(v) = self.idmemo.borrow().get(&memo) {
            return Ok(v.as_ref().clone());
        }
        let ids = self.ids_by_value_uncached(meta, field, key)?;
        let mut m = self.idmemo.borrow_mut();
        if m.len() > 200_000 {
            m.clear();
        }
        m.insert(memo, Rc::new(ids.clone()));
        Ok(ids)
    }

    fn ids_by_value_uncached(&self, meta: &FileMeta, field: &catalog::FieldDef, key: &[u8]) -> QResult<Vec<Vec<u8>>> {
        if self.use_indexes {
            if let Some(spec) = self.st.ready_index(&meta.row.name, field.id) {
                let label = format!("{}.{}", meta.row.name, field.name);
                let mut used = self.index_used.borrow_mut();
                if !used.contains(&label) {
                    used.push(label);
                }
                drop(used);
                let mut l = ReaderLookup(self.r);
                return Ok(l.index_ids(spec.ks, &value::valid_entry(key), usize::MAX / 2));
            }
        }
        let m = self.keymap(meta, field)?;
        Ok(m.get(key).cloned().unwrap_or_default())
    }

    // ---- hops ----------------------------------------------------------------------------

    pub fn hop_targets(&self, hop: &Hop, id: &[u8], data: &[u8]) -> QResult<Vec<TM>> {
        match hop {
            Hop::Fwd { field, spec, target, .. } => {
                let tmeta = self.meta(target).ok_or_else(|| QueryError::new("query.unknown_file", format!("there is no file {}", target)))?;
                let mut out = Vec::new();
                for (_, _, v) in rec::leaves(rec::field_slice(data, field.pos), field.shape) {
                    let ids: Vec<Vec<u8>> = if spec.key.is_empty() {
                        vec![v.as_bytes().to_vec()]
                    } else {
                        let tdef = tmeta.def.as_ref();
                        match tdef.and_then(|d| d.field(&spec.key[0])) {
                            Some(kf) => match kf.key(&v) {
                                Some(k) => self.ids_by_value(&tmeta, kf, &k)?,
                                None => Vec::new(),
                            },
                            None => Vec::new(),
                        }
                    };
                    let mut found = false;
                    for tid in ids {
                        if let Some(d) = self.fetch(&tmeta, &tid)? {
                            found = true;
                            out.push(TM::T(Target { meta: tmeta.clone(), id: tid, data: d }));
                        }
                    }
                    if !found {
                        out.push(TM::Missing);
                    }
                }
                Ok(out)
            }
            Hop::Rev { file, field, spec, target_meta, src_meta, .. } => {
                let values = referable_values(self.st, target_meta, &spec.key, id, data);
                let mut ids: Vec<Vec<u8>> = Vec::new();
                for v in values {
                    if let Some(k) = field.key(&v) {
                        ids.extend(self.ids_by_value(src_meta, field, &k)?);
                    }
                }
                ids.sort();
                ids.dedup();
                let _ = file;
                let mut out = Vec::new();
                for rid in ids {
                    if let Some(d) = self.fetch(src_meta, &rid)? {
                        out.push(TM::T(Target { meta: src_meta.clone(), id: rid, data: d }));
                    }
                }
                Ok(out)
            }
            Hop::SameKey { from_by, by, target_meta, .. } => {
                // the key the two records share: this record's id, or the value of its joining field
                let key: Vec<u8> = match from_by {
                    None => id.to_vec(),
                    Some(f) => rec::leaves(rec::field_slice(data, f.pos), f.shape).into_iter().next().map(|(_, _, v)| v.into_bytes()).unwrap_or_default(),
                };
                if key.is_empty() {
                    return Ok(vec![TM::Missing]);
                }
                // the partner is read by its id, or by the unique index of its joining field: never a scan
                let pid: Option<Vec<u8>> = match by {
                    None => Some(key),
                    Some(f) => match f.key(&String::from_utf8_lossy(&key)) {
                        Some(k) => self.ids_by_value(target_meta, f, &k)?.into_iter().next(),
                        None => None,
                    },
                };
                if let Some(pid) = pid {
                    if let Some(d) = self.fetch(target_meta, &pid)? {
                        return Ok(vec![TM::T(Target { meta: target_meta.clone(), id: pid, data: d })]);
                    }
                }
                Ok(vec![TM::Missing])
            }
        }
    }

    // ---- paths ---------------------------------------------------------------------------

    pub fn eval_path(&self, rp: &RPath, meta: &Rc<FileMeta>, id: &[u8], data: &[u8], opt: &EvalOpt) -> QResult<(Cell, Vec<Leaf>)> {
        self.walk(rp, 0, meta, id, data, opt)
    }

    fn walk(&self, rp: &RPath, k: usize, _meta: &Rc<FileMeta>, id: &[u8], data: &[u8], opt: &EvalOpt) -> QResult<(Cell, Vec<Leaf>)> {
        if k == rp.hops.len() {
            return self.leaf_values(rp, id, data, opt, k == 0);
        }
        let hop = &rp.hops[k];
        let mut tms = self.hop_targets(hop, id, data)?;
        if k == 0 {
            if let Some((key, i)) = &opt.pin {
                if *key == hop_key(hop) {
                    let one = if *i < tms.len() { Some(tms.swap_remove(*i)) } else { None };
                    tms = one.into_iter().collect();
                }
            }
        }
        let single = matches!(hop, Hop::Fwd { field, .. } if field.shape == Shape::Single) || matches!(hop, Hop::SameKey { .. });
        let mut cells = Vec::new();
        let mut leaves = Vec::new();
        let sub = EvalOpt { vi: None, pin: opt.pin.clone() };
        for tm in tms {
            match tm {
                TM::T(t) => {
                    let (c, l) = self.walk(rp, k + 1, &t.meta, &t.id, &t.data, &sub)?;
                    cells.push(c);
                    leaves.extend(l);
                }
                TM::Missing => {
                    cells.push(Cell::Null);
                    leaves.push(Leaf::Missing);
                }
            }
        }
        let cell = if single { cells.into_iter().next().unwrap_or(Cell::Null) } else { Cell::List(cells) };
        Ok((cell, leaves))
    }

    fn classify(&self, rp: &RPath, text: &str) -> Leaf {
        match rp.ty.key_n(text, rp.ci, rp.natural) {
            Some(k) => Leaf::Val(text.to_string(), k),
            None => Leaf::Invalid(text.to_string()),
        }
    }

    /// The text a virtual computed field has for one record: its expression run by the
    /// process's evaluator, read-only, within what is left of the query's time.
    fn compute_virtual(&self, rp: &RPath, id: &[u8], data: &[u8]) -> QResult<Vec<u8>> {
        let Last::Field { field_id: Some(fid), .. } = &rp.last else { return Ok(Vec::new()) };
        let f = rp.meta.def.as_ref().and_then(|d| d.field_by_id(*fid)).ok_or_else(|| QueryError::new("query.computed", "the computed field is gone".into()))?;
        let left = self.limits.max_seconds.saturating_sub(self.started.elapsed().as_secs());
        if left == 0 {
            return Err(limit_err(format!("the time limit of {} seconds passed", self.limits.max_seconds)));
        }
        self.tick()?;
        let key = (rp.file.clone(), *fid, id.to_vec());
        if let Some(v) = self.computed.borrow().get(&key) {
            return Ok(v.clone());
        }
        self.computed_runs.set(self.computed_runs.get() + 1);
        let v = catalog::computed::compute(self.st, &rp.file, f, id, data, std::time::Duration::from_secs(left), 0).map(String::into_bytes).map_err(|e| {
            if e.contains("time limit") {
                limit_err(format!("a computed field passed the query's time limit ({})", e))
            } else {
                QueryError::new("query.computed", e)
            }
        })?;
        let mut c = self.computed.borrow_mut();
        if c.len() >= MAX_COMPUTED_CACHE {
            c.clear();
        }
        c.insert(key, v.clone());
        Ok(v)
    }

    fn leaf_values(&self, rp: &RPath, id: &[u8], data: &[u8], opt: &EvalOpt, base: bool) -> QResult<(Cell, Vec<Leaf>)> {
        Ok(match &rp.last {
            Last::Id => {
                let t = String::from_utf8_lossy(id).into_owned();
                (Cell::Text(t.clone()), vec![self.classify(rp, &t)])
            }
            Last::Field { pos, shape, dynamic, value_pos, masked, virt, .. } => {
                let computed_text;
                let field: &[u8] = if *virt {
                    computed_text = self.compute_virtual(rp, id, data)?;
                    &computed_text
                } else {
                    rec::field_slice(data, *pos)
                };
                let mut nested = rec::nested(field, *shape);
                let mut pinned = false;
                if let (Some(pin), true) = (&opt.vi, base) {
                    // A group member: only the exploded or filtered value.
                    let my_group = rp.meta.def.as_ref().and_then(|d| d.field_at(*pos)).and_then(|f| f.group.clone());
                    let member = (pin.group.is_some() && my_group == pin.group) || (pin.pos == *pos && *pos != 0);
                    if member {
                        let mine = nested.get(pin.i).cloned();
                        nested = vec![mine.unwrap_or_default()];
                        pinned = pin.pos != 0;
                    }
                }
                if let Some((v, s)) = value_pos {
                    let pick = nested.get(*v as usize - 1).cloned().unwrap_or_default();
                    let pick = match s {
                        Some(si) => pick.get(*si as usize - 1).cloned().into_iter().collect(),
                        None => pick,
                    };
                    nested = vec![pick];
                    let mut leaves = Vec::new();
                    let mut cells = Vec::new();
                    for x in nested.iter().flatten() {
                        if x.is_empty() {
                            cells.push(Cell::Null);
                        } else {
                            cells.push(Cell::Text(x.clone()));
                            leaves.push(self.classify(rp, x));
                        }
                    }
                    let cell = if cells.len() == 1 { cells.remove(0) } else { Cell::List(cells) };
                    return Ok((cell, leaves));
                }
                let mut leaves = Vec::new();
                let txt = |s: &String| if s.is_empty() { Cell::Null } else { Cell::Text(s.clone()) };
                let mut vals: Vec<Cell> = Vec::new();
                for v in &nested {
                    let mut subs: Vec<Cell> = Vec::new();
                    for s in v {
                        if !s.is_empty() {
                            leaves.push(if *masked { Leaf::Val(s.clone(), Vec::new()) } else { self.classify(rp, s) });
                        }
                        subs.push(txt(s));
                    }
                    vals.push(if *shape == Shape::Multi2 { Cell::List(subs) } else { subs.into_iter().next().unwrap_or(Cell::Null) });
                }
                let cell = if *dynamic || *shape == Shape::Single {
                    // One value shows as a value.
                    match vals.len() {
                        0 => Cell::Null,
                        1 => match vals.remove(0) {
                            Cell::List(mut l) if l.len() == 1 => l.remove(0),
                            c => c,
                        },
                        _ => Cell::List(vals.into_iter().map(|c| match c { Cell::List(mut l) if l.len() == 1 => l.remove(0), o => o }).collect()),
                    }
                } else if pinned {
                    vals.into_iter().next().unwrap_or(Cell::Null)
                } else if nested.is_empty() {
                    Cell::List(Vec::new())
                } else {
                    Cell::List(vals)
                };
                (cell, leaves)
            }
        })
    }

    /// The value of an expression for one record: its cell and its leaves.
    pub fn eval_expr(&self, e: &RExpr, meta: &Rc<FileMeta>, id: &[u8], data: &[u8], opt: &EvalOpt) -> QResult<(Cell, Vec<Leaf>)> {
        match e {
            RExpr::Path(p) => self.eval_path(p, meta, id, data, opt),
            RExpr::Agg(f, p) => {
                let (_, leaves) = self.eval_path(p, meta, id, data, opt)?;
                Ok(match aggregate(*f, &p.ty, &leaves)? {
                    Some(text) => {
                        let ty = e.ty();
                        let key = ty.key(&text, false).unwrap_or_default();
                        (Cell::Text(text.clone()), vec![Leaf::Val(text, key)])
                    }
                    None => (Cell::Null, vec![]),
                })
            }
            RExpr::Bucket(u, p) => {
                let (_, leaves) = self.eval_path(p, meta, id, data, opt)?;
                Ok(match leaves.iter().find_map(|l| if let Leaf::Val(t, _) = l { Some(t.clone()) } else { None }) {
                    Some(t) => match bucket(*u, &p.ty, &t, &self.st.tz) {
                        Some(b) => {
                            let key = b.as_bytes().to_vec();
                            (Cell::Text(b.clone()), vec![Leaf::Val(b, key)])
                        }
                        None => (Cell::Null, vec![]),
                    },
                    None => (Cell::Null, vec![]),
                })
            }
        }
    }

    /// `IS MISSING` on a ref field itself: true when a value is not empty and its target does not
    /// exist (several values: ANY missing, with EVERY and NO as in the truth tables).
    fn ref_missing(&self, t: &RTest, meta: &Rc<FileMeta>, data: &[u8]) -> Option<bool> {
        let RExpr::Path(p) = &t.expr else { return None };
        let Last::Field { pos, shape, field_id: Some(fid), masked: false, encrypted: false, .. } = &p.last else { return None };
        if !p.hops.is_empty() {
            return None;
        }
        let f = meta.def.as_ref()?.field_by_id(*fid)?;
        if !f.is_ref() {
            return None;
        }
        let mut l = ReaderLookup(self.r);
        let flags: Vec<bool> = rec::leaves(rec::field_slice(data, *pos), *shape)
            .into_iter()
            .map(|(vi, _, v)| !catalog::rules::ref_target_exists(self.st, &mut l, meta, f, data, vi, &v))
            .collect();
        Some(match t.quant {
            Quant::Any => flags.iter().any(|x| *x),
            Quant::Every => !flags.is_empty() && flags.iter().all(|x| *x),
            Quant::No => !flags.iter().any(|x| *x),
        })
    }

    // ---- conditions ----------------------------------------------------------------------

    pub fn eval_cond(&self, c: &RCond, meta: &Rc<FileMeta>, id: &[u8], data: &[u8], opt: &EvalOpt) -> QResult<bool> {
        match c {
            RCond::And(v) => {
                for x in v {
                    if !self.eval_cond(x, meta, id, data, opt)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            RCond::Or(v) => {
                for x in v {
                    if self.eval_cond(x, meta, id, data, opt)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            RCond::Not(x) => Ok(!self.eval_cond(x, meta, id, data, opt)?),
            RCond::Group { hops, cond, .. } => {
                // ONE related record must satisfy the whole condition.
                let mut frontier: Vec<(Rc<FileMeta>, Vec<u8>, Rc<Vec<u8>>)> = Vec::new();
                for tm in self.hop_targets(&hops[0], id, data)? {
                    if let TM::T(t) = tm {
                        frontier.push((t.meta, t.id, t.data));
                    }
                }
                for h in &hops[1..] {
                    let mut next = Vec::new();
                    for (_, i, d) in &frontier {
                        for tm in self.hop_targets(h, i, d)? {
                            if let TM::T(t) = tm {
                                next.push((t.meta, t.id, t.data));
                            }
                        }
                    }
                    frontier = next;
                }
                for (m, i, d) in frontier {
                    self.tick()?;
                    if self.eval_cond(cond, &m, &i, &d, &EvalOpt::default())? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            RCond::Rows { group, cond } => {
                // ONE row of the group (the i-th value of each of its columns) must satisfy the whole condition.
                for i in 0..crate::run::group_len(meta, group, data) {
                    self.tick()?;
                    let o = EvalOpt { vi: Some(VPin { group: Some(group.clone()), pos: 0, i }), pin: opt.pin.clone() };
                    if self.eval_cond(cond, meta, id, data, &o)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            RCond::Test(t) => {
                if matches!(t.op, ROp::IsMissing) {
                    if let Some(r) = self.ref_missing(t, meta, data) {
                        return Ok(r);
                    }
                }
                let (_, leaves) = self.eval_expr(&t.expr, meta, id, data, opt)?;
                if let ROp::CmpField(c, right, rq) = &t.op {
                    let (_, rl) = self.eval_expr(right, meta, id, data, opt)?;
                    return Ok(field_test(t, *c, right, *rq, &leaves, &rl));
                }
                Ok(test_leaves(t, &leaves))
            }
        }
    }
}

fn sat(op: &ROp, leaf: &Leaf, ci: bool, auto: bool) -> bool {
    let Leaf::Val(text, key) = leaf else { return false };
    // A position with no definition has no type: a number and a text are not compared by order.
    let class_ok = |lit: &Lit| !auto || key.first() == lit.key.first();
    match op {
        ROp::Cmp(c, lit) => {
            if !class_ok(lit) {
                return matches!(c, Cmp::Ne);
            }
            let o = key.as_slice().cmp(lit.key.as_slice());
            match c {
                Cmp::Eq => o.is_eq(),
                Cmp::Ne => o.is_ne(),
                Cmp::Lt => o.is_lt(),
                Cmp::Le => o.is_le(),
                Cmp::Gt => o.is_gt(),
                Cmp::Ge => o.is_ge(),
            }
        }
        ROp::Between(lo, hi) => class_ok(lo) && key.as_slice() >= lo.key.as_slice() && key.as_slice() <= hi.key.as_slice(),
        ROp::In(list) => list.iter().any(|l| l.key == *key),
        ROp::Like(toks) => {
            if ci {
                like_match(toks, &text::compare::fold_full(text))
            } else {
                like_match(toks, text)
            }
        }
        ROp::Regex(re) => re.is_match(text),
        _ => false,
    }
}

/// The key of one value, as it compares with a value of `other`: text is case-folded only when both sides are `ci`; a position with no
/// type takes the type of the field it meets.
fn pair_key(text: &str, key: &[u8], own: &FieldType, other: &FieldType, ci_both: bool, own_ci: bool, nat_both: bool, own_nat: bool) -> Option<Vec<u8>> {
    if *own == FieldType::Auto && *other != FieldType::Auto {
        return other.key(text, ci_both);
    }
    if matches!(own, FieldType::Text | FieldType::Ref) && (own_ci != ci_both || own_nat != nat_both) {
        return own.key_n(text, ci_both, nat_both);
    }
    Some(key.to_vec())
}

/// `ci` and `natural` of the two sides of a field-to-field comparison: (left ci, right ci, left natural, right natural).
type SideOrders = (bool, bool, bool, bool);

fn field_sat(c: Cmp, l: &Leaf, r: &Leaf, lt: &FieldType, rt: &FieldType, (lci, rci, lnat, rnat): SideOrders) -> bool {
    let (Leaf::Val(lx, lk), Leaf::Val(rx, rk)) = (l, r) else { return false };
    let both = lci && rci;
    let nat_both = lnat && rnat;
    let (Some(a), Some(b)) = (pair_key(lx, lk, lt, rt, both, lci, nat_both, lnat), pair_key(rx, rk, rt, lt, both, rci, nat_both, rnat)) else { return false };
    // two positions with no type: a number and a text are not ordered
    if *lt == FieldType::Auto && *rt == FieldType::Auto && a.first() != b.first() {
        return matches!(c, Cmp::Ne);
    }
    let o = a.cmp(&b);
    match c {
        Cmp::Eq => o.is_eq(),
        Cmp::Ne => o.is_ne(),
        Cmp::Lt => o.is_lt(),
        Cmp::Le => o.is_le(),
        Cmp::Gt => o.is_gt(),
        Cmp::Ge => o.is_ge(),
    }
}

/// A field compared with another field of the record: the left test's quantifier over its values, and for each the right side's over
/// its values (`EVERY` over none is false, `NO` over none is true).  Two empty fields are equal (as a form's rule has it); an empty
/// and a filled field never are.
fn field_test(t: &RTest, c: Cmp, right: &RExpr, rq: Quant, left: &[Leaf], rl: &[Leaf]) -> bool {
    let (lt, rt) = (t.expr.ty(), right.ty());
    let (lci, rci) = (t.expr.path().ci, right.path().ci);
    let sides: SideOrders = (lci, rci, t.expr.path().natural, right.path().natural);
    let empty = |v: &[Leaf]| v.iter().all(|l| matches!(l, Leaf::Missing));
    // two single-valued fields: `=` is true for two empty values, and `<>` is NOT `=` (true for an empty and a filled one), whether the
    // sentence said so (`a <> b`) or a tree did.  A list keeps its quantifier's table: ANY over no values is false, whatever the other holds.
    if !t.expr.many() && !right.many() && t.quant == Quant::Any && rq == Quant::Any && matches!(c, Cmp::Eq | Cmp::Ne) {
        let eq = (empty(left) && empty(rl)) || left.iter().any(|l| rl.iter().any(|r| field_sat(Cmp::Eq, l, r, &lt, &rt, sides)));
        return if c == Cmp::Eq { eq } else { !eq };
    }
    let inner = |l: &Leaf| match rq {
        Quant::Any => rl.iter().any(|r| field_sat(c, l, r, &lt, &rt, sides)),
        Quant::Every => !rl.is_empty() && rl.iter().all(|r| field_sat(c, l, r, &lt, &rt, sides)),
        Quant::No => !rl.iter().any(|r| field_sat(c, l, r, &lt, &rt, sides)),
    };
    match t.quant {
        Quant::Any => left.iter().any(inner),
        Quant::Every => !left.is_empty() && left.iter().all(inner),
        Quant::No => !left.iter().any(inner),
    }
}

/// The truth tables of the design for one test over the values it found.
pub fn test_leaves(t: &RTest, leaves: &[Leaf]) -> bool {
    match &t.op {
        // No value at all: nothing stored, or a path whose targets do not exist (a target that
        // is not there gives no value; IS MISSING tells those apart). An invalid value is a value.
        ROp::IsEmpty => leaves.iter().all(|l| matches!(l, Leaf::Missing)),
        ROp::IsMissing => leaves.iter().any(|l| matches!(l, Leaf::Missing)),
        ROp::IsInvalid => leaves.iter().any(|l| matches!(l, Leaf::Invalid(_))),
        op => {
            let ci = t.expr.path().ci;
            let auto = t.expr.ty() == FieldType::Auto;
            let rekeyed: Vec<Leaf>;
            let leaves: &[Leaf] = if t.natural_leaf {
                rekeyed = leaves.iter().map(|l| if let Leaf::Val(x, _) = l { Leaf::Val(x.clone(), text::natural::natural_key(x, ci)) } else { l.clone() }).collect();
                &rekeyed
            } else {
                leaves
            };
            match t.quant {
                Quant::Any => leaves.iter().any(|l| sat(op, l, ci, auto)),
                // EVERY needs at least one value: with none it is false (add OR f IS EMPTY to include those)
                Quant::Every => !leaves.is_empty() && leaves.iter().all(|l| sat(op, l, ci, auto)),
                Quant::No => !leaves.iter().any(|l| sat(op, l, ci, auto)),
            }
        }
    }
}

/// An aggregate over the values of one path (per record, or over groups of records).
pub fn aggregate(f: AggFn, ty: &FieldType, leaves: &[Leaf]) -> QResult<Option<String>> {
    let vals: Vec<(&String, &Vec<u8>)> = leaves.iter().filter_map(|l| if let Leaf::Val(t, k) = l { Some((t, k)) } else { None }).collect();
    let count = leaves.iter().filter(|l| !matches!(l, Leaf::Missing)).count();
    Ok(match f {
        AggFn::Count => Some(count.to_string()),
        AggFn::Sum | AggFn::Average => {
            let mut sum = Decimal::ZERO;
            for (t, _) in &vals {
                let d = Decimal::parse(t).map_err(|e| QueryError::new("query.number", format!("{}: {}", t, e)))?;
                sum = sum.add(&d).map_err(|e| QueryError::new("query.number", format!("the sum overflows: {}", e)))?;
            }
            if f == AggFn::Sum {
                Some(format_decimal(&sum, ty))
            } else if vals.is_empty() {
                None
            } else {
                let avg = sum.div(&Decimal::from_i64(vals.len() as i64)).map_err(|e| QueryError::new("query.number", e.to_string()))?;
                Some(avg.round(text::decimal::DISPLAY_PRECISION).to_string_precision(text::decimal::DISPLAY_PRECISION))
            }
        }
        AggFn::Min => vals.iter().min_by(|a, b| a.1.cmp(b.1)).map(|(t, _)| (*t).clone()),
        AggFn::Max => vals.iter().max_by(|a, b| a.1.cmp(b.1)).map(|(t, _)| (*t).clone()),
    })
}

/// A decimal shown with the field's fixed scale when it has one.
pub fn format_decimal(d: &Decimal, ty: &FieldType) -> String {
    let s = d.to_string_precision(28);
    if let FieldType::Number(Some(sc)) = ty {
        let sc = *sc as usize;
        let (int, frac) = match s.split_once('.') {
            Some((i, f)) => (i.to_string(), f.to_string()),
            None => (s.clone(), String::new()),
        };
        if sc == 0 {
            return int;
        }
        let mut f = frac;
        while f.len() < sc {
            f.push('0');
        }
        return format!("{}.{}", int, f);
    }
    s
}

/// The bucket a date or datetime falls in.
pub fn bucket(u: Unit, ty: &FieldType, text: &str, tz: &oslayer::tz::Zone) -> Option<String> {
    let days = match ty {
        FieldType::Date => {
            let (y, m, d) = value::parse_date(text)?;
            value::days_from_civil(y, m, d)
        }
        FieldType::DateTime => value::local_days_of_datetime(text, tz)?,
        _ => return None,
    };
    let (y, m, d) = value::civil_from_days(days);
    Some(match u {
        Unit::Day => value::iso_date(days),
        Unit::Week => value::iso_date(days - value::weekday(days)),
        Unit::Month => format!("{:04}-{:02}", y, m),
        Unit::Quarter => format!("{:04}-Q{}", y, (m - 1) / 3 + 1),
        Unit::Year => {
            let _ = d;
            format!("{:04}", y)
        }
    })
}

/// A decimal's canonical text (kept for JSON output of numbers).
pub fn json_number(text: &str) -> String {
    let ok = {
        let t = text.strip_prefix('-').unwrap_or(text);
        !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit() || c == b'.') && t.matches('.').count() <= 1 && !t.starts_with('.') && !t.ends_with('.') && (t == "0" || !t.starts_with('0') || t.starts_with("0."))
    };
    if ok {
        text.to_string()
    } else {
        Num::parse(text).map(|n| n.canonical()).unwrap_or_else(|| text.to_string())
    }
}
