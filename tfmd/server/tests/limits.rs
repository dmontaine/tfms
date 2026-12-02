// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The limits of the API at the boundary: a value AT the limit is accepted and one PAST it is refused with the
//! code the limits registry names (`limits::ALL`, `docs/limits.md`).  Also the answer of `GET /system/limits`
//! and of `tfmd limits --format json`, which are the registry's.  The numbers are the registry's constants.

mod common;

use auth::jx::Get;
use auth::Level;
use common::*;

const DB: &str = "/api/v1/dbs/main";
const RECS: &str = "/api/v1/dbs/main/files";

fn dev(env: &Env) -> Client {
    env.token_client("dev1", Level::Developer)
}

fn refused(r: &Resp, status: u16, code: &str) {
    assert_eq!((r.status, r.code().as_str()), (status, code), "{}", r.text());
}

#[test]
fn a_record_at_the_limit_is_stored_and_one_past_is_refused() {
    // a server with a small record limit (the setting `http_max_body` has a floor of 1,024 bytes) and a small body limit
    let env = Env::with(Opts {
        cfg: Box::new(|c| {
            c.api.max_record = 4096;
            c.limits.max_body = 5000;
        }),
        ..Opts::default()
    });
    let d = dev(&env);
    make_described(&d, "f", &[("A", "text")]);
    // the stored size of a record of one value of n bytes
    let stored = |n: usize| text::json::from_json_fields(&format!("[[[\"{}\"]]]", "a".repeat(n))).unwrap().len();
    let overhead = stored(1) - 1;
    let at = 4096 - overhead;
    assert_eq!(stored(at), 4096);
    let put = |id: &str, n: usize| d.put(&format!("{}/f/records/{}", RECS, id), &[("If-None-Match", "*")], &recn(&[("A", &"a".repeat(n))]));
    assert_eq!(put("at", at).status, 201, "a record of exactly the limit is stored");
    refused(&put("past", at + 1), 413, "record.too_large");
    // the request body is held first, to its own limit
    let big = format!("{{\"fields\":{{\"A\":\"{}\"}}}}", "a".repeat(6000));
    refused(&d.put(&format!("{}/f/records/body", RECS), &[("If-None-Match", "*")], &big), 413, "http.body_too_large");
    assert_eq!(d.get(&format!("{}/f/records/past", RECS)).status, 404, "nothing of the refused record was written");

    // a file name of 128 bytes is a file; one of 129 is refused
    let name = |n: usize| "n".repeat(n);
    assert_eq!(make_file(&d, &name(limits::NAME_BYTES), "").status, 201);
    refused(&make_file(&d, &name(limits::NAME_BYTES + 1), ""), 422, "file.invalid");
}

#[test]
fn the_page_and_transaction_limits() {
    let env = Env::new();
    let d = dev(&env);
    make_described(&d, "f", &[("A", "text")]);
    // the page of the record list: page_size 1 to 1000, more is refused, not clamped; `limit` pages nothing
    let page = |n: usize| d.get(&format!("{}/f/records?page_size={}", RECS, n));
    assert_eq!(page(limits::RECORD_PAGE_MAX).status, 200);
    refused(&page(limits::RECORD_PAGE_MAX + 1), 400, "request.invalid");
    refused(&page(0), 400, "request.invalid");
    // operations of one transaction
    let tx = format!("{}/batch", DB);
    let ops = |n: usize| {
        let items: Vec<String> = (0..n).map(|i| format!("{{\"op\":\"put\",\"file\":\"f\",\"id\":\"i{}\",\"fields\":{{\"A\":\"v\"}},\"if_none_match\":\"*\"}}", i)).collect();
        format!("{{\"items\":[{}]}}", items.join(","))
    };
    refused(&d.post(&tx, &ops(limits::TRANSACTION_OPS + 1)), 400, "request.invalid");
    assert_eq!(d.get(&format!("{}/f/records/i0", RECS)).status, 404, "nothing was written by the refused transaction");
    let r = d.post(&tx, &ops(limits::TRANSACTION_OPS));
    assert_eq!(r.status, 200, "{}", &r.text()[..r.text().len().min(300)]);
    assert_eq!(r.json().arr("results").unwrap().len(), limits::TRANSACTION_OPS);
    // the page of a query's answer, refused before anything runs
    let run = |n: usize| d.post(&format!("{}/query", DB), &format!("{{\"sentence\":\"LIST f\",\"page_size\":{}}}", n));
    let r = run(limits::QUERY_PAGE_MAX + 1);
    refused(&r, 400, "request.invalid");
    assert!(r.text().contains(&format!("1 to {}", limits::QUERY_PAGE_MAX)), "{}", r.text());
    let r = run(limits::QUERY_PAGE_MAX);
    assert!(!r.text().contains("page_size must be"), "the largest page is not refused for its size: {}", r.text());
    let r = d.post(&format!("{}/query", DB), &format!("{{\"sentence\":\"LIST f\",\"width\":{}}}", limits::QUERY_WIDTH_MAX + 1));
    refused(&r, 400, "request.invalid");
}

