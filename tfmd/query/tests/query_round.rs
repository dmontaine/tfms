// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The query round (survey items 34, 35, 36 and 41): a bare field is for booleans, `<>` is
//! NOT (=), EVERY needs a value, named date periods and date arithmetic, and `convert` for the
//! sentences written before. Every query is run with and without its indexes (`Env::q`).

mod common;

use catalog::value;
use common::*;
use query::parse::parse;
use query::render::sentence_of_tree;
use text::json;

const FROM: i64 = -800;
const TO: i64 = 400;

fn id_of(k: i64) -> String {
    format!("i{:04}", k + 1000)
}

fn today() -> i64 {
    value::now_secs().div_euclid(86400)
}

/// One record per day offset from today (-800 to +400): PAID cycles true / false / empty, TAGS
/// cycles "a,b" / none / "c", DUE is the day, STAMP is noon UTC of that day. The time zone is UTC.
fn env() -> Env {
    let e = Env::empty();
    e.op(r#"{"op":"timezone","value":"UTC"}"#);
    e.op(r#"{"op":"create_file","file":"ITEMS"}"#);
    e.op(r#"{"op":"define_field","file":"ITEMS","name":"PAID","pos":1,"type":"boolean"}"#);
    e.op(r#"{"op":"define_field","file":"ITEMS","name":"DUE","pos":2,"type":"date","indexed":true}"#);
    e.op(r#"{"op":"define_field","file":"ITEMS","name":"STAMP","pos":3,"type":"datetime","indexed":true}"#);
    e.op(r#"{"op":"define_field","file":"ITEMS","name":"NOTE","pos":4,"type":"text"}"#);
    e.op(r#"{"op":"define_field","file":"ITEMS","name":"TAGS","pos":5,"type":"text","shape":"multi"}"#);
    let t = today();
    let recs: Vec<(String, Vec<u8>)> = (FROM..=TO)
        .map(|k| {
            let paid = ["1", "0", ""][k.rem_euclid(3) as usize];
            let tags = ["a\u{1e}b", "", "c"][(k.rem_euclid(5) as usize).min(2)];
            let day = t + k;
            (id_of(k), rec(&[paid, &value::format_date(day), &value::format_datetime_utc(day * 86400 + 12 * 3600), "", tags]))
        })
        .collect();
    e.put("ITEMS", &recs);
    e
}

fn offsets(f: impl Fn(i64) -> bool) -> Vec<String> {
    (FROM..=TO).filter(|k| f(*k)).map(id_of).collect()
}





/// The days (offsets from today) a named period holds, worked out here without the engine's code.
struct Today {
    y: i64,
    m: i64,
    day: i64,
}

fn civil(day: i64) -> (i64, i64, i64) {
    value::civil_from_days(day)
}

#[test]
fn named_periods_hold_the_days_the_calendar_says() {
    let e = env();
    let t = today();
    let (y, m, _) = civil(t);
    let now = Today { y, m, day: t };
    let month_idx = |d: i64| {
        let (y, m, _) = civil(d);
        y * 12 + m - 1
    };
    let quarter_idx = |d: i64| {
        let (y, m, _) = civil(d);
        y * 4 + (m - 1) / 3
    };
    let monday = |d: i64| d - value::weekday(d);
    let cases: Vec<(&str, Vec<String>)> = vec![
        ("IN THIS MONTH", offsets(|k| month_idx(now.day + k) == now.y * 12 + now.m - 1)),
        ("IN LAST MONTH", offsets(|k| month_idx(now.day + k) == now.y * 12 + now.m - 2)),
        ("IN THIS YEAR", offsets(|k| civil(now.day + k).0 == now.y)),
        ("IN LAST YEAR", offsets(|k| civil(now.day + k).0 == now.y - 1)),
        ("IN THIS QUARTER", offsets(|k| quarter_idx(now.day + k) == quarter_idx(now.day))),
        ("IN LAST QUARTER", offsets(|k| quarter_idx(now.day + k) == quarter_idx(now.day) - 1)),
        ("IN THIS WEEK", offsets(|k| monday(now.day + k) == monday(now.day))),
        ("IN LAST WEEK", offsets(|k| monday(now.day + k) == monday(now.day) - 7)),
        ("IN LAST 30 DAYS", offsets(|k| (-29..=0).contains(&k))),
        ("IN LAST 1 DAY", offsets(|k| k == 0)),
        ("IN LAST 2 WEEKS", offsets(|k| (-13..=0).contains(&k))),
        ("IN YEAR 2026", offsets(|k| civil(now.day + k).0 == 2026)),
        ("IN MONTH \"2026-04\"", offsets(|k| civil(now.day + k).0 == 2026 && civil(now.day + k).1 == 4)),
    ];
    for (period, want) in &cases {
        for field in ["DUE", "STAMP"] {
            let s = format!("LIST ITEMS WHERE {} {}", field, period);
            let got = ids(&e.q(&s));
            assert_eq!(&got, want, "{}", s);
        }
    }
    assert!(!cases[0].1.is_empty() && !cases[1].1.is_empty() && cases[0].1.len() < 40, "the fixture holds this and last month");
    // LAST n MONTHS / QUARTERS / YEARS are the span after TODAY - n units, up to today: say it the long way and compare
    for (period, long) in [
        ("IN LAST 3 MONTHS", "DUE > TODAY - 3 MONTHS AND DUE <= TODAY"),
        ("IN LAST 1 MONTH", "DUE > TODAY - 1 MONTH AND DUE <= TODAY"),
        ("IN LAST 2 QUARTERS", "DUE > TODAY - 6 MONTHS AND DUE <= TODAY"),
        ("IN LAST 1 YEAR", "DUE > TODAY - 1 YEAR AND DUE <= TODAY"),
        ("IN LAST 4 WEEKS", "DUE > TODAY - 28 AND DUE <= TODAY"),
    ] {
        let a = ids(&e.q(&format!("LIST ITEMS WHERE DUE {}", period)));
        let b = ids(&e.q(&format!("LIST ITEMS WHERE {}", long)));
        assert_eq!(a, b, "{}", period);
        assert!(!a.is_empty());
    }
    // a parameter holds the month or the year
    let r = e.qp("LIST ITEMS WHERE DUE IN MONTH :m", &param(&[("m", s("2026-04"))])).0;
    assert_eq!(ids(&r), cases[12].1);
    let r = e.qp("LIST ITEMS WHERE DUE IN YEAR :y", &param(&[("y", json::parse("2026").unwrap())])).0;
    assert_eq!(ids(&r), cases[11].1);
    assert_eq!(ids(&e.qp("LIST ITEMS WHERE DUE IN YEAR :y", &param(&[("y", s("2026"))])).0), cases[11].1);
    // NOT, AND and the other tests work with a period
    let want = offsets(|k| !(-29..=0).contains(&k));
    assert_eq!(ids(&e.q("LIST ITEMS WHERE NOT DUE IN LAST 30 DAYS")), want);
}

#[test]
fn a_period_is_refused_when_it_has_no_year_or_the_wrong_type() {
    let e = env();
    let bad = |s: &str| parse(s).err().unwrap_or_else(|| panic!("{} should not parse", s));
    assert!(bad("LIST ITEMS WHERE DUE IN APRIL").message.contains("without a year"));
    assert!(bad("LIST ITEMS WHERE DUE IN MONTH 4").message.contains("without its year"));
    assert!(bad("LIST ITEMS WHERE DUE IN MONTH").message.contains("MONTH takes"));
    assert!(bad("LIST ITEMS WHERE DUE IN THIS DAY").message.contains("written as a date"));
    assert!(bad("LIST ITEMS WHERE DUE IN THIS MONTHS").message.contains("one unit"));
    assert!(bad("LIST ITEMS WHERE DUE IN THIS").message.contains("followed by a unit"));
    assert!(bad("LIST ITEMS WHERE DUE IN LAST 0 DAYS").message.contains("at least 1"));
    assert!(bad("LIST ITEMS WHERE DUE IN LAST 3 FORTNIGHTS").message.contains("followed by a unit"));
    // the list form is unchanged
    assert!(parse("LIST ITEMS WHERE NOTE IN [\"a\", \"b\"]").is_ok() && parse("LIST ITEMS WHERE NOTE IN :l").is_ok());
    // resolution: the value and the type
    assert_eq!(e.err("LIST ITEMS WHERE DUE IN MONTH \"April\"").code, "query.bad_literal");
    assert_eq!(e.err("LIST ITEMS WHERE DUE IN MONTH \"2026-13\"").code, "query.bad_literal");
    assert_eq!(e.err("LIST ITEMS WHERE DUE IN YEAR 0").code, "query.bad_literal");
    assert_eq!(e.err("LIST ITEMS WHERE DUE IN MONTH :m").code, "query.param_missing");
    assert_eq!(e.err("LIST ITEMS WHERE NOTE IN THIS MONTH").code, "query.bad_literal");
    assert_eq!(e.err("LIST ITEMS WHERE PAID IN THIS YEAR").code, "query.bad_literal");
}


#[test]
fn the_tree_has_the_period_and_the_unit_forms() {
    let e = env();
    let run = |tree: &str| {
        let tree = json::parse(tree).unwrap();
        let st = e.cat.state();
        let snap = e.db.store().snapshot().unwrap();
        e.eng.run(&snap.as_ref(), &st, &query::OpenHost, "tester", query::Input::Tree(&tree), &Default::default(), &mut Default::default())
    };
    let test = |op: &str| format!(r#"{{"verb":"list","file":"ITEMS","where":{{"test":{{"expr":{{"path":["DUE"]}},{}}}}}}}"#, op);
    let ids_of = |r: Result<query::Output, query::QueryError>| ids(&r.unwrap().result);
    assert_eq!(ids_of(run(&test(r#""op":"in_period","period":{"last":30,"unit":"day"}"#))), offsets(|k| (-29..=0).contains(&k)));
    assert_eq!(ids_of(run(&test(r#""op":"in_period","period":{"this":"month"}"#))), ids(&e.q("LIST ITEMS WHERE DUE IN THIS MONTH")));
    assert_eq!(ids_of(run(&test(r#""op":"in_period","period":{"last":"month"}"#))), ids(&e.q("LIST ITEMS WHERE DUE IN LAST MONTH")));
    assert_eq!(ids_of(run(&test(r#""op":"in_period","period":{"year":{"number":"2026"}}"#))), ids(&e.q("LIST ITEMS WHERE DUE IN YEAR 2026")));
    assert_eq!(ids_of(run(&test(r#""op":"in_period","period":{"month":{"string":"2026-04"}}"#))), ids(&e.q("LIST ITEMS WHERE DUE IN MONTH \"2026-04\"")));
    assert_eq!(ids_of(run(&test(r#""op":"=","value":{"today":-1,"unit":"month"}"#))), ids(&e.q("LIST ITEMS WHERE DUE = TODAY - 1 MONTH")));
    assert_eq!(ids_of(run(&test(r#""op":"=","value":{"today":2,"unit":"week"}"#))), vec![id_of(14)]);
    assert_eq!(ids_of(run(&test(r#""op":"=","value":{"today":1,"unit":"year"}"#))), ids(&e.q("LIST ITEMS WHERE DUE = TODAY + 1 YEAR")));
    assert_eq!(ids_of(run(&test(r#""op":"=","value":{"today":-30}"#))), vec![id_of(-30)]);
    // a tree is checked
    for (bad, what) in [
        (r#""op":"in_period""#, "needs period"),
        (r#""op":"in_period","period":{"this":"day"}"#, "week, month, quarter or year"),
        (r#""op":"in_period","period":{"last":0,"unit":"day"}"#, "at least 1"),
        (r#""op":"in_period","period":{"last":3}"#, "needs unit"),
        (r#""op":"in_period","period":{"decade":1}"#, "a period is one of"),
        (r#""op":"=","value":{"today":1,"unit":"fortnight"}"#, "not a unit"),
    ] {
        let e = run(&test(bad)).err().unwrap_or_else(|| panic!("{} should be refused", bad));
        assert_eq!(e.code, "query.tree", "{}", bad);
        assert!(e.message.contains(what), "{}: {}", bad, e.message);
    }
    // a tree with a period has its sentence, and the sentence reads back as the same tree
    for s in [
        "LIST ITEMS WHERE DUE IN THIS MONTH",
        "LIST ITEMS WHERE DUE IN LAST YEAR",
        "LIST ITEMS WHERE DUE IN LAST 30 DAYS",
        "LIST ITEMS WHERE DUE IN LAST 1 MONTH",
        "LIST ITEMS WHERE DUE IN LAST 3 QUARTERS",
        "LIST ITEMS WHERE DUE IN MONTH \"2026-04\"",
        "LIST ITEMS WHERE DUE IN YEAR 2026",
        "LIST ITEMS WHERE DUE IN MONTH :m",
        "LIST ITEMS WHERE NOT DUE IN THIS WEEK",
        "LIST ITEMS WHERE DUE >= TODAY - 3 MONTHS AND DUE < TODAY + 1 MONTH",
    ] {
        let tree = parse(s).unwrap().to_json();
        assert_eq!(sentence_of_tree(&tree).unwrap(), s);
    }
    let tree = parse("LIST ITEMS WHERE DUE IN LAST 30 DAYS").unwrap().to_json().to_text();
    assert!(tree.contains("\"op\":\"in_period\",\"period\":{\"last\":30,\"unit\":\"day\"}"), "{}", tree);
    let tree = parse("LIST ITEMS WHERE DUE > TODAY - 1 MONTH").unwrap().to_json().to_text();
    assert!(tree.contains("{\"today\":-1,\"unit\":\"month\"}"), "{}", tree);
}

#[test]
fn a_period_is_in_the_databases_time_zone() {
    let e = Env::empty();
    e.op(r#"{"op":"timezone","value":"+02:00"}"#);
    e.op(r#"{"op":"create_file","file":"EV"}"#);
    e.op(r#"{"op":"define_field","file":"EV","name":"TS","pos":1,"type":"datetime","indexed":true}"#);
    let st = e.cat.state();
    let local = st.tz.local_day(value::now_secs());
    let start = st.tz.midnight_utc(local);
    let next = st.tz.midnight_utc(local + 1);
    let stamp = value::format_datetime_utc;
    e.put(
        "EV",
        &[
            ("first".into(), rec(&[&stamp(start)])),
            ("last".into(), rec(&[&stamp(next - 1)])),
            ("before".into(), rec(&[&stamp(start - 1)])),
            ("after".into(), rec(&[&stamp(next)])),
        ],
    );
    assert_eq!(ids(&e.q("LIST EV WHERE TS IN LAST 1 DAY")), vec!["first", "last"], "the local day, not the UTC day");
    assert_eq!(ids(&e.q("LIST EV WHERE TS >= TODAY AND TS < TODAY + 1")), vec!["first", "last"]);
    let (y, m, _) = value::civil_from_days(local);
    assert!(ids(&e.q("LIST EV WHERE TS IN THIS MONTH")).contains(&"first".to_string()), "{}-{}", y, m);
}
