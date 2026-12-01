// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The rule language (studio API section 2): ONE corpus of cases, `rules_corpus.json`, run by the
//! Rust evaluator (`studio::rules`) and by the browser's JavaScript (`console/src/rules.js`)
//! through Deno, and the operator tables of the two compared.  The JavaScript half needs Deno at
//! the project's third-party directory; when it is not there the half is skipped with a message
//! (nothing is ever fetched, and Deno is run with `--no-remote` and no permission but reading).

use auth::jx::Get;
use std::collections::BTreeMap;
use std::path::PathBuf;
use studio::rules::{self, Env, FieldState, RType, Rule, Then};
use text::json::{self, Json};

/// A rule's `when` is a query condition over the form's file; reading it needs no catalog.
const FILE: &str = "ORDERS";
const CORPUS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/rules_corpus.json");
const RUNNER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/rules_runner.js");
const DENO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../thirdparty/extracted/deno/deno");

struct CaseEnv {
    values: BTreeMap<String, String>,
    types: BTreeMap<String, String>,
    /// The values of the list fields, and the names of the list fields.
    lists: BTreeMap<String, Vec<String>>,
    multi: Vec<String>,
}

impl Env for CaseEnv {
    fn value(&self, field: &str) -> String {
        self.values.get(field).cloned().or_else(|| self.lists.get(field).and_then(|l| l.first().cloned())).unwrap_or_default()
    }
    fn rtype(&self, field: &str) -> RType {
        let t = RType::parse(self.types.get(field).map(String::as_str).unwrap_or("text")).unwrap_or(RType { fam: rules::Fam::Text, iso: None, multi: false });
        RType { multi: self.multi.iter().any(|m| m == field), ..t }
    }
    fn values(&self, field: &str) -> Vec<String> {
        match self.lists.get(field) {
            Some(l) => l.iter().filter(|v| !v.is_empty()).cloned().collect(),
            None => Some(self.value(field)).filter(|v| !v.is_empty()).into_iter().collect(),
        }
    }
}

fn corpus() -> Json {
    json::parse(&std::fs::read_to_string(CORPUS).expect("the corpus")).expect("the corpus is JSON")
}

fn map_of(j: &Json, key: &str) -> BTreeMap<String, String> {
    match j.get(key) {
        Some(Json::Obj(m)) => m.iter().map(|(k, v)| (k.clone(), if let Json::Str(s) = v { s.clone() } else { String::new() })).collect(),
        _ => BTreeMap::new(),
    }
}

fn env_of(c: &Json) -> CaseEnv {
    let lists = match c.get("lists") {
        Some(Json::Obj(m)) => m.iter().map(|(k, v)| (k.clone(), if let Json::Arr(a) = v { a.iter().filter_map(|x| if let Json::Str(s) = x { Some(s.clone()) } else { None }).collect() } else { Vec::new() })).collect(),
        _ => BTreeMap::new(),
    };
    let multi = list(c, "multi").iter().filter_map(|m| if let Json::Str(s) = m { Some(s.clone()) } else { None }).collect();
    CaseEnv { values: map_of(c, "values"), types: map_of(c, "types"), lists, multi }
}

fn list<'a>(j: &'a Json, key: &str) -> &'a [Json] {
    j.arr(key).map(|v| v.as_slice()).unwrap_or(&[])
}

fn fs_of(j: &Json) -> FieldState {
    FieldState { shown: j.boolean("shown").unwrap(), required: j.boolean("required").unwrap(), readonly: j.boolean("readonly").unwrap() }
}

#[test]
fn the_corpus_has_at_least_sixty_cases() {
    let c = corpus();
    let n = list(&c, "eval").len() + list(&c, "state").len() + list(&c, "syntax_errors").len() + list(&c, "type_errors").len();
    assert!(n >= 60, "{} cases", n);
}

