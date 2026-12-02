// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! E2b in the engine: one collation (SORTKEY) for BY, WHERE and text indexes; NFC record ids;
//! display-width columns in the text renderer; the index format version and its rebuild.

mod common;

use common::*;
use store::{Direction, Reader};

const CORPUS: &[&str] = &[
    "apple", "Apple", "APPLE", "apple pie", "Äpfel", "apfel", "Zebra", "zebra", "éclair", "eclair", "Eclair", "e\u{301}clair", "日本語", "中文", "한국어", "😀",
    "😀😀", "ß", "ss", "straße", "Strasse", "ø", "o", "z", "æ", "ae", "a\u{301}", "10", "9", "-", " ", "O'Brien", "OBrien", "ａｂｃ", "e\u{301}\u{323}", "ẹ\u{301}",
];

fn words() -> Env {
    let e = Env::empty();
    e.op(r#"{"op":"create_file","file":"WORDS"}"#);
    e.op(r#"{"op":"define_field","file":"WORDS","name":"NAME","pos":1,"type":"text","indexed":true}"#);
    let recs: Vec<(String, Vec<u8>)> = CORPUS.iter().enumerate().map(|(i, w)| (format!("w{:02}", i), rec(&[w]))).collect();
    e.put("WORDS", &recs);
    e
}

/// The ids in index key order (the index of NAME read by a plain range scan).
fn index_order(e: &Env) -> Vec<String> {
    let st = e.cat.state();
    let fid = st.files["WORDS"].def.as_ref().unwrap().field("NAME").unwrap().id;
    let spec = st.ready_index("WORDS", fid).expect("a ready index on NAME");
    let snap = e.db.store().snapshot().unwrap();
    snap.range(spec.ks, None, None, Direction::Forward, None)
        .unwrap()
        .into_iter()
        .map(|(k, _)| String::from_utf8(catalog::decode_index_key(&k).unwrap().1).unwrap())
        .collect()
}

fn expected_by() -> Vec<String> {
    let mut v: Vec<(Vec<u8>, String)> = CORPUS.iter().enumerate().map(|(i, w)| (text::collate::sortkey(w), format!("w{:02}", i))).collect();
    v.sort();
    v.into_iter().map(|x| x.1).collect()
}

#[test]
fn by_order_equals_an_index_range_scan_for_mixed_scripts() {
    let e = words();
    let by = ids(&e.q("LIST WORDS NAME BY NAME"));
    assert_eq!(by, expected_by(), "BY is the SORTKEY order");
    assert_eq!(by, index_order(&e), "an index range scan agrees with BY");
    let desc = ids(&e.q("LIST WORDS NAME BY NAME DESC"));
    // descending is the exact reverse except that ties (equal keys) keep id order
    let mut rev = by.clone();
    rev.reverse();
    let keyof = |id: &String| text::collate::sortkey(CORPUS[id[1..].parse::<usize>().unwrap()]);
    assert_eq!(desc.iter().map(keyof).collect::<Vec<_>>(), rev.iter().map(keyof).collect::<Vec<_>>());
    // spot checks of the collation itself: accents and case sit beside their letters, not after z
    let pos = |w: &str| by.iter().position(|id| CORPUS[id[1..].parse::<usize>().unwrap()] == w).unwrap();
    assert!(pos("apple") < pos("Apple"), "lower case before upper case of the same letters");
    assert!(pos("apfel") < pos("Äpfel") && pos("Äpfel") < pos("Zebra"), "Ä sorts beside A, not after Z");
    assert!(pos("eclair") < pos("éclair") && pos("éclair") < pos("zebra"));
    assert!(pos("Zebra") < pos("日本語"), "Latin before Han");
}

#[test]
fn with_ranges_agree_with_by() {
    let e = words();
    let order = expected_by();
    let name = |id: &String| CORPUS[id[1..].parse::<usize>().unwrap()];
    for (lo, hi) in [("a", "b"), ("e", "f"), ("Apple", "Zebra"), ("é", "z"), ("日", "한")] {
        let (klo, khi) = (text::collate::sortkey(lo), text::collate::sortkey(hi));
        let want: Vec<String> = order.iter().filter(|id| { let k = text::collate::sortkey(name(id)); k >= klo && k < khi }).cloned().collect();
        let got = ids(&e.q(&format!("LIST WORDS NAME WHERE NAME >= \"{}\" AND NAME < \"{}\" BY NAME", lo, hi)));
        assert_eq!(got, want, "range [{lo}, {hi})");
        let between = ids(&e.q(&format!("LIST WORDS NAME WHERE NAME BETWEEN \"{}\" AND \"{}\" BY NAME", lo, hi)));
        let want_b: Vec<String> = order.iter().filter(|id| { let k = text::collate::sortkey(name(id)); k >= klo && k <= khi }).cloned().collect();
        assert_eq!(between, want_b, "between {lo} {hi}");
    }
    // greater / less than one value
    let m = text::collate::sortkey("m");
    let want: Vec<String> = order.iter().filter(|id| text::collate::sortkey(name(id)) > m).cloned().collect();
    assert_eq!(ids(&e.q("LIST WORDS NAME WHERE NAME > \"m\" BY NAME")), want);
    // two spellings of one text are equal under the collation (with and without the index)
    let got = ids(&e.q("LIST WORDS NAME WHERE NAME = \"éclair\" BY NAME"));
    assert_eq!(got.len(), 2, "NFC and NFD spellings of éclair: {:?}", got);
}

#[test]
fn an_old_format_index_is_detected_and_rebuilt_on_open_with_a_log_line() {
    let e = words();
    // make the index what an older version wrote: raw text bytes as keys, and no format stamp
    let st = e.cat.state();
    let meta = &st.files["WORDS"];
    let fid = meta.def.as_ref().unwrap().field("NAME").unwrap().id;
    let spec = st.ready_index("WORDS", fid).unwrap();
    {
        let mut s = e.db.session();
        s.begin();
        let snap = e.db.store().snapshot().unwrap();
        for (k, _) in snap.range(spec.ks, None, None, Direction::Forward, None).unwrap() {
            s.put_raw(spec.ks, &k, None).unwrap();
        }
        for (i, w) in CORPUS.iter().enumerate() {
            let entry = catalog::value::valid_entry(w.as_bytes());
            s.put_raw(spec.ks, &txn::index_key(&entry, format!("w{:02}", i).as_bytes()), Some(&[])).unwrap();
        }
        // the catalog's state without a recorded text index format (as a database made before the collation has it)
        let version = catalog::state::read_version(&snap.as_ref()).unwrap();
        s.put_raw(store::ks::CATALOG_STATE, b"state", Some(format!("{{\"kind\":\"catalog-state/1\",\"version\":{}}}", version).as_bytes())).unwrap();
        s.commit().unwrap();
    }
    assert!(!e.cat.verify_indexes("WORDS").unwrap().is_empty(), "verify-indexes sees the old keys");
    assert!(e.cat.verify_indexes("WORDS").unwrap()[0].contains("old key format"), "and names the old format");
    // opening the database again (a new Catalog on the same store) rebuilds, and says so
    let c2 = catalog::Catalog::attach(e.db.txn()).unwrap();
    let notes = c2.notices.lock().unwrap().clone();
    assert_eq!(notes.len(), 1, "one log line: {:?}", notes);
    assert!(notes[0].contains("old key format") && notes[0].contains("WORDS.NAME"), "{}", notes[0]);
    assert!(c2.verify_indexes("WORDS").unwrap().is_empty(), "{:?}", c2.verify_indexes("WORDS"));
    assert_eq!(index_order(&e), expected_by());
    assert_eq!(catalog::state::read_index_format(&e.db.store().snapshot().unwrap().as_ref()).unwrap(), catalog::state::INDEX_FORMAT);
    // a second open finds the format current and does nothing
    let c3 = catalog::Catalog::attach(e.db.txn()).unwrap();
    assert!(c3.notices.lock().unwrap().is_empty());
}

#[test]
fn ids_are_nfc_and_either_spelling_finds_the_one_record() {
    let e = words();
    let ks = e.ks("WORDS");
    let nfd = "e\u{301}";
    let nfc = "\u{e9}";
    {
        let mut s = e.db.session();
        s.write(ks, nfd.as_bytes(), &rec(&["one"])).unwrap();
        s.write(ks, nfc.as_bytes(), &rec(&["two"])).unwrap();
        assert_eq!(s.read(ks, nfd.as_bytes()).unwrap(), Some(rec(&["two"])));
        assert_eq!(s.read(ks, nfc.as_bytes()).unwrap(), Some(rec(&["two"])));
    }
    let keys: Vec<Vec<u8>> = e.db.store().range(ks, Some(b"\xc3"), None, Direction::Forward, None).unwrap().into_iter().map(|p| p.0).collect();
    assert_eq!(keys, vec![nfc.as_bytes().to_vec()], "one record, stored under the NFC spelling");
    // a query that names the id in either spelling finds it
    assert_eq!(ids(&e.q(&format!("LIST WORDS \"{}\" NAME", nfd))), vec![nfc.to_string()]);
    assert_eq!(ids(&e.q(&format!("LIST WORDS \"{}\" NAME", nfc))), vec![nfc.to_string()]);
    {
        let mut s = e.db.session();
        s.delete(ks, nfd.as_bytes()).unwrap();
        assert_eq!(s.read(ks, nfc.as_bytes()).unwrap(), None, "deleting by the other spelling deletes the record");
    }
}

#[test]
fn a_stored_nfd_id_is_reported_by_the_check_and_still_found_by_both_spellings() {
    let e = words();
    let ks = e.ks("WORDS");
    let nfd = "re\u{301}sume\u{301}";
    let nfc = "r\u{e9}sum\u{e9}";
    {
        // an id written before ids were normalised: raw, around the session's rule
        let mut s = e.db.session();
        s.put_raw(ks, nfd.as_bytes(), Some(&rec(&["old"]))).unwrap();
    }
    let report = e.cat.check_ids().unwrap();
    assert_eq!(report.len(), 1, "{:?}", report);
    assert!(report[0].starts_with("WORDS: id ") && report[0].contains("not in NFC"), "{}", report[0]);
    let mut s = e.db.session();
    assert_eq!(s.read(ks, nfc.as_bytes()).unwrap(), Some(rec(&["old"])), "read by the NFC spelling");
    assert_eq!(s.read(ks, nfd.as_bytes()).unwrap(), Some(rec(&["old"])), "read by the stored spelling");
    // a write by either spelling updates that record; no second one appears and nothing is renamed
    s.write(ks, nfc.as_bytes(), &rec(&["new"])).unwrap();
    let n = e.db.store().range(ks, Some(b"r"), Some(b"s"), Direction::Forward, None).unwrap();
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].0, nfd.as_bytes().to_vec(), "the stored id is untouched");
    assert_eq!(e.cat.check_ids().unwrap().len(), 1);
    assert_eq!(ids(&e.q(&format!("LIST WORDS \"{}\" NAME", nfc))), vec![nfd.to_string()]);
}

