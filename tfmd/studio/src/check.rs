// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Checking a project against the catalog and its own programs (studio API sections 2 to 4):
//! what the JSON schemas cannot say.  A form's file and fields, a widget that fits the type, a
//! path through refs, a writable group that lists all its columns, rules over single-valued
//! fields of the form, handlers with the right signature, saved queries that resolve and do not
//! write a list, apps that name forms and queries that exist.  The forms are RESOLVED here and
//! frozen into the deployment: the field list by stable catalog field id, with types, masking,
//! capabilities, row scope and rules.

use crate::diag::Diag;
use crate::formats::{self, default_widget, widget_fits};
use crate::loc::{Kind, Node};
use crate::rules::{self, RType};
use auth::jx::{self, Get};
use catalog::model::Shape;
use catalog::{FieldDef, FieldType, FileDef, FileMeta, State};
use programs::deploy::{ProgInfo, ProjectFile};
use query::resolve::{Hop, Last, RCond, RExpr, RPath, Resolved, Resolver};
use query::Params;
use std::collections::BTreeMap;
use text::json::Json;

/// What a check is given.
pub struct Input<'a> {
    pub files: &'a [ProjectFile],
    /// The programs of the bundle that compiled.
    pub infos: &'a BTreeMap<String, ProgInfo>,
    /// Every program of the bundle, compiled or not.
    pub program_names: &'a [String],
    /// The catalog; without it the checks that need it are skipped (and a warning says so).
    pub catalog: Option<&'a State>,
    /// Files of the project in the wrong place or wrongly named: (path, code, message).
    pub misplaced: &'a [(String, &'static str, String)],
    /// The sources of the programs of the bundle (lower-case name to text): the modules a formulas file `use`s.
    pub sources: &'a BTreeMap<String, String>,
}

pub struct Checked {
    pub diags: Vec<Diag>,
    /// The forms resolved, in the form that is frozen into the deployment (names are the file names).
    pub frozen: Vec<Json>,
}

impl Checked {
    pub fn ok(&self) -> bool {
        !self.diags.iter().any(Diag::is_error)
    }

    /// The frozen forms as stored with a version (a JSON array), None when there are none.
    pub fn frozen_text(&self) -> Option<String> {
        if self.frozen.is_empty() {
            None
        } else {
            Some(Json::Arr(self.frozen.clone()).to_text())
        }
    }
}

/// The path shown for a project file.
pub fn project_path(f: &ProjectFile) -> String {
    if f.kind == "formulas" {
        return format!("formulas/{}.bas", f.name);
    }
    let (_, suffix, dir) = programs::deploy::JSON_KINDS.iter().find(|(k, _, _)| *k == f.kind).copied().unwrap_or(("", ".json", ""));
    format!("{}/{}{}", dir, f.name, suffix)
}

pub fn base_type(t: &FieldType) -> &'static str {
    match t {
        FieldType::Text | FieldType::Auto => "text",
        FieldType::Number(_) => "number",
        FieldType::Integer => "integer",
        FieldType::Date => "date",
        FieldType::Time => "time",
        FieldType::DateTime => "datetime",
        FieldType::Boolean => "boolean",
        FieldType::Binary => "binary",
        FieldType::Ref => "ref",
    }
}

/// Types that may replace one another without breaking a form or a query written for it.
pub fn same_family(a: &str, b: &str) -> bool {
    let fam = |t: &str| match t {
        "number" | "integer" => "number",
        o => match o {
            "text" => "text",
            "date" => "date",
            "time" => "time",
            "datetime" => "datetime",
            "boolean" => "boolean",
            "ref" => "ref",
            _ => "binary",
        },
    };
    fam(a) == fam(b)
}

fn nearest(word: &str, names: &[String]) -> Option<String> {
    query::error::nearest(word, names).into_iter().next()
}

/// A saved query in the project: its file, its text and its parsed form.
struct Parsed<'a> {
    file: &'a ProjectFile,
    path: String,
    node: Node,
}

pub fn check_project(inp: &Input) -> Checked {
    let mut diags: Vec<Diag> = Vec::new();
    for (path, code, msg) in inp.misplaced {
        diags.push(Diag::file(path, code, msg.clone()));
    }
    if inp.catalog.is_none() && !inp.files.is_empty() {
        diags.push(Diag::file("project", "check.no_catalog", "no database was named, so nothing was checked against its catalog (files, fields, types, paths, queries)").warning());
    }
    let mut parsed: BTreeMap<(String, String), Parsed> = BTreeMap::new();
    for f in inp.files {
        let path = project_path(f);
        if f.kind == "formulas" {
            // formula blocks, not JSON: read against the catalog and the declared files (names stage 6)
            check_formulas(f, &path, inp, &mut diags);
            continue;
        }
        let (node, ds) = formats::validate(&f.kind, &path, &f.text);
        let bad = ds.iter().any(Diag::is_error);
        diags.extend(ds);
        if let (Some(node), false) = (node, bad) {
            parsed.insert((f.kind.clone(), f.name.clone()), Parsed { file: f, path, node });
        }
    }
    let mut frozen = Vec::new();
    let query_names: Vec<String> = inp.files.iter().filter(|f| f.kind == "query").map(|f| f.name.clone()).collect();
    let form_names: Vec<String> = inp.files.iter().filter(|f| f.kind == "form").map(|f| f.name.clone()).collect();
    let report_names: Vec<String> = inp.files.iter().filter(|f| f.kind == "report").map(|f| f.name.clone()).collect();
    let dashboard_names: Vec<String> = inp.files.iter().filter(|f| f.kind == "dashboard").map(|f| f.name.clone()).collect();
    for p in parsed.values() {
        match p.file.kind.as_str() {
            "query" => {
                if let Some(st) = inp.catalog {
                    check_query(p, st, &mut diags);
                }
            }
            "form" => {
                if let Some(st) = inp.catalog {
                    if let Some(j) = check_form(p, st, inp, &parsed, &mut diags) {
                        frozen.push(j);
                    }
                }
            }
            "fragment" => check_fragment(p, &mut diags),
            "app" => check_app(p, &form_names, &query_names, &report_names, &dashboard_names, &mut diags),
            "dashboard" => check_dashboard(p, &parsed, &query_names, inp.catalog, &mut diags),
            "file" => check_declaration(p, inp, &mut diags),
            "report" => {
                if let Some(st) = inp.catalog {
                    check_report(p, &parsed, &query_names, st, &mut diags);
                }
            }
            _ => {}
        }
    }
    Checked { diags, frozen }
}

// ---- file declarations ---------------------------------------------------------------------------

/// `files/NAME.file.json`: every field's type is a type of the catalog (`text`, `number`, `number(2)`, `integer`, `date`, `time`,
/// `datetime`, `boolean`) or the name of a file (a ref), and no field name holds a dot (the dot means "a member of").  Each problem
/// names the file.
fn check_declaration(p: &Parsed, inp: &Input, diags: &mut Vec<Diag>) {
    let mut files: Vec<String> = inp.files.iter().filter(|f| f.kind == "file").map(|f| f.name.to_ascii_lowercase()).collect();
    if let Some(st) = inp.catalog {
        files.extend(st.files.keys().map(|k| k.to_ascii_lowercase()));
    }
    let mut fields: Vec<&Node> = p.node.get("fields").and_then(Node::as_arr).map(|a| a.iter().collect()).unwrap_or_default();
    for g in p.node.get("groups").and_then(Node::as_arr).unwrap_or(&[]) {
        fields.extend(g.get("fields").and_then(Node::as_arr).unwrap_or(&[]));
    }
    // every computed field has its formula: written in the declaration, or a block of formulas/FILE.bas
    let blocks: Vec<basic_check::formula::Block> = inp.files.iter().find(|f| f.kind == "formulas" && f.name == p.file.name).map(|f| basic_check::formula::blocks(&f.text).0).unwrap_or_default();
    for c in p.node.get("computed").and_then(Node::as_arr).unwrap_or(&[]) {
        let Some(n) = c.get("name") else { continue };
        let name = n.as_str().unwrap_or("");
        if c.get("formula").is_none() && !blocks.iter().any(|b| b.name.eq_ignore_ascii_case(name)) {
            diags.push(Diag::at(&p.path, &p.file.text, n.at, "file.computed_no_formula", format!("{}: the computed field {} has no formula: write `formula {} as TYPE ... end formula` in formulas/{}.bas, or a \"formula\" in the declaration", p.path, name, name, p.file.name)));
        }
    }
    for f in fields {
        if let Some(n) = f.get("name") {
            if n.as_str().is_some_and(|s| s.contains('.')) {
                diags.push(Diag::at(&p.path, &p.file.text, n.at, "file.field_name", format!("{}: the field name {:?} holds a dot: names hold none (the dot means \"a member of\")", p.path, n.as_str().unwrap_or(""))).fix("use an underscore"));
            }
        }
        if let Some(t) = f.get("type") {
            let ty = t.as_str().unwrap_or("").trim().to_ascii_lowercase();
            if FieldType::parse(&ty).is_none() && !files.contains(&ty) {
                diags.push(Diag::at(&p.path, &p.file.text, t.at, "file.unknown_type", format!("{}: {:?} is not a type (text, number, number(N), integer, date, time, datetime, boolean) and not the name of a file", p.path, t.as_str().unwrap_or(""))));
            }
        }
    }
}

// ---- formulas ------------------------------------------------------------------------------------

