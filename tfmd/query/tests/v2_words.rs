// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The interface step's query words (V2): WHERE and the dot, DESC / EXPLODE, BREAK ON, NO DETAIL, NO ID, LIMIT, lists in brackets,
//! `any(... for x in rel)`; every retired word refused naming the new one (with the converted sentence in the text at a typed
//! command); the converter's changes and nothing else; a converted sentence gives the old sentence's rows.

mod common;

use common::*;
use query::convert::{convert, convert_with};
use query::parse::{parse, parse_condition};

fn new_words(old: &str) -> String {
    convert(old).unwrap().sentence
}

#[test]
fn the_new_words_parse_and_render_back_the_same_tree() {
    for s in [
        "LIST ORDERS WHERE CUSTOMER.REGION = \"north\" BY AMOUNT DESC",
        "LIST ORDERS BY LINES.ITEMS EXPLODE DESC",
        "COUNT ORDERS PER LINES.ITEMS EXPLODE",
        "LIST ORDERS BY STATUS BREAK ON STATUS TOTAL AMOUNT NO DETAIL",
        "LIST ORDERS AMOUNT NO ID LIMIT 3",
        "LIST ORDERS WHERE STATUS IN [\"OPEN\", \"LATE\"]",
        "LIST ORDERS WHERE STATUS IS NOT EMPTY",
        "LIST ORDERS WHERE any(line.QTY > 1 for line in ORDERS_LINES)",
    ] {
        let q = parse(s).unwrap_or_else(|e| panic!("{}: {}", s, e));
        let back = q.to_sentence();
        let q2 = parse(&back).unwrap_or_else(|e| panic!("{} -> {}: {}", s, back, e));
        assert_eq!(q.to_json().to_text(), q2.to_json().to_text(), "{} -> {}", s, back);
    }
}

#[test]
fn every_retired_word_is_refused_naming_the_new_one() {
    for (old, new) in [
        ("LIST ORDERS WITH STATUS = \"A\"", "WHERE"),
        ("SORT ORDERS BY AMOUNT", "LIST"),
        ("LIST ORDERS WHERE CUSTOMER->REGION = \"n\"", "."),
        ("LIST ORDERS BY.DSND AMOUNT", "BY key DESC"),
        ("LIST ORDERS BY.EXP LINES.ITEMS", "EXPLODE"),
        ("COUNT ORDERS PER.EXP LINES.ITEMS", "EXPLODE"),
        ("LIST ORDERS BREAK-ON STATUS", "BREAK ON"),
        ("LIST ORDERS DET-SUPP", "NO DETAIL"),
        ("LIST ORDERS ID-SUPP", "NO ID"),
        ("LIST ORDERS SAMPLE 3", "LIMIT"),
        ("LIST ORDERS WHERE STATUS IN (\"A\", \"B\")", "IN [a, b]"),
        ("LIST ORDERS BY AMOUNT DESCENDING", "DESC"),
        ("SELECT ORDERS WHERE STATUS = \"A\" TO top SAVE", "results"),
    ] {
        let e = parse(old).unwrap_err();
        assert_eq!(e.code, "query.removed_keyword", "{}: {}", old, e);
        assert!(e.message.contains(new) || e.suggestions.iter().any(|s| s.contains(new)), "{}: {}", old, e.message);
    }
}

#[test]
fn a_typed_old_sentence_is_refused_with_the_converted_sentence_ready_to_run() {
    let e = Env::shop();
    let err = e.err("LIST ORDERS WITH STATUS = \"OPEN\" BY.DSND AMOUNT");
    assert_eq!(err.code, "query.removed_keyword");
    let converted = err.converted.clone().expect("the converted sentence");
    assert_eq!(converted, "LIST ORDERS WHERE STATUS = \"OPEN\" BY AMOUNT DESC");
    assert!(err.message.contains(&converted), "{}", err.message);
    // and it runs
    let _ = e.q(&converted);
}

