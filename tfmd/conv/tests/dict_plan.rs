// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Importing an SD dictionary (query design section 9, the catalog rework, the owner's decision of
//! 24 Nov 2026) into a real database: the field types from the conversions, the data converted to
//! match, one stored field per position (the others computed views), groups, computed fields
//! marked for review, ref suggestions, phrases listed, a report (text and JSON), and the dry run.
//!
//! The variants are derived from the `dict` fixture IN MEMORY: its imported items are copied and
//! items are added (no new binary fixture is made: the hashed-file writer is the old system's).

use conv::dict::plan;
use conv::import::{import, Encoding, Imported};
use conv::{report, write_file, IMPORT_KS};
use crypto::SecretKey;
use db::Database;
use std::ffi::OsStr;
use std::path::PathBuf;
use store::{Direction, Reader};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../cleanroom/modules/conv/oracle/inputs")).join(name)
}

fn load(name: &str) -> Imported {
    import(OsStr::new(fixture(name).as_os_str()), Encoding::Utf8).unwrap()
}

fn item(fields: &[&str]) -> Vec<u8> {
    fields.join("\u{1d}").into_bytes()
}

fn rec(fields: &[&str]) -> Vec<u8> {
    fields.join("\u{1d}").into_bytes()
}

fn temp(tag: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let p = std::env::temp_dir().join(format!("tfmd-convdict-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// The SD day number of a civil date.
fn sd_day(y: i64, m: i64, d: i64) -> String {
    (catalog::value::days_from_civil(y, m, d) - catalog::value::days_from_civil(1967, 12, 31)).to_string()
}

/// The `dict` fixture's items plus more, and a data file that fits them.
fn variant() -> (Imported, Imported) {
    let mut dict = load("dict");
    let more: Vec<(&str, Vec<u8>)> = vec![
        ("DT", item(&["D", "3", "D2/", "Date", "10R", "S"])),
        ("TM", item(&["D", "4", "MT", "Time", "8L", "S"])),
        // three more items on position 2: a different heading (a view), an identical one (a duplicate)
        ("AMT2", item(&["D", "2", "MD2", "Amount again", "9R", "M", "LINES"])),
        ("AMT3", item(&["D", "2", "MD2", "Amount", "10R", "M", "LINES"])),
        ("PREC", item(&["D", "5", "MD3", "Precise", "9R", "S"])),
        ("QTY", item(&["D", "6", "", "Qty", "5R", "M", "LINES"])),
        ("TOTAL", item(&["D", "7", "", "Total", "5R", "S"])),
        ("CUST-NO", item(&["D", "8", "MCU", "Customer", "6L", "S"])),
        ("ODD", item(&["D", "9", "G1*1", "Odd", "6L", "S"])),
        // position 10: the second item's conversion fits the data, so it is the field
        ("P10A", item(&["D", "10", "", "Plain", "5R", "S"])),
        ("P10B", item(&["D", "10", "MD2", "Fits", "5R", "S"])),
        // position 11: no conversion fits: the first by id is the field
        ("Q1", item(&["D", "11", "MD2", "A", "5L", "S"])),
        ("Q2", item(&["D", "11", "D", "B", "5L", "S"])),
        ("ZERO", item(&["D", "12", "MD0", "Whole", "5R", "S"])),
        ("FOUR", item(&["D", "13", "MD4", "Four", "9R", "S"])),
        // a part of a date is not a date
        ("YEAR", item(&["D", "14", "DY", "Year", "5R", "S"])),
        ("BADPOS", item(&["D", "x", "", "Bad", "5R", "S"])),
        ("WHO", item(&["I", "TRANS(CUSTOMERS, @RECORD<8>, 1, \"X\")", "", "Who", "10L", "S"])),
        ("LATER", item(&["I", "@RECORD<3> + 30", "D", "Later", "10L", "S"])),
        ("CL", item(&["L", "CUST-NO", "CUSTOMERS"])),
        ("MONEY", item(&["PH", "NAME AMT PREC"])),
        ("BIGONE", item(&["PH", "WITH AMT > \"9\""])),
        ("@", item(&["PH", "NAME DT"])),
        ("MISC", item(&["X", "free text"])),
    ];
    for (id, d) in more {
        dict.records.push((id.as_bytes().to_vec(), d));
    }
    dict.records.sort();
    let mut data = load("plain");
    let leap = sd_day(2024, 2, 29);
    let before_zero = sd_day(1967, 12, 30);
    assert_eq!(before_zero, "-1");
    data.records = vec![
        (b"r1".to_vec(), rec(&["Ann", "1050\u{1e}250", "20899", "3600", "12345", "2\u{1e}3", "t", "ab12", "x", "100", "abc", "42", "123456", "1999"])),
        (b"r2".to_vec(), rec(&["Bob", "-5", "-1", "86399", "1", "7", "u", "cd34", "y", "2500", "x", "-7", "5", "2"])),
        (b"r3".to_vec(), rec(&["Cy", "n/a\u{1e}300", "oops", "90000", "", "1\u{1e}2", "v", "", "", "5", "", "4.5", "", ""])),
        // An S item holding several values, and a subvalue in an M item; day 0 and a zero time.
        (b"r4".to_vec(), rec(&["Di\u{1e}Dee", "5\u{1f}6", "0", "0", "0", "1\u{1f}2", "w", "ef56", "z", "", "", "007", "", ""])),
        (b"r5".to_vec(), rec(&["Eve", "", &leap])),
    ];
    (dict, data)
}

struct Imp {
    _dir: PathBuf,
    db: Database,
    plan: conv::dict::Plan,
    outcome: report::Outcome,
}

fn run_variant() -> Imp {
    let (dict, mut data) = variant();
    let mut p = plan("orders", &data, &dict, "DICT");
    data.records = std::mem::take(&mut p.records);
    let dir = temp("v");
    let db = Database::create(&dir.join("d"), &SecretKey::from_bytes(&[5; 32])).unwrap();
    write_file(&db, b"orders", &data, IMPORT_KS).unwrap();
    let outcome = report::apply(db.catalog(), "orders", &p, true);
    Imp { _dir: dir, db, plan: p, outcome }
}

fn raw(i: &Imp, id: &str) -> Vec<String> {
    let rows = i.db.store().range(IMPORT_KS, None, None, Direction::Forward, None).unwrap();
    let (_, d) = rows.iter().find(|(k, _)| k == id.as_bytes()).unwrap();
    String::from_utf8_lossy(d).split('\u{1d}').map(|s| s.to_string()).collect()
}

/// True when any line of the report (review, notes, not created) holds `needle`.
fn has(i: &Imp, needle: &str) -> bool {
    i.plan.review.iter().chain(i.plan.notes.iter()).chain(i.plan.not_created.iter().map(|n| &n.why)).any(|l| l.contains(needle))
}

fn line<'a>(i: &'a Imp, name: &str) -> &'a conv::dict::FieldLine {
    i.plan.fields.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no field {}", name))
}

#[test]
fn types_come_from_conversions_and_the_data_is_converted() {
    let i = run_variant();
    assert!(i.outcome.fatal.is_none() && i.outcome.refused.is_empty(), "{:?} {:?}", i.outcome.fatal, i.outcome.refused);
    let st = i.db.catalog().state();
    let def = st.files["orders"].def.as_ref().unwrap();
    let ty = |n: &str| def.field(n).unwrap_or_else(|| panic!("no field {}", n)).ty.name();
    assert_eq!(ty("AMT"), "number(2)");
    assert_eq!(ty("PREC"), "number(3)");
    assert_eq!(ty("DT"), "date");
    assert_eq!(ty("TM"), "time");
    assert_eq!(ty("NAME"), "text");
    assert_eq!(ty("ZERO"), "integer", "MD0 is whole numbers");
    assert_eq!(ty("FOUR"), "number(4)");
    assert_eq!(ty("QTY"), "integer", "no conversion, right-justified, every value a whole number");
    assert_eq!(ty("TOTAL_"), "text","right-justified but the values are words");
    assert_eq!(ty("YEAR_"), "text", "DY is a part of a date, not a date");
    assert_eq!(def.field("YEAR_").unwrap().pattern.as_deref(), Some("legacy conversion: DY"));
    // Scaled integers became decimals, day numbers ISO dates, seconds times.
    assert_eq!(raw(&i, "r1")[1], "10.50\u{1e}2.50");
    // (the stored forms: a date YYYYMMDD, a time HHMMSSCC)
    assert_eq!(raw(&i, "r1")[2], "20250320");
    assert_eq!(raw(&i, "r1")[3], "01000000");
    assert_eq!(raw(&i, "r1")[4], "12.345");
    assert_eq!(raw(&i, "r2")[1], "-0.05");
    assert_eq!(raw(&i, "r1")[12], "12.3456", "MD4");
    assert_eq!(raw(&i, "r2")[12], "0.0005");
    assert_eq!(raw(&i, "r4")[11], "7", "MD0: the leading zeros of a whole number go");
    assert_eq!(raw(&i, "r2")[11], "-7");
    assert_eq!(raw(&i, "r1")[9], "1.00", "position 10 is P10B (MD2): 100 is 1.00");
    // Day 0 is 31 December 1967, negative days go before it, the leap day is itself.
    assert_eq!(raw(&i, "r4")[2], "19671231");
    assert_eq!(raw(&i, "r2")[2], "19671230");
    assert_eq!(raw(&i, "r5")[2], "20240229");
    assert_eq!(raw(&i, "r2")[3], "23595900");
    assert_eq!(raw(&i, "r4")[3], "00000000");
    assert_eq!(raw(&i, "r4")[1], "0.05\u{1f}0.06", "subvalues are converted too");
    // What does not fit is left as it was and counted, never turned into something else.
    assert_eq!(raw(&i, "r3")[1], "n/a\u{1e}3.00");
    assert_eq!(raw(&i, "r3")[2], "oops");
    assert_eq!(raw(&i, "r3")[3], "90000", "a time of day beyond 24 hours is not a time");
    assert_eq!(raw(&i, "r3")[11], "4.5", "a decimal in a whole-number field");
    let amt = line(&i, "AMT");
    assert_eq!((amt.converted, amt.kept, amt.invalid), (6, 1, 1));
    assert_eq!((line(&i, "DT").converted, line(&i, "DT").kept), (4, 1));
    assert_eq!((line(&i, "TM").converted, line(&i, "TM").kept), (3, 1));
    assert_eq!((line(&i, "ZERO").converted, line(&i, "ZERO").kept, line(&i, "ZERO").invalid), (3, 1, 1));
    assert!(amt.examples[0].contains("r3"), "{:?}", amt.examples);
    // The check agrees with the counts: every invalid value was counted by the plan.
    let (_, total, _) = i.outcome.check.clone().unwrap();
    assert_eq!(total, i.plan.invalid_total());
    // Fields without a conversion are untouched; every field is described, none enforced.
    assert_eq!(raw(&i, "r1")[0], "Ann");
    assert!(def.fields.iter().all(|f| !f.checked && f.computed.as_ref().is_none_or(|c| c.needs_review)));
    // Width and heading come along; the legacy conversion is kept and flagged.
    assert_eq!(def.field("DT").unwrap().heading.as_deref(), Some("Date"));
    assert_eq!(def.field("DT").unwrap().width, Some(10));
    assert_eq!(def.field("DT").unwrap().pattern.as_deref(), Some("legacy conversion: D2/"));
    assert_eq!(def.field("ODD").unwrap().pattern.as_deref(), Some("legacy conversion: G1*1"));
    assert_eq!(def.field("CUST_NO").unwrap().pattern.as_deref(), Some("upper"));
    assert!(has(&i, "ODD") && has(&i, "G1*1"));
}

#[test]
fn one_stored_field_per_position_and_the_others_are_computed_views() {
    let i = run_variant();
    let st = i.db.catalog().state();
    let def = st.files["orders"].def.as_ref().unwrap();
    // Position 2: AMT, AMT2, AMT3. No conversion fits every value (r3 holds "n/a"): the first by id.
    let at2: Vec<_> = def.fields.iter().filter(|f| f.pos == 2).collect();
    assert_eq!(at2.len(), 1, "the catalog never holds a second stored field on a position");
    assert_eq!(at2[0].name, "AMT");
    assert!(def.fields.iter().filter(|f| f.pos != 0).all(|f| def.fields.iter().filter(|g| g.pos == f.pos).count() == 1));
    // AMT2 differs in heading: a computed view of AMT, needs review, expression = the field's name.
    let v = def.field("AMT2").unwrap();
    let c = v.computed.as_ref().unwrap();
    assert!(c.needs_review && !c.stored && c.expr == "AMT" && c.error.is_none(), "{:?}", c);
    assert_eq!(v.heading.as_deref(), Some("Amount again"));
    assert_eq!(v.ty.name(), "number(2)");
    assert!(i.plan.computed.iter().any(|c| c.name == "AMT2" && c.view_of.as_deref() == Some("AMT") && c.why.contains("kept as a computed view of AMT")));
    // AMT3 is identical in conversion and heading: not created, listed as a duplicate.
    assert!(def.field("AMT3").is_none());
    assert!(i.plan.not_created.iter().any(|n| n.item == "AMT3" && n.why.contains("a duplicate of AMT")), "{:?}", i.plan.not_created);
    // Position 10: P10B's conversion converts every value, so it is the field and P10A its view.
    assert_eq!(def.field("P10B").unwrap().pos, 10);
    assert_eq!(def.field("P10A").unwrap().pos, 0);
    assert!(def.field("P10A").unwrap().computed.is_some());
    assert!(has(&i, "P10B is the field because its conversion \"MD2\" converts all 3 value(s)"), "{:?}", i.plan.notes);
    // Position 11: nothing fits; the first by id (Q1) is the field; Q2's date conversion does not
    // fit a number(2) field, so the view keeps the field's type and the conversion as a legacy pattern.
    assert_eq!(def.field("Q1").unwrap().pos, 11);
    let q2 = def.field("Q2").unwrap();
    assert_eq!((q2.ty.name(), q2.pattern.as_deref()), ("number(2)".to_string(), Some("legacy conversion: D")));
    assert!(has(&i, "Q2 (a view of Q1)"), "{:?}", i.plan.review);
    // A bad position is not created and says why.
    assert!(i.plan.not_created.iter().any(|n| n.item == "BADPOS" && n.why.contains("not a field number")));
}

#[test]
fn names_shapes_and_groups() {
    let i = run_variant();
    let st = i.db.catalog().state();
    let def = st.files["orders"].def.as_ref().unwrap();
    // A keyword and a hyphen cannot be names: renamed, and said so.
    assert!(def.field("TOTAL_").is_some() && def.field("TOTAL").is_none());
    assert!(has(&i, "TOTAL was renamed TOTAL_"), "{:?}", i.plan.review);
    assert!(def.field("CUST_NO").is_some());
    assert!(has(&i, "CUST-NO was renamed CUST_NO"), "{:?}", i.plan.review);
    // S / M from the flag, checked against the data and reported where they disagree.
    assert_eq!(def.field("NAME").unwrap().shape.name(), "single");
    assert!(has(&i, "NAME is single valued (S)") && has(&i, "r4"), "{:?}", i.plan.review);
    let amt = def.field("AMT").unwrap();
    assert_eq!(amt.shape.name(), "multi2", "an M item whose data holds subvalues");
    assert!(has(&i, "AMT is multivalued (M) and 1 record(s) hold subvalues"));
    // The association: AMT and QTY are parallel; the group is made, and listed.
    assert_eq!(amt.group.as_deref(), Some("LINES"));
    assert_eq!(def.field("QTY").unwrap().group.as_deref(), Some("LINES"));
    assert_eq!(i.plan.groups, vec![("LINES".to_string(), vec!["AMT".to_string(), "QTY".to_string()])]);
    // The id's name is not invented; @id is a heading only.
    assert!(has(&i, "@id (position 0)"));
}

/// A multi2 field outside any association becomes the only member of a group named FIELD.ROWS;
/// one inside an association keeps that group; the import never leaves a multi2 field outside a group.
#[test]
fn a_subvalue_field_in_no_association_gets_its_own_group() {
    let (mut dict, mut data) = variant();
    dict.records.push((b"CELLS".to_vec(), item(&["D", "15", "", "Cells", "5L", "M"])));
    // a field already named like the new group's name: the group is renamed, not clashing
    dict.records.push((b"CELLS.ROWS".to_vec(), item(&["D", "16", "", "Other", "5L", "M"])));
    dict.records.sort();
    let mut r6: Vec<&str> = vec![""; 14];
    r6.push("a\u{1f}b\u{1e}c");
    data.records.push((b"r6".to_vec(), rec(&r6)));
    let mut p = plan("orders", &data, &dict, "DICT");
    data.records = std::mem::take(&mut p.records);
    let dir = temp("cells");
    let db = Database::create(&dir.join("d"), &SecretKey::from_bytes(&[5; 32])).unwrap();
    write_file(&db, b"orders", &data, IMPORT_KS).unwrap();
    let outcome = report::apply(db.catalog(), "orders", &p, true);
    let i = Imp { _dir: dir, db, plan: p, outcome };
    let st = i.db.catalog().state();
    let def = st.files["orders"].def.as_ref().unwrap();
    let cells = def.field("CELLS").unwrap();
    assert_eq!(cells.shape.name(), "multi2");
    assert_eq!(cells.group.as_deref(), Some("CELLS_ROWS_"), "CELLS_ROWS (the renamed CELLS.ROWS) is a field's name, so the group takes a trailing _");
    assert!(i.plan.groups.contains(&("CELLS_ROWS_".to_string(), vec!["CELLS".to_string()])), "{:?}", i.plan.groups);
    assert!(has(&i, "CELLS holds subvalues and is in no association"), "{:?}", i.plan.notes);
    // The association's multi2 field is unchanged.
    assert_eq!(def.field("AMT").unwrap().group.as_deref(), Some("LINES"));
    // The rule: no multi2 field outside a group.
    assert!(def.fields.iter().all(|f| f.shape.name() != "multi2" || f.group.is_some()));
    // The data is untouched: values and subvalues are where they were.
    assert_eq!(raw(&i, "r6")[14], "a\u{1f}b\u{1e}c");
}

#[test]
fn i_types_become_computed_fields_needing_review_and_trans_and_links_become_suggestions() {
    let i = run_variant();
    let st = i.db.catalog().state();
    let def = st.files["orders"].def.as_ref().unwrap();
    for n in ["UPNAME", "DBL", "SHORT", "WHO", "LATER"] {
        let f = def.field(n).unwrap_or_else(|| panic!("no computed field {}", n));
        let c = f.computed.as_ref().unwrap();
        assert!(c.needs_review && !c.stored, "{} is virtual and needs review", n);
        assert!(c.source.is_some(), "the SD text is kept");
    }
    assert_eq!(def.field("DBL").unwrap().ty.name(), "number(2)");
    assert_eq!(def.field("LATER").unwrap().ty.name(), "date");
    // The one that compiles, compiled by the E5 compiler; the one that cannot (TRANS) is kept with its error.
    assert!(def.field("UPNAME").unwrap().computed.as_ref().unwrap().error.is_none());
    let who = def.field("WHO").unwrap().computed.as_ref().unwrap();
    assert!(who.error.as_ref().is_some_and(|e| e.contains("TRANS")), "{:?}", who.error);
    assert_eq!(i.outcome.compile["UPNAME"], None);
    assert!(i.outcome.compile["WHO"].as_deref().is_some_and(|e| e.contains("TRANS")));
    // Suggestions, from TRANS and from the L item, applied to nothing.
    let s = &i.plan.suggestions;
    assert!(s.iter().any(|x| x.from == "I-type WHO" && x.file == "CUSTOMERS" && x.field == "CUST_NO"), "{:?}", s);
    assert!(s.iter().any(|x| x.from == "L item CL" && x.field == "CUST_NO"), "{:?}", s);
    assert!(def.fields.iter().all(|f| !f.is_ref()), "nothing was applied");
    // the command a suggestion offers names the reverse in the `_` form: names hold no dot
    for x in s {
        assert!(!x.command.contains("--reverse") || !x.command.split("--reverse ").nth(1).unwrap_or("").split(' ').next().unwrap_or("").contains('.'), "a dotted reverse name in: {}", x.command);
        assert!(x.command.contains("--reverse ORDERS_"), "{}", x.command);
    }
}

#[test]
fn phrases_are_listed_not_created_and_the_rest_is_reported() {
    let i = run_variant();
    let st = i.db.catalog().state();
    let def = st.files["orders"].def.as_ref().unwrap();
    assert!(def.column_lists.is_empty(), "phrases create nothing");
    let nc = |id: &str| i.plan.not_created.iter().find(|n| n.item == id).unwrap_or_else(|| panic!("{} not listed: {:?}", id, i.plan.not_created));
    assert_eq!(nc("MONEY").kind, "PH");
    assert!(nc("MONEY").why.contains("NAME AMT PREC"));
    assert_eq!(nc("BIGONE").kind, "PH");
    assert_eq!(nc("@").kind, "PH");
    assert_eq!(nc("MISC").kind, "X");
    assert_eq!(nc("NOTE").kind, "X");
}

#[test]
fn the_plain_dict_fixture_imports_with_its_report() {
    let dict = load("dict");
    let data = load("plain");
    let p = plan("orders", &data, &dict, "dict");
    assert_eq!(p.summary, "2 field(s), 0 group(s), 3 computed field(s) needing review (0 of them views of a field), 2 item(s) not created, 0 ref suggestion(s)");
    assert!(p.notes.iter().any(|l| l.contains("the association LINES has one multivalued member (AMT)")), "{:?}", p.notes);
    // plain's field 2 holds text where AMT expects scaled integers: all of it is counted.
    let amt = p.fields.iter().find(|f| f.name == "AMT").unwrap();
    assert!(amt.kept > 0 && amt.converted == 0, "{:?}", amt);
    assert!(p.review.iter().any(|l| l.starts_with("AMT:") && l.contains("did not convert")), "{:?}", p.review);
    // ...and left exactly as it was.
    let (before, after): (Vec<_>, Vec<_>) = (data.records.iter().find(|(k, _)| k == b"p1").unwrap().1.clone(), p.records.iter().find(|(k, _)| k == b"p1").unwrap().1.clone());
    assert_eq!(before, after);
    assert_eq!(p.records.len(), data.records.len());
}

#[test]
fn the_text_and_json_reports_say_the_same_things() {
    let i = run_variant();
    let ctx = report::Context { file: "orders", dict_label: "DICT", database: "main", dry_run: false, read: 5, written: 5, skipped: 0, merged: 0, merge_lines: &[] };
    let text = report::text(&i.plan, &i.outcome, &ctx).join("\n");
    assert!(text.contains("AMT pos 2 number(2) multi2 group LINES from AMT: MD2: stored integers become decimals with 2 place(s); display pattern") || text.contains("AMT pos 2 number(2) multi2 group LINES from AMT: MD2"), "{}", text);
    assert!(text.contains("6 converted, 1 kept as is"), "{}", text);
    assert!(text.contains("kept as a computed view of AMT"), "{}", text);
    assert!(text.contains("WHO") && text.contains("does not compile"), "{}", text);
    assert!(text.contains("ref suggestions (none created):") && text.contains("not created:") && text.contains("next steps:"), "{}", text);
    assert!(text.contains("tfmd catalog check orders --db main") && text.contains("tfmd catalog checked orders ") && text.contains(" on --db main"), "{}", text);
    assert!(!text.contains("tfmd catalog check main"), "{}", text);
    let j = report::json(&i.plan, &i.outcome, &ctx);
    let parsed = text::json::parse(&j.to_text()).unwrap();
    use catalog::jx::Get;
    assert_eq!(parsed.str("file"), Some("orders"));
    let arr = |k: &str| match parsed.get(k) {
        Some(text::json::Json::Arr(a)) => a.len(),
        other => panic!("{}: {:?}", k, other),
    };
    assert_eq!(arr("fields"), i.plan.fields.len());
    assert_eq!(arr("computed"), i.plan.computed.len());
    assert_eq!(arr("not_created"), i.plan.not_created.len());
    assert_eq!(arr("suggestions"), i.plan.suggestions.len());
    assert!(arr("next_steps") >= 2);
    assert_eq!(parsed.get("check").unwrap().boolean("estimated"), Some(false));
}

/// What a command printed: (status, standard output, standard error).
fn run_cmd(args: &[&str]) -> (i32, String, String) {
    let a: Vec<Vec<u8>> = args.iter().map(|s| s.as_bytes().to_vec()).collect();
    oslayer::capture::begin(Vec::new(), "test");
    let code = conv::run(&a);
    let (o, e) = oslayer::capture::end();
    (code, String::from_utf8_lossy(&o).into_owned(), String::from_utf8_lossy(&e).into_owned())
}

fn key_file(dir: &std::path::Path) -> String {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let key = dir.join("master.key");
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key).unwrap();
    f.write_all(format!("{}\n", "ab".repeat(32)).as_bytes()).unwrap();
    key.to_str().unwrap().to_string()
}

