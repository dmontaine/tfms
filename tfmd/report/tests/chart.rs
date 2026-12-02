// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The `chart` element of a report (W1b): bar, line, area, pie and scatter drawn by WebMV itself - an inline SVG in the page, vector
//! paths and real text in the PDF, the data table in text - from the rows of a band.  The numbers below were worked out by hand from
//! the five orders of `Env::shop` (OPEN: 100.00 + 75.25 + 10.00; PAID: 250.50 + 20.00).

mod common;

use common::*;
use query::OpenHost;
use report::chart::{self, Chart, Input, Pt, XKind};
use report::doc::{Content, Doc};
use report::model::{ChartDef, Report};
use report::pdf::{self, PdfOpts};
use report::textout::{self, TextOpts};
use report::{csv, html, CheckEnv, Problem};
use std::path::PathBuf;
use std::process::Command;

const TREE: &str = r#"{"verb":"list","file":"ORDERS","columns":[{"expr":{"path":["CUSTOMER","NAME"]},"as":"CUSTOMER"},{"expr":{"path":["ORDER_DATE"]},"as":"DATE"},{"expr":{"path":["STATUS"]}},{"expr":{"path":["AMOUNT"]}},{"expr":{"path":["LINES","ITEM"]},"as":"ITEM"},{"expr":{"path":["LINES","QTY"]},"as":"QTY"}],"where":{"test":{"quant":"any","expr":{"path":["AMOUNT"]},"op":">=","value":{"param":"min"}}},"sort":[{"expr":{"path":["ORDER_DATE"]},"desc":false,"explode":false}]}"#;

/// A report over the orders with `footer` as its report footer and `more` (a JSON fragment ending in a comma) before it.
fn rep(footer: &str, more: &str) -> String {
    format!(r##"{{"webmv":1,"title":"Orders","data":{{"tree":{}}},"params":[{{"name":"min","type":"number","default":0}}],{}"report_footer":[{}]}}"##, TREE, more, footer)
}

fn charts(doc: &Doc) -> Vec<&Chart> {
    let mut v = Vec::new();
    for b in &doc.body {
        for r in &b.rows {
            for c in r {
                if let Content::Chart(ch) = &c.content {
                    v.push(&**ch);
                }
            }
        }
    }
    v
}

fn one(e: &Env, chart_json: &str) -> Doc {
    e.run(&rep(chart_json, ""), None, &[]).unwrap_or_else(|er| panic!("{}", er))
}

fn table(c: &Chart) -> Vec<String> {
    c.table.iter().map(|r| r.join("|")).collect()
}

fn problems(e: &Env, report: &str) -> Vec<Problem> {
    let r = Report::from_json(&parse(report)).unwrap();
    report::check(&r, &CheckEnv { st: &e.cat.state(), saved: &|_| None, saved_names: &[] })
}

fn codes(p: &[Problem]) -> Vec<&'static str> {
    p.iter().filter(|x| !x.warning).map(|x| x.code).collect()
}

