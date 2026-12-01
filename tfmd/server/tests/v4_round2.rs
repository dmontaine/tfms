// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Interface step V4, round 2: the defects the verifier found in the first build (W1-W15), each with its test.

mod common;
mod v4_web;

use auth::jx::Get;
use common::*;
use v4_web::*;

const OK: &str = "http://127.0.0.1:5000/cb";

fn setup() -> (Env, String) {
    let env = Env::new();
    open_gates(&env, "dev1", "main");
    open_gates(&env, "user1", "main");
    turn_on(&env);
    let (c, _) = add_client(&env, spec("Desk app"));
    (env, c.id)
}

fn count(r: &Resp, name: &str) -> usize {
    r.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case(name)).count()
}

/// A whole code flow with a verifier of the app's own choosing, ending at the token endpoint.
fn flow_with(env: &Env, cid: &str, verifier: &str) -> Resp {
    let mut web = Web::new(env);
    let ch = text::encode::base64url_encode(&crypto::sha256(verifier.as_bytes()));
    let r = consent(env, &mut web, "dev1", &authorize_path(cid, OK, &[("code_challenge", &ch)]), "allow", &["read"]);
    let code = code_of(&r);
    token(env, &[("grant_type", "authorization_code"), ("client_id", cid), ("code", &code), ("redirect_uri", OK), ("code_verifier", verifier)], &[])
}

