// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Discovery (query design section 3): which fields hold, almost always, the ids (or the unique
//! field values) of another file. Reads data, changes nothing: a person confirms a suggestion
//! with `wmv catalog ref`. A suggestion names its match rate and shows samples of what matches
//! and of what does not, so a person can judge a 98% match at a glance.

use crate::jx;
use crate::model::FieldDef;
use crate::state::{FileMeta, State};
use crate::value::FieldType;
use crate::{rec, Catalog, Error, Result};
use std::collections::{BTreeMap, HashMap, HashSet};
use store::Direction;
use text::json::Json;

/// A source needs at least this many distinct non-empty values to suggest anything.
const MIN_DISTINCT: usize = 3;
/// The share of a field's values that must be found in the target.
const MIN_RATE: f64 = 0.9;
/// At most this many records of the source are read, and this many keys of a target held.
const MAX_SOURCE_RECORDS: usize = 2_000_000;
const MAX_TARGET_KEYS: usize = 4_000_000;

#[derive(Debug, Clone)]
pub struct Suggestion {
    pub file: String,
    pub field: String,
    pub pos: u32,
    pub target: String,
    /// `None`: the target's id; else the unique field the values match.
    pub by: Option<String>,
    pub values: u64,
    pub matched: u64,
    pub distinct: u64,
    pub sample_matching: Vec<String>,
    pub sample_missing: Vec<String>,
    pub reverse: String,
}

impl Suggestion {
    pub fn rate(&self) -> f64 {
        if self.values == 0 {
            0.0
        } else {
            self.matched as f64 / self.values as f64
        }
    }

    pub fn command(&self) -> String {
        let key = self.by.as_ref().map(|k| format!(" --key {}", k)).unwrap_or_default();
        if crate::model::positional(&self.field).is_some() {
            // An undefined position has no name yet: the person chooses one.
            return format!("wmv catalog ref DB {} NAME {} --pos {} --reverse {}{}", self.file, self.target, self.pos, Catalog::propose_reverse(&self.file, &format!("F{}", self.pos)), key);
        }
        format!("wmv catalog ref DB {} {} {} --reverse {}{}", self.file, self.field, self.target, self.reverse, key)
    }

    pub fn to_json(&self) -> Json {
        jx::obj(vec![
            ("file", jx::s(&self.file)),
            ("field", jx::s(&self.field)),
            ("position", jx::n(self.pos as u64)),
            ("target", jx::s(&self.target)),
            ("by", jx::s(self.by.as_deref().unwrap_or("id"))),
            ("match_rate", Json::Num(format!("{:.4}", self.rate()))),
            ("values", jx::n(self.values)),
            ("matched", jx::n(self.matched)),
            ("distinct_values", jx::n(self.distinct)),
            ("sample_matching", jx::arr_s(self.sample_matching.iter().map(|s| s.as_str()))),
            ("sample_not_found", jx::arr_s(self.sample_missing.iter().map(|s| s.as_str()))),
            ("proposed_reverse_name", jx::s(&self.reverse)),
            ("command", jx::s(&self.command())),
            ("applied", jx::b(false)),
        ])
    }
}

/// A same-key set the data suggests (round C-SK, K7): two files whose ids (or unique field values) match each other's.
#[derive(Debug, Clone)]
pub struct SkSuggestion {
    pub files: [String; 2],
    /// Each file's joining key: `id`, or the unique field's name.
    pub by: [String; 2],
    pub matched: u64,
    pub sizes: [u64; 2],
    pub samples: Vec<String>,
}

impl SkSuggestion {
    /// The share of the larger side that the other side holds: both sides match at least this much.
    pub fn rate(&self) -> f64 {
        let big = self.sizes[0].max(self.sizes[1]);
        if big == 0 {
            0.0
        } else {
            self.matched as f64 / big as f64
        }
    }

    pub fn command(&self) -> String {
        let one = |i: usize| if self.by[i] == "id" { self.files[i].clone() } else { format!("{}.{}", self.files[i], self.by[i]) };
        format!("wmv catalog same-key {}_{} {} {} --db DB", self.files[0], self.files[1], one(0), one(1))
    }

