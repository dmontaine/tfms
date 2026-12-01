// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Applying a dictionary plan to the catalog, and the report of a dictionary import (text and
//! `--json`). The same report is made for a real import and for `--dry-run`; a dry run applies
//! the plan to a scratch catalog that holds no data, so the compile verdicts of the computed
//! fields are the catalog's own.

use crate::dict::Plan;
use catalog::jx;
use catalog::Catalog;
use std::collections::HashMap;
use text::json::Json;

/// What applying the plan to a catalog did.
#[derive(Default)]
pub struct Outcome {
    /// The change that stopped the import (the file could not be described at all).
    pub fatal: Option<String>,
    /// Changes the catalog refused: (what, why). The rest were applied.
    pub refused: Vec<(String, String)>,
    /// Computed field name -> the compile error, None when it compiles.
    pub compile: HashMap<String, Option<String>>,
    /// `catalog check` of the imported file: (records, values that do not fit, examples).
    pub check: Option<(u64, u64, Vec<String>)>,
}

/// Applies the plan's changes to `cat` (the file's row must exist, or the first change makes it).
pub fn apply(cat: &Catalog, file: &str, plan: &Plan, check: bool) -> Outcome {
    let mut out = Outcome::default();
    if let Err(e) = cat.reload() {
        out.fatal = Some(format!("the catalog cannot be read again: {}", e));
        return out;
    }
    for (i, p) in plan.ops.iter().enumerate() {
        match cat.apply("tfmd conv", "local", &p.op) {
            Ok(_) => {}
            Err(e) if i < 2 => {
                out.fatal = Some(format!("{} stopped the import: {}", p.subject, e));
                return out;
            }
            Err(e) => out.refused.push((p.subject.clone(), e.to_string())),
        }
    }
    let st = cat.state();
    let def = st.files.get(file).and_then(|m| m.def.as_ref());
    for c in &plan.computed {
        if out.refused.iter().any(|(s, _)| *s == c.name) {
            continue;
        }
        let err = def.and_then(|d| d.field(&c.name)).and_then(|f| f.computed.as_ref()).and_then(|c| c.error.as_ref()).map(|e| e.to_string());
        out.compile.insert(c.name.clone(), err);
    }
    if check {
        out.check = match cat.check_file(file) {
            Ok(r) => Some((r.records as u64, r.total as u64, r.examples.iter().take(5).cloned().collect())),
            Err(e) => {
                out.refused.push(("catalog check".into(), e.to_string()));
                None
            }
        };
    }
    out
}

/// What the report says besides the plan.
pub struct Context<'a> {
    pub file: &'a str,
    pub dict_label: &'a str,
    /// The database as the user named it (`DB` when a dry run names none).
    pub database: &'a str,
    pub dry_run: bool,
    pub read: usize,
    pub written: usize,
    pub skipped: usize,
    pub merged: usize,
    pub merge_lines: &'a [String],
}

fn next_steps(plan: &Plan, c: &Context) -> Vec<String> {
    let mut v = vec![format!("tfmd catalog check {} --db {}   (every value that does not fit its field, by field)", c.file, c.database)];
    let typed: Vec<&str> = plan.fields.iter().filter(|f| f.invalid == 0).map(|f| f.name.as_str()).take(1).collect();
    if let Some(f) = typed.first() {
        v.push(format!("tfmd catalog checked {} {} on --db {}   (turn enforcement on for a field that reports no violation; imported fields arrive unchecked)", c.file, f, c.database));
    }
    if plan.review.is_empty() && plan.computed.is_empty() && plan.suggestions.is_empty() {
        return v;
    }
    v.push("read the review items, the computed fields marked needs review, and the ref suggestions above; none of them was applied for you".into());
    v
}

