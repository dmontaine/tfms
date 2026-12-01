// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The real `tfmd` binary: the administration subcommands, `tfmd serve` on a Unix socket and a
//! loopback port, and the graceful stop on SIGTERM.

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

fn request(sock: &Path, method: &str, path: &str, token: Option<&str>, body: Option<&str>) -> (u16, String) {
    let mut s = UnixStream::connect(sock).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: t\r\nConnection: close\r\n", method, path);
    if let Some(t) = token {
        req.push_str(&format!("Authorization: Bearer {}\r\n", t));
    }
    if method == "PUT" {
        req.push_str("If-None-Match: *\r\n");
    }
    match body {
        Some(b) => req.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", b.len(), b)),
        None => req.push_str("\r\n"),
    }
    s.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    let status = out.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    (status, out.split_once("\r\n\r\n").map(|x| x.1.to_string()).unwrap_or_default())
}

fn spawn_serve(dir: &Path, key: &Path, sock: &Path) -> (std::process::Child, BufReader<std::process::ChildStderr>, Vec<String>) {
    let mut child = tfmd()
        .args(["serve", "--port", "0", "--socket"])
        .arg(sock)
        .arg("--data-dir")
        .arg(dir)
        .arg("--key-file")
        .arg(key)
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut err = BufReader::new(child.stderr.take().unwrap());
    let mut seen = Vec::new();
    let t0 = Instant::now();
    loop {
        let mut l = String::new();
        if err.read_line(&mut l).unwrap() == 0 || t0.elapsed() > Duration::from_secs(20) {
            panic!("tfmd serve did not start: {:?}", seen);
        }
        let done = l.contains("\"msg\":\"listening\"");
        seen.push(l);
        if done {
            break;
        }
    }
    (child, err, seen)
}