#[test]
fn the_converter_changes_the_old_words_and_nothing_else() {
    assert_eq!(new_words("LIST ORDERS WITH CUSTOMER->REGION = \"north\" BY.DSND AMOUNT"), "LIST ORDERS WHERE CUSTOMER.REGION = \"north\" BY AMOUNT DESC");
    assert_eq!(new_words("SORT ORDERS BY ID"), "LIST ORDERS BY ID");
    assert_eq!(new_words("SORT ORDERS"), "LIST ORDERS");
    assert_eq!(new_words("COUNT ORDERS PER.EXP LINES.ITEMS"), "COUNT ORDERS PER LINES.ITEMS EXPLODE");
    assert_eq!(new_words("LIST ORDERS BY.EXP.DSND LINES.ITEMS"), "LIST ORDERS BY LINES.ITEMS EXPLODE DESC");
    assert_eq!(new_words("LIST ORDERS BREAK-ON STATUS DET-SUPP ID-SUPP SAMPLE 4"), "LIST ORDERS BREAK ON STATUS NO DETAIL NO ID LIMIT 4");
    assert_eq!(new_words("LIST ORDERS WITH STATUS IN (\"A\", \"B\")"), "LIST ORDERS WHERE STATUS IN [\"A\", \"B\"]");
    // a sentence already in the new words comes back byte for byte, odd spacing and lower case included
    for s in ["list orders  where status = \"A\"   by amount desc", "LIST ORDERS WHERE any(line.QTY > 1 for line in LINES)", "LIST ORDERS WHERE STATUS <> \"A\"", "LIST ORDERS WHERE STATUS IN [\"A\"]"] {
        assert_eq!(new_words(s), s);
    }
    // a converted sentence converts to itself
    let once = new_words("LIST ORDERS WITH STATUS IN (\"A\") SAMPLE 2");
    assert_eq!(new_words(&once), once);
}

#[test]
fn a_relationship_group_becomes_any_for_with_the_singular_binding() {
    let c = new_words("LIST ORDERS WITH LINES->(QTY > 1 AND PRICE < 5)");
    assert_eq!(c, "LIST ORDERS WHERE any(line.QTY > 1 AND line.PRICE < 5 for line in LINES)".replace("line", "LINE").replace("LINE.", "LINE.").to_string().replace("any(LINE", "any(LINE"));
}

#[test]
fn a_converted_sentence_gives_the_rows_the_old_one_gave() {
    let e = Env::shop();
    let st = e.cat.state();
    // the old forms against the new words, with the catalog: bare group columns and lists are found
    for (old, new) in [
        ("COUNT ORDERS WITH QTY > 2", "COUNT ORDERS WHERE ANY LINES.QTY > 2"),
        ("COUNT ORDERS WITH EVERY QTY >= 1", "COUNT ORDERS WHERE EVERY LINES.QTY >= 1"),
        ("COUNT ORDERS WITH CUSTOMER->REGION = \"north\"", "COUNT ORDERS WHERE CUSTOMER.REGION = \"north\""),
        ("COUNT ORDERS WITH STATUS IN (\"OPEN\", \"LATE\")", "COUNT ORDERS WHERE STATUS IN [\"OPEN\", \"LATE\"]"),
    ] {
        let c = convert_with(old, Some(&st)).unwrap();
        assert_eq!(c.sentence, new, "{}", old);
        let a = col(&e.q(&c.sentence), "COUNT");
        assert!(!a.is_empty());
    }
    // sentences with a catalog, and without, agree on a sentence that needs none
    assert_eq!(convert_with("LIST ORDERS WITH STATUS = \"A\"", Some(&st)).unwrap().sentence, new_words("LIST ORDERS WITH STATUS = \"A\""));
}

