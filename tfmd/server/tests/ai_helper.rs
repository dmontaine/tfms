// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The built-in AI helper against a fake provider written here: a small HTTP server on 127.0.0.1 that
//! answers in the three providers' shapes (OpenAI-compatible chat completions, Anthropic Messages,
//! Ollama chat) from a script and records everything it was sent.  No real AI service and no real key
//! is ever used.  What is held: delivered closed; the key sealed and never returned or logged; the
//! standing text FIRST in every request, absent from every preview, answer and audit entry, and counted
//! in the size; the limits; the sensitive-database rule and the egress path; nothing the model returns
//! is run; the BASIC check loop is bounded; every request is audited without its content.

mod common;

use auth::jx::Get;
use common::*;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use store::Reader;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use text::json::{self, Json};

// ---- the fake provider --------------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Seen {
    path: String,
    headers: Vec<(String, String)>,
    body: String,
}

struct Script {
    replies: Vec<String>,
    tokens: (u64, u64),
    cut: bool,
    delay_ms: u64,
    status: u16,
    served: usize,
}

struct Fake {
    port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
    script: Arc<Mutex<Script>>,
    stop: Arc<AtomicBool>,
}

impl Fake {
    fn start() -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let script = Arc::new(Mutex::new(Script { replies: vec!["ok".into()], tokens: (10, 5), cut: false, delay_ms: 0, status: 200, served: 0 }));
        let stop = Arc::new(AtomicBool::new(false));
        let (s2, sc2, st2) = (seen.clone(), script.clone(), stop.clone());
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                if st2.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(c) = conn else { continue };
                let (s3, sc3) = (s2.clone(), sc2.clone());
                std::thread::spawn(move || serve(c, s3, sc3));
            }
        });
        Fake { port, seen, script, stop }
    }

    fn addr(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn say(&self, replies: &[&str]) {
        let mut s = self.script.lock().unwrap();
        s.replies = replies.iter().map(|r| r.to_string()).collect();
        s.served = 0;
    }

    fn calls(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    fn last(&self) -> Seen {
        self.calls().last().cloned().expect("the fake provider was not called")
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

fn serve(mut c: TcpStream, seen: Arc<Mutex<Vec<Seen>>>, script: Arc<Mutex<Script>>) {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let (head_end, len) = loop {
        let n = match c.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        raw.extend_from_slice(&buf[..n]);
        if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&raw[..i]).to_lowercase();
            let len = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
            break (i + 4, len);
        }
    };
    while raw.len() < head_end + len {
        match c.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
        }
    }
    let head = String::from_utf8_lossy(&raw[..head_end]).into_owned();
    let path = head.lines().next().unwrap_or("").split_whitespace().nth(1).unwrap_or("").to_string();
    let headers: Vec<(String, String)> = head.lines().skip(1).filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect();
    let body = String::from_utf8_lossy(&raw[head_end..head_end + len]).into_owned();
    seen.lock().unwrap().push(Seen { path: path.clone(), headers, body });
    let (text, tokens, cut, delay, status) = {
        let mut s = script.lock().unwrap();
        let i = s.served.min(s.replies.len() - 1);
        s.served += 1;
        (s.replies[i].clone(), s.tokens, s.cut, s.delay_ms, s.status)
    };
    if delay > 0 {
        std::thread::sleep(std::time::Duration::from_millis(delay));
    }
    let t = Json::Str(text).to_text();
    let reply = if status != 200 {
        "{\"error\":\"nope\"}".to_string()
    } else if path.ends_with("/messages") {
        format!("{{\"content\":[{{\"type\":\"text\",\"text\":{}}}],\"stop_reason\":\"{}\",\"usage\":{{\"input_tokens\":{},\"output_tokens\":{}}}}}", t, if cut { "max_tokens" } else { "end_turn" }, tokens.0, tokens.1)
    } else if path.ends_with("/api/chat") {
        format!("{{\"message\":{{\"role\":\"assistant\",\"content\":{}}},\"done\":true,\"done_reason\":\"{}\",\"prompt_eval_count\":{},\"eval_count\":{}}}", t, if cut { "length" } else { "stop" }, tokens.0, tokens.1)
    } else {
        format!("{{\"choices\":[{{\"message\":{{\"role\":\"assistant\",\"content\":{}}},\"finish_reason\":\"{}\"}}],\"usage\":{{\"prompt_tokens\":{},\"completion_tokens\":{}}}}}", t, if cut { "length" } else { "stop" }, tokens.0, tokens.1)
    };
    let _ = write!(c, "HTTP/1.1 {} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", status, reply.len(), reply);
}

// ---- the rig ----------------------------------------------------------------------------------------------

const KEY: &str = "fake-key-ABCD1234";
const SYS_STANDING: &str = "SYSTEM-STANDING-ALPHA-7731: always answer for WebMV.";
const DB_STANDING: &str = "DB-STANDING-BETA-4410: the orders file is called PUB here.";

struct Rig {
    env: Env,
    fake: Fake,
    admin: Client,
    dev: Client,
    logs: Arc<Mutex<Vec<String>>>,
}

