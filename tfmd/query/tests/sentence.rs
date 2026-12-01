// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The canonical sentence of a tree (`render.rs`): for a corpus of sentences, the tree they parse
//! into is written back as a sentence that parses to the SAME tree, and writing that sentence's
//! tree again gives the same sentence (a fixed point).  Trees that have no such sentence are
//! refused with the reason.

use query::ast::Query;
use query::parse::parse;
use query::render::sentence_of_tree;
use text::json::{self, Json};

/// Every feature of the grammar, at least once, and the shapes the report builder makes.
const CORPUS: &[&str] = &[
    "LIST ORDERS",
    "LIST ORDERS ORDER_DATE CUSTOMER.NAME AMOUNT WHERE CUSTOMER.STATE = :state AND AMOUNT > 100 BY AMOUNT DESC",
    "LIST CUSTOMERS NAME SUM(ORDERS_PLACED.AMOUNT) WHERE SUM(ORDERS_PLACED.AMOUNT) > 10000",
    "SUM ORDERS AMOUNT PER CUSTOMER.REGION",
    "COUNT ORDERS WHERE NO LINES",
    "SELECT ORDERS WHERE STATUS = \"OPEN\" TO open.orders",
    "SELECT ORDERS WHERE STATUS = \"OPEN\" TO open.orders",
    "LIST ORDERS USING open.orders",
    "COUNT DISTINCT ORDERS CUSTOMER",
    "AVERAGE ORDERS AMOUNT PER MONTH(ORDER_DATE)",
    "MIN ORDERS AMOUNT",
    "MAX ORDERS AMOUNT PER LINES.ITEMS EXPLODE",
    "LIST ORDERS AMOUNT WHERE ORDER_DATE BETWEEN \"2026-01-01\" AND \"2026-03-31\" AND STATUS IN [\"OPEN\", \"CLOSED\"]",
    "LIST ORDERS WHERE any(X.NAME LIKE \"A%\" AND X.STATE = \"CA\" for X in CUSTOMER)",
    "LIST CUSTOMERS WHERE any(X.AMOUNT > 100 AND X.STATUS = \"OPEN\" for X in ORDERS_PLACED)",
    "LIST ORDERS WHERE NOTE MATCHES REGEX \"^R\" OR STATUS IS EMPTY",
    "LIST ORDERS ORDER_DATE WHERE ORDER_DATE >= TODAY - 30",
    "LIST ORDERS ORDER_DATE WHERE ORDER_DATE <= TODAY + 7",
    "LIST ORDERS WHERE ORDER_DATE < TODAY",
    "LIST ORDERS WHERE UPDATED > NOW",
    "LIST ORDERS WHERE NOT (STATUS = \"OPEN\")",
    "LIST ORDERS WHERE NOT (STATUS = \"OPEN\" OR STATUS = \"HOLD\")",
    "LIST ORDERS WHERE EVERY LINES.QTY > 1 BY STATUS BY AMOUNT DESC",
    "LIST ORDERS WHERE NO LINES.QTY > 100",
    "LIST ORDERS TOTAL AMOUNT BREAK ON STATUS NO DETAIL LIMIT 5 LIMIT 3 HEADING \"Orders\" FOOTING \"end\"",
    "LIST ORDERS NO ID AMOUNT AS Total",
    "LIST ORDERS ID \"o001\" \"o002\" AMOUNT",
    "LIST ORDERS \"o001\" AMOUNT",
    "LIST ORDERS BY LINES.ITEMS EXPLODE BY LINES.ITEMS EXPLODE DESC LINES.ITEMS LINES.QTY",
    "LIST ORDERS WHERE AMOUNT = -5.5",
    "LIST ORDERS WHERE AMOUNT = 12",
    "LIST ORDERS WHEN QTY > 1",
    "LIST ORDERS WHERE LINES.QTY > 1 WHEN QTY < 5 WHEN STATUS = \"A\"",
    "LIST ORDERS WHERE STATUS = \"O'Brien\"",
    "LIST ORDERS WHERE STATUS = \"say \"\"hi\"\"\"",
    "LIST ORDERS WHERE AMOUNT IS NOT EMPTY AND CUSTOMER IS EMPTY",
    "LIST ORDERS WHERE AMOUNT IS INVALID",
    "LIST ORDERS WHERE STATUS IN :states",
    "LIST ORDERS WHERE STATUS IN [:a, :b]",
    "COUNT ORDERS PER LINES.ITEMS EXPLODE",
    "LIST F1 F2.2 F3.1.2 WHERE F2 > 5",
    "LIST ORDERS WHERE PAID = TRUE AND SHIPPED = FALSE",
    "LIST ORDERS WHERE NOTE",
    "LIST ORDERS WHERE (A = \"1\" OR B = \"2\") AND C = \"3\"",
    "LIST ORDERS WHERE A = \"1\" AND (B = \"2\" OR C = \"3\") AND D <> \"4\"",
    "LIST ORDERS WHERE (A = \"1\" AND B = \"2\") OR (C = \"3\" AND D = \"4\")",
    "LIST ORDERS TOTAL AVERAGE MIN MAX PERCENT AMOUNT",
    "LIST ORDERS PERCENT AMOUNT TOTAL LINES.QTY",
    "LIST ORDERS QUARTER(ORDER_DATE) YEAR(ORDER_DATE) WEEK(ORDER_DATE) DAY(ORDER_DATE) BY MONTH(ORDER_DATE)",
    "LIST ORDERS WHERE ID = \"o1\"",
    "LIST ORDERS WHERE ID IN [\"o1\", \"o2\"]",
    "LIST ORDERS WHERE NOT NOT STATUS = \"A\"",
    "LIST ORDERS WHERE NO NOTE IS EMPTY",
    "LIST ORDERS WHERE any(ITEM.QTY > 1 AND ITEM.PRICE < 5 for ITEM in LINES.ITEMS) AND STATUS = \"OPEN\"",
    "LIST ORDERS WHERE any(ITEM.QTY > 1 OR ITEM.PRICE < 5 for ITEM in LINES.ITEMS)",
    "LIST ORDERS WHERE any(X.NAME = \"X\" for X in CUSTOMER.REGION)",
    "LIST ORDERS WHERE NAME LIKE \"%x%\" HEADING \"it's\"",
    "SELECT ORDERS BY STATUS",
    "LIST ORDERS PER STATUS PER LINES.ITEMS EXPLODE",
    "LIST ORDERS BREAK ON STATUS BREAK ON CUSTOMER",
];