/// Robust 1, R1: a query nested past 128 levels (brackets, NOT, any / every / no) is refused `400 query.too_deep` with the position
/// where the depth passed the limit, however deep it goes (100,000 levels), by the sentence and by `?where=`; the server goes on
/// answering.  Exactly at the limit it is read.  The depth is counted on the way down, so a worker's stack is never at risk.
#[test]
fn a_query_nested_past_the_limit_is_refused_and_the_server_survives() {
    let env = Env::new();
    let d = dev(&env);
    make_described(&d, "f", &[("A", "text")]);
    let sentence = |s: &str| d.post(&format!("{}/query", DB), &format!("{{\"sentence\":\"{}\"}}", s));
    let nots = |n: usize| format!("COUNT f WHERE {}A IS EMPTY", "NOT ".repeat(n));
    let brackets = |n: usize| format!("COUNT f WHERE {}A IS EMPTY{}", "(".repeat(n), ")".repeat(n));
    // each inner collection is written through the binding of the level around it
    let anys = |n: usize| format!("COUNT f WHERE {}X.A IS EMPTY{} for X in LINES)", "any(".repeat(n), " for X in X.LINES)".repeat(n - 1));
    let limit = limits::QUERY_DEPTH;
    // exactly at the limit: read
    assert_eq!(sentence(&nots(limit)).status, 200);
    assert_eq!(sentence(&brackets(limit)).status, 200);
    // one past it, and far past it: refused, naming the limit and the position
    for (what, s, position) in [
        ("NOT", nots(limit + 1), "COUNT f WHERE ".len() + 4 * limit),
        ("brackets", brackets(limit + 1), "COUNT f WHERE ".len() + limit),
        ("NOT x 100,000", nots(100_000), "COUNT f WHERE ".len() + 4 * limit),
        ("brackets x 100,000", brackets(100_000), "COUNT f WHERE ".len() + limit),
    ] {
        let r = sentence(&s);
        refused(&r, 400, "query.too_deep");
        assert!(r.text().contains("128"), "{}: {}", what, r.text().chars().take(300).collect::<String>());
        let j = r.json();
        assert_eq!(j.get("position").and_then(|p| p.get("offset")), Some(&text::json::Json::Num(position.to_string())), "{}", what);
    }
    refused(&sentence(&anys(limit + 1)), 400, "query.too_deep");
    refused(&sentence(&anys(100_000)), 400, "query.too_deep");
    // the query tree: a tree nested past the limit is refused too (the JSON reader holds it to 128 levels first)
    let tree = |n: usize| format!("{{\"verb\":\"count\",\"file\":\"f\",\"where\":{}{}{}}}", "{\"not\":".repeat(n), "{\"test\":{\"expr\":{\"path\":[\"A\"]},\"op\":\"is_empty\"}}", "}".repeat(n));
    assert_eq!(d.post(&format!("{}/query", DB), &format!("{{\"tree\":{}}}", tree(100))).status, 200);
    let r = d.post(&format!("{}/query", DB), &format!("{{\"tree\":{}}}", tree(limit + 1)));
    assert_eq!(r.status, 400, "{}", r.text().chars().take(300).collect::<String>());
    // `?where=` (the request line holds 8,192 bytes: 1,300 NOTs are 7,800)
    let list = |w: &str| d.get(&format!("{}/f/records?where={}", RECS, w.replace(' ', "%20")));
    assert_eq!(list(&format!("{}A IS EMPTY", "NOT ".repeat(limit))).status, 200);
    refused(&list(&format!("{}A IS EMPTY", "NOT ".repeat(limit + 1))), 400, "query.too_deep");
    refused(&list(&format!("{}A IS EMPTY", "NOT ".repeat(1300))), 400, "query.too_deep");
    refused(&list(&format!("{}A IS EMPTY{}", "(".repeat(2000), ")".repeat(2000))), 400, "query.too_deep");
    // the server answers
    assert_eq!(env.client().get("/health").status, 200);
    assert_eq!(sentence(&nots(1)).status, 200);
}

