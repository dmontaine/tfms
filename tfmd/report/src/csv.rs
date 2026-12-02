// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The CSV renderer (RFC 4180, lines end in CR LF, like the query engine's CSV): the DATA of a list report -
//! the field, formula and running-total elements of its detail band as columns, one row per record or, when
//! the report has a nested band, one row per line of the group with the record's own columns repeated.
//! Headings, breaks, subtotals and totals are layout and are not in the file, and neither are display formats
//! (`#,##0.00`, `DD MMM YYYY`): a file is for a program to read.  Dates, times and datetimes are in their ISO 8601
//! view, as the API shows them (a value invalid for its type is written as stored).  Several values of
//! one cell are joined with `; `.  A value that starts with `=`, `+`, `-` or `@` is written as it is: a spreadsheet
//! that evaluates such a cell is the reader's to configure.

use crate::doc::Doc;

fn q(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

pub fn render(doc: &Doc) -> String {
    let mut o = String::new();
    o.push_str(&doc.table.header.iter().map(|c| q(c)).collect::<Vec<_>>().join(","));
    o.push_str("\r\n");
    for r in &doc.table.rows {
        o.push_str(&r.iter().map(|c| q(c)).collect::<Vec<_>>().join(","));
        o.push_str("\r\n");
    }
    o
}
