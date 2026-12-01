// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd query` and `tfmd catalog` as a person uses them: a database imported with no
//! definitions, described afterwards (schema later), indexed, queried with and without the
//! index, checked.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn tfmd(args: &[&str], dir: &Path, key: &Path) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_tfmd")).args(args).arg("--data-dir").arg(dir).arg("--key-file").arg(key).output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

#[test]
fn describe_a_database_afterwards_index_it_query_it_check_it() {
    let dir = PathBuf::from(format!("/tmp/tfmd-cli-q-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let key = dir.join("master.key");
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key).unwrap();
    f.write_all(format!("{}\n", "cd".repeat(32)).as_bytes()).unwrap();
    drop(f);
    let data = dir.join("data");
    assert_eq!(tfmd(&["db", "create", "shop"], &data, &key).0, 0);
    // Records written the way an import writes them: a catalog row and records, no definitions.
    {
        let master = db::master::load(&key).unwrap();
        let database = db::Database::open(&data.join("shop"), &master).unwrap();
        let mut s = database.session();
        s.write(store::ks::FILES, b"orders", &catalog::filerec::bare("orders", 40)).unwrap();
        s.begin();
        for i in 1..=40 {
            let status = ["OPEN", "SHIPPED", "CLOSED"][i % 3];
            let amount = if i == 7 { "n/a".to_string() } else { format!("{}.25", i * 3) };
            s.write(40,format!("o{:02}", i).as_bytes(), [format!("c{}", i % 5), status.to_string(), amount].join("\u{1d}").as_bytes()).unwrap();
        }
        s.commit().unwrap();
    }
    // Schema later: by position first.
    let (code, out, err) = tfmd(&["query", "run", "COUNT orders WHERE F2 = \"OPEN\"", "--db", "shop"], &data, &key);
    assert_eq!(code, 0, "{}", err);
    assert!(out.contains("13"), "{}", out);
    // a field with another field of the record, by position too (a position with no definition has no type: numbers as numbers)
    for (sentence, want) in [("COUNT orders WHERE F2 = F2", "40"), ("COUNT orders WHERE F1 <> F2", "40"), ("COUNT orders WHERE F1 = F2", "0")] {
        let (code, out, err) = tfmd(&["query", "run", sentence, "--db", "shop"], &data, &key);
        assert_eq!(code, 0, "{}: {}", sentence, err);
        assert!(out.contains(want), "{}: {}", sentence, out);
    }
    // Then describe it, and index what is searched.
    for args in [
        vec!["catalog", "field", "orders", "CUSTOMER", "--pos", "1", "--type", "text", "--db", "shop"],
        vec!["catalog", "field", "orders", "STATUS", "--pos", "2", "--type", "text", "--indexed", "--db", "shop"],
        vec!["catalog", "field", "orders", "AMOUNT", "--pos", "3", "--type", "number(2)", "--indexed", "--db", "shop"],
    ] {
        let (code, out, err) = tfmd(&args, &data, &key);
        assert_eq!(code, 0, "{:?}: {}{}", args, out, err);
    }
    let (code, out, _) = tfmd(&["catalog", "show", "orders", "--db", "shop"], &data, &key);
    assert_eq!(code, 0);
    assert!(out.contains("\"AMOUNT\"") && out.contains("\"index\":\"ready\""), "{}", out);
    // The plan uses the index; the answer is the same without it.
    let (code, plan, err) = tfmd(&["query", "run", "LIST orders WHERE STATUS = \"OPEN\"", "--explain", "--db", "shop"], &data, &key);
    assert_eq!(code, 0, "{}", err);
    assert!(plan.contains("\"strategy\":\"index\""), "{}", plan);
    let with = tfmd(&["query", "run", "LIST orders AMOUNT WHERE STATUS = \"CLOSED\" AND AMOUNT > 60 BY AMOUNT DESC", "--as", "csv", "--db", "shop"], &data, &key);
    let without = tfmd(&["query", "run", "LIST orders AMOUNT WHERE STATUS = \"CLOSED\" AND AMOUNT > 60 BY AMOUNT DESC", "--as", "csv", "--no-index", "--db", "shop"], &data, &key);
    assert_eq!(with.0, 0, "{}", with.2);
    assert_eq!(with.1, without.1);
    assert!(with.1.starts_with("ID,AMOUNT\r\no"), "{}", with.1);
    // JSON, text, parameters.
    let (_, j, _) = tfmd(&["query", "run", "COUNT orders WHERE STATUS = :s", "--param", "s=SHIPPED", "--format", "json", "--db", "shop"], &data, &key);
    assert!(j.contains("\"rows\":[[13]]") || j.contains("\"rows\":[[14]]"), "{}", j);
    let (code, t, _) = tfmd(&["query", "run", "LIST orders CUSTOMER STATUS WHERE ID = \"o01\"", "--width", "60", "--db", "shop"], &data, &key);
    assert_eq!(code, 0);
    assert!(t.contains("o01") && t.contains("1 record(s) listed"), "{}", t);
    // A mistake: exit 1, the sentence with a caret under the word, and what was meant.
    let (code, _, err) = tfmd(&["query", "run", "LIST orders WHERE AMONT > 5", "--db", "shop"], &data, &key);
    assert_eq!(code, 1);
    assert!(err.contains("query.unknown_word") && err.contains("^^^^^") && err.contains("suggestion: AMOUNT"), "{}", err);
    let (code, _, err) = tfmd(&["query", "run", "LIST orders WHERE STATUS = \"A\" AND CUSTOMER = \"x\" OR CUSTOMER = \"y\"", "--db", "shop"], &data, &key);
    assert_eq!(code, 1);
    assert!(err.contains("query.mixed_and_or"), "{}", err);
    // The check counts what does not fit, and exits 1.
    let (code, out, _) = tfmd(&["catalog", "check", "orders", "--db", "shop"], &data, &key);
    assert_eq!(code, 1);
    assert!(out.contains("AMOUNT: 1 invalid") && out.contains("n/a"), "{}", out);
    // Checking a field with a violation is refused; one without can be checked.
    let (code, _, err) = tfmd(&["catalog", "checked", "orders", "AMOUNT", "on", "--db", "shop"], &data, &key);
    assert_eq!(code, 1);
    assert!(err.contains("cannot be checked yet"), "{}", err);
    assert_eq!(tfmd(&["catalog", "checked", "orders", "STATUS", "on", "--db", "shop"], &data, &key).0, 0);
    // on and off are verb words: the old --off, a missing word and another word are usage errors (exit 2)
    assert_eq!(tfmd(&["catalog", "checked", "orders", "STATUS", "off", "--db", "shop"], &data, &key).0, 0);
    assert_eq!(tfmd(&["catalog", "checked", "orders", "STATUS", "--off", "--db", "shop"], &data, &key).0, 2);
    assert_eq!(tfmd(&["catalog", "checked", "orders", "STATUS", "--db", "shop"], &data, &key).0, 2);
    assert_eq!(tfmd(&["catalog", "index", "orders", "STATUS", "maybe", "--db", "shop"], &data, &key).0, 2);
    assert_eq!(tfmd(&["catalog", "index", "orders", "STATUS", "off", "--db", "shop"], &data, &key).0, 0);
    // a file name is letters, digits and _ : a dotted one is refused
    assert_eq!(tfmd(&["catalog", "define", "a.b", "--db", "shop"], &data, &key).0, 1);
    assert_eq!(tfmd(&["user", "api", "bob", "maybe"], &data, &key).0, 2);
    // A relationship needs its reverse name; the tool proposes one.
    assert_eq!(tfmd(&["catalog", "define", "customers", "--db", "shop"], &data, &key).0, 0);
    let (code, _, err) = tfmd(&["catalog", "ref", "orders", "CUST", "customers", "--pos", "5", "--db", "shop"], &data, &key);
    assert_eq!(code, 2);
    assert!(err.contains("suggestion: --reverse ORDERS_CUST"), "{}", err);
    assert_eq!(tfmd(&["catalog", "ref", "orders", "CUST", "customers", "--pos", "5", "--reverse", "ORDERS_PLACED", "--db", "shop"], &data, &key).0, 0);
    let (_, out, _) = tfmd(&["query", "run", "LIST customers ORDERS_PLACED", "--db", "shop"], &data, &key);
    assert!(out.contains("0 record(s) listed"), "{}", out);
    // A field is dropped from the command line; its position is never given again
    let (code, out, err) = tfmd(&["catalog", "drop", "orders", "STATUS", "--db", "shop"], &data, &key);
    assert_eq!(code, 0, "{}{}", out, err);
    assert!(out.contains("\"dropped\":\"STATUS\""), "{}", out);
    let (code, out, _) = tfmd(&["catalog", "show", "orders", "--db", "shop"], &data, &key);
    assert_eq!(code, 0);
    assert!(!out.contains("\"name\":\"STATUS\""), "{}", out);
    let (code, _, err) = tfmd(&["catalog", "field", "orders", "STATUS2", "--pos", "2", "--type", "text", "--db", "shop"], &data, &key);
    assert_eq!(code, 1);
    assert!(err.contains("never given twice"), "{}", err);
    assert_eq!(tfmd(&["catalog", "drop", "orders", "NOPE", "--db", "shop"], &data, &key).0, 1);
    // A usage error.
    assert_eq!(tfmd(&["catalog", "nonsense", "shop"], &data, &key).0, 2);
    assert_eq!(tfmd(&["query", "shop"], &data, &key).0, 2);
    let _ = std::fs::remove_dir_all(&dir);
}
