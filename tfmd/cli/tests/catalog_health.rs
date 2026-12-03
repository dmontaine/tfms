// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! W6a (V6): `wmv catalog check --health [FILE] --db DB [--format json]` gives the answer of `GET /dbs/{db}/catalog/health` on the
//! command line: counts per group and field, the level of a group that is large, never a value.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::Command;

fn wmv(args: &[&str], dir: &Path, key: &Path) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_wmv")).args(args).arg("--data-dir").arg(dir).arg("--key-file").arg(key).output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

fn ok(args: &[&str], dir: &Path, key: &Path) -> String {
    let (c, o, e) = wmv(args, dir, key);
    assert_eq!(c, 0, "{:?}: {}{}", args, o, e);
    o
}

/// Removes a scratch tree whose backup folders are read-only.
fn scrub(p: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(m) = std::fs::symlink_metadata(p) {
        if m.is_dir() {
            let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755));
            if let Ok(rd) = std::fs::read_dir(p) {
                for e in rd.flatten() {
                    scrub(&e.path());
                }
            }
        }
    }
    let _ = std::fs::remove_file(p);
    let _ = std::fs::remove_dir(p);
}

#[test]
fn the_health_from_the_command_line_is_the_routes_answer() {
    let dir = std::path::PathBuf::from(format!("/home/don/vs/health-cli-{}", std::process::id()));
    scrub(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let key = dir.join("master.key");
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key).unwrap();
    f.write_all(format!("{}\n", "ef".repeat(32)).as_bytes()).unwrap();
    drop(f);
    let data = dir.join("data");
    ok(&["user", "add", "boss", "--admin", "--generate-password"], &data, &key);
    ok(&["db", "create", "shop"], &data, &key);
    ok(&["catalog", "define", "orders", "--db", "shop"], &data, &key);
    ok(&["catalog", "field", "orders", "NAME", "--type", "text", "--pos", "1", "--db", "shop"], &data, &key);
    ok(&["catalog", "field", "orders", "ITEM", "--type", "text", "--pos", "2", "--list", "--group", "LINES", "--db", "shop"], &data, &key);
    ok(&["catalog", "field", "orders", "QTY", "--type", "integer", "--pos", "3", "--list", "--group", "LINES", "--db", "shop"], &data, &key);
    // the records are written through the library (the command line has no record writer): one with 600 rows, one with 3
    {
        let master = db::master::load(&key).unwrap();
        let database = db::Database::open(&data.join("shop"), &master).unwrap();
        let ks = database.catalog().state().files["orders"].row.ks;
        let mut s = database.session();
        s.begin();
        for (id, rows) in [("big", 600usize), ("small", 3)] {
            let items: Vec<String> = (0..rows).map(|i| format!("item{}", i)).collect();
            let qtys: Vec<String> = (0..rows).map(|i| i.to_string()).collect();
            let vm = (record::VALUE_MARK as char).to_string();
            let data = ["n".to_string(), items.join(&vm), qtys.join(&vm)].join("\u{1d}");
            s.write(ks, id.as_bytes(), data.as_bytes()).unwrap();
        }
        s.commit().unwrap();
    }
    let out = ok(&["catalog", "check", "--health", "--db", "shop", "--format", "json"], &data, &key);
    let j = text::json::parse(out.trim()).unwrap_or_else(|e| panic!("{:?}: {}", e, out));
    let text = j.to_text();
    assert!(text.contains(r#""name":"orders""#) && text.contains(r#""records":2"#), "{}", text);
    assert!(text.contains(r#""level":"notice""#) && text.contains(r#""max":600"#) && text.contains(r#""max_id":"big""#), "{}", text);
    assert!(text.contains(r#""fix":"move_group_to_file""#), "{}", text);
    assert!(!text.contains("item1") && !text.contains("\"n\""), "counts only: {}", text);
    // one file, in words
    let words = ok(&["catalog", "check", "--health", "orders", "--db", "shop"], &data, &key);
    assert!(words.contains("orders: 2 record(s)") && words.contains("group LINES: notice") && words.contains("max 600"), "{}", words);
    // a file that is not there
    let (c, _, e) = wmv(&["catalog", "check", "--health", "nope", "--db", "shop"], &data, &key);
    assert_eq!(c, 1, "{}", e);
    // without --db it is a usage error
    assert_eq!(wmv(&["catalog", "check", "--health"], &data, &key).0, 2);
    scrub(&dir);
}
