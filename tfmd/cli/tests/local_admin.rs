// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Local administration through the real binary: with `tfmd serve` running, the administration
//! subcommands go to it through its administration socket (no key file, no lock trouble); with it
//! stopped they work directly on the files. A caller that may not administer is refused.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn tfmd() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_tfmd"));
    c.env_remove("TFMD_MASTER_KEY_FILE").env_remove("CREDENTIALS_DIRECTORY");
    c
}

struct Fx {
    dir: PathBuf,
    data: PathBuf,
    key: PathBuf,
    server: Option<Child>,
}

impl Drop for Fx {
    fn drop(&mut self) {
        if let Some(mut c) = self.server.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn res(o: std::process::Output) -> (i32, String, String) {
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

impl Fx {
    fn new(tag: &str) -> Fx {
        let dir = PathBuf::from(format!("/tmp/tfmd-local-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let key = dir.join("master.key");
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key).unwrap();
        f.write_all(format!("{}\n", "ab".repeat(32)).as_bytes()).unwrap();
        drop(f);
        let fx = Fx { data: dir.join("data"), key, dir, server: None };
        assert_eq!(fx.stopped(&["db", "create", "main"]).0, 0);
        assert_eq!(fx.stopped(&["user", "add", "admin1", "--admin", "--generate-password"]).0, 0);
        fx
    }

    /// With the key file named: the way a direct run works (and what a running server ignores).
    fn stopped(&self, args: &[&str]) -> (i32, String, String) {
        res(tfmd().args(args).arg("--data-dir").arg(&self.data).arg("--key-file").arg(&self.key).output().unwrap())
    }

    /// With NO key file: only a running server can answer.
    fn running(&self, args: &[&str]) -> (i32, String, String) {
        res(tfmd().args(args).arg("--data-dir").arg(&self.data).output().unwrap())
    }

    fn start(&mut self) {
        let sock = self.dir.join("tfmd.sock");
        let mut child = tfmd()
            .args(["serve", "--port", "0", "--socket"])
            .arg(&sock)
            .arg("--data-dir")
            .arg(&self.data)
            .arg("--key-file")
            .arg(&self.key)
            .stderr(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut err = BufReader::new(child.stderr.take().unwrap());
        let t0 = Instant::now();
        loop {
            let mut l = String::new();
            if err.read_line(&mut l).unwrap() == 0 || t0.elapsed() > Duration::from_secs(30) {
                panic!("tfmd serve did not start");
            }
            if l.contains("\"msg\":\"listening\"") {
                break;
            }
        }
        std::mem::forget(err);
        self.server = Some(child);
    }

    fn stop(&mut self) {
        let mut c = self.server.take().unwrap();
        let _ = Command::new("kill").arg("-TERM").arg(c.id().to_string()).status();
        assert!(c.wait().unwrap().success());
    }
}

fn ok(r: (i32, String, String)) -> String {
    assert_eq!(r.0, 0, "{}{}", r.1, r.2);
    r.1
}

#[test]
fn every_administration_command_works_through_a_running_server_and_directly_when_stopped() {
    let mut fx = Fx::new("all");
    let proj = fx.dir.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::create_dir_all(proj.join("programs")).unwrap();
    std::fs::write(proj.join("programs/greet.bas"), "subroutine greet(who)\n   print 'hello ':who\n   return\nend\n").unwrap();
    let p = proj.to_str().unwrap().to_string();
    let orders = ["catalog", "define", "ORDERS", "--db", "main"];
    ok(fx.stopped(&orders));

    // Stopped: direct, with the key file. The read-only answers are the reference.
    let reads: Vec<Vec<&str>> = vec![
        vec!["user", "list"],
        vec!["token", "list"],
        vec!["catalog", "show", "--db", "main"],
        vec!["query", "run", "COUNT ORDERS", "--db", "main"],
        vec!["dump", "--catalog"],
        vec!["job", "list", "--db", "main"],
        vec!["trust", "--list", "--db", "main"],
    ];
    let dump_arg = fx.data.join("main").to_string_lossy().into_owned();
    let with_dump = |r: &Vec<&str>| -> Vec<String> {
        let mut v: Vec<String> = r.iter().map(|s| s.to_string()).collect();
        if r[0] == "dump" {
            v.push(dump_arg.clone());
        }
        v
    };
    let mut reference = Vec::new();
    for r in &reads {
        let v = with_dump(r);
        let a: Vec<&str> = v.iter().map(String::as_str).collect();
        let out = if r[0] == "dump" {
            res(tfmd().args(&a).arg("--key-file").arg(&fx.key).output().unwrap())
        } else {
            fx.stopped(&a)
        };
        reference.push(ok(out));
    }
    let head_stopped = ok(fx.stopped(&["audit", "verify", "--db", "main"]));

    // Running: the same commands, no key file anywhere; the same answers.
    fx.start();
    for (r, want) in reads.iter().zip(&reference) {
        let v = with_dump(r);
        let a: Vec<&str> = v.iter().map(String::as_str).collect();
        let got = ok(fx.running(&a));
        assert_eq!(&got, want, "{:?} answers differently through the server", r);
    }
    assert_eq!(ok(fx.running(&["audit", "verify", "--db", "main"])), head_stopped);
    // Writing commands, through the server.
    let out = ok(fx.running(&["user", "add", "eve", "--generate-password"]));
    assert!(out.contains("created user eve"), "{}", out);
    assert!(ok(fx.running(&["user", "list"])).contains("eve\t"));
    ok(fx.running(&["db", "create", "second"]));
    ok(fx.running(&["catalog", "define", "THINGS", "--db", "second"]));
    assert!(ok(fx.running(&["catalog", "show", "--db", "second"])).contains("THINGS"));
    ok(fx.running(&["user", "role", "eve", "developer", "--db", "main"]));
    ok(fx.running(&["user", "api", "eve", "on"]));
    ok(fx.running(&["db", "api", "main", "on"]));
    let t = ok(fx.running(&["token", "create", "--user", "eve", "--db", "main", "--role", "developer"]));
    assert!(!t.trim().is_empty());
    let out = ok(fx.running(&["project", "deploy", &p, "--db", "main"]));
    assert!(out.contains("deployed version 1 as a CANDIDATE"), "{}", out);
    // promoting is local administration too: it goes through the running server, with no admin mode
    assert!(ok(fx.running(&["deployment", "promote", "1", "--db", "main"])).contains("version 1 is live now"));
    assert!(ok(fx.running(&["project", "check", &p, "--format", "json"])).contains("\"ok\":true"));
    // A relative path means what the caller meant (the server's own directory is elsewhere).
    let r = res(tfmd().current_dir(&fx.dir).args(["project", "deploy", "proj", "--db", "main", "--data-dir"]).arg(&fx.data).output().unwrap());
    assert_eq!(r.0, 0, "{}{}", r.1, r.2);
    // A command the server does not carry out is not sent: `serve` itself, `basic`, `conv` run here.
    let r = res(tfmd().args(["serve", "--port", "0", "--socket"]).arg(fx.dir.join("other.sock")).arg("--data-dir").arg(&fx.data).arg("--key-file").arg(&fx.key).output().unwrap());
    assert_eq!(r.0, 1, "a second server is refused: {}{}", r.1, r.2);

    // Stopped again: direct again, and what was done through the server is there.
    fx.stop();
    assert!(!fx.data.join("tfmd.admin").exists(), "the discovery file is removed at a stop");
    assert!(ok(fx.stopped(&["user", "list"])).contains("eve\t"));
    assert!(ok(fx.stopped(&["catalog", "show", "--db", "second"])).contains("THINGS"));
    ok(fx.stopped(&["audit", "verify", "--db", "main"]));
    ok(fx.stopped(&["audit", "verify", "--db", "second"]));
}

#[test]
fn a_stale_discovery_file_means_no_server_and_the_command_runs_directly() {
    let fx = Fx::new("stale");
    std::fs::write(fx.data.join("tfmd.admin"), format!("{}\n", fx.dir.join("gone.sock").display())).unwrap();
    assert!(ok(fx.stopped(&["user", "list"])).contains("admin1\t"));
    // An explicit --socket that nobody listens on is an error, not a silent direct run.
    let r = res(tfmd().args(["user", "list", "--socket"]).arg(fx.dir.join("none.sock")).arg("--data-dir").arg(&fx.data).arg("--key-file").arg(&fx.key).output().unwrap());
    assert_eq!(r.0, 1);
    assert!(r.2.contains("none.sock"), "{}", r.2);
}

#[test]
fn the_audit_trail_of_a_command_through_the_server_names_local_administration_and_the_uid() {
    let mut fx = Fx::new("actor");
    fx.start();
    ok(fx.running(&["user", "add", "frank", "--generate-password"]));
    ok(fx.running(&["user", "lock", "frank"]));
    fx.stop();
    // The system database's audit journal, read with the key.
    let master = db::master::load(&fx.key).unwrap();
    let d = db::Database::open(&fx.data.join("system"), &master).unwrap();
    let text: Vec<String> = d.journals().audit.entries(0, 100_000).unwrap().into_iter().map(|(_, e)| e.actor).collect();
    let text = text.join("\n");
    let uid = oslayer_uid();
    assert!(text.contains(&format!("local administration, uid {}", uid)), "{}", text);
}

/// Robust 1, R1 / R2: a query nested past the limit (128 levels of brackets, NOT and any) is refused with exit 1 and a message that says
/// "too deep" and the limit - run directly with no server, and sent to a running server's administration socket, which
/// goes on serving.  The depth is counted on the way down: 60,000 levels (the longest one argument may be) cost no stack.
#[test]
fn a_query_nested_past_the_limit_is_refused_with_and_without_a_server() {
    let mut fx = Fx::new("deep");
    ok(fx.stopped(&["catalog", "define", "ORDERS", "--db", "main"]));
    let nots = |n: usize| format!("COUNT ORDERS WHERE {}F1 = \"x\"", "NOT ".repeat(n));
    let brackets = |n: usize| format!("COUNT ORDERS WHERE {}F1 = \"x\"{}", "(".repeat(n), ")".repeat(n));
    let anys = |n: usize| format!("COUNT ORDERS WHERE {}X.F1 = \"x\"{} for X in X.LINES)", "any(".repeat(n), " for X in X.LINES)".repeat(n - 1));
    let past: Vec<(&str, String)> = vec![
        ("129 NOTs", nots(129)),
        ("129 brackets", brackets(129)),
        ("129 any(", anys(129)),
        ("30,000 NOTs", nots(30_000)),
        ("60,000 brackets", brackets(60_000)),
        ("5,000 any(", anys(5_000)),
    ];
    let at: Vec<(&str, String)> = vec![("128 NOTs", nots(128)), ("128 brackets", brackets(128))];
    let check = |run: &dyn Fn(&str) -> (i32, String, String), how: &str| {
        for (what, s) in &past {
            let (code, out, err) = run(s);
            assert_eq!(code, 1, "{} {}: {}{}", how, what, out.chars().take(200).collect::<String>(), err.chars().take(300).collect::<String>());
            assert!(err.contains("too deep") && err.contains("128"), "{} {}: {}", how, what, err.chars().take(300).collect::<String>());
            assert!(err.len() < 2000, "{} {}: the sentence is not echoed back", how, what);
        }
        for (what, s) in &at {
            let (code, out, err) = run(s);
            assert_eq!(code, 0, "{} {}: {}{}", how, what, out, err.chars().take(300).collect::<String>());
        }
    };
    // no server: directly, on the files
    check(&|s| fx.stopped(&["query", "run", s, "--db", "main"]), "no server");
    // a running server: through its administration socket (no key file given: only the server can answer)
    fx.start();
    check(&|s| fx.running(&["query", "run", s, "--db", "main"]), "server");
    // the server is still up and answers an ordinary query
    assert!(ok(fx.running(&["query", "run", "COUNT ORDERS", "--db", "main"])).contains('0'));
    assert!(fx.server.as_mut().unwrap().try_wait().unwrap().is_none(), "the server is still running");
    fx.stop();
}

fn oslayer_uid() -> u32 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    s.lines().find(|l| l.starts_with("Uid:")).unwrap().split_whitespace().nth(2).unwrap().parse().unwrap()
}

#[allow(dead_code)]
fn unused(_: &Path) {}
