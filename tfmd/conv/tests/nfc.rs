// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The LOUD rule for ids that are the same id once written in NFC form (the e2b finding): tfmd keeps
//! ids in NFC form and finds a record by either spelling, so two such source ids would silently
//! become ONE record. An import reports every such group and is refused unless
//! `--merge-nfc-equal` is given; then it merges and still reports each merge.
//!
//! The SD hashed-file writer is the old system's, so no fixture holds such a pair: the imports here
//! are the `plain` fixture with its records replaced in memory.

use conv::import::{import, Encoding, Imported};
use conv::{apply_nfc_rule, nfc_lines, write_file, IMPORT_KS};
use crypto::SecretKey;
use db::Database;
use std::ffi::OsStr;
use std::path::PathBuf;
use store::{Direction, Reader};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../cleanroom/modules/conv/oracle/inputs")).join(name)
}

fn temp(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("tfmd-nfc-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// An import whose records are exactly `recs` (id, data), in id order.
fn with_records(recs: &[(&str, &str)]) -> Imported {
    let mut imp = import(OsStr::new(fixture("plain").as_os_str()), Encoding::Utf8).unwrap();
    imp.records = recs.iter().map(|(i, d)| (i.as_bytes().to_vec(), d.as_bytes().to_vec())).collect();
    imp.records.sort();
    imp.read = imp.records.len();
    imp
}

const COMPOSED: &str = "caf\u{e9}";
const DECOMPOSED: &str = "cafe\u{301}";

#[test]
fn nfc_equal_ids_are_found_and_nothing_else_is() {
    // ASCII ids, other non-ASCII ids and the same letters in other forms are not groups
    let imp = with_records(&[("a", "1"), ("b", "2"), ("na\u{ef}ve", "3"), ("cafe", "4"), (COMPOSED, "5")]);
    assert!(imp.nfc_groups().is_empty());
    // the pair, in the order the records are written
    let imp = with_records(&[("a", "1"), (COMPOSED, "composed"), (DECOMPOSED, "decomposed")]);
    assert_eq!(imp.nfc_groups(), vec![vec![DECOMPOSED.as_bytes().to_vec(), COMPOSED.as_bytes().to_vec()]]);
    // three spellings are one group; a second, different pair is a second group
    let imp = with_records(&[(COMPOSED, "1"), (DECOMPOSED, "2"), ("cafe\u{301}\u{301}", "3"), ("a\u{30a}", "4"), ("\u{e5}", "5")]);
    let groups = imp.nfc_groups();
    assert_eq!(groups.len(), 2, "{:?}", groups);
    assert!(groups.iter().any(|g| g.len() == 2) && groups.iter().any(|g| g.len() == 2 || g.len() == 3));
}

#[test]
fn without_the_flag_the_import_is_refused_naming_both_ids() {
    let mut imp = with_records(&[("a", "1"), (COMPOSED, "composed"), (DECOMPOSED, "decomposed")]);
    let before = imp.records.clone();
    assert_eq!(apply_nfc_rule(&mut imp, "the data", false), Err(()));
    assert_eq!(imp.records, before, "a refused import changes nothing");
    let lines = nfc_lines("the data", &imp.nfc_groups(), false);
    assert_eq!(lines.len(), 2, "{:?}", lines);
    // both spellings are named so they can be told apart (they look the same printed)
    assert!(lines[0].starts_with("refused:") && lines[0].contains("caf\\u{e9}") && lines[0].contains("cafe\\u{301}"), "{}", lines[0]);
    assert!(lines[0].contains("the data"), "{}", lines[0]);
    assert!(lines[1].starts_with("nothing was imported") && lines[1].contains("--merge-nfc-equal") && lines[1].contains("1 group"), "{}", lines[1]);
    // an import with nothing to merge passes whatever the flag says
    let mut clean = with_records(&[("a", "1"), (COMPOSED, "2")]);
    assert_eq!(apply_nfc_rule(&mut clean, "the data", false), Ok((0, Vec::new())));
}

#[test]
fn with_the_flag_the_ids_are_merged_and_every_merge_is_reported() {
    let mut imp = with_records(&[("a", "1"), (COMPOSED, "composed"), (DECOMPOSED, "decomposed"), ("z\u{e9}", "z1"), ("ze\u{301}", "z2")]);
    let (n, lines) = apply_nfc_rule(&mut imp, "the data", true).unwrap();
    assert_eq!(n, 2, "one record left out of each pair");
    assert_eq!(lines.len(), 2, "each merge is a line: {:?}", lines);
    for (l, kept, lost) in [(&lines[0], "caf\\u{e9}", "cafe\\u{301}"), (&lines[1], "z\\u{e9}", "ze\\u{301}")] {
        assert!(l.starts_with("merged:") && l.contains(kept) && l.contains(lost), "{}", l);
        assert!(l.contains(&format!("the record of {} was kept", kept)) && l.contains(&format!("the data of {} was not", lost)), "{}", l);
    }
    // the record of the last id (byte order) stays; the others' data is gone
    assert_eq!(imp.records.len(), 3);
    assert!(imp.records.contains(&(COMPOSED.as_bytes().to_vec(), b"composed".to_vec())));
    assert!(!imp.records.iter().any(|(_, d)| d == b"decomposed" || d == b"z2"));
    assert!(imp.nfc_groups().is_empty(), "nothing is left to merge");
    // three spellings: one record stays
    let mut imp = with_records(&[(COMPOSED, "1"), (DECOMPOSED, "2"), ("cafe\u{301}\u{301}", "x"), ("caf\u{e9}", "3")]);
    let groups = imp.nfc_groups();
    let total: usize = groups.iter().map(|g| g.len()).sum();
    assert_eq!(imp.merge_nfc(), total - groups.len());
}

#[test]
fn the_engine_does_merge_them_so_the_rule_is_needed_and_what_is_written_is_what_was_reported() {
    let master = SecretKey::from_bytes(&[21; 32]);
    // unchecked, the two source records leave ONE record in the database: the silent merge the rule ends
    let dir = temp("engine");
    let unchecked = with_records(&[(COMPOSED, "composed"), (DECOMPOSED, "decomposed")]);
    let db = Database::create(&dir.join("a"), &master).unwrap();
    write_file(&db, b"f", &unchecked, IMPORT_KS).unwrap();
    assert_eq!(db.store().range(IMPORT_KS, None, None, Direction::Forward, None).unwrap().len(), 1);
    drop(db);
    // after the rule, what is written is the one record that was reported as kept
    let mut checked = with_records(&[(COMPOSED, "composed"), (DECOMPOSED, "decomposed")]);
    let (n, _) = apply_nfc_rule(&mut checked, "the data", true).unwrap();
    let db = Database::create(&dir.join("b"), &master).unwrap();
    write_file(&db, b"f", &checked, IMPORT_KS).unwrap();
    let rows = db.store().range(IMPORT_KS, None, None, Direction::Forward, None).unwrap();
    assert_eq!((n, rows.len()), (1, 1));
    assert_eq!(rows[0].1, b"composed");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_command_takes_the_flag_and_an_import_without_such_ids_is_unchanged_by_it() {
    let dir = temp("cmd");
    let a = |v: &[&str]| -> Vec<Vec<u8>> { v.iter().map(|s| s.as_bytes().to_vec()).collect() };
    let src = fixture("plain");
    let src = src.to_str().unwrap();
    let t1 = dir.join("one").to_str().unwrap().to_string();
    let t2 = dir.join("two").to_str().unwrap().to_string();
    let key = dir.join("master.key");
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key).unwrap();
        f.write_all(format!("{}\n", "ab".repeat(32)).as_bytes()).unwrap();
    }
    let key = key.to_str().unwrap();
    assert_eq!(conv::run(&a(&["--key-file", key, src, &t1])), 0);
    assert_eq!(conv::run(&a(&["--key-file", key, "--merge-nfc-equal", src, &t2])), 0, "no pair: the flag changes nothing");
    let _ = std::fs::remove_dir_all(dir);
}