fn rig(kind: &str) -> Rig {
    let logs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let l2 = logs.clone();
    let env = Env::with(Opts {
        cfg: Box::new(move |c| {
            let l = l2.clone();
            c.api.log = Some(Arc::new(move |s: &str| l.lock().unwrap().push(s.to_string())));
        }),
        ..Opts::default()
    });
    let fake = Fake::start();
    let admin = env.elevated("admin2");
    let body = format!("{{\"kind\":\"{}\",\"address\":\"{}\",\"model\":\"fake-1\",\"key\":\"{}\"}}", kind, fake.addr(), KEY);
    let r = admin.put("/api/v1/system/ai/providers/fake", &[], &body);
    assert_eq!(r.status, 200, "{}", r.text());
    let r = admin.send("PATCH", "/api/v1/dbs/main/ai/settings", &[], Some("{\"enabled\":true,\"provider\":\"fake\"}"));
    assert_eq!(r.status, 200, "{}", r.text());
    env.sys().set_ai("dev1", true, "test").unwrap();
    let mut dev = env.client();
    dev.sign_in_fully("dev1");
    let tk = env.token_client("dev1", auth::Level::Developer);
    make_described(&tk, "PUB", &[("VAL", "text")]);
    assert_eq!(tk.put("/api/v1/dbs/main/files/PUB/records/r1", &[("If-None-Match", "*")], &recn(&[("VAL", "VALUE-SENTINEL-9X")])).status, 201);
    Rig { env, fake, admin, dev, logs }
}

fn ask(r: &Rig, q: &str) -> Resp {
    r.dev.post("/api/v1/dbs/main/ai/ask", &Json::Obj(vec![("question".into(), Json::Str(q.into()))]).to_text())
}

/// The messages a provider received, as (role, text), whichever kind spoke: system blocks first.
fn messages_of(body: &str) -> Vec<(String, String)> {
    let j = json::parse(body).unwrap();
    let mut out = Vec::new();
    if let Some(sys) = j.arr("system") {
        for b in sys {
            out.push(("system".to_string(), b.str("text").unwrap().to_string()));
        }
    }
    for m in j.arr("messages").unwrap() {
        out.push((m.str("role").unwrap().to_string(), m.str("content").unwrap().to_string()));
    }
    out
}

/// The one refusal of a helper limit: 429 `ai.limit` with `Retry-After` and the limit's name in `limit`.
fn assert_limit(r: &Resp, name: &str) {
    assert_eq!((r.status, r.code()), (429, "ai.limit".to_string()), "{}", r.text());
    assert_eq!(r.json().str("limit"), Some(name), "{}", r.text());
    assert!(r.header("retry-after").is_some_and(|w| w.parse::<u64>().is_ok()), "a limit says when to try again: {}", r.text());
}

fn tree_reply() -> &'static str {
    "{\"verb\":\"count\",\"file\":\"PUB\"}"
}

// ---- closed as delivered, and who may do what -------------------------------------------------------------

#[test]
fn the_helper_is_closed_as_delivered_and_says_why() {
    let env = Env::new();
    let mut dev = env.client();
    dev.sign_in_fully("dev1");
    let s = dev.get("/api/v1/dbs/main/ai").json();
    assert_eq!(s.boolean("available"), Some(false));
    let codes: Vec<String> = s.arr("reasons").unwrap().iter().map(|r| r.str("code").unwrap().to_string()).collect();
    assert_eq!(codes, vec!["ai.db_off", "ai.person_off"]);
    let r = dev.post("/api/v1/dbs/main/ai/ask", "{\"question\":\"how many?\"}");
    assert_gate(&r, "ai_enabled", "the helper is off in the database");
    // no provider exists
    let admin = env.elevated("admin2");
    assert!(admin.get("/api/v1/system/ai/providers").json().arr("items").unwrap().is_empty());
    // only an elevated admin configures anything
    for (m, p, b) in [("PUT", "/api/v1/system/ai/providers/x", "{}"), ("PATCH", "/api/v1/system/ai/limits", "{}"), ("PUT", "/api/v1/system/ai/standing", "{\"text\":\"x\"}"), ("PATCH", "/api/v1/dbs/main/ai/settings", "{\"enabled\":true}"), ("PUT", "/api/v1/dbs/main/ai/standing", "{\"text\":\"x\"}")] {
        let r = dev.send(m, p, &[], Some(b));
        assert_denied(&r, "role", &format!("{} {}", m, p));
    }
    for p in ["/api/v1/system/ai/standing", "/api/v1/dbs/main/ai/standing", "/api/v1/system/ai/providers", "/api/v1/system/ai/limits"] {
        assert_eq!(dev.get(p).status, 403, "{}: the standing texts and providers are an elevated admin's to read", p);
    }
    // the refusal was audited without content
    let a = admin.get("/api/v1/system/audit?page_size=1000").text();
    assert!(a.contains("ai.db_off"), "a refused request is an audit entry");
}

#[test]
fn a_person_needs_their_ai_flag_and_their_own_grant() {
    let r = rig("openai");
    r.env.sys().set_ai("dev1", false, "test").unwrap();
    let x = ask(&r, "how many?");
    assert_gate(&x, "ai", "the person's ai flag is off");
    assert!(r.fake.calls().is_empty(), "nothing was sent");
    // a user (not a developer) reads no raw records here: the helper is refused as the raw routes are
    r.env.sys().set_ai("user1", true, "test").unwrap();
    let mut u = r.env.client();
    u.sign_in_fully("user1");
    assert_eq!(u.get("/api/v1/dbs/main/ai").status, 200);
    assert_gate(&u.post("/api/v1/dbs/main/ai/ask", "{\"question\":\"how many?\"}"), "users_read_raw", "a user asks");
    assert_eq!(u.post("/api/v1/dbs/main/ai/basic", "{\"request\":\"x\"}").status, 403);
    // somebody with no grant in the database does not find it
    let mut n = r.env.client();
    n.sign_in_fully("nobody");
    assert_eq!(n.get("/api/v1/dbs/main/ai").status, 404);
}

