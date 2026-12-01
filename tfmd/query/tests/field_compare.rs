// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A field compared with another field of the same record (`WHERE shipped_qty < ordered_qty`), in a sentence and in a tree: the kinds
//! compared as a field is compared with a literal, a list on either side saying ANY / EVERY / NO, the refusals.

mod common;

use common::*;
use query::parse::{parse, parse_condition};
use query::{Input, Params};
use text::json;

fn d(y: i64, m: i64, day: i64) -> String {
    catalog::value::format_date(catalog::value::days_from_civil(y, m, day))
}

/// File T: A, B integers; P number(2), Q number(3); D, E dates; C1, C2 text with ci, C3 text; L, M integer lists; KEEPER a ref to K (CAP number(2)).
fn env() -> Env {
    let e = Env::empty();
    e.op(r#"{"op":"create_file","file":"K"}"#);
    e.op(r#"{"op":"define_field","file":"K","name":"CAP","pos":1,"type":"number(2)"}"#);
    e.put("K", &[("k1".into(), rec(&["50.00"])), ("k2".into(), rec(&["2.00"]))]);
    e.op(r#"{"op":"create_file","file":"T"}"#);
    for (name, pos, ty, extra) in [
        ("A", 1, "integer", ""),
        ("B", 2, "integer", ""),
        ("P", 3, "number(2)", ""),
        ("Q", 4, "number(3)", ""),
        ("D", 5, "date", ""),
        ("E", 6, "date", ""),
        ("C1", 7, "text", ",\"ci\":true"),
        ("C2", 8, "text", ",\"ci\":true"),
        ("C3", 9, "text", ""),
        ("L", 10, "integer", ",\"shape\":\"multi\""),
        ("M", 11, "integer", ",\"shape\":\"multi\""),
    ] {
        e.op(&format!(r#"{{"op":"define_field","file":"T","name":"{}","pos":{},"type":"{}"{}}}"#, name, pos, ty, extra));
    }
    e.op(r#"{"op":"define_field","file":"T","name":"KEEPER","pos":12,"type":"ref","ref":{"file":"K","reverse":"K_TS"}}"#);
    let (d1, d2) = (d(2026, 1, 1), d(2026, 2, 1));
    let rows: [(&str, Vec<&str>); 6] = [
        ("t1", vec!["1", "2", "100.00", "100.000", &d1, &d2, "Abc", "abc", "ABC", "1\u{1e}2", "5", "k1"]),
        ("t2", vec!["5", "5", "1.50", "1.5", &d1, &d1, "x", "X", "x", "5", "5", "k2"]),
        ("t3", vec!["9", "2", "2.00", "3.000", &d2, &d1, "a", "b", "a", "1\u{1e}9", "2\u{1e}3", "k2"]),
        ("t4", vec!["", "3", "", "", "", &d1, "", "", "", "", "", ""]),
        ("t5", vec!["", "", "", "", "", "", "", "", "", "", "", ""]),
        ("t6", vec!["7", "", "7.00", "", &d1, "", "", "", "", "7", "7\u{1e}8", "k1"]),
    ];
    let recs: Vec<(String, Vec<u8>)> = rows.iter().map(|(id, f)| (id.to_string(), rec(f))).collect();
    e.put("T", &recs);
    e.cat.reload().unwrap();
    e
}

fn rows(e: &Env, where_: &str) -> Vec<String> {
    let mut v = ids(&e.q(&format!("LIST T WHERE {}", where_)));
    v.sort();
    v
}

#[test]
fn two_fields_are_compared_with_every_operator() {
    let e = env();
    assert_eq!(rows(&e, "A < B"), ["t1"]);
    assert_eq!(rows(&e, "A <= B"), ["t1", "t2"]);
    assert_eq!(rows(&e, "A > B"), ["t3"]);
    assert_eq!(rows(&e, "A >= B"), ["t2", "t3"]);
    // equal: the same values, or both empty; an empty value is not equal to a filled one
    assert_eq!(rows(&e, "A = B"), ["t2", "t5"]);
    // not equal is NOT (a = b), as for a literal: true for an empty against a filled one
    assert_eq!(rows(&e, "A <> B"), ["t1", "t3", "t4", "t6"]);
    assert_eq!(rows(&e, "A EQ B"), ["t2", "t5"]);
    assert_eq!(rows(&e, "A LT B"), ["t1"]);
}

#[test]
fn decimals_compare_at_their_scales_dates_as_dates_text_with_ci_only_when_both_are() {
    let e = env();
    assert_eq!(rows(&e, "P = Q"), ["t1", "t2", "t4", "t5"]);
    assert_eq!(rows(&e, "P < Q"), ["t3"]);
    assert_eq!(rows(&e, "D < E"), ["t1"]);
    assert_eq!(rows(&e, "D > E"), ["t3"]);
    // both ci: folded; one not ci: exact
    assert_eq!(rows(&e, "C1 = C2"), ["t1", "t2", "t4", "t5", "t6"]);
    assert_eq!(rows(&e, "C1 = C3"), ["t2", "t3", "t4", "t5", "t6"]);
    assert_eq!(rows(&e, "C3 = C1"), ["t2", "t3", "t4", "t5", "t6"]);
    // an integer against a decimal
    assert_eq!(rows(&e, "A = P"), ["t4", "t5", "t6"]);
}

#[test]
fn a_ref_followed_with_the_dot_is_a_field_too() {
    let e = env();
    assert_eq!(rows(&e, "P > KEEPER.CAP"), ["t1"]);
    assert_eq!(rows(&e, "KEEPER.CAP > P"), ["t2", "t6"]);
    assert_eq!(rows(&e, "KEEPER.CAP = P"), ["t3", "t4", "t5"]);
}

#[test]
fn a_list_on_either_side_says_any_every_or_no() {
    let e = env();
    // a bare comparison is MV's ANY in a sentence
    // (two lists with no values are not equal: ANY over no values is false, whatever the other side holds)
    assert_eq!(rows(&e, "L = M"), ["t2", "t6"]);
    assert_eq!(rows(&e, "ANY L = M"), ["t2", "t6"]);
    assert_eq!(rows(&e, "L = ANY M"), ["t2", "t6"]);
    assert_eq!(rows(&e, "EVERY L < M"), ["t1", "t6"]);
    assert_eq!(rows(&e, "NO L = M"), ["t1", "t3", "t4", "t5"]);
    assert_eq!(rows(&e, "EVERY L <= EVERY M"), ["t1", "t2", "t6"]);
}

#[test]
fn every_over_no_values_is_false_and_no_over_none_is_true() {
    let e = env();
    // t4 and t5 have no L: EVERY is false, NO is true
    assert_eq!(rows(&e, "EVERY L < 100"), ["t1", "t2", "t3", "t6"]);
    assert_eq!(rows(&e, "NO L < 100"), ["t4", "t5"]);
    assert_eq!(rows(&e, "EVERY L < M"), ["t1", "t6"]);
    assert_eq!(rows(&e, "NO L < M"), ["t2", "t4", "t5"]);
}

#[test]
fn two_fields_of_kinds_that_cannot_be_compared_are_refused_naming_both() {
    let e = env();
    let err = e.err("LIST T WHERE D < A");
    assert_eq!(err.code, "query.type");
    assert!(err.message.contains('D') && err.message.contains("date") && err.message.contains('A') && err.message.contains("integer"), "{}", err.message);
    assert_eq!(e.err("LIST T WHERE C3 = A").code, "query.type");
    assert_eq!(e.err("LIST T WHERE D = E_X").code, "query.unknown_word");
    // an unknown field on either side names it, with a did-you-mean
    let err = e.err("LIST T WHERE A < BB");
    assert_eq!(err.code, "query.unknown_word");
    assert!(err.message.contains("BB"), "{}", err.message);
    assert!(err.suggestions.iter().any(|s| s == "B"), "{:?}", err.suggestions);
    // a word where a text value was meant: no field of that name, and how a value is written
    let err = e.err("LIST T WHERE C3 = OPEN");
    assert_eq!(err.code, "query.unknown_word");
    assert!(err.suggestions.iter().any(|s| s == "\"OPEN\""), "{:?}", err.suggestions);
    let err = e.err("LIST T WHERE AA < B");
    assert!(err.message.contains("AA"), "{}", err.message);
}

#[test]
fn a_tree_says_the_same_in_field_right_in_either_shape() {
    let e = env();
    let st = e.cat.state();
    let run = |cond: &str| -> Vec<String> {
        let tree = format!(r#"{{"verb":"list","file":"T","where":{}}}"#, cond);
        let j = json::parse(&tree).unwrap();
        let snap = e.db.store().snapshot().unwrap();
        let o = e.eng.run(&snap.as_ref(), &st, &query::OpenHost, "tester", Input::Tree(&j), &Params::new(), &mut query::RunCtx::default()).unwrap_or_else(|er| panic!("{}: {}", cond, er));
        let mut v = ids(&o.result);
        v.sort();
        v
    };
    let long = run(r#"{"test":{"quant":"any","expr":{"path":["A"]},"op":"<","field_right":"B"}}"#);
    let short = run(r#"{"field":"A","op":"<","field_right":"B"}"#);
    assert_eq!(long, ["t1"]);
    assert_eq!(short, long);
    assert_eq!(run(r#"{"field":"P","op":">","field_right":"KEEPER.CAP"}"#), ["t1"]);
    assert_eq!(run(r#"{"field":"L","op":"=","field_right":"M","quant":"every","quant_right":"any"}"#), ["t2", "t6"]);
    // value and field_right together, or field_right on an operator that takes values
    for bad in [
        r#"{"field":"A","op":"<","field_right":"B","value":{"number":"1"}}"#,
        r#"{"field":"A","op":"like","field_right":"B"}"#,
        r#"{"field":"A","op":"is_empty","field_right":"B"}"#,
    ] {
        let j = json::parse(bad).unwrap();
        assert!(query::ast::cond_from(&j).is_err(), "{}", bad);
    }
    // the tree of a sentence has the member
    let q = parse("LIST T WHERE A < B").unwrap();
    let text = q.to_json().to_text();
    assert!(text.contains("\"field_right\":\"B\""), "{}", text);
    // and the sentence of the tree reads back to it
    assert_eq!(q.to_sentence(), "LIST T WHERE A < B");
    let q2 = parse(&q.to_sentence()).unwrap();
    assert_eq!(q2.to_json().to_text(), text);
    let q3 = parse("LIST T WHERE EVERY L <> NO M").unwrap();
    assert_eq!(parse(&q3.to_sentence()).unwrap().to_json().to_text(), q3.to_json().to_text());
}

#[test]
fn a_stored_condition_says_which_value_of_a_list_is_meant() {
    let e = env();
    let st = e.cat.state();
    let check = |text: &str| -> Result<(), query::QueryError> {
        let q = parse_condition("T", text)?;
        let params = Params::new();
        query::resolve::Resolver::new(&st, &query::OpenHost, &params, 0).resolve(&q).map(|_| ())
    };
    check("A < B").unwrap();
    check("ANY L = ANY M").unwrap();
    let err = check("L = ANY M").unwrap_err();
    assert_eq!(err.code, "query.syntax");
    assert!(err.message.contains("ANY") || err.suggestions.iter().any(|s| s.contains("ANY")), "{}", err);
    let err = check("ANY L = M").unwrap_err();
    assert_eq!(err.code, "query.syntax");
    assert!(err.suggestions.iter().any(|s| s.contains("ANY")), "{:?}", err.suggestions);
    // the same sentence as a typed one is MV's ANY
    assert_eq!(rows(&e, "L = M"), rows(&e, "ANY L = ANY M"));
    // a stored condition's tree keeps the rule
    let q = parse_condition("T", "ANY L = ANY M").unwrap();
    let j = q.to_json();
    assert!(j.to_text().contains("quant_right"), "{}", j.to_text());
    let back = query::Query::from_json(&j).unwrap();
    assert_eq!(back.to_json().to_text(), j.to_text());
}

fn tree_rows(e: &Env, cond: &str) -> Vec<String> {
    let st = e.cat.state();
    let j = json::parse(&format!(r#"{{"verb":"list","file":"T","where":{}}}"#, cond)).unwrap();
    let snap = e.db.store().snapshot().unwrap();
    let o = e.eng.run(&snap.as_ref(), &st, &query::OpenHost, "tester", Input::Tree(&j), &Params::new(), &mut query::RunCtx::default()).unwrap_or_else(|er| panic!("{}: {}", cond, er));
    let mut v = ids(&o.result);
    v.sort();
    v
}

#[test]
fn a_tree_not_equal_gives_the_rows_of_the_sentence_for_single_valued_fields() {
    let e = env();
    // D1: an empty side is not equal to a filled one, in the tree as in the sentence (t4: A empty, B 3; t6: B empty, A 7)
    let sentence = rows(&e, "A <> B");
    assert_eq!(sentence, ["t1", "t3", "t4", "t6"]);
    assert_eq!(tree_rows(&e, r#"{"field":"A","op":"<>","field_right":"B"}"#), sentence);
    assert_eq!(tree_rows(&e, r#"{"test":{"quant":"any","expr":{"path":["A"]},"op":"<>","field_right":"B"}}"#), sentence);
    assert_eq!(tree_rows(&e, r#"{"field":"A","op":"=","field_right":"B"}"#), rows(&e, "A = B"));
    assert_eq!(tree_rows(&e, r#"{"field":"P","op":"<>","field_right":"Q"}"#), rows(&e, "P <> Q"));
}

#[test]
fn two_lists_with_no_values_are_not_equal_but_two_empty_single_fields_are() {
    let e = env();
    // t4 and t5 have no values in L and M: ANY over no values is false, EVERY too, NO over none is true
    assert!(!rows(&e, "ANY L = ANY M").contains(&"t5".to_string()));
    assert!(!rows(&e, "EVERY L = ANY M").contains(&"t5".to_string()));
    assert!(rows(&e, "NO L = ANY M").contains(&"t5".to_string()));
    assert!(rows(&e, "A = B").contains(&"t5".to_string()), "two empty single-valued fields are equal");
}

#[test]
fn a_tree_with_no_quant_on_a_list_is_refused_in_a_stored_condition_naming_any() {
    let e = env();
    let st = e.cat.state();
    let check = |cond: &str| -> Result<(), query::QueryError> {
        let c = query::ast::cond_from(&json::parse(cond).unwrap())?;
        let q = query::Query { file: "T".into(), select: Some(c), explicit_lists: true, ..Default::default() };
        let params = Params::new();
        query::resolve::Resolver::new(&st, &query::OpenHost, &params, 0).resolve(&q).map(|_| ())
    };
    for bad in [
        r#"{"field":"L","op":"=","field_right":"M"}"#,
        r#"{"field":"L","op":"=","value":{"number":"1"}}"#,
        r#"{"field":"A","op":"=","field_right":"M"}"#,
        r#"{"field":"L","op":"=","field_right":"M","quant":"any"}"#,
    ] {
        let err = check(bad).unwrap_err();
        assert_eq!(err.code, "query.syntax", "{}: {}", bad, err);
        assert!(err.suggestions.iter().any(|s| s.contains("ANY")), "{}: {:?}", bad, err.suggestions);
    }
    check(r#"{"field":"L","op":"=","field_right":"M","quant":"any","quant_right":"any"}"#).unwrap();
    check(r#"{"field":"A","op":"=","field_right":"B"}"#).unwrap();
    check(r#"{"field":"L","op":"=","value":{"number":"1"},"quant":"every"}"#).unwrap();
    // a tree run as a typed query (not stored) still reads a bare list as ANY
    assert_eq!(tree_rows(&e, r#"{"field":"L","op":"=","field_right":"M"}"#), tree_rows(&e, r#"{"field":"L","op":"=","field_right":"M","quant":"any","quant_right":"any"}"#));
}