/// What the formulas of a project are read against: the catalog's files, and the files the project declares (a declaration is the
/// file as it will be once the version is promoted: its fields, groups and computed fields).
pub fn declared_schema(files: &[ProjectFile], catalog: Option<&State>) -> basic_check::Catalog {
    let mut cat = match catalog {
        Some(st) => catalog::computed::schema(st, None),
        None => basic_check::Catalog::default(),
    };
    let declared: Vec<(String, Json)> = files.iter().filter(|f| f.kind == "file").filter_map(|f| text::json::parse(&f.text).ok().map(|j| (f.name.clone(), j))).collect();
    let mut names: Vec<String> = declared.iter().map(|(d, _)| d.to_ascii_lowercase()).collect();
    names.extend(cat.detail.keys().cloned());
    let known = |n: &str| names.iter().any(|k| k.eq_ignore_ascii_case(n));
    for (name, doc) in &declared {
        let key = name.to_ascii_lowercase();
        let mut det = cat.detail.remove(&key).unwrap_or_else(|| basic_check::FileDetail { name: name.clone(), ..Default::default() });
        let add = |fj: &Json, group: Option<&str>, computed: bool, det: &mut basic_check::FileDetail| {
            let Some(fname) = fj.str("name") else { return };
            let ty = fj.str("type").unwrap_or("text").trim().to_ascii_lowercase();
            let is_ref = FieldType::parse(&ty).is_none() && known(&ty);
            let d = basic_check::FieldDetail {
                name: fname.to_string(),
                ty: if is_ref { "ref".to_string() } else { ty.clone() },
                list: fj.boolean("list").unwrap_or(false) || group.is_some(),
                group: group.map(str::to_string),
                refto: if is_ref { Some(ty.clone()) } else { None },
                computed,
                required: fj.boolean("required").unwrap_or(false),
                pos: 1,
                protected: None,
            };
            det.fields.insert(fname.to_ascii_lowercase(), d);
        };
        for fj in doc.arr("fields").into_iter().flatten() {
            add(fj, None, false, &mut det);
        }
        for g in doc.arr("groups").into_iter().flatten() {
            let Some(gname) = g.str("name") else { continue };
            let mut members = Vec::new();
            for fj in g.arr("fields").into_iter().flatten() {
                add(fj, Some(gname), false, &mut det);
                if let Some(n) = fj.str("name") {
                    members.push(n.to_string());
                }
            }
            det.groups.insert(gname.to_ascii_lowercase(), (gname.to_string(), members));
        }
        for cj in doc.arr("computed").into_iter().flatten() {
            let group = cj.str("group");
            add(cj, group, true, &mut det);
            if let (Some(g), Some(n)) = (group, cj.str("name")) {
                if let Some(e) = det.groups.get_mut(&g.to_ascii_lowercase()) {
                    e.1.push(n.to_string());
                }
            }
        }
        cat.files.insert(key.clone(), det.fields.keys().cloned().collect());
        cat.detail.insert(key, det);
    }
    cat
}

/// `formulas/FILE.bas`: the formula blocks of the file FILE, read as `wmv basic check` reads them.
fn check_formulas(f: &ProjectFile, path: &str, inp: &Input, diags: &mut Vec<Diag>) {
    let cat = declared_schema(inp.files, inp.catalog);
    let opts = basic_check::Options { catalog: Some(cat), project: basic_check::Project::from_sources(std::sync::Arc::new(inp.sources.clone())), ..Default::default() };
    for d in basic_check::formula::check_file(path, &f.name, &f.text, &opts) {
        diags.push(Diag::from_basic(&d, path));
    }
}

// ---- reports -------------------------------------------------------------------------------------

/// The position in the file of what a report problem names (`detail`, `0`, `field`): the deepest node found.
fn node_at(root: &Node, path: &[String]) -> usize {
    let mut cur = root;
    for seg in path {
        let next = if seg.bytes().all(|b| b.is_ascii_digit()) { seg.parse::<usize>().ok().and_then(|i| cur.as_arr().and_then(|a| a.get(i))) } else { cur.get(seg) };
        match next {
            Some(n) => cur = n,
            None => break,
        }
    }
    cur.at
}

/// A report: its data is a saved query of the project or a tree that resolves, and every column, break,
/// aggregate, formula, parameter, nested group and format it names exists and fits (the `report` crate).
fn check_report(p: &Parsed, all: &BTreeMap<(String, String), Parsed>, query_names: &[String], st: &State, diags: &mut Vec<Diag>) {
    let rep = match report::model::Report::from_json(&p.node.to_json()) {
        Ok(r) => r,
        Err(m) => {
            diags.push(Diag::at(&p.path, &p.file.text, p.node.at, "report.invalid", m));
            return;
        }
    };
    let saved = |n: &str| all.get(&("query".to_string(), n.to_string())).map(|q| report::model::SavedQuery::from_json(&q.node.to_json()));
    let env = report::CheckEnv { st, saved: &saved, saved_names: query_names };
    for pr in report::check(&rep, &env) {
        let mut d = Diag::at(&p.path, &p.file.text, node_at(&p.node, &pr.at), pr.code, pr.message);
        if let Some(f) = pr.fix {
            d = d.fix(f);
        }
        if pr.warning {
            d = d.warning();
        }
        diags.push(d);
    }
}

// ---- apps ----------------------------------------------------------------------------------------

fn check_app(p: &Parsed, forms: &[String], queries: &[String], reports: &[String], dashboards: &[String], diags: &mut Vec<Diag>) {
    let Some(menu) = p.node.get("menu").and_then(Node::as_arr) else { return };
    // the forms the app itself lists: a report's `scope_form` is one of them
    let listed: Vec<&str> = menu.iter().filter_map(|i| i.get("form").and_then(Node::as_str)).collect();
    let mut seen_reports: Vec<&str> = Vec::new();
    for item in menu {
        if let Some(n) = item.get("report") {
            if let Some(name) = n.as_str() {
                if seen_reports.contains(&name) {
                    diags.push(Diag::at(&p.path, &p.file.text, n.at, "app.duplicate_report", format!("the report {:?} is listed twice in this app: one entry each, so it is clear whether a row scope applies", name)));
                }
                seen_reports.push(name);
            }
        }
        if let Some(n) = item.get("scope_form") {
            if item.get("report").is_none() {
                diags.push(Diag::at(&p.path, &p.file.text, n.at, "app.scope_form", "scope_form goes with a report entry: it names the form whose row scope limits the report".to_string()));
            } else if let Some(name) = n.as_str() {
                if !listed.contains(&name) {
                    diags.push(Diag::at(&p.path, &p.file.text, n.at, "app.scope_form", format!("the form {:?} is not in this app's menu: a report's scope_form must be a form the app lists", name)));
                }
            }
        }
        for (key, names, code) in [("form", forms, "app.unknown_form"), ("query", queries, "app.unknown_query"), ("report", reports, "app.unknown_report"), ("dashboard", dashboards, "app.unknown_dashboard")] {
            if let Some(n) = item.get(key) {
                let Some(name) = n.as_str() else { continue };
                if !names.iter().any(|x| x == name) {
                    let mut d = Diag::at(&p.path, &p.file.text, n.at, code, format!("the project has no {} {:?}", key, name));
                    if let Some(s) = nearest(name, names) {
                        d = d.fix(format!("did you mean {:?}?", s));
                    }
                    diags.push(d);
                }
            }
        }
    }
}

// ---- dashboards ----------------------------------------------------------------------------------

/// Where a dashboard's diagnostics are added.
struct Out<'a, 'b> {
    p: &'a Parsed<'a>,
    diags: &'b mut Vec<Diag>,
}

impl Out<'_, '_> {
    fn add(&mut self, n: &Node, code: &'static str, msg: String, fix: Option<String>) {
        let mut d = Diag::at(&self.p.path, &self.p.file.text, n.at, code, msg);
        if let Some(f) = fix {
            d = d.fix(f);
        }
        self.diags.push(d);
    }
}

