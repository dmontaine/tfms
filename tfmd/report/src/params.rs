// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The parameters a report is asked for at run time: those of its saved query and its own, typed.  A value
//! typed as text on a command line becomes a JSON number, boolean or text by the declared type; a value
//! that does not fit its type is refused in words before the query runs.

use crate::model::{ParamDecl, Report, SavedQuery};
use query::Params;
use text::json::Json;
use text::Decimal;

/// The saved query's parameters, then the report's own (a name given twice takes the report's declaration).
pub fn declared(report: &Report, saved: Option<&SavedQuery>) -> Vec<ParamDecl> {
    let mut out: Vec<ParamDecl> = saved.map(|s| s.params.clone()).unwrap_or_default();
    for p in &report.params {
        out.retain(|q| q.name != p.name);
        out.push(p.clone());
    }
    out
}

fn date_ok(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() == 10 && b[4] == b'-' && b[7] == b'-' && v.bytes().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit()) && (1..=12).contains(&v[5..7].parse::<u32>().unwrap_or(0)) && (1..=31).contains(&v[8..10].parse::<u32>().unwrap_or(0))
}

fn time_ok(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() >= 8 && b[2] == b':' && b[5] == b':' && [0, 1, 3, 4, 6, 7].iter().all(|i| b[*i].is_ascii_digit())
}

/// One value of a declared type, as JSON.
pub fn typed_value(name: &str, ty: &str, v: &str) -> Result<Json, String> {
    let bad = |what: &str| format!("parameter {}: {:?} is not {}", name, v, what);
    Ok(match ty {
        "number" => {
            Decimal::parse(v.trim()).map_err(|_| bad("a number"))?;
            Json::Num(v.trim().to_string())
        }
        "integer" => {
            v.trim().parse::<i64>().map_err(|_| bad("a whole number"))?;
            Json::Num(v.trim().to_string())
        }
        "boolean" => match v.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Json::Bool(true),
            "false" | "0" | "no" => Json::Bool(false),
            _ => return Err(bad("true or false")),
        },
        "date" => {
            if !date_ok(v.trim()) {
                return Err(bad("a date (YYYY-MM-DD)"));
            }
            Json::Str(v.trim().to_string())
        }
        "time" => {
            if !time_ok(v.trim()) {
                return Err(bad("a time (HH:MM:SS)"));
            }
            Json::Str(v.trim().to_string())
        }
        "datetime" => {
            let t = v.trim();
            match t.split_once('T') {
                Some((d, tm)) if date_ok(d) && time_ok(tm) => Json::Str(t.to_string()),
                _ => return Err(bad("a date and time (YYYY-MM-DDTHH:MM:SSZ)")),
            }
        }
        _ => Json::Str(v.to_string()),
    })
}

/// The typed parameters of a run from what was given (`name`, text).
pub fn typed(decls: &[ParamDecl], given: &[(String, String)]) -> Result<Params, String> {
    let mut out = Params::new();
    for (k, _) in given {
        if !decls.iter().any(|d| d.name == *k) {
            let names: Vec<&str> = decls.iter().map(|d| d.name.as_str()).collect();
            return Err(if names.is_empty() { format!("the report has no parameter {} (it takes none)", k) } else { format!("the report has no parameter {} (its parameters: {})", k, names.join(", ")) });
        }
    }
    for d in decls {
        let given_v = given.iter().rev().find(|(k, _)| *k == d.name).map(|(_, v)| v.as_str());
        match (given_v, &d.default) {
            (Some(v), _) => {
                out.insert(d.name.clone(), typed_value(&d.name, &d.ty, v)?);
            }
            (None, Some(def)) => {
                out.insert(d.name.clone(), def.clone());
            }
            (None, None) if d.required => {
                return Err(format!("parameter {} is required{} (--param {}=VALUE)", d.name, d.label.as_ref().map(|l| format!(": {}", l)).unwrap_or_default(), d.name));
            }
            (None, None) => {}
        }
    }
    Ok(out)
}

/// A parameter's value as text.
pub fn text_of(j: &Json) -> String {
    match j {
        Json::Str(s) | Json::Num(s) => s.clone(),
        Json::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

/// A placeholder of the declared type, to resolve a query before there is a value.
pub fn placeholder(ty: &str) -> Json {
    match ty {
        "number" | "integer" => Json::Num("0".into()),
        "boolean" => Json::Bool(false),
        "date" => Json::Str("2026-01-01".into()),
        "time" => Json::Str("12:00:00".into()),
        "datetime" => Json::Str("2026-01-01T12:00:00Z".into()),
        _ => Json::Str("x".into()),
    }
}
