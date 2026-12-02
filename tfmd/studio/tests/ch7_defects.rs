// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd project check` (names decision 15): the functions that take rows are known without a catalog, as they are to `basic check`;
//! an unknown function is still reported.

const ROWS: &str = "ids = select(o in orders where o.status = 'OPEN')\nn = count(o in orders where o.status = 'OPEN')\nt = sum(o.amount for o in orders)\na = any(o.amount > 1 for o in orders)\ne = every(o.amount > 1 for o in orders)\nz = no(o.amount > 1 for o in orders)\nprint ids..count, n, t, a, e, z\nend\n";

fn said(src: &str) -> Vec<String> {
    let r = studio::check_project(&[("p".to_string(), src.to_string())], &[], &[], None).unwrap();
    r.diags.iter().map(|d| d.text()).collect()
}

#[test]
fn the_row_functions_are_known_to_project_check() {
    let s = said(ROWS);
    assert!(!s.iter().any(|m| m.contains("B0117")), "{:?}", s);
}

#[test]
fn an_unknown_function_is_still_reported_by_project_check() {
    let s = said("x = frobnicate(1)\nprint x\nend\n");
    assert!(s.iter().any(|m| m.contains("FROBNICATE")), "{:?}", s);
}
