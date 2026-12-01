// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Interpolation in a text element: `Invoice {ID} for {CUSTOMER.NAME}, total {sum(AMOUNT)|money}`.
//! What follows a `|` is a named format and/or `option=value` words (`money`, `dd mmm yyyy`, `number decimals=2`), read by
//! `fmt::Spec::from_pipe`; this module keeps it as the text it is.
//!
//! * `{COLUMN}` - the column's value in the current row (in a break header or footer: the first or last row
//!   of the group); `{COLUMN|format}` formats it.
//! * `{:name}` - a parameter of the report.
//! * `{sum(COLUMN)}`, `{mean(..)}`, `{min(..)}`, `{max(..)}`, `{count(..)}` - the aggregate over what the band
//!   covers (all the data in a report band, the group in a break band); `{count}` - the records covered.
//! * `{page}`, `{pages}` - in the page header and footer only; `{title}`, `{today}`.
//! * `{{` and `}}` are a `{` and a `}`.

use crate::model::Func;

#[derive(Debug, Clone, PartialEq)]
pub enum Ref {
    Page,
    Pages,
    Title,
    Today,
    Count,
    Param(String),
    Agg(Func, String),
    Col(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Lit(String),
    Ref { r: Ref, format: Option<String> },
}

fn classify(t: &str) -> Result<Ref, String> {
    let t = t.trim();
    if t.is_empty() {
        return Err("an empty {}".into());
    }
    if let Some(p) = t.strip_prefix(':') {
        if p.is_empty() {
            return Err("{:} names no parameter".into());
        }
        return Ok(Ref::Param(p.to_string()));
    }
    match t {
        "page" => return Ok(Ref::Page),
        "pages" => return Ok(Ref::Pages),
        "title" => return Ok(Ref::Title),
        "today" => return Ok(Ref::Today),
        "count" => return Ok(Ref::Count),
        _ => {}
    }
    if let Some((f, rest)) = t.split_once('(') {
        if let Some(col) = rest.strip_suffix(')') {
            if let Some(func) = Func::parse(&f.trim().to_ascii_lowercase()) {
                let col = col.trim();
                if col.is_empty() {
                    return Err(format!("{}() names no column", func.name()));
                }
                return Ok(Ref::Agg(func, col.to_string()));
            }
        }
    }
    Ok(Ref::Col(t.to_string()))
}

pub fn parse(s: &str) -> Result<Vec<Part>, String> {
    let mut out = Vec::new();
    let mut lit = String::new();
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '{' if c.get(i + 1) == Some(&'{') => {
                lit.push('{');
                i += 2;
            }
            '}' if c.get(i + 1) == Some(&'}') => {
                lit.push('}');
                i += 2;
            }
            '{' => {
                let Some(close) = c[i + 1..].iter().position(|x| *x == '}') else { return Err("a { is not closed (write {{ for a brace)".into()) };
                let inner: String = c[i + 1..i + 1 + close].iter().collect();
                if inner.contains('{') {
                    return Err("a { inside a {}".into());
                }
                let (what, format) = match inner.split_once('|') {
                    Some((a, b)) => (a.to_string(), Some(b.to_string())),
                    None => (inner, None),
                };
                if !lit.is_empty() {
                    out.push(Part::Lit(std::mem::take(&mut lit)));
                }
                out.push(Part::Ref { r: classify(&what)?, format });
                i += close + 2;
            }
            '}' => return Err("a } with no { (write }} for a brace)".into()),
            ch => {
                lit.push(ch);
                i += 1;
            }
        }
    }
    if !lit.is_empty() {
        out.push(Part::Lit(lit));
    }
    Ok(out)
}
