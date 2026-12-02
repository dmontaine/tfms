// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! `basic convert --catalog` with dotted file variables (2 Dec 2026): converted exactly as the same program with undotted ones.

use basic_check::convert::{convert_source, FileResult};
use basic_check::{check_source, Catalog, FieldDetail, FileDetail, Options};
use basic_syntax::codes::Severity;
use std::collections::BTreeMap;

fn catalog() -> Catalog {
    let mut m = BTreeMap::new();
    for (i, n) in ["customer", "order_date", "status"].iter().enumerate() {
        m.insert(n.to_string(), FieldDetail { name: n.to_string(), ty: "text".to_string(), pos: i as u32 + 1, ..Default::default() });
    }
    let mut c = Catalog::default().with_file("orders", &["customer", "order_date", "status"]).with_file("customers", &["name"]);
    c.detail.insert("orders".into(), FileDetail { name: "orders".to_string(), fields: m, ..Default::default() });
    c
}

fn opts() -> Options {
    Options { catalog: Some(catalog()), ..Default::default() }
}

fn conv(src: &str) -> FileResult {
    convert_source("t.bas", src, &opts(), None)
}

fn errors(text: &str) -> Vec<String> {
    check_source("t.bas", text, &opts()).into_iter().filter(|d| d.severity == Severity::Error).map(|d| format!("{} line {}: {}", d.code, d.line, d.message)).collect()
}

fn says(r: &FileResult) -> Vec<String> {
    r.reports.iter().map(|x| format!("{} line {}: {}", x.code, x.line, x.why)).collect()
}

fn whole(src: &str) -> FileResult {
    let r = conv(src);
    assert!(!r.text.to_lowercase().contains("open "), "OPEN kept:\n{}\n{:?}", r.text, says(&r));
    assert!(!r.text.contains('<'), "a position is left:\n{}\n{:?}", r.text, says(&r));
    assert!(r.text.contains("order.order_date"), "{}", r.text);
    assert!(r.reports.iter().all(|x| x.kind == "name like a file"), "left for a person: {:?}\n{}", says(&r), r.text);
    assert!(errors(&r.text).is_empty(), "{:?}\n{}", errors(&r.text), r.text);
    r
}

#[test]
fn undotted_file_variable() {
    whole("open 'ORDERS' to f else stop\nread order from f, 'O1' else stop\ncrt order<2>\nend\n");
}

#[test]
fn dotted_file_variable() {
    let r = whole("open 'ORDERS' to ORDERS.F else stop\nread order from ORDERS.F, 'O1' else stop\ncrt order<2>\nend\n");
    assert!(r.text.to_lowercase().contains("read(orders, 'o1')"), "{}", r.text);
}

#[test]
fn dotted_file_variable_with_an_else_block() {
    let r = whole("open 'ORDERS' to ORDERS.F else stop\nread order from ORDERS.F, 'O1' else\n  crt 'none'\n  stop\nend\ncrt order<2>\nend\n");
    assert!(r.text.to_lowercase().contains("read(orders, 'o1')"), "{}", r.text);
}

#[test]
fn two_dotted_file_variables() {
    let r = whole("open 'ORDERS' to ORDERS.F else stop\nopen 'ORDERS' to MY.ORDERS.FILE else stop\nread order from ORDERS.F, 'O1' else stop\nread o2 from MY.ORDERS.FILE, 'O2' else stop\ncrt order<2>\ncrt o2<2>\nend\n");
    assert!(r.text.to_lowercase().matches("read(orders,").count() == 2, "{}", r.text);
}

#[test]
fn never_fewer_rewritten_than_without_a_catalog() {
    let src = "open 'ORDERS' to ORDERS.F else stop\nread order from ORDERS.F, 'O1' else stop\ncrt order<2>\nend\n";
    let plain = convert_source("t.bas", src, &Options::default(), None);
    let with = conv(src);
    assert!(plain.text.to_lowercase().contains("read(orders"), "{}", plain.text);
    assert!(with.text.to_lowercase().contains("read(orders"), "{}", with.text);
    assert!(with.reports.len() <= plain.reports.len(), "{:?}", says(&with));
}
