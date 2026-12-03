// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The form designer in a real browser (W2b): headless Chrome driven over the DevTools protocol (the harness of `browser_studio.rs`,
//! copied: a test file cannot share it without editing `common`), against a real server on a loopback port.  A developer opens a
//! form of the project in the designer, drags a field from the palette, moves controls with the mouse and with the keyboard (Alt and
//! the arrows), undoes and redoes, edits properties (the id checked as typed), sees the diagnostics at their controls and the changes
//! as the server's diff, makes a fragment, previews at three widths in light and dark on a masked sample record, and saves a
//! candidate (a refused candidate stores nothing).  The tests skip, saying so, when no Chrome / Chromium is installed.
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
    pressed: bool,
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
        let mut b = Browser { child, w, rx, next: 0, session: String::new(), events: Vec::new(), dir, pressed: false };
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
                let page = self.eval_str("(() => { try { return location.href + ' | ' + document.body.innerText.slice(0, 900) + ' | main: ' + document.getElementById('main').outerHTML.slice(0, 600); } catch (e) { return '(no page)'; } })()");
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
  ids() { return [...document.querySelectorAll('#fd-tree li[data-control]')].map((x) => x.dataset.control).join(','); },
  rect(s) { const r = this.el(s).getBoundingClientRect(); return JSON.stringify({ x: r.left, y: r.top, w: r.width, h: r.height }); },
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
    fn ids(&mut self) -> String {
        self.eval_str("T.ids()")
    }

    /// A key with modifiers (1 alt, 2 ctrl, 4 meta, 8 shift), as a keyboard sends it.
    fn press_mod(&mut self, key: &str, code: &str, vk: u32, modifiers: u32) {
        for ty in ["keyDown", "keyUp"] {
            self.call("Input.dispatchKeyEvent", &format!("{{\"type\":\"{}\",\"key\":\"{}\",\"code\":\"{}\",\"windowsVirtualKeyCode\":{},\"modifiers\":{}}}", ty, key, code, vk, modifiers), true);
        }
    }

    /// The box of the first element a selector matches, in the window's own coordinates, scrolled into view.
    fn rect(&mut self, sel: &str) -> (f64, f64, f64, f64) {
        self.eval(&format!("document.querySelector({}).scrollIntoView({{ block: 'center' }}); true", Json::Str(sel.into()).to_text()));
        let j = json::parse(&self.eval_str(&format!("T.rect({})", Json::Str(sel.into()).to_text()))).unwrap();
        let n = |k: &str| match j.get(k) {
            Some(Json::Num(v)) => v.parse::<f64>().unwrap(),
            _ => 0.0,
        };
        (n("x"), n("y"), n("w"), n("h"))
    }

    fn mouse(&mut self, ty: &str, x: f64, y: f64) {
        let (button, buttons) = if ty == "mouseMoved" && !self.pressed { ("none", 0) } else { ("left", 1) };
        self.call("Input.dispatchMouseEvent", &format!("{{\"type\":\"{}\",\"x\":{},\"y\":{},\"button\":\"{}\",\"buttons\":{},\"clickCount\":1}}", ty, x, y, button, buttons), true);
    }

    /// Drags what is at the centre of `from` to the point `(x, y)` (a pointer press, moves along the way, a release).
    fn drag_to(&mut self, from: &str, x: f64, y: f64) {
        let (fx, fy, fw, fh) = self.rect(from);
        let (sx, sy) = (fx + fw / 2.0, fy + fh / 2.0);
        self.pressed = false;
        self.mouse("mouseMoved", sx, sy);
        self.mouse("mousePressed", sx, sy);
        self.pressed = true;
        for i in 1..=6 {
            let k = i as f64 / 6.0;
            self.mouse("mouseMoved", sx + (x - sx) * k, sy + (y - sy) * k);
        }
        self.mouse("mouseReleased", x, y);
        self.pressed = false;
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

const ORDERS_FORM: &str = r#"{"webmv":1,"title":"Orders","file":"ORDERS","allow":["read","create","update","delete"],"controls":[
  {"id":"main","kind":"section","label":"Order","controls":[
    {"id":"status","kind":"field","bind":{"field":"status"}},
    {"id":"qty","kind":"field","bind":{"field":"qty"},"anchor":{"desktop":2}}]},
  {"id":"intro","kind":"text","label":"Fill in the order"},
  {"id":"save","kind":"button","label":"Save it","action":"save"}]}"#;
