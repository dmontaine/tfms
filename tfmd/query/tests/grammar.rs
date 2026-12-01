// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The sentence grammar: every accepted form parses into the canonical tree and back, and every
//! loud error carries its code, position and suggestions.

use query::ast::*;
use query::parse::parse;
use query::Query;

fn ok(s: &str) -> Query {
    parse(s).unwrap_or_else(|e| panic!("{:?} should parse: {}", s, e))
}

fn bad(s: &str) -> query::QueryError {
    match parse(s) {
        Ok(q) => panic!("{:?} should not parse; got {:?}", s, q),
        Err(e) => e,
    }
}

#[test]
fn the_design_examples_parse_and_round_trip_through_the_tree() {
    let sentences = [
        "LIST ORDERS ORDER_DATE CUSTOMER.NAME AMOUNT WHERE CUSTOMER.STATE = :state AND AMOUNT > 100 BY AMOUNT DESC",
        "LIST CUSTOMERS NAME SUM(ORDERS_PLACED.AMOUNT) WHERE SUM(ORDERS_PLACED.AMOUNT) > 10000",
        "SUM ORDERS AMOUNT PER CUSTOMER.REGION",
        "COUNT ORDERS WHERE NO LINES",
        "SELECT ORDERS WHERE STATUS = \"OPEN\" TO open.orders",
        "LIST ORDERS USING open.orders",
        "COUNT DISTINCT ORDERS CUSTOMER",
        "AVERAGE ORDERS AMOUNT PER MONTH(ORDER_DATE)",
        "LIST ORDERS AMOUNT WHERE ORDER_DATE BETWEEN \"2026-01-01\" AND \"2026-03-31\" AND STATUS IN [\"OPEN\", \"CLOSED\"]",
        "LIST ORDERS WHERE any(X.NAME LIKE \"A%\" AND X.STATE = \"CA\" for X in CUSTOMER)",
        "LIST CUSTOMERS WHERE any(X.AMOUNT > 100 AND X.STATUS = \"OPEN\" for X in ORDERS_PLACED)",
        "LIST ORDERS WHERE NOTE MATCHES REGEX \"^R\" OR STATUS IS EMPTY",
        "LIST ORDERS ORDER_DATE WHERE ORDER_DATE >= TODAY - 30",
        "LIST ORDERS WHERE NOT (STATUS = \"OPEN\")",
        "LIST ORDERS WHERE EVERY LINES.QTY > 1 BY STATUS BY AMOUNT DESC",
        "LIST ORDERS TOTAL AMOUNT BREAK ON STATUS NO DETAIL LIMIT 5 LIMIT 3 HEADING \"Orders\" FOOTING \"end\"",
        "LIST ORDERS NO ID AMOUNT AS Total",
        "LIST ORDERS ID \"o001\" \"o002\" AMOUNT",
        "LIST ORDERS \"o001\" AMOUNT",
        "LIST ORDERS BY LINES.ITEMS EXPLODE LINES.ITEMS LINES.QTY",
        "LIST ORDERS WHERE AMOUNT = -5.5",
        "LIST ORDERS WHEN QTY > 1",
        "EXPLAIN LIST ORDERS WHERE STATUS = \"OPEN\"",
        "list orders WHERE status = 'O''Brien'",
        "LIST ORDERS WHERE AMOUNT IS NOT EMPTY AND CUSTOMER IS EMPTY",
        "LIST ORDERS WHERE STATUS IN :states",
        "COUNT ORDERS PER LINES.ITEMS EXPLODE",
        "LIST F1 F2.2 F3.1.2 WHERE F2 > 5",
    ];
    for s in sentences {
        let q = ok(s);
        let tree = q.to_json();
        let back = Query::from_json(&tree).unwrap_or_else(|e| panic!("{:?}: tree does not read back: {}", s, e));
        // Positions are not in the tree: compare through the tree itself.
        assert_eq!(tree.to_text(), back.to_json().to_text(), "{}", s);
    }
}