/// The text report, one line each.
pub fn text(plan: &Plan, out: &Outcome, c: &Context) -> Vec<String> {
    let mut l: Vec<String> = Vec::new();
    l.push(format!("dictionary import of {} from {}{}", c.file, c.dict_label, if c.dry_run { " (dry run: nothing was written)" } else { "" }));
    l.push(format!("data: read {}, written {}, skipped {}{}", c.read, c.written, c.skipped, if c.merged > 0 { format!(", merged {}", c.merged) } else { String::new() }));
    l.push(format!("summary: {}", plan.summary));
    l.push(format!("fields {} (described, none enforced):", if c.dry_run { "that would be created" } else { "created" }));
    for f in &plan.fields {
        let mut s = format!("  {} pos {} {} {}", f.name, f.pos, f.ty, f.shape);
        if let Some(g) = &f.group {
            s.push_str(&format!(" group {}", g));
        }
        s.push_str(&format!(" from {}: {}", f.item, f.why));
        if let Some(p) = &f.pattern {
            s.push_str(&format!("; display pattern {}", p));
        }
        if f.converted + f.kept > 0 {
            s.push_str(&format!("; {} converted, {} kept as is", f.converted, f.kept));
        }
        if f.invalid > 0 {
            s.push_str(&format!(", {} not valid for {}", f.invalid, f.ty));
        }
        l.push(s);
    }
    if !plan.groups.is_empty() {
        l.push("groups (associations, and one for each field with subvalues in none):".into());
        for (g, m) in &plan.groups {
            l.push(format!("  {}: {}", g, m.join(", ")));
        }
    }
    if !plan.computed.is_empty() {
        l.push("computed fields (all marked needs review):".into());
        for cf in &plan.computed {
            let verdict = match out.compile.get(&cf.name) {
                Some(None) => "compiles".to_string(),
                Some(Some(e)) => format!("does not compile ({}); kept with its error", e),
                None if c.dry_run || out.fatal.is_some() => "not applied".to_string(),
                None => "refused by the catalog".to_string(),
            };
            l.push(format!("  {} {} from {}: {} = {}; {}", cf.name, cf.ty, cf.item, cf.why, cf.expr, verdict));
        }
    }
    if !plan.not_created.is_empty() {
        l.push("not created:".into());
        for n in &plan.not_created {
            l.push(format!("  {} ({}): {}", n.item, n.kind, n.why));
        }
    }
    if !plan.suggestions.is_empty() {
        l.push("ref suggestions (none created):".into());
        for s in &plan.suggestions {
            l.push(format!("  {}: {}", s.from, s.text));
            l.push(format!("    {}", s.command));
        }
    }
    if !plan.notes.is_empty() {
        l.push("notes:".into());
        for n in &plan.notes {
            l.push(format!("  {}", n));
        }
    }
    let review: Vec<String> = c.merge_lines.iter().cloned().chain(plan.review.iter().cloned()).chain(out.refused.iter().map(|(w, e)| format!("{} was refused by the catalog: {}", w, e))).collect();
    if !review.is_empty() {
        l.push(format!("review ({} item(s) need a person):", review.len()));
        for r in &review {
            l.push(format!("  {}", r));
        }
    }
    match &out.check {
        Some((records, total, ex)) => {
            l.push(format!("catalog check: {} record(s), {} value(s) that do not fit their field's type", records, total));
            for e in ex {
                l.push(format!("  e.g. {}", e));
            }
        }
        None => l.push(format!("catalog check would report {} value(s) that do not fit their field's type (counted from the converted values)", plan.invalid_total())),
    }
    l.push("next steps:".into());
    for s in next_steps(plan, c) {
        l.push(format!("  {}", s));
    }
    l
}

fn sarr(v: impl IntoIterator<Item = String>) -> Json {
    Json::Arr(v.into_iter().map(|s| Json::Str(s)).collect())
}