    pub fn to_json(&self) -> Json {
        jx::obj(vec![
            ("kind", jx::s("same_key")),
            ("files", jx::arr_s(self.files.iter().map(|s| s.as_str()))),
            ("by", jx::arr_s(self.by.iter().map(|s| s.as_str()))),
            ("match_rate", Json::Num(format!("{:.4}", self.rate()))),
            ("matched", jx::n(self.matched)),
            ("samples", jx::arr_s(self.samples.iter().map(|s| s.as_str()))),
            ("command", jx::s(&self.command())),
            ("applied", jx::b(false)),
        ])
    }
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub suggestions: Vec<Suggestion>,
    /// Same-key sets the data suggests (shown after the relationships).
    pub same_key: Vec<SkSuggestion>,
    pub notes: Vec<String>,
}

impl Report {
    pub fn to_json(&self) -> Json {
        let mut all: Vec<Json> = self.suggestions.iter().map(|s| s.to_json()).collect();
        all.extend(self.same_key.iter().map(|s| s.to_json()));
        jx::obj(vec![
            ("suggestions", Json::Arr(all)),
            ("notes", jx::arr_s(self.notes.iter().map(|s| s.as_str()))),
            ("applied", jx::b(false)),
        ])
    }

    pub fn text(&self) -> String {
        if self.suggestions.is_empty() && !self.same_key.is_empty() {
            let mut o = String::new();
            for s in &self.same_key {
                o.push_str(&format!("{} and {} may be a same-key set: {:.1}% of their keys ({} and {}) match, e.g. {}\n    to accept: {}\n", s.files[0], s.files[1], s.rate() * 100.0, s.by[0], s.by[1], s.samples.join(", "), s.command()));
            }
            for n in &self.notes {
                o.push_str(&format!("note: {}\n", n));
            }
            o.push_str("nothing was applied\n");
            return o;
        }
        if self.suggestions.is_empty() {
            let mut o = format!(
                "no relationship found: a suggestion needs a field of text or integer values with at least {} distinct values, {}% or more of which are the ids (or the values of a unique field) of another file; the file must hold records\n",
                MIN_DISTINCT,
                (MIN_RATE * 100.0).round()
            );
            for n in &self.notes {
                o.push_str(&format!("note: {}\n", n));
            }
            return o;
        }
        let mut o = String::new();
        for s in &self.suggestions {
            o.push_str(&format!(
                "{}.{} -> {}{}: {:.1}% of {} values match ({} distinct)\n    matching, e.g. {}\n",
                s.file,
                s.field,
                s.target,
                s.by.as_ref().map(|k| format!(" by {}", k)).unwrap_or_default(),
                s.rate() * 100.0,
                s.values,
                s.distinct,
                s.sample_matching.join(", ")
            ));
            if !s.sample_missing.is_empty() {
                o.push_str(&format!("    not found, e.g. {}\n", s.sample_missing.join(", ")));
            }
            o.push_str(&format!("    to accept: {}\n", s.command()));
        }
        for s in &self.same_key {
            o.push_str(&format!("{} and {} may be a same-key set: {:.1}% of their keys ({} and {}) match, e.g. {}\n    to accept: {}\n", s.files[0], s.files[1], s.rate() * 100.0, s.by[0], s.by[1], s.samples.join(", "), s.command()));
        }
        for n in &self.notes {
            o.push_str(&format!("note: {}\n", n));
        }
        o.push_str("nothing was applied\n");
        o
    }
}

/// The values of the candidate field: `(value, how many times)`, and the number of values.
struct Source {
    file: String,
    field: String,
    pos: u32,
    counts: HashMap<String, u64>,
    values: u64,
}

fn candidates(m: &FileMeta, widest: u32) -> Vec<(String, u32)> {
    match &m.def {
        Some(d) => d
            .fields
            .iter()
            .filter(|f| eligible(f, m))
            .map(|f| (f.name.clone(), f.pos))
            .chain((1..=widest).filter(|p| d.field_at(*p).is_none() && !m.is_encrypted(*p)).map(|p| (format!("F{}", p), p)))
            .collect(),
        None => (1..=widest).filter(|p| !m.is_encrypted(*p)).map(|p| (format!("F{}", p), p)).collect(),
    }
}

fn eligible(f: &FieldDef, m: &FileMeta) -> bool {
    f.computed.is_none() && !f.is_ref() && !m.is_encrypted(f.pos) && matches!(f.ty, FieldType::Text | FieldType::Integer | FieldType::Auto)
}