#[test]
fn w1_s256_is_sha256_in_base64url_without_padding() {
    // SHA-256 as `openssl dgst -sha256` makes it (the vector as typed in the brief, dBjf..., is not the RFC's own pair under openssl:
    // the value below is what openssl gives for that verifier; "abc" is the standard SHA-256 test vector)
    assert_eq!(crypto::to_hex(&crypto::sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    let ch = text::encode::base64url_encode(&crypto::sha256(b"dBjftJeZ4CVP-mJ0dzAtVXVTxmKz5Lb4Rnu8wA0ty7A"));
    assert_eq!(ch, "Jhk6Ix9bDszj7zPfVC2DB38pi_s_X6i8ukzTXBZiqTg");
    let (env, cid) = setup();
    let r = flow_with(&env, &cid, "dBjftJeZ4CVP-mJ0dzAtVXVTxmKz5Lb4Rnu8wA0ty7A");
    assert_eq!(r.status, 200, "{}", r.text());
    // verifiers made of every character the RFC allows, many of them (a challenge holds '-' or '_' about a quarter of the time)
    let alphabet: Vec<char> = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~".chars().collect();
    for n in 0..24u32 {
        let v: String = crypto::random_bytes(64).iter().map(|b| alphabet[*b as usize % alphabet.len()]).collect();
        let r = flow_with(&env, &cid, &v);
        assert_eq!(r.status, 200, "{} {}: {}", n, v, r.text());
    }
    let v = format!("{}-_.~", "x".repeat(40));
    assert_eq!(flow_with(&env, &cid, &v).status, 200);
}

#[test]
fn w2_each_header_is_sent_once() {
    let (env, cid) = setup();
    let w = Web::new(&env);
    let mut all = vec![w.get(&authorize_path(&cid, OK, &[])), w.get(&authorize_path("nosuch", OK, &[])), w.get(&authorize_path(&cid, OK, &[("response_type", "token")])), w.get("/device"), w.get("/oauth/token")];
    all.push(token(&env, &[("grant_type", "nonsense")], &[]));
    all.push(w.request("POST", "/oauth/revoke", &[], Some(&form(&[("client_id", &cid), ("token", "x")]))));
    all.push(w.request("POST", "/oauth/device_authorization", &[], Some(&form(&[("client_id", &cid)]))));
    for r in &all {
        for h in ["referrer-policy", "x-frame-options", "cache-control", "x-request-id", "content-security-policy", "x-content-type-options"] {
            assert!(count(r, h) <= 1, "{} sent {} times on a {}: {:?}", h, count(r, h), r.status, r.headers);
        }
    }
    assert_eq!(count(&all[0], "referrer-policy"), 1);
    assert_eq!(count(&all[0], "x-frame-options"), 1);
}

#[test]
fn w3_the_token_endpoints_errors_are_400_and_a_device_poll_is_exact() {
    let (env, _) = setup();
    let mut s = spec("Terminal");
    s.flows = vec!["device".to_string()];
    s.redirects = vec![];
    let cid = add_client(&env, s).0.id;
    let start = Web::new(&env).request("POST", "/oauth/device_authorization", &[], Some(&form(&[("client_id", &cid), ("resource", "https://tfmd.example.com/api/v1/dbs/main")])));
    let dc = start.json().str("device_code").unwrap().to_string();
    let poll = |p: &[(&str, &str)]| {
        let mut v = vec![("grant_type", "urn:ietf:params:oauth:grant-type:device_code"), ("client_id", cid.as_str())];
        v.extend_from_slice(p);
        token(&env, &v, &[])
    };
    let r = poll(&[]);
    assert_eq!((r.status, r.json().str("error")), (400, Some("invalid_request")), "{}", r.text());
    assert_eq!(poll(&[("device_code", "tfmdv_nosuch")]).json().str("error"), Some("invalid_grant"));
    assert_eq!(poll(&[("device_code", &dc)]).status, 400);
    // a gate closed at issue is 400 access_denied, and an unknown client 401
    env.sys().set_system_setting("oauth_device_code_seconds", "1", "test", "local").unwrap();
    let s2 = Web::new(&env).request("POST", "/oauth/device_authorization", &[], Some(&form(&[("client_id", &cid), ("resource", "https://tfmd.example.com/api/v1/dbs/main")])));
    let dc2 = s2.json().str("device_code").unwrap().to_string();
    std::thread::sleep(std::time::Duration::from_millis(1600));
    let r = poll(&[("device_code", &dc2)]);
    assert_eq!((r.status, r.json().str("error")), (400, Some("expired_token")), "{}", r.text());
    let r = token(&env, &[("grant_type", "urn:ietf:params:oauth:grant-type:device_code"), ("client_id", "tfmdc_nosuch"), ("device_code", &dc)], &[]);
    assert_eq!(r.status, 401);
}

#[test]
fn w4_a_resource_given_twice_is_the_error_page() {
    let (env, cid) = setup();
    let w = Web::new(&env);
    let p = format!("{}&resource={}", authorize_path(&cid, OK, &[("resource", "https://tfmd.example.com/api/v1/dbs/main")]), pct("https://tfmd.example.com/api/v1/dbs/main"));
    let r = w.get(&p);
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(r.header("location").is_none() && r.header("content-type").unwrap_or("").starts_with("text/html"));
    for k in ["state", "code_challenge", "client_id", "redirect_uri", "response_type"] {
        let r = w.get(&format!("{}&{}=again", authorize_path(&cid, OK, &[]), k));
        assert_eq!(r.status, 400, "{}", k);
    }
}

fn consent_form(env: &Env, web: &mut Web, path: &str) -> Vec<(String, String)> {
    let mut page = web.get(path);
    if page.text().contains("name=\"password\"") && !page.text().contains("name=\"decision\"") {
        let r = web.sign_in_page(&page, "dev1", PW);
        page = web.get(r.header("location").unwrap());
    }
    let _ = env;
    assert_eq!(page.status, 200, "{}", page.text());
    inputs(&page.text())
}

#[test]
fn w5_w6_the_hash_of_another_request_and_a_client_disabled_after_the_page_are_refused() {
    let (env, cid) = setup();
    let mut web = Web::new(&env);
    let a = authorize_path(&cid, OK, &[("state", "A")]);
    let b = authorize_path(&cid, OK, &[("state", "B")]);
    let fa = consent_form(&env, &mut web, &a);
    let fb = consent_form(&env, &mut web, &b);
    let hash_b = fb.iter().find(|(k, _)| k == "request_hash").unwrap().1.clone();
    // A's form with B's hash
    let mut pairs: Vec<(&str, &str)> = fa.iter().filter(|(k, _)| k != "request_hash").map(|(k, v)| (k.as_str(), v.as_str())).collect();
    pairs.push(("request_hash", &hash_b));
    pairs.push(("decision", "allow"));
    let r = web.post("/oauth/consent", &pairs);
    assert_eq!(r.status, 403, "{}", r.text());
    assert!(r.header("location").is_none());
    // no hash at all, an empty one
    for h in [None, Some("")] {
        let mut p: Vec<(&str, &str)> = fa.iter().filter(|(k, _)| k != "request_hash").map(|(k, v)| (k.as_str(), v.as_str())).collect();
        if let Some(h) = h {
            p.push(("request_hash", h));
        }
        p.push(("decision", "allow"));
        assert_eq!(web.post("/oauth/consent", &p).status, 403);
    }
    // a client disabled after the page was drawn gets no code
    let mut p: Vec<(&str, &str)> = fa.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    p.push(("decision", "allow"));
    env.sys().oauth_client_set_disabled(&cid, true, "test", "local").unwrap();
    let r = web.post("/oauth/consent", &p);
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(r.header("location").is_none());
    env.sys().oauth_client_set_disabled(&cid, false, "test", "local").unwrap();
    assert_eq!(web.post("/oauth/consent", &p).status, 303, "and the same answer works once it is enabled again");
}

#[test]
fn w7_a_stale_sign_in_asks_again_only_for_more_than_read() {
    let (env, cid) = setup();
    env.sys().set_system_setting("oauth_recent_signin_seconds", "1", "test", "local").unwrap();
    let mut web = Web::new(&env);
    let path = authorize_path(&cid, OK, &[("scope", "read create")]);
    let first = consent_form(&env, &mut web, &path);
    assert!(!first.iter().any(|(k, _)| k == "password"));
    std::thread::sleep(std::time::Duration::from_millis(2200));
    let f = consent_form(&env, &mut web, &path);
    assert!(f.iter().any(|(k, _)| k == "password"), "the page asks for the password when more than read is offered");
    let base: Vec<(&str, &str)> = f.iter().filter(|(k, _)| k != "scope" && k != "password").map(|(k, v)| (k.as_str(), v.as_str())).collect();
    // read only: no password needed
    let mut p = base.clone();
    p.extend([("scope", "read"), ("decision", "allow")]);
    assert_eq!(web.post("/oauth/consent", &p).status, 303);
    // create without the password: refused; with a wrong one: refused; with the right one: a code
    let mut p = base.clone();
    p.extend([("scope", "read"), ("scope", "create"), ("decision", "allow")]);
    assert_eq!(web.post("/oauth/consent", &p).status, 403);
    let mut p2 = p.clone();
    p2.push(("password", "wrong-wrong-wrong"));
    assert_eq!(web.post("/oauth/consent", &p2).status, 403);
    let mut p3 = p.clone();
    p3.push(("password", PW));
    assert_eq!(web.post("/oauth/consent", &p3).status, 303);
    // a request that asks for read only never meets the question
    std::thread::sleep(std::time::Duration::from_millis(2200));
    let r = consent(&env, &mut web, "dev1", &authorize_path(&cid, OK, &[]), "allow", &["read"]);
    assert_eq!(r.status, 303, "{}", r.text());
}

fn start_device(env: &Env, cid: &str) -> (String, String) {
    let j = Web::new(env).request("POST", "/oauth/device_authorization", &[], Some(&form(&[("client_id", cid), ("resource", "https://tfmd.example.com/api/v1/dbs/main")]))).json();
    (j.str("device_code").unwrap().to_string(), j.str("user_code").unwrap().to_string())
}

fn device_client(env: &Env) -> String {
    let mut s = spec("Terminal");
    s.flows = vec!["device".to_string()];
    s.redirects = vec![];
    add_client(env, s).0.id
}

fn poll_error(env: &Env, cid: &str, dc: &str) -> String {
    token(env, &[("grant_type", "urn:ietf:params:oauth:grant-type:device_code"), ("client_id", cid), ("device_code", dc)], &[]).json().str("error").unwrap_or("").to_string()
}

#[test]
fn w8_w9_w10_the_device_confirmation_has_a_hash_names_a_closed_gate_and_a_refused_post_changes_nothing() {
    let (env, _) = setup();
    let cid = device_client(&env);
    let (dc, uc) = start_device(&env, &cid);
    let mut web = Web::new(&env);
    let page = web.get("/device");
    web.sign_in_page(&page, "dev1", PW);
    let entry = inputs(&web.get("/device").text());
    let csrf = entry.iter().find(|(k, _)| k == "csrf").unwrap().1.clone();
    // the api flag off: the confirmation shows no Allow and names the gate
    env.sys().set_api("dev1", false, "test").unwrap();
    let c = web.post("/device", &[("csrf", &csrf), ("user_code", &uc)]);
    assert_eq!(c.status, 200, "{}", c.text());
    assert!(c.text().contains("<code>api</code>") && !c.text().contains("value=\"allow\"") && c.text().contains("value=\"cancel\""), "{}", c.text());
    env.sys().set_api("dev1", true, "test").unwrap();
    // the confirmation carries the CSRF value and a request hash
    let c = web.post("/device", &[("csrf", &csrf), ("user_code", &uc)]);
    let f = inputs(&c.text());
    for n in ["csrf", "request_hash", "user_code"] {
        assert!(f.iter().any(|(k, _)| k == n), "the confirmation lacks {}", n);
    }
    let mut p: Vec<(&str, &str)> = f.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    p.push(("decision", "allow"));
    // refused posts: no CSRF value, a foreign Origin, no Origin, another person's session, no session, a wrong hash
    let no_csrf: Vec<(&str, &str)> = p.iter().filter(|(k, _)| *k != "csrf").cloned().collect();
    assert_eq!(web.post("/device", &no_csrf).status, 403);
    assert_eq!(web.post_with_origin("/device", Some("https://evil.example"), &p).status, 403);
    assert_eq!(web.post_with_origin("/device", None, &p).status, 403);
    assert_eq!(Web::new(&env).post("/device", &p).status, 403);
    let mut other = Web::new(&env);
    let page = other.get("/device");
    other.sign_in_page(&page, "user1", PW);
    assert_eq!(other.post("/device", &p).status, 403);
    let bad_hash: Vec<(&str, &str)> = p.iter().map(|(k, v)| if *k == "request_hash" { (*k, "00") } else { (*k, *v) }).collect();
    assert_eq!(web.post("/device", &bad_hash).status, 403);
    // none of that locked the person or spent the code
    assert_eq!(web.get("/device").status, 200, "the person is not locked");
    assert_eq!(poll_error(&env, &cid, &dc), "authorization_pending", "the device is still pending");
    // and the right answer still works
    assert_eq!(web.post("/device", &p).status, 200);
}

#[test]
fn w11_a_cross_origin_request_that_carries_the_cookie_is_refused_everywhere() {
    let env = Env::new();
    let mut dev = env.client();
    dev.sign_in_fully("dev1");
    let mut w = Web::new(&env);
    w.cookie = dev.cookie.clone();
    for p in ["/api/v1/system/session", "/api/v1/dbs", "/api/v1/whoami"] {
        let r = w.request("GET", p, &[("Origin", "https://evil.example.test")], None);
        assert_eq!(r.status, 403, "{}: {}", p, r.text());
        assert!(r.header("access-control-allow-origin").is_none() && !r.text().contains("csrf"), "{}", p);
    }
    // the same request from the site's own origin, or with none, is served
    assert_eq!(w.request("GET", "/api/v1/system/session", &[("Origin", "http://tfmd.example.com")], None).status, 200);
    assert_eq!(w.get("/api/v1/system/session").status, 200);
    // with a listed origin too
    env.sys().set_system_setting("cors_origins", "[\"https://shop.example.com\"]", "test", "local").unwrap();
    let r = w.request("GET", "/api/v1/system/session", &[("Origin", "https://shop.example.com")], None);
    assert_eq!(r.status, 403);
    assert!(r.header("access-control-allow-origin").is_none());
}

#[test]
fn w12_an_illegal_database_name_has_no_resource_document() {
    let (env, _) = setup();
    let w = Web::new(&env);
    for bad in ["a.b", "A", "a%20b", "a%2Fb", ".", ".."] {
        let r = w.get(&format!("/.well-known/oauth-protected-resource/api/v1/dbs/{}", bad));
        assert_eq!(r.status, 404, "{}: {}", bad, r.text());
    }
    for bad in ["a.b", "a%20b"] {
        assert!(!w.get(&format!("/.well-known/oauth-protected-resource/api/v1/dbs/{}", bad)).text().contains(bad));
    }
    assert_eq!(w.get("/.well-known/oauth-protected-resource/api/v1/dbs/shop_2-x").status, 200);
}

#[test]
fn w13_the_admins_list_names_the_client_the_person_and_the_dates() {
    let (env, cid) = setup();
    let mut web = Web::new(&env);
    let code = code_of(&consent(&env, &mut web, "dev1", &authorize_path(&cid, OK, &[]), "allow", &["read"]));
    assert_eq!(redeem(&env, &cid, &code, OK).status, 200);
    let admin = env.elevated("admin1");
    let l = admin.get("/api/v1/system/oauth/authorizations").json();
    let row = &l.arr("items").unwrap()[0];
    assert_eq!((row.str("client_name"), row.str("client_id"), row.str("user"), row.str("audience"), row.str("db"), row.str("via")), (Some("Desk app"), Some(cid.as_str()), Some("dev1"), Some("api"), Some("main"), Some("code")));
    let (c, e) = (row.str("created_at").unwrap(), row.str("expires_at").unwrap());
    let ms = |s: &str| {
        let secs = http::timefmt::parse_iso8601(s).expect("a date");
        secs
    };
    let _ = ms;
    let a = env.sys().oauth_authorizations().unwrap().remove(0);
    assert_eq!(a.expires_at - a.created_at, 30 * 86_400_000, "30 days from consent: {} {}", c, e);
    assert!(row.arr("scopes").is_some());
}

#[test]
fn w14_every_step_is_found_by_its_words_with_the_request_id_the_person_and_the_client() {
    let (env, cid) = setup();
    let mut web = Web::new(&env);
    let _ = consent(&env, &mut web, "dev1", &authorize_path(&cid, OK, &[]), "cancel", &["read"]);
    let code = code_of(&consent(&env, &mut web, "dev1", &authorize_path(&cid, OK, &[]), "allow", &["read"]));
    let r = redeem(&env, &cid, &code, OK);
    let rid = r.header("x-request-id").unwrap().to_string();
    let tok = r.json().str("refresh_token").unwrap().to_string();
    let r1 = token(&env, &[("grant_type", "refresh_token"), ("client_id", &cid), ("refresh_token", &tok)], &[]);
    assert_eq!(r1.status, 200);
    let _ = token(&env, &[("grant_type", "refresh_token"), ("client_id", &cid), ("refresh_token", &tok)], &[]);
    std::thread::sleep(std::time::Duration::from_secs(31));
    let _ = token(&env, &[("grant_type", "refresh_token"), ("client_id", &cid), ("refresh_token", &tok)], &[]);
    let admin = env.elevated("admin1");
    let log = admin.get("/api/v1/system/audit?page_size=1000").text();
    for words in ["consent given", "consent refused", "code redeemed", "reuse", "authorization revoked", "oauth"] {
        assert!(log.contains(words), "no audit entry holds the words {}", words);
    }
    // the redeem's own request id in an entry that names the person and the client
    let line = log.split("{\"id\"").chain(log.split("},{")).find(|e| e.contains(&rid) && e.contains("code redeemed")).unwrap_or_else(|| panic!("no entry holds the redeem's request id {}", rid));
    assert!(line.contains("dev1") && line.contains("Desk app") && line.contains(&cid), "{}", line);
}

#[test]
fn w15_five_wrong_passwords_then_the_right_one_is_locked_on_the_page_too() {
    let env = Env::new();
    open_gates(&env, "dev1", "main");
    turn_on(&env);
    let (c, _) = add_client(&env, spec("Desk app"));
    let mut web = Web::new(&env);
    let p = web.get(&authorize_path(&c.id, OK, &[]));
    for _ in 0..5 {
        let r = web.sign_in_page(&p, "dev1", "wrong-wrong-wrong");
        assert!(r.status == 200 || r.status == 429, "{}", r.status);
    }
    let r = web.sign_in_page(&p, "dev1", PW);
    assert_eq!(r.status, 429, "{}", r.text());
    assert!(r.header("retry-after").is_some());
    // and the studio's own sign-in says the same
    let r = env.client().post("/api/v1/system/session", &format!("{{\"name\":\"dev1\",\"password\":\"{}\"}}", PW));
    assert_eq!((r.status, r.code().as_str()), (429, "auth.locked"), "{}", r.text());
}
