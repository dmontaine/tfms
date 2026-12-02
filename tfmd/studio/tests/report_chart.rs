// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The `chart` element of a report through the project check (W1b): the shape lets a chart element in and the report's own check
//! gives the codes - an unknown type is `report.chart_type` (never a `format.*` code), a chart outside the footers is `report.chart_band`.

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
    let dir = PathBuf::from(format!("/tmp/wmv-studio-chart-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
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

const QUERY: &str = r#"{"webmv":1,"title":"Orders","tree":{"verb":"list","file":"ORDERS","columns":[{"expr":{"path":["STATUS"]}},{"expr":{"path":["AMOUNT"]}},{"expr":{"path":["LINES","ITEM"]},"as":"ITEM"}]}}"#;

fn report(footer: &str, detail: &str) -> String {
    format!(r#"{{"webmv":1,"title":"Orders","data":{{"query":"orders"}},"detail":[{}],"report_footer":[{}]}}"#, detail, footer)
}

fn check(text: &str) -> Vec<Diag> {
    let s = shop();
    let files = vec![ProjectFile { kind: "query".into(), name: "orders".into(), text: QUERY.into() }, ProjectFile { kind: "report".into(), name: "r".into(), text: text.into() }];
    let st = s.cat.state();
    studio::check_project(&[], &files, &[], Some(&st)).unwrap().diags.into_iter().filter(|d| d.file == "reports/r.report.json").collect()
}

fn codes(ds: &[Diag]) -> Vec<&'static str> {
    ds.iter().filter(|d| d.is_error()).map(|d| d.code).collect()
}

#[test]
fn a_chart_element_deploys_clean_and_its_mistakes_have_their_codes() {
    let good = r#"{"chart":"bar","title":"T","x":"STATUS","y":["AMOUNT"],"series_by":"STATUS","stacked":true,"horizontal":false,"x_label":"a","y_label":"b","show_values":true,"width":50}"#;
    let ds = check(&report(good, r#"{"field":"STATUS"}"#));
    assert!(ds.is_empty(), "{:?}", ds.iter().map(|d| d.text()).collect::<Vec<_>>());
    // a type of the console that a report does not draw: report.chart_type, naming the five
    let ds = check(&report(r#"{"chart":"heatmap","x":"STATUS","y":["AMOUNT"]}"#, r#"{"field":"STATUS"}"#));
    assert_eq!(codes(&ds), ["report.chart_type"], "{:?}", ds.iter().map(|d| d.text()).collect::<Vec<_>>());
    assert!(ds[0].message.contains("heatmap") && ds[0].message.contains("bar, line, area, pie, scatter"), "{:?}", ds[0]);
    // outside the footers
    let ds = check(&report("", r#"{"field":"STATUS"},{"chart":"bar","x":"STATUS","y":["AMOUNT"]}"#));
    assert_eq!(codes(&ds), ["report.chart_band"]);
    // the columns
    let ds = check(&report(r#"{"chart":"bar","x":"STATUS","y":["STATUS"]}"#, r#"{"field":"STATUS"}"#));
    assert_eq!(codes(&ds), ["chart.not_number"]);
    let ds = check(&report(r#"{"chart":"bar","x":"ITEM","y":["AMOUNT"]}"#, r#"{"field":"STATUS"}"#));
    assert_eq!(codes(&ds), ["chart.many"]);
    // an element with a chart and a text is not one thing; one with no x or y is a shape error
    let ds = check(&report(r#"{"chart":"bar","text":"x","x":"STATUS","y":["AMOUNT"]}"#, r#"{"field":"STATUS"}"#));
    assert!(ds.iter().any(|d| d.is_error()), "{:?}", ds);
    let ds = check(&report(r#"{"chart":"bar","y":["AMOUNT"]}"#, r#"{"field":"STATUS"}"#));
    assert!(ds.iter().any(|d| d.is_error()), "{:?}", ds);
}