impl Catalog {
    /// `catalog suggest`: relationships the data suggests, for one file or every file.
    pub fn suggest(&self, file: Option<&str>) -> Result<Report> {
        let st = self.state();
        let snap = self.db.store().snapshot()?;
        suggest(&st, &snap.as_ref(), file)
    }
}

pub fn suggest(st: &State, r: &dyn store::Rd, file: Option<&str>) -> Result<Report> {
    let mut rep = Report::default();
    let sources: Vec<&FileMeta> = match file {
        Some(f) => match st.file(f) {
            Ok(Some(m)) => vec![m],
            Ok(None) => return Err(Error::NotFound(format!("there is no file {}", f))),
            Err(n) => return Err(Error::Invalid(format!("{} names several files ({})", f, n.join(", ")))),
        },
        None => st.files.values().collect(),
    };
    // Target keys, read once each: ids and unique fields.
    let mut targets: BTreeMap<(String, Option<String>), HashSet<String>> = BTreeMap::new();
    for (name, m) in &st.files {
        let mut ids: HashSet<String> = HashSet::new();
        let mut uniques: Vec<(&FieldDef, HashSet<String>)> = m.def.iter().flat_map(|d| d.fields.iter()).filter(|f| f.unique && eligible(f, m)).map(|f| (f, HashSet::new())).collect();
        let mut from: Option<Vec<u8>> = None;
        let mut too_big = false;
        loop {
            let page = r.range(m.row.ks, from.as_deref(), None, Direction::Forward, Some(10_000))?;
            if page.is_empty() {
                break;
            }
            for (id, data) in &page {
                ids.insert(String::from_utf8_lossy(id).into_owned());
                for (f, set) in uniques.iter_mut() {
                    for (_, _, v) in rec::leaves(rec::field_slice(data, f.pos), f.shape) {
                        set.insert(v);
                    }
                }
            }
            if ids.len() > MAX_TARGET_KEYS {
                too_big = true;
                break;
            }
            let mut last = page.last().expect("not empty").0.clone();
            last.push(0);
            from = Some(last);
            if page.len() < 10_000 {
                break;
            }
        }
        if too_big {
            rep.notes.push(format!("{} has more than {} records: it was not tried as a target", name, MAX_TARGET_KEYS));
            continue;
        }
        if !ids.is_empty() {
            targets.insert((name.clone(), None), ids);
        }
        for (f, set) in uniques {
            if !set.is_empty() {
                targets.insert((name.clone(), Some(f.name.clone())), set);
            }
        }
    }
    for m in sources {
        let name = &m.row.name;
        // The widest record decides which undefined positions are looked at.
        let mut widest = 0u32;
        let mut counted = 0usize;
        let mut from: Option<Vec<u8>> = None;
        let mut sample_recs: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        loop {
            let page = r.range(m.row.ks, from.as_deref(), None, Direction::Forward, Some(10_000))?;
            if page.is_empty() {
                break;
            }
            for (id, data) in page.iter() {
                widest = widest.max(data.split(|b| *b == record::FIELD_MARK).count() as u32);
                sample_recs.push((id.clone(), data.clone()));
            }
            counted += page.len();
            if counted >= MAX_SOURCE_RECORDS {
                rep.notes.push(format!("{}: only the first {} records were read", name, MAX_SOURCE_RECORDS));
                break;
            }
            let mut last = page.last().expect("not empty").0.clone();
            last.push(0);
            from = Some(last);
            if page.len() < 10_000 {
                break;
            }
        }
        if sample_recs.is_empty() {
            continue;
        }
        let cands = candidates(m, widest.min(200));
        for (fname, pos) in cands {
            let shape = m.def.as_ref().and_then(|d| d.field_at(pos)).map_or(crate::model::Shape::Multi2, |f| f.shape);
            let mut src = Source { file: name.clone(), field: fname.clone(), pos, counts: HashMap::new(), values: 0 };
            for (_, data) in &sample_recs {
                for (_, _, v) in rec::leaves(rec::field_slice(data, pos), shape) {
                    *src.counts.entry(v).or_default() += 1;
                    src.values += 1;
                }
            }
            if src.counts.len() < MIN_DISTINCT {
                // too little evidence to suggest from (two customers in a dozen orders match any list of two ids), but a person
                // who knows it is a reference should be told why nothing was offered, not left to guess
                if !src.counts.is_empty() {
                    for ((tfile, tby), keys) in &targets {
                        if tfile == name && tby.as_deref().is_some_and(|k| k.eq_ignore_ascii_case(&fname)) {
                            continue;
                        }
                        let matched: u64 = src.counts.iter().filter(|(v, _)| keys.contains(*v)).map(|(_, c)| *c).sum();
                        if matched as f64 / src.values as f64 >= MIN_RATE {
                            rep.notes.push(format!(
                                "{}.{} holds only {} distinct value(s), all found in {}{}: a relationship is suggested from at least {} distinct values, so none is offered; if it is a reference, make it with `wmv catalog ref`",
                                name,
                                fname,
                                src.counts.len(),
                                tfile,
                                tby.as_ref().map(|k| format!(" ({})", k)).unwrap_or_default(),
                                MIN_DISTINCT
                            ));
                        }
                    }
                }
                continue;
            }
            for ((tfile, tby), keys) in &targets {
                // A field is never its own target.
                if tfile == name && tby.as_deref().is_some_and(|k| k.eq_ignore_ascii_case(&fname)) {
                    continue;
                }
                let matched: u64 = src.counts.iter().filter(|(v, _)| keys.contains(*v)).map(|(_, c)| *c).sum();
                let rate = matched as f64 / src.values as f64;
                if rate < MIN_RATE {
                    continue;
                }
                let mut hit: Vec<&String> = src.counts.keys().filter(|v| keys.contains(*v)).collect();
                hit.sort();
                let mut miss: Vec<&String> = src.counts.keys().filter(|v| !keys.contains(*v)).collect();
                miss.sort();
                rep.suggestions.push(Suggestion {
                    file: src.file.clone(),
                    field: src.field.clone(),
                    pos: src.pos,
                    target: tfile.clone(),
                    by: tby.clone(),
                    values: src.values,
                    matched,
                    distinct: src.counts.len() as u64,
                    sample_matching: hit.iter().take(3).map(|s| s.to_string()).collect(),
                    sample_missing: miss.iter().take(3).map(|s| s.to_string()).collect(),
                    reverse: Catalog::propose_reverse(name, &src.field),
                });
            }
        }
    }
    // Same-key sets: two files whose ids (or unique field values) match each other's (K7).
    let keys: Vec<(&(String, Option<String>), &HashSet<String>)> = targets.iter().collect();
    for (i, (ka, sa)) in keys.iter().enumerate() {
        for (kb, sb) in keys.iter().skip(i + 1) {
            if ka.0 == kb.0 {
                continue;
            }
            if let Some(f) = file {
                if !ka.0.eq_ignore_ascii_case(f) && !kb.0.eq_ignore_ascii_case(f) {
                    continue;
                }
            }
            if st.same_key.values().any(|s| s.member(&ka.0).is_some() && s.member(&kb.0).is_some()) {
                continue;
            }
            let (small, big) = if sa.len() <= sb.len() { (sa, sb) } else { (sb, sa) };
            let mut hit: Vec<&String> = small.iter().filter(|v| big.contains(*v)).collect();
            if hit.len() < MIN_DISTINCT || (hit.len() as f64) < MIN_RATE * big.len() as f64 {
                continue;
            }
            hit.sort();
            rep.same_key.push(SkSuggestion {
                files: [ka.0.clone(), kb.0.clone()],
                by: [ka.1.clone().unwrap_or_else(|| "id".into()), kb.1.clone().unwrap_or_else(|| "id".into())],
                matched: hit.len() as u64,
                sizes: [sa.len() as u64, sb.len() as u64],
                samples: hit.iter().take(3).map(|s| s.to_string()).collect(),
            });
        }
    }
    // Several targets can match one field (small id sets inside bigger ones): the tighter
    // match first, then the larger evidence; a field that matches by id and by a unique field of the
    // same file lists both.
    rep.suggestions.sort_by(|a, b| {
        (a.file.as_str(), a.field.as_str()).cmp(&(b.file.as_str(), b.field.as_str())).then(b.rate().partial_cmp(&a.rate()).unwrap_or(std::cmp::Ordering::Equal)).then(b.distinct.cmp(&a.distinct)).then(a.target.cmp(&b.target))
    });
    Ok(rep)
}