// ---- the key ----------------------------------------------------------------------------------------------------

#[test]
fn the_key_is_sealed_never_returned_never_logged_and_goes_only_to_its_provider() {
    let r = rig("openai");
    r.fake.say(&[tree_reply()]);
    assert_eq!(ask(&r, "how many?").status, 200);
    let seen = r.fake.last();
    assert!(seen.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("authorization") && *v == format!("Bearer {}", KEY)), "the provider got the key");
    // what an admin sees: set, and the last four characters
    let list = r.admin.get("/api/v1/system/ai/providers");
    assert!(!list.text().contains(KEY) && !list.text().contains("fake-key"), "{}", list.text());
    let p = list.json().arr("items").unwrap()[0].clone();
    assert_eq!(p.get("key").unwrap().boolean("set"), Some(true));
    assert_eq!(p.get("key").unwrap().str("last4"), Some("1234"));
    // no route returns it; the sealed value in the system database is not the key
    let stored = r.env.sys().database().store().get(store::ks::AI_PROVIDERS, b"provider.fake").unwrap().unwrap();
    assert!(!String::from_utf8_lossy(&stored).contains(KEY));
    assert_eq!(r.env.sys().ai_provider_key("fake").as_deref(), Some(KEY));
    // not in the audit trail, not in the log, not in anything the person received
    assert!(!r.admin.get("/api/v1/system/audit?page_size=1000").text().contains("fake-key"));
    assert!(r.logs.lock().unwrap().iter().all(|l| !l.contains("fake-key")), "the key was logged");
    assert!(!ask(&r, "how many?").text().contains("fake-key"));
    // replacing keeps nothing of the old one; omitting keeps it; null removes it
    let upd = |b: &str| r.admin.put("/api/v1/system/ai/providers/fake", &[], b);
    let base = format!("\"kind\":\"openai\",\"address\":\"{}\",\"model\":\"fake-1\"", r.fake.addr());
    assert_eq!(upd(&format!("{{{}}}", base)).json().get("key").unwrap().boolean("set"), Some(true));
    let new = upd(&format!("{{{},\"key\":\"another-key-WXYZ9876\"}}", base));
    assert_eq!(new.json().get("key").unwrap().str("last4"), Some("9876"));
    assert!(!new.text().contains("another-key"));
    assert_eq!(upd(&format!("{{{},\"key\":null}}", base)).json().get("key").unwrap().boolean("set"), Some(false));
    assert!(r.env.sys().ai_provider_key("fake").is_none());
    // a database that names a provider keeps it from being removed
    assert_eq!(r.admin.delete("/api/v1/system/ai/providers/fake", &[]).code(), "ai.invalid");
}

#[test]
fn a_provider_must_state_where_data_goes_and_plain_http_stays_local() {
    let env = Env::new();
    let admin = env.elevated("admin2");
    let put = |name: &str, b: &str| admin.put(&format!("/api/v1/system/ai/providers/{}", name), &[], b);
    // an https service WebMV knows is filled in; one it does not know must be described
    let r = put("deepseek", "{\"kind\":\"openai\",\"address\":\"https://api.deepseek.com\",\"model\":\"deepseek-chat\",\"key\":\"abcdefgh-1234\"}");
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    assert!(j.str("processed").unwrap().contains("People's Republic of China") && j.str("training").unwrap().contains("training"), "{}", r.text());
    assert_eq!(j.str("scope"), Some("internet"));
    assert!(j.get("egress").unwrap().str("caddy_route").unwrap().contains("reverse_proxy https://api.deepseek.com"), "{}", r.text());
    let r = put("cloud", "{\"kind\":\"openai\",\"address\":\"https://ai.example.test\",\"model\":\"m\"}");
    assert_eq!((r.status, r.code()), (422, "ai.invalid".to_string()), "{}", r.text());
    assert_eq!(put("cloud", "{\"kind\":\"openai\",\"address\":\"https://ai.example.test\",\"model\":\"m\",\"processed\":\"in a datacentre in X\",\"training\":\"never trained on\"}").status, 200);
    // plain http only to this machine or the local network
    assert_eq!(put("bad", "{\"kind\":\"openai\",\"address\":\"http://ai.example.test\",\"model\":\"m\",\"processed\":\"a\",\"training\":\"b\"}").code(), "ai.invalid");
    assert_eq!(put("bad", "{\"kind\":\"openai\",\"address\":\"http://8.8.8.8:80\",\"model\":\"m\",\"processed\":\"a\",\"training\":\"b\"}").code(), "ai.invalid");
    let ok = put("local", "{\"kind\":\"ollama\",\"model\":\"qwen\"}");
    assert_eq!(ok.status, 200, "{}", ok.text());
    assert_eq!(ok.json().str("scope"), Some("machine"));
    assert_eq!(put("lan", "{\"kind\":\"ollama\",\"address\":\"http://192.168.1.20:11434\",\"model\":\"qwen\"}").json().str("scope"), Some("network"));
    // the egress base is a plain loopback address only
    let r = admin.send("PATCH", "/api/v1/system/ai/limits", &[], Some("{\"egress_base\":\"http://10.0.0.9:8180\"}"));
    assert_eq!(r.code(), "ai.invalid");
    // each change is an audit entry
    let a = admin.get("/api/v1/system/audit?page_size=1000").text();
    assert!(a.contains("ai.provider_set"), "{}", a);
}