/// A dashboard: every tile names a saved query of the project, passes it parameters it declares, and every column a tile names is a
/// column of that query's answer; a chart draws numbers (`chart.not_number`) of one value per row (`chart.many`), a figure is a count or a
/// number.  The same two chart codes as a report's chart element.
fn check_dashboard(p: &Parsed, all: &BTreeMap<(String, String), Parsed>, query_names: &[String], st: Option<&State>, diags: &mut Vec<Diag>) {
    let Some(tiles) = p.node.get("tiles").and_then(Node::as_arr) else { return };
    let own: Vec<String> = p.node.get("params").and_then(Node::as_arr).map(|a| a.iter().filter_map(|x| x.get("name").and_then(Node::as_str).map(str::to_string)).collect()).unwrap_or_default();
    let mut put = Out { p, diags };
    for tile in tiles {
        let Some(qn) = tile.get("query") else { continue };
        let Some(qname) = qn.as_str() else { continue };
        let Some(q) = all.get(&("query".to_string(), qname.to_string())) else {
            if !query_names.iter().any(|x| x == qname) {
                put.add(qn, "dashboard.unknown_query", format!("the project has no saved query {:?}", qname), nearest(qname, query_names).map(|s| format!("did you mean {:?}?", s)));
            }
            continue;
        };
        // the parameters: those the query declares, a value or `:name` of the dashboard's own
        let declared: Vec<(String, String, bool)> = q
            .node
            .get("params")
            .and_then(Node::as_arr)
            .map(|a| a.iter().filter_map(|x| Some((x.get("name")?.as_str()?.to_string(), x.get("type").and_then(Node::as_str).unwrap_or("text").to_string(), x.get("required").is_some_and(|r| matches!(r.kind, Kind::Bool(true)))))).collect())
            .unwrap_or_default();
        let given: &[crate::loc::Member] = match tile.get("params").map(|n| &n.kind) {
            Some(Kind::Obj(ms)) => ms,
            _ => &[],
        };
        for m in given {
            if !declared.iter().any(|(n, _, _)| *n == m.key) {
                let names: Vec<String> = declared.iter().map(|d| d.0.clone()).collect();
                put.add(&m.value, "dashboard.unknown_param", format!("the query {} has no parameter {:?}", qname, m.key), nearest(&m.key, &names).map(|s| format!("did you mean {:?}?", s)));
            }
            if let Some(r) = m.value.as_str().and_then(|s| s.strip_prefix(':')) {
                if !own.iter().any(|n| n == r) {
                    put.add(&m.value, "dashboard.unknown_param", format!("the dashboard has no parameter {:?} to pass on", r), nearest(r, &own).map(|s| format!("did you mean {:?}?", s)));
                }
            }
        }
        for (n, _, required) in &declared {
            if *required && !given.iter().any(|m| m.key == *n) {
                put.add(qn, "dashboard.missing_param", format!("the query {} needs the parameter {:?}: give it in this tile's params", qname, n), None);
            }
        }
        // the columns of the answer
        let Some(st) = st else { continue };
        let sq = report::model::SavedQuery::from_json(&q.node.to_json());
        let Ok(tree) = sq.to_tree() else { continue };
        let mut qp = Params::new();
        qp.insert("me".into(), Json::Str("x".into()));
        qp.insert("today".into(), Json::Str("2026-01-01".into()));
        for (n, t, _) in &declared {
            qp.insert(n.clone(), placeholder(t));
        }
        let Ok(bound) = report::bind::bind(st, &query::OpenHost, &qp, &tree) else { continue };
        let names = bound.names();
        let column = |put: &mut Out, n: &Node| -> Option<usize> {
            let word = n.as_str()?;
            match bound.col(word) {
                Some(i) => Some(i),
                None => {
                    put.add(n, "dashboard.unknown_column", format!("the answer of the query {} has no column {:?} (its columns: {})", qname, word, names.join(", ")), nearest(word, &names).map(|s| format!("did you mean {:?}?", s)));
                    None
                }
            }
        };
        let many = |put: &mut Out, n: &Node, i: usize| {
            let c = &bound.cols[i];
            if c.many {
                put.add(n, "chart.many", format!("{} holds several values per record: a chart draws one value for each row", c.name), None);
            }
        };
        let number = |put: &mut Out, n: &Node, i: usize, what: &str| {
            let c = &bound.cols[i];
            if !c.many && c.family != report::fmt::Family::Number {
                put.add(n, "chart.not_number", format!("{} is {}: {}", c.name, c.ty, what), None);
            }
        };
        if let Some(c) = tile.get("chart") {
            let kind = c.get("chart").and_then(Node::as_str).unwrap_or("");
            if let Some(x) = c.get("x") {
                if let Some(i) = column(&mut put, x) {
                    many(&mut put, x, i);
                    let col = &bound.cols[i];
                    if kind == "scatter" && !col.many && !matches!(col.family, report::fmt::Family::Number | report::fmt::Family::Date | report::fmt::Family::DateTime) {
                        put.add(x, "chart.not_number", format!("{} is {}: the x of a scatter chart is a number or a date", col.name, col.ty), None);
                    }
                }
            }
            for y in c.get("y").and_then(Node::as_arr).unwrap_or(&[]) {
                if let Some(i) = column(&mut put, y) {
                    many(&mut put, y, i);
                    number(&mut put, y, i, "a chart draws numbers");
                }
            }
            if let Some(s) = c.get("series_by") {
                if let Some(i) = column(&mut put, s) {
                    many(&mut put, s, i);
                }
            }
        }
        if let Some(f) = tile.get("figure") {
            if let Some(cn) = f.get("column") {
                if let Some(i) = column(&mut put, cn) {
                    let agg = f.get("aggregate").and_then(Node::as_str).unwrap_or("");
                    if agg != "count" {
                        number(&mut put, cn, i, "a figure other than a count works on a number");
                    }
                }
            }
        }
        if let Some(t) = tile.get("table") {
            for cn in t.get("columns").and_then(Node::as_arr).unwrap_or(&[]) {
                column(&mut put, cn);
            }
        }
    }
}

// ---- queries -------------------------------------------------------------------------------------

fn placeholder(ty: &str) -> Json {
    match ty {
        "number" | "integer" => Json::Num("0".into()),
        "boolean" => Json::Bool(false),
        "date" => Json::Str("2026-01-01".into()),
        "time" => Json::Str("12:00:00".into()),
        "datetime" => Json::Str("2026-01-01T12:00:00Z".into()),
        _ => Json::Str("x".into()),
    }
}

fn qerr_at(p: &Parsed, base: &Node, e: &query::QueryError, sentence: bool) -> Diag {
    let at = match (e.pos, sentence) {
        (Some((a, _)), true) => (base.at + 1 + a).min(p.file.text.len()),
        _ => base.at,
    };
    let mut d = Diag::at(&p.path, &p.file.text, at, "query.invalid", format!("{}: {}", e.code, e.message));
    if let Some(s) = e.suggestions.first() {
        d = d.fix(format!("did you mean {}?", s));
    }
    d
}

/// Reads and resolves the query of a `query/1` node against the catalog.  Errors are in `diags`.
fn resolve_query(p: &Parsed, st: &State, diags: &mut Vec<Diag>) -> Option<Resolved> {
    let (base, q) = if let Some(s) = p.node.get("sentence") {
        let text = s.as_str()?;
        match query::parse::parse(text) {
            Ok(q) => (s, q),
            Err(e) => {
                diags.push(qerr_at(p, s, &e, true));
                return None;
            }
        }
    } else {
        let t = p.node.get("tree")?;
        match query::Query::from_json(&t.to_json()) {
            Ok(q) => (t, q),
            Err(e) => {
                diags.push(qerr_at(p, t, &e, false));
                return None;
            }
        }
    };
    if q.to.is_some() {
        diags.push(Diag::at(&p.path, &p.file.text, base.at, "query.select_to", "SELECT ... TO (a saved list) is refused in a saved query: a query returns its rows, it does not write a list").fix("remove the TO name (and SAVE) from the query"));
        return None;
    }
    let mut params = Params::new();
    // :me and :today are the system's: any stored condition may use them
    params.insert("me".into(), Json::Str("x".into()));
    params.insert("today".into(), Json::Str("2026-01-01".into()));
    if let Some(ps) = p.node.get("params").and_then(Node::as_arr) {
        for x in ps {
            if let (Some(n), Some(t)) = (x.get("name").and_then(Node::as_str), x.get("type").and_then(Node::as_str)) {
                params.insert(n.to_string(), placeholder(t));
            }
        }
    }
    let r = Resolver::new(st, &query::OpenHost, &params, catalog::value::now_secs());
    let resolved = match r.resolve(&q) {
        Ok(x) => x,
        Err(e) => {
            diags.push(qerr_at(p, base, &e, p.node.get("sentence").is_some()));
            return None;
        }
    };
    // a fixed condition: resolved over the same file with the same parameters
    if let Some(w) = p.node.get("where_fixed") {
        let wq = match &w.kind {
            Kind::Str(s) => query::parse::parse_condition(&q.file, &s),
            _ => query::ast::cond_from(&w.to_json()).map(|c| query::Query { file: q.file.clone(), select: Some(c), explicit_lists: true, ..Default::default() }),
        };
        match wq {
            Ok(wq) => {
                if let Err(e) = r.resolve(&wq) {
                    diags.push(qerr_at(p, w, &e, false));
                    return None;
                }
            }
            Err(e) => {
                diags.push(qerr_at(p, w, &e, false));
                return None;
            }
        }
    }
    Some(resolved)
}

fn check_query(p: &Parsed, st: &State, diags: &mut Vec<Diag>) {
    // every parameter used must be declared and every one declared should be used
    let resolved = resolve_query(p, st, diags);
    if resolved.is_none() {
        return;
    }
    let text = p.node.get("sentence").and_then(Node::as_str).map(str::to_string).or_else(|| p.node.get("tree").map(|t| t.to_json().to_text())).unwrap_or_default();
    if let Some(ps) = p.node.get("params").and_then(Node::as_arr) {
        for x in ps {
            if let Some(n) = x.get("name").and_then(Node::as_str) {
                let used = text.contains(&format!(":{}", n)) || text.contains(&format!("\"param\":\"{}\"", n));
                if !used {
                    diags.push(Diag::at(&p.path, &p.file.text, x.at, "query.param_unused", format!("the parameter {:?} is declared but the query does not use it", n)).warning());
                }
            }
        }
    }
}

// ---- what a resolved query reads -----------------------------------------------------------------

/// A field a version depends on, with what it was when the version was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dep {
    /// Who depends on it: `form orders`, `query open`.
    pub by: String,
    pub file: String,
    pub field_id: u32,
    pub name: String,
    pub ty: String,
    pub group: Option<String>,
}

fn path_deps(by: &str, p: &RPath, out: &mut Vec<Dep>) {
    for h in &p.hops {
        match h {
            Hop::Fwd { from, field, .. } => out.push(dep_of(by, from, field)),
            Hop::Rev { file, field, .. } => out.push(dep_of(by, file, field)),
            // (a same-key member is no field: a saved query that names it is resolved again when the set changes, and so reported broken)
            Hop::SameKey { .. } => {}
        }
    }
    if let Last::Field { field_id: Some(id), .. } = &p.last {
        if let Some(f) = p.meta.def.as_ref().and_then(|d| d.field_by_id(*id)) {
            out.push(dep_of(by, &p.file, f));
        }
    }
}

fn dep_of(by: &str, file: &str, f: &FieldDef) -> Dep {
    Dep { by: by.to_string(), file: file.to_string(), field_id: f.id, name: f.name.clone(), ty: base_type(&f.ty).to_string(), group: f.group.clone() }
}

fn expr_deps(by: &str, e: &RExpr, out: &mut Vec<Dep>) {
    path_deps(by, e.path(), out);
}

fn cond_deps(by: &str, c: &RCond, out: &mut Vec<Dep>) {
    match c {
        RCond::And(v) | RCond::Or(v) => v.iter().for_each(|x| cond_deps(by, x, out)),
        RCond::Not(x) => cond_deps(by, x, out),
        RCond::Test(t) => {
            expr_deps(by, &t.expr, out);
            if let query::resolve::ROp::CmpField(_, right, _) = &t.op {
                expr_deps(by, right, out);
            }
        }
        RCond::Rows { cond, .. } => cond_deps(by, cond, out),
        RCond::Group { hops, file, cond } => {
            for h in hops {
                match h {
                    Hop::Fwd { from, field, .. } => out.push(dep_of(by, from, field)),
                    Hop::Rev { file, field, .. } => out.push(dep_of(by, file, field)),
                    Hop::SameKey { .. } => {}
                }
            }
            let _ = file;
            cond_deps(by, cond, out);
        }
    }
}