#[test]
fn a_dry_run_prints_the_report_and_writes_nothing() {
    let dir = temp("dry");
    let (plain, dict) = (fixture("plain"), fixture("dict"));
    let (plain, dict) = (plain.to_str().unwrap(), dict.to_str().unwrap());
    let target = dir.join("never").to_str().unwrap().to_string();
    for args in [vec!["--dict", dict, "--dry-run", plain], vec!["--dict", dict, "--dry-run", plain, &target]] {
        let (code, out, err) = run_cmd(&args);
        assert_eq!(code, 0, "{} {}", out, err);
        assert!(out.contains("dictionary import of plain from") && out.contains("(dry run: nothing was written)"), "{}", out);
        assert!(out.contains("computed fields (all marked needs review):") && out.contains("UPNAME") && out.contains("compiles"), "{}", out);
        assert!(out.contains("not created:") && out.contains("NOTE (X)"), "{}", out);
        assert!(out.contains("catalog check would report"), "{}", out);
    }
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "nothing was written next to the target");
    // the same report as one JSON document
    let (code, out, _) = run_cmd(&["--dict", dict, "--dry-run", "--json", plain]);
    assert_eq!(code, 0);
    let j = text::json::parse(out.trim()).unwrap();
    use catalog::jx::Get;
    assert_eq!(j.boolean("dry_run"), Some(true));
    assert_eq!(j.str("file"), Some("plain"));
    assert_eq!(j.get("check").unwrap().boolean("estimated"), Some(true));
    // a dry run with --file names the file; a missing dictionary is refused
    let (_, out, _) = run_cmd(&["--dict", dict, "--dry-run", "--file", "OLDPLAIN", plain]);
    assert!(out.contains("dictionary import of OLDPLAIN"), "{}", out);
    let (code, _, err) = run_cmd(&["--dict", "/no/such/dict", "--dry-run", plain]);
    assert_eq!(code, 2);
    assert!(err.contains("the dictionary:"), "{}", err);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_real_import_with_a_dictionary_describes_the_file_unchecked() {
    let dir = temp("real");
    let key = key_file(&dir);
    let (plain, dict) = (fixture("plain"), fixture("dict"));
    let (plain, dict) = (plain.to_str().unwrap(), dict.to_str().unwrap());
    let target = dir.join("main").to_str().unwrap().to_string();
    let (code, out, err) = run_cmd(&["--key-file", &key, "--dict", dict, plain, &target]);
    assert_eq!(code, 0, "{} {}", out, err);
    assert!(out.contains("dictionary import of plain from") && !out.contains("dry run"), "{}", out);
    assert!(out.contains("data: read 13, written 13, skipped 0") && out.contains("catalog check: 13 record(s)"), "{}", out);
    // the same dictionary into that database under another name, as one JSON document
    let (code, out, err) = run_cmd(&["--key-file", &key, "--dict", dict, "--json", plain, "--into", &target, "--file", "again"]);
    assert_eq!(code, 0, "{} {}", out, err);
    let j = text::json::parse(out.trim()).unwrap();
    use catalog::jx::Get;
    assert_eq!(j.str("file"), Some("again"));
    assert_eq!(j.get("check").unwrap().boolean("estimated"), Some(false));
    // the database holds the definition, every field unchecked
    let (k, _) = db::master::resolve(Some(std::path::Path::new(&key)), std::path::Path::new(&target), false).unwrap();
    let db = Database::open(std::path::Path::new(&target), &k).unwrap();
    let st = db.catalog().state();
    for f in ["plain", "again"] {
        let def = st.files[f].def.as_ref().unwrap();
        assert!(def.field("AMT").is_some() && def.fields.iter().all(|x| !x.checked));
    }
    let _ = std::fs::remove_dir_all(dir);
}