// ---- the standing text --------------------------------------------------------------------------------------------

#[test]
fn the_standing_text_is_sent_first_and_never_shown_in_any_kind() {
    for kind in ["openai", "anthropic", "ollama"] {
        let r = rig(kind);
        assert_eq!(r.admin.put("/api/v1/system/ai/standing", &[], &format!("{{\"text\":\"{}\"}}", SYS_STANDING)).status, 200);
        assert_eq!(r.admin.put("/api/v1/dbs/main/ai/standing", &[], &format!("{{\"text\":\"{}\"}}", DB_STANDING)).status, 200);
        let question = "  How many  open orders?\nsecond line \u{e9} <b>x</b>";
        let q = Json::Obj(vec![("question".into(), Json::Str(question.into()))]).to_text();
        r.fake.say(&[tree_reply()]);
        // the preview: no text of either standing text, and the size counts them
        let pv = r.dev.post("/api/v1/dbs/main/ai/ask", &Json::Obj(vec![("question".into(), Json::Str(question.into())), ("preview".into(), Json::Bool(true))]).to_text());
        assert_eq!(pv.status, 200, "{}: {}", kind, pv.text());
        for t in ["STANDING-ALPHA", "STANDING-BETA", SYS_STANDING, DB_STANDING] {
            assert!(!pv.text().contains(t), "{}: the preview shows the standing text: {}", kind, pv.text());
        }
        let pj = pv.json();
        assert!(r.fake.calls().is_empty(), "{}: a preview sends nothing", kind);
        assert_eq!(pj.str("question"), Some(question), "the question is shown exactly as typed");
        let counted = SYS_STANDING.len() + DB_STANDING.len() + pj.str("instruction").unwrap().len() + question.len();
        assert_eq!(pj.num("bytes"), Some(counted as u64), "{}: the size counts both standing texts", kind);
        // the real request: the standing texts first, in order, then WebMV's instruction, then the question exactly as typed
        let a = r.dev.post("/api/v1/dbs/main/ai/ask", &q);
        assert_eq!(a.status, 200, "{}: {}", kind, a.text());
        for t in ["STANDING-ALPHA", "STANDING-BETA"] {
            assert!(!a.text().contains(t), "{}: the answer shows the standing text", kind);
        }
        let m = messages_of(&r.fake.last().body);
        assert_eq!(m[0], ("system".to_string(), SYS_STANDING.to_string()), "{}: {:?}", kind, m);
        assert_eq!(m[1], ("system".to_string(), DB_STANDING.to_string()), "{}", kind);
        assert!(m[2].1.contains("JSON query tree") && m[2].0 == "system", "{}: WebMV's instruction comes after them", kind);
        let last = m.last().unwrap();
        assert_eq!((last.0.as_str(), last.1.as_str()), ("user", question), "{}: the question exactly as typed", kind);
        assert_eq!(m.iter().filter(|(_, t)| t.contains("STANDING-")).count(), 2);
        // the path and headers of the kind
        let seen = r.fake.last();
        match kind {
            "openai" => assert_eq!(seen.path, "/v1/chat/completions"),
            "anthropic" => {
                assert_eq!(seen.path, "/v1/messages");
                assert!(seen.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("x-api-key") && v == KEY));
                assert!(seen.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("anthropic-version")));
            }
            _ => assert_eq!(seen.path, "/api/chat"),
        }
        assert!(json::parse(&seen.body).unwrap().get("max_tokens").is_some() || kind == "ollama", "the longest answer is asked of the provider");
        // the standing text is in no preview or answer of the other features either, and goes first there too
        r.fake.say(&["An explanation."]);
        let e = r.dev.post("/api/v1/dbs/main/ai/explain", "{\"question\":\"what is query.type?\",\"material\":\"query.type: AMOUNT is a number\"}");
        assert_eq!(e.status, 200, "{}", e.text());
        assert_eq!(e.json().str("answer"), Some("An explanation."));
        assert!(!e.text().contains("STANDING-"));
        let m = messages_of(&r.fake.last().body);
        assert_eq!((m[0].1.as_str(), m[1].1.as_str()), (SYS_STANDING, DB_STANDING));
        assert!(m[2].1.contains("MATERIAL") && m[2].1.contains("AMOUNT is a number"));
        // the audit holds no content and no standing text
        let audit = r.admin.get("/api/v1/system/audit?page_size=1000").text();
        assert!(audit.contains("ai.request") && !audit.contains("STANDING-") && !audit.contains("open orders") && !audit.contains("An explanation."), "{}", kind);
    }
}