const OLD_FORM: &str = r#"{"webmv":1,"title":"Old","file":"ORDERS","sections":[{"title":"Order","fields":["status","qty"]}]}"#;
const PAT_FORM: &str = r#"{"webmv":1,"file":"PAT","controls":[{"id":"name","kind":"field","bind":{"field":"name"}},{"id":"dx","kind":"field","bind":{"field":"dx"}}]}"#;
const SALES_APP: &str = r#"{"webmv":1,"title":"Sales","menu":[{"label":"Orders","form":"orders"}]}"#;

/// The designer's world: ORDERS (a ref, a group, a list) and PAT (an encrypted field) with a record each, three forms and an app,
/// the browser, and dev1 (who signs in with PW).
fn setup() -> Option<(Env, Browser, String, Client)> {
    let Some(chrome) = chrome_path() else {
        eprintln!("SKIPPED: no Chrome or Chromium is installed, so the designer was not driven in a browser");
        return None;
    };
    let env = Env::with(Opts { cfg: Box::new(move |c| { c.port = Some(0); }), ..Opts::default() });
    env.sys().set_developers_promote("main", true, "test", "local").unwrap();
    let dev = env.token_client("dev1", Level::Developer);
    for f in ["CUSTOMERS", "ORDERS", "PAT"] {
        assert_eq!(make_file(&dev, f, "").status, 201);
    }
    change(&dev, r#"{"op":"define_field","file":"CUSTOMERS","name":"NAME","pos":1,"type":"text"}"#);
    change(&dev, r#"{"op":"define_field","file":"PAT","name":"NAME","pos":1,"type":"text"}"#);
    change(&dev, r#"{"op":"define_field","file":"PAT","name":"DX","pos":2,"type":"text"}"#);
    for (n, pos, ty, extra) in [
        ("STATUS", 1, "text", ""),
        ("QTY", 2, "integer", ""),
        ("NOTE", 3, "text", ""),
        ("CUSTOMER", 4, "ref", r#","ref":{"file":"CUSTOMERS","reverse":"ORDERS_PLACED"}"#),
        ("ITEM", 5, "text", r#","shape":"multi","group":"LINES""#),
        ("LQTY", 6, "integer", r#","shape":"multi","group":"LINES""#),
        ("TAGS", 7, "text", r#","shape":"multi""#),
    ] {
        change(&dev, &format!(r#"{{"op":"define_field","file":"ORDERS","name":"{}","pos":{},"type":"{}"{}}}"#, n, pos, ty, extra));
    }
    assert_eq!(dev.put(&format!("{}/files/CUSTOMERS/records/C1", DB), &[("If-None-Match", "*")], &recn(&[("NAME", "Acme")])).status, 201);
    let r = dev.put(&format!("{}/files/ORDERS/records/O1", DB), &[("If-None-Match", "*")], r#"{"fields":{"STATUS":"open","QTY":"5","NOTE":"n-1","CUSTOMER":"C1","LINES":[{"ITEM":"a","LQTY":"1"}],"TAGS":["t1","t2"]}}"#);
    assert_eq!(r.status, 201, "{}", r.text());
    assert_eq!(dev.put(&format!("{}/files/PAT/records/P1", DB), &[("If-None-Match", "*")], &recn(&[("NAME", "Pat One"), ("DX", "SECRET123")])).status, 201);
    let files = [("forms/orders.form.json", ORDERS_FORM), ("forms/old.form.json", OLD_FORM), ("forms/pat.form.json", PAT_FORM), ("apps/sales.app.json", SALES_APP)];
    let f: Vec<String> = files.iter().map(|(n, s)| format!("{}:{}", esc(n), esc(s))).collect();
    let r = dev.post(&format!("{}/deployments", DB), &format!("{{\"programs\":{{}},\"files\":{{{}}}}}", f.join(",")));
    assert_eq!(r.status, 201, "{}", r.text());
    assert_eq!(dev.promote_as_dev1("main", r.json().num("version").unwrap()).status, 200);
    let admin = env.elevated("admin1");
    encrypt_fields(&admin, "PAT", &["DX"]);
    let url = format!("http://localhost:{}/", env.server.as_ref().unwrap().tcp_addr().unwrap().port());
    let mut b = Browser::launch(chrome);
    b.call("Page.addScriptToEvaluateOnNewDocument", &format!("{{\"source\":{}}}", Json::Str("window.__csp = []; document.addEventListener('securitypolicyviolation', (e) => window.__csp.push(e.violatedDirective + ' ' + e.blockedURI), true);".into()).to_text()), true);
    b.call("Emulation.setDeviceMetricsOverride", "{\"width\":1280,\"height\":1600,\"deviceScaleFactor\":1,\"mobile\":false}", true);
    Some((env, b, url, dev))
}

fn sign_in(b: &mut Browser, url: &str) {
    b.navigate(url);
    b.wait_sel("#signin-name");
    b.set("#signin-name", "dev1");
    b.set("#signin-password", PW);
    b.click("button[type=submit]");
    b.wait_for("document.querySelector('main h1')?.textContent === 'Databases'", "databases");
}

fn open_designer(b: &mut Browser, name: &str) {
    b.goto(&format!("#/db/main/project?node=form/{}", name));
    b.wait_for("document.querySelector('#designer') && document.querySelector('#fd-status[data-checked]')", "the designer, checked");
}

fn deployments(dev: &Client) -> Json {
    let r = dev.get(&format!("{}/deployments", DB));
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

fn source_of(dev: &Client, version: u64, path: &str) -> Option<String> {
    let r = dev.get(&format!("{}/deployments/{}?source=true", DB, version));
    assert_eq!(r.status, 200, "{}", r.text());
    r.json().arr("files").unwrap().iter().find(|f| f.str("path") == Some(path)).and_then(|f| f.str("text")).map(String::from)
}

#[test]
fn a_form_opens_in_the_designer_with_its_palette_from_the_catalog_and_the_greyed_kinds_named() {
    let Some((_env, mut b, url, _dev)) = setup() else { return };
    sign_in(&mut b, &url);
    open_designer(&mut b, "orders");
    // B1: the form's controls, nested, as an outline of treeitems
    assert_eq!(b.ids(), "main,status,qty,intro,save");
    assert_eq!(b.eval_str("document.querySelector('#fd-tree').getAttribute('role')"), "tree");
    assert_eq!(b.eval_str("document.querySelector('li[data-control=status]').getAttribute('data-parent')"), "main");
    assert!(b.text("h1").contains("orders"), "{}", b.text("h1"));
    // B4: the file's fields first, a group once, refs through to their target; the containers and the others; lookups greyed with their round
    let fields = b.eval_str("[...document.querySelectorAll('#fd-pal-fields button')].map((x) => x.dataset.name).join()");
    assert_eq!(fields, "STATUS,QTY,NOTE,TAGS");
    assert_eq!(b.eval_str("[...document.querySelectorAll('#fd-pal-groups button')].map((x) => x.dataset.name).join()"), "LINES");
    assert_eq!(b.eval_str("[...document.querySelectorAll('#fd-pal-refs button')].map((x) => x.dataset.name).join()"), "CUSTOMER,CUSTOMER.NAME");
    assert_eq!(b.eval_str("[...document.querySelectorAll('#fd-pal-containers button')].map((x) => x.dataset.kind).join()"), "section,tabs,tab,columns");
    for kind in ["lookup", "list_lookup"] {
        assert_eq!(b.eval_str(&format!("String(document.querySelector('#fd-pal-other button[data-kind={}]').disabled)", kind)), "true");
        assert!(b.text(&format!("#fd-pal-other button[data-kind={}]", kind)).contains("W2d"), "{}", b.text("#fd-pal-other"));
    }
    // what is in the form already is marked in the palette
    assert!(b.text("#fd-pal-fields button[data-name=STATUS]").contains("in the form"));
    // the properties of a control: its events are greyed with the round that builds them
    b.click("li[data-control=status] .fd-head");
    b.wait_sel("#fd-events-hint");
    assert!(b.text("#fd-events-hint").contains("W2c"), "{}", b.text("#fd-events-hint"));
    // the words are catalog words: the controls of the toolbar
    assert_eq!(b.eval_str("[...document.querySelectorAll('#designer .fd-toolbar > button')].map((x) => x.textContent).join()"), "Undo,Redo,Copy,Remove,Make a fragment,Save");
    // New form: from the Project page, a file and a name; the generated form as controls, one for each field, a group once
    b.goto("#/db/main/project");
    b.wait_sel("#project-tree");
    b.click("li[data-kind=forms] > .prj-row");
    b.wait_sel("#project-new-form");
    b.set("#project-new-name", "Bad Name");
    b.click("#project-new-go");
    assert!(b.text("#project-new-error").contains("lower-case"), "{}", b.text("#project-new-error"));
    b.set("#project-new-name", "orders");
    b.click("#project-new-go");
    assert!(b.text("#project-new-error").contains("already"), "{}", b.text("#project-new-error"));
    b.set("#project-new-name", "fresh");
    b.set("#project-new-file", "ORDERS");
    b.click("#project-new-go");
    b.wait_for("document.querySelector('#designer') && document.querySelector('#fd-status[data-checked]')", "the new form");
    assert_eq!(b.ids(), "status,qty,note,tags,lines");
    assert!(b.text("#fd-converted").contains("ORDERS"));
    // an old form written with sections opens as controls, said so
    b.goto("#/db/main/project?node=form/old");
    b.wait_for("document.querySelector('#designer[data-form=old]') && document.querySelector('#fd-status[data-checked]')", "the old form");
    assert_eq!(b.ids(), "section,status,qty");
    assert_eq!(b.eval_str("document.querySelector('li[data-control=section]').dataset.kind"), "section");
    let bad = b.problems();
    assert!(bad.is_empty(), "the page reported problems: {:?}", bad);
    assert_eq!(b.eval_str("String(window.__csp.length)"), "0", "a content security policy violation: {}", b.eval_str("window.__csp.join(';')"));
}

#[test]
fn controls_are_dragged_from_the_palette_and_moved_by_mouse_and_by_keyboard_with_undo_and_redo() {
    let Some((_env, mut b, url, _dev)) = setup() else { return };
    sign_in(&mut b, &url);
    open_designer(&mut b, "orders");
    // B5: drag NOTE from the palette to just under the words: a new control, id made from its bind, right after them
    let (x, y, w, h) = b.rect("li[data-control=intro] .fd-head");
    b.drag_to("#fd-pal-fields button[data-name=NOTE]", x + w / 2.0, y + h - 2.0);
    b.wait_sel("li[data-control=note]");
    assert_eq!(b.ids(), "main,status,qty,intro,note,save");
    assert_eq!(b.eval_str("document.querySelector('li[data-control=note]').dataset.kind"), "field");
    // a control is dragged to another place: qty goes above status inside the section
    let (x, y, w, _h) = b.rect("li[data-control=status] .fd-head");
    b.drag_to("li[data-control=qty] .fd-head", x + w / 2.0, y + 2.0);
    b.wait_for("document.querySelector('#fd-tree').dataset && T.ids() === 'main,qty,status,intro,note,save'", "qty moved above status");
    // the keyboard: Alt and the arrows (the root of the form holds main, the words, note and the button)
    b.click("li[data-control=note] .fd-head");
    b.wait_for("document.activeElement.dataset.control === 'note'", "note selected and focused");
    b.press_mod("ArrowUp", "ArrowUp", 38, 1);
    b.wait_for("T.ids() === 'main,qty,status,note,intro,save'", "note above the words");
    b.press_mod("ArrowRight", "ArrowRight", 39, 1);
    b.wait_for("document.querySelector('li[data-control=note]').dataset.parent === 'main'", "note went in to the section");
    assert_eq!(b.ids(), "main,qty,status,note,intro,save");
    b.press_mod("ArrowLeft", "ArrowLeft", 37, 1);
    b.wait_for("document.querySelector('li[data-control=note]').dataset.parent === ''", "note came out");
    b.press_mod("ArrowDown", "ArrowDown", 40, 1);
    b.wait_for("T.ids() === 'main,qty,status,intro,note,save'", "note down");
    // undo and redo of every change: Ctrl+Z, Ctrl+Y, and the toolbar's buttons
    b.press_mod("z", "KeyZ", 90, 2);
    b.wait_for("T.ids() === 'main,qty,status,note,intro,save'", "undo");
    assert_eq!(b.eval_str("String(document.querySelector('#fd-redo').disabled)"), "false");
    b.press_mod("y", "KeyY", 89, 2);
    b.wait_for("T.ids() === 'main,qty,status,intro,note,save'", "redo");
    // every change is a step: six of them (add, drag, up, in, out, down) take the form back to where it opened
    let mut undone = 0;
    while b.eval_str("String(document.querySelector('#fd-undo').disabled)") == "false" {
        b.click("#fd-undo");
        undone += 1;
        assert!(undone <= 10, "the history does not end");
    }
    assert_eq!(undone, 6);
    assert_eq!(b.ids(), "main,status,qty,intro,save");
    while b.eval_str("String(document.querySelector('#fd-redo').disabled)") == "false" {
        b.click("#fd-redo");
    }
    assert_eq!(b.ids(), "main,qty,status,intro,note,save");
    // Delete removes (with undo); a copy gets a new id; Enter opens the properties
    b.click("li[data-control=note] .fd-head");
    b.wait_for("document.activeElement.dataset.control === 'note'", "note focused");
    b.press_mod("Delete", "Delete", 46, 0);
    b.wait_for("T.ids() === 'main,qty,status,intro,save'", "note removed");
    b.press_mod("z", "KeyZ", 90, 2);
    b.wait_for("T.ids() === 'main,qty,status,intro,note,save'", "note back");
    b.click("li[data-control=note] .fd-head");
    b.wait_for("document.activeElement.dataset.control === 'note'", "note focused again");
    b.press_mod("d", "KeyD", 68, 2);
    b.wait_for("T.ids() === 'main,qty,status,intro,note,note_2,save'", "a copy with a new id");
    b.press_mod("Enter", "Enter", 13, 0);
    b.wait_for("document.activeElement.id === 'fd-p-id'", "the properties open on the id");
    let bad = b.problems();
    assert!(bad.is_empty(), "the page reported problems: {:?}", bad);
    assert_eq!(b.eval_str("String(window.__csp.length)"), "0", "a content security policy violation: {}", b.eval_str("window.__csp.join(';')"));
}

#[test]
fn the_properties_change_a_control_the_id_is_checked_as_typed_and_each_change_can_be_undone() {
    let Some((_env, mut b, url, _dev)) = setup() else { return };
    sign_in(&mut b, &url);
    open_designer(&mut b, "orders");
    // B6: label, help, anchor per width, grow
    b.click("li[data-control=qty] .fd-head");
    b.wait_sel("#fd-p-label");
    b.set("#fd-p-label", "How many");
    b.wait_for("document.querySelector('li[data-control=qty] .fd-what').textContent.includes('How many')", "the label on the canvas");
    b.set("#fd-p-help", "Units ordered");
    b.set("#fd-p-tablet", "2");
    b.set("#fd-p-phone", "hide");
    b.eval("document.querySelector('#fd-p-grow').click(); true");
    b.wait_for("document.querySelector('#fd-p-grow').checked", "grow on");
    // the id is checked as typed: a bad one says so and changes nothing; a taken one too; a good one renames
    b.set("#fd-p-id", "Bad Id");
    b.wait_for("document.querySelector('#fd-p-id-error').textContent.includes('lower-case')", "the id rule");
    assert_eq!(b.eval_str("document.querySelector('#fd-p-id').getAttribute('aria-invalid')"), "true");
    assert_eq!(b.ids(), "main,status,qty,intro,save");
    b.set("#fd-p-id", "status");
    b.wait_for("document.querySelector('#fd-p-id-error').textContent.includes('Another control')", "the id is taken");
    assert_eq!(b.ids(), "main,status,qty,intro,save");
    b.set("#fd-p-id", "quantity");
    b.wait_for("T.ids() === 'main,status,quantity,intro,save'", "renamed");
    // a button offers only the actions the form allows (this form allows them all; a form that reads only does not offer save)
    b.click("li[data-control=save] .fd-head");
    b.wait_sel("#fd-p-action");
    assert_eq!(b.eval_str("[...document.querySelectorAll('#fd-p-action option')].map((x) => x.value).join()"), "save,cancel,new,delete,next,previous");
    // the form's own properties: allow, closed by default
    b.click("#fd-form-props-open");
    b.wait_sel("#fd-f-title");
    b.eval("document.querySelector('#fd-f-allow-delete').click(); document.querySelector('#fd-f-allow-create').click(); true");
    b.click("li[data-control=save] .fd-head");
    b.wait_sel("#fd-p-action");
    b.eval("document.querySelector('#fd-p-action').focus(); true");
    // the diff names what changed, by id, and the JSON lines
    b.wait_for("document.querySelector('#fd-diff-files li[data-path=\"forms/orders.form.json\"] .fd-counts')", "the diff lists the form with the server's counts");
    let diff = b.text("#fd-diff-files");
    assert!(diff.contains("quantity") && diff.contains("1 added") && diff.contains("1 removed"), "{}", diff);
    assert!(b.count("#fd-diff-files .fd-line.add") > 0 && b.count("#fd-diff-files .fd-line.del") > 0);
    // each change can be undone, back to the beginning
    while b.eval_str("String(document.querySelector('#fd-undo').disabled)") == "false" {
        b.click("#fd-undo");
    }
    assert_eq!(b.ids(), "main,status,qty,intro,save");
    b.wait_for("document.querySelector('#fd-diff-none')", "no changes after undoing everything");
    // unsaved work is never lost silently: back at the saved state nothing is asked, neither in the studio nor by the browser
    assert_eq!(b.eval_str("String((() => { const e = new Event('beforeunload', { cancelable: true }); window.dispatchEvent(e); return e.defaultPrevented; })())"), "false");
    b.goto("#/db/main/project");
    b.wait_sel("#project-tree");
    assert_eq!(b.count("#confirm-ok"), 0);
    // a change, then another page: the studio's own box asks; "no" keeps the page, the form and the change
    open_designer(&mut b, "orders");
    b.click("li[data-control=intro] .fd-head");
    b.wait_for("document.activeElement.dataset.control === 'intro'", "intro focused");
    b.press_mod("Delete", "Delete", 46, 0);
    b.wait_for("T.ids() === 'main,status,qty,save'", "intro removed");
    assert_eq!(b.eval_str("String((() => { const e = new Event('beforeunload', { cancelable: true }); window.dispatchEvent(e); return e.defaultPrevented; })())"), "true");
    b.goto("#/db/main/project");
    b.wait_sel("#confirm-ok");
    assert!(b.text("dialog").contains("changes that are not saved"), "{}", b.text("dialog"));
    b.click("#confirm-cancel");
    b.wait_for("location.hash.includes('node=form/orders') && !document.querySelector('#confirm-ok')", "back on the form");
    assert_eq!(b.ids(), "main,status,qty,save");
    // undo to the saved state: nothing is asked any more
    b.click("#fd-undo");
    b.wait_for("T.ids() === 'main,status,qty,intro,save'", "undone");
    b.goto("#/db/main/project");
    b.wait_sel("#project-tree");
    assert_eq!(b.count("#confirm-ok"), 0);
    // and "leave" really leaves
    open_designer(&mut b, "orders");
    b.click("li[data-control=intro] .fd-head");
    b.wait_for("document.activeElement.dataset.control === 'intro'", "intro focused again");
    b.press_mod("Delete", "Delete", 46, 0);
    b.wait_for("T.ids() === 'main,status,qty,save'", "intro removed again");
    b.goto("#/db/main/project");
    b.wait_sel("#confirm-ok");
    b.click("#confirm-ok");
    b.wait_sel("#project-tree");
    let bad = b.problems();
    assert!(bad.is_empty(), "the page reported problems: {:?}", bad);
}

#[test]
fn problems_show_at_their_controls_a_refused_save_stores_nothing_and_a_clean_one_is_the_next_candidate() {
    let Some((_env, mut b, url, dev)) = setup() else { return };
    sign_in(&mut b, &url);
    open_designer(&mut b, "orders");
    let before = deployments(&dev);
    let live = before.num("live").unwrap();
    let latest = before.num("latest").unwrap();
    // B2 / B5: the same field twice (ids status_2) is refused by the check, and the diagnostic is at that control
    b.click("#fd-pal-fields button[data-name=NOTE]");
    b.wait_sel("li[data-control=note]");
    b.click("#fd-pal-fields button[data-name=NOTE]");
    b.wait_sel("li[data-control=note_2]");
    b.wait_for("document.querySelector('li[data-control=note_2].fd-bad .fd-diag')", "the diagnostic at the control");
    assert!(b.text("li[data-control=note_2] .fd-diag").contains("twice"), "{}", b.text("li[data-control=note_2] .fd-diag"));
    assert_eq!(b.count("li[data-control=note].fd-bad"), 0);
    assert!(b.text("#fd-diag-list").contains("note_2"));
    // the preview says it is of the last version without errors
    assert!(b.count("#fd-preview-stale") == 1);
    // Save is refused: nothing is stored
    b.click("#fd-save");
    b.wait_for("document.querySelector('#fd-status').textContent.includes('Nothing was saved')", "the refusal");
    assert_eq!(deployments(&dev).num("latest").unwrap(), latest, "a refused candidate changes nothing");
    // put it right (remove the copy) and save: the next candidate, not live
    b.click("li[data-control=note_2] .fd-head");
    b.wait_for("document.activeElement.dataset.control === 'note_2'", "note_2 focused");
    b.press_mod("Delete", "Delete", 46, 0);
    b.wait_for("document.querySelector('li[data-control=note_2]') === null && document.querySelector('#fd-diag-none')", "no more problems");
    // B8: a fragment from a run of controls: status and qty together
    b.click("li[data-control=status] .fd-head");
    b.eval("document.querySelector('li[data-control=qty] .fd-head').dispatchEvent(new MouseEvent('click', { bubbles: true, shiftKey: true })); true");
    b.wait_for("document.querySelectorAll('li.fd-sel').length === 2", "a run selected");
    b.click("#fd-make-fragment");
    b.wait_sel("#fd-fragment-name");
    b.set("#fd-fragment-name", "Bad Name");
    b.click("#fd-fragment-make");
    assert!(b.text("#fd-fragment-error").contains("lower-case"), "{}", b.text("#fd-fragment-error"));
    b.set("#fd-fragment-name", "pair");
    b.click("#fd-fragment-make");
    b.wait_sel("li[data-control=pair][data-kind=fragment]");
    assert_eq!(b.ids(), "main,pair,intro,save,note");
    assert_eq!(b.eval_str("document.querySelector('#fd-pal-fragments button').dataset.name"), "pair");
    // the preview is still the whole form: the placement is replaced by what it places
    b.wait_for("document.querySelector('#fd-status[data-checked]') && document.querySelector('#fd-preview [data-control=status]') && document.querySelector('#fd-preview [data-control=qty]')", "the preview of the placed fragment");
    b.click("#fd-save");
    b.wait_for("document.querySelector('#fd-status[data-saved]')", "the candidate");
    let saved = b.eval_str("document.querySelector('#fd-status').dataset.saved").parse::<u64>().unwrap();
    assert_eq!(saved, latest + 1);
    let after = deployments(&dev);
    assert_eq!(after.num("live").unwrap(), live, "the live version did not change");
    let items = after.arr("items").unwrap();
    assert_eq!(items[0].str("state"), Some("candidate"), "{}", after.to_text());
    // the candidate holds the form, the fragment and everything else of the live version
    let form = source_of(&dev, saved, "forms/orders.form.json").expect("the form");
    assert!(form.contains(r#""use": "pair""#) && form.contains("note"), "{}", form);
    let frag = source_of(&dev, saved, "fragments/pair.fragment.json").expect("the fragment");
    assert!(frag.contains("status") && frag.contains("qty"), "{}", frag);
    assert!(source_of(&dev, saved, "forms/old.form.json").is_some() && source_of(&dev, saved, "apps/sales.app.json").is_some());
    // the live version's form is as it was
    assert!(!source_of(&dev, live, "forms/orders.form.json").unwrap().contains("pair"));
    // the resolved form is shown beside the file's lines
    assert_eq!(b.count("#fd-resolved"), 1);
    // a fragment placed again from the palette gets the id of its placement in front of its controls; its fields repeat the first
    // placement's, and the problem is shown at the placement, not lost
    b.click("#fd-pal-fragments button[data-name=pair]");
    b.wait_sel("li[data-control=pair_2][data-kind=fragment]");
    b.wait_for("document.querySelector('li[data-control=pair_2].fd-bad .fd-diag')", "the problem at the second placement");
    assert!(b.text("#fd-diag-list").contains("pair_2__"), "{}", b.text("#fd-diag-list"));
    b.press_mod("z", "KeyZ", 90, 2);
    b.wait_for("document.querySelector('li[data-control=pair_2]') === null", "the second placement undone");
    let bad = b.problems();
    assert!(bad.is_empty(), "the page reported problems: {:?}", bad);
    assert_eq!(b.eval_str("String(window.__csp.length)"), "0", "a content security policy violation: {}", b.eval_str("window.__csp.join(';')"));
}

#[test]
fn the_preview_shows_the_form_at_three_widths_in_light_and_dark_and_never_a_masked_value() {
    let Some((_env, mut b, url, _dev)) = setup() else { return };
    sign_in(&mut b, &url);
    open_designer(&mut b, "orders");
    b.wait_sel("#fd-preview [data-control=status]");
    // the renderer of the app on a sample record: the value of the record, the field's own label
    assert!(b.text("#fd-preview").contains("STATUS"), "{}", b.text("#fd-preview"));
    assert_eq!(b.eval_str("document.querySelector('#fd-preview [data-control=status] input').value"), "open");
    // B7: widths
    let width = |b: &mut Browser| b.eval_str("String(Math.round(document.querySelector('#fd-preview').getBoundingClientRect().width))").parse::<u32>().unwrap();
    b.click("button[data-width=phone]");
    b.wait_for("document.querySelector('#fd-preview').dataset.width === 'phone'", "phone");
    assert_eq!(width(&mut b), 352);
    assert_eq!(b.eval_str("document.querySelector('button[data-width=phone]').getAttribute('aria-pressed')"), "true");
    // at a phone's width the controls stack: qty (two of four columns on a desktop) takes the whole row
    let stacked = b.eval_str("String(Math.abs(document.querySelector('#fd-preview [data-control=qty]').getBoundingClientRect().width - document.querySelector('#fd-preview .ctl-root').getBoundingClientRect().width) < 60)");
    assert_eq!(stacked, "true");
    b.click("button[data-width=tablet]");
    b.wait_for("document.querySelector('#fd-preview').dataset.width === 'tablet'", "tablet");
    assert_eq!(width(&mut b), 640);
    b.click("button[data-width=desktop]");
    b.wait_for("document.querySelector('#fd-preview').dataset.width === 'desktop'", "desktop");
    assert_eq!(width(&mut b), 1024);
    // on a desktop qty takes two columns of four: about half the row
    let half = b.eval_str("String(document.querySelector('#fd-preview [data-control=qty]').getBoundingClientRect().width < document.querySelector('#fd-preview .ctl-root').getBoundingClientRect().width * 0.6)");
    assert_eq!(half, "true");
    // light and dark
    b.click("button[data-scheme=dark]");
    b.wait_for("document.querySelector('#fd-preview').dataset.scheme === 'dark'", "dark");
    assert_eq!(b.eval_str("getComputedStyle(document.querySelector('#fd-preview')).backgroundColor"), "rgb(20, 24, 29)");
    b.click("button[data-scheme=light]");
    b.wait_for("document.querySelector('#fd-preview').dataset.scheme === 'light'", "light");
    assert_eq!(b.eval_str("getComputedStyle(document.querySelector('#fd-preview')).backgroundColor"), "rgb(246, 247, 249)");
    // the preview never writes: nothing of it is a way to save, and the sample is a masked one
    assert_eq!(b.count("#fd-preview button:not([disabled])[data-action=save]") <= 1, true);
    open_designer(&mut b, "pat");
    b.wait_sel("#fd-preview [data-control=dx]");
    assert!(!b.text("#fd-preview").contains("SECRET123") && !b.eval_str("document.body.innerHTML").contains("SECRET123"), "a masked value is in the page");
    let bad = b.problems();
    assert!(bad.is_empty(), "the page reported problems: {:?}", bad);
}

#[test]
fn on_a_phone_the_form_opens_read_only_with_its_preview() {
    let Some((_env, mut b, url, dev)) = setup() else { return };
    sign_in(&mut b, &url);
    let latest = deployments(&dev).num("latest").unwrap();
    b.call("Emulation.setDeviceMetricsOverride", "{\"width\":375,\"height\":800,\"deviceScaleFactor\":2,\"mobile\":true}", true);
    b.goto("#/");
    b.wait_for("document.querySelector('main h1')", "the home page");
    open_designer(&mut b, "orders");
    assert_eq!(b.ids(), "main,status,qty,intro,save");
    assert!(b.text("#fd-palette").contains("phone"), "{}", b.text("#fd-palette"));
    assert_eq!(b.eval_str("String([...document.querySelectorAll('#fd-palette button')].every((x) => x.disabled))"), "true");
    assert_eq!(b.eval_str("String(document.querySelector('#fd-save').disabled)"), "true");
    assert_eq!(b.eval_str("String(document.querySelector('#fd-remove').disabled)"), "true");
    // the keyboard does not edit either
    b.click("li[data-control=intro] .fd-head");
    b.wait_for("document.activeElement.dataset.control === 'intro'", "intro focused");
    b.press_mod("Delete", "Delete", 46, 0);
    assert_eq!(b.ids(), "main,status,qty,intro,save");
    // the preview is there
    b.wait_sel("#fd-preview [data-control=status]");
    assert_eq!(b.eval_str("String(document.documentElement.scrollWidth > window.innerWidth + 1)"), "false", "the page fits a phone");
    assert_eq!(deployments(&dev).num("latest").unwrap(), latest);
    let bad = b.problems();
    assert!(bad.is_empty(), "the page reported problems: {:?}", bad);
}
