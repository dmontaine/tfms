// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Deploying a report: `reports/NAME.report.json` is checked against the catalog and the project's saved
//! queries, and every kind of mistake is a diagnostic that names the file, the line, a stable code and, where
//! there is one, what to write instead.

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
    let dir = PathBuf::from(format!("/tmp/tfmd-studio-rep-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = db::Database::create(&dir.join("t"), &SecretKey::generate()).unwrap();
    let cat = db.catalog().clone();
    let op = |j: &str| {
        cat.apply("tester", "local", &json::parse(j).unwrap()).unwrap_or_else(|e| panic!("{} failed: {}", j, e));
    };
    op(r#"{"op":"create_file","file":"CUSTOMERS"}"#);
    op(r#"{"op":"define_field","file":"CUSTOMERS","name":"NAME","pos":1,"type":"text"}"#);
    op(r#"{"op":"create_file","file":"ORDERS"}"#);
    op(r#"{"op":"define_field","file":"ORDERS","name":"CUSTOMER","pos":1,"type":"ref","ref":{"file":"CUSTOMERS","reverse":"ORDERS_PLACED"}}"#);
    op(r#"{"op":"define_field","file":"ORDERS","name":"ORDER_DATE","pos":2,"type":"date"}"#);
    op(r#"{"op":"define_field","file":"ORDERS","name":"STATUS","pos":3,"type":"text"}"#);
    op(r#"{"op":"define_field","file":"ORDERS","name":"AMOUNT","pos":4,"type":"number(2)"}"#);
    op(r#"{"op":"define_field","file":"ORDERS","name":"ITEM","pos":5,"type":"text","shape":"multi","group":"LINES"}"#);
    op(r#"{"op":"define_field","file":"ORDERS","name":"QTY","pos":6,"type":"integer","shape":"multi","group":"LINES"}"#);
    op(r#"{"op":"define_field","file":"ORDERS","name":"PRICE","pos":7,"type":"number(2)","shape":"multi","group":"LINES"}"#);
    op(r#"{"op":"define_field","file":"ORDERS","name":"TAG","pos":8,"type":"text","shape":"multi","group":"NOTES"}"#);
    op(r#"{"op":"define_field","file":"ORDERS","name":"NQTY","pos":9,"type":"integer","shape":"multi","group":"NOTES"}"#);
    Shop { dir, _db: db, cat }
}

const QUERY: &str = r#"{"tfmd":1,"title":"Orders","params":[{"name":"min","type":"number"}],
"tree":{"verb":"list","file":"ORDERS","columns":[{"expr":{"path":["CUSTOMER","NAME"]},"as":"CUSTOMER"},{"expr":{"path":["ORDER_DATE"]},"as":"DATE"},{"expr":{"path":["STATUS"]}},{"expr":{"path":["AMOUNT"]}},{"expr":{"path":["LINES","ITEM"]},"as":"ITEM"},{"expr":{"path":["LINES","QTY"]},"as":"QTY"},{"expr":{"path":["LINES","PRICE"]},"as":"PRICE"},{"expr":{"path":["NOTES","TAG"]},"as":"TAG"},{"expr":{"path":["NOTES","NQTY"]},"as":"NQTY"}],
"where":{"test":{"quant":"any","expr":{"path":["AMOUNT"]},"op":">=","value":{"param":"min"}}}}}"#;

/// A good report, one key to a line so a diagnostic's line says where.
const BASE: &str = r##"{
"tfmd":1,
"title":"Orders",
"data":{"query":"orders"},
"params":[{"name":"min","type":"number","default":0}],
"computed":[{"name":"LINE_TOTAL","expr":"QTY * PRICE","decimals":2}],
"page_header":[{"text":"{title}"},{"page":true}],
"breaks":[{"field":"CUSTOMER","header":[{"text":"{CUSTOMER}"}],"footer":[{"aggregate":{"fn":"sum","field":"AMOUNT"},"decimals":2,"thousands":true}]}],
"detail":[{"field":"ID"},{"field":"DATE","format":"dd mmm yyyy"},{"field":"AMOUNT"},{"aggregate":{"fn":"running","field":"AMOUNT"}}],
"nested":[{"group":"LINES","detail":[{"field":"ITEM"},{"field":"QTY"},{"formula":"QTY * PRICE"},{"field":"LINE_TOTAL"}],"footer":[{"aggregate":{"fn":"sum","field":"LINE_TOTAL"}}]}],
"report_footer":[{"text":"{count} orders, {:min} min"}]
}"##;

fn check(report: &str, with_catalog: bool) -> Vec<Diag> {
    let s = shop();
    let files = vec![
        ProjectFile { kind: "query".into(), name: "orders".into(), text: QUERY.into() },
        ProjectFile { kind: "report".into(), name: "r".into(), text: report.into() },
    ];
    let st = s.cat.state();
    let r = studio::check_project(&[], &files, &[], if with_catalog { Some(&st) } else { None }).unwrap();
    r.diags.into_iter().filter(|d| d.file == "reports/r.report.json").collect()
}

fn mutate(from: &str, to: &str) -> String {
    assert!(BASE.matches(from).count() == 1, "the base has {:?} {} times", from, BASE.matches(from).count());
    BASE.replace(from, to)
}

fn codes(ds: &[Diag]) -> Vec<&'static str> {
    ds.iter().filter(|d| d.is_error()).map(|d| d.code).collect()
}

#[test]
fn a_good_report_deploys_clean() {
    let ds = check(BASE, true);
    assert!(ds.is_empty(), "{:?}", ds.iter().map(|d| d.text()).collect::<Vec<_>>());
}

#[test]
fn a_report_is_a_deployable_kind_of_file() {
    assert!(programs::deploy::JSON_KINDS.iter().any(|(k, suffix, dir)| *k == "report" && *suffix == ".report.json" && *dir == "reports"));
    assert_eq!(programs::deploy::classify_project_path("reports/orders.report.json").unwrap(), ("report", "orders".to_string()));
    assert_eq!(programs::deploy::classify_project_path("forms/orders.report.json").unwrap_err().0, "project.misplaced");
    assert_eq!(programs::deploy::classify_project_path("reports/Orders.report.json").unwrap_err().0, "project.bad_name");
    assert!(studio::formats::KINDS.contains(&"report"));
    assert_eq!(studio::formats::kind_of_schema_file("report-1.json"), Some("report"));
}

#[test]
fn every_mistake_is_a_deploy_error_that_names_it() {
    // (the text to change, what to put there, the code that must come back, a word its message holds)
    let cases: &[(&str, &str, &str, &str)] = &[
        (r#""query":"orders""#, r#""query":"ordres""#, "report.unknown_query", "ordres"),
        (r#""data":{"query":"orders"}"#, r#""data":{"tree":{"verb":"list","file":"NOPE"}}"#, "report.query_invalid", "NOPE"),
        (r#""data":{"query":"orders"}"#, r#""data":{"tree":{"verb":"count","file":"ORDERS"}}"#, "report.query_verb", "LIST"),
        (r#"{"field":"ID"}"#, r#"{"field":"IDD"}"#, "report.unknown_column", "IDD"),
        (r#""field":"CUSTOMER","header""#, r#""field":"CUSTOMERS","header""#, "report.unknown_column", "CUSTOMERS"),
        (r#"{"field":"AMOUNT"},{"aggregate""#, r#"{"field":"AMOUNTT"},{"aggregate""#, "report.unknown_column", "AMOUNTT"),
        (r#""field":"CUSTOMER","header""#, r#""field":"ITEM","header""#, "report.break_many", "ITEM"),
        (r#""field":"CUSTOMER","header""#, r#""field":"AMOUNT","natural":true,"header""#, "report.natural_not_text", "AMOUNT"),
        (r#""breaks":[{"field":"CUSTOMER","#, r#""breaks":[{"field":"CUSTOMER"},{"field":"CUSTOMER","#, "report.break_duplicate", "CUSTOMER"),
        (r##"{"aggregate":{"fn":"sum","field":"AMOUNT"},"decimals":2,"thousands":true}"##, r#"{"aggregate":{"fn":"sum","field":"STATUS"}}"#, "report.aggregate_text", "STATUS"),
        (r#"{"fn":"sum","field":"AMOUNT"},"decimals""#, r#"{"fn":"sum"},"decimals""#, "report.aggregate_field", "sum"),
        (r#""report_footer":["#, r#""report_footer":[{"aggregate":{"fn":"running","field":"AMOUNT"}},"#, "report.running_scope", "detail"),
        (r#""group":"LINES""#, r#""group":"LINEZ""#, "report.nested_group", "LINEZ"),
        (r#"{"field":"ITEM"}"#, r#"{"field":"TAG"}"#, "report.nested_column", "TAG"),
        (r#""expr":"QTY * PRICE","decimals""#, r#""expr":"QTY *","decimals""#, "report.formula", "ends where a value was expected"),
        (r#""expr":"QTY * PRICE","decimals""#, r#""expr":"QTY * NQTY","decimals""#, "report.formula_groups", "different groups"),
        (r#"{"formula":"QTY * PRICE"}"#, r#"{"formula":"STATUS * 2"}"#, "report.formula", "STATUS"),
        (r#"{"formula":"QTY * PRICE"}"#, r#"{"formula":"QTY * :nope"}"#, "report.unknown_param", "nope"),
        (r#"{"formula":"QTY * PRICE"}"#, r#"{"formula":"QTY * ZZ"}"#, "report.unknown_column", "ZZ"),
        (r#"{"text":"{count} orders, {:min} min"}"#, r#"{"text":"{:nope}"}"#, "report.unknown_param", "nope"),
        (r#"{"text":"{count} orders, {:min} min"}"#, r#"{"text":"{unclosed"}"#, "report.interpolation", "not closed"),
        (r#"{"text":"{count} orders, {:min} min"}"#, r#"{"text":"page {page}"}"#, "report.page_outside", "page header"),
        (r#"{"field":"ID"}"#, r#"{"page":true}"#, "report.page_outside", "page"),
        (r#"{"text":"{title}"}"#, r#"{"field":"ID"}"#, "report.page_band_column", "page header"),
        (r#"{"text":"{CUSTOMER}"}"#, r#"{"text":"{CUSTOMERX}"}"#, "report.unknown_column", "CUSTOMERX"),
        (r#"{"field":"AMOUNT"},{"aggregate""#, r#"{"field":"AMOUNT","format":"abc"},{"aggregate""#, "report.format", "not a named format"),
        (r#""format":"dd mmm yyyy""#, r#""format":"time.short""#, "report.format", "time.short"),
        (r#""format":"dd mmm yyyy""#, r#""format":"hh:mm""#, "report.format", "time word"),
        (r#""format":"dd mmm yyyy""#, r#""decimals":2"#, "report.format", "for numbers"),
        // a mask string is refused, with the options named
        (r#""format":"dd mmm yyyy""#, r#""format":"DD MMM YYYY""#, "report.mask_string", "decimals"),
        (r#""format":"dd mmm yyyy""#, r##""format":"#,##0.00""##, "report.mask_string", "thousands"),
        (r#"{"field":"AMOUNT"},{"aggregate""#, r##"{"field":"AMOUNT","format":"#,##0.00"},{"aggregate""##, "report.mask_string", "currency"),
        (r#"{"text":"{count} orders, {:min} min"}"#, r##"{"text":"{AMOUNT|#,##0.00}"}"##, "report.mask_string", "negative"),
        (r#"{"text":"{CUSTOMER}"}"#, r#"{"text":"{CUSTOMER}","format":"upper"}"#, "report.format", "inside the braces"),
        (r#"{"field":"ID"}"#, r#"{"field":"ID","width":60},{"field":"STATUS","width":60}"#, "report.width", "120"),
        (r#""params":[{"name":"min","type":"number","default":0}]"#, r#""params":[{"name":"min","type":"number","default":0},{"name":"min","type":"number"}]"#, "report.duplicate_param", "min"),
        (r#""default":0}"#, r#""default":"abc"}"#, "report.param_default", "abc"),
        (r#""name":"LINE_TOTAL""#, r#""name":"AMOUNT""#, "report.duplicate_name", "AMOUNT"),
        (r#"{"text":"{count} orders, {:min} min"}"#, r#"{"text":"{sum(STATUS)}"}"#, "report.aggregate_text", "STATUS"),
        (r#"{"text":"{count} orders, {:min} min"}"#, r#"{"text":"{AMOUNT|abc}"}"#, "report.format", "number"),
    ];
    for (from, to, code, word) in cases {
        let ds = check(&mutate(from, to), true);
        let hit = ds.iter().find(|d| d.code == *code && d.is_error());
        let Some(d) = hit else { panic!("{} -> {}: wanted {}, got {:?}", from, to, code, ds.iter().map(|d| d.text()).collect::<Vec<_>>()) };
        assert!(d.message.contains(word), "{}: {:?} should say {:?}", code, d.message, word);
        assert!(d.line >= 1 && d.column >= 1 && d.file == "reports/r.report.json", "{:?}", d);
    }
}

#[test]
fn a_diagnostic_points_at_the_line_of_the_mistake_and_offers_the_name() {
    let ds = check(&mutate(r#"{"field":"ID"}"#, r#"{"field":"IDD"}"#), true);
    let d = ds.iter().find(|d| d.code == "report.unknown_column").unwrap();
    let want = BASE.lines().position(|l| l.starts_with("\"detail\"")).unwrap() as u32 + 1;
    assert_eq!(d.line, want, "{:?}", d);
    assert!(d.fix.as_deref().unwrap_or("").contains("did you mean ID"), "{:?}", d.fix);
    // a saved query that is not there offers the one that is
    let ds = check(&mutate(r#""query":"orders""#, r#""query":"ordres""#), true);
    let d = ds.iter().find(|d| d.code == "report.unknown_query").unwrap();
    assert!(d.fix.as_deref().unwrap_or("").contains("orders"), "{:?}", d.fix);
    // a nested group that is not there offers the one that is
    let ds = check(&mutate(r#""group":"LINES""#, r#""group":"LINEZ""#), true);
    let d = ds.iter().find(|d| d.code == "report.nested_group").unwrap();
    assert!(d.message.contains("LINES") && d.fix.as_deref().unwrap_or("").contains("LINES"), "{:?}", d);
}

#[test]
fn an_unused_parameter_is_a_warning_and_the_others_do_not_deploy_it_as_an_error() {
    let ds = check(&mutate(r#""params":[{"name":"min","type":"number","default":0}]"#, r#""params":[{"name":"min","type":"number","default":0},{"name":"zzz","type":"text"}]"#), true);
    let d = ds.iter().find(|d| d.code == "report.param_unused").expect("a warning");
    assert!(!d.is_error() && d.message.contains("zzz"), "{:?}", d);
    assert!(codes(&ds).is_empty(), "{:?}", ds);
}

#[test]
fn a_nested_group_the_query_does_not_return_is_refused() {
    let r = mutate(r#""data":{"query":"orders"}"#, r#""data":{"tree":{"verb":"list","file":"ORDERS","columns":[{"expr":{"path":["AMOUNT"]}}]}}"#);
    let ds = check(&r, true);
    assert!(ds.iter().any(|d| d.code == "report.nested_group" && d.message.contains("returns no column of group LINES")), "{:?}", ds.iter().map(|d| d.text()).collect::<Vec<_>>());
}

#[test]
fn the_shape_is_checked_first_and_without_a_catalog_only_the_shape_is() {
    let ds = check(&mutate(r#""fn":"sum","field":"AMOUNT"}"#, r#""fn":"median","field":"AMOUNT"}"#), true);
    let d = ds.iter().find(|d| d.code == "format.enum").expect("the shape");
    assert!(d.message.contains("median"), "{:?}", d);
    let ds = check(&mutate(r#"{"field":"ID"}"#, r#"{"field":"IDD"}"#), false);
    assert!(codes(&ds).is_empty(), "no catalog: nothing to check the names against");
    let ds = check(&mutate(r#""title":"Orders","#, ""), false);
    assert!(ds.iter().any(|d| d.code == "format.missing_key" && d.message.contains("title")), "{:?}", ds);
}