#[test]
fn the_parts_of_a_sentence() {
    let q = ok("LIST ORDERS ORDER_DATE CUSTOMER.NAME AS Cust WHERE AMOUNT > 100 AND STATUS = \"OPEN\" BY AMOUNT DESC");
    assert_eq!(q.verb(), Verb::List);
    assert_eq!(q.file, "ORDERS");
    assert_eq!(q.columns.len(), 2);
    assert_eq!(q.columns[1].as_name.as_deref(), Some("Cust"));
    assert!(matches!(&q.select, Some(Cond::And(v)) if v.len() == 2));
    assert!(q.sort[0].desc && !q.sort[0].explode);
    let q = ok("COUNT DISTINCT ORDERS CUSTOMER");
    assert_eq!(q.verb(), Verb::CountDistinct);
    let q = ok("SUM ORDERS AMOUNT PER CUSTOMER.REGION");
    assert!(matches!(&q.per[0].expr, Expr::Path(p) if p.steps.len() == 2));
    let q = ok("LIST ORDERS TOTAL AMOUNT");
    assert_eq!(q.columns[0].accum, vec![AggFn::Sum]);
    let q = ok("LIST ORDERS WHERE any(X.NAME = \"x\" for X in CUSTOMER)");
    assert!(matches!(&q.select, Some(Cond::Group(p, _)) if p.steps.len() == 1));
    // Quoted strings are values: a keyword in quotes is just text.
    let q = ok("LIST ORDERS WHERE STATUS = \"in\" OR STATUS = \"by\"");
    assert!(matches!(&q.select, Some(Cond::Or(v)) if v.len() == 2));
    // A quote doubled inside a string.
    let q = ok("LIST ORDERS WHERE NOTE = \"O\"\"Brien\"");
    assert!(matches!(&q.select, Some(Cond::Test(Test { op: Op::Eq(Operand::Str(s)), .. })) if s == "O\"Brien"));
    // Case does not matter for words.
    assert_eq!(ok("list Orders WHERE amount gt 5").to_json().to_text().to_uppercase(), ok("LIST ORDERS WHERE AMOUNT > 5").to_json().to_text().to_uppercase());
}

#[test]
fn mixing_and_with_or_is_an_error_with_a_position() {
    let s = "LIST ORDERS WHERE A = 1 AND B = 2 OR C = 3";
    let e = bad(s);
    assert_eq!(e.code, "query.mixed_and_or");
    let (at, len) = e.pos.unwrap();
    assert_eq!(&s[at..at + len], "OR");
    assert!(e.suggestions.iter().any(|x| x.contains("(a AND b) OR c")));
    // With parentheses it is fine, both ways.
    ok("LIST ORDERS WHERE (A = 1 AND B = 2) OR C = 3");
    ok("LIST ORDERS WHERE A = 1 AND (B = 2 OR C = 3)");
    // A second WHERE counts as AND, so mixing it with OR is the same error.
    assert_eq!(bad("LIST ORDERS WHERE A = 1 OR B = 2 AND C = 3").code, "query.mixed_and_or");
    // The error renders with a caret under the connector.
    let r = e.render(s);
    assert!(r.contains("^^") && r.contains("query.mixed_and_or"));
}

#[test]
fn sd_wildcards_in_equals_are_refused_naming_like() {
    let e = bad("LIST ORDERS WHERE STATUS = \"OP...\"");
    assert_eq!(e.code, "query.wildcard_in_equals");
    assert!(e.suggestions.iter().any(|s| s == "LIKE \"OP%\""));
    assert_eq!(bad("LIST ORDERS WHERE STATUS <> \"...X\"").code, "query.wildcard_in_equals");
    // LIKE takes the pattern; so does a quoted string with dots that is not a wildcard.
    ok("LIST ORDERS WHERE STATUS LIKE \"OP%\"");
    ok("LIST ORDERS WHERE NOTE = \"a..b\"");
    // An empty value is tested with IS EMPTY.
    assert!(bad("LIST ORDERS WHERE STATUS = \"\"").suggestions.contains(&"IS EMPTY".to_string()));
    // MATCHES alone is SD's pattern language: it must say REGEX.
    assert!(bad("LIST ORDERS WHERE STATUS MATCHES \"2A\"").message.contains("MATCHES REGEX"));
}

#[test]
fn removed_keywords_name_their_replacements() {
    let cases = [
        ("LIST ORDERS LPTR", "LPTR"),
        ("LIST ORDERS AMOUNT BOXED", "BOXED"),
        ("LIST ORDERS PAN", "PAN"),
        ("LIST ORDERS NEW.PAGE", "NEW.PAGE"),
        ("LIST ORDERS DBL.SPC", "DBL.SPC"),
        ("LIST ORDERS SCROLL", "SCROLL"),
        ("LIST ORDERS BREAK.ON STATUS", "BREAK ON"),
        ("LIST ORDERS DET.SUP", "NO DETAIL"),
        ("LIST ORDERS ID.SUP", "NO ID"),
        ("LIST ORDERS AMOUNT COL.HDG \"x\"", "AS name"),
        ("LIST ORDERS WHERE STATUS UNLIKE \"x\"", "NOT field LIKE"),
        ("SSELECT ORDERS", "LIST file BY"),
        ("LIST ORDERS CSV", "tfmd query run --as"),
        ("LIST ORDERS WHERE STATUS = NO.CASE \"x\"", "case-insensitive"),
        ("LIST ORDERS SAMPLED 3", "SAMPLE"),
        ("LIST ORDERS FROM 1", "USING"),
        ("LIST ORDERS WHERE STATUS SAID \"x\"", "soundex"),
        ("LIST ORDERS NO.INDEX", "EXPLAIN"),
    ];
    for (s, hint) in cases {
        let e = bad(s);
        assert_eq!(e.code, "query.removed_keyword", "{}: {}", s, e);
        assert!(e.suggestions.iter().any(|x| x.contains(hint)) || e.message.contains(hint), "{}: {}", s, e.message);
        let (at, len) = e.pos.unwrap();
        assert!(len >= 2 && s[at..].starts_with(&s[at..at + len]), "{}", s);
    }
}