/// The fields a resolved query reads.
pub fn query_deps(by: &str, r: &Resolved) -> Vec<Dep> {
    let mut out = Vec::new();
    for c in &r.columns {
        if let Some(e) = &c.expr {
            expr_deps(by, e, &mut out);
        }
    }
    if let Some(c) = &r.select {
        cond_deps(by, c, &mut out);
    }
    for w in &r.when {
        cond_deps(by, &w.cond, &mut out);
    }
    for s in r.sort.iter().chain(r.breaks.iter()) {
        if let Some(e) = &s.expr {
            expr_deps(by, e, &mut out);
        }
    }
    for (e, _, _) in &r.per {
        if let Some(e) = e {
            expr_deps(by, e, &mut out);
        }
    }
    out.sort_by(|a, b| (&a.file, a.field_id).cmp(&(&b.file, b.field_id)));
    out.dedup();
    out
}

// ---- forms ---------------------------------------------------------------------------------------

struct Fld<'a> {
    /// The name the form knows it by: the field's name, or the path as written (lower case).
    key: String,
    def: &'a FieldDef,
    file: String,
    /// The hops of a path: (file, field) of each ref followed.
    path: Vec<(String, &'a FieldDef)>,
    label: String,
    widget: String,
    help: Option<String>,
    hidden: bool,
    readonly: bool,
    section: usize,
    at: usize,
    encrypted: bool,
}

fn lookup_field<'a>(st: &'a State, file: &str, name: &str) -> Option<(&'a str, &'a FieldDef)> {
    let m = st.files.get(file)?;
    let d = m.def.as_ref()?;
    d.field(name).map(|f| (m.row.name.as_str(), f))
}

fn scalar_text(n: &Node) -> Option<String> {
    match &n.kind {
        Kind::Str(s) => Some(s.clone()),
        Kind::Num(v) => Some(v.clone()),
        Kind::Bool(b) => Some(if *b { "1".into() } else { "0".into() }),
        _ => None,
    }
}

/// Where a diagnostic about a part of a form points: the file (the form's own, or the fragment's that placed it) and its text.
#[derive(Clone, Copy)]
struct Where<'n> {
    path: &'n str,
    text: &'n str,
}

/// What one field of a form is asked for: a path (`status`, `customer.name`) and how it is shown.
struct Spec<'n> {
    text: &'n str,
    /// Where the path is written (a diagnostic points here).
    at: usize,
    label: Option<String>,
    help: Option<String>,
    /// The widget asked for, and where it is written.
    widget: Option<(String, usize)>,
    /// `readonly` as written, and where.
    readonly: Option<(bool, usize)>,
    hidden: bool,
}

/// Resolves one field of a form: the steps of its path through the catalog, its widget against its type, masking.  Pushes the field and
/// returns its position in `fields`, or says what is wrong and returns None.  The one place a field of a form is made (`sections` and
/// `controls` both come here).
#[allow(clippy::too_many_arguments)]
fn add_field<'a>(st: &'a State, meta: &FileMeta, file: &str, w: &Where, s: &Spec, section: usize, fields: &mut Vec<Fld<'a>>, diags: &mut Vec<Diag>) -> Option<usize> {
    let text = s.text;
    let steps: Vec<&str> = text.split(".").collect();
    // resolve the steps
    let mut cur_file = file.to_string();
    let mut hops: Vec<(String, &FieldDef)> = Vec::new();
    let mut last: Option<&FieldDef> = None;
    for (k, step) in steps.iter().enumerate() {
        let found = lookup_field(st, &cur_file, step);
        let Some((fname, fd)) = found else {
            let names: Vec<String> = st.files.get(&cur_file).and_then(|m| m.def.as_ref()).map(|d| d.fields.iter().map(|f| f.name.clone()).collect()).unwrap_or_default();
            let code = if k == 0 { "form.unknown_field" } else { "form.bad_path" };
            let mut d = Diag::at(w.path, w.text, s.at, code, if k == 0 { format!("the file {} has no field {:?}", cur_file, step) } else { format!("the path {:?} goes through a ref to {}, which has no field {:?}", text, cur_file, step) });
            if let Some(n) = nearest(step, &names) {
                d = d.fix(format!("did you mean {:?}?", n));
            }
            diags.push(d);
            return None;
        };
        if k + 1 < steps.len() {
            // an intermediate step must be a ref to a file of the catalog
            match (&fd.ty, &fd.refspec) {
                (FieldType::Ref, Some(rs)) if st.files.contains_key(&rs.file) => {
                    hops.push((fname.to_string(), fd));
                    cur_file = rs.file.clone();
                }
                (FieldType::Ref, Some(rs)) => {
                    diags.push(Diag::at(w.path, w.text, s.at, "form.bad_path", format!("the path {:?} goes through {}, a ref to {}, which is not in the catalog (a missing ref)", text, fd.name, rs.file)));
                    return None;
                }
                _ => {
                    diags.push(Diag::at(w.path, w.text, s.at, "form.bad_path", format!("the path {:?} goes through {}, which is not a ref field: only a ref leads to another file", text, fd.name)));
                    return None;
                }
            }
        } else {
            last = Some(fd);
            cur_file = fname.to_string();
        }
    }
    let fd = last?;
    let is_path = !hops.is_empty();
    let key = steps.iter().map(|x| x.to_ascii_lowercase()).collect::<Vec<_>>().join(".");
    if fields.iter().any(|f| f.key == key) {
        diags.push(Diag::at(w.path, w.text, s.at, "form.duplicate_field", format!("{} is listed twice in the form", text)));
        return None;
    }
    if fd.ty == FieldType::Binary {
        diags.push(Diag::at(w.path, w.text, s.at, "form.binary_field", format!("{} is a binary field, which a form cannot show", fd.name)));
        return None;
    }
    let ty = base_type(&fd.ty);
    if let Some((wd, wn)) = &s.widget {
        if !widget_fits(wd, ty) {
            let fits: Vec<&str> = formats::WIDGET_TYPES.iter().filter(|(_, ts)| ts.contains(&ty)).map(|(x, _)| *x).collect();
            diags.push(Diag::at(w.path, w.text, *wn, "form.widget_type", format!("the widget {:?} does not fit {}, a {} field", wd, fd.name, ty)).fix(format!("use one of: {}", fits.join(", "))));
            return None;
        }
        if wd == "select" && fd.allowed.is_empty() {
            diags.push(Diag::at(w.path, w.text, *wn, "form.select_needs_allowed", format!("a select widget needs the catalog's allowed values, and {} has none", fd.name)));
            return None;
        }
    }
    let ro_given = s.readonly.map(|(b, _)| b);
    if is_path && ro_given == Some(false) {
        diags.push(Diag::at(w.path, w.text, s.readonly.map_or(s.at, |(_, at)| at), "form.path_writable", format!("{} is reached through a ref and is read only", text)));
        return None;
    }
    // a computed field shown here reads, through its formula, files the people of the app's audience must be able to read to see it (it is
    // left out of the answer of one who cannot): warn when it reaches a file beyond those the form's own file refers to directly
    if !is_path && fd.computed.is_some() {
        let own = meta.def.as_ref();
        let direct = |n: &str| {
            n == meta.row.name
                || own.is_some_and(|d| d.fields.iter().any(|g| g.refspec.as_ref().is_some_and(|r| r.file == n)))
                || st.same_key_reaches(&meta.row.name).iter().any(|r| r.file == n)
        };
        let seen = std::cell::RefCell::new(Vec::<String>::new());
        let _ = catalog::computed::first_unreadable(st, &meta.row.name, fd, &|n| {
            seen.borrow_mut().push(n.to_string());
            true
        });
        for n in seen.borrow().iter().filter(|n| !direct(n)) {
            diags.push(
                Diag::at(w.path, w.text, s.at, "form.computed_reads_file", format!("the computed field {} reads the file {}, which {} does not refer to directly: whoever may not read {} sees the form without it", fd.name, n, meta.row.name, n)).warning(),
            );
        }
    }
    let enc = !is_path && fd.pos > 0 && meta.is_encrypted(fd.pos);
    let enc = enc || (is_path && st.files.get(&cur_file).is_some_and(|m| fd.pos > 0 && m.is_encrypted(fd.pos)));
    fields.push(Fld {
        key,
        def: fd,
        file: cur_file.clone(),
        path: hops,
        label: s.label.clone().unwrap_or_else(|| fd.heading.clone().unwrap_or_else(|| fd.name.clone())),
        widget: s.widget.as_ref().map_or_else(|| default_widget(ty).to_string(), |(wd, _)| wd.clone()),
        help: s.help.clone(),
        hidden: s.hidden,
        readonly: is_path || ro_given.unwrap_or(false) || fd.computed.is_some(),
        section,
        at: s.at,
        encrypted: enc,
    });
    Some(fields.len() - 1)
}

// ---- controls (W2a) --------------------------------------------------------------------------------

/// The most controls a form holds.
const MAX_CONTROLS: usize = 1000;

/// One control of a form after its fragments are placed, in depth-first order.
struct CtlOut<'n> {
    node: &'n Node,
    /// The file the control is written in (the form, or the fragment that placed it).
    w: Where<'n>,
    id: String,
    kind: String,
    /// Its container's position in the list.
    parent: Option<usize>,
    depth: usize,
    /// The fragment that placed it.
    fragment: Option<String>,
    /// The form's fields (their positions in the frozen `fields`) it shows.
    fields: Vec<usize>,
    /// How it is bound: `field`, `ref` or `group`; None for a control that shows no field.
    bind: Option<&'static str>,
    group: Option<String>,
}