fn tree_of(sentence: &str) -> Json {
    parse(sentence).unwrap_or_else(|e| panic!("{:?} should parse: {}", sentence, e)).to_json()
}

#[test]
fn every_sentence_of_the_corpus_is_written_back_as_one_that_reads_as_the_same_tree() {
    let mut n = 0;
    for s in CORPUS {
        let tree = tree_of(s);
        let sentence = sentence_of_tree(&tree).unwrap_or_else(|e| panic!("{:?}: no sentence: {}", s, e));
        assert_eq!(parse(&sentence).unwrap_or_else(|e| panic!("{:?} -> {:?} does not parse: {}", s, sentence, e)).to_json().to_text(), tree.to_text(), "{:?} -> {:?}", s, sentence);
        // a fixed point: the canonical sentence's own canonical sentence is itself
        assert_eq!(sentence_of_tree(&tree_of(&sentence)).unwrap(), sentence, "{:?}", s);
        n += 1;
    }
    assert!(n >= 50, "the corpus shrank to {}", n);
}

#[test]
fn the_canonical_sentence_is_the_readable_one() {
    let t = |s: &str| sentence_of_tree(&tree_of(s)).unwrap();
    assert_eq!(t("list orders WHERE status = 'open'"), "LIST orders WHERE status = \"open\"");
    assert_eq!(t("LIST ORDERS WHERE AMOUNT IS NOT EMPTY"), "LIST ORDERS WHERE AMOUNT IS NOT EMPTY");
    assert_eq!(t("LIST ORDERS WHERE A = \"1\" WHERE B = \"2\""), "LIST ORDERS WHERE A = \"1\" AND B = \"2\"");
    assert_eq!(t("LIST ORDERS BY AMOUNT TOTAL AMOUNT"), "LIST ORDERS TOTAL AMOUNT BY AMOUNT");
    assert_eq!(t("LIST ORDERS WHERE D >= TODAY -30"),"LIST ORDERS WHERE D >= TODAY - 30");
    assert_eq!(t("LIST ORDERS WHERE S IN [:a]"), "LIST ORDERS WHERE S IN :a");
    assert_eq!(t("COUNT DISTINCT ORDERS CUSTOMER"), "COUNT DISTINCT ORDERS CUSTOMER");
}

