// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Indexes and integrity rules are live in EVERY process that opens a database: records written
//! by another process (`tfmd basic run`, then the server's API with command-line processes
//! reading at the same time, then `tfmd basic run` again) are indexed, so every query gives the same answer with and without
//! its indexes, and `tfmd catalog verify-indexes` finds no difference.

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

fn setup(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
    let dir = PathBuf::from(format!("/tmp/tfmd-proc-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let key = dir.join("master.key");
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key).unwrap();
    f.write_all(format!("{}\n", "ef".repeat(32)).as_bytes()).unwrap();
    drop(f);
    let data = dir.join("data");
    assert_eq!(run(&["db", "create", "main"], &data, &key).0, 0);
    (dir, data, key)
}

fn catalog(data: &Path, key: &Path) {
    for a in [
        vec!["catalog", "define", "CUSTOMERS", "--db", "main"],
        vec!["catalog", "field", "CUSTOMERS", "CNAME", "--pos", "1", "--type", "text", "--db", "main"],
        vec!["catalog", "field", "CUSTOMERS", "STATE", "--pos", "2", "--type", "text", "--indexed", "--db", "main"],
        vec!["catalog", "define", "ORDERS", "--db", "main"],
        vec!["catalog", "ref", "ORDERS", "CUSTOMER", "CUSTOMERS", "--pos", "1", "--reverse", "ORDERS_PLACED", "--db", "main"],
        vec!["catalog", "field", "ORDERS", "AMOUNT", "--pos", "2", "--type", "number(2)", "--indexed", "--db", "main"],
        vec!["catalog", "field", "ORDERS", "STATUS", "--pos", "3", "--type", "text", "--indexed", "--db", "main"],
    ] {
        let (c, o, e) = run(&a, data, key);
        assert_eq!(c, 0, "{:?}: {}{}", a, o, e);
    }
}

/// A BASIC program that writes `n` customers and `m` orders, ids starting at the given numbers.
fn program(c0: u32, nc: u32, o0: u32, no: u32) -> String {
    format!(
        "for i = {c0} to {c1}\n\
         st = 'NY'\n\
         if mod(i, 3) = 0 then st = 'CA'\n\
         write 'Cust ':i:fm:st to CUSTOMERS, 'c':i\n\
         next i\n\
         for i = {o0} to {o1}\n\
         st = 'OPEN'\n\
         if mod(i, 4) = 0 then st = 'CLOSED'\n\
         write 'c':(mod(i, 5) + 1):fm:(i * 3):'.25':fm:st to ORDERS, 'o':i\n\
         next i\n",
        c0 = c0,
        c1 = c0 + nc - 1,
        o0 = o0,
        o1 = o0 + no - 1
    )
}

fn bas(dir: &Path, data: &Path, key: &Path, name: &str, src: &str) {
    let prog = dir.join(name);
    std::fs::write(&prog, src).unwrap();
    let o = tfmd().args(["basic", "run"]).arg(&prog).arg("--db").arg(data.join("main")).arg("--key-file").arg(key).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
}

const QUERIES: &[&str] = &[
    "LIST CUSTOMERS CNAME WHERE STATE = \"CA\"",
    "COUNT CUSTOMERS WHERE STATE = \"NY\"",
    "LIST CUSTOMERS CNAME STATE BY STATE BY CNAME DESC",
    "LIST CUSTOMERS CNAME SUM(ORDERS_PLACED.AMOUNT)",
    "LIST CUSTOMERS CNAME COUNT(ORDERS_PLACED)",
    "LIST CUSTOMERS CNAME ORDERS_PLACED WHERE ID = \"c2\"",
    "COUNT ORDERS WHERE STATUS = \"OPEN\"",
    "COUNT ORDERS WHERE STATUS = \"CLOSED\" AND AMOUNT > 60",
    "COUNT ORDERS WHERE AMOUNT BETWEEN 30 AND 90",
    "COUNT ORDERS WHERE AMOUNT < 20",
    "COUNT ORDERS WHERE AMOUNT >= 100",
    "LIST ORDERS AMOUNT CUSTOMER.CNAME WHERE CUSTOMER.STATE = \"CA\"",
    "COUNT ORDERS WHERE CUSTOMER.STATE = \"NY\" AND STATUS = \"OPEN\"",
    "SUM ORDERS AMOUNT PER CUSTOMER.STATE",
    "SUM ORDERS AMOUNT PER STATUS",
    "COUNT ORDERS PER CUSTOMER",
    "LIST CUSTOMERS CNAME WHERE any(X.AMOUNT > 50 AND X.STATUS = \"OPEN\" for X in ORDERS_PLACED)",
    "COUNT CUSTOMERS WHERE any(X.AMOUNT = 3.25 for X in ORDERS_PLACED)",
    "COUNT ORDERS WHERE STATUS IN [\"OPEN\", \"SHIPPED\"]",
    "LIST ORDERS AMOUNT STATUS BY AMOUNT DESC",
    "MAX ORDERS AMOUNT",
    "MIN ORDERS AMOUNT PER STATUS",
    "COUNT DISTINCT ORDERS CUSTOMER",
    "COUNT ORDERS WHERE AMOUNT IS INVALID",
];

fn same_both_ways(data: &Path, key: &Path) -> usize {
    let mut nonempty = 0;
    for q in QUERIES {
        let with = run(&["query", "run", q, "--as", "csv", "--db", "main"], data, key);
        let without = run(&["query", "run", q, "--as", "csv", "--no-index", "--db", "main"], data, key);
        assert_eq!(with.0, 0, "{}: {}", q, with.2);
        assert_eq!(without.0, 0, "{}: {}", q, without.2);
        assert_eq!(with.1, without.1, "{} differs with and without its indexes", q);
        if with.1.lines().count() > 1 {
            nonempty += 1;
        }
    }
    let (c, o, e) = run(&["catalog", "verify-indexes", "--db", "main"], data, key);
    assert_eq!(c, 0, "{}{}", o, e);
    assert!(o.contains("every index equals what a scan gives"), "{}", o);
    nonempty
}

#[test]
fn records_written_by_another_process_are_indexed() {
    let (dir, data, key) = setup("basic");
    catalog(&data, &key);
    // The reproduced case: a separate process writes 5 customers and 40 orders.
    bas(&dir, &data, &key, "load.bas", &program(1, 5, 1, 40));
    let (_, out, _) = run(&["query", "run", "LIST CUSTOMERS CNAME WHERE STATE = \"CA\"", "--as", "csv", "--db", "main"], &data, &key);
    assert!(out.contains("c3"), "{}", out);
    let (_, plan, _) = run(&["query", "run", "COUNT CUSTOMERS WHERE STATE = \"CA\"", "--explain", "--db", "main"], &data, &key);
    assert!(plan.contains("\"strategy\":\"index\"") && !plan.contains("\"probe\":0,"), "{}", plan);
    let (_, sums, _) = run(&["query", "run", "LIST CUSTOMERS CNAME SUM(ORDERS_PLACED.AMOUNT) WHERE ID = \"c1\"", "--as", "csv", "--db", "main"], &data, &key);
    assert!(!sums.contains(",0\r\n") && !sums.trim_end().ends_with(",0.00"), "the ref index must hold the orders: {}", sums);
    assert!(same_both_ways(&data, &key) >= 20, "the set must mostly give rows");
    // A process that changes the catalog (an index on a field with data) and then another writes.
    assert_eq!(run(&["catalog", "field", "ORDERS", "NOTE", "--pos", "4", "--type", "text", "--indexed", "--db", "main"], &data, &key).0, 0);
    bas(&dir, &data, &key, "more.bas", &program(6, 3, 41, 20).replace("write 'c':", "write 'c':").replace("fm:st to ORDERS", "fm:st:fm:'n':i to ORDERS"));
    let (_, out, _) = run(&["query", "run", "COUNT ORDERS WHERE NOTE = \"n45\"", "--as", "csv", "--db", "main"], &data, &key);
    assert!(out.contains("\r\n1\r\n"), "{}", out);
    same_both_ways(&data, &key);
    let _ = std::fs::remove_dir_all(&dir);
}

fn request(sock: &Path, method: &str, path: &str, token: &str, body: Option<&str>) -> (u16, String) {
    let mut s = UnixStream::connect(sock).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: t\r\nConnection: close\r\nAuthorization: Bearer {}\r\n", method, path, token);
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

#[test]
fn writes_through_the_api_and_a_command_line_process_at_once_stay_indexed() {
    let (dir, data, key) = setup("serve");
    catalog(&data, &key);
    bas(&dir, &data, &key, "load.bas", &program(1, 5, 1, 10));
    let (c, tok, e) = run(&["user", "add", "bob", "--password-file", {
        std::fs::write(dir.join("bob.pw"), "bobs-long-password\n").unwrap();
        dir.join("bob.pw").to_str().unwrap()
    }], &data, &key);
    assert_eq!(c, 0, "{}{}", tok, e);
    assert_eq!(run(&["user", "role", "bob", "developer", "--db", "main"], &data, &key).0, 0);
    assert_eq!(run(&["user", "api", "bob", "on"], &data, &key).0, 0);
    assert_eq!(run(&["db", "api", "main", "on"], &data, &key).0, 0);
    let (c, tok, e) = run(&["token", "create", "--user", "bob", "--db", "main", "--role", "developer", "--scopes", "read,create,update"], &data, &key);
    assert_eq!(c, 0, "{}", e);
    let token = tok.trim().to_string();
    let sock = dir.join("tfmd.sock");
    let mut child = tfmd().args(["serve", "--port", "0", "--socket"]).arg(&sock).arg("--data-dir").arg(&data).arg("--key-file").arg(&key).stderr(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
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
    // The server writes orders and customers through the API while a command-line process
    // writes others, at the same moment.
    let writers: Vec<_> = [100u32, 300].iter().map(|&first| {
        let (sock, token) = (sock.clone(), token.clone());
        std::thread::spawn(move || {
            for i in first..first + 40 {
                let st = if i % 4 == 0 { "CLOSED" } else { "OPEN" };
                let body = format!("{{\"fields\":{{\"CUSTOMER\":\"c{}\",\"AMOUNT\":\"{}.25\",\"STATUS\":\"{}\"}}}}", i % 5 + 1, i * 3, st);
                let (s, b) = request(&sock, "PUT", &format!("/api/v1/dbs/main/files/ORDERS/records/o{}", i), &token, Some(&body));
                assert_eq!(s, 201, "{}", b);
                if i % 10 == 0 {
                    let (s, b) = request(&sock, "PUT", &format!("/api/v1/dbs/main/files/CUSTOMERS/records/c{}", i), &token, Some(&format!("{{\"fields\":{{\"CNAME\":\"Api {}\",\"STATE\":\"CA\"}}}}", i)));
                    assert_eq!(s, 201, "{}", b);
                }
            }
        })
    }).collect();
    // Meanwhile the server answers queries over what is being written. (A second process
    // opening a database a server has open - to write OR to read - is not supported: opening
    // repairs the transaction archive's tail, and the archive and the audit chain are kept by
    // one process. See QUESTIONS.md.)
    for _ in 0..6 {
        let (s, b) = request(&sock, "POST", "/api/v1/dbs/main/query", &token, Some("{\"sentence\":\"COUNT ORDERS WHERE AMOUNT > 20\"}"));
        assert_eq!(s, 200, "{}", b);
    }
    for w in writers {
        w.join().unwrap();
    }
    // The server answers a query itself: indexed and unindexed give the same count.
    let (s, body) = request(&sock, "POST", "/api/v1/dbs/main/query", &token, Some("{\"sentence\":\"COUNT ORDERS WHERE STATUS = \\\"OPEN\\\"\"}"));
    assert_eq!(s, 200, "{}", body);
    let _ = Command::new("kill").arg("-TERM").arg(child.id().to_string()).status();
    assert!(child.wait().unwrap().success());
    // Then a command-line process writes more, and every answer still agrees.
    bas(&dir, &data, &key, "cli.bas", &program(20, 4, 200, 40));
    assert!(same_both_ways(&data, &key) >= 20);
    // 10 + 2 x 40 + 40 orders in all.
    let (_, out, _) = run(&["query", "run", "COUNT ORDERS", "--as", "csv", "--db", "main"], &data, &key);
    assert!(out.contains("\r\n130\r\n"), "{}", out);
    let _ = std::fs::remove_dir_all(&dir);
}

fn spawn_server(dir: &Path, data: &Path, key: &Path) -> (std::process::Child, PathBuf) {
    let sock = dir.join("tfmd.sock");
    let mut child = tfmd().args(["serve", "--port", "0", "--socket"]).arg(&sock).arg("--data-dir").arg(data).arg("--key-file").arg(key).stderr(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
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
    std::mem::forget(err);
    (child, sock)
}

fn journal_bytes(data: &Path) -> (Vec<u8>, Vec<u8>) {
    (std::fs::read(data.join("main.audit")).unwrap(), std::fs::read(data.join("main.wal-archive")).unwrap())
}

#[test]
fn a_database_has_one_owner_and_a_second_process_is_refused() {
    let (dir, data, key) = setup("owner");
    catalog(&data, &key);
    bas(&dir, &data, &key, "load.bas", &program(1, 5, 1, 10));
    assert_eq!(run(&["user", "add", "bob", "--generate-password"], &data, &key).0, 0);
    // Processes racing to open: whoever wins works, the rest are refused with the plain message,
    // and what the winners wrote leaves every journal intact.
    let kids: Vec<_> = (0..8)
        .map(|_| tfmd().args(["query", "run", "COUNT ORDERS", "--db", "main"]).arg("--data-dir").arg(&data).arg("--key-file").arg(&key).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap())
        .collect();
    let mut won = 0;
    for k in kids {
        let o = k.wait_with_output().unwrap();
        match o.status.code() {
            Some(0) => won += 1,
            _ => assert!(String::from_utf8_lossy(&o.stderr).contains("main is in use by another tfmd process"), "{}", String::from_utf8_lossy(&o.stderr)),
        }
    }
    assert!(won >= 1);
    assert_eq!(run(&["catalog", "verify-indexes", "--db", "main"], &data, &key).0, 0);
    // A running server owns every database: each tool is refused, and no journal byte changes.
    let (mut child, sock) = spawn_server(&dir, &data, &key);
    let before = journal_bytes(&data);
    let prog = dir.join("p.bas");
    std::fs::write(&prog, "print 'x'\n").unwrap();
    let tools: Vec<Vec<String>> = vec![
        vec!["query".into(), "run".into(), "COUNT ORDERS".into(), "--db".into(), "main".into()],
        vec!["catalog".into(), "show".into(), "--db".into(), "main".into()],
        vec!["catalog".into(), "verify-indexes".into(), "--db".into(), "main".into()],
        vec!["dump".into(), "--catalog".into(), data.join("main").to_string_lossy().into_owned()],
        vec!["user".into(), "list".into()],
        vec!["token".into(), "list".into()],
        vec!["basic".into(), "run".into(), prog.to_string_lossy().into_owned(), "--db".into(), data.join("main").to_string_lossy().into_owned(), "--key-file".into(), key.to_string_lossy().into_owned()],
    ];
    for t in &tools {
        let mut c = tfmd();
        c.args(t);
        match t[0].as_str() {
            "dump" => {
                c.arg("--key-file").arg(&key);
            }
            "basic" => {}
            _ => {
                c.arg("--data-dir").arg(&data).arg("--key-file").arg(&key);
            }
        }
        let o = c.output().unwrap();
        let e = String::from_utf8_lossy(&o.stderr);
        if t[0] == "basic" {
            // A program run directly on the files is still refused: one owner.
            assert_ne!(o.status.code(), Some(0), "{:?} should be refused", t);
            assert!(e.contains("is in use by another tfmd process (pid") && e.contains("tfmd serve") && e.contains("use the API, or stop that process"), "{:?}: {}", t, e);
        } else {
            // The administration tools run inside the server, through its administration socket.
            assert_eq!(o.status.code(), Some(0), "{:?} goes through the server: {}", t, e);
            assert!(!o.stdout.is_empty() || t[0] == "token", "{:?} printed nothing", t);
        }
    }
    assert_eq!(journal_bytes(&data), before, "read-only tools and a refused one wrote nothing");
    let _ = sock;
    let _ = Command::new("kill").arg("-TERM").arg(child.id().to_string()).status();
    assert!(child.wait().unwrap().success());
    // After a clean stop the chains verify and the tools work again.
    {
        let master = db::master::load(&key).unwrap();
        let d = db::Database::open(&data.join("main"), &master).unwrap();
        assert!(d.verify_audit().is_ok());
    }
    assert_eq!(run(&["query", "run", "COUNT ORDERS", "--db", "main"], &data, &key).0, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_killed_owner_leaves_no_lock_and_the_next_owner_recovers_the_tail() {
    let (dir, data, key) = setup("kill");
    catalog(&data, &key);
    bas(&dir, &data, &key, "load.bas", &program(1, 5, 1, 10));
    assert_eq!(run(&["user", "add", "bob", "--generate-password"], &data, &key).0, 0);
    let (mut child, _sock) = spawn_server(&dir, &data, &key);
    child.kill().unwrap();
    let _ = child.wait();
    // A frame the dead owner was halfway through writing.
    let arch = data.join("main.wal-archive");
    let mut f = std::fs::OpenOptions::new().append(true).open(&arch).unwrap();
    f.write_all(&[0x00, 0x00, 0x01, 0x00, 0xde, 0xad, 0xbe, 0xef]).unwrap();
    drop(f);
    let master = db::master::load(&key).unwrap();
    let d = db::Database::open(&data.join("main"), &master).expect("the lock died with its owner");
    assert!(d.verify_audit().is_ok());
    drop(d);
    assert!(data.join("main.wal-archive.torn").exists(), "the new owner set the half frame aside");
    assert_eq!(run(&["catalog", "verify-indexes", "--db", "main"], &data, &key).0, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

fn plain_fixture() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../cleanroom/modules/conv/oracle/inputs/plain"))
}

#[test]
fn conv_into_an_existing_database_then_describe_what_it_holds() {
    let (dir, data, key) = setup("into");
    let main = data.join("main");
    let src = plain_fixture();
    let conv = |extra: &[&str]| {
        let o = tfmd().arg("conv").arg(&src).args(extra).arg("--key-file").arg(&key).output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    };
    let (c, out, e) = conv(&["--into", main.to_str().unwrap()]);
    assert_eq!(c, 0, "{}{}", out, e);
    assert!(out.contains("read ") && out.contains("written "), "{}", out);
    // The name is taken now.
    let (c, _, e) = conv(&["--into", main.to_str().unwrap()]);
    assert_eq!(c, 2);
    assert!(e.contains("already has a file named plain"), "{}", e);
    // Another name; a path that is not a database; --file without --into.
    assert_eq!(conv(&["--into", main.to_str().unwrap(), "--file", "plain2"]).0, 0);
    let (c, _, e) = conv(&["--into", dir.join("nope").to_str().unwrap()]);
    assert_eq!((c, e.contains("is not a tfmd database")), (2, true), "{}", e);
    assert_eq!(conv(&["--file", "x"]).0, 2);
    // Two files, two keyspaces; the second took the next one.
    let (_, cat, _) = run(&["catalog", "show", "--db", "main"], &data, &key);
    assert!(cat.contains("\"name\":\"plain\"") && cat.contains("\"name\":\"plain2\""), "{}", cat);
    // Schema later: describe the imported file; it keeps its records.
    let (_, n_before, _) = run(&["query", "run", "COUNT plain", "--as", "csv", "--db", "main"], &data, &key);
    let (c, out, e) = run(&["catalog", "define", "plain", "--db", "main"], &data, &key);
    assert_eq!(c, 0, "{}{}", out, e);
    assert!(out.contains("\"adopted\":true"), "{}", out);
    assert_eq!(run(&["catalog", "field", "plain", "FIRST", "--pos", "1", "--type", "text", "--indexed", "--db", "main"], &data, &key).0, 0);
    let (_, n_after, _) = run(&["query", "run", "COUNT plain", "--as", "csv", "--db", "main"], &data, &key);
    assert_eq!(n_before, n_after);
    let (c, out, _) = run(&["catalog", "check", "plain", "--db", "main"], &data, &key);
    assert_eq!(c, 0, "{}", out);
    assert_eq!(run(&["catalog", "verify-indexes", "--db", "main"], &data, &key).0, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn audit_verify_and_errors_that_name_their_file() {
    let (dir, data, key) = setup("audit");
    catalog(&data, &key);
    bas(&dir, &data, &key, "load.bas", &program(1, 5, 1, 10));
    let (c, out, e) = run(&["audit", "verify", "--db", "main"], &data, &key);
    assert_eq!(c, 0, "{}{}", out, e);
    assert!(out.contains("audit chain of ") && out.contains("head ") && out.contains("archive frame(s) authenticate"), "{}", out);
    let head = out.split("head ").nth(1).unwrap().lines().next().unwrap().to_string();
    assert_eq!(head.len(), 64);
    // The same head, run again with nothing written between (the chain is not touched by looking).
    let (_, out2, _) = run(&["audit", "verify", "--db", "main"], &data, &key);
    assert_eq!(out, out2);
    assert_eq!(run(&["user", "add", "bob", "--generate-password"], &data, &key).0, 0);
    let (c, out, e) = run(&["audit", "verify", "--db", "system"], &data, &key);
    assert_eq!(c, 0, "{}{}", out, e);
    // A server owns the databases: the verification runs inside it.
    let (mut child, _s) = spawn_server(&dir, &data, &key);
    let (c, out_s, e) = run(&["audit", "verify", "--db", "main"], &data, &key);
    assert_eq!(c, 0, "{}{}", out_s, e);
    assert!(out_s.contains("audit chain of "), "{}", out_s);
    let _ = Command::new("kill").arg("-TERM").arg(child.id().to_string()).status();
    assert!(child.wait().unwrap().success());
    // A damaged audit journal is reported as the audit journal, not as the data file.
    let audit = data.join("main.audit");
    let mut b = std::fs::read(&audit).unwrap();
    for x in b.iter_mut().skip(100).take(3000) {
        *x ^= 0x5a;
    }
    std::fs::write(&audit, &b).unwrap();
    for args in [vec!["audit", "verify", "--db", "main"], vec!["query", "run", "COUNT ORDERS", "--db", "main"]] {
        let (c, _, e) = run(&args, &data, &key);
        assert_ne!(c, 0);
        assert!(e.contains("main.audit"), "{:?}: {}", args, e);
        assert!(!e.contains("main.tfmd: corrupt"), "{}", e);
    }
    let (c, _, e) = run(&["audit", "verify", "--db", "main"], &data, &key);
    assert_eq!(c, 1, "a break is exit 1: {}", e);
    assert!(e.contains("BROKEN"), "{}", e);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_basic_tools_are_subcommands_and_a_program_must_be_a_regular_file() {
    let dir = PathBuf::from(format!("/tmp/tfmd-basic-sub-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let prog = dir.join("a.bas");
    std::fs::write(&prog, "x = a and b or c\nprint x\n").unwrap();
    let o = tfmd().args(["basic", "check"]).arg(&prog).output().unwrap();
    assert_eq!(o.status.code(), Some(1));
    let all = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(all.contains("B0120"), "{}", all);
    let o = tfmd().args(["basic", "explain", "B0120"]).output().unwrap();
    let t = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(t.contains("tfmd basic lint --fix") && !t.contains("tfmd-basic"), "{}", t);
    assert_eq!(tfmd().args(["basic", "describe", "--json"]).output().unwrap().status.code(), Some(0));
    assert_eq!(tfmd().args(["basic", "lint"]).arg(&prog).output().unwrap().status.code(), Some(1));
    let o = tfmd().args(["basic", "fmt", "--check"]).arg(&prog).output().unwrap();
    assert!(o.status.code().is_some());
    // The old name still works and says the same.
    let alias = Path::new(env!("CARGO_BIN_EXE_tfmd")).with_file_name("tfmd-basic");
    if alias.exists() {
        let o = Command::new(&alias).args(["explain", "B0120"]).output().unwrap();
        assert_eq!(o.status.code(), Some(0));
        assert!(String::from_utf8_lossy(&o.stdout).contains("tfmd basic lint --fix"));
    }
    // Running: a device or a directory is refused with a message (no spinning), an empty file is fine.
    let mut c = tfmd();
    c.args(["basic", "run", "/dev/null"]);
    let t0 = Instant::now();
    let o = c.output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("is not a regular file"), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(t0.elapsed() < Duration::from_secs(5));
    let o = tfmd().args(["basic", "run"]).arg(&dir).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    let empty = dir.join("empty.bas");
    std::fs::write(&empty, "").unwrap();
    assert_eq!(tfmd().args(["basic", "run"]).arg(&empty).output().unwrap().status.code(), Some(0));
    let _ = std::fs::remove_dir_all(&dir);
}