#[test]
fn the_text_table_never_splits_a_total_wider_than_its_column() {
    use query::result::{ColMeta, ResultSet, Subtotal, Total};
    let col = |n: &str, ty: &str| ColMeta { name: n.into(), heading: n.into(), ty: ty.into(), many: false };
    let cell = |s: &str| query::eval::Cell::Text(s.into());
    let rs = ResultSet {
        columns: vec![col("NAME", "text"), col("AMOUNT", "number(2)")],
        rows: vec![vec![cell("a"), cell("188.11")], vec![cell("b"), cell("1692.99")]],
        row_count: 2,
        totals: vec![Total { column: 1, func: "sum", value: "123456789.10".into() }],
        subtotals: vec![Subtotal { after_row: 1, key: "all".into(), values: vec![Total { column: 1, func: "sum", value: "1881.10".into() }] }],
        ..Default::default()
    };
    // a width far too small for the table: the number is shown whole on one line, never cut into pieces
    for width in [10, 20, 80] {
        let t = rs.to_text(width);
        assert!(t.contains("123456789.10"), "width {}: the total was split:\n{}", width, t);
        assert!(t.contains("1881.10") && t.contains("1692.99") && t.contains("188.11"), "width {}:\n{}", width, t);
        let total_line = t.lines().find(|l| l.starts_with("TOTAL")).unwrap();
        assert!(total_line.trim_end().ends_with("123456789.10"), "{}", t);
    }
}

