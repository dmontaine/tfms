// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The data health of a database's files (W6a): per group, how many rows and bytes a record holds (median, 95th
//! percentile, largest and whose), how the rows grow in the audit journal's window, how many writes were refused as
//! stale, and the level these make; per field, the values that do not fit.  Counts only: no value is ever shown, and
//! the id of the largest record is left out for a file marked sensitive.  The same answer is the route
//! `GET /dbs/{db}/catalog/health`, the MCP tool `get_catalog_health` and `wmv catalog check --health`.

use crate::Database;
use catalog::jx;
use journal::audit::{self, Action, Outcome};
use std::collections::BTreeMap;
use text::json::Json;

/// The numbers the levels are made from (the seven system settings, and the record limit).
#[derive(Debug, Clone, Copy)]
pub struct Levels {
    pub notice_rows: u64,
    pub notice_bytes: u64,
    pub warning_rows: u64,
    pub warning_bytes: u64,
    /// A group's share of the record limit, in percent, above which it is serious.
    pub serious_share: u64,
    pub sample: u64,
    pub window_days: u64,
    /// The record size limit in force.
    pub record_limit: u64,
}

impl Default for Levels {
    fn default() -> Levels {
        Levels {
            notice_rows: limits::GROUP_NOTICE_ROWS,
            notice_bytes: limits::GROUP_NOTICE_BYTES,
            warning_rows: limits::GROUP_WARNING_ROWS,
            warning_bytes: limits::GROUP_WARNING_BYTES,
            serious_share: limits::GROUP_SERIOUS_SHARE,
            sample: limits::HEALTH_SAMPLE,
            window_days: limits::HEALTH_WINDOW_DAYS,
            record_limit: limits::BODY_BYTES.min(1_000_000_000),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Level {
    Ok,
    Notice,
    Warning,
    Serious,
}

impl Level {
    fn name(self) -> &'static str {
        match self {
            Level::Ok => "ok",
            Level::Notice => "notice",
            Level::Warning => "warning",
            Level::Serious => "serious",
        }
    }
}

/// The level of one record's group, with the plain words that say why (None for ok).
fn level_of(lv: &Levels, group: &str, id: &str, rows: u64, bytes: u64) -> (Level, Option<String>) {
    let serious_bytes = (lv.record_limit as u128 * lv.serious_share as u128 / 100) as u64;
    if bytes > serious_bytes {
        return (Level::Serious, Some(format!("record {} holds {} bytes in the group {}, more than {} percent of the record limit of {} bytes: it is approaching the limit", id, bytes, group, lv.serious_share, lv.record_limit)));
    }
    if rows > lv.warning_rows {
        return (Level::Warning, Some(format!("record {} holds {} rows in the group {} (more than {}): it will be slow to change, and two people editing it will collide", id, rows, group, lv.warning_rows)));
    }
    if bytes > lv.warning_bytes {
        return (Level::Warning, Some(format!("record {} holds {} bytes in the group {} (more than {}): it will be slow to change, and two people editing it will collide", id, bytes, group, lv.warning_bytes)));
    }
    if rows > lv.notice_rows {
        return (Level::Notice, Some(format!("record {} holds {} rows in the group {} (more than {}): large; fine if it stays this size", id, rows, group, lv.notice_rows)));
    }
    if bytes > lv.notice_bytes {
        return (Level::Notice, Some(format!("record {} holds {} bytes in the group {} (more than {}): large; fine if it stays this size", id, bytes, group, lv.notice_bytes)));
    }
    (Level::Ok, None)
}

/// Nearest-rank percentile of an ascending list (`pct` in 1..=100).
fn rank(sorted: &[u64], pct: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = (sorted.len() * pct).div_ceil(100).max(1) - 1;
    sorted[idx.min(sorted.len() - 1)]
}

/// What the journal's window says about one file.
#[derive(Default)]
struct Window {
    stale: u64,
    /// Per group: rows added, rows removed, and per record (added, removed).
    groups: BTreeMap<String, GroupGrowth>,
}

#[derive(Default)]
struct GroupGrowth {
    added: u64,
    removed: u64,
    /// Per record: (writes in the window, whether every write after the first only gained rows).
    records: BTreeMap<Vec<u8>, (u64, bool)>,
}

/// The fewest records written twice or more that a judgement of growth needs.
const JUDGED_MIN: u64 = 10;

impl GroupGrowth {
    /// The records written at least twice in the window: creation alone says nothing about growth.
    fn judged(&self) -> u64 {
        self.records.values().filter(|(w, _)| *w >= 2).count() as u64
    }

    /// At least 10 records written twice or more, and MORE than 90 percent of them only gained rows on every later write.
    fn always_growing(&self) -> bool {
        let judged = self.judged();
        let grew = self.records.values().filter(|(w, ok)| *w >= 2 && *ok).count() as u64;
        judged >= JUDGED_MIN && grew * 100 > judged * 90
    }
}

/// The first entry of the audit journal made at or after `since_ms` (the journal's entries are in time order).
fn first_since(audit: &audit::AuditJournal, since_ms: u64) -> Option<u64> {
    let count = audit.count();
    let (mut lo, mut hi) = (1u64, count + 1);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let t = audit.entries(mid - 1, 1).ok().and_then(|v| v.into_iter().next()).map(|(_, e)| e.time_ms)?;
        if t >= since_ms {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    (lo <= count).then_some(lo)
}

fn read_window(db: &Database, meta: &catalog::FileMeta, def: Option<&catalog::FileDef>, lv: &Levels, now_ms: u64) -> Window {
    let mut w = Window::default();
    let groups: Vec<String> = def.map(|d| d.groups.iter().map(|g| g.name.clone()).collect()).unwrap_or_default();
    for g in &groups {
        w.groups.insert(g.clone(), GroupGrowth::default());
    }
    let audit = &db.journals().audit;
    let since = now_ms.saturating_sub(lv.window_days.saturating_mul(86_400_000));
    let Some(first) = first_since(audit, since) else { return w };
    let mut after = first - 1;
    loop {
        let Ok(page) = audit.entries(after, 1000) else { break };
        let Some(last) = page.last().map(|(s, _)| *s) else { break };
        for (_, e) in &page {
            if e.file != meta.row.ks || e.time_ms < since {
                continue;
            }
            match (e.action, e.outcome) {
                (Action::Write, Outcome::Failed) if e.before.is_none() && e.after.is_none() => w.stale += 1,
                (Action::Write | Action::Delete, Outcome::Success) => {
                    let Some(def) = def else { continue };
                    for g in &groups {
                        let rows = |d: &Option<Vec<u8>>| d.as_deref().map(|d| catalog::health::group_dims(def, meta, g, d).0).unwrap_or(0);
                        let (before, after_rows) = (rows(&e.before), rows(&e.after));
                        let (add, rem) = if after_rows >= before { (after_rows - before, 0) } else { (0, before - after_rows) };
                        let gg = w.groups.entry(g.clone()).or_default();
                        gg.added += add;
                        gg.removed += rem;
                        let r = gg.records.entry(e.record_id.clone()).or_insert((0, true));
                        r.0 += 1;
                        if r.0 >= 2 && (add == 0 || rem > 0) {
                            r.1 = false;
                        }
                    }
                }
                _ => {}
            }
        }
        after = last;
        if page.len() < 1000 {
            break;
        }
    }
    w
}

/// Per group, what the scan of the records found.
#[derive(Default)]
struct GroupScan {
    rows: Vec<u64>,
    bytes: Vec<u64>,
    max_rows: u64,
    max_id: Vec<u8>,
    worst: Option<(Level, String)>,
}

/// The health of one file as JSON (see `health`).
fn file_health(db: &Database, name: &str, lv: &Levels, now_ms: u64) -> catalog::Result<Json> {
    let cat = db.catalog();
    let st = cat.state();
    let meta = match st.file(name) {
        Ok(Some(m)) => m.clone(),
        Ok(None) => return Err(catalog::Error::NotFound(format!("there is no file {}", name))),
        Err(n) => return Err(catalog::Error::Invalid(format!("{} names several files ({})", name, n.join(", ")))),
    };
    let def = meta.def.clone();
    let group_names: Vec<String> = def.as_ref().map(|d| d.groups.iter().map(|g| g.name.clone()).collect()).unwrap_or_default();
    let mut scans: BTreeMap<String, GroupScan> = group_names.iter().map(|g| (g.clone(), GroupScan::default())).collect();
    let sensitive = meta.row.sensitive;
    let scan = cat.health_scan(name, lv.sample, &mut |m, id, data| {
        let Some(d) = &m.def else { return };
        let ids = String::from_utf8_lossy(id).into_owned();
        for g in &group_names {
            let (rows, bytes) = catalog::health::group_dims(d, m, g, data);
            if rows == 0 {
                continue;
            }
            let s = scans.entry(g.clone()).or_default();
            s.rows.push(rows);
            s.bytes.push(bytes);
            if rows > s.max_rows || s.max_id.is_empty() {
                s.max_rows = rows;
                s.max_id = id.to_vec();
            }
            let (level, why) = level_of(lv, g, &ids, rows, bytes);
            if level > Level::Ok && s.worst.as_ref().is_none_or(|(l, _)| level > *l) {
                s.worst = Some((level, why.unwrap_or_default()));
            }
        }
    })?;
    let window = read_window(db, &meta, def.as_ref(), lv, now_ms);
    let mut groups = Vec::new();
    for g in &group_names {
        let mut s = scans.remove(g).unwrap_or_default();
        s.rows.sort_unstable();
        s.bytes.sort_unstable();
        let growth = window.groups.get(g);
        let always = growth.is_some_and(|x| x.always_growing());
        let (mut level, mut reason) = match s.worst.take() {
            Some((l, r)) => (l, Some(r)),
            None => (Level::Ok, None),
        };
        if always && level < Level::Warning {
            level = Level::Warning;
            reason = Some(format!("the group {} only ever gains rows: {} were added and none removed in {} days; a log that will grow without end", g, growth.map(|x| x.added).unwrap_or(0), lv.window_days));
        }
        let max_id = if sensitive || s.max_id.is_empty() { Json::Null } else { jx::s(&String::from_utf8_lossy(&s.max_id)) };
        let mut items: Vec<(&str, Json)> = vec![
            ("name", jx::s(g)),
            ("rows", jx::obj(vec![("median", jx::n(rank(&s.rows, 50))), ("p95", jx::n(rank(&s.rows, 95))), ("max", jx::n(s.rows.last().copied().unwrap_or(0))), ("max_id", max_id)])),
            ("bytes", jx::obj(vec![("median", jx::n(rank(&s.bytes, 50))), ("p95", jx::n(rank(&s.bytes, 95))), ("max", jx::n(s.bytes.last().copied().unwrap_or(0)))])),
            (
                "growth",
                jx::obj(vec![
                    ("window_days", jx::n(lv.window_days)),
                    ("rows_added", jx::n(growth.map(|x| x.added).unwrap_or(0))),
                    ("rows_removed", jx::n(growth.map(|x| x.removed).unwrap_or(0))),
                    ("always_growing", jx::b(always)),
                    ("judged", jx::n(growth.map(|x| x.judged()).unwrap_or(0))),
                ]),
            ),
            ("stale_writes", jx::n(window.stale)),
            ("level", jx::s(level.name())),
        ];
        if level > Level::Ok {
            items.push(("reason", jx::s(&reason.unwrap_or_default())));
            items.push(("fix", jx::s("move_group_to_file")));
        }
        if scan.read < scan.records {
            items.push(("sampled", jx::n(scan.read)));
        }
        groups.push(jx::obj(items));
    }
    let fields: Vec<Json> = def
        .as_ref()
        .map(|d| d.fields.iter().map(|f| jx::obj(vec![("name", jx::s(&f.name)), ("invalid", jx::n(scan.invalid.get(&f.name).copied().unwrap_or(0)))])).collect())
        .unwrap_or_default();
    let mut items: Vec<(&str, Json)> = vec![("name", jx::s(name)), ("records", jx::n(scan.records))];
    if scan.read < scan.records {
        items.push(("sampled", jx::n(scan.read)));
        items.push(("of", jx::n(scan.records)));
    }
    items.push(("groups", Json::Arr(groups)));
    items.push(("fields", Json::Arr(fields)));
    Ok(jx::obj(items))
}

/// The health of the files `visible` allows (all of them, or `only` that one): `{"files": [...]}`.
pub fn health(db: &Database, lv: &Levels, visible: &dyn Fn(&str) -> bool, only: Option<&str>) -> catalog::Result<Json> {
    let now = audit::now_ms();
    let names: Vec<String> = match only {
        Some(f) => {
            let st = db.catalog().state();
            match st.file(f) {
                Ok(Some(m)) if visible(&m.row.name) => vec![m.row.name.clone()],
                Ok(_) => return Err(catalog::Error::NotFound(format!("there is no file {}", f))),
                Err(n) => return Err(catalog::Error::Invalid(format!("{} names several files ({})", f, n.join(", ")))),
            }
        }
        None => db.catalog().state().files.keys().filter(|n| visible(n)).cloned().collect(),
    };
    let mut files = Vec::new();
    for n in &names {
        files.push(file_health(db, n, lv, now)?);
    }
    Ok(jx::obj(vec![("files", Json::Arr(files))]))
}