fn scratch(name: &str) -> PathBuf {
    let d = PathBuf::from(format!("/tmp/tfmd-chart-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

fn pdftotext(bytes: &[u8], name: &str) -> Option<String> {
    let p = scratch(name);
    std::fs::write(&p, bytes).unwrap();
    let o = Command::new("pdftotext").arg("-layout").arg(&p).arg("-").output().ok()?;
    let _ = std::fs::remove_file(&p);
    assert!(o.status.success(), "pdftotext refused the file");
    Some(String::from_utf8_lossy(&o.stdout).into_owned())
}

#[test]
fn a_bar_chart_in_the_report_footer_draws_the_sums_of_the_rows() {
    let e = Env::shop();
    let doc = one(&e, r#"{"chart":"bar","title":"Sales by status","x":"STATUS","y":["AMOUNT"],"x_label":"Status","y_label":"Amount","show_values":true}"#);
    let cs = charts(&doc);
    assert_eq!(cs.len(), 1);
    // the axis labels name what they are: the x_label stands for the column's heading in the table
    assert_eq!(table(cs[0]), ["Status|AMOUNT", "OPEN|185.25", "PAID|270.50"]);
    assert_eq!(cs[0].kind, "bar");
    assert!(cs[0].summary.starts_with("Bar chart: Sales by status."), "{}", cs[0].summary);
    assert!(cs[0].summary.contains("2 categories, 1 series"), "{}", cs[0].summary);
    let h = html::render(&doc);
    assert!(h.contains("<svg class=\"chart\"") && h.contains("role=\"img\"") && h.contains("aria-label=\"Bar chart: Sales by status."), "{}", h);
    assert!(h.contains("<details><summary>Data table</summary><table class=\"ct\"><caption>Sales by status</caption>"), "{}", h);
    assert!(h.contains("<td>185.25</td>") && h.contains(">OPEN</text>") && h.contains(">270.50</text>"), "{}", h);
    // no script and no event handler, whatever the chart: the report's content security policy stays
    let low = h.to_ascii_lowercase();
    assert!(!low.contains("<script") && !low.contains(" onload") && !low.contains("javascript:") && !low.contains("href="), "{}", h);
}

#[test]
fn a_chart_in_a_break_footer_is_drawn_from_that_groups_rows() {
    let e = Env::shop();
    let r = rep("", r#""breaks":[{"field":"CUSTOMER","footer":[{"chart":"bar","x":"STATUS","y":["AMOUNT"]}]}],"#);
    let doc = e.run(&r, None, &[]).unwrap();
    let cs = charts(&doc);
    assert_eq!(cs.len(), 2);
    assert_eq!(table(cs[0]), ["STATUS|AMOUNT", "OPEN|110.00", "PAID|250.50"]);
    assert_eq!(table(cs[1]), ["STATUS|AMOUNT", "OPEN|75.25", "PAID|20.00"]);
}

#[test]
fn series_by_splits_the_rows_and_stacked_and_horizontal_draw() {
    let e = Env::shop();
    let doc = one(&e, r#"{"chart":"bar","x":"STATUS","y":["AMOUNT"],"series_by":"CUSTOMER","stacked":true}"#);
    let c = charts(&doc)[0].clone();
    assert_eq!(table(&c), ["STATUS|Acme Tools|Blue Fox", "OPEN|110.00|75.25", "PAID|250.50|20.00"]);
    // a legend names the two series
    let h = html::render(&doc);
    assert!(h.contains(">Acme Tools</text>") && h.contains(">Blue Fox</text>"));
    // stacked bars rise to the sum of the series (PAID 270.50): the axis runs 0 to 300
    assert!(h.contains(">300</text>"), "{}", h);
    let doc2 = one(&e, r#"{"chart":"bar","x":"STATUS","y":["AMOUNT"],"horizontal":true,"show_values":true}"#);
    assert_eq!(table(charts(&doc2)[0]), ["STATUS|AMOUNT", "OPEN|185.25", "PAID|270.50"]);
}

#[test]
fn a_line_over_dates_is_a_time_axis_and_area_and_scatter_draw() {
    let e = Env::shop();
    let doc = one(&e, r#"{"chart":"line","x":"DATE","y":["AMOUNT"],"title":"By day"}"#);
    let c = charts(&doc)[0];
    assert_eq!(table(c), ["DATE|AMOUNT", "2026-04-01|100.00", "2026-04-09|250.50", "2026-04-10|75.25", "2026-04-12|20.00", "2026-05-02|10.00"]);
    let h = html::render(&doc);
    // the days between dates are to scale: the first and last dates are the ends of the axis
    assert!(h.contains("<polyline") && h.contains(">2026-04-01</text>") && h.contains(">2026-05-02</text>"), "{}", h);
    let area = one(&e, r#"{"chart":"area","x":"DATE","y":["AMOUNT"],"stacked":true}"#);
    let ha = html::render(&area);
    assert!(ha.contains("<polygon") && ha.contains("<polyline"), "{}", ha);
    let sc = one(&e, r#"{"chart":"scatter","x":"AMOUNT","y":["AMOUNT"],"show_values":true}"#);
    let c = charts(&sc)[0];
    assert_eq!(c.table[0], ["series", "AMOUNT", "AMOUNT"]);
    assert_eq!(c.table.len(), 6);
    assert!(c.summary.contains("5 points, 1 series"), "{}", c.summary);
    let sd = one(&e, r#"{"chart":"scatter","x":"DATE","y":["AMOUNT"]}"#);
    assert!(html::render(&sd).contains(">2026-05-02</text>"));
}

#[test]
fn a_pie_draws_slices_with_their_shares() {
    let e = Env::shop();
    let doc = one(&e, r#"{"chart":"pie","title":"Share","x":"STATUS","y":["AMOUNT"]}"#);
    let c = charts(&doc)[0];
    assert_eq!(table(c), ["STATUS|AMOUNT", "OPEN|185.25", "PAID|270.50"]);
    let h = html::render(&doc);
    assert_eq!(h.matches("<polygon").count(), 2, "{}", h);
    assert!(h.contains(">OPEN 40.6%</text>") && h.contains(">PAID 59.4%</text>"), "{}", h);
}

#[test]
fn an_empty_band_draws_a_frame_that_says_so() {
    let e = Env::shop();
    let doc = e.run(&rep(r#"{"chart":"bar","x":"STATUS","y":["AMOUNT"]}"#, ""), None, &[("min", "100000")]).unwrap();
    let c = charts(&doc)[0];
    assert_eq!(table(c), ["STATUS|AMOUNT"]);
    assert!(html::render(&doc).contains(">No data</text>"));
}

#[test]
fn the_text_output_has_the_data_table_instead_of_a_picture_and_csv_has_nothing() {
    let e = Env::shop();
    let doc = one(&e, r#"{"chart":"bar","title":"Sales by status","x":"STATUS","y":["AMOUNT"]}"#);
    let t = textout::render(&doc, &TextOpts::default());
    assert!(t.contains("Chart (bar): Sales by status"), "{}", t);
    assert!(t.contains("STATUS  AMOUNT") && t.contains("OPEN    185.25") && t.contains("PAID    270.50"), "{}", t);
    assert!(!t.contains("<svg"));
    // CSV: charts are layout; the file is the one the same report has without the chart
    let detail = r#""detail":[{"field":"STATUS"},{"field":"AMOUNT"}],"#;
    let with = csv::render(&e.run(&rep(r#"{"chart":"bar","x":"STATUS","y":["AMOUNT"]}"#, detail), None, &[]).unwrap());
    let without = csv::render(&e.run(&rep("", detail), None, &[]).unwrap());
    assert_eq!(with, without);
    assert!(with.contains("OPEN"), "{}", with);
}

#[test]
fn the_same_report_gives_the_same_bytes_twice() {
    let e = Env::shop();
    let src = rep(r#"{"chart":"bar","title":"T","x":"STATUS","y":["AMOUNT"],"series_by":"CUSTOMER","show_values":true},{"chart":"pie","x":"STATUS","y":["AMOUNT"],"row":2},{"chart":"line","x":"DATE","y":["AMOUNT"],"row":3},{"chart":"area","x":"DATE","y":["AMOUNT"],"row":3},{"chart":"scatter","x":"AMOUNT","y":["AMOUNT"],"row":4}"#, "");
    let a = e.run(&src, None, &[]).unwrap();
    let b = e.run(&src, None, &[]).unwrap();
    assert_eq!(a, b);
    assert_eq!(html::render(&a), html::render(&b));
    let (pa, pb) = (pdf::render(&a, &PdfOpts::default()).unwrap(), pdf::render(&b, &PdfOpts::default()).unwrap());
    assert_eq!(pa.bytes, pb.bytes);
    assert!(pa.bytes.starts_with(b"%PDF"));
}

#[test]
fn the_pdf_has_the_axis_labels_as_real_text() {
    let e = Env::shop();
    let doc = one(&e, r#"{"chart":"bar","title":"Sales by status","x":"STATUS","y":["AMOUNT"],"x_label":"Order status","y_label":"Amount in dollars","show_values":true}"#);
    let out = pdf::render(&doc, &PdfOpts::default()).unwrap();
    // vector paths, no picture
    assert!(!out.bytes.windows(6).any(|w| w == b"/Image"), "no image in the file");
    let Some(t) = pdftotext(&out.bytes, "bar.pdf") else {
        eprintln!("poppler-utils is not installed: the text layer is not read");
        return;
    };
    for want in ["Sales by status", "OPEN", "PAID", "Order status", "Amount in dollars", "185.25", "270.50", "100", "200", "300"] {
        assert!(t.contains(want), "{:?} is not in the PDF's text: {}", want, t);
    }
    let pie = one(&e, r#"{"chart":"pie","x":"STATUS","y":["AMOUNT"]}"#);
    let pt = pdftotext(&pdf::render(&pie, &PdfOpts::default()).unwrap().bytes, "pie.pdf").unwrap();
    assert!(pt.contains("OPEN 40.6%") && pt.contains("PAID 59.4%"), "{}", pt);
    let line = one(&e, r#"{"chart":"line","x":"DATE","y":["AMOUNT"]}"#);
    let lt = pdftotext(&pdf::render(&line, &PdfOpts::default()).unwrap().bytes, "line.pdf").unwrap();
    assert!(lt.contains("2026-04-01") && lt.contains("2026-05-02"), "{}", lt);
}

#[test]
fn a_chart_that_is_refused_says_why() {
    let e = Env::shop();
    let run = |c: &str| e.run(&rep(c, ""), None, &[]).unwrap_err();
    let er = run(r#"{"chart":"donut","x":"STATUS","y":["AMOUNT"]}"#);
    assert_eq!(er.code, "report.chart_type");
    assert!(er.message.contains("donut") && er.message.contains("bar, line, area, pie, scatter"), "{}", er);
    let er = run(r#"{"chart":"heatmap","x":"STATUS","y":["AMOUNT"]}"#);
    assert_eq!(er.code, "report.chart_type");
    let er = run(r#"{"chart":"bar","x":"STATUS","y":["STATUS"]}"#);
    assert_eq!(er.code, "chart.not_number");
    assert!(er.message.contains("STATUS"), "{}", er);
    let er = run(r#"{"chart":"bar","x":"ITEM","y":["AMOUNT"]}"#);
    assert_eq!(er.code, "chart.many");
    let er = run(r#"{"chart":"bar","x":"STATUS","y":["QTY"]}"#);
    assert_eq!(er.code, "chart.many");
    let er = run(r#"{"chart":"scatter","x":"STATUS","y":["AMOUNT"]}"#);
    assert_eq!(er.code, "chart.not_number");
    let er = run(r#"{"chart":"bar","x":"NOPE","y":["AMOUNT"]}"#);
    assert_eq!(er.code, "report.unknown_column");
}

#[test]
fn a_masked_column_is_refused_not_drawn_as_stars() {
    let e = Env::shop().with_people();
    let tree = r#"{"verb":"list","file":"PEOPLE","columns":[{"expr":{"path":["NAME"]}},{"expr":{"path":["SALARY"]}},{"expr":{"path":["AGE"]}}]}"#;
    let r = format!(r#"{{"webmv":1,"title":"P","data":{{"tree":{}}},"report_footer":[{{"chart":"bar","x":"NAME","y":["SALARY"]}}]}}"#, tree);
    let er = e.run_with(&r, None, &[], &Guarded { can_decrypt: false }).unwrap_err();
    assert_eq!(er.code, "chart.masked");
    let ok = e.run_with(&r, None, &[], &Guarded { can_decrypt: true }).unwrap();
    assert_eq!(table(charts(&ok)[0]), ["NAME|SALARY", "Ann|1000.00", "Bob|2500.50"]);
}

fn pts(n: usize) -> Vec<Pt> {
    (0..n).map(|i| Pt { x_text: format!("c{}", i), x_num: None, series: String::new(), ys: vec![Some((i as f64, i.to_string()))] }).collect()
}

fn def(kind: &str) -> ChartDef {
    ChartDef { chart: kind.into(), title: None, x: "X".into(), y: vec!["Y".into()], series_by: None, stacked: false, horizontal: false, x_label: None, y_label: None, show_values: false }
}

#[test]
fn a_chart_of_more_than_5000_points_is_refused_never_thinned() {
    assert_eq!(chart::MAX_POINTS, 5000);
    let d = def("line");
    let build = |n: usize, ys: usize| {
        let mut d = d.clone();
        d.y = (0..ys).map(|i| format!("Y{}", i)).collect();
        let rows: Vec<Pt> = pts(n).into_iter().map(|mut p| {
            p.ys = (0..ys).map(|_| Some((1.0, "1".to_string()))).collect();
            p
        }).collect();
        chart::build(&Input { def: &d, x_name: "X".into(), x_kind: XKind::Text, y_names: d.y.clone(), rows })
    };
    assert!(build(5000, 1).is_ok());
    let f = build(5001, 1).unwrap_err();
    assert_eq!(f.code, "chart.points");
    assert!(f.message.contains("5001") && f.message.contains("5000") && f.message.contains("group the query (PER"), "{}", f.message);
    // points are rows times y columns
    assert!(build(2500, 2).is_ok());
    assert_eq!(build(2501, 2).unwrap_err().code, "chart.points");
}

#[test]
fn a_pie_refuses_a_negative_value() {
    let d = def("pie");
    let mut rows = pts(3);
    rows[1].ys = vec![Some((-5.0, "-5".into()))];
    let f = chart::build(&Input { def: &d, x_name: "X".into(), x_kind: XKind::Text, y_names: vec!["Y".into()], rows }).unwrap_err();
    assert_eq!(f.code, "chart.negative");
}

#[test]
fn negative_values_and_flat_data_still_draw() {
    let mut rows = pts(4);
    rows[0].ys = vec![Some((-3.0, "-3".into()))];
    for k in ["bar", "line", "area"] {
        let mut d = def(k);
        d.show_values = true;
        let c = chart::build(&Input { def: &d, x_name: "X".into(), x_kind: XKind::Text, y_names: vec!["Y".into()], rows: rows.clone() }).unwrap();
        assert!(c.svg().contains("-3"), "{}", k);
    }
    let flat: Vec<Pt> = (0..3).map(|i| Pt { x_text: format!("c{}", i), x_num: None, series: String::new(), ys: vec![Some((7.0, "7".into()))] }).collect();
    for k in ["bar", "line", "area", "pie"] {
        let d = def(k);
        let c = chart::build(&Input { def: &d, x_name: "X".into(), x_kind: XKind::Text, y_names: vec!["Y".into()], rows: flat.clone() }).unwrap();
        assert!(!c.shapes.is_empty(), "{}", k);
    }
}

#[test]
fn a_label_that_looks_like_markup_is_text() {
    let d = def("bar");
    let mut rows = pts(2);
    rows[0].x_text = "<script>alert(1)</script>".into();
    let c = chart::build(&Input { def: &d, x_name: "X".into(), x_kind: XKind::Text, y_names: vec!["Y".into()], rows }).unwrap();
    let s = c.svg() + &c.table_html();
    assert!(!s.contains("<script") && s.contains("&lt;script&gt;"), "{}", s);
}

#[test]
fn the_check_places_a_chart_and_names_its_columns() {
    let e = Env::shop();
    // good: the report footer and a break footer
    let good = rep(r#"{"chart":"bar","x":"STATUS","y":["AMOUNT"]}"#, r#""breaks":[{"field":"CUSTOMER","footer":[{"chart":"pie","x":"STATUS","y":["AMOUNT"]}]}],"#);
    assert_eq!(codes(&problems(&e, &good)), Vec::<&str>::new(), "{:?}", problems(&e, &good));
    // wrong band: the detail, a header, the page bands
    for (more, band) in [(r#""detail":[{"chart":"bar","x":"STATUS","y":["AMOUNT"]}],"#, "detail"), (r#""report_header":[{"chart":"bar","x":"STATUS","y":["AMOUNT"]}],"#, "report header"), (r#""page_footer":[{"chart":"bar","x":"STATUS","y":["AMOUNT"]}],"#, "page footer")] {
        let p = problems(&e, &rep("", more));
        assert_eq!(codes(&p), ["report.chart_band"], "{:?}", p);
        assert!(p[0].message.contains(band), "{}", p[0].message);
        assert_eq!(p[0].at.last().map(String::as_str), Some("chart"));
    }
    let p = problems(&e, &rep("", r#""breaks":[{"field":"CUSTOMER","header":[{"chart":"bar","x":"STATUS","y":["AMOUNT"]}]}],"#));
    assert_eq!(codes(&p), ["report.chart_band"]);
    // the type
    let p = problems(&e, &rep(r#"{"chart":"donut","x":"STATUS","y":["AMOUNT"]}"#, ""));
    assert_eq!(codes(&p), ["report.chart_type"]);
    assert!(p[0].message.contains("donut") && p[0].message.contains("bar, line, area, pie, scatter"));
    let p = problems(&e, &rep(r#"{"chart":"treemap","x":"STATUS","y":["AMOUNT"]}"#, ""));
    assert_eq!(codes(&p), ["report.chart_type"]);
    // the columns
    let p = problems(&e, &rep(r#"{"chart":"bar","x":"STATUS","y":["STATUS"]}"#, ""));
    assert_eq!(codes(&p), ["chart.not_number"]);
    assert!(p[0].message.contains("STATUS"));
    let p = problems(&e, &rep(r#"{"chart":"bar","x":"ITEM","y":["AMOUNT"]}"#, ""));
    assert_eq!(codes(&p), ["chart.many"]);
    let p = problems(&e, &rep(r#"{"chart":"bar","x":"STATUS","y":["QTY"],"series_by":"ITEM"}"#, ""));
    assert_eq!(codes(&p), ["chart.many", "chart.many"]);
    let p = problems(&e, &rep(r#"{"chart":"bar","x":"STATSU","y":["AMOUNT"]}"#, ""));
    assert_eq!(codes(&p), ["report.unknown_column"]);
    assert!(p[0].fix.as_deref().unwrap_or("").contains("STATUS"), "{:?}", p[0].fix);
    let p = problems(&e, &rep(r#"{"chart":"scatter","x":"STATUS","y":["AMOUNT"]}"#, ""));
    assert_eq!(codes(&p), ["chart.not_number"]);
    // a pie with two y columns is a warning, not a refusal
    let p = problems(&e, &rep(r#"{"chart":"pie","x":"STATUS","y":["AMOUNT","AMOUNT"]}"#, ""));
    assert!(codes(&p).is_empty() && p.iter().any(|x| x.warning && x.code == "report.chart_y"), "{:?}", p);
}

#[test]
fn a_report_without_a_chart_has_no_chart_style_in_its_page() {
    let e = Env::shop();
    let d = e.default_doc("CUSTOMERS", &OpenHost);
    assert!(charts(&d).is_empty());
    let h = html::render(&d);
    assert!(!h.contains("<svg") && !h.contains("figure.chart"));
}