#[test]
fn every_word_the_catalog_refuses_as_a_name_for_the_query_parser_is_a_word_the_parser_refuses() {
    for w in catalog::model::REMOVED_QUERY_WORDS {
        assert!(query::parse::removed_keyword(w).is_some(), "{} is refused as a name but the parser accepts it", w);
    }
}

#[test]
fn check_ids_reports_every_breach_of_the_one_id_rule_a_tab_and_a_leading_or_trailing_space_alike() {
    let e = words();
    let ks = e.ks("WORDS");
    {
        let mut s = e.db.session();
        for id in ["tab\there", " lead", "trail ", "fine id"] {
            s.put_raw(ks, id.as_bytes(), Some(&rec(&["x"]))).unwrap();
        }
    }
    let report = e.cat.check_ids().unwrap();
    assert_eq!(report.len(), 3, "{:?}", report);
    assert!(report.iter().any(|l| l.contains("tab") && l.contains("breaks the id rules")), "{:?}", report);
    assert!(report.iter().any(|l| l.contains("lead") && l.contains("start with a space")), "{:?}", report);
    assert!(report.iter().any(|l| l.contains("trail") && l.contains("end with a space")), "{:?}", report);
}

#[test]
fn the_text_renderer_aligns_a_cjk_column_by_display_width() {
    let e = Env::empty();
    e.op(r#"{"op":"create_file","file":"PEOPLE"}"#);
    e.op(r#"{"op":"define_field","file":"PEOPLE","name":"NAME","pos":1,"type":"text"}"#);
    e.op(r#"{"op":"define_field","file":"PEOPLE","name":"CITY","pos":2,"type":"text"}"#);
    e.one("PEOPLE", "p1", &["日本語", "Oslo"]);
    e.one("PEOPLE", "p2", &["abcdef", "Tokyo"]);
    e.one("PEOPLE", "p3", &["cafe\u{301}", "Paris"]);
    let t = e.q("LIST PEOPLE NAME CITY BY NAME").to_text(100);
    let lines: Vec<&str> = t.lines().collect();
    // the display column at which each city starts: the width of everything before it
    let mut cols: Vec<usize> = Vec::new();
    for city in ["Oslo", "Tokyo", "Paris"] {
        let l = lines.iter().find(|l| l.contains(city)).unwrap_or_else(|| panic!("no row for {}: {}", city, t));
        cols.push(text::width::display_width(&l[..l.find(city).unwrap()]));
    }
    assert!(cols.iter().all(|c| *c == cols[0]), "the CITY column starts at one display column in every row: {:?}\n{}", cols, t);
    // 日本語 is 6 columns wide, so the name column is 6 wide (not 3)
    assert!(lines.iter().any(|l| l.starts_with("----") && l.split("  ").nth(1).is_some_and(|c| c.len() == 6)), "{}", t);
}
