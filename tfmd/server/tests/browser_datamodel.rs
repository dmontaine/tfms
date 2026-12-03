// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! W6a, the Data model page in a real browser (headless Chrome over the DevTools protocol, the harness of `browser_studio.rs`, copied):
//! the cards with their rows, a group as a table inside the card, the lines from a field's row, the health badge, the MV view, the sample
//! record (a sensitive file shows nothing), the keyboard path (Tab to a card, arrows down its rows, Enter for details, Shift with an
//! arrow to move it, + - 0 to zoom), a drag, "Save layout" (one project file, nothing else lost), the text view, the SVG export, no
//! content security policy violation, light and dark, and a phone with the text view first.  A catalog of seventy files shows at most
//! sixty cards and finds the path between two files.  Skipped, saying so, when no Chrome / Chromium is installed.
#![allow(dead_code)]

mod common;

use auth::jx::Get;
use auth::Level;
use common::*;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};
use text::json::{self, Json};

fn chrome_path() -> Option<&'static str> {
    ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"].into_iter().find(|b| Command::new(b).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok())
}

struct Browser {
    child: Child,
    w: std::fs::File,
    rx: Receiver<String>,
    next: u64,
    session: String,
    pub events: Vec<Json>,
    dir: PathBuf,
}

impl Browser {
    fn launch(chrome: &str) -> Browser {
        static LAUNCHES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = PathBuf::from(format!("/tmp/wmv-chrome-{}-{}-{}", std::process::id(), http::timefmt::now_ms(), LAUNCHES.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        std::fs::create_dir_all(&dir).unwrap();
        let (fin, fout) = (dir.join("in"), dir.join("out"));
        for f in [&fin, &fout] {
            assert!(Command::new("mkfifo").arg(f).status().unwrap().success());
        }
        let script = format!(
            "exec {} --headless=new --no-sandbox --disable-gpu --no-first-run --disable-extensions --user-data-dir={} --remote-debugging-pipe about:blank 3<{} 4>{}",
            chrome,
            dir.join("profile").display(),
            fin.display(),
            fout.display()
        );
        let child = Command::new("sh").arg("-c").arg(script).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let w = std::fs::OpenOptions::new().write(true).open(&fin).unwrap();
        let mut r = std::fs::File::open(&fout).unwrap();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let mut tmp = [0u8; 65536];
            loop {
                match r.read(&mut tmp) {
                    Ok(0) | Err(_) => return,
                    Ok(n) => {
                        buf.extend_from_slice(&tmp[..n]);
                        while let Some(i) = buf.iter().position(|&b| b == 0) {
                            let msg: Vec<u8> = buf.drain(..=i).take(i).collect();
                            if tx.send(String::from_utf8_lossy(&msg).into_owned()).is_err() {
                                return;
                            }
                        }
                    }
                }
            }
        });
        let mut b = Browser { child, w, rx, next: 0, session: String::new(), events: Vec::new(), dir };
        let t = b.call("Target.createTarget", "{\"url\":\"about:blank\"}", false);
        let target = t.get("targetId").and_then(|x| match x { Json::Str(s) => Some(s.clone()), _ => None }).expect("a target");
        let a = b.call("Target.attachToTarget", &format!("{{\"targetId\":\"{}\",\"flatten\":true}}", target), false);
        b.session = a.str("sessionId").expect("a session").to_string();
        for d in ["Page.enable", "Runtime.enable", "Log.enable"] {
            b.call(d, "{}", true);
        }
        b
    }

    fn call(&mut self, method: &str, params: &str, in_session: bool) -> Json {
        self.next += 1;
        let id = self.next;
        let sess = if in_session { format!(",\"sessionId\":\"{}\"", self.session) } else { String::new() };
        let msg = format!("{{\"id\":{},\"method\":\"{}\",\"params\":{}{}}}", id, method, params, sess);
        self.w.write_all(msg.as_bytes()).unwrap();
        self.w.write_all(&[0]).unwrap();
        let t0 = Instant::now();
        loop {
            let m = self.rx.recv_timeout(Duration::from_secs(30)).unwrap_or_else(|_| panic!("no answer to {} after {:?}", method, t0.elapsed()));
            let j = json::parse(&m).unwrap();
            if j.num("id") == Some(id) {
                if let Some(e) = j.get("error") {
                    panic!("{} failed: {}", method, e.to_text());
                }
                return j.get("result").cloned().unwrap_or(Json::Null);
            }
            self.events.push(j);
        }
    }

