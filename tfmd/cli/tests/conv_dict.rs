// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The E4b command lines as a person uses them: `tfmd conv DATA --dict DICT --into NAME --file F`
//! (a database by NAME with `--data-dir`), the report, the imported definition queried,
//! saved select lists, computed fields and discovery.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn tfmd(args: &[&str], dir: &Path, key: &Path) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_tfmd")).args(args).arg("--data-dir").arg(dir).arg("--key-file").arg(key).output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

fn input(name: &str) -> String {
    format!("{}/../../cleanroom/modules/conv/oracle/inputs/{}", env!("CARGO_MANIFEST_DIR"), name)
}

fn setup(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
    let dir = PathBuf::from(format!("/tmp/tfmd-cli-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let key = dir.join("master.key");
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key).unwrap();
    f.write_all(format!("{}\n", "ab".repeat(32)).as_bytes()).unwrap();
    drop(f);
    let data = dir.join("data");
    assert_eq!(tfmd(&["db", "create", "shop"], &data, &key).0, 0);
    (dir, data, key)
}

#[test]
fn a_dictionary_is_imported_with_its_data_and_a_report() {
    let (dir, data, key) = setup("cd");
    let (plain, dict) = (input("plain"), input("dict"));
    // The database is named, with --data-dir, as every other tool does.
    let (code, out, err) = tfmd(&["conv", &plain, "--into", "shop", "--file", "orders", "--dict", &dict], &data, &key);
    assert_eq!(code, 0, "{}{}", out, err);
    assert!(out.contains("read 13, written 13, skipped 0"), "{}", out);
    assert!(out.contains("summary: 2 field(s), 0 group(s), 3 computed field(s) needing review"), "{}", out);
    assert!(out.contains("SHOW (PH): a phrase (a sentence fragment, not a saved query) is listed, not created"), "{}", out);
    assert!(out.contains("NOTE (X): X holds free data"), "{}", out);
    assert!(out.contains("UPNAME text from UPNAME: I-type") && out.contains("compiles"), "{}", out);
    assert!(out.contains("catalog check: 13 record(s)"), "{}", out);
    // The definition is there, queryable: a described field, a computed one, a column list.
    let (code, out, err) = tfmd(&["query", "run", "LIST orders WHERE NAME = \"Alpha\" UPNAME", "--as", "csv", "--db", "shop"], &data, &key);
    assert_eq!(code, 0, "{}", err);
    assert!(out.contains("p1,ALPHA"), "{}", out);
    // Importing the same name again is refused; a missing dictionary is a plain error.
    let (code, _, err) = tfmd(&["conv", &plain, "--into", "shop", "--file", "orders", "--dict", &dict], &data, &key);
    assert_eq!(code, 2);
    assert!(err.contains("already has a file named orders"), "{}", err);
    let (code, _, err) = tfmd(&["conv", &plain, "--into", "shop", "--file", "more", "--dict", "/tmp/no-such-dictionary"], &data, &key);
    assert_eq!(code, 2);
    assert!(err.contains("the dictionary:"), "{}", err);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn conv_usage_lists_into_file_and_dict_and_refuses_dict_without_into() {
    let o = Command::new(env!("CARGO_BIN_EXE_tfmd")).args(["conv", "--dict", "d", "plain"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    for want in ["--into <database>", "[--file NAME]", "[--dict <dictionary> [--json]]", "[--data-dir DIR]"] {
        assert!(err.contains(want), "{}: {}", want, err);
    }
    let h = Command::new(env!("CARGO_BIN_EXE_tfmd")).args(["conv", "--help"]).output().unwrap();
    assert_eq!(h.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&h.stdout), format!("{}\n", err.trim_end()));
}

#[test]
fn saved_lists_computed_fields_and_discovery_from_the_command_line() {
    let (dir, data, key) = setup("sl");
    {
        let master = db::master::load(&key).unwrap();
        let database = db::Database::open(&data.join("shop"), &master).unwrap();
        let mut s = database.session();
        s.write(store::ks::FILES, b"orders", &catalog::filerec::bare("orders", 40)).unwrap();
        s.write(store::ks::FILES, b"customers", &catalog::filerec::bare("customers", 41)).unwrap();
        s.begin();
        for i in 1..=20 {
            // Field 1 holds a customer id (one of fifty is not a customer), 2 a quantity, 3 a price.
            let cust = if i == 13 { "zz".to_string() } else { format!("c{:02}", i) };
            s.write(40, format!("o{:02}", i).as_bytes(), [cust, format!("{}", i % 4 + 1), format!("{}.50", i)].join("\u{1d}").as_bytes()).unwrap();
        }
        for i in 1..=20 {
            s.write(41, format!("c{:02}", i).as_bytes(), [format!("Cust {}", i)].join("\u{1d}").as_bytes()).unwrap();
        }
        s.commit().unwrap();
    }
    for args in [
        vec!["catalog", "field", "orders", "CUSTOMER", "--pos", "1", "--type", "text", "--db", "shop"],
        vec!["catalog", "field", "orders", "QTY", "--pos", "2", "--type", "integer", "--db", "shop"],
        vec!["catalog", "field", "orders", "PRICE", "--pos", "3", "--type", "number(2)", "--db", "shop"],
        // A computed field, from the command line: compiled first.
        vec!["catalog", "computed", "orders", "TOT", "--formula", "QTY * PRICE", "--type", "number", "--db", "shop"],
        vec!["catalog", "computed", "orders", "STOT", "--formula", "QTY * PRICE", "--type", "number(2)", "--stored", "--pos", "4", "--indexed", "--db", "shop"],
    ] {
        let (code, out, err) = tfmd(&args, &data, &key);
        assert_eq!(code, 0, "{:?}: {}{}", args, out, err);
    }
    // the old flag is refused, naming the new one
    let (code, _, err) = tfmd(&["catalog", "computed", "orders", "OLD", "--expr", "QTY * PRICE", "--type", "number", "--db", "shop"], &data, &key);
    assert_eq!(code, 1);
    assert!(err.contains("--formula"), "{}", err);
    let (code, _, err) = tfmd(&["catalog", "computed", "orders", "BAD", "--formula", "QTY * NOSUCH", "--type", "number", "--db", "shop"], &data, &key);
    assert_eq!(code, 1);
    assert!(err.contains("unknown field") && err.contains("NOSUCH"), "the formula's own refusal names the field: {}", err);
    let (code, out, err) = tfmd(&["query", "run", "LIST orders WHERE STOT > 40 BY STOT TOT", "--as", "csv", "--db", "shop"], &data, &key);
    assert_eq!(code, 0, "{}", err);
    let (_, out2, _) = tfmd(&["query", "run", "LIST orders WHERE STOT > 40 BY STOT TOT", "--as", "csv", "--no-index", "--db", "shop"], &data, &key);
    assert_eq!(out, out2, "with and without the index");
    assert!(out.lines().count() > 3, "{}", out);
    // A SELECT's list is held for the process that made it (a console or a run); keeping one is the API's results/{id}/save.
    let (code, out, err) = tfmd(&["query", "run", "SELECT orders WHERE QTY = 2 TO twos", "--db", "shop"], &data, &key);
    assert_eq!(code, 0, "{}", err);
    assert!(out.contains("selected to twos"), "{}", out);
    let (code, err_text, _) = tfmd(&["lists", "shop", "list"], &data, &key);
    assert_eq!(code, 2, "`tfmd lists` is retired {}", err_text);
    assert_eq!(tfmd(&["query", "run", "COUNT orders USING twos", "--db", "shop"], &data, &key).0, 1, "a list of another process is gone");
    // Discovery: field 1 of orders holds the ids of customers, 95% of the time. Nothing is applied.
    let (code, out, err) = tfmd(&["catalog", "suggest", "orders", "--db", "shop"], &data, &key);
    assert_eq!(code, 0, "{}", err);
    assert!(out.contains("orders.CUSTOMER -> customers: 95.0% of 20 values match"), "{}", out);
    assert!(out.contains("not found, e.g. zz") && out.contains("nothing was applied"), "{}", out);
    let (_, shown, _) = tfmd(&["catalog", "show", "orders", "--db", "shop"], &data, &key);
    assert!(!shown.contains("\"ref\""), "{}", shown);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tfmd_basic_with_no_arguments_lists_every_command() {
    let o = Command::new(env!("CARGO_BIN_EXE_tfmd")).args(["basic"]).output().unwrap();
    let text = String::from_utf8_lossy(&o.stderr).into_owned();
    for w in ["run FILE", "check", "lint", "fmt", "describe", "explain", "test"] {
        assert!(text.contains(w), "{}: {}", w, text);
    }
}
