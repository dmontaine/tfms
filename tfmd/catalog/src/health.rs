// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The data health of a file (W6a): what the records of a file look like inside, counted and never shown.
//! One pass over the records (all of them, or an even sample of a larger file) gives each record to a visitor
//! - the caller measures its groups - and counts, per field, the values that do not fit the definition (the
//! numbers `catalog check` gives).  The journal's part of the health (growth, stale writes) belongs to the
//! database layer, which reads the audit journal; this module reads only the data file.

use crate::model::Shape;
use crate::rules::{self, ReaderLookup};
use crate::state::FileMeta;
use crate::{rec, Catalog, Error, FileDef, Result};
use record::VALUE_MARK;
use std::collections::BTreeMap;
use store::Direction;

/// What a pass found.
#[derive(Debug, Clone, Default)]
pub struct Scan {
    /// The records of the file.
    pub records: u64,
    /// The records read: less than `records` when the file is larger than the sample asked for.
    pub read: u64,
    /// Per field: the values that do not fit its definition (every kind `catalog check` counts together).
    pub invalid: BTreeMap<String, u64>,
}

/// The rows and the bytes of one group in one record's stored data.  The rows are the most values any column of
/// the group holds; the bytes are the bytes of every column's stored value, marks included.  A column that is
/// sealed (an encrypted field) or has no position holds nothing a count can read, and is left out.
pub fn group_dims(def: &FileDef, meta: &FileMeta, group: &str, data: &[u8]) -> (u64, u64) {
    let mut rows = 0u64;
    let mut bytes = 0u64;
    for f in def.group_members(group) {
        if f.pos == 0 || f.is_virtual() || meta.is_encrypted(f.pos) {
            continue;
        }
        let field = rec::field_slice(data, f.pos);
        if field.is_empty() {
            continue;
        }
        bytes += field.len() as u64;
        let n = match f.shape {
            Shape::Single => 1,
            Shape::Multi | Shape::Multi2 => field.split(|&b| b == VALUE_MARK).count() as u64,
        };
        rows = rows.max(n);
    }
    (rows, bytes)
}

impl Catalog {
    /// Reads `file` for its health: every record when it has `sample` or fewer, else an even sample of `sample` of
    /// them; `visit(meta, id, data)` is called for each record read.  Counts the values that do not fit.
    pub fn health_scan(&self, file: &str, sample: u64, visit: &mut dyn FnMut(&FileMeta, &[u8], &[u8])) -> Result<Scan> {
        let st = self.state();
        let meta = match st.file(file) {
            Ok(Some(m)) => m.clone(),
            Ok(None) => return Err(Error::NotFound(format!("there is no file {}", file))),
            Err(n) => return Err(Error::Invalid(format!("{} names several files ({})", file, n.join(", ")))),
        };
        let snap = self.db.store().snapshot()?;
        let r: &dyn store::Rd = &snap.as_ref();
        let mut scan = Scan::default();
        // the first pass counts: the sample is spread over the whole file
        let mut from: Option<Vec<u8>> = None;
        loop {
            let page = r.range(meta.row.ks, from.as_deref(), None, Direction::Forward, Some(10_000))?;
            if page.is_empty() {
                break;
            }
            scan.records += page.len() as u64;
            let mut last = page.last().expect("not empty").0.clone();
            last.push(0);
            from = Some(last);
            if page.len() < 10_000 {
                break;
            }
        }
        let sample = sample.max(1);
        let whole = scan.records <= sample;
        let mut l = ReaderLookup(r);
        let mut index = 0u64;
        let mut taken = 0u64;
        let mut from: Option<Vec<u8>> = None;
        loop {
            let page = r.range(meta.row.ks, from.as_deref(), None, Direction::Forward, Some(10_000))?;
            if page.is_empty() {
                break;
            }
            for (id, data) in &page {
                let take = whole || (taken < sample && index == taken.saturating_mul(scan.records) / sample);
                index += 1;
                if !take {
                    continue;
                }
                taken += 1;
                scan.read += 1;
                visit(&meta, id, data);
                for v in rules::check_record(&st, &meta, id, data, &mut l, false) {
                    *scan.invalid.entry(v.field).or_default() += 1;
                }
            }
            let mut last = page.last().expect("not empty").0.clone();
            last.push(0);
            from = Some(last);
            if page.len() < 10_000 {
                break;
            }
        }
        Ok(scan)
    }
}
