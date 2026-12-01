// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The typed signature of an API subroutine (BASIC design section 8): the declared types
//! TEXT, NUMBER, INTEGER, BOOLEAN, DATE, TIME, DATETIME, JSON and LIST, and how a JSON value
//! becomes the argument of the program and an OUT parameter becomes JSON again.
//!
//! * TEXT: a JSON string.  NUMBER: a JSON number (or a string that is one); INTEGER: a whole one.
//! * BOOLEAN: `true` / `false`, seen by the program as 1 / 0.
//! * DATE `YYYY-MM-DD`, TIME `HH:MM:SS`, DATETIME `YYYY-MM-DDTHH:MM:SS`: ISO strings (the stored
//!   digits `YYYYMMDD`, `HHMMSSCC`, `YYYYMMDDHHMMSSCC` are taken too); the program receives a tagged
//!   value holding the stored digits (the stored form of E4), so a day number cannot be passed by
//!   mistake, and an OUT parameter of these types is shown in ISO.
//! * JSON: any JSON value, passed as its text.  LIST: a JSON array, passed as the dynamic array
//!   the E2 mapping gives (fields, values, subvalues).

use crate::deploy::ParamInfo;
use crate::runner::ArgVal;
use basic_vm::TagKind;
use text::json::{self, Json};
use text::Decimal;

/// One problem with a request's arguments: the parameter and what is wrong.
#[derive(Debug, Clone)]
pub struct ArgError {
    pub param: String,
    pub message: String,
}

fn bad(p: &ParamInfo, m: impl Into<String>) -> ArgError {
    ArgError { param: p.name.clone(), message: m.into() }
}

/// The program's argument for the JSON value `v` of parameter `p`.
pub fn to_arg(p: &ParamInfo, v: &Json) -> Result<ArgVal, ArgError> {
    let ty = p.ty.as_deref().unwrap_or("text");
    match ty {
        "text" => match v {
            Json::Str(s) => Ok(ArgVal::Text(s.clone())),
            _ => Err(bad(p, "must be a JSON string")),
        },
        "number" | "integer" => {
            let t = match v {
                Json::Num(n) => n.clone(),
                Json::Str(s) if Decimal::parse(s).is_ok() && !s.is_empty() => s.clone(),
                _ => return Err(bad(p, "must be a number")),
            };
            let d = Decimal::parse(&t).map_err(|_| bad(p, "must be a number"))?;
            if ty == "integer" && d.round(0) != d {
                return Err(bad(p, "must be a whole number"));
            }
            Ok(ArgVal::Text(d.to_string()))
        }
        "boolean" => match v {
            Json::Bool(b) => Ok(ArgVal::Text(if *b { "1" } else { "0" }.into())),
            _ => Err(bad(p, "must be true or false")),
        },
        // given in ISO (the API's form) or as the stored digits; the program is given the stored form
        "date" => match v {
            Json::Str(s) if basic_vm::temporal_stored(TagKind::Date, s).is_some() => Ok(ArgVal::Tag(TagKind::Date, basic_vm::temporal_stored(TagKind::Date, s).unwrap_or_default())),
            _ => Err(bad(p, "must be an ISO date YYYY-MM-DD (or the stored YYYYMMDD)")),
        },
        "time" => match v {
            Json::Str(s) if basic_vm::temporal_stored(TagKind::Time, s).is_some() => Ok(ArgVal::Tag(TagKind::Time, basic_vm::temporal_stored(TagKind::Time, s).unwrap_or_default())),
            _ => Err(bad(p, "must be an ISO time HH:MM:SS with at most two fraction digits (or the stored HHMMSSCC)")),
        },
        "datetime" => match v {
            Json::Str(s) if basic_vm::temporal_stored(TagKind::DateTime, s).is_some() => Ok(ArgVal::Tag(TagKind::DateTime, basic_vm::temporal_stored(TagKind::DateTime, s).unwrap_or_default())),
            _ => Err(bad(p, "must be an ISO datetime YYYY-MM-DDTHH:MM:SS (UTC, at most two fraction digits) or the stored YYYYMMDDHHMMSSCC")),
        },
        "json" => Ok(ArgVal::Text(v.to_text())),
        "list" => match v {
            Json::Arr(_) => json::json_to_array(&v.to_text()).map(ArgVal::Text).map_err(|e| bad(p, format!("is not a list of fields, values and subvalues: {}", e))),
            _ => Err(bad(p, "must be a JSON array")),
        },
        other => Err(bad(p, format!("has the type {}, which this server does not know", other))),
    }
}

/// The `record` argument of a form handler.  A parameter declared JSON arrives as a collection (a list for a JSON array):
/// the JSON-tagged value of the language, so `record{'field'}` reads naturally and is not text to parse.  Any other
/// declared type is built as for a call.
pub fn to_record_arg(p: &ParamInfo, record: &Json) -> Result<ArgVal, ArgError> {
    if p.ty.as_deref() == Some("json") && matches!(record, Json::Obj(_) | Json::Arr(_)) {
        return Ok(ArgVal::Tag(TagKind::Json, record.to_text()));
    }
    to_arg(p, record)
}

/// An OUT or INOUT parameter's final value as JSON; None (never assigned) is `null`.
pub fn from_out(p: &ParamInfo, v: Option<&str>) -> Result<Json, ArgError> {
    let Some(t) = v else { return Ok(Json::Null) };
    let ty = p.ty.as_deref().unwrap_or("text");
    Ok(match ty {
        "number" | "integer" => {
            if t.is_empty() {
                Json::Null
            } else {
                match Decimal::parse(t) {
                    Ok(d) => Json::Num(d.to_string()),
                    Err(_) => return Err(bad(p, format!("was left holding {:?}, which is not a number", clip(t)))),
                }
            }
        }
        "boolean" => Json::Bool(!(t.is_empty() || t == "0")),
        "json" => {
            if t.is_empty() {
                Json::Null
            } else {
                json::parse(t).map_err(|e| bad(p, format!("was left holding text that is not JSON ({})", e)))?
            }
        }
        "list" => json::parse(&json::array_to_json(t)).map_err(|e| bad(p, e.to_string()))?,
        // the API shows a date, time or datetime in ISO 8601; the program holds the stored digits
        "date" => Json::Str(basic_vm::temporal_iso(TagKind::Date, t).unwrap_or_else(|| t.to_string())),
        "time" => Json::Str(basic_vm::temporal_iso(TagKind::Time, t).unwrap_or_else(|| t.to_string())),
        "datetime" => Json::Str(basic_vm::temporal_iso(TagKind::DateTime, t).unwrap_or_else(|| t.to_string())),
        _ => Json::Str(t.to_string()),
    })
}

fn clip(s: &str) -> String {
    if s.chars().count() > 30 {
        format!("{}...", s.chars().take(30).collect::<String>())
    } else {
        s.to_string()
    }
}