    fn eval(&mut self, expr: &str) -> Json {
        let params = format!("{{\"expression\":{},\"awaitPromise\":true,\"returnByValue\":true}}", Json::Str(expr.to_string()).to_text());
        let r = self.call("Runtime.evaluate", &params, true);
        if let Some(d) = r.get("exceptionDetails") {
            panic!("the page script failed: {}\nexpression: {}", d.to_text(), expr);
        }
        r.get("result").and_then(|x| x.get("value")).cloned().unwrap_or(Json::Null)
    }

    fn eval_str(&mut self, expr: &str) -> String {
        match self.eval(expr) {
            Json::Str(s) => s,
            other => other.to_text(),
        }
    }

    fn wait_for(&mut self, cond: &str, what: &str) {
        let t0 = Instant::now();
        loop {
            if matches!(self.eval(&format!("(() => {{ try {{ return Boolean({}); }} catch (e) {{ return false; }} }})()", cond)), Json::Bool(true)) {
                return;
            }
            if t0.elapsed() > Duration::from_secs(15) {
                let page = self.eval_str("(() => { try { return location.href + ' | ' + document.body.innerText.slice(0, 600) + ' | main: ' + document.getElementById('main').outerHTML.slice(0, 600); } catch (e) { return '(no page)'; } })()");
                let bad = self.problems();
                panic!("waited 15 s for {} ({}); the page shows: {}; problems: {:?}", what, cond, page, bad);
            }
            std::thread::sleep(Duration::from_millis(60));
        }
    }

    fn navigate(&mut self, url: &str) {
        let target = Json::Str(url.to_string()).to_text();
        self.eval(&format!("(() => {{ try {{ if (location.href.split('#')[0] !== {}.split('#')[0]) document.documentElement.dataset.ready = 'false'; }} catch (e) {{}} return true; }})()", target));
        self.call("Page.navigate", &format!("{{\"url\":{}}}", Json::Str(url.to_string()).to_text()), true);
        self.wait_for("document.documentElement.dataset.ready === 'true'", "the console to start");
        self.install();
    }

