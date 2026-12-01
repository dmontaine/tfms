// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd key rotate --after-theft` on the real binary (rotation step R2b): a serving `tfmd` killed (SIGKILL) while the SYSTEM database's phase 1
//! is at its swap - inside the one restart, before the server listens - is finished forward by the next start; the command line (which died with
//! it) goes on with `--resume`, typing the new recovery key again, and the rotation ends as if nothing had happened: every key file under the new
//! master, the old master opening none, every value of every database sealed again, the old master gone from the machine.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

static N: AtomicU32 = AtomicU32::new(0);
const BIN: &str = env!("CARGO_BIN_EXE_tfmd");

struct Env {
    root: PathBuf,
}

impl Env {
    fn new() -> Env {
        let root = PathBuf::from(format!("/home/don/vs/r2b-cli-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = db::backup::make::remove_tree(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(root.join("master.key")).unwrap();
        f.write_all(format!("{}\n", "cd".repeat(32)).as_bytes()).unwrap();
        let e = Env { root };
        for args in [&["user", "add", "boss", "--admin", "--generate-password"][..], &["db", "create", "other"][..]] {
            let (c, out, err) = e.run(args, None);
            assert_eq!(c, 0, "{}{}", out, err);
        }
        e
    }

    fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.args(args).arg("--data-dir").arg(self.data()).arg("--key-file").arg(self.root.join("master.key"));
        c
    }

    fn run(&self, args: &[&str], stdin: Option<&str>) -> (i32, String, String) {
        let mut c = self.command(args);
        c.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        if let Some(s) = stdin {
            child.stdin.take().unwrap().write_all(s.as_bytes()).unwrap();
        }
        let o = child.wait_with_output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    }

    fn serve(&self, pause: Option<&str>) -> std::process::Child {
        let mut c = Command::new(BIN);
        c.args(["serve", "--port", "0", "--socket"]).arg(self.root.join("tfmd.sock")).arg("--data-dir").arg(self.data()).arg("--key-file").arg(self.root.join("master.key"));
        if let Some(p) = pause {
            c.env("TFMD_TEST_REKEY_PAUSE", p);
        }
        let mut child = c.stderr(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        let mut err = BufReader::new(child.stderr.take().unwrap());
        let t0 = Instant::now();
        loop {
            let mut l = String::new();
            if err.read_line(&mut l).unwrap() == 0 || t0.elapsed() > Duration::from_secs(60) {
                let _ = child.kill();
                panic!("tfmd serve did not start");
            }
            if l.contains("\"msg\":\"listening\"") {
                break;
            }
        }
        std::thread::spawn(move || {
            let mut sink = String::new();
            while err.read_line(&mut sink).unwrap_or(0) > 0 {
                sink.clear();
            }
        });
        child
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = db::backup::make::remove_tree(&self.root);
    }
}

fn terminate(mut server: std::process::Child) {
    unsafe {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        kill(server.id() as i32, 15);
    }
    let _ = server.wait();
}

#[test]
fn a_serving_tfmd_killed_inside_the_restart_is_finished_forward_and_the_command_goes_on_with_resume() {
    let e = Env::new();
    let old = crypto::SecretKey::from_bytes(&[0xcd; 32]);
    let records = 6u32;
    {
        let d = db::Database::open(&e.data().join("other"), &old).unwrap();
        for op in [
            r#"{"op":"create_file","file":"ORDERS"}"#,
            r#"{"op":"define_field","file":"ORDERS","name":"CUST","pos":1,"type":"text"}"#,
            r#"{"op":"define_field","file":"ORDERS","name":"SECRET","pos":2,"type":"text","encrypted":true}"#,
        ] {
            d.catalog().apply("tester", "local", &text::json::parse(op).unwrap()).unwrap();
        }
        let row = d.catalog().state().files["ORDERS"].row.clone();
        for i in 1..=records {
            let id = format!("A{:04}", i);
            let sealed = d.crypt().seal_field_value(&row.id, row.key_fid(2), id.as_bytes(), format!("S-{}", i).as_bytes());
            let data = catalog::rec::set_field(&catalog::rec::set_field(b"", 1, format!("C{}", i).as_bytes()), 2, &sealed);
            d.session().write(row.ks, id.as_bytes(), &data).unwrap();
        }
    }
    // a first backup of everything makes the old kit, the old lock
    let (c, out, err) = e.run(&["backup", "now", "--all"], None);
    assert_eq!(c, 0, "{}{}", out, err);
    let stolen_system_key = std::fs::read(e.data().join("system.key")).unwrap();
    let kit_file = e.root.join("kit.txt");

    // a serving tfmd that waits at the first swap it makes - the system database's, inside the restart - and a command that asks for the remedy
    let mut server = e.serve(Some("swapping"));
    let mut cmd = e.command(&["key", "rotate", "--after-theft"]);
    cmd.arg("--kit-out").arg(&kit_file);
    let mut client = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    client.stdin.take().unwrap().write_all(b"ROTATE\n").unwrap();
    let intent = e.data().join("system.rotate.intent");
    let t0 = Instant::now();
    loop {
        if std::fs::read_to_string(&intent).is_ok_and(|t| t.contains("\"state\": \"swapping\"")) {
            break;
        }
        if t0.elapsed() > Duration::from_secs(120) {
            let _ = client.kill();
            let o = client.wait_with_output().unwrap();
            let _ = server.kill();
            panic!("the system database's intent never said swapping: {} {}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    server.kill().unwrap(); // SIGKILL, inside the restart
    let _ = server.wait();
    let _ = client.kill();
    let _ = client.wait();
    assert!(intent.exists(), "the swap was cut short");
    // both masters are on the machine: the old key file and the incoming one
    assert!(e.root.join("master.key.next").exists());

    // the next start finishes the system database forward (it opens the data: the swap, phase 2, the system keys) and waits for the new kit
    let server = e.serve(None);
    let t0 = Instant::now();
    loop {
        let (c, out, err) = e.run(&["key", "status", "--format", "json"], None);
        assert_eq!(c, 0, "{}{}", out, err);
        if out.contains("\"state\":\"kit\"") && !intent.exists() {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(120), "the restart never finished the system database: {}", out);
        std::thread::sleep(Duration::from_millis(100));
    }
    // the new kit's paper: the one line of the file the first command wrote
    let line = std::fs::read_to_string(&kit_file).unwrap().lines().find(|l| l.trim().starts_with("TFMD-K2-")).unwrap().trim().to_string();
    let (c, out, err) = e.run(&["key", "rotate", "--resume", "--format", "json"], Some(&format!("{}\n", line)));
    assert_eq!(c, 0, "{}{}", out, err);
    assert!(out.contains("\"state\":\"finished\"") && out.contains("\"kind\":\"after_theft\""), "{}", out);
    terminate(server);

    // the old master is gone and opens nothing; the new one is the key file
    assert!(!e.root.join("master.key.next").exists());
    let new = db::master::load(&e.root.join("master.key")).unwrap();
    assert_ne!(new.as_bytes(), old.as_bytes());
    for n in ["system", "other"] {
        let p = db::Paths::of(&e.data().join(n));
        assert!(db::keyfile::read_v2(&p, &old).is_err(), "{}: the old master opens the key file", n);
        let kf = db::keyfile::read_v2(&p, &new).unwrap();
        assert_eq!((kf.master_gen, kf.db_key_gen(), kf.field_root_gen()), (2, 2, 2), "{}", n);
        assert!(kf.db_key.kept.is_empty() && kf.db_key.next.is_none());
    }
    // the system key file the thief holds (a copy of the one before) opens with the old master only and is not the one in place
    assert_ne!(stolen_system_key, std::fs::read(e.data().join("system.key")).unwrap());
    let kf = db::keyfile::read_v2(&db::Paths::of(&e.data().join("system")), &new).unwrap();
    let s = kf.system.unwrap();
    assert_eq!((s.token.gen(), s.totp.gen(), s.ai.gen()), (2, 2, 2));
    assert!(s.totp.kept.is_empty() && s.ai.kept.is_empty(), "the older TOTP and provider keys are not kept after the finish");
    // every value of `other` is sealed again (e3 of generation 2) and opens
    let d = db::Database::open(&e.data().join("other"), &new).unwrap();
    assert_eq!(db::rekey::phase2_owed(&d), db::rekey::Owed::No);
    let st = d.catalog().state();
    let row = &st.files["ORDERS"].row;
    let ring = d.crypt().field_ring(&row.id, row.key_fid(2));
    for i in 1..=records {
        let id = format!("A{:04}", i);
        let v = store::Reader::get(d.store().as_ref(), row.ks, id.as_bytes()).unwrap().unwrap();
        let sealed = catalog::rec::field_slice(&v, 2);
        assert!(sealed.starts_with(b"\x01e3:2:"), "{} is e3 of generation 2", id);
        let plain = record::enc::open_value(&ring, record::enc::Bound { file_id: &row.id, fid: row.key_fid(2) }, id.as_bytes(), sealed).unwrap();
        assert_eq!(plain, format!("S-{}", i).into_bytes());
    }
    drop(d);
    // nothing is left of the rotation on disk
    let left: Vec<String> = std::fs::read_dir(e.data()).unwrap().flatten().map(|x| x.file_name().to_string_lossy().into_owned()).filter(|n| n.contains(".next") || n.contains(".rotate.intent") || n.ends_with(".prev") || n.ends_with(".new") || n.ends_with(".partial")).collect();
    assert!(left.is_empty(), "{:?}", left);
    // the kit the paper made opens the lock to the new master, and it is the new kit in `key status`
    let lock = std::fs::read(e.data().join("recovery.lock")).unwrap();
    let secret = db::recovery::decode(line.as_bytes()).unwrap();
    let h = db::recovery::read_lock(&lock).unwrap();
    let k = db::recovery::derive(&secret, &h.params).unwrap();
    assert_eq!(db::recovery::open_lock(&lock, &k).unwrap().as_bytes(), new.as_bytes());
    let (c, out, err) = e.run(&["key", "status", "--format", "json"], None);
    assert_eq!(c, 0, "{}{}", out, err);
    assert!(out.contains(&format!("\"kit_id\":\"{}\"", h.kit_id_text())) && out.contains("\"rotation\":null"), "{}", out);
}

#[test]
fn a_database_made_with_tfmd_db_create_while_an_after_theft_waits_is_under_the_new_master_and_is_finished_with_the_rest() {
    // R2b fix 1, item A: `--after-theft --pause` waits at the first boundary after the system database; `tfmd db create mid` goes to the
    // serving process, which holds the new master: the database is made under it with its number, and the finish does not say `finished`
    // before `mid` is rekeyed like the others
    let e = Env::new();
    let server = e.serve(None);
    let kit_file = e.root.join("kit.txt");
    let mut cmd = e.command(&["key", "rotate", "--after-theft", "--pause", "--format", "json"]);
    cmd.arg("--kit-out").arg(&kit_file);
    let mut client = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    client.stdin.take().unwrap().write_all(b"ROTATE\n").unwrap();
    let o = client.wait_with_output().unwrap();
    assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    // it waits (paused) with `other` not yet touched
    let (c, out, err) = e.run(&["key", "status", "--format", "json"], None);
    assert_eq!(c, 0, "{}{}", out, err);
    assert!(out.contains("\"state\":\"files\"") && out.contains("\"paused\":true"), "{}", out);
    let (c, out, err) = e.run(&["db", "create", "mid"], None);
    assert_eq!(c, 0, "{}{}", out, err);
    let new = db::master::load(&e.root.join("master.key")).unwrap();
    let h = db::keyfile::header_of(&std::fs::read(e.data().join("mid.key")).unwrap()).unwrap();
    assert_eq!((h.1, h.2), (2, db::keyfile::fingerprint(&new)), "made under the new master, carrying its number (not the first generation)");
    // the finish: `mid` is done like `other`
    let line = std::fs::read_to_string(&kit_file).unwrap().lines().find(|l| l.trim().starts_with("TFMD-K2-")).unwrap().trim().to_string();
    let (c, out, err) = e.run(&["key", "rotate", "--resume", "--format", "json"], Some(&format!("{}\n", line)));
    assert_eq!(c, 0, "{}{}", out, err);
    assert!(out.contains("\"state\":\"finished\""), "{}", out);
    terminate(server);
    for n in ["system", "other", "mid"] {
        let kf = db::keyfile::read_v2(&db::Paths::of(&e.data().join(n)), &new).unwrap();
        assert_eq!((kf.master_gen, kf.db_key_gen(), kf.field_root_gen()), (2, 2, 2), "{}", n);
    }
    // the old master opens no key file of the directory
    let old = crypto::SecretKey::from_bytes(&[0xcd; 32]);
    for n in ["system", "other", "mid"] {
        assert!(db::keyfile::read_v2(&db::Paths::of(&e.data().join(n)), &old).is_err(), "{}", n);
    }
}

/// A database with `records` records of two fields, the second encrypted (so phase 2 has values to seal again).
fn fill(base: &std::path::Path, old: &crypto::SecretKey, records: u32) {
    let d = db::Database::open(base, old).unwrap();
    for op in [
        r#"{"op":"create_file","file":"ORDERS"}"#,
        r#"{"op":"define_field","file":"ORDERS","name":"CUST","pos":1,"type":"text"}"#,
        r#"{"op":"define_field","file":"ORDERS","name":"SECRET","pos":2,"type":"text","encrypted":true}"#,
    ] {
        d.catalog().apply("tester", "local", &text::json::parse(op).unwrap()).unwrap();
    }
    let row = d.catalog().state().files["ORDERS"].row.clone();
    for i in 1..=records {
        let id = format!("A{:05}", i);
        let sealed = d.crypt().seal_field_value(&row.id, row.key_fid(2), id.as_bytes(), format!("S-{}", i).as_bytes());
        let data = catalog::rec::set_field(&catalog::rec::set_field(b"", 1, format!("C{}", i).as_bytes()), 2, &sealed);
        d.session().write(row.ks, id.as_bytes(), &data).unwrap();
    }
}

/// One request to the API of the serving `tfmd` over its Unix socket: (status, set-cookie value, body).
fn api(sock: &std::path::Path, method: &str, path: &str, cookie: Option<&str>, csrf: Option<&str>, body: Option<&str>) -> (u16, Option<String>, String) {
    use std::io::Read;
    let mut req = format!("{} {} HTTP/1.1\r\nHost: tfmd\r\nConnection: close\r\n", method, path);
    if let Some(c) = cookie {
        req.push_str(&format!("Cookie: __Host-tfmd={}\r\n", c));
    }
    if let Some(c) = csrf {
        req.push_str(&format!("X-CSRF-Token: {}\r\n", c));
    }
    match body {
        Some(b) => req.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", b.len(), b)),
        None => req.push_str("\r\n"),
    }
    let mut s = std::os::unix::net::UnixStream::connect(sock).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    s.write_all(req.as_bytes()).unwrap();
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw);
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or_else(|| panic!("no response head: {:?}", String::from_utf8_lossy(&raw)));
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.split("\r\n");
    let status: u16 = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
    let cookie = lines.filter_map(|l| l.split_once(':')).find(|(k, _)| k.eq_ignore_ascii_case("set-cookie")).map(|(_, v)| v.trim().split(';').next().unwrap().split_once('=').unwrap().1.to_string());
    (status, cookie, String::from_utf8_lossy(&raw[split + 4..]).into_owned())
}

/// The codes of every entry of the system audit (all pages), read as an elevated administrator through `GET /api/v1/system/audit`.
fn system_audit_codes(sock: &std::path::Path) -> Vec<String> {
    use auth::jx::Get;
    let code = |secret: &[u8]| format!("{:06}", auth::totp::totp(secret, std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(), 6));
    let secret = b"admin-secret-of-the-test".to_vec();
    let (st, cookie, body) = api(sock, "POST", "/api/v1/system/session", None, None, Some(r#"{"name":"adm","password":"correct-horse-battery"}"#));
    assert_eq!(st, 200, "{}", body);
    let cookie = cookie.unwrap();
    let mut csrf = text::json::parse(&body).unwrap().str("csrf").map(str::to_string);
    if text::json::parse(&body).unwrap().str("state") == Some("mfa_required") {
        let (st, _, body) = api(sock, "POST", "/api/v1/system/session/totp", Some(&cookie), csrf.as_deref(), Some(&format!("{{\"code\":\"{}\"}}", code(&secret))));
        assert_eq!(st, 200, "{}", body);
        csrf = text::json::parse(&body).unwrap().str("csrf").map(str::to_string).or(csrf);
    }
    let (st, _, body) = api(sock, "POST", "/api/v1/system/session/elevate", Some(&cookie), csrf.as_deref(), Some(&format!("{{\"admin_password\":\"admin-tangerine-staple-9\",\"code\":\"{}\"}}", code(&secret))));
    assert_eq!(st, 200, "{}", body);
    let mut codes = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let path = match &cursor {
            None => "/api/v1/system/audit?page_size=1000".to_string(),
            Some(c) => format!("/api/v1/system/audit?page_size=1000&cursor={}", c),
        };
        let (st, _, body) = api(sock, "GET", &path, Some(&cookie), csrf.as_deref(), None);
        assert_eq!(st, 200, "{}", body);
        let j = text::json::parse(&body).unwrap();
        if let Some(text::json::Json::Arr(items)) = j.get("items") {
            codes.extend(items.iter().filter_map(|i| i.str("code").map(str::to_string)));
        }
        cursor = j.str("next").map(str::to_string);
        if cursor.is_none() {
            return codes;
        }
    }
}

#[test]
fn key_rotate_pause_is_not_refused_while_a_resume_runs_the_rotation_and_every_wait_and_resume_is_in_the_system_audit() {
    // R2b fix 2: two real processes.  `--resume` runs the rotation (its process alive, the rotation in `files` / `values`); a second process
    // `key rotate --pause` is NOT turned away by the one-at-a-time lock (it starts nothing: it asks), exits 0, the engine stops at its next
    // database boundary, `paused` is true and the `--resume` process ends with exit 0.  Then every wait and every resume is in the audit.
    let e = Env::new();
    let old = crypto::SecretKey::from_bytes(&[0xcd; 32]);
    for n in 0..6 {
        let name = format!("d{}", n);
        let (c, out, err) = e.run(&["db", "create", &name], None);
        assert_eq!(c, 0, "{}{}", out, err);
        fill(&e.data().join(&name), &old, 1500);
    }
    {
        // an administrator who can read the system audit (made before the server starts, as the other tests make their people)
        let sys = auth::System::open(&e.data(), &old, auth::Config { moderate_hash: false, ..auth::Config::default() }).unwrap();
        sys.add_user("adm", "", "correct-horse-battery", true, false, "test").unwrap();
        sys.set_totp("adm", b"admin-secret-of-the-test", "test").unwrap();
        sys.set_admin_password("adm", "admin-tangerine-staple-9", "test").unwrap();
    }
    let server = e.serve(None);
    let kit_file = e.root.join("kit.txt");
    let mut cmd = e.command(&["key", "rotate", "--after-theft", "--pause", "--format", "json"]);
    cmd.arg("--kit-out").arg(&kit_file);
    let mut client = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    client.stdin.take().unwrap().write_all(b"ROTATE\n").unwrap();
    let o = client.wait_with_output().unwrap();
    assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    let line = std::fs::read_to_string(&kit_file).unwrap().lines().find(|l| l.trim().starts_with("TFMD-K2-")).unwrap().trim().to_string();
    let (c, out, _) = e.run(&["key", "status", "--format", "json"], None);
    assert!(c == 0 && out.contains("\"state\":\"files\"") && out.contains("\"paused\":true"), "{}", out);

    // `--resume` runs it
    let mut resume = e.command(&["key", "rotate", "--resume", "--format", "json"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    resume.stdin.take().unwrap().write_all(format!("{}\n", line).as_bytes()).unwrap();
    let t0 = Instant::now();
    loop {
        let (c, out, err) = e.run(&["key", "status", "--format", "json"], None);
        assert_eq!(c, 0, "{}{}", out, err);
        if out.contains("\"paused\":false") && (out.contains("\"state\":\"files\"") || out.contains("\"state\":\"values\"")) {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(120) && !out.contains("\"rotation\":null"), "the rotation never ran: {}", out);
        std::thread::sleep(Duration::from_millis(20));
    }
    // the second process: asks it to wait - not refused by the lock the running `--resume` holds
    let (c, out, err) = e.run(&["key", "rotate", "--pause"], None);
    assert_eq!(c, 0, "--pause alone while the rotation runs: {}{}", out, err);
    assert!(!err.contains("another") && err.contains("will wait"), "{}", err);
    let o = resume.wait_with_output().unwrap();
    assert_eq!(o.status.code(), Some(0), "the --resume that ran it ends at the boundary: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stdout).contains("\"state\":\"started\""), "{}", String::from_utf8_lossy(&o.stdout));
    let (c, out, _) = e.run(&["key", "status", "--format", "json"], None);
    assert!(c == 0 && out.contains("\"paused\":true") && !out.contains("\"rotation\":null"), "it waits, paused true, not finished: {}", out);
    // already waiting: exit 1
    let (c, _, err) = e.run(&["key", "rotate", "--pause"], None);
    assert_eq!(c, 1, "{}", err);
    // `--resume` again goes on to the end; then nothing runs: `--pause` exits 1
    let (c, out, err) = e.run(&["key", "rotate", "--resume", "--format", "json"], None);
    assert_eq!(c, 0, "{}{}", out, err);
    assert!(out.contains("\"state\":\"finished\""), "{}", out);
    let (c, _, err) = e.run(&["key", "rotate", "--pause"], None);
    assert_eq!(c, 1, "{}", err);
    // R2b fix 3 item 2: `--resume` with nothing waiting exits 1 ("no rotation is waiting") and makes nothing
    let (c, out, err) = e.run(&["key", "rotate", "--resume", "--format", "json"], None);
    assert_eq!(c, 1, "{}{}", out, err);
    assert!(err.contains("no rotation is waiting") && !out.contains("\"state\":\"finished\""), "{}{}", out, err);
    // item 3: `backup prune --help` has its own line for --retired
    let (c, out, err) = e.run(&["backup", "prune", "--help"], None);
    assert_eq!(c, 0, "{}{}", out, err);
    assert!(out.lines().any(|l| l.trim_start().starts_with("--retired removes the backups, off-site copies, closed archives and before-restore")), "{}", out);

    // the audit: two waits (the first boundary, and the one asked for while it ran) and two resumes
    let codes = system_audit_codes(&e.root.join("tfmd.sock"));
    let n = |c: &str| codes.iter().filter(|x| x.as_str() == c).count();
    assert_eq!((n("key.rotate_waiting"), n("key.rotate_continued")), (2, 2), "{:?}", codes);
    terminate(server);
}
