// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Queries against a real database: resolution, types, invalid values, schema-later, refs in
//! every direction, the fan-out rule, the truth tables, parameters. Every query is run twice -
//! with its indexes and without - and the two answers must be identical (`Env::q`).

mod common;

use common::*;
use query::Verb;
use text::json::Json;

// The fixture's generator, restated here so the expected answers are computed, not copied.
fn cents(i: usize) -> i64 {
    (5 + (i % 17) as i64 * 12) * 100 + ((i * 25) % 100) as i64
}
fn cust_of(i: usize) -> String {
    match i {
        198 => String::new(),
        199 | 200 => "zz".into(),
        _ => format!("c{:02}", (i * 7) % 40 + 1),
    }
}
fn status_of(i: usize) -> &'static str {
    ["OPEN", "SHIPPED", "CLOSED"][i % 3]
}
fn oid(i: usize) -> String {
    format!("o{:03}", i)
}
/// Orders whose amount is valid (all but 150).
fn valid_amount(i: usize) -> bool {
    i != 150
}

#[test]
fn names_resolve_in_the_base_file_and_suggestions() {
    let e = Env::shop();
    e.op(r#"{"op":"alter_field","file":"CUSTOMERS","name":"NAME","heading":"Who"}"#);
    let r = e.q("LIST CUSTOMERS NAME WHERE NAME = \"Cust 05\"");
    assert_eq!(ids(&r), vec!["c05"]);
    assert_eq!(col(&r, "NAME"), vec!["Cust 05"]);
    assert_eq!(r.columns[1].heading, "Who", "a field has its own heading");
    // A field has one name: the alias an earlier build allowed is not a name.
    assert_eq!(e.err("LIST CUSTOMERS COMPANY").code, "query.unknown_word");
    // Case does not matter for names, the verb or the file.
    assert_eq!(ids(&e.q("list customers name WHERE name = \"Cust 05\"")), vec!["c05"]);
    // A position of a defined file answers to its definition.
    assert_eq!(col(&e.q("LIST CUSTOMERS F1 WHERE ID = \"c05\""), "F1"), vec!["Cust 05"]);
    // A misspelling names the nearest.
    let err = e.err("LIST CUSTOMERS NAEM");
    assert_eq!(err.code, "query.unknown_word");
    assert!(err.suggestions.contains(&"NAME".to_string()), "{:?}", err.suggestions);
    assert!(err.pos.is_some());
    // Names resolve in the base file ONLY: AMOUNT is ORDERS'.
    let err = e.err("LIST CUSTOMERS AMOUNT");
    assert!(err.message.contains("not a field or relationship of CUSTOMERS"), "{}", err.message);
    let err = e.err("LIST ORDERS NAME");
    assert_eq!(err.code, "query.unknown_word");
    // A name with a dot (the dot means only "a member of"): the way to write it is named
    let err = e.err("LIST ORDERS ORDER.DATE");
    assert_eq!(err.code, "query.unknown_word");
    assert!(err.suggestions.iter().any(|s| s.contains("ORDER_DATE")), "{:?}", err.suggestions);
    // A file that does not exist.
    let err = e.err("LIST CUSTOMRS");
    assert_eq!(err.code, "query.unknown_file");
    assert!(err.suggestions.contains(&"CUSTOMERS".to_string()));
    // A path step must be a relationship.
    assert_eq!(e.err("LIST CUSTOMERS NAME.STATE").code, "query.path");
    assert!(e.err("LIST ORDERS AMOUNT.X").message.contains("not a ref"));
    // A keyword is not a name; a record id must be quoted or follow ID.
    assert_eq!(e.err("LIST CUSTOMERS WHERE BY = 1").code, "query.unknown_word");
    assert_eq!(ids(&e.q("LIST CUSTOMERS ID \"c01\" \"c02\"")), vec!["c01", "c02"]);
    assert_eq!(ids(&e.q("LIST CUSTOMERS \"c02\" \"c01\"")), vec!["c02", "c01"], "typed ids are listed in the order typed");
    assert_eq!(ids(&e.q("LIST CUSTOMERS \"c01\" \"nope\"")), vec!["c01"]);
}

#[test]
fn comparison_and_sort_follow_the_type() {
    let e = Env::shop();
    // Numbers compare by value ("9.00" < "100.00"), not as text; invalid sorts last.
    let r = e.q("LIST ORDERS AMOUNT BY AMOUNT");
    let got = ids(&r);
    let mut want: Vec<usize> = (1..=200).filter(|i| valid_amount(*i)).collect();
    want.sort_by_key(|i| (cents(*i), oid(*i)));
    let mut want_ids: Vec<String> = want.iter().map(|i| oid(*i)).collect();
    want_ids.push("o150".into());
    assert_eq!(got, want_ids);
    // Descending reverses the whole comparison (the id is still the last key, ascending).
    let r = e.q("LIST ORDERS BY AMOUNT DESC");
    let got = ids(&r);
    let mut want: Vec<usize> = (1..=200).filter(|i| valid_amount(*i)).collect();
    want.sort_by(|a, b| cents(*b).cmp(&cents(*a)).then(oid(*a).cmp(&oid(*b))));
    assert_eq!(got[0], "o150", "the invalid value sorts last ascending, so first descending");
    assert_eq!(&got[1..], want.iter().map(|i| oid(*i)).collect::<Vec<_>>().as_slice());
    // Numeric comparison.
    let n = e.q("COUNT ORDERS WHERE AMOUNT > 100");
    let want = (1..=200).filter(|i| valid_amount(*i) && cents(*i) > 10000).count();
    assert_eq!(col(&n, "COUNT"), vec![want.to_string()]);
    let n = e.q("COUNT ORDERS WHERE AMOUNT BETWEEN 50 AND 100.5");
    let want = (1..=200).filter(|i| valid_amount(*i) && cents(*i) >= 5000 && cents(*i) <= 10050).count();
    assert_eq!(col(&n, "COUNT"), vec![want.to_string()]);
    // A number written another way is the same number.
    assert_eq!(e.q("COUNT ORDERS WHERE AMOUNT = 5.0").rows, e.q("COUNT ORDERS WHERE AMOUNT = \"5.00\"").rows);
    // Dates by value; the date of a day offset.
    let n = e.q("COUNT ORDERS WHERE ORDER_DATE >= \"2026-03-01\" AND ORDER_DATE < \"2026-04-01\"");
    assert_eq!(col(&n, "COUNT"), vec!["31"]);
    assert_eq!(col(&e.q("COUNT ORDERS WHERE ORDER_DATE = \"2026-01-02\""), "COUNT"), vec!["1"]);
    // Folded text: NOTE is case-insensitive in the catalog.
    assert_eq!(col(&e.q("COUNT ORDERS WHERE NOTE = \"rush\""), "COUNT"), vec!["20"]);
    assert_eq!(col(&e.q("COUNT ORDERS WHERE NOTE LIKE \"RU%\""), "COUNT"), vec!["20"]);
    // Case-sensitive text is exact.
    assert_eq!(col(&e.q("COUNT ORDERS WHERE STATUS = \"open\""), "COUNT"), vec!["0"]);
    // Sorting text by code point; ids sort as text.
    let r = e.q("LIST CUSTOMERS BY STATE DESC BY NAME");
    let first_state: Vec<String> = col(&r, "ID").into_iter().take(10).collect();
    assert!(first_state.iter().all(|id| {
        let i: usize = id[1..].parse().unwrap();
        i % 4 == 3
    }));
    // A date literal that could be read two ways is refused; so is a value of the wrong type.
    assert_eq!(e.err("LIST ORDERS WHERE ORDER_DATE = \"11/12/26\"").code, "query.ambiguous_date");
    assert_eq!(e.err("LIST ORDERS WHERE ORDER_DATE = \"12-11-2026\"").code, "query.ambiguous_date");
    assert_eq!(e.err("LIST ORDERS WHERE ORDER_DATE = \"2026-02-30\"").code, "query.bad_literal");
    assert_eq!(e.err("LIST ORDERS WHERE AMOUNT = \"abc\"").code, "query.bad_literal");
    assert_eq!(e.err("LIST ORDERS WHERE ORDER_DATE = 5").code, "query.bad_literal");
    assert_eq!(e.err("LIST ORDERS WHERE AMOUNT = TODAY").code, "query.bad_literal");
    // TODAY: later than every date in the file, so all valid dates are before it.
    assert_eq!(col(&e.q("COUNT ORDERS WHERE ORDER_DATE < TODAY + 100000"), "COUNT"), vec!["199"]);
    assert_eq!(col(&e.q("COUNT ORDERS WHERE ORDER_DATE > TODAY + 100000"), "COUNT"), vec!["0"]);
}

#[test]
fn every_type_in_a_query() {
    let e = Env::empty();
    e.op(r#"{"op":"create_file","file":"EVENTS"}"#);
    for (n, p, t) in [("D", 1, "date"), ("AT", 2, "time"), ("TS", 3, "datetime"), ("FLAG", 4, "boolean"), ("N", 5, "integer"), ("M", 6, "number(2)"), ("T", 7, "text")] {
        e.op(&format!(r#"{{"op":"define_field","file":"EVENTS","name":"{}","pos":{},"type":"{}","indexed":true}}"#, n, p, t));
    }
    let rows = [
        // the stored forms: YYYYMMDD, HHMMSSCC, YYYYMMDDHHMMSSCC (UTC)
        ("a", ["20260105", "07050000", "2026010523300000", "1", "-17", "9.50", "Zed"]),
        ("b", ["20260105", "07050050", "2026010600300000", "0", "5", "10.00", "alpha"]),
        ("c", ["20251231", "23595900", "2025123112000000", "1", "100", "100.25", "Alpha"]),
        ("d", ["20260201", "00000000", "2026020100000000", "", "9", "0.01", ""]),
    ];
    for (id, f) in rows {
        e.one("EVENTS", id, &f);
    }
    assert_eq!(ids(&e.q("LIST EVENTS BY D BY AT")), vec!["c", "a", "b", "d"]);
    assert_eq!(ids(&e.q("LIST EVENTS BY AT")), vec!["d", "a", "b", "c"], "07:05:00 before 07:05:00.5");
    // an ISO literal and the digits are the same value
    assert_eq!(ids(&e.q("LIST EVENTS WHERE AT = \"07:05:00.5\"")), vec!["b"]);
    assert_eq!(ids(&e.q("LIST EVENTS WHERE AT = \"07050050\"")), vec!["b"]);
    assert_eq!(ids(&e.q("LIST EVENTS WHERE D = \"20260105\" BY AT")), vec!["a", "b"]);
    assert_eq!(ids(&e.q("LIST EVENTS BY TS")), vec!["c", "a", "b", "d"]);
    assert_eq!(ids(&e.q("LIST EVENTS BY N")), vec!["a", "b", "d", "c"], "integers by value: -17, 5, 9, 100");
    assert_eq!(ids(&e.q("LIST EVENTS BY M")), vec!["d", "a", "b", "c"]);
    assert_eq!(ids(&e.q("LIST EVENTS BY T")), vec!["d", "b", "c", "a"], "empty first, then the collation: alpha, Alpha, Zed");
    assert_eq!(ids(&e.q("LIST EVENTS WHERE FLAG = TRUE BY D")), vec!["c", "a"]);
    assert_eq!(ids(&e.q("LIST EVENTS WHERE FLAG = 0")), vec!["b"]);
    assert_eq!(ids(&e.q("LIST EVENTS WHERE AT > \"07:05:00\" AND AT < \"23:59:59\"")), vec!["b"]);
    assert_eq!(ids(&e.q("LIST EVENTS WHERE N > -20 AND N < 6")), vec!["a", "b"]);
    assert_eq!(ids(&e.q("LIST EVENTS WHERE M >= 10 BY M")), vec!["b", "c"]);
    // A date given to a datetime field is the start of that day (UTC).
    assert_eq!(ids(&e.q("LIST EVENTS WHERE TS >= \"2026-01-06\" BY TS")), vec!["b", "d"]);
    assert_eq!(ids(&e.q("LIST EVENTS WHERE TS < \"2026-01-05T23:30:01Z\" BY TS")), vec!["c", "a"]);
    // Bucketing: date and datetime (a datetime is bucketed in the database's time zone).
    let r = e.q("COUNT EVENTS PER MONTH(D)");
    assert_eq!(col(&r, "MONTH(D)"), vec!["2025-12", "2026-01", "2026-02"]);
    assert_eq!(col(&r, "COUNT"), vec!["1", "2", "1"]);
    let r = e.q("COUNT EVENTS PER DAY(TS)");
    assert_eq!(col(&r, "DAY(TS)"), vec!["2025-12-31", "2026-01-05", "2026-01-06", "2026-02-01"]);
    e.op(r#"{"op":"timezone","value":"+02:00"}"#);
    let r = e.q("COUNT EVENTS PER DAY(TS)");
    assert_eq!(col(&r, "DAY(TS)"), vec!["2025-12-31", "2026-01-06", "2026-02-01"], "23:30Z and 00:30Z are both Jan 6 at +02:00");
    let r = e.q("COUNT EVENTS PER YEAR(D)");
    assert_eq!(col(&r, "YEAR(D)"), vec!["2025", "2026"]);
    let r = e.q("COUNT EVENTS PER QUARTER(D)");
    assert_eq!(col(&r, "QUARTER(D)"), vec!["2025-Q4", "2026-Q1"]);
    let r = e.q("COUNT EVENTS PER WEEK(D)");
    assert_eq!(col(&r, "WEEK(D)"), vec!["2025-12-29", "2026-01-05", "2026-01-26"], "weeks start on Monday");
    assert_eq!(e.err("COUNT EVENTS PER MONTH(T)").code, "query.type");
    // A named zone from the system's zone database, with its summer time.
    if oslayer::tz::Zone::parse("Europe/Paris").is_some() {
        e.op(r#"{"op":"timezone","value":"Europe/Paris"}"#);
        e.one("EVENTS", "s", &["20260701", "12000000", "2026070122300000", "1", "1", "1.00", "x"]);
        let r = e.q("COUNT EVENTS PER DAY(TS)");
        assert_eq!(col(&r, "DAY(TS)"), vec!["2025-12-31", "2026-01-06", "2026-02-01", "2026-07-02"], "22:30Z in July is 00:30 the next day at +02:00; 23:30Z in January is 00:30 at +01:00");
    }
}

#[test]
fn invalid_values_are_a_third_state() {
    let e = Env::shop();
    assert_eq!(ids(&e.q("LIST ORDERS WHERE AMOUNT IS INVALID")), vec!["o150"]);
    assert_eq!(ids(&e.q("LIST ORDERS WHERE ORDER_DATE IS INVALID")), vec!["o151"]);
    // Ranges and comparisons never see an invalid value, whichever way they ask.
    for sentence in ["COUNT ORDERS WHERE AMOUNT > 0", "COUNT ORDERS WHERE AMOUNT >= 0", "COUNT ORDERS WHERE ANY AMOUNT <> 5"] {
        let c: i64 = col(&e.q(sentence), "COUNT")[0].parse().unwrap();
        assert!(c <= 199, "{} counted {}", sentence, c);
    }
    // ... but <> is NOT (= x), and the invalid value is not equal to 5.
    let equal_5: usize = col(&e.q("COUNT ORDERS WHERE AMOUNT = 5"), "COUNT")[0].parse().unwrap();
    assert_eq!(col(&e.q("COUNT ORDERS WHERE AMOUNT <> 5"), "COUNT"), vec![(200 - equal_5).to_string()], "every order but those equal to 5, the invalid one too");
    assert_eq!(col(&e.q("COUNT ORDERS WHERE AMOUNT > 0"), "COUNT"), vec!["199"]);
    assert_eq!(col(&e.q("COUNT ORDERS WHERE NO AMOUNT > 0"), "COUNT"), vec!["1"], "NO: none satisfy it - the invalid one");
    assert_eq!(col(&e.q("COUNT ORDERS WHERE AMOUNT IS INVALID OR AMOUNT IS EMPTY"), "COUNT"), vec!["1"]);
    // Empty, invalid and a value are three different tests.
    assert_eq!(col(&e.q("COUNT ORDERS WHERE NOTE IS EMPTY"), "COUNT"), vec!["180"]);
    assert_eq!(col(&e.q("COUNT ORDERS WHERE NOTE IS NOT EMPTY"), "COUNT"), vec!["20"]);
    // The invalid value is still shown as it is stored.
    assert_eq!(col(&e.q("LIST ORDERS AMOUNT WHERE ID = \"o150\""), "AMOUNT"), vec!["n/a"]);
    // It does not take part in sums.
    let want: i64 = (1..=200).filter(|i| valid_amount(*i)).map(cents).sum();
    let s = col(&e.q("SUM ORDERS AMOUNT"), "SUM(AMOUNT)")[0].clone();
    assert_eq!(s, format!("{}.{:02}", want / 100, want % 100));
}

#[test]
fn schema_later_queries_by_position_on_a_file_with_no_catalog() {
    let e = Env::shop();
    let r = e.q("LIST plain F1 F2");
    assert_eq!(ids(&r), vec!["r1", "r2", "r3", "r4"]);
    assert_eq!(col(&r, "F2"), vec!["10", "9", "100", "abc"]);
    // Numbers compare as numbers, text as text, and the two are not compared by order.
    assert_eq!(ids(&e.q("LIST plain WHERE F2 > 9")), vec!["r1", "r3"]);
    assert_eq!(ids(&e.q("LIST plain WHERE F2 = 10")), vec!["r1"]);
    assert_eq!(ids(&e.q("LIST plain WHERE F2 > \"a\"")), vec!["r4"], "text against text");
    assert_eq!(ids(&e.q("LIST plain BY F2")), vec!["r2", "r1", "r3", "r4"], "numbers by value, then text");
    // A value and subvalue by position.
    assert_eq!(col(&e.q("LIST plain F3.2.2 WHERE ID = \"r1\""), "F3.2.2"), vec!["z"]);
    assert_eq!(col(&e.q("LIST plain F3.1 WHERE ID = \"r1\""), "F3.1"), vec!["x"]);
    assert_eq!(col(&e.q("LIST plain F3 WHERE ID = \"r1\""), "F3"), vec!["x,y,z"]);
    assert_eq!(ids(&e.q("LIST plain WHERE F3 = \"z\"")), vec!["r1"], "any value or subvalue");
    assert_eq!(ids(&e.q("LIST plain WHERE F1 IS EMPTY")), vec!["r4"]);
    assert_eq!(col(&e.q("COUNT plain WHERE F1 = \"a\""), "COUNT"), vec!["1"]);
    // No type, no number sums.
    assert_eq!(e.err("SUM plain F2").code, "query.type");
    // A name nobody defined is an error that says so.
    let err = e.err("LIST plain NAME");
    assert!(err.suggestions.iter().any(|s| s.contains("by position")), "{:?}", err.suggestions);
    // An undefined position of a defined file is a position still.
    assert_eq!(col(&e.q("LIST CUSTOMERS F9 WHERE ID = \"c01\""), "F9"), vec![String::new()]);
}

fn count_orders_of(c: &str) -> usize {
    (1..=200).filter(|i| cust_of(*i) == c).count()
}

#[test]
fn relationships_forward_reverse_chained_and_self() {
    let e = Env::shop();
    // Forward.
    let r = e.q("LIST ORDERS CUSTOMER.NAME WHERE ID = \"o001\"");
    assert_eq!(col(&r, "CUSTOMER.NAME"), vec!["Cust 08"]);
    // Reverse, with an aggregate per customer.
    let r = e.q("LIST CUSTOMERS COUNT(ORDERS_PLACED) WHERE ID = \"c08\"");
    assert_eq!(col(&r, "COUNT(ORDERS_PLACED)"), vec![count_orders_of("c08").to_string()]);
    let r = e.q("LIST CUSTOMERS ORDERS_PLACED WHERE ID = \"c08\"");
    let want: Vec<String> = (1..=200).filter(|i| cust_of(*i) == "c08").map(oid).collect();
    assert_eq!(col(&r, "ORDERS_PLACED"), vec![want.join(",")], "reverse sets are ordered by id");
    // Chained through a to-many ref, a ref and a ref by key.
    let r = e.q("LIST ORDERS LINES.ITEMS.SUPPLIER.COUNTRY.TITLE WHERE ID = \"o003\"");
    assert_eq!(col(&r, "LINES.ITEMS.SUPPLIER.COUNTRY.TITLE"), vec!["Canada,United States,United States"]);
    // Two refs to one target, told apart by name.
    let r = e.q("LIST ORDERS CUSTOMER.NAME SHIP_TO.NAME WHERE ID = \"o005\"");
    assert_eq!(col(&r, "CUSTOMER.NAME"), vec!["Cust 36"]);
    assert_eq!(col(&r, "SHIP_TO.NAME"), vec!["Cust 06"]);
    let r = e.q("LIST CUSTOMERS COUNT(ORDERS_SHIPPED) WHERE ID = \"c06\"");
    let want = (1..=200).filter(|i| i % 5 == 0 && format!("c{:02}", i % 40 + 1) == "c06").count();
    assert_eq!(col(&r, "COUNT(ORDERS_SHIPPED)"), vec![want.to_string()]);
    // A self reference, forward twice and reverse.
    let r = e.q("LIST EMPLOYEES NAME MANAGER.NAME MANAGER.MANAGER.NAME WHERE ID = \"e5\"");
    assert_eq!(col(&r, "MANAGER.NAME"), vec!["Di"]);
    assert_eq!(col(&r, "MANAGER.MANAGER.NAME"), vec!["Bob"]);
    assert_eq!(col(&e.q("LIST EMPLOYEES REPORTS.NAME WHERE ID = \"e1\""), "REPORTS.NAME"), vec!["Bob,Cy"]);
    assert_eq!(col(&e.q("COUNT EMPLOYEES WHERE REPORTS.NAME = \"Di\""), "COUNT"), vec!["1"]);
    assert_eq!(col(&e.q("COUNT EMPLOYEES WHERE MANAGER IS EMPTY"), "COUNT"), vec!["1"]);
    // A ref by a unique key, both ways.
    let r = e.q("LIST SUPPLIERS NAME COUNTRY.TITLE WHERE ID = \"s2\"");
    assert_eq!(col(&r, "COUNTRY.TITLE"), vec!["Canada"]);
    let r = e.q("LIST COUNTRIES TITLE COUNTRIES_SUPPLIERS.NAME WHERE CODE = \"US\"");
    assert_eq!(col(&r, "COUNTRIES_SUPPLIERS.NAME"), vec!["Acme,Zenith"]);
    // Selecting through a relationship, forward and reverse.
    assert_eq!(col(&e.q("COUNT ORDERS WHERE CUSTOMER.STATE = \"CA\""), "COUNT"), vec![(1..=200).filter(|i| cust_of(*i) != "zz" && !cust_of(*i).is_empty() && ((i * 7) % 40 + 1) % 4 == 0).count().to_string()]);
    assert_eq!(col(&e.q("COUNT CUSTOMERS WHERE COUNT(ORDERS_PLACED) = 0"), "COUNT").len(), 1);
    // The reverse name is not a field: it cannot be used where a value is needed.
    assert_eq!(e.err("LIST CUSTOMERS ORDERS_PLACED.NOPE").code, "query.unknown_word");
}

#[test]
fn the_fan_out_rule() {
    let e = Env::shop();
    // The double-counting example is refused, showing the two correct forms.
    let err = e.err("SUM ORDERS AMOUNT PER LINES.ITEMS.SUPPLIER");
    assert_eq!(err.code, "query.fan_out");
    assert!(err.message.contains("one-to-many"), "{}", err.message);
    assert_eq!(err.suggestions.len(), 2);
    assert!(err.suggestions[1].contains("PER LINES.ITEMS.SUPPLIER EXPLODE"), "{:?}", err.suggestions);
    assert_eq!(e.err("COUNT ORDERS PER LINES.ITEMS").code, "query.fan_out");
    // BY on a to-many path is an error unless aggregated or exploded.
    let err = e.err("LIST ORDERS BY LINES.ITEMS.TITLE");
    assert_eq!(err.code, "query.fan_out_sort");
    assert!(err.suggestions.iter().any(|s| s.contains("EXPLODE")));
    let r = e.q("LIST ORDERS BY MAX(LINES.ITEMS.PRICE) WHERE LINES.QTY > 0");
    assert_eq!(r.rows.len(), 150);
    // The per-record aggregate is computed per base record, correct for every customer.
    let r = e.q("LIST CUSTOMERS SUM(ORDERS_PLACED.AMOUNT)");
    for (id, v) in ids(&r).iter().zip(col(&r, "SUM(ORDERS_PLACED.AMOUNT)")) {
        let c: i64 = (1..=200).filter(|i| valid_amount(*i) && cust_of(*i) == *id).map(cents).sum();
        assert_eq!(v, format!("{}.{:02}", c / 100, c % 100), "customer {}", id);
    }
    // And the aggregate can be selected on.
    let r = e.q("LIST CUSTOMERS WHERE SUM(ORDERS_PLACED.AMOUNT) > 500");
    let want: Vec<String> = (1..=40).map(|c| format!("c{:02}", c)).filter(|id| (1..=200).filter(|i| valid_amount(*i) && cust_of(*i) == *id).map(cents).sum::<i64>() > 50000).collect();
    assert_eq!(ids(&r), want);
    assert!(!want.is_empty() && want.len() < 40, "{}", want.len());
    // Two to-many paths in one LIST never multiply the rows: one row per customer.
    let r = e.q("LIST CUSTOMERS ORDERS_PLACED ORDERS_SHIPPED");
    assert_eq!(r.rows.len(), 40);
    // BY.EXP explodes one multivalued field into rows, and its group stays parallel.
    let r = e.q("LIST ORDERS LINES.ITEMS LINES.QTY BY LINES.ITEMS EXPLODE WHERE ID LIKE \"o00%\"");
    let o3: Vec<(String, String)> = ids(&r).iter().zip(col(&r, "LINES.ITEMS").into_iter().zip(col(&r, "LINES.QTY"))).filter(|(i, _)| *i == "o003").map(|(_, (a, b))| (a, b)).collect();
    assert_eq!(o3, vec![("p4".into(), "1".into()), ("p5".into(), "2".into()), ("p6".into(), "3".into())]);
    let all = e.q("LIST ORDERS LINES.ITEMS LINES.QTY BY LINES.ITEMS EXPLODE");
    assert_eq!(all.rows.len(), 350, "300 values plus the 50 orders with none");
    // Two exploded paths are refused.
    assert_eq!(e.err("LIST ORDERS BY LINES.ITEMS EXPLODE BY LINES.QTY EXPLODE").code, "query.fan_out");
    // PER.EXP is the deliberate form: each product counted once per order line.
    let r = e.q("COUNT ORDERS PER LINES.ITEMS EXPLODE");
    let total: i64 = col(&r, "COUNT").iter().map(|c| c.parse::<i64>().unwrap()).sum();
    assert_eq!(total, 350);
}

#[test]
fn truth_tables_for_empty_sets_missing_refs_and_correlated_groups() {
    let e = Env::shop();
    let count = |s: &str| col(&e.q(s), "COUNT")[0].parse::<usize>().unwrap();
    // QTY holds 0 values for i%4==0, and 1, 2 or 3 values (1..=n) otherwise.
    assert_eq!(count("COUNT ORDERS WHERE LINES.QTY > 2"), 50, "ANY value");
    assert_eq!(count("COUNT ORDERS WHERE EVERY LINES.QTY > 5"), 0, "EVERY needs a value: false on an empty set");
    assert_eq!(count("COUNT ORDERS WHERE EVERY LINES.QTY >= 1"), 150, "the 50 with no value are left out");
    assert_eq!(count("COUNT ORDERS WHERE EVERY LINES.QTY >= 1 OR LINES.QTY IS EMPTY"), 200, "OR f IS EMPTY includes them");
    assert_eq!(count("COUNT ORDERS WHERE NO LINES.QTY > 2"), 150);
    assert_eq!(count("COUNT ORDERS WHERE LINES.QTY <> 1"), 50, "<> is NOT (QTY = 1): no value is 1, the empty ones included");
    assert_eq!(count("COUNT ORDERS WHERE NOT (LINES.QTY = 1)"), 50, "the same thing");
    assert_eq!(count("COUNT ORDERS WHERE ANY LINES.QTY <> 1"), 100, "ANY <> keeps the old meaning: some value differs");
    assert_eq!(count("COUNT ORDERS WHERE NO LINES.QTY = 1"), 50, "NO = x is none equal");
    assert_eq!(count("COUNT ORDERS WHERE NO LINES.QTY"), 50, "NO f is f IS EMPTY");
    assert_eq!(count("COUNT ORDERS WHERE LINES.QTY IS EMPTY"), 50);
    assert_eq!(count("COUNT ORDERS WHERE LINES.QTY IS NOT EMPTY"), 150);
    // A bare field is for a boolean field only.
    let bare = e.err("COUNT ORDERS WHERE LINES.QTY");
    assert_eq!(bare.code, "query.bare_field");
    assert!(bare.suggestions.contains(&"LINES.QTY IS NOT EMPTY".to_string()) && bare.suggestions.contains(&"LINES.QTY IS EMPTY".to_string()), "{:?}", bare.suggestions);
    // Missing refs: comparisons are false, IS MISSING finds them, NO is true.
    assert_eq!(count("COUNT ORDERS WHERE CUSTOMER.NAME IS EMPTY"), 3, "o198 has no customer at all, o199 and o200 a customer that is not there: none gives a name");
    assert_eq!(count("COUNT ORDERS WHERE NO CUSTOMER.NAME"), 3, "NO f and f IS EMPTY are one meaning");
    let resolved = (1..=200).filter(|i| cust_of(*i) != "zz" && !cust_of(*i).is_empty()).count();
    assert_eq!(count("COUNT ORDERS WHERE CUSTOMER.NAME <> \"Cust 08\""), 200 - count_orders_of("c08"), "NOT (name = x): the missing and the empty ones match");
    assert_eq!(count("COUNT ORDERS WHERE ANY CUSTOMER.NAME <> \"Cust 08\""), resolved - count_orders_of("c08"), "the old meaning: a name that differs");
    assert_eq!(count("COUNT ORDERS WHERE NO CUSTOMER.NAME = \"Cust 08\""), 200 - count_orders_of("c08"));
    assert_eq!(count("COUNT ORDERS WHERE EVERY CUSTOMER.NAME <> \"Cust 08\""), 200 - count_orders_of("c08") - 3, "a missing record fails EVERY, and so does having no value");
    assert_eq!(count("COUNT ORDERS WHERE CUSTOMER.NAME IS NOT EMPTY"), resolved, "the missing target has no value");
    assert_eq!(count("COUNT ORDERS WHERE NOT (CUSTOMER.NAME = \"Cust 08\")"), 200 - count_orders_of("c08"));
    // Correlated on ONE related record only inside a path group.
    let group = e.q("LIST CUSTOMERS WHERE any(X.AMOUNT > 100 AND X.STATUS = \"OPEN\" for X in ORDERS_PLACED)");
    let separate = e.q("LIST CUSTOMERS WHERE ORDERS_PLACED.AMOUNT > 100 AND ORDERS_PLACED.STATUS = \"OPEN\"");
    let want_group: Vec<String> = (1..=40)
        .map(|c| format!("c{:02}", c))
        .filter(|id| (1..=200).any(|i| cust_of(i) == *id && valid_amount(i) && cents(i) > 10000 && status_of(i) == "OPEN"))
        .collect();
    let want_sep: Vec<String> = (1..=40)
        .map(|c| format!("c{:02}", c))
        .filter(|id| (1..=200).any(|i| cust_of(i) == *id && valid_amount(i) && cents(i) > 10000) && (1..=200).any(|i| cust_of(i) == *id && status_of(i) == "OPEN"))
        .collect();
    assert_eq!(ids(&group), want_group);
    assert_eq!(ids(&separate), want_sep);
    assert!(want_sep.len() > want_group.len(), "the two conditions on different records match more customers");
    // A group may step through a forward relationship too.
    assert_eq!(count("COUNT ORDERS WHERE any(X.STATE = \"CA\" AND X.CREDIT > 200 for X in CUSTOMER)"), (1..=200).filter(|i| { let c = (i * 7) % 40 + 1; cust_of(*i) != "zz" && !cust_of(*i).is_empty() && c % 4 == 0 && c * 1050 > 20000 }).count());
}

#[test]
fn parameters_are_values_and_nothing_else() {
    let e = Env::shop();
    let p = param(&[("s", s("OPEN"))]);
    let (r, _) = e.qp("COUNT ORDERS WHERE STATUS = :s", &p);
    assert_eq!(col(&r, "COUNT"), vec!["66"]);
    // An injection attempt is a value that matches nothing.
    let p = param(&[("s", s("OPEN\" OR STATUS = \"CLOSED"))]);
    let (r, _) = e.qp("COUNT ORDERS WHERE STATUS = :s", &p);
    assert_eq!(col(&r, "COUNT"), vec!["0"]);
    let p = param(&[("s", s("x\" ; DROP"))]);
    assert_eq!(col(&e.qp("COUNT ORDERS WHERE STATUS = :s", &p).0, "COUNT"), vec!["0"]);
    // The text of a parameter is never parsed: a wildcard in = is just characters.
    let p = param(&[("s", s("OP..."))]);
    assert_eq!(col(&e.qp("COUNT ORDERS WHERE STATUS = :s", &p).0, "COUNT"), vec!["0"]);
    // Typed by the field they meet: a number, a date, an array for IN.
    let p = param(&[("n", Json::Num("100".into()))]);
    assert_eq!(e.qp("COUNT ORDERS WHERE AMOUNT > :n", &p).0.rows, e.q("COUNT ORDERS WHERE AMOUNT > 100").rows);
    let p = param(&[("d", s("2026-03-01"))]);
    assert_eq!(col(&e.qp("COUNT ORDERS WHERE ORDER_DATE >= :d AND ORDER_DATE < \"2026-04-01\"", &p).0, "COUNT"), vec!["31"]);
    let p = param(&[("l", Json::Arr(vec![s("OPEN"), s("CLOSED")]))]);
    assert_eq!(col(&e.qp("COUNT ORDERS WHERE STATUS IN :l", &p).0, "COUNT"), vec!["133"]);
    // A parameter of the wrong type, and a missing one.
    let p = param(&[("n", s("abc"))]);
    assert_eq!(e.err_p("COUNT ORDERS WHERE AMOUNT > :n", &p).code, "query.bad_literal");
    assert_eq!(e.err("COUNT ORDERS WHERE AMOUNT > :n").code, "query.param_missing");
    let p = param(&[("n", Json::Null)]);
    assert_eq!(e.err_p("COUNT ORDERS WHERE AMOUNT > :n", &p).code, "query.bad_literal");
    // A LIKE pattern from a parameter is a pattern (that is what LIKE is for).
    let p = param(&[("pat", s("O%"))]);
    assert_eq!(col(&e.qp("COUNT ORDERS WHERE STATUS LIKE :pat", &p).0, "COUNT"), vec!["66"]);
    // LIKE: _ one character and \ escapes.
    assert_eq!(col(&e.q("COUNT ORDERS WHERE STATUS LIKE \"OPE_\""), "COUNT"), vec!["66"]);
    assert_eq!(col(&e.q("COUNT ORDERS WHERE STATUS LIKE \"OPE\\_\""), "COUNT"), vec!["0"]);
    assert_eq!(col(&e.q("COUNT ORDERS WHERE STATUS MATCHES REGEX \"^(OPEN|CLOSED)$\""), "COUNT"), vec!["133"]);
}

#[test]
fn verbs_exist_with_the_right_meaning() {
    let e = Env::shop();
    assert_eq!(e.q("COUNT ORDERS").rows.len(), 1);
    assert_eq!(col(&e.q("COUNT ORDERS"), "COUNT"), vec!["200"]);
    assert_eq!(col(&e.q("COUNT DISTINCT ORDERS CUSTOMER"), "COUNT DISTINCT(CUSTOMER)"), vec![{
        let mut s: Vec<String> = (1..=200).map(cust_of).filter(|c| !c.is_empty()).collect();
        s.sort();
        s.dedup();
        s.len().to_string()
    }]);
    let r = e.q("MIN ORDERS AMOUNT");
    let min = (1..=200).filter(|i| valid_amount(*i)).map(cents).min().unwrap();
    assert_eq!(col(&r, "MIN(AMOUNT)"), vec![format!("{}.{:02}", min / 100, min % 100)]);
    let r = e.q("MAX ORDERS AMOUNT");
    let max = (1..=200).filter(|i| valid_amount(*i)).map(cents).max().unwrap();
    assert_eq!(col(&r, "MAX(AMOUNT)"), vec![format!("{}.{:02}", max / 100, max % 100)]);
    let r = e.q("AVERAGE ORDERS AMOUNT");
    let sum: i64 = (1..=200).filter(|i| valid_amount(*i)).map(cents).sum();
    let avg = col(&r, "AVERAGE(AMOUNT)")[0].parse::<f64>().unwrap();
    assert!((avg - sum as f64 / 100.0 / 199.0).abs() < 1e-5, "{}", avg);
    // PER groups come out in key order, each aggregate over its group.
    let r = e.q("SUM ORDERS AMOUNT PER STATUS");
    assert_eq!(col(&r, "STATUS"), vec!["CLOSED", "OPEN", "SHIPPED"]);
    for (st, v) in col(&r, "STATUS").iter().zip(col(&r, "SUM(AMOUNT)")) {
        let c: i64 = (1..=200).filter(|i| valid_amount(*i) && status_of(*i) == st).map(cents).sum();
        assert_eq!(v, format!("{}.{:02}", c / 100, c % 100));
    }
    // PER through a relationship; a missing target is a group of its own (empty).
    let r = e.q("COUNT ORDERS PER CUSTOMER.REGION");
    assert_eq!(col(&r, "COUNT").iter().map(|c| c.parse::<usize>().unwrap()).sum::<usize>(), 200);
    assert_eq!(r.rows.len(), 4, "East, South, West and the orders with no resolvable customer");
    // Date bucketing.
    let r = e.q("SUM ORDERS AMOUNT PER MONTH(ORDER_DATE)");
    assert_eq!(col(&r, "MONTH(ORDER_DATE)")[0], "", "the invalid date is its own (empty) group");
    assert!(col(&r, "MONTH(ORDER_DATE)").contains(&"2026-03".to_string()));
    // SUM needs numbers; BY does not belong to aggregates.
    assert_eq!(e.err("SUM ORDERS STATUS").code, "query.type");
    assert!(e.err("SUM ORDERS AMOUNT BY STATUS").message.contains("BY sorts records"));
    assert!(e.err("LIST ORDERS PER STATUS").message.contains("PER groups an aggregate"));
    assert!(e.err("SUM ORDERS").message.contains("needs the field"));
    assert_eq!(e.err("COUNT DISTINCT ORDERS").code, "query.syntax");
    let _ = Verb::List;
}

#[test]
fn report_modifiers() {
    let e = Env::shop();
    let r = e.q("LIST ORDERS AMOUNT WHERE ID LIKE \"o00%\" BY STATUS TOTAL AMOUNT");
    assert_eq!(r.rows.len(), 9);
    let sum: i64 = (1..=9).map(cents).sum();
    assert_eq!(r.totals[0].value, format!("{}.{:02}", sum / 100, sum % 100));
    assert_eq!(r.totals[0].func, "sum");
    // BREAK-ON sorts by the break and subtotals each break.
    let r = e.q("LIST ORDERS AMOUNT STATUS WHERE ID LIKE \"o00%\" BREAK ON STATUS TOTAL AMOUNT");
    assert_eq!(col(&r, "STATUS"), vec!["CLOSED", "CLOSED", "CLOSED", "OPEN", "OPEN", "OPEN", "SHIPPED", "SHIPPED", "SHIPPED"]);
    assert_eq!(r.subtotals.len(), 3);
    let closed: i64 = [2, 5, 8].iter().map(|i| cents(*i)).sum();
    assert_eq!(r.subtotals[0].values[0].value, format!("{}.{:02}", closed / 100, closed % 100));
    assert_eq!(r.subtotals[0].after_row, 2);
    assert_eq!(r.subtotals[0].key, "CLOSED");
    // DET-SUPP keeps the totals and drops the detail; ID-SUPP drops the id column.
    let r = e.q("LIST ORDERS AMOUNT STATUS WHERE ID LIKE \"o00%\" BREAK ON STATUS TOTAL AMOUNT NO DETAIL");
    assert!(r.rows.is_empty() && r.subtotals.len() == 3 && r.row_count == 9);
    let r = e.q("LIST ORDERS AMOUNT NO ID WHERE ID = \"o001\"");
    assert_eq!(r.columns.len(), 1);
    // SAMPLE and LIMIT take the first n in the requested order.
    let r = e.q("LIST ORDERS BY AMOUNT DESC LIMIT 3");
    assert_eq!(r.rows.len(), 3);
    assert!(r.limited);
    let r = e.q("LIST ORDERS BY AMOUNT LIMIT 2");
    assert!(r.limited && r.rows.len() == 2);
    // AVERAGE, MIN, MAX accumulations on the total line; PERCENT.
    let r = e.q("LIST ORDERS AMOUNT WHERE ID LIKE \"o00%\" MAX AMOUNT MIN AMOUNT");
    assert_eq!(r.totals.len(), 2);
    let r = e.q("LIST CUSTOMERS CREDIT PERCENT CREDIT WHERE ID IN [\"c01\", \"c02\", \"c03\"]");
    let p = col(&r, "CREDIT");
    assert_eq!(p.len(), 3);
    // Heading and footing travel with the answer.
    let r = e.q("LIST CUSTOMERS NAME WHERE ID = \"c01\" HEADING \"All\" FOOTING \"Done\"");
    assert_eq!((r.heading.as_deref(), r.footing.as_deref()), (Some("All"), Some("Done")));
    let t = r.to_text(80);
    assert!(t.starts_with("All\n") && t.contains("Done") && t.contains("1 record(s) listed"), "{}", t);
}

#[test]
fn when_filters_the_values_of_a_group() {
    let e = Env::shop();
    let r = e.q("LIST ORDERS LINES.ITEMS LINES.QTY WHEN QTY > 1 WHERE ID = \"o003\"");
    assert_eq!(col(&r, "LINES.QTY"), vec!["2,3"]);
    assert_eq!(col(&r, "LINES.ITEMS"), vec!["p5,p6"], "the group stays parallel");
    // WHEN does not choose records: the record is listed even if no value passes.
    let r = e.q("LIST ORDERS LINES.ITEMS WHEN QTY > 9 WHERE ID = \"o003\"");
    assert_eq!(r.rows.len(), 1);
    assert_eq!(col(&r, "LINES.ITEMS"), vec![""]);
    // It is an error on a single-valued field and on an ungrouped multivalued field.
    let err = e.err("LIST ORDERS WHEN AMOUNT > 5");
    assert_eq!(err.code, "query.when_target");
    assert!(err.message.contains("single-valued"));
    let err = e.err("LIST CUSTOMERS WHEN TAGS = \"vip\"");
    assert!(err.message.contains("not in a group"), "{}", err.message);
    assert_eq!(e.err("LIST ORDERS WHEN CUSTOMER.NAME = \"x\"").code, "query.when_target");
}

#[test]
fn multivalued_fields_any_value() {
    let e = Env::shop();
    let tagged: Vec<String> = (1..=40usize).filter(|i| i % 3 == 0).map(|i| format!("c{:02}", i)).collect();
    assert_eq!(ids(&e.q("LIST CUSTOMERS WHERE TAGS = \"vip\"")), tagged);
    let early: Vec<String> = (1..=40usize).filter(|i| i % 3 == 0 || i % 5 == 0).map(|i| format!("c{:02}", i)).collect();
    assert_eq!(ids(&e.q("LIST CUSTOMERS WHERE TAGS = \"early\"")), early);
    assert_eq!(col(&e.q("COUNT CUSTOMERS WHERE TAGS = \"early\" AND TAGS = \"vip\""), "COUNT"), vec![tagged.len().to_string()], "two conditions may be met by different values");
    assert_eq!(col(&e.q("LIST CUSTOMERS TAGS WHERE ID = \"c03\""), "TAGS"), vec!["vip,early"]);
    // Sorting a multivalued field of the base record uses its first value.
    let r = e.q("LIST CUSTOMERS BY TAGS DESC WHERE TAGS IS NOT EMPTY");
    assert_eq!(ids(&r)[0], "c03");
    let _ = col(&r, "TAGS");
}


#[test]
fn an_equals_with_star_or_question_mark_warns_and_still_compares_literally() {
    let e = Env::shop();
    let (r, _) = e.qp("COUNT CUSTOMERS WHERE NAME = \"Cust 0*\"", &Default::default());
    assert_eq!(col(&r, "COUNT"), vec!["0"], "as in SD, * is a letter in a value");
    assert_eq!(r.warnings.len(), 1);
    assert!(r.warnings[0].contains("did you mean LIKE \"Cust 0%\"?"), "{}", r.warnings[0]);
    let (r, _) = e.qp("COUNT CUSTOMERS WHERE NAME <> \"Cust 0?\"", &Default::default());
    assert!(r.warnings[0].contains("LIKE \"Cust 0_\""), "{:?}", r.warnings);
    // A parameter too; LIKE and plain values say nothing; JSON carries the array.
    let (r, _) = e.qp("COUNT CUSTOMERS WHERE NAME = :n", &param(&[("n", s("Z*"))]));
    assert_eq!(r.warnings.len(), 1);
    assert!(r.to_json(0, 10).to_text().contains("\"warnings\":[\""));
    assert!(e.q("COUNT CUSTOMERS WHERE NAME LIKE \"Cust 0%\"").warnings.is_empty());
    assert!(e.q("COUNT CUSTOMERS WHERE NAME = \"Cust 01\"").warnings.is_empty());
    assert!(!e.q("COUNT CUSTOMERS WHERE NAME = \"Cust 01\"").to_json(0, 10).to_text().contains("warnings"));
}
