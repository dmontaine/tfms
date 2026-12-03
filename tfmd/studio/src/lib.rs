// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `studio`: the project formats of the studio (studio API sections 2 and 3).
//!
//! * [`loc`]: JSON with positions, so a diagnostic names a line and a column.
//! * [`formats`]: ONE description of `query/1`, `form/1` and `app/1`, from which the JSON Schemas
//!   and the structural validator are both made.
//! * [`rules`]: the small rule language of forms, its evaluator and the precedence of conflicts.
//! * [`check`]: the checks that need the catalog and the project's programs, and the resolving
//!   and freezing of forms; what a catalog change would break in a live version.
//! * [`diff`]: what a promotion changes.
//! * [`diag`]: structured diagnostics.

pub mod check;
pub mod declare;
pub mod diag;
pub mod diff;
pub mod formats;
pub mod loc;
pub mod rules;

use diag::Diag;
use programs::deploy::{DeployError, Prepared, ProjectFile, Registry};
use std::collections::BTreeMap;
use text::json::{self, Json};

/// The hex BLAKE2b digest of a text.
pub fn digest_of(s: &str) -> String {
    crypto::to_hex(&crypto::hash(s.as_bytes()))
}

/// The result of checking a whole project: every diagnostic, and what a deploy would store.
pub struct Report {
    pub diags: Vec<Diag>,
    pub prepared: Prepared,
    pub checked: check::Checked,
}

impl Report {
    pub fn ok(&self) -> bool {
        !self.diags.iter().any(Diag::is_error)
    }
}

/// Checks a project: the programs are compiled, the JSON files validated against their schemas
/// and cross-checked against the catalog (when given) and against each other and the programs.
/// Nothing is stored.  `Err` only for a bundle that is not even well formed.
pub fn check_project(programs: &[(String, String)], files: &[ProjectFile], misplaced: &[(String, &'static str, String)], catalog: Option<&catalog::State>) -> Result<Report, DeployError> {
    // with a catalog the programs are compiled against what the deployment will leave live (names decision 18): the database's
    // catalog with the project's own file declarations over it, as `wmv basic run --db` compiles
    let compile_cat = catalog.and_then(basic_vm::harness::compile_catalog).map(|mut c| {
        declare::overlay(&mut c, &declare::declarations(files));
        c
    });
    let prepared = Registry::prepare_with(programs, compile_cat.as_ref())?;
    let mut diags: Vec<Diag> = Vec::new();
    for d in prepared.diags.iter().chain(prepared.warnings.iter()) {
        diags.push(Diag::from_basic(d, &d.file));
    }
    let infos = prepared.infos();
    let sources: BTreeMap<String, String> = programs.iter().map(|(n, s)| (n.to_ascii_lowercase(), s.clone())).collect();
    let checked = check::check_project(&check::Input { files, infos: &infos, program_names: &prepared.names, catalog, misplaced, sources: &sources });
    diags.extend(checked.diags.iter().cloned());
    Ok(Report { diags, prepared, checked })
}

/// Checks ONE file of a project (a program, or a form, app or query) on its own: its shape, and
/// what can be checked of it without the rest of the project.  `kind` is `program`, `form`,
/// `app` or `query`.
pub fn check_one(kind: &str, name: &str, text: &str, catalog: Option<&catalog::State>) -> Vec<Diag> {
    if kind == "program" {
        let file = format!("{}.bas", name);
        return match Registry::prepare(&[(name.to_string(), text.to_string())]) {
            Ok(p) => p.diags.iter().chain(p.warnings.iter()).map(|d| Diag::from_basic(d, &d.file)).collect(),
            Err(e) => vec![Diag::file(&file, "project.bad_name", e.to_string())],
        };
    }
    let pf = ProjectFile { kind: kind.to_string(), name: name.to_string(), text: text.to_string() };
    let files = [pf];
    let no_infos = std::collections::BTreeMap::new();
    // handlers and menu entries cannot be checked against files that are not here
    let no_sources = std::collections::BTreeMap::new();
    let mut ds = check::check_project(&check::Input { files: &files, infos: &no_infos, program_names: &[], catalog, misplaced: &[], sources: &no_sources }).diags;
    ds.retain(|d| !matches!(d.code, "form.handler_missing" | "form.unknown_fragment" | "app.unknown_form" | "app.unknown_query" | "app.unknown_dashboard" | "dashboard.unknown_query"));
    ds
}

/// `check_one` for a dashboard against the project's other files (the live deployment's saved queries): its query names, parameters
/// and the columns of each query's answer resolve as a project check would, and only this file's diagnostics are returned.
pub fn check_one_against(kind: &str, name: &str, text: &str, catalog: Option<&catalog::State>, others: &[ProjectFile]) -> Vec<Diag> {
    let mut files: Vec<ProjectFile> = others.iter().filter(|f| !(f.kind == kind && f.name == name)).cloned().collect();
    files.push(ProjectFile { kind: kind.to_string(), name: name.to_string(), text: text.to_string() });
    let path = check::project_path(files.last().expect("just pushed"));
    let no_infos = std::collections::BTreeMap::new();
    let no_sources = std::collections::BTreeMap::new();
    let mut ds = check::check_project(&check::Input { files: &files, infos: &no_infos, program_names: &[], catalog, misplaced: &[], sources: &no_sources }).diags;
    ds.retain(|d| d.file == path && !matches!(d.code, "form.handler_missing" | "form.unknown_fragment" | "app.unknown_form" | "app.unknown_query" | "app.unknown_dashboard"));
    ds
}

/// The compiler's machine-readable language reference, as JSON.
pub fn basic_reference() -> Json {
    json::parse(&basic_check::describe::describe_json().text()).unwrap_or(Json::Null)
}