#[test]
fn only_an_elevated_admin_reads_or_edits_the_standing_text_and_a_change_is_audited_with_length_and_hash() {
    let r = rig("openai");
    let st = r.admin.get("/api/v1/system/ai/standing").json();
    assert_eq!(st.boolean("custom"), Some(false), "WebMV ships a default");
    assert!(st.str("text").unwrap().contains("WebMV") && st.num("max_chars") == Some(4000));
    let before = st.str("text").unwrap().to_string();
    let put = r.admin.put("/api/v1/system/ai/standing", &[], &format!("{{\"text\":\"{}\"}}", SYS_STANDING));
    assert_eq!(put.json().boolean("custom"), Some(true));
    assert_eq!(r.admin.get("/api/v1/system/ai/standing").json().str("text"), Some(SYS_STANDING));
    // the entry has old and new length and hash, not the text
    let audit = r.admin.get("/api/v1/system/audit?page_size=1000").text();
    let new_hash = crypto::to_hex(&crypto::hash(SYS_STANDING.as_bytes()));
    let old_hash = crypto::to_hex(&crypto::hash(before.as_bytes()));
    assert!(audit.contains(&new_hash) && audit.contains(&old_hash) && audit.contains("ai.standing_changed"), "{}", audit);
    assert!(!audit.contains("ALPHA-7731"));
    // back to the default restores it
    let d = r.admin.delete("/api/v1/system/ai/standing", &[]);
    assert_eq!((d.json().boolean("custom"), d.json().str("text")), (Some(false), Some(before.as_str())));
    // an admin outside admin mode is refused
    let mut plain = r.env.client();
    plain.sign_in_fully("admin1");
    assert_denied(&plain.get("/api/v1/system/ai/standing"), "admin_mode", "an admin outside admin mode");
    // the database's text starts empty and is the admin's too
    let db = r.admin.get("/api/v1/dbs/main/ai/standing").json();
    assert_eq!((db.boolean("custom"), db.str("text")), (Some(false), Some("")));
    // an empty database text is not sent
    r.fake.say(&[tree_reply()]);
    assert_eq!(ask(&r, "how many?").status, 200);
    let m = messages_of(&r.fake.last().body);
    assert_eq!(m.len(), 3, "the default system text, WebMV's instruction and the question: {:?}", m.iter().map(|(r, _)| r.as_str()).collect::<Vec<_>>());
}

#[test]
fn a_standing_text_with_a_secret_or_over_4000_characters_is_refused_and_the_refusal_audited_without_the_text() {
    let r = rig("openai");
    for bad in [
        "Use sk-abcdefghijklmnopqrstuvwx to call.",
        "password = hunter2x",
        "api_key: abc123def456ghi",
        "AKIAABCDEFGHIJKLMNOP",
        "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
        "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abcdefghijk",
        "-----BEGIN PRIVATE KEY-----\nMIIB",
    ] {
        for path in ["/api/v1/system/ai/standing", "/api/v1/dbs/main/ai/standing"] {
            let b = Json::Obj(vec![("text".into(), Json::Str(bad.into()))]).to_text();
            let x = r.admin.put(path, &[], &b);
            assert_eq!((x.status, x.code()), (422, "ai.standing_secret".to_string()), "{} {}: {}", path, bad, x.text());
            assert!(!x.text().contains(bad), "the refusal repeats the text");
        }
    }
    let audit = r.admin.get("/api/v1/system/audit?page_size=1000").text();
    assert!(audit.contains("ai.standing_refused") && audit.contains("denied"), "{}", audit);
    for bad in ["hunter2x", "sk-abcdefghijklmnopqrstuvwx", "AKIAABCDEFGHIJKLMNOP", "MIIB"] {
        assert!(!audit.contains(bad), "the audit holds the refused text: {}", bad);
    }
    assert_eq!(r.admin.get("/api/v1/system/ai/standing").json().boolean("custom"), Some(false), "nothing was saved");
    // 4,000 characters in any language are accepted, 4,001 are not
    let ru: String = "\u{43f}".repeat(4000);
    assert_eq!(r.admin.put("/api/v1/system/ai/standing", &[], &format!("{{\"text\":\"{}\"}}", ru)).status, 200);
    assert_eq!(r.admin.put("/api/v1/system/ai/standing", &[], &format!("{{\"text\":\"{}\\u043f\"}}", ru)).code(), "ai.invalid");
    // prose that only mentions passwords is fine
    assert_eq!(r.admin.put("/api/v1/system/ai/standing", &[], "{\"text\":\"Never ask for a password: ever. Reply in French.\"}").status, 200);
}

// ---- the limits ------------------------------------------------------------------------------------------------------

