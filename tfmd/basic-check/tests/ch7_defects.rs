// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! The chapter 7 defects the checker owns (`modules/basic-2b2/brief-ch7-defects.md`, names decision 15): the functions that take rows
//! (`select`, `count`, `sum`, `any`, `every`, `no`) are known with or without a catalog; an unknown function is still reported.

use basic_check::{check_source, Catalog, Options};

fn said(src: &str, o: &Options) -> Vec<String> {
    check_source("t.bas", src, o).into_iter().map(|d| format!("{} {}", d.code, d.message)).collect()
}

const ROWS: &str = "ids = select(o in orders where o.status = 'OPEN')\nn = count(o in orders where o.status = 'OPEN')\nt = sum(o.amount for o in orders)\na = any(o.amount > 1 for o in orders)\ne = every(o.amount > 1 for o in orders)\nz = no(o.amount > 1 for o in orders)\nprint ids..count, n, t, a, e, z\nend\n";

#[test]
fn decision_15_the_row_functions_are_known_without_a_catalog() {
    let said = said(ROWS, &Options::default());
    assert!(!said.iter().any(|m| m.starts_with("B0117")), "{:?}", said);
}

#[test]
fn decision_15_the_row_functions_are_known_with_a_catalog() {
    let o = Options { catalog: Some(Catalog::default().with_file("orders", &["status", "amount"])), ..Default::default() };
    let said = said(ROWS, &o);
    assert!(!said.iter().any(|m| m.starts_with("B0117")), "{:?}", said);
}

#[test]
fn decision_15_an_unknown_function_is_still_reported_and_there_is_no_all() {
    for o in [Options::default(), Options { catalog: Some(Catalog::default().with_file("orders", &["status", "amount"])), ..Default::default() }] {
        let s = said("x = frobnicate(1)\nend\n", &o);
        assert!(s.iter().any(|m| m.contains("FROBNICATE")), "{:?}", s);
        let s = said("a = all(o.amount > 1 for o in orders)\nend\n", &o);
        assert!(s.iter().any(|m| m.contains("ALL")), "{:?}", s);
    }
}