#[test]
fn the_rust_evaluator_agrees_with_the_corpus() {
    let c = corpus();
    let mut failures = Vec::new();
    for case in list(&c, "eval") {
        let name = case.str("name").unwrap();
        match rules::parse(FILE, case.str("when").unwrap()) {
            Err(e) => failures.push(format!("{}: refused: {}", name, e.message)),
            Ok(expr) => {
                let got = rules::eval(&expr, &env_of(case));
                if Some(got) != case.boolean("expect") {
                    failures.push(format!("{}: expected {:?}, got {}", name, case.boolean("expect"), got));
                }
            }
        }
    }
    for case in list(&c, "state") {
        let name = case.str("name").unwrap();
        let mut rs = Vec::new();
        for r in list(case, "rules") {
            let when = rules::parse(FILE, r.str("when").unwrap()).unwrap_or_else(|e| panic!("{}: {}", name, e.message));
            let fields: Vec<String> = list(r, "fields").iter().map(|f| if let Json::Str(s) = f { s.to_ascii_lowercase() } else { String::new() }).collect();
            rs.push(Rule { when, then: Then::parse(r.str("then").unwrap()).unwrap(), fields });
        }
        let got = rules::state_of(&rs, &env_of(case), case.str("field").unwrap(), fs_of(case.get("base").unwrap()));
        let want = fs_of(case.get("expect").unwrap());
        if got != want {
            failures.push(format!("{}: expected {:?}, got {:?}", name, want, got));
        }
    }
    for case in list(&c, "syntax_errors") {
        match rules::parse(FILE, case.str("when").unwrap()) {
            Ok(_) => failures.push(format!("{}: was accepted", case.str("name").unwrap())),
            Err(e) => {
                // the query language's own refusal (`query.*`), or the empty rule's
                if !(e.code.starts_with("query.") || e.code == "rule.syntax") {
                    failures.push(format!("{}: refused with {}", case.str("name").unwrap(), e.code));
                }
            }
        }
    }
    for case in list(&c, "type_errors") {
        let name = case.str("name").unwrap();
        let types = map_of(case, "types");
        let multi: Vec<String> = list(case, "multi").iter().filter_map(|m| if let Json::Str(s) = m { Some(s.clone()) } else { None }).collect();
        let lookup = |f: &str| -> Option<(RType, bool)> { types.get(f).and_then(|t| RType::parse(t)).map(|t| (t, multi.iter().any(|m| m == f))) };
        match rules::parse(FILE, case.str("when").unwrap()) {
            Err(e) => failures.push(format!("{}: did not parse: {}", name, e.message)),
            Ok(expr) => match rules::check(&expr, &lookup) {
                Ok(()) => failures.push(format!("{}: the checker accepted it", name)),
                Err(e) => {
                    if Some(e.code) != case.str("code") {
                        failures.push(format!("{}: expected {:?}, got {}", name, case.str("code"), e.code));
                    }
                }
            },
        }
    }
    assert!(failures.is_empty(), "failing cases:\n{}", failures.join("\n"));
}

#[test]
fn every_eval_case_that_the_checker_refuses_is_a_type_error_case_only() {
    // The browser evaluates rules the server already accepted: an `eval` case must pass the
    // server's checker, so the two halves are given the same kind of input.
    let c = corpus();
    for case in list(&c, "eval") {
        let name = case.str("name").unwrap();
        // two cases deliberately show what evaluation does with a kind mismatch (never equal)
        if name == "a text constant never equals a numeric field" {
            continue;
        }
        let types = map_of(case, "types");
        let multi: Vec<String> = list(case, "multi").iter().filter_map(|m| if let Json::Str(s) = m { Some(s.clone()) } else { None }).collect();
        let lookup = |f: &str| -> Option<(RType, bool)> { Some((RType::parse(types.get(f).map(String::as_str).unwrap_or("text")).unwrap(), multi.iter().any(|m| m == f))) };
        let expr = rules::parse(FILE, case.str("when").unwrap()).unwrap();
        if let Err(e) = rules::check(&expr, &lookup) {
            panic!("the eval case {:?} is refused by the checker: {}", name, e.message);
        }
    }
}