#[test]
fn the_limits_have_the_designs_defaults_and_each_refusal_names_its_limit() {
    let r = rig("openai");
    let l = r.admin.get("/api/v1/system/ai/limits").json();
    for (k, d) in [("tokens_per_day", 100_000), ("request_bytes", 65_536), ("reply_bytes", 65_536), ("timeout_seconds", 30), ("max_answer_tokens", 1024)] {
        assert_eq!(l.get(k).unwrap().num("value"), Some(d), "{}", k);
    }
    assert_eq!(r.admin.send("PATCH", "/api/v1/system/ai/limits", &[], Some("{\"timeout_seconds\":301}")).code(), "ai.invalid", "at most 300");
    let old = r.admin.send("PATCH", "/api/v1/system/ai/limits", &[], Some("{\"timeout_secs\":20}"));
    assert_eq!(old.status, 422, "the old name is refused: {}", old.text());
    assert_eq!(r.admin.send("PATCH", "/api/v1/system/ai/limits", &[], Some("{\"nonsense\":1}")).code(), "ai.invalid");
    let patch = |b: &str| assert_eq!(r.admin.send("PATCH", "/api/v1/system/ai/limits", &[], Some(b)).status, 200);
    // the longest answer is passed to the provider, and a cut-off answer is refused, not passed as whole
    r.fake.say(&[tree_reply()]);
    assert_eq!(ask(&r, "how many?").status, 200);
    assert_eq!(json::parse(&r.fake.last().body).unwrap().num("max_tokens"), Some(1024));
    patch("{\"max_answer_tokens\":64}");
    assert_eq!(json::parse(&{
        assert_eq!(ask(&r, "how many?").status, 200);
        r.fake.last().body
    })
    .unwrap()
    .num("max_tokens"), Some(64));
    r.fake.script.lock().unwrap().cut = true;
    let cut = ask(&r, "how many?");
    assert_limit(&cut, "max_answer_tokens");
    assert!(!cut.text().contains("PUB"), "no part of a cut answer is shown");
    r.fake.script.lock().unwrap().cut = false;
    // request size: the standing text counts, so a limit just above the rest still refuses
    let pv = r.dev.post("/api/v1/dbs/main/ai/ask", "{\"question\":\"how many?\",\"preview\":true}").json();
    let bytes = pv.num("bytes").unwrap();
    let without = (pv.str("instruction").unwrap().len() + pv.str("question").unwrap().len()) as u64;
    assert!(without + 10 < bytes && without + 10 >= 1024);
    let before = r.fake.calls().len();
    patch(&format!("{{\"request_bytes\":{}}}", without + 10));
    let x = ask(&r, "how many?");
    assert_limit(&x, "request_bytes");
    patch(&format!("{{\"request_bytes\":{}}}", bytes));
    assert_eq!(ask(&r, "how many?").status, 200, "exactly the limit passes");
    assert_eq!(r.fake.calls().len(), before + 1, "the refused request was never sent");
    patch("{\"request_bytes\":65536}");
    // reply size
    r.fake.say(&[&"x".repeat(3000)]);
    patch("{\"reply_bytes\":1024}");
    let x = ask(&r, "how many?");
    assert_limit(&x, "reply_bytes");
    patch("{\"reply_bytes\":65536}");
    // time out
    r.fake.say(&[tree_reply()]);
    r.fake.script.lock().unwrap().delay_ms = 2500;
    patch("{\"timeout_seconds\":1}");
    let x = ask(&r, "how many?");
    assert_limit(&x, "timeout_seconds");
    r.fake.script.lock().unwrap().delay_ms = 0;
    patch("{\"timeout_seconds\":30}");
    // tokens per person per day: a person who has used them is refused with the limit named, others are not
    r.fake.script.lock().unwrap().tokens = (3000, 1900);
    patch("{\"tokens_per_day\":6000}");
    let used = r.env.sys().ai_usage("dev1");
    assert!(used > 0, "usage is counted");
    let mut refused = None;
    for _ in 0..6 {
        let x = ask(&r, "how many?");
        if x.status != 200 {
            refused = Some(x);
            break;
        }
    }
    let x = refused.expect("the daily limit was never reached");
    assert_limit(&x, "tokens_per_day");
    let wait: u64 = x.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=86_400).contains(&wait), "Retry-After is the seconds to the next UTC day: {}", wait);
    let st = r.dev.get("/api/v1/dbs/main/ai").json();
    assert_eq!(st.get("usage").unwrap().num("tokens_per_day"), Some(6000));
    assert_eq!(r.env.sys().ai_usage("dev2"), 0, "the count is per person");
}

// ---- the boundary: what is sent, what is refused ----------------------------------------------------------------------

#[test]
fn only_what_the_person_may_read_is_described_and_never_a_value_a_key_or_a_token() {
    let r = rig("openai");
    let tk = r.env.token_client("dev1", auth::Level::Developer);
    assert_eq!(make_file(&tk, "PRIVFILE", "").status, 201);
    // dev2 may read PUB only
    let mut g = auth::Grant::new(auth::Level::Developer);
    g.files.insert("PRIVFILE".to_string(), auth::Rights::of(&[]));
    g.files.insert("PUB".to_string(), auth::Rights::ALL);
    r.env.sys().set_grant("dev2", "main", Some(g), "test").unwrap();
    r.env.sys().set_ai("dev2", true, "test").unwrap();
    let mut d2 = r.env.client();
    d2.sign_in_fully("dev2");
    r.fake.say(&[tree_reply()]);
    let a1 = ask(&r, "how many?");
    assert_eq!(a1.status, 200, "{}", a1.text());
    let sent1 = r.fake.last().body;
    assert!(sent1.contains("PRIVFILE") && sent1.contains("FILE PUB"));
    let a2 = d2.post("/api/v1/dbs/main/ai/ask", "{\"question\":\"how many?\"}");
    assert_eq!(a2.status, 200, "{}", a2.text());
    let sent2 = r.fake.last().body;
    assert!(!sent2.contains("PRIVFILE") && sent2.contains("FILE PUB"), "a file the person may not read is not described: {}", sent2);
    // never a record value, the key, a token or another database; and the person's answer holds none of it either
    let token_text = {
        r.env.api_on("dev1", "main");
        let (_, t) = r.env.sys().create_token("dev1", "main", auth::Level::Developer, &all_scopes(), "t", auth_now() + 60_000, "t", "local").unwrap();
        t
    };
    for sent in [&sent1, &sent2] {
        for forbidden in ["VALUE-SENTINEL-9X", "fake-key", &token_text, "system.master", "other.wmv"] {
            assert!(!sent.contains(forbidden), "sent to the provider: {}", forbidden);
        }
    }
    assert!(!a1.text().contains("VALUE-SENTINEL-9X"));
}

