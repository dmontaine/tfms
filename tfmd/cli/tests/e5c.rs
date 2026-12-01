// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! E5c with the real `tfmd` binary: deploy / pull / job on the command line, and the `os` double
//! approval end to end - the user's `os` grant, an administrator's approval of the program's
//! source, the helper process, and its confinement (it cannot read the data directory, the
//! master key or the server's own process files).  The program that uses sequential files is
//! one of the owner's own (`ours/basic/oswrite`).

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

static N: AtomicU32 = AtomicU32::new(0);

fn tfmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tfmd"))
}

struct Fx {
    dir: PathBuf,
    data: PathBuf,
    key: PathBuf,
    sock: PathBuf,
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

impl Fx {
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let o = tfmd().args(args).arg("--data-dir").arg(&self.data).arg("--key-file").arg(&self.key).output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    }

    fn ok(&self, args: &[&str]) -> String {
        let (c, o, e) = self.run(args);
        assert_eq!(c, 0, "{:?}: {}{}", args, o, e);
        o
    }

    /// Users: `dev1` (developer with the os grant), `dev2` (developer without), both in `main`.
    fn new() -> Fx {
        let dir = PathBuf::from(format!("/tmp/tfmd-e5c-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let key = dir.join("master.key");
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key).unwrap();
        f.write_all(format!("{}\n", "cd".repeat(32)).as_bytes()).unwrap();
        drop(f);
        let fx = Fx { data: dir.join("data"), sock: dir.join("tfmd.sock"), key, dir, server: None };
        std::fs::write(fx.dir.join("pw"), "a-long-enough-password\n").unwrap();
        let pw = fx.dir.join("pw");
        let pw = pw.to_str().unwrap();
        fx.ok(&["db", "create", "main"]);
        for u in ["dev1", "dev2"] {
            fx.ok(&["user", "add", u, "--password-file", pw]);
        }
        fx.ok(&["user", "role", "dev1", "developer", "--db", "main"]);
        fx.ok(&["user", "grant", "dev1", "--db", "main", "--os"]);
        fx.ok(&["user", "role", "dev2", "developer", "--db", "main"]);
        fx
    }

    fn token(&self, user: &str, role: &str) -> String {
        self.ok(&["user", "api", user, "on"]);
        self.ok(&["db", "api", "main", "on"]);
        self.ok(&["token", "create", "--user", user, "--db", "main", "--role", role, "--scopes", "read,create,update,delete,deploy,run"]).trim().to_string()
    }

    fn serve(&mut self) {
        let mut child = tfmd()
            .args(["serve", "--port", "0", "--socket"])
            .arg(&self.sock)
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
            if err.read_line(&mut l).unwrap() == 0 || t0.elapsed() > Duration::from_secs(20) {
                panic!("tfmd serve did not start");
            }
            if l.contains("\"msg\":\"listening\"") {
                break;
            }
        }
        // keep draining the log so the server never blocks on a full pipe
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = err.read_to_string(&mut s);
        });
        self.server = Some(child);
    }

    fn http(&self, method: &str, path: &str, token: &str, body: Option<&str>) -> (u16, String) {
        let mut s = UnixStream::connect(&self.sock).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        let mut req = format!("{} {} HTTP/1.1\r\nHost: t\r\nConnection: close\r\nAuthorization: Bearer {}\r\n", method, path, token);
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
}