#[test]
fn unknown_words_unquoted_values_and_other_syntax_errors() {
    // An unquoted word where a value belongs is another field of the record (it parses so since a field is compared with a field);
    // the resolver, which knows the fields, says it is no field and how a text value is written (tests/field_compare.rs).
    let q = ok("LIST ORDERS WHERE STATUS = OPEN");
    assert!(matches!(&q.select, Some(Cond::Test(Test { op: Op::Eq(Operand::Field(..)), .. }))));
    // A word that is not a verb names the verbs.
    let e = bad("LSIT ORDERS");
    assert_eq!(e.code, "query.unknown_word");
    assert!(e.suggestions.contains(&"LIST".to_string()), "{:?}", e.suggestions);
    // Unterminated string, with the position of its start.
    let s = "LIST ORDERS WHERE STATUS = \"OPEN";
    let e = bad(s);
    assert_eq!(e.code, "query.syntax");
    assert_eq!(e.pos.unwrap().0, s.find('"').unwrap());
    // Operators of other languages.
    assert!(bad("LIST ORDERS WHERE A == 1").suggestions.contains(&"=".to_string()));
    assert!(bad("LIST ORDERS WHERE A != 1").suggestions.contains(&"<>".to_string()));
    assert!(bad("LIST ORDERS WHERE A # 1").suggestions.contains(&"<>".to_string()));
    // Stray words and strings.
    assert!(bad("LIST ORDERS AND").message.contains("no condition before"));
    assert!(bad("LIST ORDERS WHERE A = 1 \"x\"").message.contains("not a condition's value"));
    assert!(bad("LIST ORDERS TOTAL").message.contains("needs a column"));
    assert!(bad("LIST ORDERS BETWEEN").message.contains("belongs inside"));
    assert!(bad("LIST ORDERS WHERE A BETWEEN 1 2").message.contains("BETWEEN low AND high"));
    assert!(bad("LIST ORDERS WHERE (A = 1").message.contains("not closed"));
    assert!(bad("LIST ORDERS WHERE EVERY A").message.contains("EVERY needs a comparison"));
    assert!(bad("LIST ORDERS LIMIT x").message.contains("number of records"));
    assert!(bad("LIST ORDERS @").message.contains("record id is ID"));
    assert!(bad("LIST ORDERS ~").message.contains("unexpected character"));
    assert!(bad("").message.contains("verb"));
    assert!(bad("LIST").message.contains("file name"));
    // SD's not-equal form.
    let e = bad("LIST ORDERS WHERE STATE NOT \"CA\"");
    assert!(e.suggestions.contains(&"<>".to_string()), "{:?}", e.suggestions);
    // An unquoted date is an error that says to quote it.
    assert_eq!(bad("LIST ORDERS WHERE ORDER_DATE = 2026-11-23").code, "query.ambiguous_date");
    // A parameter needs a name.
    assert!(bad("LIST ORDERS WHERE A = :").message.contains("parameter"));
}

#[test]
fn the_tree_is_the_same_query_and_rejects_nonsense() {
    use text::json;
    let t = json::parse(
        r#"{"verb":"list","file":"ORDERS","columns":[{"expr":{"path":["AMOUNT"]},"as":"A"}],
            "where":{"and":[{"test":{"quant":"any","expr":{"path":["STATUS"]},"op":"=","value":{"string":"OPEN"}}},
                            {"test":{"expr":{"path":["AMOUNT"]},"op":"between","values":[{"number":"1"},{"param":"hi"}]}}]},
            "sort":[{"expr":{"path":["AMOUNT"]},"desc":true}]}"#,
    )
    .unwrap();
    let q = Query::from_json(&t).unwrap();
    assert_eq!(q.file, "ORDERS");
    assert!(matches!(&q.select, Some(Cond::And(v)) if v.len() == 2));
    assert!(q.sort[0].desc);
    for bad_tree in [
        r#"{"verb":"drop","file":"X"}"#,
        r#"{"verb":"list"}"#,
        r#"{"verb":"list","file":"X","where":{"xor":[]}}"#,
        r#"{"verb":"list","file":"X","where":{"test":{"expr":{"path":["A"]},"op":"~","value":{"string":"x"}}}}"#,
        r#"{"verb":"list","file":"X","columns":[{"expr":{"path":[]}}]}"#,
        r#"{"verb":"list","file":"X","where":{"test":{"expr":{"path":["A"]},"op":"=","value":{"sql":"1"}}}}"#,
    ] {
        let j = json::parse(bad_tree).unwrap();
        assert!(Query::from_json(&j).is_err(), "{}", bad_tree);
    }
}