/// The same report as one JSON document.
pub fn json(plan: &Plan, out: &Outcome, c: &Context) -> Json {
    let fields = plan
        .fields
        .iter()
        .map(|f| {
            jx::obj(vec![
                ("name", jx::s(&f.name)),
                ("pos", jx::n(f.pos as u64)),
                ("type", jx::s(&f.ty)),
                ("shape", jx::s(&f.shape)),
                ("group", f.group.as_deref().map(jx::s).unwrap_or(Json::Null)),
                ("item", jx::s(&f.item)),
                ("why", jx::s(&f.why)),
                ("pattern", f.pattern.as_deref().map(jx::s).unwrap_or(Json::Null)),
                ("heading", f.heading.as_deref().map(jx::s).unwrap_or(Json::Null)),
                ("converted", jx::n(f.converted)),
                ("kept_as_is", jx::n(f.kept)),
                ("invalid", jx::n(f.invalid)),
                ("examples", sarr(f.examples.clone())),
            ])
        })
        .collect();
    let computed = plan
        .computed
        .iter()
        .map(|cf| {
            let (compiles, error) = match out.compile.get(&cf.name) {
                Some(None) => (Json::Bool(true), Json::Null),
                Some(Some(e)) => (Json::Bool(false), jx::s(e)),
                None => (Json::Null, Json::Null),
            };
            jx::obj(vec![
                ("name", jx::s(&cf.name)),
                ("type", jx::s(&cf.ty)),
                ("item", jx::s(&cf.item)),
                ("expression", jx::s(&cf.expr)),
                ("view_of", cf.view_of.as_deref().map(jx::s).unwrap_or(Json::Null)),
                ("why", jx::s(&cf.why)),
                ("needs_review", jx::b(true)),
                ("compiles", compiles),
                ("error", error),
            ])
        })
        .collect();
    let groups = plan.groups.iter().map(|(g, m)| jx::obj(vec![("name", jx::s(g)), ("fields", sarr(m.clone()))])).collect();
    let not_created = plan.not_created.iter().map(|n| jx::obj(vec![("item", jx::s(&n.item)), ("kind", jx::s(&n.kind)), ("why", jx::s(&n.why))])).collect();
    let suggestions = plan.suggestions.iter().map(|s| jx::obj(vec![("from", jx::s(&s.from)), ("file", jx::s(&s.file)), ("field", jx::s(&s.field)), ("text", jx::s(&s.text)), ("command", jx::s(&s.command))])).collect();
    let review: Vec<String> = c.merge_lines.iter().cloned().chain(plan.review.iter().cloned()).chain(out.refused.iter().map(|(w, e)| format!("{} was refused by the catalog: {}", w, e))).collect();
    let check = match &out.check {
        Some((r, t, ex)) => jx::obj(vec![("records", jx::n(*r)), ("invalid", jx::n(*t)), ("estimated", jx::b(false)), ("examples", sarr(ex.clone()))]),
        None => jx::obj(vec![("records", jx::n(c.written as u64)), ("invalid", jx::n(plan.invalid_total())), ("estimated", jx::b(true)), ("examples", Json::Arr(vec![]))]),
    };
    jx::obj(vec![
        ("file", jx::s(c.file)),
        ("dictionary", jx::s(c.dict_label)),
        ("dry_run", jx::b(c.dry_run)),
        ("data", jx::obj(vec![("read", jx::n(c.read as u64)), ("written", jx::n(c.written as u64)), ("skipped", jx::n(c.skipped as u64)), ("merged", jx::n(c.merged as u64))])),
        ("summary", jx::s(&plan.summary)),
        ("fields", Json::Arr(fields)),
        ("groups", Json::Arr(groups)),
        ("computed", Json::Arr(computed)),
        ("not_created", Json::Arr(not_created)),
        ("suggestions", Json::Arr(suggestions)),
        ("notes", sarr(plan.notes.clone())),
        ("review", sarr(review)),
        ("check", check),
        ("stopped", out.fatal.as_deref().map(jx::s).unwrap_or(Json::Null)),
        ("next_steps", sarr(next_steps(plan, c))),
    ])
}
