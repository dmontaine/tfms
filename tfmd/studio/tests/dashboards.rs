// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The `dashboard` project kind (W1a, C10 and C11): its shape, its cross-checks against the project's saved queries and the
//! answer's columns (every refusal has its code), an app's menu entry that shows one, and the JSON Schema served for agents.

use catalog::Catalog;
use crypto::SecretKey;
use programs::deploy::ProjectFile;
use std::path::PathBuf;
use std::sync::Arc;
use studio::diag::Diag;
use text::json;

struct Shop {
    dir: PathBuf,
    _db: db::Database,
    cat: Arc<Catalog>,
}

impl Drop for Shop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn shop() -> Shop {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir = PathBuf::from(format!("/tmp/wmv-studio-dash-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = db::Database::create(&dir.join("t"), &SecretKey::generate()).unwrap();
    let cat = db.catalog().clone();
    let op = |j: &str| {
        cat.apply("tester", "local", &json::parse(j).unwrap()).unwrap_or_else(|e| panic!("{} failed: {}", j, e));
    };
    op(r#"{"op":"create_file","file":"ORDERS"}"#);
    op(r#"{"op":"define_field","file":"ORDERS","name":"STATUS","pos":1,"type":"text"}"#);
    op(r#"{"op":"define_field","file":"ORDERS","name":"AMOUNT","pos":2,"type":"number(2)"}"#);
    op(r#"{"op":"define_field","file":"ORDERS","name":"ITEM","pos":3,"type":"text","shape":"multi","group":"LINES"}"#);
    Shop { dir, _db: db, cat }
}

const ORDERS: &str = r#"{"webmv":1,"title":"Orders","tree":{"verb":"list","file":"ORDERS","columns":[{"expr":{"path":["STATUS"]}},{"expr":{"path":["AMOUNT"]}},{"expr":{"path":["LINES","ITEM"]},"as":"ITEM"}]}}"#;
const BY_STATUS: &str = r#"{"webmv":1,"title":"By status","sentence":"LIST ORDERS STATUS AMOUNT WHERE STATUS = :s","params":[{"name":"s","type":"text","required":true}]}"#;

fn check_files(extra: Vec<(&str, &str, &str)>) -> Vec<Diag> {
    let s = shop();
    let mut files = vec![
        ProjectFile { kind: "query".into(), name: "orders".into(), text: ORDERS.into() },
        ProjectFile { kind: "query".into(), name: "by_status".into(), text: BY_STATUS.into() },
    ];
    for (kind, name, text) in extra {
        files.push(ProjectFile { kind: kind.into(), name: name.into(), text: text.into() });
    }
    let st = s.cat.state();
    studio::check_project(&[], &files, &[], Some(&st)).unwrap().diags
}

fn dash(tiles: &str) -> Vec<Diag> {
    check_files(vec![("dashboard", "d", &format!(r#"{{"webmv":1,"title":"D","params":[{{"name":"s","type":"text"}}],"tiles":[{}]}}"#, tiles))])
        .into_iter()
        .filter(|d| d.file == "dashboards/d.dashboard.json")
        .collect()
}

fn codes(ds: &[Diag]) -> Vec<&'static str> {
    ds.iter().filter(|d| d.is_error()).map(|d| d.code).collect()
}

fn texts(ds: &[Diag]) -> Vec<String> {
    ds.iter().map(|d| d.text()).collect()
}

#[test]
fn a_good_dashboard_of_every_kind_of_tile_deploys_clean() {
    let ds = dash(
        r#"{"title":"Sum","query":"by_status","params":{"s":":s"},"figure":{"column":"AMOUNT","aggregate":"sum","format":"money"},"width":1},
           {"title":"Count","query":"orders","figure":{"column":"STATUS","aggregate":"count"}},
           {"title":"Rows","query":"orders","table":{"columns":["STATUS","AMOUNT"],"rows":5},"width":4,"height":2},
           {"title":"Bar","query":"orders","chart":{"chart":"bar","x":"STATUS","y":["AMOUNT"],"title":"T","stacked":true,"horizontal":false,"x_label":"a","y_label":"b","show_values":true}},
           {"title":"Heat","query":"orders","chart":{"chart":"heatmap","x":"STATUS","y":["AMOUNT"],"series_by":"STATUS"}},
           {"title":"Gauge","query":"orders","chart":{"chart":"gauge","x":"STATUS","y":["AMOUNT"]}},
           {"title":"Funnel","query":"orders","chart":{"chart":"funnel","x":"STATUS","y":["AMOUNT"]}},
           {"title":"Tree","query":"orders","chart":{"chart":"treemap","x":"STATUS","y":["AMOUNT"]}},
           {"title":"Pie","query":"orders","chart":{"chart":"pie","x":"STATUS","y":["AMOUNT"]}}"#,
    );
    assert!(ds.is_empty(), "{:?}", texts(&ds));
}

#[test]
fn the_refusals_each_have_their_code_naming_what_is_wrong() {
    // an unknown saved query, with the nearest name offered
    let ds = dash(r#"{"title":"T","query":"ordrs","table":{}}"#);
    assert_eq!(codes(&ds), ["dashboard.unknown_query"], "{:?}", texts(&ds));
    assert!(ds[0].message.contains("ordrs") && ds[0].fix.as_deref().is_some_and(|f| f.contains("orders")), "{:?}", ds[0]);
    // an unknown column of the answer, in a chart, a figure and a table
    let ds = dash(r#"{"title":"T","query":"orders","chart":{"chart":"bar","x":"STATUZ","y":["AMOUNT"]}}"#);
    assert_eq!(codes(&ds), ["dashboard.unknown_column"], "{:?}", texts(&ds));
    assert!(ds[0].message.contains("STATUZ") && ds[0].fix.as_deref().is_some_and(|f| f.contains("STATUS")), "{:?}", ds[0]);
    assert_eq!(codes(&dash(r#"{"title":"T","query":"orders","figure":{"column":"NOPE","aggregate":"sum"}}"#)), ["dashboard.unknown_column"]);
    assert_eq!(codes(&dash(r#"{"title":"T","query":"orders","table":{"columns":["STATUS","NOPE"]}}"#)), ["dashboard.unknown_column"]);
    // a figure on a column that is no number (a count may), a chart y that is no number, a multivalue column
    let ds = dash(r#"{"title":"T","query":"orders","figure":{"column":"STATUS","aggregate":"sum"}}"#);
    assert_eq!(codes(&ds), ["chart.not_number"], "{:?}", texts(&ds));
    assert!(ds[0].message.contains("STATUS"));
    assert_eq!(codes(&dash(r#"{"title":"T","query":"orders","figure":{"column":"STATUS","aggregate":"count"}}"#)), Vec::<&str>::new());
    assert_eq!(codes(&dash(r#"{"title":"T","query":"orders","chart":{"chart":"bar","x":"STATUS","y":["STATUS"]}}"#)), ["chart.not_number"]);
    assert_eq!(codes(&dash(r#"{"title":"T","query":"orders","chart":{"chart":"scatter","x":"STATUS","y":["AMOUNT"]}}"#)), ["chart.not_number"]);
    assert_eq!(codes(&dash(r#"{"title":"T","query":"orders","chart":{"chart":"bar","x":"ITEM","y":["AMOUNT"]}}"#)), ["chart.many"]);
    assert_eq!(codes(&dash(r#"{"title":"T","query":"orders","chart":{"chart":"bar","x":"STATUS","y":["AMOUNT"],"series_by":"ITEM"}}"#)), ["chart.many"]);
}

#[test]
fn the_parameters_a_tile_passes_are_the_queries_and_the_dashboards() {
    // a required parameter nobody gives
    let ds = dash(r#"{"title":"T","query":"by_status","table":{}}"#);
    assert_eq!(codes(&ds), ["dashboard.missing_param"], "{:?}", texts(&ds));
    // a parameter the query does not have; a `:name` the dashboard does not declare
    assert_eq!(codes(&dash(r#"{"title":"T","query":"by_status","params":{"s":"x","t":"y"},"table":{}}"#)), ["dashboard.unknown_param"]);
    assert_eq!(codes(&dash(r#"{"title":"T","query":"by_status","params":{"s":":zz"},"table":{}}"#)), ["dashboard.unknown_param"]);
    assert_eq!(codes(&dash(r#"{"title":"T","query":"by_status","params":{"s":":s"},"table":{}}"#)), Vec::<&str>::new());
}

#[test]
fn the_shape_is_checked_and_a_tile_is_one_thing() {
    // none, or two, of chart / figure / table
    assert!(!codes(&dash(r#"{"title":"T","query":"orders"}"#)).is_empty());
    assert!(!codes(&dash(r#"{"title":"T","query":"orders","table":{},"figure":{"column":"AMOUNT","aggregate":"sum"}}"#)).is_empty());
    // a type, an aggregate and a width outside what is offered
    assert_eq!(codes(&dash(r#"{"title":"T","query":"orders","chart":{"chart":"cone","x":"STATUS","y":["AMOUNT"]}}"#)), ["format.enum"]);
    assert_eq!(codes(&dash(r#"{"title":"T","query":"orders","figure":{"column":"AMOUNT","aggregate":"median"}}"#)), ["format.enum"]);
    assert_eq!(codes(&dash(r#"{"title":"T","query":"orders","table":{},"width":5}"#)), ["format.range"]);
    // refresh outside 60 to 86400, and no tiles at all
    let one = |extra: &str, tiles: &str| {
        check_files(vec![("dashboard", "d", &format!(r#"{{"webmv":1,"title":"D"{},"tiles":[{}]}}"#, extra, tiles))]).into_iter().filter(|d| d.file == "dashboards/d.dashboard.json").collect::<Vec<_>>()
    };
    assert_eq!(codes(&one(r#","refresh_seconds":10"#, r#"{"title":"T","query":"orders","table":{}}"#)), ["format.range"]);
    assert_eq!(codes(&one(r#","refresh_seconds":60"#, r#"{"title":"T","query":"orders","table":{}}"#)), Vec::<&str>::new());
    assert_eq!(codes(&one("", "")), ["format.too_few"]);
    // 24 tiles are the most
    let many = (0..25).map(|i| format!(r#"{{"title":"T{}","query":"orders","table":{{}}}}"#, i)).collect::<Vec<_>>().join(",");
    assert_eq!(codes(&one("", &many)), ["format.too_many"]);
    let ok = (0..24).map(|i| format!(r#"{{"title":"T{}","query":"orders","table":{{}}}}"#, i)).collect::<Vec<_>>().join(",");
    assert_eq!(codes(&one("", &ok)), Vec::<&str>::new());
}

#[test]
fn an_app_shows_a_dashboard_and_names_only_ones_the_project_has() {
    let d = r#"{"webmv":1,"title":"D","tiles":[{"title":"T","query":"orders","table":{}}]}"#;
    let app = |dashboard: &str| format!(r#"{{"webmv":1,"title":"A","menu":[{{"label":"Dash","dashboard":"{}"}}]}}"#, dashboard);
    let ds: Vec<Diag> = check_files(vec![("dashboard", "d", d), ("app", "a", &app("d"))]);
    assert!(ds.iter().all(|x| !x.is_error()), "{:?}", texts(&ds));
    let ds: Vec<Diag> = check_files(vec![("dashboard", "d", d), ("app", "a", &app("dd"))]).into_iter().filter(|x| x.file == "apps/a.app.json").collect();
    assert_eq!(codes(&ds), ["app.unknown_dashboard"], "{:?}", texts(&ds));
    assert!(ds[0].fix.as_deref().is_some_and(|f| f.contains("\"d\"")), "{:?}", ds[0]);
    // an entry names one thing
    let both = r#"{"webmv":1,"title":"A","menu":[{"label":"x","dashboard":"d","query":"orders"}]}"#;
    let ds: Vec<Diag> = check_files(vec![("dashboard", "d", d), ("app", "a", both)]).into_iter().filter(|x| x.file == "apps/a.app.json").collect();
    assert_eq!(codes(&ds), ["format.exactly_one"]);
}

#[test]
fn a_single_dashboard_file_is_checked_against_the_other_files_of_the_project() {
    let s = shop();
    let others = vec![ProjectFile { kind: "query".into(), name: "orders".into(), text: ORDERS.into() }];
    let st = s.cat.state();
    let one = |tile: &str| studio::check_one_against("dashboard", "x", &format!(r#"{{"webmv":1,"title":"D","tiles":[{}]}}"#, tile), Some(&st), &others);
    assert!(one(r#"{"title":"T","query":"orders","chart":{"chart":"bar","x":"STATUS","y":["AMOUNT"]}}"#).is_empty());
    let ds = one(r#"{"title":"T","query":"orders","chart":{"chart":"bar","x":"STATUS","y":["STATUS"]}}"#);
    assert_eq!(codes(&ds), ["chart.not_number"], "{:?}", texts(&ds));
    assert!(ds[0].message.contains("STATUS"));
    assert_eq!(codes(&one(r#"{"title":"T","query":"gone","table":{}}"#)), ["dashboard.unknown_query"]);
}

#[test]
fn the_report_schema_names_the_five_static_chart_types_and_keeps_the_type_a_plain_text() {
    let s = studio::formats::schema("report").unwrap().to_text();
    for t in ["bar", "line", "area", "pie", "scatter"] {
        assert!(s.contains(&format!("\"{}\"", t)), "{} is not quoted in the report schema", t);
    }
    assert!(s.contains("\"examples\":[\"bar\",\"line\",\"area\",\"pie\",\"scatter\"]"), "{}", s);
    // no enum: an unknown type still reaches report.chart_type
    assert!(!s.contains("\"enum\":[\"bar\""));
}

#[test]
fn the_schema_for_agents_is_served_and_names_the_chart_and_the_tiles() {
    assert!(studio::formats::KINDS.contains(&"dashboard"));
    assert_eq!(studio::formats::kind_of_schema_file("dashboard-1.json"), Some("dashboard"));
    let s = studio::formats::schema("dashboard").unwrap().to_text();
    for word in ["heatmap", "treemap", "funnel", "gauge", "series_by", "refresh_seconds", "figure", "aggregate", "tiles", "x_label", "show_values"] {
        assert!(s.contains(word), "the schema lacks {}", word);
    }
    // a single file checked on its own (an editor, `wmv project check` of one file)
    let one = studio::check_one("dashboard", "d", r#"{"webmv":1,"title":"D","tiles":[{"title":"T","query":"gone","table":{}}]}"#, None);
    assert!(one.iter().all(|d| !d.is_error()), "{:?}", texts(&one));
}