impl CtlOut<'_> {
    /// The control as it is frozen with the form: its place in the tree and what it says, the bound fields by position.
    fn frozen(&self, all: &[CtlOut]) -> Json {
        let mut m: Vec<(&str, Json)> = vec![
            ("id", jx::s(&self.id)),
            ("kind", jx::s(&self.kind)),
            ("depth", jx::n(self.depth as u64)),
            ("parent", self.parent.map_or(Json::Null, |i| jx::s(&all[i].id))),
        ];
        for key in ["label", "help", "props", "anchor", "action"] {
            if let Some(v) = self.node.get(key) {
                m.push((key, v.to_json()));
            }
        }
        if self.kind == "columns" {
            let count = match self.node.get("count").map(|c| &c.kind) {
                Some(Kind::Num(v)) => v.parse::<u64>().unwrap_or(2),
                _ => 2,
            };
            m.push(("count", jx::n(count)));
        }
        match self.bind {
            Some("group") => m.push(("bind", jx::obj(vec![("group", jx::s(self.group.as_deref().unwrap_or(""))), ("fields", Json::Arr(self.fields.iter().map(|i| jx::n(*i as u64)).collect()))]))),
            Some(k) => m.push(("bind", jx::obj(vec![(k, jx::n(self.fields.first().copied().unwrap_or(0) as u64))]))),
            None => {}
        }
        if let Some(f) = &self.fragment {
            m.push(("fragment", jx::s(f)));
        }
        jx::obj(m)
    }
}

/// The controls of `list` and below, depth first, a fragment control replaced by the controls of its fragment.
#[allow(clippy::too_many_arguments)]
fn flatten<'n>(list: &'n [Node], parent: Option<usize>, depth: usize, w: Where<'n>, fragment: Option<&str>, prefix: Option<&str>, placed: &mut std::collections::BTreeSet<String>, frags: &'n BTreeMap<(String, String), Parsed>, out: &mut Vec<CtlOut<'n>>, diags: &mut Vec<Diag>) {
    for n in list {
        let own_id = n.get("id").and_then(Node::as_str).unwrap_or("").to_string();
        // a fragment placed again (W2b, B8) takes the id of its placement and `__` before each of its control ids, so ids stay unique
        let id = match prefix {
            Some(pf) => format!("{}__{}", pf, own_id),
            None => own_id.clone(),
        };
        let kind = n.get("kind").and_then(Node::as_str).unwrap_or("").to_string();
        if kind == "fragment" {
            let Some(name) = n.get("use").and_then(Node::as_str) else {
                diags.push(Diag::at(w.path, w.text, n.at, "form.fragment_use", format!("the fragment control {} says which fragment it places: \"use\": NAME", id)).control(&id));
                continue;
            };
            if let Kind::Obj(ms) = &n.kind {
                for m in ms.iter().filter(|m| !matches!(m.key.as_str(), "id" | "kind" | "use")) {
                    diags.push(Diag::at(w.path, w.text, m.key_at, "form.fragment_extra", format!("a fragment control only places the fragment {}: {:?} belongs to the controls inside it", name, m.key)).control(&id));
                }
            }
            if fragment.is_some() {
                diags.push(Diag::at(w.path, w.text, n.at, "fragment.nested", format!("a fragment holds no other fragment (it places {})", name)).control(&id));
                continue;
            }
            match frags.get(&("fragment".to_string(), name.to_string())) {
                None => {
                    let names: Vec<String> = frags.keys().filter(|(k, _)| k == "fragment").map(|(_, n)| n.clone()).collect();
                    let mut d = Diag::at(w.path, w.text, n.get("use").map_or(n.at, |u| u.at), "form.unknown_fragment", format!("the project has no fragment {:?} (fragments/{}.fragment.json)", name, name)).control(&id);
                    if let Some(s) = nearest(name, &names) {
                        d = d.fix(format!("did you mean {:?}?", s));
                    }
                    diags.push(d);
                }
                Some(fp) => {
                    if let Some(cs) = fp.node.get("controls").and_then(Node::as_arr) {
                        // the first placement of a fragment keeps its ids; each later one is prefixed with its placement's id
                        let again = !placed.insert(name.to_string());
                        let pf = if again { Some(id.as_str()) } else { None };
                        flatten(cs, parent, depth, Where { path: &fp.path, text: &fp.file.text }, Some(name), pf, placed, frags, out, diags);
                    }
                }
            }
            continue;
        }
        let me = out.len();
        out.push(CtlOut { node: n, w, id, kind, parent, depth, fragment: fragment.map(str::to_string), fields: Vec::new(), bind: None, group: None });
        if let Some(cs) = n.get("controls").and_then(Node::as_arr) {
            flatten(cs, Some(me), depth + 1, w, fragment, prefix, placed, frags, out, diags);
        }
    }
}

/// The controls of a form (W2a): fragments placed, ids unique, containers holding what they should, every bind resolved against the
/// catalog into the form's fields, buttons only for what the form allows, and what is not built yet refused with the round that builds it.
#[allow(clippy::too_many_arguments)]
fn check_controls<'a, 'n>(p: &'n Parsed, st: &'a State, meta: &FileMeta, def: &FileDef, file: &str, allow: &[String], frags: &'n BTreeMap<(String, String), Parsed>, fields: &mut Vec<Fld<'a>>, diags: &mut Vec<Diag>) -> Vec<CtlOut<'n>> {
    let mut flat: Vec<CtlOut<'n>> = Vec::new();
    let Some(root) = p.node.get("controls").and_then(Node::as_arr) else { return flat };
    let mut placed = std::collections::BTreeSet::new();
    flatten(root, None, 0, Where { path: &p.path, text: &p.file.text }, None, None, &mut placed, frags, &mut flat, diags);
    if flat.len() > MAX_CONTROLS {
        diags.push(Diag::at(&p.path, &p.file.text, p.node.get("controls").map_or(p.node.at, |n| n.at), "form.too_many_controls", format!("a form holds at most {} controls (this one has {}, fragments counted)", MAX_CONTROLS, flat.len())));
    }
    let mut ids: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    // what the checks of one control say names that control (W2b: the designer shows it there)
    let mut mark = diags.len();
    let mut prev = String::new();
    for i in 0..flat.len() {
        tag_control(&mut diags[mark..], &prev);
        mark = diags.len();
        prev = flat[i].id.clone();
        let (node, w) = (flat[i].node, flat[i].w);
        let (kind, id) = (flat[i].kind.clone(), flat[i].id.clone());
        let parent_kind = flat[i].parent.map(|pi| flat[pi].kind.clone());
        let via = flat[i].fragment.as_ref().map_or(String::new(), |f| format!(" (from the fragment {})", f));
        let err = |diags: &mut Vec<Diag>, at: usize, code: &'static str, msg: String| diags.push(Diag::at(w.path, w.text, at, code, msg));
        if !ids.insert(id.clone()) {
            err(diags, node.get("id").map_or(node.at, |n| n.at), "form.duplicate_id", format!("the control id {:?} is used twice in the form{}: an id is stable and unique", id, via));
        }
        if kind == "tab" && parent_kind.as_deref() != Some("tabs") {
            err(diags, node.at, "form.tab_outside", format!("the tab {} is not inside a tabs control: a tab belongs in a tabs control", id));
        }
        if parent_kind.as_deref() == Some("tabs") && kind != "tab" {
            err(diags, node.at, "form.tabs_children", format!("the control {} is inside a tabs control, which holds tab controls only", id));
        }
        if node.get("controls").is_some() && !formats::CONTAINER_KINDS.contains(&kind.as_str()) {
            err(diags, node.get("controls").map_or(node.at, |n| n.at), "form.controls_not_here", format!("a {} control holds no other controls (only section, tabs, tab and columns do)", kind));
        }
        if let Some(e) = node.get("events") {
            err(diags, e.at, "form.event_not_built", format!("the control {} has events, which are not built yet: they come in round W2c (events E1-E6); leave them out for now", id));
        }
        if let Some(r) = node.get("rights") {
            err(diags, r.at, "form.rights_not_built", format!("the control {} has rights, which are not built yet: they come with round W7; leave them out for now", id));
        }
        // what it shows
        let bind = node.get("bind");
        let bound: Option<(&str, &Node)> = bind.and_then(|b| if let Kind::Obj(ms) = &b.kind { ms.first().map(|m| (m.key.as_str(), &m.value)) } else { None });
        if matches!(kind.as_str(), "lookup" | "list_lookup") {
            err(diags, node.get("kind").map_or(node.at, |n| n.at), "form.kind_not_built", format!("the control {} is a {}, which is not built yet: lookups (their shown fields, search and new) come in round W2d; use a field control bound to the ref for now", id, kind));
            continue;
        }
        let takes_bind = matches!(kind.as_str(), "field" | "table");
        let props = node.get("props");
        let prop = |k: &str| props.and_then(|o| o.get(k));
        match (takes_bind, bound) {
            (true, None) => err(diags, node.at, "form.bind_missing", format!("the {} control {} is bound to nothing: give it a bind such as {{\"field\": NAME}}", kind, id)),
            (false, Some(_)) => err(diags, bind.map_or(node.at, |b| b.at), "form.bind_not_allowed", format!("a {} control shows no field of its own, so {} has no bind", kind, id)),
            (true, Some((key, value))) => {
                let at = bind.map_or(node.at, |b| b.at);
                match key {
                    "same_key" => err(diags, at, "form.bind_not_built", format!("the control {} is bound to a same-key set, which is not built yet: it waits for the catalog's same-key sets (round C-SK)", id)),
                    "children" => err(diags, at, "form.bind_not_built", format!("the control {} is bound to child records, which are not built yet: they come in round W2d", id)),
                    "param" => err(diags, at, "form.bind_not_built", format!("the control {} is bound to a query parameter, which is not built yet: it comes in round W2d", id)),
                    "group" => {
                        let gname = value.as_str().unwrap_or("");
                        let members: Vec<&FieldDef> = def.fields.iter().filter(|f| f.group.as_deref().is_some_and(|g| g.eq_ignore_ascii_case(gname))).collect();
                        if members.is_empty() {
                            let mut names: Vec<String> = def.fields.iter().filter_map(|f| f.group.clone()).collect();
                            names.dedup();
                            let mut d = Diag::at(w.path, w.text, value.at, "form.unknown_group", format!("the file {} has no group {:?}", file, gname));
                            if let Some(s) = nearest(gname, &names) {
                                d = d.fix(format!("did you mean {:?}?", s));
                            }
                            diags.push(d);
                        } else {
                            flat[i].bind = Some("group");
                            flat[i].group = Some(members[0].group.clone().unwrap_or_default());
                            for m in members {
                                let spec = Spec {
                                    text: &m.name,
                                    at: value.at,
                                    label: None,
                                    help: None,
                                    widget: None,
                                    readonly: prop("readonly").and_then(Node::as_bool).map(|b| (b, prop("readonly").map_or(value.at, |n| n.at))),
                                    hidden: prop("hidden").and_then(Node::as_bool).unwrap_or(false),
                                };
                                if let Some(fi) = add_field(st, meta, file, &w, &spec, 0, fields, diags) {
                                    flat[i].fields.push(fi);
                                }
                            }
                        }
                    }
                    _ if kind == "table" => err(diags, at, "form.table_needs_group", format!("the table {} shows a group: bind it with {{\"group\": NAME}}", id)),
                    _ => {
                        let spec = Spec {
                            text: value.as_str().unwrap_or(""),
                            at: value.at,
                            label: node.get("label").and_then(Node::as_str).map(str::to_string),
                            help: node.get("help").and_then(Node::as_str).map(str::to_string),
                            widget: prop("widget").and_then(Node::as_str).map(|x| (x.to_string(), prop("widget").map_or(value.at, |n| n.at))),
                            readonly: prop("readonly").and_then(Node::as_bool).map(|b| (b, prop("readonly").map_or(value.at, |n| n.at))),
                            hidden: prop("hidden").and_then(Node::as_bool).unwrap_or(false),
                        };
                        if let Some(fi) = add_field(st, meta, file, &w, &spec, 0, fields, diags) {
                            flat[i].bind = Some(if key == "ref" { "ref" } else { "field" });
                            flat[i].fields.push(fi);
                        }
                    }
                }
            }
            (false, None) => {}
        }
        // what each kind needs
        match kind.as_str() {
            "text" if node.get("label").is_none() => err(diags, node.at, "form.text_needs_label", format!("the text control {} has no words: its label is the text it shows", id)),
            "button" => match node.get("action").and_then(Node::as_str) {
                None => err(diags, node.at, "form.button_no_action", format!("the button {} does nothing: give it an action (save, cancel, new, delete, next or previous); buttons that run events come in round W2c", id)),
                Some(a) => {
                    let can = |what: &str| allow.iter().any(|x| x == what);
                    let permitted = match a {
                        "save" => can("create") || can("update"),
                        "new" => can("create"),
                        "delete" => can("delete"),
                        _ => true,
                    };
                    if !permitted {
                        err(diags, node.get("action").map_or(node.at, |n| n.at), "form.button_not_allowed", format!("the button {} does {}, which the form's allow does not permit", id, a));
                    }
                }
            },
            _ => {}
        }
    }
    tag_control(&mut diags[mark..], &prev);
    flat
}