#[test]
fn administer_serve_and_stop_gracefully_on_sigterm() {
    let dir = PathBuf::from(format!("/tmp/tfmd-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // A master key file the way the tools read one: 64 hex digits, mode 0600.
    let key = dir.join("master.key");
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key).unwrap();
    f.write_all(format!("{}\n", "ab".repeat(32)).as_bytes()).unwrap();
    drop(f);
    let data = dir.join("data");
    let sock = dir.join("tfmd.sock");

    // An admin: a generated one-time password, shown once; a database; a developer; a token.
    let (code, out, err) = run(&["user", "add", "boss", "--admin", "--generate-password"], &data, &key);
    assert_eq!(code, 0, "{}{}", out, err);
    let pw = out.lines().find_map(|l| l.strip_prefix("one-time password: ")).expect("a one-time password").to_string();
    assert_eq!(run(&["db", "create", "main"], &data, &key).0, 0);
    assert_eq!(run(&["db", "create", "main"], &data, &key).0, 1, "a second create must refuse");
    std::fs::write(dir.join("bob.pw"), "bobs-long-password\n").unwrap();
    let pwfile = dir.join("bob.pw");
    let (code, _, err) = run(&["user", "add", "bob", "--password-file", pwfile.to_str().unwrap()], &data, &key);
    assert_eq!(code, 0, "{}", err);
    // --format json is the API's shape for a list; another value is a usage error (exit 2)
    let (code, out, _) = run(&["user", "list", "--format", "json"], &data, &key);
    assert_eq!(code, 0);
    let j = text::json::parse(out.trim()).expect("JSON");
    assert!(matches!(auth::jx::Get::get(&j, "items"), Some(text::json::Json::Arr(a)) if a.len() == 2), "{}", out);
    assert_eq!(auth::jx::Get::get(&j, "next"), Some(&text::json::Json::Null));
    assert_eq!(run(&["user", "list", "--format", "xml"], &data, &key).0, 2);
    let (code, out, _) = run(&["token", "list", "--format", "json"], &data, &key);
    assert_eq!(code, 0);
    assert!(out.trim().starts_with("{\"items\":[]"), "{}", out);
    let (code, out, _) = run(&["settings", "show", "--format", "json"], &data, &key);
    assert_eq!(code, 0);
    assert!(out.contains("\"items\":[{\"name\""), "{}", out);
    assert_eq!(run(&["user", "role", "bob", "developer", "--db", "nodb"], &data, &key).0, 1, "a grant on a database that does not exist");
    assert_eq!(run(&["user", "role", "bob", "developer", "--db", "main"], &data, &key).0, 0);
    let (code, list, _) = run(&["user", "list"], &data, &key);
    assert_eq!(code, 0);
    assert!(list.contains("boss\tmust-change-password\tadmin(no-admin-password)") && list.contains("bob\tactive\t-\tno-totp\tmain=developer"), "{}", list);
    // The retired names are refused at the command line, naming the roles; so is `--owner`.
    assert_eq!(run(&["user", "role", "bob", "reader", "--db", "main"], &data, &key).0, 1);
    assert_eq!(run(&["user", "add", "zoe", "--owner", "--generate-password"], &data, &key).0, 1);
    // A token needs the person's api flag and the database's switch, both off as delivered.
    let (code, _, terr) = run(&["token", "create", "--user", "bob", "--db", "main", "--role", "developer"], &data, &key);
    assert_eq!(code, 1, "{}", terr);
    assert_eq!(run(&["user", "api", "bob", "on"], &data, &key).0, 0);
    assert_eq!(run(&["db", "api", "main", "on"], &data, &key).0, 0);
    let (code, tok, terr) = run(&["token", "create", "--user", "bob", "--db", "main", "--role", "developer", "--scopes", "read,create,update"], &data, &key);
    assert_eq!(code, 0, "{}", terr);
    assert!(terr.contains("with scopes read,create,update"), "{}", terr);
    // the retired scopes are refused at the command line too, naming the new ones
    let (code, _, rerr) = run(&["token", "create", "--user", "bob", "--db", "main", "--role", "developer", "--scopes", "read,write"], &data, &key);
    assert_eq!(code, 1, "{}", rerr);
    assert!(rerr.contains("create") && rerr.contains("update"), "{}", rerr);
    let token = tok.trim().to_string();
    assert!(token.starts_with("tfmd_"));
    assert!(terr.contains("shown only now"));
    assert_eq!(run(&["token", "create", "--user", "bob", "--db", "main", "--role", "admin"], &data, &key).0, 1, "a token is never admin");

    // Serve.
    let (mut child, mut err_lines, mut seen) = spawn_serve(&data, &key, &sock);
    assert!(seen.iter().any(|l| l.contains("\"msg\":\"audit head\"") && l.contains("\"why\":\"start\"")), "{:?}", seen);
    let mode = std::fs::metadata(&sock).unwrap();
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(mode.permissions().mode() & 0o777, 0o660);
    assert_eq!(request(&sock, "GET", "/health", None, None).0, 200);
    let (st, body) = request(&sock, "POST", "/api/v1/system/session", None, Some(&format!("{{\"name\":\"boss\",\"password\":\"{}\"}}", pw)));
    assert_eq!(st, 200, "{}", body);
    assert!(body.contains("\"state\":\"password_change\""), "the admin's one-time password must be changed first: {}", body);
    let (st, _) = request(&sock, "POST", "/api/v1/dbs/main/files", Some(&token), Some("{\"name\":\"things\"}"));
    assert_eq!(st, 201);
    // a record is written by field name: the field is defined first
    let (st, body) = request(&sock, "POST", "/api/v1/dbs/main/catalog/changes", Some(&token), Some("{\"op\":\"define_field\",\"file\":\"things\",\"name\":\"NOTE\",\"type\":\"text\"}"));
    assert_eq!(st, 200, "{}", body);
    let (st, body) = request(&sock, "PUT", "/api/v1/dbs/main/files/things/records/a", Some(&token), Some("{\"fields\":{\"NOTE\":\"kept\"}}"));
    assert_eq!(st, 201, "{}", body);
    // Stop with SIGTERM: a clean exit, the heads published, the socket gone.
    let t0 = Instant::now();
    assert!(Command::new("kill").arg("-TERM").arg(child.id().to_string()).status().unwrap().success());
    let status = child.wait().unwrap();
    assert!(status.success(), "exit {:?}", status);
    assert!(t0.elapsed() < Duration::from_secs(5), "the stop took {:?}", t0.elapsed());
    let mut rest = String::new();
    err_lines.read_to_string(&mut rest).unwrap();
    seen.push(rest);
    let log = seen.join("");
    assert!(log.contains("\"why\":\"stop\"") && log.contains("\"msg\":\"stopped\""), "{}", log);
    for l in log.lines() {
        assert!(l.starts_with('{') && l.ends_with('}'), "not a JSON log line: {}", l);
    }
    assert!(!sock.exists(), "the socket file is still there");
    assert!(!log.contains(&token) && !log.contains(&pw), "a secret was logged");

    // Started again, the data is there.
    let (mut child, _err, _) = spawn_serve(&data, &key, &sock);
    let (st, body) = request(&sock, "GET", "/api/v1/dbs/main/files/things/records/a", Some(&token), None);
    assert_eq!(st, 200, "{}", body);
    assert!(body.starts_with("{\"id\":\"a\",\"etag\":\"") && body.contains("\"fields\":{\"NOTE\":\"kept\"},\"masked\":[],\"invalid\":{}"), "{}", body);
    let _ = Command::new("kill").arg("-TERM").arg(child.id().to_string()).status();
    assert!(child.wait().unwrap().success());
    // A second server on the same socket is refused while one runs.
    let (mut c1, _e1, _) = spawn_serve(&data, &key, &sock);
    let o = tfmd().args(["serve", "--socket"]).arg(&sock).arg("--data-dir").arg(&data).arg("--key-file").arg(&key).output().unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("is in use by another tfmd process") || String::from_utf8_lossy(&o.stderr).contains("another server is listening"), "{}", String::from_utf8_lossy(&o.stderr));
    let _ = Command::new("kill").arg("-TERM").arg(c1.id().to_string()).status();
    let _ = c1.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_wrong_or_unsafe_key_file_is_refused() {
    let dir = PathBuf::from(format!("/tmp/tfmd-cli-key-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = dir.join("data");
    let key = dir.join("k");
    std::fs::write(&key, "ab".repeat(32)).unwrap(); // mode 0644: group and others may read it
    let (code, _, err) = run(&["db", "create", "x"], &data, &key);
    assert_eq!(code, 1);
    assert!(err.contains("only its owner may have access"), "{}", err);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn user_remove_deactivates_but_keeps_the_record() {
    let dir = PathBuf::from(format!("/tmp/tfmd-cli-rm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let key = dir.join("master.key");
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key).unwrap();
    f.write_all(format!("{}\n", "cd".repeat(32)).as_bytes()).unwrap();
    drop(f);
    let data = dir.join("data");
    assert_eq!(run(&["db", "create", "main"], &data, &key).0, 0);
    assert_eq!(run(&["user", "add", "boss", "--admin", "--generate-password"], &data, &key).0, 0);
    std::fs::write(dir.join("p"), "a-long-password\n").unwrap();
    let pf = dir.join("p");
    assert_eq!(run(&["user", "add", "eve", "--password-file", pf.to_str().unwrap()], &data, &key).0, 0);
    assert_eq!(run(&["user", "role", "eve", "user", "--db", "main"], &data, &key).0, 0);
    assert_eq!(run(&["user", "api", "eve", "on"], &data, &key).0, 0);
    assert_eq!(run(&["db", "api", "main", "on"], &data, &key).0, 0);
    let (c, _tok, _) = run(&["token", "create", "--user", "eve", "--db", "main", "--role", "user"], &data, &key);
    assert_eq!(c, 0);
    let (c, out, err) = run(&["user", "remove", "eve"], &data, &key);
    assert_eq!(c, 0, "{}{}", out, err);
    assert!(out.contains("1 tokens revoked"), "{}", out);
    let (_, list, _) = run(&["user", "list"], &data, &key);
    assert!(list.contains("eve\tremoved"), "{}", list);
    assert!(!list.contains("main=user"));
    let (_, toks, _) = run(&["token", "list"], &data, &key);
    assert!(toks.contains("revoked") && !toks.contains("active"), "{}", toks);
    assert_eq!(run(&["user", "remove", "eve"], &data, &key).0, 1, "removing twice");
    assert_eq!(run(&["user", "remove", "boss"], &data, &key).0, 0, "there is no owner: an admin is removed like anyone");
    assert_eq!(run(&["user", "passwd", "eve", "--password-file", pf.to_str().unwrap()], &data, &key).0, 1, "a removed user takes no password");
    let _ = std::fs::remove_dir_all(&dir);
}