fn esc(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn bundle(p: &[(&str, &str)]) -> String {
    format!("{{\"programs\":{{{}}}}}", p.iter().map(|(n, s)| format!("{}:{}", esc(n), esc(s))).collect::<Vec<_>>().join(","))
}

/// The digest of a deployed program, from the listing.
fn digest(listing: &str, name: &str) -> String {
    let at = listing.find(&format!("\"name\":\"{}\"", name)).unwrap_or_else(|| panic!("{} not listed: {}", name, listing));
    let rest = &listing[at..];
    let d = rest.find("\"digest\":\"").unwrap() + 10;
    rest[d..d + 64].to_string()
}

#[test]
fn deploy_and_pull_on_the_command_line() {
    let fx = Fx::new();
    let proj = fx.dir.join("proj");
    std::fs::create_dir_all(proj.join("programs")).unwrap();
    // a program is programs/NAME.bas
    std::fs::write(proj.join("programs/greet.bas"), "subroutine greet(who)\n   print 'hello ':who\n   return\nend\n").unwrap();
    std::fs::write(proj.join("programs/main.bas"), "call greet('world')\nstop\n").unwrap();
    std::fs::write(proj.join("README.txt"), "not a program").unwrap();
    let p = proj.to_str().unwrap();
    let out = fx.ok(&["project", "deploy", p, "--db", "main"]);
    assert!(out.contains("deployed version 1 as a CANDIDATE: 2 programs") && out.contains("tfmd deployment promote 1 --db main"), "{}", out);
    // a candidate is not live: nothing is pulled until it is promoted
    let early = fx.dir.join("early");
    let (c, _, e) = fx.run(&["project", "pull", "--db", "main", early.to_str().unwrap()]);
    assert_eq!(c, 1, "{}", e);
    assert!(e.contains("no version is live"), "{}", e);
    let out = fx.ok(&["deployment", "promote", "1", "--db", "main"]);
    assert!(out.contains("version 1 is live now"), "{}", out);
    // a compile error: every diagnostic, a non-zero exit, nothing changed
    std::fs::write(proj.join("programs/broken.bas"), "print nothing.assigned\n").unwrap();
    std::fs::write(proj.join("programs/worse.bas"), "if then then\n").unwrap();
    let (c, _, e) = fx.run(&["project", "deploy", p, "--db", "main"]);
    assert_eq!(c, 1);
    assert!(e.contains("broken.bas:1:") && e.contains("worse.bas:1:") && e.contains("nothing was deployed"), "{}", e);
    std::fs::remove_file(proj.join("programs/broken.bas")).unwrap();
    std::fs::remove_file(proj.join("programs/worse.bas")).unwrap();
    // pull writes the deployed source back, byte for byte
    let out_dir = fx.dir.join("pulled");
    let out = fx.ok(&["project", "pull", "--db", "main", out_dir.to_str().unwrap()]);
    assert!(out.contains("pulled version 1: 2 programs, 0 files"), "{}", out);
    for f in ["greet.bas", "main.bas"] {
        assert_eq!(std::fs::read(out_dir.join("programs").join(f)).unwrap(), std::fs::read(proj.join("programs").join(f)).unwrap(), "{}", f);
    }
    assert!(!out_dir.join("programs").join("broken.bas").exists());
    // a job: defined, run on demand with its output captured, listed, its runs listed, cancelled
    fx.ok(&["job", "schedule", "hello", "main", "--db", "main", "--user", "dev2"]);
    let (c, o, e) = fx.run(&["job", "run", "hello", "--db", "main"]);
    assert_eq!(c, 0, "{}{}", o, e);
    assert_eq!(o, "hello world\n");
    assert!(fx.ok(&["job", "list", "--db", "main"]).contains("hello\tmain\tdev2\ton demand"));
    // --format json is the API's shape: {items, next}
    let j = text::json::parse(&fx.ok(&["job", "list", "--db", "main", "--format", "json"])).expect("job list --format json is JSON");
    let items = auth::jx::Get::arr(&j, "items").expect("items");
    assert_eq!(items.len(), 1, "{}", j.to_text());
    assert_eq!((auth::jx::Get::str(&items[0], "id"), auth::jx::Get::str(&items[0], "program")), (Some("hello"), Some("main")), "{}", j.to_text());
    assert_eq!(auth::jx::Get::get(&j, "next"), Some(&text::json::Json::Null));
    assert_eq!(fx.run(&["job", "list", "--db", "main", "--format", "yaml"]).0, 2, "a bad --format is a usage error");
    assert!(fx.ok(&["job", "runs", "hello", "--db", "main"]).contains("run 1\t"));
    fx.ok(&["job", "cancel", "hello", "--db", "main"]);
    assert_eq!(fx.run(&["job", "run", "hello", "--db", "main"]).0, 1, "a cancelled job is gone");
    // the audit chain still verifies with every one of those entries in it
    let (c, o, e) = fx.run(&["audit", "verify", "--db", "main"]);
    assert_eq!(c, 0, "{}{}", o, e);
}

const OURS_OSWRITE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../ours/basic/oswrite");
const SAVE: &str = "subroutine save_text(path as text, data as text) api\n   call !oswrite(data, path)\n   return\nend\n";
const LOAD: &str = "subroutine load_text(path as text, data as text out) api\n   osread data from path else data = '<missing>'\n   return\nend\n";

fn err_code(body: &str) -> String {
    let at = body.find("\"code\":\"").map(|i| i + 8).unwrap_or(0);
    body[at..].split('"').next().unwrap_or("").to_string()
}

/// The program's own error code of a refusal that is the one 403 (`permission.denied` with the BASIC code in `basic_code`).
fn basic_code(body: &str) -> String {
    let at = body.find("\"basic_code\":\"").map(|i| i + 14).unwrap_or(0);
    body[at..].split('"').next().unwrap_or("").to_string()
}

#[test]
fn os_needs_the_grant_and_a_trust_and_runs_confined_in_a_helper() {
    let mut fx = Fx::new();
    let (dev1, dev2) = (fx.token("dev1", "developer"), fx.token("dev2", "developer"));
    fx.serve();
    let area = fx.dir.join("area");
    std::fs::create_dir_all(&area).unwrap();
    let area_s = area.to_str().unwrap().to_string();
    // the owner's program is written with the forms batch 2a removed: deploy what `tfmd basic convert` makes of it
    let ours = std::fs::read_to_string(OURS_OSWRITE).expect("the owner's own program");
    let ours = basic_check::convert::convert_source("oswrite", &ours, &basic_check::Options::default(), None).text;
    let (st, body) = fx.http("POST", "/api/v1/dbs/main/deployments", &dev1, Some(&bundle(&[("oswrite", &ours), ("save_text", SAVE), ("load_text", LOAD)])));
    assert_eq!(st, 201, "{}", body);
    assert!(body.contains("\"state\":\"candidate\""), "{}", body);
    // a candidate is not live; making it live is administration (here: local administration through the running server)
    fx.ok(&["deployment", "promote", "1", "--db", "main"]);
    let call = |tok: &str, name: &str, args: &str| fx.http("POST", &format!("/api/v1/dbs/main/call/{}", name), tok, Some(&format!("{{\"args\":{}}}", args)));
    let target = format!("{}/out.txt", area_s);
    let save_args = format!("{{\"path\":{},\"data\":\"hello\\nworld\"}}", esc(&target));

    // 1. no os grant: refused (the one 403, the program's code in basic_code), whatever is trusted
    let (st, body) = call(&dev2, "save_text", &save_args);
    assert_eq!((st, err_code(&body).as_str(), basic_code(&body).as_str()), (403, "permission.denied", "sys.os.no_grant"), "{}", body);
    // 2. the grant but no trust: refused, and nothing was made
    let (st, body) = call(&dev1, "save_text", &save_args);
    assert_eq!((st, err_code(&body).as_str(), basic_code(&body).as_str()), (403, "permission.denied", "sys.os.not_approved"), "{}", body);
    assert!(!Path::new(&target).exists());

    // 3. a trust names the source and the paths; paths that reach the data directory are refused
    let (_, listing) = fx.http("GET", "/api/v1/dbs/main/programs", &dev1, None);
    assert!(listing.contains("\"items\":["), "{}", listing);
    let (d_os, d_load) = (digest(&listing, "oswrite"), digest(&listing, "load_text"));
    // Trusting is administration: here, local administration through the running server (root or the
    // tfmd user, no admin mode); over the API it is an admin's, in admin mode (the server tests cover it).
    let approve = |name: &str, d: &str, paths: &[String]| {
        let mut args: Vec<String> = ["trust", name, "--db", "main", "--digest", d].iter().map(|s| s.to_string()).collect();
        for p in paths {
            args.push("--os".into());
            args.push(p.clone());
        }
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        fx.run(&a)
    };
    for bad in [
        vec![format!("{}:rw", fx.dir.to_str().unwrap())], // an ancestor of the data directory
        vec![fx.data.to_str().unwrap().to_string()],
        vec!["/proc".to_string()],
        vec!["/".to_string()],
        vec!["area/relative".to_string()],
        vec![],
    ] {
        let (code, out, err) = approve("oswrite", &d_os, &bad);
        assert_eq!(code, 1, "{:?} -> {}{}", bad, out, err);
    }
    assert_eq!(fx.http("PUT", "/api/v1/dbs/main/programs/oswrite/trust", &dev1, Some("{}")).0, 403, "a developer cannot trust");
    // the old command and the old options are refused, naming the new ones
    let (code, _, err) = fx.run(&["approve", "oswrite", "--db", "main", "--hash", &d_os, "--os", "--path", &area_s]);
    assert_eq!(code, 2, "an old command form is a usage error");
    assert!(err.contains("tfmd trust"), "{}", err);
    let (code, _, err) = fx.run(&["trust", "oswrite", "--db", "main", "--hash", &d_os, "--os", &area_s]);
    assert_eq!(code, 2, "an old option is a usage error");
    assert!(err.contains("--digest"), "{}", err);
    let (code, out, err) = approve("oswrite", &d_os, &[format!("{}:rw", area_s)]);
    assert_eq!(code, 0, "{}{}", out, err);
    let (code, out, err) = approve("load_text", &d_load, &[area_s.clone()]);
    assert_eq!(code, 0, "{}{}", out, err);

    // 4. both approvals in place: the owner's own OURS program writes a file through the helper
    let (st, body) = call(&dev1, "save_text", &save_args);
    assert_eq!(st, 200, "{}", body);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "hello\nworld");
    // and the file reads back through the second approved program; a missing one takes the ELSE
    let (st, body) = call(&dev1, "load_text", &format!("{{\"path\":{}}}", esc(&target)));
    assert_eq!(st, 200, "{}", body);
    assert!(body.contains("\"DATA\":\"hello\\u000aworld\""), "{}", body);
    let (_, body) = call(&dev1, "load_text", &format!("{{\"path\":{}}}", esc(&format!("{}/nope.txt", area_s))));
    assert!(body.contains("\"DATA\":\"<missing>\""), "{}", body);
    // a second write replaces the first (OURS truncates), and is not a no-op
    let (st, _) = call(&dev1, "save_text", &format!("{{\"path\":{},\"data\":\"x\"}}", esc(&target)));
    assert_eq!(st, 200);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "x");
    // the second program is approved read-only, the first read-write: the same user may do each only in its way
    let other = format!("{}/other.txt", fx.dir.display());
    let (st, body) = call(&dev1, "save_text", &format!("{{\"path\":{},\"data\":\"escape\"}}", esc(&other)));
    assert_eq!(st, 422, "{}", body);
    assert!(body.contains("permission denied") && !Path::new(&other).exists(), "{}", body);

    // 5. the helper cannot read the data directory, the master key, the server's memory or anything outside its paths
    let pid = fx.server.as_ref().unwrap().id();
    let secret_paths = [
        format!("{}/main.key", fx.data.display()),
        format!("{}/main.tfmd", fx.data.display()),
        fx.key.display().to_string(),
        format!("/proc/{}/environ", pid),
        format!("/proc/{}/mem", pid),
        "/etc/hostname".to_string(),
    ];
    for p in &secret_paths {
        assert!(Path::new(p).exists() || p.contains("/proc/"), "{} should exist for the test to mean something", p);
        let (st, body) = call(&dev1, "load_text", &format!("{{\"path\":{}}}", esc(p)));
        assert_eq!((st, err_code(&body).as_str()), (422, "sys.file.error"), "{} -> {}", p, body);
        assert!(body.contains("permission denied"), "{} -> {}", p, body);
    }
    // not by a path that climbs out of the approved one either
    let (st, body) = call(&dev1, "load_text", &format!("{{\"path\":{}}}", esc(&format!("{}/../master.key", area_s))));
    assert_eq!(st, 422, "{}", body);
    assert!(!body.contains("cdcdcdcd"), "the key must not come back: {}", body);

    // 6. a change to the program is a different source: it must be approved again
    let changed = format!("{}\n* changed\n", ours);
    let (st, body) = fx.http("POST", "/api/v1/dbs/main/deployments", &dev1, Some(&bundle(&[("oswrite", &changed), ("save_text", SAVE), ("load_text", LOAD)])));
    assert_eq!(st, 201, "{}", body);
    fx.ok(&["deployment", "promote", "2", "--db", "main"]);
    let (st, body) = call(&dev1, "save_text", &save_args);
    assert_eq!((st, err_code(&body).as_str(), basic_code(&body).as_str()), (403, "permission.denied", "sys.os.not_approved"), "{}", body);
    // 7. withdrawing a trust ends it
    fx.ok(&["trust", "--withdraw", "load_text", "--db", "main"]);
    let (st, body) = call(&dev1, "load_text", &format!("{{\"path\":{}}}", esc(&target)));
    assert_eq!((st, err_code(&body).as_str(), basic_code(&body).as_str()), (403, "permission.denied", "sys.os.not_approved"), "{}", body);
    // no helper process is left behind by any of those runs
    std::thread::sleep(Duration::from_millis(300));
    let kids = Command::new("pgrep").args(["-P", &pid.to_string()]).output().unwrap();
    assert!(String::from_utf8_lossy(&kids.stdout).trim().is_empty(), "helper processes left: {}", String::from_utf8_lossy(&kids.stdout));
}