#[test]
fn a_session_holds_at_most_a_thousand_locks() {
    let env = Env::new();
    let d = dev(&env);
    assert_eq!(make_file(&d, "f", "").status, 201);
    // (a lock names no field: the file needs none described)
    let lock = |i: usize| d.post(&format!("{}/locks", DB), &format!("{{\"file\":\"f\",\"id\":\"r{}\"}}", i));
    for i in 0..limits::LOCKS_PER_SESSION {
        let r = lock(i);
        assert_eq!(r.status, 201, "lock {}: {}", i, r.text());
    }
    refused(&lock(limits::LOCKS_PER_SESSION), 429, "lock.too_many");
}

#[test]
fn a_person_holds_at_most_so_many_tokens() {
    let env = Env::new();
    env.api_on("user1", "main");
    let make = |c: &Client| c.post("/api/v1/system/tokens", "{\"name\":\"t\",\"db\":\"main\",\"role\":\"user\",\"days\":30}");
    let mut c = env.client();
    c.sign_in_fully("user1");
    let mut first = String::new();
    for i in 0..limits::TOKENS_PER_PERSON {
        let r = make(&c);
        assert_eq!(r.status, 201, "token {}: {}", i, r.text());
        if i == 0 {
            first = r.json().str("id").unwrap().to_string();
        }
    }
    refused(&make(&c), 422, "token.too_many");
    // revoking one makes room for one
    assert_eq!(c.delete(&format!("/api/v1/system/tokens/{}", first), &[]).status, 204);
    assert_eq!(make(&c).status, 201);
    refused(&make(&c), 422, "token.too_many");
}

#[test]
fn a_person_has_at_most_so_many_sessions() {
    let env = Env::new();
    let mut open = Vec::new();
    for i in 0..limits::SESSIONS_PER_PERSON {
        let mut c = env.client();
        let r = c.sign_in("user1", PW);
        assert_eq!(r.status, 200, "session {}: {}", i, r.text());
        open.push(c);
    }
    let mut c = env.client();
    let r = c.sign_in("user1", PW);
    refused(&r, 429, "session.too_many");
    assert_eq!(r.header("retry-after"), Some("60"));
    // another person is not held by it
    let mut other = env.client();
    assert_eq!(other.sign_in("dev1", PW).status, 200);
    // signing out of one makes room for one
    let first = &open[0];
    let r = first.delete("/api/v1/system/session", &[]);
    assert!(r.status == 204 || r.status == 200, "{}", r.text());
    assert_eq!(c.sign_in("user1", PW).status, 200);
}

#[test]
fn the_http_head_limits_at_and_past_the_boundary() {
    let env = Env::new();
    let get = |head_len: usize| {
        // the request line and headers together are head_len bytes (the blank line that ends them is not counted)
        let first = "GET /health HTTP/1.1\r\nHost: tfmd\r\nConnection: close\r\nX-Pad: ";
        let pad = "a".repeat(head_len - first.len());
        raw(&env.sock, format!("{}{}\r\n\r\n", first, pad).as_bytes())
    };
    assert_eq!(get(limits::HTTP_HEAD_BYTES).status, 200, "a head of exactly the limit is read");
    let r = get(limits::HTTP_HEAD_BYTES + 1);
    refused(&r, 431, "http.headers_too_large");
    // the request line
    let line = |len: usize| {
        let path = format!("/{}", "a".repeat(len - "GET / HTTP/1.1".len()));
        raw(&env.sock, format!("GET {} HTTP/1.1\r\nHost: tfmd\r\nConnection: close\r\n\r\n", path).as_bytes())
    };
    assert_eq!(line(limits::HTTP_REQUEST_LINE_BYTES).status, 404, "a request line of exactly the limit is read (and there is no such path)");
    refused(&line(limits::HTTP_REQUEST_LINE_BYTES + 1), 414, "http.uri_too_long");
    // the number of headers
    let headers = |n: usize| {
        // Host and Connection are two of the n headers
        let h: String = (0..n - 2).map(|i| format!("X-H{}: v\r\n", i)).collect();
        raw(&env.sock, format!("GET /health HTTP/1.1\r\nHost: tfmd\r\nConnection: close\r\n{}\r\n", h).as_bytes())
    };
    assert_eq!(headers(limits::HTTP_HEADERS).status, 200);
    refused(&headers(limits::HTTP_HEADERS + 1), 431, "http.headers_too_large");
}

