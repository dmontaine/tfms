// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Round C-SK, K1 on the command line: `wmv catalog same-key SET FILE[.FIELD] [--as NAME] ... --db DB`, `--drop [MEMBER]`, the show,
//! the refusals (a non-unique field, a name that clashes) and a query through the set (`wmv query run`).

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
fn a_same_key_set_is_declared_shown_queried_and_dropped_from_the_command_line() {
    let dir = std::path::PathBuf::from(format!("/home/don/vs/samekey-cli-{}", std::process::id()));
    scrub(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let key = dir.join("master.key");
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key).unwrap();
    f.write_all(format!("{}\n", "ef".repeat(32)).as_bytes()).unwrap();
    drop(f);
    let data = dir.join("data");
    ok(&["user", "add", "boss", "--admin", "--generate-password"], &data, &key);
    ok(&["db", "create", "shop"], &data, &key);
    for f in ["CUSTOMERS", "CUSTOMER_CREDIT", "CUSTOMER_PREFS"] {
        ok(&["catalog", "define", f, "--db", "shop"], &data, &key);
    }
    ok(&["catalog", "field", "CUSTOMERS", "NAME", "--type", "text", "--pos", "1", "--db", "shop"], &data, &key);
    ok(&["catalog", "field", "CUSTOMER_CREDIT", "CEILING", "--type", "number(2)", "--pos", "1", "--db", "shop"], &data, &key);
    ok(&["catalog", "field", "CUSTOMER_PREFS", "CUST", "--type", "text", "--pos", "1", "--unique", "--db", "shop"], &data, &key);
    ok(&["catalog", "field", "CUSTOMER_PREFS", "LANGUAGE", "--type", "text", "--pos", "2", "--db", "shop"], &data, &key);
    ok(&["catalog", "define", "CUSTOMER_NOTES", "--db", "shop"], &data, &key);
    ok(&["catalog", "field", "CUSTOMER_NOTES", "CUST", "--type", "text", "--pos", "1", "--db", "shop"], &data, &key);
    {
        let master = db::master::load(&key).unwrap();
        let database = db::Database::open(&data.join("shop"), &master).unwrap();
        let st = database.catalog().state();
        let mut s = database.session();
        s.begin();
        s.write(st.files["CUSTOMERS"].row.ks, b"c1", "Ann".as_bytes()).unwrap();
        s.write(st.files["CUSTOMERS"].row.ks, b"c2", "Bob".as_bytes()).unwrap();
        s.write(st.files["CUSTOMER_CREDIT"].row.ks, b"c1", "1000.00".as_bytes()).unwrap();
        s.write(st.files["CUSTOMER_PREFS"].row.ks, b"p1", "c1\u{1d}en".as_bytes()).unwrap();
        s.commit().unwrap();
    }
    // a field that is not unique is a one-to-many: refused, naming the field, exit 1
    let (c, _, e) = wmv(&["catalog", "same-key", "CUST", "CUSTOMERS", "CUSTOMER_NOTES.CUST", "--db", "shop"], &data, &key);
    assert_eq!(c, 1, "{}", e);
    assert!(e.contains("not unique") && e.contains("CUST") && e.contains("one-to-many"), "{}", e);
    // too few words is a usage error
    assert_eq!(wmv(&["catalog", "same-key", "CUST", "CUSTOMERS", "--db", "shop"], &data, &key).0, 2);
    assert_eq!(wmv(&["catalog", "same-key", "CUST", "CUSTOMERS", "CUSTOMER_CREDIT"], &data, &key).0, 2, "no --db");
    // `--as` follows the member it names
    let said = ok(&["catalog", "same-key", "CUST", "CUSTOMERS", "CUSTOMER_CREDIT", "--as", "CREDIT", "CUSTOMER_PREFS.CUST", "--as", "PREFS", "--db", "shop"], &data, &key);
    assert!(said.contains("same-key set CUST") && said.contains("CUSTOMER_CREDIT as CREDIT (by id)") && said.contains("CUSTOMER_PREFS as PREFS (by CUST)"), "{}", said);
    // the show names it
    let show = ok(&["catalog", "show", "--db", "shop"], &data, &key);
    assert!(show.contains("\"same_key_sets\":[{\"name\":\"CUST\""), "{}", show);
    // the one-file answer names the set the file belongs to, with every member (JSON and in words)
    let one = ok(&["catalog", "show", "CUSTOMERS", "--db", "shop", "--format", "json"], &data, &key);
    assert!(one.contains("\"same_key_sets\":[{\"name\":\"CUST\"") && one.contains("CUSTOMER_PREFS") && one.contains("\"by\":\"CUST\""), "{}", one);
    assert!(!one.contains("same-key set CUST:"), "{}", one);
    let one = ok(&["catalog", "show", "CUSTOMERS", "--db", "shop"], &data, &key);
    assert!(one.contains("same-key set CUST: CUSTOMERS (by id), CUSTOMER_CREDIT as CREDIT (by id), CUSTOMER_PREFS as PREFS (by CUST)"), "{}", one);
    // a file in no set has none
    let none = ok(&["catalog", "show", "CUSTOMER_NOTES", "--db", "shop"], &data, &key);
    assert!(none.contains("\"same_key_sets\":[]") && !none.contains("same-key set"), "{}", none);
    // and the query language reaches the members
    let out = ok(&["query", "run", "LIST CUSTOMERS NAME CREDIT.CEILING PREFS.LANGUAGE BY ID", "--db", "shop"], &data, &key);
    assert!(out.contains("Ann") && out.contains("1000.00") && out.contains("en") && out.contains("Bob"), "{}", out);
    // --explain names the step
    let plan = ok(&["query", "run", "LIST CUSTOMERS NAME CREDIT.CEILING PREFS.LANGUAGE", "--explain", "--db", "shop"], &data, &key);
    assert!(plan.contains("\"kind\":\"same_key\"") && plan.contains("\"read\":\"key\"") && plan.contains("\"read\":\"index\""), "{}", plan);
    // a saved query that names a member is checked and deployed as the engine reads it (a project check knows the set), and once it is
    // live the set cannot be dropped from under it, from the command line either
    let proj = dir.join("proj");
    std::fs::create_dir_all(proj.join("queries")).unwrap();
    std::fs::write(proj.join("queries/ceilings.query.json"), r#"{"webmv":1,"title":"Ceilings","sentence":"LIST CUSTOMERS NAME CREDIT.CEILING"}"#).unwrap();
    // (and a formula of a declared file follows the member too)
    std::fs::create_dir_all(proj.join("files")).unwrap();
    std::fs::create_dir_all(proj.join("formulas")).unwrap();
    std::fs::write(proj.join("files/customers.file.json"), r#"{"webmv":1,"computed":[{"name":"double_ceiling","type":"number(2)"}]}"#).unwrap();
    std::fs::write(proj.join("formulas/customers.bas"), "formula double_ceiling as number(2)\n   return credit.ceiling * 2\nend formula\n").unwrap();
    let out = ok(&["project", "check", proj.to_str().unwrap(), "--db", "shop"], &data, &key);
    assert!(out.contains("0 error(s)"), "{}", out);
    // (the formula was only to be checked: a declared field stays in the catalog once promoted, and would hold the set)
    std::fs::remove_file(proj.join("files/customers.file.json")).unwrap();
    std::fs::remove_file(proj.join("formulas/customers.bas")).unwrap();
    ok(&["project", "deploy", proj.to_str().unwrap(), "--db", "shop", "--promote"], &data, &key);
    let (c, _, e) = wmv(&["catalog", "same-key", "CUST", "--drop", "--db", "shop"], &data, &key);
    assert_eq!(c, 1, "{}", e);
    assert!(e.contains("query ceilings"), "the refusal names the query: {}", e);
    let (c, _, e) = wmv(&["catalog", "same-key", "CUST", "--drop", "CREDIT", "--db", "shop"], &data, &key);
    assert_eq!(c, 1, "{}", e);
    assert!(e.contains("query ceilings"), "{}", e);
    // a version that no longer uses it lets it go
    std::fs::remove_file(proj.join("queries/ceilings.query.json")).unwrap();
    std::fs::write(proj.join("queries/other.query.json"), r#"{"webmv":1,"title":"Names","sentence":"LIST CUSTOMERS NAME"}"#).unwrap();
    ok(&["project", "deploy", proj.to_str().unwrap(), "--db", "shop", "--promote"], &data, &key);
    // a member goes, then the set
    ok(&["catalog", "same-key", "CUST", "--drop", "PREFS", "--db", "shop"], &data, &key);
    let (c, _, e) = wmv(&["catalog", "same-key", "CUST", "--drop", "CREDIT", "--db", "shop"], &data, &key);
    assert_eq!(c, 1, "{}", e);
    assert!(e.contains("two members"), "{}", e);
    let said = ok(&["catalog", "same-key", "CUST", "--drop", "--db", "shop"], &data, &key);
    assert!(said.contains("dropped"), "{}", said);
    let show = ok(&["catalog", "show", "--db", "shop"], &data, &key);
    assert!(show.contains("\"same_key_sets\":[]"), "{}", show);
    scrub(&dir);
}
