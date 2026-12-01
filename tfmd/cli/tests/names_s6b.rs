// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Names decision 11 (30 Nov 2026): the command line runs what the server runs.  With the server stopped, `tfmd catalog computed`
//! and `tfmd query run` load the database's LIVE deployment, so a formula that calls a `safe function` of it gives the value the
//! API gives; with no deployment live the refusal names the function and says so.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn tfmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tfmd"))
}

fn run(args: &[&str], dir: &Path, key: &Path) -> (i32, String, String) {
    let o = tfmd().args(args).arg("--data-dir").arg(dir).arg("--key-file").arg(key).output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

fn get(sock: &Path, path: &str, token: &str) -> (u16, String) {
    let mut s = UnixStream::connect(sock).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s.write_all(format!("GET {} HTTP/1.1\r\nHost: t\r\nConnection: close\r\nAuthorization: Bearer {}\r\n\r\n", path, token).as_bytes()).unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    let status = out.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    (status, out.split_once("\r\n\r\n").map(|x| x.1.to_string()).unwrap_or_default())
}

#[test]
fn decision_11_the_command_line_loads_the_live_deployment_and_gives_the_apis_value() {
    let dir = PathBuf::from(format!("{}/tfmd-s6b-{}", std::env::temp_dir().display(), std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("proj/programs")).unwrap();
    let key = dir.join("master.key");
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key).unwrap();
    f.write_all(format!("{}\n", "cd".repeat(32)).as_bytes()).unwrap();
    drop(f);
    let data = dir.join("data");
    let sock = dir.join("s.sock");
    let ok = |args: &[&str]| {
        let (code, out, err) = run(args, &data, &key);
        assert_eq!(code, 0, "{:?}: {}{}", args, out, err);
        (out, err)
    };
    ok(&["user", "add", "boss", "--admin", "--generate-password"]);
    ok(&["db", "create", "shop"]);
    ok(&["db", "create", "bare"]);
    std::fs::write(dir.join("bob.pw"), "bobs-long-password\n").unwrap();
    ok(&["user", "add", "bob", "--password-file", dir.join("bob.pw").to_str().unwrap()]);
    ok(&["user", "role", "bob", "developer", "--db", "shop"]);
    ok(&["user", "api", "bob", "on"]);
    ok(&["db", "api", "shop", "on"]);
    let (token, _) = ok(&["token", "create", "--user", "bob", "--db", "shop", "--role", "developer", "--scopes", "read,create,update"]);
    let token = token.trim().to_string();
    for db in ["shop", "bare"] {
        ok(&["catalog", "define", "lines", "--db", db]);
        ok(&["catalog", "field", "lines", "price", "--db", db, "--type", "number(2)", "--pos", "1"]);
    }
    // a record, made by a program
    std::fs::write(dir.join("seed.bas"), "r = new(lines)\nr.price = 10\nwrite r to 'L1'\n").unwrap();
    ok(&["basic", "run", dir.join("seed.bas").to_str().unwrap(), "--db", "shop", "--project", dir.join("proj").to_str().unwrap()]);

    // no deployment is live: the refusal names the function and says so; nothing is left behind
    let (code, out, err) = run(&["catalog", "computed", "lines", "taxed", "--db", "shop", "--formula", "price + fee_for(1)", "--type", "number(2)"], &data, &key);
    assert_eq!(code, 1, "{}{}", out, err);
    assert!(err.contains("fee_for") && err.contains("no deployment is live") && err.contains("--promote"), "{}", err);

    // a deployment with a safe function goes live
    std::fs::write(dir.join("proj/programs/formulas.bas"), "safe function fee_for(n) as number\n   if n > 10 then return 0\n   return 2.5\nend function\n").unwrap();
    ok(&["project", "deploy", dir.join("proj").to_str().unwrap(), "--db", "shop", "--promote"]);

    // ... and with the server stopped the formula is defined and gives its value offline
    ok(&["catalog", "computed", "lines", "taxed", "--db", "shop", "--formula", "price + fee_for(1)", "--type", "number(2)"]);
    let (out, _) = ok(&["query", "run", "LIST lines taxed WHERE ID = \"L1\"", "--db", "shop", "--format", "json"]);
    assert!(out.contains("\"12.50\""), "offline: {}", out);
    // the other database has no deployment: its formulas still call none
    let (code, _, err) = run(&["catalog", "computed", "lines", "taxed", "--db", "bare", "--formula", "price + fee_for(1)", "--type", "number(2)"], &data, &key);
    assert_eq!(code, 1);
    assert!(err.contains("fee_for") && err.contains("no deployment is live"), "{}", err);

    // first / last of a list that is empty: an empty value, in a listing of every field and through the API (never an error)
    ok(&["catalog", "field", "lines", "tags", "--db", "shop", "--type", "text", "--pos", "2", "--list"]);
    ok(&["catalog", "computed", "lines", "ft", "--db", "shop", "--formula", "first(tags)", "--type", "text"]);
    ok(&["catalog", "computed", "lines", "ltag","--db", "shop", "--formula", "last(tags)", "--type", "text"]);
    let (out, _) = ok(&["query", "run", "LIST lines", "--db", "shop", "--format", "json"]);
    assert!(out.contains("\"row_count\":1"), "{}", out);

    // the same record through the API of the server
    let mut child = tfmd().args(["serve", "--socket"]).arg(&sock).arg("--data-dir").arg(&data).arg("--key-file").arg(&key).stderr(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    let mut err = BufReader::new(child.stderr.take().unwrap());
    let t0 = Instant::now();
    loop {
        let mut l = String::new();
        if err.read_line(&mut l).unwrap() == 0 || t0.elapsed() > Duration::from_secs(20) {
            panic!("tfmd serve did not start");
        }
        if l.contains("\"msg\":\"listening\"") {
            break;
        }
    }
    let (st, body) = get(&sock, "/api/v1/dbs/shop/files/lines/records/L1", &token);
    assert_eq!(st, 200, "{}", body);
    assert!(body.contains("\"taxed\":\"12.50\""), "through the API: {}", body);
    assert!(body.contains("\"ft\":\"\"") && body.contains("\"ltag\":\"\""), "first and last of an empty list through the API: {}", body);
    let _ = Command::new("kill").arg("-TERM").arg(child.id().to_string()).status();
    let _ = child.wait();
    // (the backups the stop made are read-only)
    let _ = Command::new("chmod").args(["-R", "u+rwX"]).arg(&dir).status();
    let _ = std::fs::remove_dir_all(&dir);
}