#[test]
fn a_program_text_at_the_checking_limit() {
    let env = Env::new();
    let d = dev(&env);
    let check = |n: usize| d.post(&format!("{}/check", DB), &format!("{{\"kind\":\"basic\",\"source\":\"rem {}\"}}", "a".repeat(n - 4)));
    assert_eq!(check(limits::BASIC_CHECK_BYTES).status, 200, "a text of exactly the limit is checked");
    refused(&check(limits::BASIC_CHECK_BYTES + 1), 413, "basic.too_large");
}

/// Robust 2, T1 and S2 through the server: a LIKE pattern of 1,000 elements is run, one of 1,001 is `400 query.pattern_too_long`; a
/// request line far over its limit (a 60 KB `?where=`, 10 KB of brackets) is answered `414 http.uri_too_long`, not reset.
#[test]
fn a_long_pattern_is_refused_and_a_long_request_line_is_answered() {
    use std::io::{Read, Write};
    let env = Env::new();
    let d = dev(&env);
    make_described(&d, "f", &[("A", "text")]);
    let like = |n: usize| d.post(&format!("{}/query", DB), &format!("{{\"sentence\":\"COUNT f WHERE A LIKE \\\"{}\\\"\"}}", "a".repeat(n)));
    assert_eq!(like(limits::MATCHES_ELEMENTS).status, 200);
    refused(&like(limits::MATCHES_ELEMENTS + 1), 400, "query.pattern_too_long");
    // the request line: raw, so that nothing in the client stops the send; read the answer to the end
    let raw = |target: String| {
        let mut s = std::os::unix::net::UnixStream::connect(&env.sock).unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
        let req = format!("GET {} HTTP/1.1\r\nHost: h\r\nAuthorization: Bearer x\r\n\r\n", target);
        s.write_all(req.as_bytes()).expect("the request is accepted until the answer");
        let mut out = Vec::new();
        s.read_to_end(&mut out).expect("the connection is closed cleanly, not reset");
        String::from_utf8_lossy(&out).into_owned()
    };
    for target in [format!("{}/f/records?where={}", RECS, "x".repeat(60_000)), format!("{}/f/records?where={}", RECS, "%28".repeat(10_000))] {
        let r = raw(target);
        assert!(r.starts_with("HTTP/1.1 414"), "{}", r.chars().take(200).collect::<String>());
        assert!(r.contains("http.uri_too_long"));
    }
    assert_eq!(env.client().get("/health").status, 200);
}

/// Robust 1, R3 through the server: a program nested past 256 levels is reported by the checker as `basic.too_deep` (a worker is not
/// brought down by it, at 257 levels or at 100,000), and one nested to exactly the limit is read.
#[test]
fn a_program_nested_past_the_limit_is_reported_and_the_server_survives() {
    let env = Env::new();
    let d = dev(&env);
    let check = |source: String| d.post(&format!("{}/check", DB), &format!("{{\"kind\":\"basic\",\"source\":\"{}\"}}", source));
    let parens = |n: usize| format!("x = {}1{}\\nprint x\\nend\\n", "(".repeat(n), ")".repeat(n));
    let ifs = |n: usize| format!("{}x = 1\\n{}print x\\nend\\n", "if 1 then\\n".repeat(n), "end\\n".repeat(n));
    let limit = limits::BASIC_DEPTH;
    for (what, build) in [("brackets", &parens as &dyn Fn(usize) -> String), ("blocks", &ifs)] {
        let r = check(build(limit));
        assert_eq!(r.status, 200, "{}: {}", what, r.text().chars().take(300).collect::<String>());
        assert!(!r.text().contains("basic.too_deep"), "{}: {} levels are read", what, limit);
        for n in [limit + 1, 20_000] {
            let r = check(build(n));
            assert_eq!(r.status, 200, "{} {}: {}", what, n, r.text().chars().take(300).collect::<String>());
            assert!(r.text().contains("basic.too_deep") && r.text().contains("256"), "{} {}: {}", what, n, r.text().chars().take(400).collect::<String>());
        }
    }
    assert_eq!(env.client().get("/health").status, 200);
}