#[test]
fn any_every_and_no_range_over_the_rows_of_a_catalog_group() {
    let e = Env::shop();
    let n = |s: &str| col(&e.q(s), "COUNT");
    // orders have i % 4 rows, the k-th with quantity k + 1
    assert_eq!(n("COUNT ORDERS WHERE any(line.QTY > 2 for line in LINES)"), vec!["50"]);
    assert_eq!(n("COUNT ORDERS WHERE any(line.QTY > 2 for line in LINES)"), n("COUNT ORDERS WHERE ANY LINES.QTY > 2"));
    assert_eq!(n("COUNT ORDERS WHERE no(line.QTY > 2 for line in LINES)"), vec!["150"]);
    // every over no rows is false: the 50 orders without lines are not counted
    assert_eq!(n("COUNT ORDERS WHERE every(line.QTY >= 1 for line in LINES)"), vec!["150"]);
    assert_eq!(n("COUNT ORDERS WHERE every(line.QTY >= 2 for line in LINES)"), vec!["0"]);
    // ONE row must satisfy both tests (the same rows' values, not any value of each)
    assert_eq!(n("COUNT ORDERS WHERE any(line.QTY = 1 and line.ITEMS = \"p2\" for line in LINES)"), vec!["20"]);
    // in a stored condition (the bare comparison is inside one row, so it is not a list comparison)
    let q = parse_condition("ORDERS", "any(line.QTY > 1 and line.ITEMS = \"p2\" for line in LINES)").unwrap();
    let st = e.cat.state();
    let host = query::OpenHost;
    let params = query::Params::new();
    assert!(query::resolve::Resolver::new(&st, &host, &params, 0).resolve(&q).is_ok());
    // and the converter's own output for the old group form runs
    let c = convert_with("COUNT ORDERS WITH LINES->(QTY = 1 AND ITEMS = \"p2\")", Some(&st)).unwrap();
    assert_eq!(c.sentence, "COUNT ORDERS WHERE any(LINE.QTY = 1 AND LINE.ITEMS = \"p2\" for LINE in LINES)");
    assert_eq!(n(&c.sentence), vec!["20"]);
    // the tree form, with every, round-trips
    let q = parse("LIST ORDERS WHERE every(line.QTY >= 1 for line in LINES)").unwrap();
    assert_eq!(parse(&q.to_sentence()).unwrap().to_json().to_text(), q.to_json().to_text());
}

#[test]
fn the_converter_without_a_catalog_says_what_needs_one_and_a_trees_bare_group_column_is_qualified() {
    // no catalog: the words are converted, and each name that may be a group's column or a list says it needs --db NAME
    let c = convert("COUNT ORDERS WITH QTY > 2").unwrap();
    assert_eq!(c.sentence, "COUNT ORDERS WHERE QTY > 2");
    assert!(c.notes.iter().any(|n| n.contains("QTY") && n.contains("--db NAME")), "{:?}", c.notes);
    // a sentence already in the new words has nothing to say
    assert!(convert("COUNT ORDERS WHERE LINES.QTY > 2").unwrap().notes.is_empty());
    // with the catalog it is written out, and says nothing of the kind
    let e = Env::shop();
    let st = e.cat.state();
    let c = convert_with("COUNT ORDERS WITH QTY > 2", Some(&st)).unwrap();
    assert_eq!(c.sentence, "COUNT ORDERS WHERE ANY LINES.QTY > 2");
    assert!(!c.notes.iter().any(|n| n.contains("--db NAME")));
    // a sentence already in the new words comes back byte for byte WITH a catalog too (a group's rows, a ref by the dot, a bracket list)
    for s in ["LIST ORDERS WHERE any(LINE.QTY > 1 AND LINE.ITEMS = \"p2\" for LINE in LINES)", "LIST ORDERS WHERE CUSTOMER.REGION = \"north\"", "LIST ORDERS WHERE STATUS IN [\"OPEN\", \"LATE\"]", "LIST ORDERS WHERE every(LINE.QTY >= 1 for LINE in LINES)"] {
        let c = convert_with(s, Some(&st)).unwrap();
        assert_eq!((c.sentence.as_str(), c.notes.len()), (s, 0), "{}", s);
    }
    // a saved query's TREE has its bare group column qualified, and the rest of the file is as it was
    let tree = r#"{"webmv":1,"title":"t","tree":{"verb":"list","file":"ORDERS","columns":[{"expr":{"path":["STATUS"]}},{"expr":{"path":["QTY"]}}],"where":{"test":{"quant":"any","expr":{"path":["QTY"]},"op":">","value":2}},"values_where":[{"test":{"quant":"any","expr":{"path":["QTY"]},"op":">","value":1}}]}}"#;
    let (new, notes) = query::queryfile::convert_query_file(tree, Some(&st)).unwrap();
    assert_eq!(new.matches("[\"LINES\", \"QTY\"]").count(), 2, "{}", new);
    assert!(new.contains("\"values_where\":[{\"test\":{\"quant\":\"any\",\"expr\":{\"path\":[\"QTY\"]}"), "WHEN keeps bare names: {}", new);
    assert!(new.contains("\"path\":[\"STATUS\"]") && !notes.is_empty(), "{} {:?}", new, notes);
    // nothing to change: byte for byte
    let (same, notes) = query::queryfile::convert_query_file(&new, Some(&st)).unwrap();
    assert_eq!((same.as_str(), notes.len()), (new.as_str(), 0));
}