#[test]
fn a_sensitive_database_refuses_an_outside_provider_until_an_admin_allows_it_and_https_goes_through_the_egress() {
    let r = rig("openai");
    // a provider on the internet: https, reached through the loopback Caddy listener (here, the fake)
    let l = r.admin.send("PATCH", "/api/v1/system/ai/limits", &[], Some(&format!("{{\"egress_base\":\"{}\"}}", r.fake.addr())));
    assert_eq!(l.status, 200, "{}", l.text());
    let c = r.admin.put("/api/v1/system/ai/providers/cloud", &[], "{\"kind\":\"openai\",\"address\":\"https://api.cloud.test/v1\",\"model\":\"m\",\"key\":\"cloud-key-QRST5678\",\"processed\":\"in a datacentre abroad\",\"training\":\"may train\"}");
    assert_eq!(c.status, 200, "{}", c.text());
    assert!(c.json().get("egress").unwrap().str("path_prefix") == Some("/api.cloud.test"));
    assert_eq!(r.admin.send("PATCH", "/api/v1/dbs/main/ai/settings", &[], Some("{\"provider\":\"cloud\"}")).status, 200);
    r.fake.say(&[tree_reply()]);
    // not sensitive: it goes, through the egress, path and host as the Caddy route would take them
    let ok = ask(&r, "how many?");
    assert_eq!(ok.status, 200, "{}", ok.text());
    let seen = r.fake.last();
    assert_eq!(seen.path, "/api.cloud.test/v1/chat/completions");
    assert!(seen.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("authorization") && v == "Bearer cloud-key-QRST5678"));
    // the database is marked sensitive: the outside provider is refused, with the reason, and nothing is sent
    assert_eq!(r.admin.send("PATCH", "/api/v1/dbs/main/files/PUB", &[], Some("{\"sensitive\":true}")).status, 200);
    let n = r.fake.calls().len();
    let x = ask(&r, "how many?");
    assert_denied(&x, "sensitive", "an outside provider on a sensitive database");
    assert!(x.text().contains("in a datacentre abroad"), "the refusal says where the data would go");
    assert_eq!(r.fake.calls().len(), n);
    let st = r.dev.get("/api/v1/dbs/main/ai").json();
    assert_eq!(st.arr("reasons").unwrap()[0].str("code"), Some("ai.sensitive_refused"));
    assert_eq!(r.admin.get("/api/v1/dbs/main/ai/settings").json().boolean("refused_for_sensitive"), Some(true));
    // a developer cannot loosen it; an elevated admin can, audited; it holds for that provider only
    assert_eq!(r.dev.send("PATCH", "/api/v1/dbs/main/ai/settings", &[], Some("{\"allow_outside\":true}")).status, 403);
    let a = r.admin.send("PATCH", "/api/v1/dbs/main/ai/settings", &[], Some("{\"allow_outside\":true}"));
    assert_eq!(a.json().boolean("allow_outside"), Some(true), "{}", a.text());
    assert_eq!(ask(&r, "how many?").status, 200);
    let audit = r.admin.get("/api/v1/system/audit?page_size=1000").text();
    assert!(audit.contains("provider allowed to process its sensitive data outside this machine"), "{}", audit);
    // naming another provider ends the allowance
    assert_eq!(r.admin.send("PATCH", "/api/v1/dbs/main/ai/settings", &[], Some("{\"provider\":\"fake\"}")).status, 200);
    assert_eq!(r.admin.send("PATCH", "/api/v1/dbs/main/ai/settings", &[], Some("{\"provider\":\"cloud\"}")).json().boolean("allow_outside"), Some(false));
    assert_denied(&ask(&r, "how many?"), "sensitive", "the allowance ended with the provider");
    // a provider on this machine is never refused for sensitivity
    assert_eq!(r.admin.send("PATCH", "/api/v1/dbs/main/ai/settings", &[], Some("{\"provider\":\"fake\"}")).status, 200);
    assert_eq!(ask(&r, "how many?").status, 200);
}

// ---- ask the data: a tree, shown, never run ----------------------------------------------------------------------------

#[test]
fn ask_the_data_gives_a_tree_and_its_sentence_and_runs_nothing() {
    let r = rig("openai");
    // PUB is sensitive, so every read of it is audited: asking must make none, running must make one
    assert_eq!(r.admin.send("PATCH", "/api/v1/dbs/main/files/PUB", &[], Some("{\"sensitive\":true}")).status, 200);
    let reads = |r: &Rig| -> usize {
        let j = r.admin.get("/api/v1/dbs/main/audit?page_size=1000").json();
        j.arr("items").unwrap().iter().filter(|e| e.str("action") == Some("read") && e.str("file") == Some("PUB")).count()
    };
    let before = reads(&r);
    r.fake.say(&["Here you go:\n```json\n{\"verb\":\"count\",\"file\":\"PUB\"}\n```"]);
    let a = ask(&r, "how many PUB records are there?");
    assert_eq!(a.status, 200, "{}", a.text());
    let j = a.json();
    assert_eq!(j.boolean("valid"), Some(true));
    assert_eq!(j.str("sentence"), Some("COUNT PUB"), "{}", a.text());
    assert_eq!(j.get("tree").unwrap().str("verb"), Some("count"));
    assert_eq!(reads(&r), before, "asking read no data");
    // run only on a separate explicit request, as the person, under their grants
    let run = r.dev.post("/api/v1/dbs/main/query", &format!("{{\"tree\":{}}}", j.get("tree").unwrap().to_text()));
    assert_eq!(run.status, 200, "{}", run.text());
    // (a count reads no record; a list does, and is the person's own audited read)
    let list = r.dev.post("/api/v1/dbs/main/query", "{\"tree\":{\"verb\":\"list\",\"file\":\"PUB\"}}");
    assert_eq!(list.status, 200, "{}", list.text());
    assert!(reads(&r) > before, "running a query is the person's own audited read");
    // a wrong tree is sent back with the reason, within the bounded rounds
    r.fake.say(&["{\"verb\":\"count\",\"file\":\"GHOST\"}", tree_reply()]);
    let a = ask(&r, "how many?");
    assert_eq!(a.json().boolean("valid"), Some(true), "{}", a.text());
    assert_eq!(a.json().num("rounds"), Some(2));
    let m = messages_of(&r.fake.last().body);
    assert_eq!(m.iter().filter(|(role, _)| role == "user").count(), 2, "the refusal went back to the model");
    assert!(m.last().unwrap().1.contains("not accepted"));
    // never valid: the rounds end and the answer says so; it still ran nothing
    let calls = r.fake.calls().len();
    r.fake.say(&["not json at all"]);
    let a = ask(&r, "how many?");
    assert_eq!((a.status, a.json().boolean("valid")), (200, Some(false)), "{}", a.text());
    assert_eq!(r.fake.calls().len() - calls, 3, "three rounds (the limit check_rounds), no more");
    assert!(a.json().get("tree").unwrap() == &Json::Null);
    // the audit: who, database, provider, feature, sizes, tokens, outcome - and no content
    let audit = r.admin.get("/api/v1/system/audit?page_size=1000").text();
    assert!(audit.contains("ai.request") && audit.contains("feature") && audit.contains("request_bytes") && audit.contains("outcome"), "{}", audit);
    assert!(audit.contains("dev1") && audit.contains("fake"));
    assert!(!audit.contains("how many PUB records"), "the question is not audited");
}