#[test]
fn the_catalog_limits_at_and_past_the_boundary() {
    let env = Env::new();
    let d = dev(&env);
    assert_eq!(make_file(&d, "f", "").status, 201);
    let change = |body: String| d.post(&format!("{}/catalog/changes", DB), &body);
    let define = |name: &str, pos: Option<u64>| {
        let pos = pos.map_or(String::new(), |p| format!(",\"pos\":{}", p));
        change(format!("{{\"op\":\"define_field\",\"file\":\"f\",\"name\":\"{}\",\"type\":\"text\"{}}}", name, pos))
    };
    // a field name of 128 bytes, then one of 129
    assert_eq!(define(&"a".repeat(limits::NAME_BYTES), Some(1)).status, 200);
    let r = define(&"b".repeat(limits::NAME_BYTES + 1), Some(2));
    refused(&r, 422, "catalog.invalid");
    assert!(r.text().contains("1 to 128"), "{}", r.text());
    // positions: the last one is accepted, the one after it is not
    assert_eq!(define("zzlast", Some(limits::MAX_FIELD_POSITION as u64)).status, 200);
    let r = define("zzbeyond", Some(limits::MAX_FIELD_POSITION as u64 + 1));
    refused(&r, 422, "catalog.invalid");
    assert!(r.text().to_lowercase().contains("pos is 1 to 9999"), "{}", r.text());
    // an expression of 4,096 bytes is not refused for its length; one of 4,097 is
    let expr = |n: usize| format!("1{}", " ".repeat(n - 1));
    let computed = |name: &str, n: usize| change(format!("{{\"op\":\"define_field\",\"file\":\"f\",\"name\":\"{}\",\"type\":\"number\",\"computed\":{{\"expr\":\"{}\"}}}}", name, expr(n)));
    let at = computed("c_at", limits::EXPRESSION_BYTES);
    assert!(at.status == 200 || !at.text().contains("at most 4096 bytes"), "{}", at.text());
    let past = computed("c_past", limits::EXPRESSION_BYTES + 1);
    refused(&past, 422, "catalog.invalid");
    assert!(past.text().contains("at most 4096 bytes"), "{}", past.text());
}

#[test]
fn the_endpoint_the_command_and_the_registry_are_one() {
    let env = Env::new();
    // any signed-in person (here a user with no right to anything) reads it, and nobody else
    let mut c = env.client();
    c.sign_in_fully("nobody");
    let r = c.get("/api/v1/system/limits");
    assert_eq!(r.status, 200, "{}", r.text());
    // the registry's rows, whole: `items` (one page holds them all; `next` is null)
    let j = r.json();
    assert_eq!(j.get("next"), Some(&text::json::Json::Null));
    let items = j.arr("items").unwrap();
    assert_eq!(items.len(), limits::ALL.len());
    // (the rows worked out from the machine carry the value the server has for them now)
    let api = env.server.as_ref().unwrap().api().clone();
    let want = text::json::parse(&limits::json_with(&|s| api.derived_value(s))).unwrap();
    let want: Vec<String> = want.arr("limits").unwrap().iter().map(|x| x.to_text()).collect();
    assert_eq!(items.iter().map(|x| x.to_text()).collect::<Vec<_>>(), want);
    // it pages when asked to
    let p = c.get("/api/v1/system/limits?page_size=10").json();
    assert_eq!(p.arr("items").unwrap().len(), 10);
    assert!(p.str("next").is_some());
    assert_eq!(env.client().get("/api/v1/system/limits").status, 401, "a person who is not signed in is refused");
    // a token reads it too
    assert_eq!(dev(&env).get("/api/v1/system/limits").text(), r.text());
}