/// The corpus with `tree` (what the server freezes: `rules::expr_json`) added to each eval case and each state case's rules.
fn with_trees(c: &Json) -> Json {
    let tree = |when: &str| rules::parse(FILE, when).map(|e| rules::expr_json(&e)).unwrap_or(Json::Null);
    let Json::Obj(top) = c else { return c.clone() };
    let mut out = Vec::new();
    for (k, v) in top {
        let nv = match (k.as_str(), v) {
            ("eval", Json::Arr(cases)) => Json::Arr(
                cases
                    .iter()
                    .map(|case| {
                        let Json::Obj(m) = case else { return case.clone() };
                        let mut m = m.clone();
                        m.push(("tree".to_string(), tree(case.str("when").unwrap_or(""))));
                        Json::Obj(m)
                    })
                    .collect(),
            ),
            ("state", Json::Arr(cases)) => Json::Arr(
                cases
                    .iter()
                    .map(|case| {
                        let Json::Obj(m) = case else { return case.clone() };
                        let mut m: Vec<(String, Json)> = m.clone();
                        for (mk, mv) in m.iter_mut() {
                            if mk == "rules" {
                                let new = if let Json::Arr(rs) = &*mv {
                                    Some(Json::Arr(
                                        rs.iter()
                                            .map(|r| {
                                                let Json::Obj(rm) = r else { return r.clone() };
                                                let mut rm = rm.clone();
                                                rm.push(("tree".to_string(), tree(r.str("when").unwrap_or(""))));
                                                Json::Obj(rm)
                                            })
                                            .collect(),
                                    ))
                                } else {
                                    None
                                };
                                if let Some(n) = new {
                                    *mv = n;
                                }
                            }
                        }
                        Json::Obj(m)
                    })
                    .collect(),
            ),
            _ => v.clone(),
        };
        out.push((k.clone(), nv));
    }
    Json::Obj(out)
}

fn deno() -> Option<PathBuf> {
    let p = PathBuf::from(DENO);
    p.exists().then_some(p)
}

fn run_js() -> Option<Json> {
    let Some(deno) = deno() else {
        eprintln!("SKIPPED the JavaScript half of the rules corpus: {} does not exist (nothing is fetched)", DENO);
        return None;
    };
    let cache = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/deno-cache");
    std::fs::create_dir_all(&cache).unwrap();
    // The browser has no parser: it evaluates the tree the server freezes from each `when`.  So the JavaScript half is given the
    // corpus with that tree (made by the Rust reader of the query condition) beside each condition.
    let enriched = cache.join("rules_corpus_with_trees.json");
    std::fs::write(&enriched, with_trees(&corpus()).to_text()).unwrap();
    let out = std::process::Command::new(&deno)
        .env("DENO_DIR", &cache)
        .env("DENO_NO_UPDATE_CHECK", "1")
        .env_remove("HTTP_PROXY")
        .env_remove("HTTPS_PROXY")
        .args(["run", "--no-remote", "--no-prompt", "--no-config", "--no-lock", &format!("--allow-read={}", enriched.display()), RUNNER, &enriched.display().to_string()])
        .output()
        .expect("deno runs");
    assert!(out.status.success(), "deno failed: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    Some(json::parse(text.lines().last().unwrap_or("")).unwrap_or_else(|e| panic!("deno printed {:?}: {}", text, e)))
}

#[test]
fn the_javascript_evaluator_agrees_with_the_corpus_and_reads_the_same_operator_table() {
    let Some(r) = run_js() else { return };
    let fails: Vec<String> = list(&r, "failures").iter().map(|f| format!("{}: {}", f.str("name").unwrap_or("?"), f.str("why").unwrap_or("?"))).collect();
    assert!(fails.is_empty(), "failing cases in the JavaScript evaluator:\n{}", fails.join("\n"));
    let counts = r.get("counts").unwrap();
    let c = corpus();
    assert_eq!(counts.num("eval"), Some(list(&c, "eval").len() as u64));
    assert_eq!(counts.num("state"), Some(list(&c, "state").len() as u64));
    assert_eq!(counts.num("syntax_errors"), Some(list(&c, "syntax_errors").len() as u64));
}

#[test]
fn the_javascript_evaluator_is_safe_under_a_strict_content_security_policy() {
    let js = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../console/src/rules.js")).unwrap();
    for banned in ["eval(", "new Function", "Function(", "innerHTML", "document.write", "setTimeout(\"", "import("] {
        assert!(!js.contains(banned), "rules.js contains {}", banned);
    }
}