/// Names `id` as the control of the diagnostics that do not name one yet.
fn tag_control(ds: &mut [Diag], id: &str) {
    if id.is_empty() {
        return;
    }
    for d in ds.iter_mut().filter(|d| d.control.is_none()) {
        d.control = Some(id.to_string());
    }
}

/// A fragment on its own: it holds no fragment, and its ids are unique among themselves.  Its binds are checked where a form places it
/// (a fragment names fields of the form's file, which only that form knows).
fn check_fragment(p: &Parsed, diags: &mut Vec<Diag>) {
    fn walk(list: &[Node], p: &Parsed, ids: &mut Vec<String>, diags: &mut Vec<Diag>) {
        for n in list {
            let id = n.get("id").and_then(Node::as_str).unwrap_or("").to_string();
            if n.get("kind").and_then(Node::as_str) == Some("fragment") {
                diags.push(Diag::at(&p.path, &p.file.text, n.at, "fragment.nested", "a fragment holds no other fragment: place the controls themselves"));
            }
            if ids.contains(&id) {
                diags.push(Diag::at(&p.path, &p.file.text, n.get("id").map_or(n.at, |x| x.at), "fragment.duplicate_id", format!("the control id {:?} is used twice in the fragment", id)));
            }
            ids.push(id);
            if let Some(cs) = n.get("controls").and_then(Node::as_arr) {
                walk(cs, p, ids, diags);
            }
        }
    }
    let mut ids = Vec::new();
    if let Some(cs) = p.node.get("controls").and_then(Node::as_arr) {
        walk(cs, p, &mut ids, diags);
    }
}

