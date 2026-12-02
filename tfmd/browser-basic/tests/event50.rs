// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The trial's 50-line event (`event50.bas`, the page serves the same file): checked as a browser program and run natively against a
//! scripted form - the reference answers the browser run is compared with.

use basic_vm::browserhost::{run_event, Change};

const SRC: &str = include_str!("event50.bas");

fn form() -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = Vec::new();
    for n in 1..=5 {
        v.push((format!("qty_{n}"), String::new()));
        v.push((format!("price_{n}"), String::new()));
        v.push((format!("line_{n}"), String::new()));
    }
    for n in ["region", "subtotal", "discount", "tax", "total", "discount_note", "submit"] {
        v.push((n.to_string(), String::new()));
    }
    v
}

fn put(v: &mut [(String, String)], k: &str, x: &str) {
    v.iter_mut().find(|(n, _)| n == k).unwrap().1 = x.to_string();
}

#[test]
fn the_fifty_line_event_runs_natively() {
    assert!(SRC.lines().count() >= 50, "{} lines", SRC.lines().count());
    let mut f = form();
    put(&mut f, "qty_1", "10");
    put(&mut f, "price_1", "12.50");
    put(&mut f, "qty_2", "4");
    put(&mut f, "price_2", "100");
    put(&mut f, "region", "EU");
    let r = run_event(SRC, &f, 1_800_000_000).unwrap_or_else(|e| panic!("{:?}", e.iter().map(|d| (d.line, d.message.clone())).collect::<Vec<_>>()));
    assert!(r.error.is_none(), "{:?}", r.error.map(|e| (e.message, e.line)));
    let get = |k: &str| r.values.iter().find(|(n, _)| n == k).unwrap().1.clone();
    // 125.00 + 400.00 = 525.00; 5% off = 498.75; EU tax 20% = 99.75; total 598.50
    assert_eq!(get("line_1"), "125.00");
    assert_eq!(get("subtotal"), "525.00");
    assert_eq!(get("discount"), "26.25");
    assert_eq!(get("tax"), "99.75");
    assert_eq!(get("total"), "598.50");
    assert!(r.changes.contains(&Change::Message("A discount of 5% applies to 14 items".into())), "{:?}", r.changes);
    assert!(r.changes.contains(&Change::Enable { name: "submit".into(), flag: true }));
    assert!(!r.changes.iter().any(|c| matches!(c, Change::Server { .. })));
}