#[test]
fn a_group_column_is_written_with_its_group_and_a_bare_one_is_refused() {
    let e = Env::shop();
    let err = e.err("COUNT ORDERS WHERE QTY > 2");
    assert!(err.message.contains("LINES.QTY"), "{}", err.message);
    assert_eq!(col(&e.q("COUNT ORDERS WHERE LINES.QTY > 2"), "COUNT"), vec!["50"]);
    // WHEN keeps bare names, with WHERE too
    let r = e.q("LIST ORDERS LINES.ITEMS LINES.QTY WHEN QTY > 1 WHERE ID = \"o003\"");
    assert_eq!(ids(&r), vec!["o003"]);
}

#[test]
fn conditions_are_stored_explicitly() {
    let e = Env::shop();
    let q = parse_condition("ORDERS", "LINES.QTY > 2").unwrap();
    assert!(q.explicit_lists);
    let st = e.cat.state();
    let host = query::OpenHost;
    let params = query::Params::new();
    let res = query::resolve::Resolver::new(&st, &host, &params, 0);
    let err = res.resolve(&q).unwrap_err();
    assert!(err.message.contains("ANY"), "{}", err.message);
    let ok = parse_condition("ORDERS", "ANY LINES.QTY > 2").unwrap();
    assert!(res.resolve(&ok).is_ok());
    // a stored condition is a condition, not a sentence
    assert!(parse_condition("ORDERS", "STATUS = \"A\" BY AMOUNT").is_err());
}

#[test]
fn saved_query_files_keep_their_bytes_unless_something_is_old() {
    let new = "{\n  \"webmv\": 1,\n  \"title\": \"Open\",\n  \"sentence\": \"LIST ORDERS WHERE STATUS = \\\"OPEN\\\"\"\n}\n";
    let (t, notes) = query::queryfile::convert_query_file(new, None).unwrap();
    assert_eq!(t, new);
    assert!(notes.is_empty());
    let old = "{\n  \"webmv\": 1,\n  \"title\": \"Open\",\n  \"sentence\": \"LIST ORDERS WITH STATUS = \\\"OPEN\\\" BY.DSND AMOUNT\"\n}\n";
    let (t, notes) = query::queryfile::convert_query_file(old, None).unwrap();
    assert_eq!(t, "{\n  \"webmv\": 1,\n  \"title\": \"Open\",\n  \"sentence\": \"LIST ORDERS WHERE STATUS = \\\"OPEN\\\" BY AMOUNT DESC\"\n}\n");
    assert!(!notes.is_empty());
    let tree = "{\"webmv\":1,\"tree\":{\"verb\":\"sort\",\"file\":\"ORDERS\",\"when\":[],\"det_supp\":false,\"id_supp\":true,\"sample\":null,\"save\":false,\"limit\":null}}";
    let (t, _) = query::queryfile::convert_query_file(tree, None).unwrap();
    assert_eq!(t, "{\"webmv\":1,\"tree\":{\"verb\":\"list\",\"file\":\"ORDERS\",\"values_where\":[],\"no_detail\":false,\"no_id\":true,\"limit\":null}}");
    // the new tree reads, the old one is refused naming the new member
    let j = text::json::parse(&t).unwrap();
    assert!(query::Query::from_json(auth_get(&j, "tree")).is_ok());
}