// ---- BASIC drafting ----------------------------------------------------------------------------------------------------

#[test]
fn a_basic_draft_is_checked_and_sent_back_until_it_compiles_within_a_bounded_number_of_rounds_and_is_never_saved() {
    let r = rig("openai");
    let bad = "```basic\ncrt 'hello'\n```";
    let good = "```basic\nprint 'hello'\n```";
    r.fake.say(&[bad, good]);
    let b = r.dev.post("/api/v1/dbs/main/ai/basic", &Json::Obj(vec![("request".into(), Json::Str("say hello".into())), ("source".into(), Json::Str("print 'a'\n".into()))]).to_text());
    assert_eq!(b.status, 200, "{}", b.text());
    let j = b.json();
    assert_eq!((j.boolean("clean"), j.num("rounds"), j.boolean("saved")), (Some(true), Some(2), Some(false)), "{}", b.text());
    assert_eq!(j.str("code"), Some("print 'hello'"));
    assert!(j.str("diff").unwrap().contains("- print 'a'") && j.str("diff").unwrap().contains("+ print 'hello'"), "{}", b.text());
    // the second request carried the checker's findings back
    let m = messages_of(&r.fake.last().body);
    assert!(m.last().unwrap().1.contains("The checker found errors"), "{:?}", m.last());
    assert!(m[1].1.contains("THE CURRENT PROGRAM") && m[1].1.contains("print 'a'"), "{:?}", m);
    // bounded: a model that never gets it right stops at check_rounds, and the answer says it is not clean
    let n = r.fake.calls().len();
    r.fake.say(&[bad]);
    let b = r.dev.post("/api/v1/dbs/main/ai/basic", "{\"request\":\"say hello\"}");
    let j = b.json();
    assert_eq!((j.boolean("clean"), j.num("rounds")), (Some(false), Some(3)), "{}", b.text());
    assert!(!j.arr("diagnostics").unwrap().is_empty());
    assert_eq!(r.fake.calls().len() - n, 3);
    // the helper saved nothing: no program, no deployment
    assert!(r.dev.get("/api/v1/dbs/main/programs").json().to_text().find("hello").is_none());
    assert_eq!(r.admin.send("PATCH", "/api/v1/system/ai/limits", &[], Some("{\"check_rounds\":1}")).status, 200);
    let n = r.fake.calls().len();
    let b = r.dev.post("/api/v1/dbs/main/ai/basic", "{\"request\":\"say hello\"}");
    assert_eq!(b.json().num("rounds"), Some(1));
    assert_eq!(r.fake.calls().len() - n, 1);
    // the standing text went first here too
    assert_eq!(messages_of(&r.fake.last().body)[0].0, "system");
}

#[test]
fn a_failing_provider_gives_a_clear_refusal_that_repeats_nothing_of_it() {
    let r = rig("openai");
    r.fake.script.lock().unwrap().status = 401;
    let x = ask(&r, "how many?");
    assert_eq!((x.status, x.code()), (502, "ai.provider_refused_key".to_string()), "{}", x.text());
    assert!(!x.text().contains("nope") && !x.text().contains("fake-key"));
    r.fake.script.lock().unwrap().status = 200;
    // a provider nothing answers at
    assert_eq!(r.admin.put("/api/v1/system/ai/providers/fake", &[], "{\"kind\":\"openai\",\"address\":\"http://127.0.0.1:1\",\"model\":\"m\"}").status, 200);
    let x = ask(&r, "how many?");
    assert_eq!((x.status, x.code()), (502, "ai.provider_unreachable".to_string()), "{}", x.text());
    let audit = r.admin.get("/api/v1/system/audit?page_size=1000").text();
    assert!(audit.contains("ai.provider_refused_key") && audit.contains("ai.provider_unreachable"), "failures are audited with their outcome");
}