fn check_form<'n>(p: &'n Parsed, st: &State, inp: &Input, frags: &'n BTreeMap<(String, String), Parsed>, diags: &mut Vec<Diag>) -> Option<Json> {
    // the diagnostics this form adds start here: it is frozen only when none of them is an error
    let base = diags.len();
    let add = |diags: &mut Vec<Diag>, d: Diag| diags.push(d);
    let file_node = p.node.get("file")?;
    let file_name = file_node.as_str()?;
    let meta = match st.file(file_name) {
        Ok(Some(m)) => m,
        Ok(None) => {
            let names: Vec<String> = st.files.keys().cloned().collect();
            let mut d = Diag::at(&p.path, &p.file.text, file_node.at, "form.unknown_file", format!("the catalog has no file {:?}", file_name));
            if let Some(s) = nearest(file_name, &names) {
                d = d.fix(format!("did you mean {:?}?", s));
            }
            add(diags, d);
            return None;
        }
        Err(names) => {
            add(diags, Diag::at(&p.path, &p.file.text, file_node.at, "form.unknown_file", format!("{:?} names several files ({}): use the exact name", file_name, names.join(", "))));
            return None;
        }
    };
    let file = meta.row.name.clone();
    let Some(def) = meta.def.as_ref() else {
        add(diags, Diag::at(&p.path, &p.file.text, file_node.at, "form.unknown_field", format!("the file {} has no field definitions in the catalog: define its fields first", file)));
        return None;
    };

    // ---- the allowed operations
    let mut allow: Vec<String> = match p.node.get("allow").and_then(Node::as_arr) {
        Some(a) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
        None => vec!["read".to_string()],
    };
    if !allow.iter().any(|a| a == "read") {
        let at = p.node.get("allow").map_or(p.node.at, |n| n.at);
        add(diags, Diag::at(&p.path, &p.file.text, at, "form.allow_needs_read", "a form that creates, updates or deletes must also allow read").fix("add \"read\" to allow"));
        allow.insert(0, "read".into());
    }
    let can_write = allow.iter().any(|a| a == "create" || a == "update");
    if let Some(e) = p.node.get("events") {
        add(diags, Diag::at(&p.path, &p.file.text, e.at, "form.event_not_built", "the form has events, which are not built yet: they come in round W2c (events E1-E6); leave them out for now"));
    }

    // ---- the fields
    let mut fields: Vec<Fld> = Vec::new();
    let mut sections_out: Vec<(Option<String>, Vec<usize>)> = Vec::new();
    // `controls` (W2a): a form has them or sections, never both
    let controls_given = p.node.get("controls").and_then(Node::as_arr).is_some();
    let mut ctl_out: Vec<CtlOut> = Vec::new();
    if let (true, Some(sn)) = (controls_given, p.node.get("sections")) {
        add(diags, Diag::at(&p.path, &p.file.text, sn.at, "form.sections_and_controls", "a form has `controls` or `sections`, not both: move the sections' fields into controls").fix("use controls only"));
    }
    match p.node.get("sections").and_then(Node::as_arr) {
        _ if controls_given => {
            ctl_out = check_controls(p, st, meta, def, &file, &allow, frags, &mut fields, diags);
            let idx: Vec<usize> = ctl_out.iter().flat_map(|c| c.fields.iter().copied()).collect();
            sections_out.push((None, idx));
        }
        None => {
            // generated: every field the catalog has now, in definition order
            let mut idx = Vec::new();
            for f in &def.fields {
                if f.ty == FieldType::Binary {
                    continue;
                }
                let enc = f.pos > 0 && meta.is_encrypted(f.pos);
                idx.push(fields.len());
                fields.push(Fld {
                    key: f.name.to_ascii_lowercase(),
                    def: f,
                    file: file.clone(),
                    path: Vec::new(),
                    label: f.heading.clone().unwrap_or_else(|| f.name.clone()),
                    widget: default_widget(base_type(&f.ty)).to_string(),
                    help: if f.description.is_empty() { None } else { Some(f.description.clone()) },
                    hidden: false,
                    readonly: f.computed.is_some(),
                    section: 0,
                    at: p.node.at,
                    encrypted: enc,
                });
            }
            if fields.is_empty() {
                add(diags, Diag::at(&p.path, &p.file.text, file_node.at, "form.no_fields", format!("the file {} has no fields in the catalog, so a generated form would be empty", file)));
                return None;
            }
            sections_out.push((None, idx));
        }
        Some(secs) => {
            for (si, sec) in secs.iter().enumerate() {
                let title = sec.get("title").and_then(Node::as_str).map(str::to_string);
                let mut idx = Vec::new();
                for item in sec.get("fields").and_then(Node::as_arr).unwrap_or(&[]) {
                    let (path_text, obj): (Option<&str>, Option<&Node>) = match &item.kind {
                        Kind::Str(s) => (Some(s.as_str()), None),
                        Kind::Obj(_) => (item.get("field").or_else(|| item.get("ref")).and_then(Node::as_str), Some(item)),
                        _ => (None, None),
                    };
                    let Some(text) = path_text else { continue };
                    let spec = Spec {
                        text,
                        at: item.at,
                        label: obj.and_then(|o| o.get("label")).and_then(Node::as_str).map(str::to_string),
                        help: obj.and_then(|o| o.get("help")).and_then(Node::as_str).map(str::to_string),
                        widget: obj.and_then(|o| o.get("widget")).and_then(Node::as_str).map(|w| (w.to_string(), obj.and_then(|o| o.get("widget")).map_or(item.at, |n| n.at))),
                        readonly: obj.and_then(|o| o.get("readonly")).and_then(Node::as_bool).map(|b| (b, obj.and_then(|o| o.get("readonly")).map_or(item.at, |n| n.at))),
                        hidden: obj.and_then(|o| o.get("hidden")).and_then(Node::as_bool).unwrap_or(false),
                    };
                    if let Some(i) = add_field(st, meta, &file, &Where { path: &p.path, text: &p.file.text }, &spec, si, &mut fields, diags) {
                        idx.push(i);
                    }
                }
                sections_out.push((title, idx));
            }
        }
    }

    // ---- writable groups are whole
    let writable = |f: &Fld| can_write && !f.readonly && f.path.is_empty();
    let mut seen_groups: Vec<&str> = Vec::new();
    for f in fields.iter().filter(|f| f.path.is_empty()) {
        let Some(g) = f.def.group.as_deref() else { continue };
        if seen_groups.contains(&g) {
            continue;
        }
        seen_groups.push(g);
        let members: Vec<&FieldDef> = def.group_members(g);
        let listed: Vec<&Fld> = fields.iter().filter(|x| x.path.is_empty() && x.def.group.as_deref() == Some(g)).collect();
        if listed.iter().any(|x| writable(x)) {
            let missing: Vec<&str> = members.iter().filter(|m| !listed.iter().any(|x| x.def.id == m.id)).map(|m| m.name.as_str()).collect();
            let locked: Vec<&str> = listed.iter().filter(|x| !writable(x) || x.hidden).map(|x| x.def.name.as_str()).collect();
            if !missing.is_empty() || !locked.is_empty() {
                let at = listed.iter().map(|x| x.at).min().unwrap_or(p.node.at);
                let mut why = Vec::new();
                if !missing.is_empty() {
                    why.push(format!("missing: {}", missing.join(", ")));
                }
                if !locked.is_empty() {
                    why.push(format!("read only or hidden: {}", locked.join(", ")));
                }
                add(
                    diags,
                    Diag::at(&p.path, &p.file.text, at, "form.group_partial", format!("the group {} is writable but not whole ({}): a group is shown whole or read only, so a row's columns never get out of step", g, why.join("; ")))
                        .fix(format!("list every column of {} as writable, or mark the listed ones readonly", g)),
                );
            }
        }
    }

    // ---- row scope, list, defaults, rules, handlers
    let find = |name: &str| -> Option<&Fld> {
        let l = name.to_ascii_lowercase();
        fields.iter().find(|f| f.key == l)
    };
    let where_node = p.node.get("where");
    if let Some(w) = where_node {
        let mut params = Params::new();
        params.insert("me".into(), Json::Str("x".into()));
        params.insert("today".into(), Json::Str("2026-01-01".into()));
        let q = match &w.kind {
            Kind::Str(s) => query::parse::parse_condition(&file, &s),
            _ => query::ast::cond_from(&w.to_json()).map(|c| query::Query { file: file.clone(), select: Some(c), explicit_lists: true, ..Default::default() }),
        };
        match q {
            Ok(q) => {
                if let Err(e) = Resolver::new(st, &query::OpenHost, &params, catalog::value::now_secs()).resolve(&q) {
                    add(diags, Diag::at(&p.path, &p.file.text, w.at, "form.where", format!("the row scope does not resolve: {}: {}", e.code, e.message)));
                }
            }
            Err(e) => add(diags, Diag::at(&p.path, &p.file.text, w.at, "form.where", format!("the row scope is not a condition: {}: {}", e.code, e.message))),
        }
    }
    if let Some(l) = p.node.get("list") {
        for (key, restrict) in [("columns", false), ("filters", true)] {
            for n in l.get(key).and_then(Node::as_arr).unwrap_or(&[]) {
                let Some(name) = n.as_str() else { continue };
                match find(name) {
                    None => add(diags, Diag::at(&p.path, &p.file.text, n.at, "form.list_unknown", format!("{:?} is in the list view but is not a field of the form", name))),
                    Some(f) if restrict && f.encrypted => add(diags, Diag::at(&p.path, &p.file.text, n.at, "form.list_masked", format!("{} is encrypted: a filter or a sort never touches a masked field", name))),
                    Some(f) if f.hidden => add(diags, Diag::at(&p.path, &p.file.text, n.at, "form.list_unknown", format!("{} is hidden in the form: a list view shows only visible fields", name))),
                    _ => {}
                }
            }
        }
        for s in l.get("sort").and_then(Node::as_arr).unwrap_or(&[]) {
            if let Some(n) = s.get("field") {
                let Some(name) = n.as_str() else { continue };
                match find(name) {
                    None => add(diags, Diag::at(&p.path, &p.file.text, n.at, "form.list_unknown", format!("{:?} is in the sort but is not a field of the form", name))),
                    Some(f) if f.encrypted => add(diags, Diag::at(&p.path, &p.file.text, n.at, "form.list_masked", format!("{} is encrypted: a filter or a sort never touches a masked field", name))),
                    Some(f) if s.get("natural").and_then(Node::as_bool) == Some(true) && base_type(&f.def.ty) != "text" => {
                        add(diags, Diag::at(&p.path, &p.file.text, n.at, "form.list_natural", format!("{} is {}: natural order is for a text field. Remove natural, or sort a text field", name, base_type(&f.def.ty))))
                    }
                    _ => {}
                }
            }
        }
    }
    let mut defaults_out: Vec<(String, Json)> = Vec::new();
    if let Kind::Obj(ms) = p.node.get("defaults").map(|n| &n.kind).unwrap_or(&Kind::Null) {
        for m in ms {
            let Some(f) = find(&m.key) else {
                add(diags, Diag::at(&p.path, &p.file.text, m.key_at, "form.default_unknown", format!("{:?} is given a default but is not a field of the form", m.key)));
                continue;
            };
            if f.def.shape != Shape::Single || !f.path.is_empty() {
                add(diags, Diag::at(&p.path, &p.file.text, m.key_at, "form.default_unknown", format!("{} cannot have a default: only a single-valued field of the file does", m.key)));
                continue;
            }
            let Some(v) = scalar_text(&m.value) else { continue };
            if matches!(f.def.ty.validity(&v), catalog::Validity::Invalid) {
                add(diags, Diag::at(&p.path, &p.file.text, m.value.at, "form.default_type", format!("{:?} is not a valid {} for {}", v, base_type(&f.def.ty), f.def.name)));
                continue;
            }
            defaults_out.push((f.key.clone(), Json::Str(v)));
        }
    }
    // what a rule reads: any field the form shows, a ref followed with the dot included
    // a rule reads only what the form carries: a field it lists (shown or read only), a ref path such as `holder.region` included
    // when that PATH is itself one of the form's fields.  Anything else is `rule.unknown_field`; nothing is added for a rule.
    let rtype_of = |name: &str| -> Option<(RType, bool)> {
        let f = find(name)?;
        Some((RType::parse(base_type(&f.def.ty))?, f.def.shape != Shape::Single))
    };
    // what a rule acts on: a field of the form's own file
    let target_of = |name: &str| -> Option<(RType, bool)> {
        let f = find(name)?;
        if !f.path.is_empty() {
            return None;
        }
        rtype_of(name)
    };
    let mut rules_out: Vec<Json> = Vec::new();
    for r in p.node.get("rules").and_then(Node::as_arr).unwrap_or(&[]) {
        let (Some(wn), Some(then), Some(fl)) = (r.get("when"), r.get("then").and_then(Node::as_str), r.get("fields").and_then(Node::as_arr)) else { continue };
        // a rule's `when` is the query condition: a sentence's words, or a tree
        let (wtext, parsed) = match &wn.kind {
            Kind::Str(s) => (s.clone(), rules::parse(&file, s)),
            Kind::Obj(_) => {
                let j = wn.to_json();
                (j.to_text(), query::ast::cond_from(&j).map_err(|e| rules::RuleError { code: e.code, message: e.message, at: 0 }).and_then(|c| rules::from_cond(&c)))
            }
            _ => continue,
        };
        let wtext = wtext.as_str();
        let at_in = |off: usize| (wn.at + if matches!(wn.kind, Kind::Str(_)) { 1 } else { 0 } + off).min(p.file.text.len());
        let mut tree = Json::Null;
        match parsed {
            Err(e) => add(diags, Diag::at(&p.path, &p.file.text, at_in(e.at), e.code, e.message)),
            Ok(expr) => {
                if let Err(e) = rules::check(&expr, &rtype_of) {
                    add(diags, Diag::at(&p.path, &p.file.text, at_in(e.at), e.code, e.message));
                }
                tree = rules::expr_json(&expr);
            }
        }
        let mut names = Vec::new();
        for fnode in fl {
            let Some(name) = fnode.as_str() else { continue };
            match target_of(name) {
                None => add(diags, Diag::at(&p.path, &p.file.text, fnode.at, "rule.unknown_field", format!("the rule concerns {}, which is not a field of the form", name))),
                Some((_, true)) => add(diags, Diag::at(&p.path, &p.file.text, fnode.at, "rule.multivalued", format!("the rule concerns {}, which is multivalued: a rule concerns single-valued fields", name))),
                Some(_) => names.push(Json::Str(name.to_ascii_lowercase())),
            }
        }
        rules_out.push(jx::obj(vec![("when", jx::s(wtext)), ("tree", tree), ("then", jx::s(then)), ("fields", Json::Arr(names))]));
    }
    let mut handlers_out: Vec<(&str, Json)> = Vec::new();
    let mut heavy_handlers: Vec<&str> = Vec::new();
    for hk in ["load", "save"] {
        let Some(hn) = p.node.get("handlers").and_then(|h| h.get(hk)) else { continue };
        // the plain program name, or the object {"program", "heavy"} (the heavy mark: names row 93)
        let (hn, heavy) = match hn.get("program") {
            Some(pn) => (pn, hn.get("heavy").and_then(Node::as_bool).unwrap_or(false)),
            None => (hn, false),
        };
        let Some(name) = hn.as_str() else { continue };
        let lname = name.to_ascii_lowercase();
        if !inp.program_names.iter().any(|n| *n == lname) {
            let names: Vec<String> = inp.program_names.to_vec();
            let mut d = Diag::at(&p.path, &p.file.text, hn.at, "form.handler_missing", format!("the {} handler {:?} is not a program of the bundle", hk, name));
            if let Some(s) = nearest(&lname, &names) {
                d = d.fix(format!("did you mean {:?}?", s));
            }
            add(diags, d);
            continue;
        }
        if let Some(i) = inp.infos.get(&lname) {
            let sig_ok = i.api && i.kind == "subroutine" && i.params.len() == 2 && i.params[0].dir == "in" && i.params[0].ty.as_deref() == Some("json") && i.params[1].dir == "out" && i.params[1].ty.as_deref() == Some("json");
            if !sig_ok {
                add(
                    diags,
                    Diag::at(&p.path, &p.file.text, hn.at, "form.handler_signature", format!("the {} handler {} must be an API subroutine with the parameters (record AS JSON, result AS JSON OUT)", hk, name))
                        .fix(format!("SUBROUTINE {}(RECORD AS JSON, RESULT AS JSON OUT) API", name.to_ascii_uppercase())),
                );
                continue;
            }
        }
        handlers_out.push((hk, jx::s(&lname)));
        if heavy {
            heavy_handlers.push(hk);
        }
    }
    if diags[base..].iter().any(Diag::is_error) {
        return None;
    }

    // ---- frozen
    let mut fj = Vec::new();
    for f in &fields {
        let mut m = vec![
            ("id", jx::n(f.def.id as u64)),
            ("name", jx::s(&f.def.name)),
            ("key", jx::s(&f.key)),
            ("file", jx::s(&f.file)),
            ("type", jx::s(base_type(&f.def.ty))),
            ("shape", jx::s(f.def.shape.name())),
            ("label", jx::s(&f.label)),
            ("widget", jx::s(&f.widget)),
            ("hidden", jx::b(f.hidden)),
            ("readonly", jx::b(f.readonly)),
            ("writable", jx::b(writable(f))),
            ("masked", jx::b(f.encrypted)),
            ("computed", jx::b(f.def.computed.is_some())),
            ("required", jx::b(f.def.required)),
            ("allowed", jx::arr_s(f.def.allowed.iter().map(String::as_str))),
            ("section", jx::n(f.section as u64)),
        ];
        if let Some(g) = &f.def.group {
            m.push(("group", jx::s(g)));
        }
        if let Some(h) = &f.help {
            m.push(("help", jx::s(h)));
        }
        if !f.path.is_empty() {
            m.push(("path", Json::Arr(f.path.iter().map(|(file, fd)| jx::obj(vec![("file", jx::s(file)), ("id", jx::n(fd.id as u64)), ("name", jx::s(&fd.name))])).collect())));
        }
        fj.push(jx::obj(m));
    }
    let mut groups_out = Vec::new();
    for g in &seen_groups {
        let ids: Vec<Json> = def.group_members(g).iter().map(|m| jx::n(m.id as u64)).collect();
        groups_out.push(jx::obj(vec![("name", jx::s(g)), ("members", Json::Arr(ids))]));
    }
    let mut top = vec![
        ("name", jx::s(&p.file.name)),
        ("file", jx::s(&file)),
        ("file_ks", jx::n(meta.row.ks as u64)),
        ("catalog_version", jx::n(st.version)),
        ("allow", jx::arr_s(allow.iter().map(String::as_str))),
        ("generated", jx::b(p.node.get("sections").is_none() && !controls_given)),
        ("fields", Json::Arr(fj)),
        ("sections", Json::Arr(sections_out.iter().map(|(t, idx)| jx::obj(vec![("title", t.as_deref().map_or(Json::Null, jx::s)), ("fields", Json::Arr(idx.iter().map(|i| jx::n(*i as u64)).collect()))])).collect())),
        ("groups", Json::Arr(groups_out)),
        ("defaults", Json::Obj(defaults_out)),
        ("rules", Json::Arr(rules_out)),
        ("handlers", Json::Obj(handlers_out.into_iter().map(|(k, v)| (k.to_string(), v)).collect())),
    ];
    if !heavy_handlers.is_empty() {
        top.push(("heavy_handlers", jx::arr_s(heavy_handlers.iter().copied())));
    }
    if let Some(t) = p.node.get("title").and_then(Node::as_str) {
        top.push(("title", jx::s(t)));
    }
    if let Some(w) = where_node {
        top.push(("where", w.to_json()));
    }
    if let Some(l) = p.node.get("list") {
        top.push(("list", l.to_json()));
    }
    if controls_given {
        top.push(("controls", Json::Arr(ctl_out.iter().map(|c| c.frozen(&ctl_out)).collect())));
    }
    Some(jx::obj(top))
}