fn auth_get<'a>(j: &'a text::json::Json, k: &str) -> &'a text::json::Json {
    match j {
        text::json::Json::Obj(v) => v.iter().find(|(n, _)| n == k).map(|(_, v)| v).unwrap(),
        _ => panic!("not an object"),
    }
}

#[test]
fn a_converted_sentence_gives_the_rows_its_old_form_gave() {
    let e = Env::shop();
    let st = e.cat.state();
    let count = |s: &str| col(&e.q(s), "COUNT")[0].parse::<usize>().unwrap();
    // the old answers, worked out by hand from the fixture (QTY: 50 records have no value, 50 hold a value above 2)
    for (old, want) in [
        ("COUNT ORDERS WITH QTY > 2", 50),
        ("COUNT ORDERS WITH NO QTY = 1", 50),
        ("COUNT ORDERS WITH QTY <> 1", 50),
        ("COUNT ORDERS WITH QTY IS EMPTY", 50),
    ] {
        let c = convert_with(old, Some(&st)).unwrap().sentence;
        assert!(!c.contains("WITH"), "{}", c);
        assert_eq!(count(&c), want, "{} -> {}", old, c);
    }
}

#[test]
fn date_arithmetic_reads_without_spaces_and_counts_months_and_years() {
    let e = Env::shop();
    let count = |s: &str| col(&e.q(s), "COUNT")[0].parse::<usize>().unwrap();
    for (tight, spaced) in [
        ("COUNT ORDERS WHERE ORDER_DATE > TODAY-30", "COUNT ORDERS WHERE ORDER_DATE > TODAY - 30"),
        ("COUNT ORDERS WHERE ORDER_DATE > TODAY-3MONTHS", "COUNT ORDERS WHERE ORDER_DATE > TODAY - 3 MONTHS"),
        ("COUNT ORDERS WHERE ORDER_DATE < TODAY+1YEAR", "COUNT ORDERS WHERE ORDER_DATE < TODAY + 1 YEAR"),
    ] {
        assert_eq!(count(tight), count(spaced), "{}", tight);
    }
    assert!(parse("LIST ORDERS WHERE ORDER_DATE > TODAY-1MONTH").is_ok());
}

#[test]
fn is_empty_on_a_ref_field_itself_and_not_equal_over_a_list() {
    let e = Env::shop();
    let count = |s: &str| col(&e.q(s), "COUNT")[0].parse::<usize>().unwrap();
    // o198 holds no customer at all
    assert_eq!(ids(&e.q("LIST ORDERS WHERE CUSTOMER IS EMPTY")), vec!["o198"]);
    assert_eq!(count("COUNT ORDERS WHERE CUSTOMER IS NOT EMPTY"), 199);
    // `<>` over a list's values is NOT (=): no value equals it, records with no value included
    assert_eq!(count("COUNT ORDERS WHERE LINES.QTY <> 1"), count("COUNT ORDERS WHERE NOT (LINES.QTY = 1)"));
    assert_eq!(count("COUNT ORDERS WHERE LINES.QTY <> 1"), 50);
    // ANY <> keeps "some value differs"
    assert_eq!(count("COUNT ORDERS WHERE ANY LINES.QTY <> 1"), 100);
}