#[test]
fn a_tree_written_by_hand_gets_its_sentence_too() {
    let tree = json::parse(
        r#"{"verb":"list","file":"ORDERS","columns":[{"expr":{"path":["STATUS"]}},{"expr":{"path":["CUSTOMER","NAME"]},"as":"Who"}],
            "where":{"and":[{"test":{"quant":"any","expr":{"path":["STATUS"]},"op":"=","value":{"string":"open"}}},
                            {"test":{"expr":{"path":["AMOUNT"]},"op":"between","values":[{"number":"1"},{"number":"9"}]}}]},
            "sort":[{"expr":{"path":["AMOUNT"]},"desc":true}]}"#,
    )
    .unwrap();
    assert_eq!(sentence_of_tree(&tree).unwrap(), "LIST ORDERS STATUS CUSTOMER.NAME AS Who WHERE STATUS = \"open\" AND AMOUNT BETWEEN 1 AND 9 BY AMOUNT DESC");
}

#[test]
fn a_tree_with_no_faithful_sentence_is_refused_and_says_why() {
    // not a query at all
    let e = sentence_of_tree(&json::parse(r#"{"verb":"frobnicate","file":"X"}"#).unwrap()).unwrap_err();
    assert_eq!(e.code, "query.tree");
    // a field named like a keyword: the sentence would read as something else
    let by = json::parse(r#"{"verb":"list","file":"ORDERS","columns":[{"expr":{"path":["BY"]}}]}"#).unwrap();
    assert_eq!(sentence_of_tree(&by).unwrap_err().code, "query.not_expressible");
    // an empty equality value is written IS EMPTY in a sentence, never = ""
    let empty = json::parse(r#"{"verb":"list","file":"ORDERS","where":{"test":{"expr":{"path":["A"]},"op":"=","value":{"string":""}}}}"#).unwrap();
    assert_eq!(sentence_of_tree(&empty).unwrap_err().code, "query.not_expressible");
    // a single-item AND would read back as the item alone: a different tree
    let one = json::parse(r#"{"verb":"list","file":"ORDERS","where":{"and":[{"test":{"expr":{"path":["A"]},"op":"not_empty"}}]}}"#).unwrap();
    assert_eq!(sentence_of_tree(&one).unwrap_err().code, "query.not_expressible");
    // a number the lexer does not read as one
    let num = json::parse(r#"{"verb":"list","file":"ORDERS","where":{"test":{"expr":{"path":["A"]},"op":"=","value":{"number":"1e5"}}}}"#).unwrap();
    assert_eq!(sentence_of_tree(&num).unwrap_err().code, "query.not_expressible");
}

#[test]
fn the_sentence_never_changes_what_the_tree_means() {
    // a value that looks like markup or like another clause stays a quoted value
    let s = "LIST ORDERS WHERE NOTE = \"x\" AND NOTE = \"WHERE BY.DSND Z\"";
    let tree = tree_of(s);
    let out = sentence_of_tree(&tree).unwrap();
    assert_eq!(Query::from_json(&tree).unwrap().to_json().to_text(), parse(&out).unwrap().to_json().to_text());
    assert!(out.contains("\"WHERE BY.DSND Z\""), "{}", out);
}