// ---- nesting: counted on the way down, refused at the limit (robust 1, R1 / R2) ---------------------------------------

const BASE: &str = "LIST ORDERS WHERE ";

fn nots(n: usize) -> String {
    format!("{}{}STATUS = \"OPEN\"", BASE, "NOT ".repeat(n))
}

fn brackets(n: usize) -> String {
    format!("{}{}STATUS = \"OPEN\"{}", BASE, "(".repeat(n), ")".repeat(n))
}

fn anys(n: usize) -> String {
    // each inner collection is written through the binding of the level around it
    format!("{}{}X.STATUS = \"OPEN\"{} for X in LINES)", BASE, "any(".repeat(n), " for X in X.LINES)".repeat(n - 1))
}

fn too_deep(e: &query::QueryError, sentence: &str) {
    assert_eq!(e.code, "query.too_deep", "{}", e);
    assert!(e.message.contains("128") && e.message.contains("too deep"), "{}", e.message);
    let (at, len) = e.pos.expect("the position where the depth passed the limit");
    assert!(at + len <= sentence.len());
}

#[test]
fn nesting_at_the_limit_parses_and_one_past_is_refused_at_its_position() {
    assert_eq!(query::parse::MAX_DEPTH, 128);
    assert_eq!(query::parse::MAX_DEPTH, limits::QUERY_DEPTH);
    // exactly at the limit: accepted
    parse(&nots(128)).expect("128 NOTs parse");
    parse(&brackets(128)).expect("128 brackets parse");
    // one past it: refused, at the level that passes it
    let s = nots(129);
    let e = bad(&s);
    too_deep(&e, &s);
    assert_eq!(e.pos.unwrap().0, BASE.len() + 128 * 4, "the position of the 129th NOT");
    let s = brackets(129);
    let e = bad(&s);
    too_deep(&e, &s);
    assert_eq!(e.pos.unwrap().0, BASE.len() + 128, "the position of the 129th bracket");
    // every kind of level counts, mixed
    let mixed = |n: usize| format!("{}{}STATUS = \"OPEN\"{}", BASE, "(NOT ".repeat(n / 2), ")".repeat(n / 2));
    parse(&mixed(128)).expect("64 brackets and 64 NOTs parse");
    too_deep(&bad(&mixed(130)), &mixed(130));
    // the levels are counted down and up again: a flat sentence of many brackets side by side is not nested
    let flat = format!("{}{}", BASE, vec!["(STATUS = \"OPEN\")"; 500].join(" AND "));
    parse(&flat).expect("500 brackets side by side");
    // any / every / no
    parse(&anys(100)).expect("100 any(...) forms parse");
    too_deep(&bad(&anys(129)), &anys(129));
}

#[test]
fn a_sentence_far_past_the_nesting_limit_is_refused_and_the_thread_survives() {
    // 100,000 levels in a test thread (a 2 MiB stack): a recursive parser with no check on the way down would not return
    for (what, s) in [("NOT", nots(100_000)), ("(", brackets(100_000)), ("any(", anys(100_000))] {
        let e = bad(&s);
        too_deep(&e, &s);
        assert!(e.render(&s).len() < 1000, "{}: the sentence is not echoed", what);
    }
    // the legacy reader (the converter) holds to the same limit
    let e = query::parse::parse_legacy(&brackets(100_000), None).err().expect("refused");
    assert_eq!(e.code, "query.too_deep");
    // the stored condition form, and the sentence after a prefix, say the same
    let cond = format!("{}STATUS = \"OPEN\"{}", "NOT (".repeat(50_000), ")".repeat(50_000));
    assert_eq!(query::parse::parse_condition("ORDERS", &cond).unwrap_err().code, "query.too_deep");
}

#[test]
fn a_tree_nested_past_the_limit_is_refused() {
    use text::json::Json;
    let leaf = text::json::parse(r#"{"test":{"expr":{"path":["A"]},"op":"=","value":{"string":"x"}}}"#).unwrap();
    let nest = |n: usize| {
        let mut j = leaf.clone();
        for _ in 0..n {
            j = Json::Obj(vec![("not".to_string(), j)]);
        }
        j
    };
    assert!(cond_from(&nest(100)).is_ok());
    assert_eq!(cond_from(&nest(300)).unwrap_err().code, "query.too_deep");
}