// ---- reading back what is frozen -----------------------------------------------------------------

/// The fields a frozen form depends on, read back from its JSON.
pub fn frozen_deps(form: &Json) -> Vec<Dep> {
    let name = form.str("name").unwrap_or("");
    let by = format!("form {}", name);
    let mut out = Vec::new();
    for f in form.arr("fields").map(|v| v.as_slice()).unwrap_or(&[]) {
        let file = f.str("file").unwrap_or("").to_string();
        let g = f.str("group").map(str::to_string);
        for h in f.arr("path").map(|v| v.as_slice()).unwrap_or(&[]) {
            out.push(Dep { by: by.clone(), file: h.str("file").unwrap_or("").to_string(), field_id: h.num("id").unwrap_or(0) as u32, name: h.str("name").unwrap_or("").to_string(), ty: "ref".into(), group: None });
        }
        out.push(Dep { by: by.clone(), file, field_id: f.num("id").unwrap_or(0) as u32, name: f.str("name").unwrap_or("").to_string(), ty: f.str("type").unwrap_or("text").to_string(), group: g });
    }
    out
}

/// What would break: a thing a version depends on and how the catalog has it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Broken {
    pub by: String,
    pub what: String,
}

impl Broken {
    pub fn to_json(&self) -> Json {
        jx::obj(vec![("by", jx::s(&self.by)), ("what", jx::s(&self.what))])
    }
}

/// Compares what a version depends on with a catalog: a field gone, retyped out of its family,
/// moved to another group, or a group whose columns changed under a frozen form.
pub fn broken_by(deps: &[Dep], forms: &[Json], now: &State) -> Vec<Broken> {
    let mut out = Vec::new();
    for d in deps {
        let Some(meta) = now.files.get(&d.file) else {
            out.push(Broken { by: d.by.clone(), what: format!("the file {} is gone", d.file) });
            continue;
        };
        let Some(f) = meta.def.as_ref().and_then(|x| x.field_by_id(d.field_id)) else {
            out.push(Broken { by: d.by.clone(), what: format!("the field {} of {} is gone", d.name, d.file) });
            continue;
        };
        let nt = base_type(&f.ty);
        if !same_family(nt, &d.ty) {
            out.push(Broken { by: d.by.clone(), what: format!("the field {} of {} was a {} and is now a {}", d.name, d.file, d.ty, nt) });
        }
        if f.group != d.group {
            out.push(Broken { by: d.by.clone(), what: format!("the group of the field {} of {} changed ({} to {})", d.name, d.file, d.group.as_deref().unwrap_or("none"), f.group.as_deref().unwrap_or("none")) });
        }
    }
    for form in forms {
        let fname = form.str("file").unwrap_or("");
        let Some(def) = now.files.get(fname).and_then(|m| m.def.as_ref()) else { continue };
        for g in form.arr("groups").map(|v| v.as_slice()).unwrap_or(&[]) {
            let gname = g.str("name").unwrap_or("");
            let mut was: Vec<u64> = g.arr("members").map(|v| v.iter().filter_map(|x| if let Json::Num(n) = x { n.parse().ok() } else { None }).collect()).unwrap_or_default();
            let mut is: Vec<u64> = def.group_members(gname).iter().map(|m| m.id as u64).collect();
            was.sort_unstable();
            is.sort_unstable();
            if was != is {
                let by = format!("form {}", form.str("name").unwrap_or(""));
                if !out.iter().any(|b: &Broken| b.by == by && b.what.contains(&format!("group {}", gname))) {
                    out.push(Broken { by, what: format!("the columns of group {} of {} changed", gname, fname) });
                }
            }
        }
    }
    out
}

/// Everything a loaded version depends on in the catalog `at`: its frozen forms and its saved
/// queries (re-resolved there).  A query that no longer resolves is reported as broken.
pub fn version_deps(files: &[ProjectFile], frozen: Option<&str>, at: &State) -> (Vec<Dep>, Vec<Json>, Vec<Broken>) {
    let forms: Vec<Json> = match frozen.and_then(|t| text::json::parse(t).ok()) {
        Some(Json::Arr(a)) => a,
        _ => Vec::new(),
    };
    let mut deps: Vec<Dep> = forms.iter().flat_map(frozen_deps).collect();
    let mut broken = Vec::new();
    for f in files.iter().filter(|f| f.kind == "query") {
        let path = project_path(f);
        let (node, ds) = formats::validate("query", &path, &f.text);
        let Some(node) = node.filter(|_| !ds.iter().any(Diag::is_error)) else { continue };
        let parsed = Parsed { file: f, path, node };
        let mut local = Vec::new();
        match resolve_query(&parsed, at, &mut local) {
            Some(r) => deps.extend(query_deps(&format!("query {}", f.name), &r)),
            None => broken.push(Broken { by: format!("query {}", f.name), what: local.first().map(|d| d.message.clone()).unwrap_or_else(|| "it does not resolve".into()) }),
        }
    }
    (deps, forms, broken)
}

/// What the catalog change from `before` to `after` would break in a live version.
pub fn breaks_live(files: &[ProjectFile], frozen: Option<&str>, before: &State, after: &State) -> Vec<Broken> {
    let (deps, forms, _) = version_deps(files, frozen, before);
    let mut out = broken_by(&deps, &forms, after);
    // a saved query that resolved before and does not after (a rename it named, say)
    for f in files.iter().filter(|f| f.kind == "query") {
        let by = format!("query {}", f.name);
        let (_, _, b0) = version_deps(std::slice::from_ref(f), None, before);
        let (_, _, b) = version_deps(std::slice::from_ref(f), None, after);
        if b0.is_empty() && !b.is_empty() && !out.iter().any(|x| x.by == by) {
            out.extend(b);
        }
    }
    out
}
