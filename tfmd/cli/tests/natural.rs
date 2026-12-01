// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Natural numeric order at the command line (names table `natural-sort-names.md`, rows 6, 7, 8, 12, 13): `catalog field --natural`,
//! `catalog natural FILE FIELD on|off` (one line saying the index was rebuilt; "already"; exit 1 on a field that is not text; exit 2
//! for usage), `catalog show`, `catalog verify-indexes` after each switch, `BY field NATURAL`, and the default order unchanged.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn tfmd(args: &[&str], dir: &Path, key: &Path) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_tfmd")).args(args).arg("--data-dir").arg(dir).arg("--key-file").arg(key).output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

fn ok(args: &[&str], dir: &Path, key: &Path) -> (String, String) {
    let (c, o, e) = tfmd(args, dir, key);
    assert_eq!(c, 0, "{:?}: {}{}", args, o, e);
    (o, e)
}

/// The values of the first column after the id, one per listed row, from `--as csv`.
fn listed(args: &[&str], dir: &Path, key: &Path) -> Vec<String> {
    let (o, _) = ok(args, dir, key);
    o.lines().skip(1).map(|l| l.split(',').nth(1).unwrap_or("").trim().to_string()).collect()
}

#[test]
fn natural_order_from_the_command_line() {
    let dir = PathBuf::from(format!("/home/don/vs/nat-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let key = dir.join("master.key");
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key).unwrap();
    f.write_all(format!("{}\n", "ab".repeat(32)).as_bytes()).unwrap();
    drop(f);
    let data = dir.join("data");
    ok(&["db", "create", "shop"], &data, &key);
    ok(&["catalog", "define", "parts", "--db", "shop"], &data, &key);
    ok(&["catalog", "field", "parts", "CODE", "--type", "text", "--indexed", "--db", "shop"], &data, &key);
    ok(&["catalog", "field", "parts", "QTY", "--type", "number", "--db", "shop"], &data, &key);
    ok(&["catalog", "field", "parts", "PLAIN", "--type", "text", "--indexed", "--db", "shop"], &data, &key);
    // the records are written through the library (the command line has no record writer)
    {
        let master = db::master::load(&key).unwrap();
        let database = db::Database::open(&data.join("shop"), &master).unwrap();
        let ks = database.catalog().state().files["parts"].row.ks;
        let mut s = database.session();
        s.begin();
        for (i, v) in ["file10", "file2", "file1", "file100", "file20"].iter().enumerate() {
            s.write(ks, format!("r{}", i + 1).as_bytes(), [*v, "1", *v].join("\u{1d}").as_bytes()).unwrap();
        }
        s.commit().unwrap();
    }
    let by = |sentence: &str| listed(&["query", "run", sentence, "--as", "csv", "--db", "shop"], &data, &key);
    // today's order, and the sentence word
    assert_eq!(by("LIST parts CODE BY CODE"), ["file1", "file10", "file100", "file2", "file20"]);
    assert_eq!(by("LIST parts CODE BY CODE NATURAL"), ["file1", "file2", "file10", "file20", "file100"]);
    assert_eq!(by("LIST parts PLAIN BY PLAIN NATURAL DESC"), ["file100", "file20", "file10", "file2", "file1"]);
    // the option, switched on: one line naming the field, the index rebuilt, verified
    let (out, err) = ok(&["catalog", "natural", "parts", "CODE", "on", "--db", "shop"], &data, &key);
    assert!(err.contains("parts.CODE") && err.contains("rebuilt"), "{}{}", out, err);
    assert!(out.contains("\"rebuilt\":true"), "{}", out);
    assert_eq!(by("LIST parts CODE BY CODE"), ["file1", "file2", "file10", "file20", "file100"]);
    assert_eq!(by("LIST parts PLAIN BY PLAIN"), ["file1", "file10", "file100", "file2", "file20"], "another field keeps the collation");
    let (c, o, _) = tfmd(&["catalog", "verify-indexes", "parts", "--db", "shop"], &data, &key);
    assert_eq!(c, 0, "{}", o);
    let (o, _) = ok(&["catalog", "show", "parts", "--db", "shop"], &data, &key);
    assert!(o.contains("\"natural\":true") && o.contains("\"natural\":false"), "{}", o);
    // a range test follows the same order
    assert_eq!(by("LIST parts CODE WHERE CODE > \"file2\" BY CODE"), ["file10", "file20", "file100"]);
    // already
    let (out, err) = ok(&["catalog", "natural", "parts", "CODE", "on", "--db", "shop"], &data, &key);
    assert!(err.contains("already"), "{}{}", out, err);
    // off
    let (_, err) = ok(&["catalog", "natural", "parts", "CODE", "off", "--db", "shop"], &data, &key);
    assert!(err.contains("rebuilt"), "{}", err);
    assert_eq!(by("LIST parts CODE BY CODE"), ["file1", "file10", "file100", "file2", "file20"]);
    assert_eq!(tfmd(&["catalog", "verify-indexes", "parts", "--db", "shop"], &data, &key).0, 0);
    // --natural when a field is defined
    ok(&["catalog", "field", "parts", "SKU", "--type", "text", "--indexed", "--natural", "--db", "shop"], &data, &key);
    let (o, _) = ok(&["catalog", "show", "parts", "--db", "shop"], &data, &key);
    assert!(o.contains("\"natural\":true"), "{}", o);

    // refusals: exit 1 naming the field and its type; usage: exit 2
    let (c, _, e) = tfmd(&["catalog", "natural", "parts", "QTY", "on", "--db", "shop"], &data, &key);
    assert_eq!(c, 1, "{}", e);
    assert!(e.contains("catalog.natural_not_text") && e.contains("QTY") && e.contains("number"), "{}", e);
    let (c, _, e) = tfmd(&["catalog", "field", "parts", "AMT", "--type", "number", "--natural", "--db", "shop"], &data, &key);
    assert_eq!(c, 1, "{}", e);
    assert!(e.contains("catalog.natural_not_text") && e.contains("AMT"), "{}", e);
    let (c, _, e) = tfmd(&["query", "run", "LIST parts BY QTY NATURAL", "--db", "shop"], &data, &key);
    assert_eq!(c, 1, "{}", e);
    assert!(e.contains("query.natural_not_text") && e.contains("QTY"), "{}", e);
    assert_eq!(tfmd(&["catalog", "natural", "parts", "CODE", "maybe", "--db", "shop"], &data, &key).0, 2);
    assert_eq!(tfmd(&["catalog", "natural", "parts", "--db", "shop"], &data, &key).0, 2);
    let _ = std::fs::remove_dir_all(&dir);
}