    fn install(&mut self) {
        self.eval(
            r#"window.T = {
  el(s) { const e = document.querySelector(s); if (!e) throw new Error('nothing matches ' + s + ' on: ' + document.body.innerText.slice(0, 300)); return e; },
  set(s, v) { const e = this.el(s); e.value = v; e.dispatchEvent(new Event('input', { bubbles: true })); e.dispatchEvent(new Event('change', { bubbles: true })); return true; },
  click(s) { this.el(s).click(); return true; },
  text(s) { const e = document.querySelector(s); return e ? e.textContent : null; },
}; true"#,
        );
    }

    fn set(&mut self, sel: &str, v: &str) {
        self.eval(&format!("T.set({}, {})", Json::Str(sel.into()).to_text(), Json::Str(v.into()).to_text()));
    }
    fn click(&mut self, sel: &str) {
        self.eval(&format!("T.click({})", Json::Str(sel.into()).to_text()));
    }
    fn text(&mut self, sel: &str) -> String {
        self.eval_str(&format!("T.text({}) ?? ''", Json::Str(sel.into()).to_text()))
    }
    fn wait_sel(&mut self, sel: &str) {
        self.wait_for(&format!("document.querySelector({})", Json::Str(sel.into()).to_text()), sel);
    }
    fn goto(&mut self, hash: &str) {
        self.eval(&format!("location.hash = {}; true", Json::Str(hash.into()).to_text()));
    }
    fn count(&mut self, sel: &str) -> usize {
        self.eval_str(&format!("String(document.querySelectorAll({}).length)", Json::Str(sel.into()).to_text())).parse().unwrap()
    }

    /// A key with modifiers (1 alt, 2 ctrl, 4 meta, 8 shift), as a keyboard sends it.
    fn press(&mut self, key: &str, code: &str, vk: u32, text: &str, modifiers: u32) {
        for ty in ["keyDown", "keyUp"] {
            let t = if ty == "keyDown" && !text.is_empty() { format!(",\"text\":\"{}\"", text) } else { String::new() };
            self.call("Input.dispatchKeyEvent", &format!("{{\"type\":\"{}\",\"key\":\"{}\",\"code\":\"{}\",\"windowsVirtualKeyCode\":{},\"modifiers\":{}{}}}", ty, key, code, vk, modifiers, t), true);
        }
    }

    /// The mouse: press at (x, y), move to (x2, y2) in steps, release.
    fn drag(&mut self, x: f64, y: f64, x2: f64, y2: f64) {
        let ev = |b: &mut Browser, ty: &str, px: f64, py: f64, buttons: u32| {
            b.call("Input.dispatchMouseEvent", &format!("{{\"type\":\"{}\",\"x\":{},\"y\":{},\"button\":\"left\",\"buttons\":{},\"clickCount\":1}}", ty, px, py, buttons), true);
        };
        ev(self, "mouseMoved", x, y, 0);
        ev(self, "mousePressed", x, y, 1);
        for i in 1..=6 {
            let f = i as f64 / 6.0;
            ev(self, "mouseMoved", x + (x2 - x) * f, y + (y2 - y) * f, 1);
        }
        ev(self, "mouseReleased", x2, y2, 0);
    }

    fn problems(&mut self) -> Vec<String> {
        while let Ok(m) = self.rx.try_recv() {
            self.events.push(json::parse(&m).unwrap());
        }
        let mut out = Vec::new();
        for e in &self.events {
            let method = e.str("method").unwrap_or("");
            let text = e.to_text();
            let bad = method == "Runtime.exceptionThrown"
                || (method == "Runtime.consoleAPICalled" && e.get("params").and_then(|p| p.str("type")) == Some("error"))
                || (method == "Log.entryAdded" && e.get("params").and_then(|p| p.get("entry")).and_then(|x| x.str("level")) == Some("error"));
            if bad && !text.contains("Failed to load resource") {
                out.push(text);
            }
        }
        out
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        for _ in 0..10 {
            if std::fs::remove_dir_all(&self.dir).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

const DB: &str = "/api/v1/dbs/main";

fn esc(s: &str) -> String {
    let mut o = String::new();
    json::write_string(&mut o, s);
    o
}

fn change(dev: &Client, body: &str) {
    let r = dev.post(&format!("{}/catalog/changes", DB), body);
    assert_eq!(r.status, 200, "{} -> {}", body, r.text());
}

fn csp_watch(b: &mut Browser) {
    b.call("Page.addScriptToEvaluateOnNewDocument", &format!("{{\"source\":{}}}", Json::Str("window.__csp = []; document.addEventListener('securitypolicyviolation', (e) => window.__csp.push(e.violatedDirective + ' ' + e.blockedURI), true);".into()).to_text()), true);
}

fn media(b: &mut Browser, dark: bool) {
    b.call("Emulation.setEmulatedMedia", &format!("{{\"features\":[{{\"name\":\"prefers-color-scheme\",\"value\":\"{}\"}}]}}", if dark { "dark" } else { "light" }), true);
}

const SECRET: &str = "never-show-this-value-4711";

/// The world: CUSTOMERS, ORDERS (a ref, a list, a group LINES with a row formula, a formula), VAULT (a sensitive file), a project with one
/// query file deployed, and three orders, one of them with five rows in its group.
fn setup() -> Option<(Env, Browser, String, Client)> {
    let chrome = chrome_path().or_else(|| {
        eprintln!("SKIPPED: no Chrome or Chromium is installed, so the Data model page was not driven in a browser");
        None
    })?;
    basic_vm::computed::install_default();
    let env = Env::with(Opts { cfg: Box::new(|c| { c.port = Some(0); }), ..Opts::default() });
    env.sys().set_system_setting("group_notice_rows", "2", "test", "local").unwrap();
    env.sys().set_developers_promote("main", true, "test", "local").unwrap();
    let dev = env.token_client("dev1", Level::Developer);
    for f in ["CUSTOMERS", "ORDERS", "VAULT"] {
        assert_eq!(make_file(&dev, f, "").status, 201);
    }
    change(&dev, r#"{"op":"describe_file","file":"CUSTOMERS","description":"Who buys."}"#);
    change(&dev, r#"{"op":"define_field","file":"CUSTOMERS","name":"NAME","pos":1,"type":"text","indexed":true}"#);
    change(&dev, r#"{"op":"define_field","file":"VAULT","name":"NOTE","pos":1,"type":"text"}"#);
    for (n, pos, ty, extra) in [
        ("CUSTOMER", 1, "ref", r#","ref":{"file":"CUSTOMERS","reverse":"ORDERS_PLACED"}"#),
        ("STATUS", 2, "text", ""),
        ("TAGS", 3, "text", r#","shape":"multi""#),
        ("ITEM", 4, "text", r#","shape":"multi","group":"LINES""#),
        ("LQTY", 5, "integer", r#","shape":"multi","group":"LINES""#),
    ] {
        change(&dev, &format!(r#"{{"op":"define_field","file":"ORDERS","name":"{}","pos":{},"type":"{}"{}}}"#, n, pos, ty, extra));
    }
    change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"COST","type":"number(2)","list":true,"group":"LINES","computed":{"expr":"lqty * 2"}}"#);
    change(&dev, r#"{"op":"define_field","file":"ORDERS","name":"GRAND","type":"number(2)","computed":{"expr":"return sum(lines.cost)"}}"#);
    assert_eq!(dev.put(&format!("{}/files/CUSTOMERS/records/C1", DB), &[("If-None-Match", "*")], r#"{"fields":{"NAME":"Acme"}}"#).status, 201);
    assert_eq!(dev.put(&format!("{}/files/VAULT/records/V1", DB), &[("If-None-Match", "*")], &format!(r#"{{"fields":{{"NOTE":"{}"}}}}"#, SECRET)).status, 201);
    for (id, rows) in [("O1", 2), ("O2", 1), ("O3", 5)] {
        let lines: Vec<String> = (1..=rows).map(|i| format!(r#"{{"ITEM":"item{}","LQTY":"{}"}}"#, i, i)).collect();
        let body = format!(r#"{{"fields":{{"CUSTOMER":"C1","STATUS":"open","TAGS":["t1","t2"],"LINES":[{}]}}}}"#, lines.join(","));
        let r = dev.put(&format!("{}/files/ORDERS/records/{}", DB, id), &[("If-None-Match", "*")], &body);
        assert_eq!(r.status, 201, "{}", r.text());
    }
    let admin = env.elevated("admin1");
    assert_eq!(admin.send("PATCH", &format!("{}/files/VAULT", DB), &[], Some(r#"{"sensitive":true}"#)).status, 200);
    let query = r#"{"webmv":1,"title":"All","sentence":"LIST ORDERS STATUS"}"#;
    let r = dev.post(&format!("{}/deployments", DB), &format!(r#"{{"programs":{{}},"files":{{"queries/all.query.json":{}}}}}"#, esc(query)));
    assert_eq!(r.status, 201, "{}", r.text());
    let url = format!("http://localhost:{}/", env.server.as_ref().unwrap().tcp_addr().unwrap().port());
    let b = Browser::launch(chrome);
    Some((env, b, url, dev))
}

fn sign_in(b: &mut Browser, url: &str) {
    b.navigate(url);
    b.wait_sel("#signin-name");
    b.set("#signin-name", "dev1");
    b.set("#signin-password", PW);
    b.click("button[type=submit]");
    b.wait_for("document.querySelector('main h1')?.textContent === 'Databases'", "the databases");
}

/// The page is drawn when its cards are there.
fn drawn(b: &mut Browser, cards: usize) {
    b.wait_for(&format!("document.querySelectorAll('#dm-svg .dm-card-g').length === {}", cards), "the cards drawn");
}

/// The translate of a card: [x, y].
fn card_at(b: &mut Browser, name: &str) -> (f64, f64) {
    let s = b.eval_str(&format!("(() => {{ const t = document.querySelector('.dm-card-g[data-file={}]').getAttribute('transform'); const m = /translate\\(([-0-9.e]+) ([-0-9.e]+)\\)/.exec(t); return m[1] + ' ' + m[2]; }})()", name));
    let mut it = s.split(' ').map(|x| x.parse::<f64>().unwrap());
    (it.next().unwrap(), it.next().unwrap())
}

fn zoom_of(b: &mut Browser) -> f64 {
    b.eval_str("(() => { const m = /scale\\(([-0-9.e]+)\\)/.exec(document.querySelector('.dm-world').getAttribute('transform')); return m[1]; })()").parse().unwrap()
}

#[test]
fn the_data_model_draws_cards_with_groups_lines_badges_and_keys_and_saves_its_layout() {
    let Some((env, mut b, url, dev)) = setup() else { return };
    csp_watch(&mut b);
    b.call("Emulation.setDeviceMetricsOverride", "{\"width\":1280,\"height\":900,\"deviceScaleFactor\":1,\"mobile\":false}", true);
    sign_in(&mut b, &url);

    // the files page has the way in
    b.goto("#/db/main");
    b.wait_sel("#model-link");
    b.click("#model-link");
    drawn(&mut b, 3);
    assert_eq!(b.text("h1"), "Data model");

    // a card for each file, the group as a table inside ORDERS (three columns, one of them a formula), the id and the single fields as rows
    assert_eq!(b.count(".dm-card-g[data-file=ORDERS] [data-group=LINES] .dm-cell"), 3);
    assert_eq!(b.count(".dm-card-g[data-file=ORDERS] [data-group=LINES] .dm-formula"), 1, "the row formula COST is a column marked as a formula");
    assert_eq!(b.count(".dm-card-g[data-file=ORDERS] .dm-formula"), 2, "COST and GRAND");
    let rows = b.eval_str("[...document.querySelectorAll('.dm-card-g[data-file=ORDERS] > [data-row]')].map((r) => r.getAttribute('data-row')).join(',')");
    assert_eq!(rows.split(',').collect::<std::collections::BTreeSet<_>>(), ["id", "f:GRAND", "f:CUSTOMER", "f:STATUS", "f:TAGS"].into_iter().collect(), "{}", rows);
    assert!(b.text(".dm-card-g[data-file=ORDERS] .dm-summary").contains("typically"), "{}", b.text(".dm-card-g[data-file=ORDERS] .dm-summary"));
    // the list mark beside the type
    assert!(b.eval_str("[...document.querySelectorAll('.dm-card-g[data-file=ORDERS] [data-row=\"f:TAGS\"] .dm-muted')].map((e) => e.textContent).join()").contains('\u{22ee}'));
    // the target card says what uses it
    assert!(b.text(".dm-card-g[data-file=CUSTOMERS] .dm-used").contains("ORDERS.CUSTOMER"));

    // the line leaves the FIELD's row at the card's edge, and ends at the target card
    let start = b.eval_str("(() => { const g = document.querySelector('.dm-card-g[data-file=ORDERS]'); const at = /translate\\(([-0-9.e]+) ([-0-9.e]+)\\)/.exec(g.getAttribute('transform')); const w = Number(g.querySelector('.dm-card').getAttribute('width')); const bg = g.querySelector('[data-row=\"f:CUSTOMER\"] .dm-rowbg'); const sy = Number(at[2]) + Number(bg.getAttribute('y')) + Number(bg.getAttribute('height')) / 2; const d = document.querySelector('[data-edge=\"ORDERS.CUSTOMER\"] path').getAttribute('d'); const m = /^M ([-0-9.e]+) ([-0-9.e]+) /.exec(d); return JSON.stringify({ ok: Math.abs(Number(m[1]) - (Number(at[1]) + w)) < 0.5 && Math.abs(Number(m[2]) - sy) < 0.5, d }); })()");
    assert!(start.contains("\"ok\":true"), "the line starts at the field's row: {}", start);
    assert_eq!(b.count("[data-edge]"), 1);

    // the health badge of the group with five rows: more than the two the setting allows
    let level = b.eval_str("document.querySelector('.dm-badge')?.getAttribute('data-level') ?? ''");
    assert!(level == "notice" || level == "warning", "a badge on the group: {}", level);
    let words = b.eval_str("document.querySelector('.dm-badge').getAttribute('aria-label')");
    assert!(words.contains('5') && words.contains("move this group"), "the plain reason with its number and the fix: {}", words);
    b.click("#dm-health");
    assert_eq!(b.count(".dm-badge"), 0, "the badges can be switched off");
    b.click("#dm-health");
    assert_eq!(b.count(".dm-badge"), 1);

    // the MV view: the attribute positions beside each field
    b.click("#dm-mv");
    assert!(b.eval_str("document.querySelector('.dm-card-g[data-file=ORDERS] [data-row=\"f:TAGS\"] .dm-muted').textContent").contains("<3,1>"));
    b.click("#dm-mv");

    // the sample record: a real record's values; a sensitive file shows nothing of its own
    b.click("#dm-sample");
    b.wait_for("document.querySelectorAll('.dm-sample').length > 0", "the sample values");
    b.wait_for("document.querySelector('.dm-card-g[data-file=CUSTOMERS] .dm-sample')?.textContent === 'Acme'", "a value of the sample record");
    assert_eq!(b.text(".dm-card-g[data-file=VAULT] .dm-sample"), "hidden");
    let page = b.eval_str("document.body.innerHTML + ' ' + document.body.innerText");
    assert!(!page.contains(SECRET), "a sensitive value is never on the page");
    b.click("#dm-sample");

    // the text view says the same in words, and has a line for every card
    assert_eq!(b.count("#dm-text li[data-text-file]"), 3);
    let text = b.text("#dm-text");
    assert!(text.contains("used by ORDERS.CUSTOMER") && text.contains("CUSTOMER refers to CUSTOMERS") && text.contains("group LINES"), "{}", text);

    // the keyboard: Tab reaches a card, ArrowDown walks its rows, Enter opens the details, Shift and an arrow moves the card, + - 0 zoom
    b.eval("document.querySelector('.dm-card-g[data-file=ORDERS]').focus(); true");
    b.press("ArrowDown", "ArrowDown", 40, "", 0);
    assert_eq!(b.eval_str("document.activeElement.getAttribute('data-row')"), "id");
    b.press("ArrowDown", "ArrowDown", 40, "", 0);
    assert_eq!(b.eval_str("document.activeElement.getAttribute('data-row')"), "f:GRAND");
    b.press("ArrowDown", "ArrowDown", 40, "", 0);
    assert_eq!(b.eval_str("document.activeElement.getAttribute('data-row')"), "f:CUSTOMER");
    b.press("Enter", "Enter", 13, "\\r", 0);
    b.wait_for("document.querySelector('#dm-details dt')", "the details of the row");
    assert!(b.text("#dm-details").contains("ref") && b.text("#dm-details h2").contains("CUSTOMER"), "{}", b.text("#dm-details"));
    let before = card_at(&mut b, "ORDERS");
    b.eval("document.querySelector('.dm-card-g[data-file=ORDERS]').focus(); true");
    b.press("ArrowRight", "ArrowRight", 39, "", 8);
    let after = card_at(&mut b, "ORDERS");
    assert_eq!((after.0 - before.0, after.1 - before.1), (12.0, 0.0), "Shift and an arrow moved the card");
    let k0 = zoom_of(&mut b);
    b.press("+", "Equal", 187, "+", 8);
    b.wait_for("true", "a moment");
    assert!(zoom_of(&mut b) > k0, "+ zooms in");
    b.press("-", "Minus", 189, "-", 0);
    b.press("-", "Minus", 189, "-", 0);
    assert!(zoom_of(&mut b) < k0, "- zooms out");
    b.press("0", "Digit0", 48, "0", 0);
    assert!(zoom_of(&mut b) > 0.05);
    // a formula's input rows are marked while its row has the focus, and lines go to them
    b.eval("document.querySelector('.dm-card-g[data-file=ORDERS] [data-group=LINES] .dm-formula').focus(); true");
    assert_eq!(b.count(".dm-card-g[data-file=ORDERS] .dm-formula-lines .dm-flow"), 1);
    assert_eq!(b.count(".dm-card-g[data-file=ORDERS] .dm-input"), 1, "COST reads LQTY");

    // a drag with the mouse moves a card
    let at = b.eval_str("(() => { const r = document.querySelector('.dm-card-g[data-file=CUSTOMERS] .dm-head-hit').getBoundingClientRect(); return (r.x + r.width / 2) + ' ' + (r.y + r.height / 2); })()");
    let mut xy = at.split(' ').map(|v| v.parse::<f64>().unwrap());
    let (sx, sy) = (xy.next().unwrap(), xy.next().unwrap());
    let hit = b.eval_str(&format!("(() => {{ const e = document.elementFromPoint({}, {}); return e ? e.outerHTML.slice(0, 120) : 'nothing'; }})()", sx, sy));
    assert!(hit.contains("dm-head-hit"), "the press lands on the card's heading: {}", hit);
    let c0 = card_at(&mut b, "CUSTOMERS");
    b.eval("window.__ev = []; for (const t of ['mousedown', 'mousemove', 'mouseup', 'pointerdown']) document.addEventListener(t, (e) => window.__ev.push(t + ':' + e.target.getAttribute('class') + ':' + e.button + ':' + e.buttons), true); true");
    b.drag(sx, sy, sx + 60.0, sy + 40.0);
    let c1 = card_at(&mut b, "CUSTOMERS");
    let probs = b.problems();
    assert!(c1.0 > c0.0 + 10.0 && c1.1 > c0.1 + 10.0, "the card followed the mouse: {:?} -> {:?}; problems {:?}; events {}", c0, c1, probs, b.eval_str("window.__ev.join(' ')"));

    // Save layout: one project file, the rest of the newest version kept
    let before_versions = dev.get(&format!("{}/deployments", DB)).json().num("latest").unwrap();
    b.click("#dm-save");
    b.wait_for("document.querySelector('#dm-message')?.textContent.includes('files/layout.diagram.json')", "the layout saved");
    let now = dev.get(&format!("{}/deployments", DB)).json().num("latest").unwrap();
    assert_eq!(now, before_versions + 1, "one new candidate");
    let v = dev.get(&format!("{}/deployments/{}?source=true", DB, now)).json();
    let paths: Vec<String> = match v.get("files") {
        Some(Json::Arr(a)) => a.iter().filter_map(|f| f.str("path").map(String::from)).collect(),
        _ => vec![],
    };
    assert!(paths.contains(&"queries/all.query.json".to_string()) && paths.contains(&"files/layout.diagram.json".to_string()) && paths.len() == 2, "{:?}", paths);
    let layout = match v.get("files") {
        Some(Json::Arr(a)) => a.iter().find(|f| f.str("path") == Some("files/layout.diagram.json")).and_then(|f| f.str("text")).unwrap().to_string(),
        _ => String::new(),
    };
    assert!(layout.contains("\"CUSTOMERS\"") && layout.contains("\"webmv\": 1"), "{}", layout);
    // nothing else was written: the catalog is as it was
    assert_eq!(dev.get(&format!("{}/catalog", DB)).json().get("files").map(|f| match f { Json::Arr(a) => a.len(), _ => 0 }), Some(3));
    // promoting it and loading the page again puts the card where it was saved
    assert_eq!(dev.promote_as_dev1("main", now).status, 200);
    b.navigate(&format!("{}#/db/main/model", url));
    drawn(&mut b, 3);
    let kept = card_at(&mut b, "CUSTOMERS");
    assert!((kept.0 - c1.0).abs() < 1.0 && (kept.1 - c1.1).abs() < 1.0, "the saved place is used: {:?} {:?}", kept, c1);

    // the export: one SVG that refers to nothing outside itself
    b.eval("window.__blobs = []; const make = URL.createObjectURL; URL.createObjectURL = (x) => { window.__blobs.push(x); return make(x); }; true");
    b.click("#dm-export-svg");
    b.wait_for("window.__blobs.length === 1", "the export");
    let svg = b.eval_str("window.__blobs[0].text()");
    assert!(svg.starts_with("<?xml") && svg.contains("viewBox") && svg.contains("<style>") && svg.contains("ORDERS"), "{}", &svg[..svg.len().min(300)]);
    assert!(!svg.contains("href=") && !svg.contains("url(") && !svg.contains("<script") && !svg.contains("tabindex"), "no reference outside the file");
    b.click("#dm-export-md");
    b.wait_for("window.__blobs.length === 2", "the Markdown export");
    let md = b.eval_str("window.__blobs[1].text()");
    assert!(md.contains("## ORDERS") && md.contains("- group LINES"), "{}", md);

    // light and dark: the card's own fill follows the colour scheme
    media(&mut b, false);
    let light = b.eval_str("getComputedStyle(document.querySelector('.dm-card')).fill");
    media(&mut b, true);
    let dark = b.eval_str("getComputedStyle(document.querySelector('.dm-card')).fill");
    assert_ne!(light, dark, "the card is drawn in both schemes");
    media(&mut b, false);

    // a user may not draw it
    let user = env.token_client("user1", Level::User);
    assert_eq!(user.get(&format!("{}/catalog/health", DB)).status, 403);

    // no violation of the content security policy, no script error
    assert_eq!(b.eval_str("JSON.stringify(window.__csp)"), "[]", "the page's content security policy was never violated");
    assert_eq!(b.problems(), Vec::<String>::new());
}

#[test]
fn a_phone_shows_the_text_view_first_and_a_big_catalog_shows_at_most_sixty_cards_and_finds_a_path() {
    let Some((_env, mut b, url, dev)) = setup() else { return };
    csp_watch(&mut b);
    // seventy more files, each referring to the one before it
    for i in 0..70 {
        assert_eq!(make_file(&dev, &format!("F{:02}", i), "").status, 201);
        change(&dev, &format!(r#"{{"op":"define_field","file":"F{:02}","name":"V","pos":1,"type":"text"}}"#, i));
        if i > 0 {
            change(&dev, &format!(r#"{{"op":"define_field","file":"F{:02}","name":"PREV","pos":2,"type":"ref","ref":{{"file":"F{:02}","reverse":"NEXT_OF_{:02}"}}}}"#, i, i - 1, i));
        }
    }
    b.call("Emulation.setDeviceMetricsOverride", "{\"width\":375,\"height\":700,\"deviceScaleFactor\":2,\"mobile\":true}", true);
    sign_in(&mut b, &url);
    b.goto("#/db/main/model");
    // a big catalog starts with a dozen files, not all of them
    b.wait_for("document.querySelectorAll('#dm-svg .dm-card-g').length === 12", "the first dozen cards");
    // on a phone the words come first, then the picture; nothing scrolls sideways; every control has its name
    let order = b.eval_str("(() => { const a = document.getElementById('dm-text').getBoundingClientRect().top; const c = document.getElementById('dm-canvas').getBoundingClientRect().top; return a < c ? 'text first' : 'picture first'; })()");
    assert_eq!(order, "text first");
    let checks = r#"(() => {
      const wide = document.documentElement.scrollWidth > window.innerWidth + 1;
      const unnamed = [...document.querySelectorAll('input, select, textarea')].filter(e => e.type !== 'hidden' && !(e.labels && e.labels.length) && !e.getAttribute('aria-label')).map(e => e.outerHTML.slice(0, 80));
      const unnamedBtn = [...document.querySelectorAll('button, a')].filter(e => !e.textContent.trim() && !e.getAttribute('aria-label')).length;
      const tiny = [...document.querySelectorAll('button, input, select, textarea, .button')].filter(e => e.getBoundingClientRect().height > 0 && e.getBoundingClientRect().height < 30 && !e.classList.contains('small')).length;
      return JSON.stringify({wide, unnamed, unnamedBtn, tiny});
    })()"#;
    for dark in [false, true] {
        media(&mut b, dark);
        let r = json::parse(&b.eval_str(checks)).unwrap();
        assert_eq!(r.boolean("wide"), Some(false), "the page scrolls sideways (dark: {}): {}", dark, r.to_text());
        assert_eq!(r.arr("unnamed").map(|a| a.len()), Some(0), "controls without a label: {}", r.to_text());
        assert_eq!(r.num("unnamedBtn"), Some(0));
        assert_eq!(r.num("tiny"), Some(0), "controls too small to touch: {}", r.to_text());
    }
    // search finds a file and shows it
    b.set("#dm-search", "F69");
    b.wait_sel("[data-add=F69]");
    b.click("[data-add=F69]");
    b.wait_for("document.querySelector('.dm-card-g[data-file=F69]')", "the card the search added");
    // grow by what refers to it: F69 refers to F68
    b.eval("document.querySelector('.dm-card-g[data-file=F69]').focus(); true");
    b.click("#dm-grow-out");
    b.wait_for("document.querySelector('.dm-card-g[data-file=F68]')", "what it refers to");
    // the path between two far files: F00 .. F69 is seventy cards, so at most sixty are drawn and the message says how to narrow
    b.set("#dm-path-from", "F00");
    b.set("#dm-path-to", "F69");
    b.click("#dm-path-go");
    b.wait_for("document.querySelector('#dm-message')?.textContent.includes('60')", "the limit said");
    assert_eq!(b.count("#dm-svg .dm-card-g"), 60, "at most sixty cards");
    // every file at once: still sixty
    b.click("#dm-all");
    b.wait_for("document.querySelectorAll('#dm-svg .dm-card-g').length === 60", "sixty cards");
    assert_eq!(b.eval_str("JSON.stringify(window.__csp)"), "[]");
    assert_eq!(b.problems(), Vec::<String>::new());
}