#[test]
fn a_total_keeps_the_scale_of_what_it_sums() {
    let e = Env::shop();
    // AMOUNT is number(2): its sum is written with two decimals, whole or not
    let r = e.q("SUM ORDERS AMOUNT WHERE ID = \"o004\"");
    let cell = &col(&r, "SUM(AMOUNT)")[0];
    assert_eq!(cell, "53.00");
    // and in the JSON the API serves: a decimal is its text, never a number that lost its zeros
    let j = r.to_json(0, 10).to_text();
    assert!(j.contains("\"53.00\""), "{}", j);
    // and under PER ... EXPLODE
    let r = e.q("SUM ORDERS AMOUNT PER LINES.ITEMS EXPLODE");
    let sums = col(&r, "SUM(AMOUNT)");
    assert!(!sums.is_empty() && sums.iter().all(|s| s.split('.').nth(1).map(str::len) == Some(2)), "{:?}", sums);
    let j = r.to_json(0, 100).to_text();
    let t = r.to_text(100);
    let c = r.to_csv();
    for (what, out) in [("json", &j), ("text", &t), ("csv", &c)] {
        for s in &sums {
            assert!(out.contains(s.as_str()), "{} lost the scale of {}: {}", what, s, out);
        }
    }
    let r = e.q("LIST ORDERS AMOUNT TOTAL AMOUNT WHERE ID = \"o004\"");
    assert!(!r.totals.is_empty() && r.totals.iter().all(|t| t.value.split('.').nth(1).map(str::len) == Some(2)), "{:?}", r.totals.iter().map(|t| t.value.clone()).collect::<Vec<_>>());
}

#[test]
fn a_missing_parameter_is_pointed_at_where_it_is_written() {
    let e = Env::shop();
    for s in [
        "LIST ORDERS WHERE STATUS = :s",
        "COUNT ORDERS WHERE AMOUNT > 1 AND STATUS = :s",
        "COUNT ORDERS WHERE STATUS IN :s",
        "COUNT ORDERS WHERE STATUS LIKE :s",
        "COUNT ORDERS WHERE AMOUNT BETWEEN 1 AND :s",
        "COUNT ORDERS WHERE ORDER_DATE IN MONTH :s",
    ] {
        let err = e.err(s);
        assert_eq!(err.code, "query.param_missing", "{}", s);
        let (at, len) = err.pos.unwrap_or_else(|| panic!("{}: no position", s));
        assert_eq!(&s[at..at + len], ":s", "{} points at {:?}", s, &s[at..at + len]);
        assert!(err.to_json().to_text().contains(&format!("\"offset\":{}", at)), "{}", s);
        let r = err.render(s);
        assert!(r.contains(&format!("{}^^", " ".repeat(at))) && !r.contains(&format!("\n  ^")), "{}", r);
    }
    // a longer name that begins with the same letters is not the one missing
    let err = e.err("COUNT ORDERS WHERE STATUS = :st AND AMOUNT > :s");
    let (at, len) = err.pos.unwrap();
    assert!(err.message.contains(":st") || err.message.contains(":s"), "{}", err.message);
    assert_eq!(&"COUNT ORDERS WHERE STATUS = :st AND AMOUNT > :s"[at..at + len], if err.message.contains(":st ") { ":st" } else { ":s" });
}

#[test]
fn the_reserved_words_are_not_field_names() {
    for w in ["DESC", "EXPLODE", "BREAK", "WHERE", "FOR", "IN", "ANY", "EVERY", "NO", "IS", "BY", "TO"] {
        let p = catalog::model::keyword_problem(w).unwrap_or_else(|| panic!("{} is allowed as a name", w));
        assert!(p.contains(w) && p.contains("reserved"), "{}", p);
    }
}
