// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd query convert SENTENCE` opens no database: it converts (exit 0) or says the sentence is
//! not one (exit 1). What it prints is tested through `query::convert` (query/tests/query_round.rs).

fn args(a: &[&str]) -> Vec<Vec<u8>> {
    a.iter().map(|x| x.as_bytes().to_vec()).collect()
}

#[test]
fn convert_needs_no_database_and_refuses_what_is_not_a_sentence() {
    assert_eq!(querycli::run_query(&args(&["convert", "LIST ORDERS WITH STATUS <> \"OPEN\" AND PAID"])), 0);
    assert_eq!(querycli::run_query(&args(&["convert", "LIST ORDERS WITH AMOUNT > 5"])), 0, "nothing to change is not an error");
    assert_eq!(querycli::run_query(&args(&["convert", "LIST"])), 1);
    assert_eq!(querycli::run_query(&args(&["convert", "LIST ORDERS WITH A = 1 OR B = 2 AND C = 3"])), 1);
}
