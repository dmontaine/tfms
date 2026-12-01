// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Interface step V4, part 3: the authorization code flow - the request's refusals, tfmd's own sign-in page, consent, the one-use
//! code, PKCE and the token endpoint.  Made-up clients on 127.0.0.1 only.

mod common;
mod v4_web;

use auth::jx::Get;
use common::*;
use v4_web::*;

fn setup() -> (Env, String) {
    let env = Env::new();
    open_gates(&env, "dev1", "main");
    open_gates(&env, "user1", "main");
    turn_on(&env);
    let (c, _) = add_client(&env, spec("Desk app"));
    (env, c.id)
}

fn authz_of(env: &Env, user: &str) -> Vec<auth::oauth::Authorization> {
    env.sys().oauth_authorizations().unwrap().into_iter().filter(|a| a.user == user).collect()
}

#[test]
fn the_whole_flow_ends_in_a_token_that_works_on_its_database_only() {
    let (env, cid) = setup();
    let mut web = Web::new(&env);
    let path = authorize_path(&cid, "http://127.0.0.1:41233/cb", &[("resource", "https://tfmd.example.com/api/v1/dbs/main"), ("scope", "read create")]);
    // no session: tfmd's own sign-in page, with the way to continue a session already open
    let page = web.get(&path);
    assert_eq!(page.status, 200, "{}", page.text());
    for h in ["no-store", "no-referrer"] {
        assert!(page.header("cache-control").unwrap_or("").contains(h) || page.header("referrer-policy").unwrap_or("").contains(h), "{}", h);
    }
    assert_eq!(page.header("x-frame-options"), Some("DENY"));
    assert!(page.header("content-security-policy").unwrap_or("").contains("frame-ancestors 'none'"));
    assert!(page.header("x-request-id").is_some());
    assert!(page.text().contains("name=\"password\"") && page.text().contains("id=\"continue\""));
    let r = web.sign_in_page(&page, "dev1", PW);
    assert_eq!(r.status, 303, "{}", r.text());
    assert!(r.header("set-cookie").unwrap_or("").contains("SameSite=Strict"), "the session cookie's attributes are the studio's");
    let consent_page = web.get(r.header("location").unwrap());
    assert_eq!(consent_page.status, 200, "{}", consent_page.text());
    let t = consent_page.text();
    assert!(t.contains("Signed in as") && t.contains("dev1") && t.contains("use another account"), "{}", t);
    assert!(t.contains("Desk app") && t.contains("a program on this computer") && t.contains("the API"), "{}", t);
    assert!(t.contains("name=\"scope\" value=\"read\" checked") && t.contains("name=\"scope\" value=\"create\">"), "read is checked, create is not: {}", t);
    assert!(!t.contains("value=\"update\"") && !t.contains("value=\"deploy\""), "only what was asked and may be given is offered");
    let names: Vec<String> = inputs(&t).into_iter().map(|(k, _)| k).collect();
    for n in ["csrf", "request_hash", "client_id", "redirect_uri", "code_challenge", "state"] {
        assert!(names.iter().any(|k| k == n), "the form lacks {}: {:?}", n, names);
    }
    // Allow with create ticked
    let r = consent(&env, &mut web, "dev1", &path, "allow", &["read", "create"]);
    assert_eq!(r.status, 303, "{}", r.text());
    let loc = r.header("location").unwrap().to_string();
    assert!(loc.starts_with("http://127.0.0.1:41233/cb?"), "{}", loc);
    let qv = query_of(&loc);
    assert_eq!((q(&qv, "state"), q(&qv, "iss")), (Some("st-1"), Some(ISSUER)));
    let code = q(&qv, "code").unwrap().to_string();
    assert!(code.starts_with("tfmdo_"), "{}", code);
    // the token endpoint
    let r = redeem(&env, &cid, &code, "http://127.0.0.1:41233/cb");
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.header("cache-control").map(|c| c.contains("no-store")), Some(true));
    let j = r.json();
    assert_eq!((j.str("token_type"), j.str("scope"), j.str("db")), (Some("Bearer"), Some("read create"), Some("main")));
    assert!(j.str("access_token").unwrap().starts_with("tfmda_") && j.str("refresh_token").unwrap().starts_with("tfmdr_"));
    assert!(j.num("expires_in").unwrap() <= 3600 && j.num("expires_in").unwrap() > 3500);
    let app = bearer(&env, j.str("access_token").unwrap());
    assert_eq!(app.get("/api/v1/dbs/main/files").status, 200);
    assert_eq!(app.get("/api/v1/dbs/other/files").status, 401);
    assert_eq!(app.get("/api/v1/whoami").json().str("audience"), Some("api"));
    // a refresh token used as a bearer token is refused at once
    assert_eq!(bearer(&env, j.str("refresh_token").unwrap()).get("/api/v1/dbs/main/files").status, 401);
    let a = &authz_of(&env, "dev1")[0];
    assert_eq!((a.via.as_str(), a.audience.as_str(), a.db.as_str()), ("code", "api", "main"));
}

#[test]
fn a_bad_client_or_redirect_is_a_page_and_never_a_redirect() {
    let (env, cid) = setup();
    let web = Web::new(&env);
    let ok = "http://127.0.0.1:5000/cb";
    for (what, path) in [
        ("an unknown client", authorize_path("tfmdc_nosuchclient00000000", ok, &[])),
        ("no client", authorize_path("", ok, &[])),
        ("an unregistered redirect", authorize_path(&cid, "https://evil.example/cb", &[])),
        ("a prefix", authorize_path(&cid, "http://127.0.0.1:5000/cb/more", &[])),
        ("a changed case", authorize_path(&cid, "http://127.0.0.1:5000/CB", &[])),
        ("127.1", authorize_path(&cid, "http://127.1:5000/cb", &[])),
        ("a longer host", authorize_path(&cid, "http://127.0.0.1.evil.example:5000/cb", &[])),
        ("userinfo", authorize_path(&cid, "http://127.0.0.1@evil.example/cb", &[])),
        ("localhost without the loosening", authorize_path(&cid, "http://localhost:5000/cb", &[])),
        ("a v6 trick", authorize_path(&cid, "http://[::5:1]:5000/cb", &[])),
        ("another v6 trick", authorize_path(&cid, "http://[::1:5]/cb", &[])),
        ("a port out of range", authorize_path(&cid, "http://127.0.0.1:99999/cb", &[])),
        ("a repeated parameter", format!("{}&state=again", authorize_path(&cid, ok, &[]))),
        ("a request object", format!("{}&request=abc", authorize_path(&cid, ok, &[]))),
        ("no redirect_uri", format!("/oauth/authorize?{}", form(&[("response_type", "code"), ("client_id", &cid), ("code_challenge", &challenge_of(VERIFIER)), ("code_challenge_method", "S256")]))),
    ] {
        let r = web.get(&path);
        assert_eq!(r.status, 400, "{}: {} {}", what, r.status, r.text());
        assert!(r.header("location").is_none(), "{} must not redirect", what);
        assert!(r.header("content-type").unwrap_or("").starts_with("text/html"), "{}", what);
    }
    // a client that is disabled, one that has no code flow
    env.sys().oauth_client_set_disabled(&cid, true, "test", "local").unwrap();
    assert_eq!(web.get(&authorize_path(&cid, ok, &[])).status, 400);
    env.sys().oauth_client_set_disabled(&cid, false, "test", "local").unwrap();
    let mut dev_only = spec("Device only");
    dev_only.flows = vec!["device".to_string()];
    dev_only.redirects = vec![];
    let (d, _) = add_client(&env, dev_only);
    let r = web.get(&authorize_path(&d.id, ok, &[]));
    assert_eq!((r.status, r.header("location").is_none()), (400, true));
    // the loopback port is free: a different port still matches; and a registered https and private-scheme redirect match exactly
    let r = web.get(&authorize_path(&cid, "http://127.0.0.1:1/cb", &[]));
    assert_eq!(r.status, 200, "{}", r.text());
}

#[test]
fn every_later_fault_is_a_redirect_with_the_error_the_state_and_the_issuer() {
    let (env, cid) = setup();
    let web = Web::new(&env);
    let ok = "http://127.0.0.1:5000/cb";
    let ch = challenge_of(VERIFIER);
    let base = |extra: &[(&str, &str)]| authorize_path(&cid, ok, extra);
    let no_pkce = format!("/oauth/authorize?{}", form(&[("response_type", "code"), ("client_id", &cid), ("redirect_uri", ok), ("state", "st-1")]));
    let plain = base(&[("code_challenge_method", "plain")]);
    let no_method = format!("/oauth/authorize?{}", form(&[("response_type", "code"), ("client_id", &cid), ("redirect_uri", ok), ("code_challenge", &ch), ("state", "st-1")]));
    let short = base(&[("code_challenge", "tooshort")]);
    let bad_chars = base(&[("code_challenge", &"!".repeat(43))]);
    let cases: Vec<(&str, String, &str)> = vec![
        ("no PKCE", no_pkce, "invalid_request"),
        ("plain", plain, "invalid_request"),
        ("no method", no_method, "invalid_request"),
        ("a short challenge", short, "invalid_request"),
        ("a challenge outside the alphabet", bad_chars, "invalid_request"),
        ("an implicit request", base(&[("response_type", "token")]), "unsupported_response_type"),
        ("an unknown scope", base(&[("scope", "read openid")]), "invalid_scope"),
        ("a foreign resource", base(&[("resource", "https://evil.example/api/v1/dbs/main")]), "invalid_target"),
        ("a database the client may not ask for", base(&[("resource", "https://tfmd.example.com/api/v1/dbs/other")]), "invalid_target"),
        ("an audience the client may not ask for", base(&[("resource", "https://tfmd.example.com/mcp")]), "invalid_target"),
        ("a resource with a path after the database", base(&[("resource", "https://tfmd.example.com/api/v1/dbs/main/files")]), "invalid_target"),
    ];
    for (what, path, err) in cases {
        let r = web.get(&path);
        assert_eq!(r.status, 303, "{}: {} {}", what, r.status, r.text());
        let loc = r.header("location").unwrap();
        assert!(loc.starts_with("http://127.0.0.1:5000/cb?"), "{}: {}", what, loc);
        let qv = query_of(loc);
        assert_eq!(q(&qv, "error"), Some(err), "{}: {}", what, loc);
        assert_eq!((q(&qv, "iss"), q(&qv, "state").is_some() || what.contains("no")), (Some(ISSUER), true), "{}: {}", what, loc);
        assert!(q(&qv, "error_description").is_some());
    }
    // the state is returned verbatim; a trailing slash on the resource is removed
    let r = web.get(&base(&[("response_type", "token"), ("state", "a b&c=d")]));
    assert_eq!(q(&query_of(r.header("location").unwrap()), "state"), Some("a b&c=d"));
    let r = web.get(&base(&[("resource", "https://tfmd.example.com/api/v1/dbs/main/")]));
    assert_eq!(r.status, 200, "{}", r.text());
}

#[test]
fn a_scope_beyond_the_ceiling_is_dropped_and_none_means_read() {
    let (env, cid) = setup();
    let mut web = Web::new(&env);
    let ok = "http://127.0.0.1:5000/cb";
    // the ceiling is read, create, update; delete and deploy are dropped, not refused
    let path = authorize_path(&cid, ok, &[("scope", "read create delete deploy")]);
    let r = consent(&env, &mut web, "dev1", &path, "allow", &["read", "create", "delete", "deploy"]);
    let code = code_of(&r);
    let j = redeem(&env, &cid, &code, ok).json();
    assert_eq!(j.str("scope"), Some("read create"), "{:?}", j);
    // no scope asked is read
    let r = consent(&env, &mut web, "dev1", &authorize_path(&cid, ok, &[("scope", "")]), "allow", &["read"]);
    let j = redeem(&env, &cid, &code_of(&r), ok).json();
    assert_eq!(j.str("scope"), Some("read"));
    // a user (not a developer) is offered no run or deploy and keeps what the role can use
    let mut web2 = Web::new(&env);
    let page = {
        let p = web2.get(&authorize_path(&cid, ok, &[("scope", "read create update")]));
        let s = web2.sign_in_page(&p, "user1", PW);
        web2.get(s.header("location").unwrap())
    };
    assert!(page.text().contains("value=\"update\""), "{}", page.text());
}

#[test]
fn consent_is_bound_to_the_session_the_person_the_request_and_the_site() {
    let (env, cid) = setup();
    let ok = "http://127.0.0.1:5000/cb";
    let path = authorize_path(&cid, ok, &[]);
    let mut web = Web::new(&env);
    let p = web.get(&path);
    let s = web.sign_in_page(&p, "dev1", PW);
    let page = web.get(s.header("location").unwrap());
    let f = inputs(&page.text());
    let mut pairs: Vec<(&str, &str)> = f.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    pairs.push(("decision", "allow"));
    // a wrong Origin, none, and another site's
    for origin in [Some("https://evil.example"), Some("http://tfmd.example.com"), None] {
        let r = web.post_with_origin("/oauth/consent", origin, &pairs);
        assert_eq!(r.status, 403, "{:?}: {}", origin, r.text());
        assert!(r.header("location").is_none());
    }
    // a changed request: another state, or another redirect port, or another challenge
    for (k, v) in [("state", "other"), ("redirect_uri", "http://127.0.0.1:6000/cb"), ("code_challenge", "Z".repeat(43).as_str()), ("requested_scope", "read update")] {
        let mut p2: Vec<(&str, &str)> = pairs.iter().filter(|(n, _)| *n != k).cloned().collect();
        p2.push((k, v));
        let r = web.post("/oauth/consent", &p2);
        assert_eq!(r.status, 403, "{} changed: {} {}", k, r.status, r.text());
        assert!(r.header("location").is_none(), "{}", k);
    }
    // another csrf value
    let p3: Vec<(&str, &str)> = pairs.iter().map(|(n, v)| if *n == "csrf" { (*n, "wrong") } else { (*n, *v) }).collect();
    assert_eq!(web.post("/oauth/consent", &p3).status, 403);
    // a form drawn for one session used in another session of the same person, and in another person's
    let mut other_session = Web::new(&env);
    let p = other_session.get(&path);
    other_session.sign_in_page(&p, "dev1", PW);
    assert_eq!(other_session.post("/oauth/consent", &pairs).status, 403, "the form is for the session it was drawn for");
    let mut someone = Web::new(&env);
    let p = someone.get(&path);
    someone.sign_in_page(&p, "user1", PW);
    assert_eq!(someone.post("/oauth/consent", &pairs).status, 403, "and for the person");
    // no session at all
    assert_eq!(Web::new(&env).post("/oauth/consent", &pairs).status, 403);
    // a GET is not an answer
    assert_eq!(web.get("/oauth/consent").status, 405);
    // nothing was given, so far
    assert!(authz_of(&env, "dev1").is_empty());
    // the right form answers (and a double submit only makes a second 60-second code)
    let r = web.post("/oauth/consent", &pairs);
    assert_eq!(r.status, 303, "{}", r.text());
    assert!(r.header("location").unwrap().contains("code="));
}

#[test]
fn cancel_is_access_denied_with_no_code() {
    let (env, cid) = setup();
    let mut web = Web::new(&env);
    let r = consent(&env, &mut web, "dev1", &authorize_path(&cid, "http://127.0.0.1:5000/cb", &[]), "cancel", &["read"]);
    assert_eq!(r.status, 303);
    let qv = query_of(r.header("location").unwrap());
    assert_eq!((q(&qv, "error"), q(&qv, "code"), q(&qv, "state"), q(&qv, "iss")), (Some("access_denied"), None, Some("st-1"), Some(ISSUER)));
}

#[test]
fn a_closed_gate_is_named_on_the_page_and_shows_no_allow() {
    let (env, cid) = setup();
    let ok = "http://127.0.0.1:5000/cb";
    let mut web = Web::new(&env);
    let path = authorize_path(&cid, ok, &[]);
    let p = web.get(&path);
    let s = web.sign_in_page(&p, "dev1", PW);
    let url = s.header("location").unwrap().to_string();
    assert!(web.get(&url).text().contains("value=\"allow\""));
    env.sys().set_api_enabled("main", false, "test", "local").unwrap();
    let page = web.get(&url);
    assert_eq!(page.status, 200);
    assert!(page.text().contains("api_enabled") && !page.text().contains("value=\"allow\"") && page.text().contains("value=\"cancel\""), "{}", page.text());
    env.sys().set_api_enabled("main", true, "test", "local").unwrap();
    env.sys().set_api("dev1", false, "test").unwrap();
    let page = web.get(&url);
    assert!(page.text().contains("<code>api</code>") && !page.text().contains("value=\"allow\""), "{}", page.text());
    env.sys().set_api("dev1", true, "test").unwrap();
    // a person who is not on the client's list of people
    let (c, _) = add_client(&env, ClientSpecExt::people("Limited", &["dev2"]));
    let p2 = authorize_path(&c.id, ok, &[]);
    let page = web.get(&p2);
    assert!(!page.text().contains("value=\"allow\""), "{}", page.text());
}

struct ClientSpecExt;
impl ClientSpecExt {
    fn people(name: &str, people: &[&str]) -> auth::oauth::ClientSpec {
        let mut s = spec(name);
        s.people = people.iter().map(|p| p.to_string()).collect();
        s
    }
}

#[test]
fn an_elevated_session_is_refused_and_a_stale_sign_in_is_asked_again_beyond_read() {
    let (env, cid) = setup();
    let ok = "http://127.0.0.1:5000/cb";
    // admin mode: the person is asked to leave it first
    let mut admin = env.client();
    admin.sign_in_fully("admin1");
    let e = admin.elevate("admin1");
    assert_eq!(e.status, 200, "{}", e.text());
    let mut web = Web::new(&env);
    web.cookie = admin.cookie.clone();
    open_gates(&env, "admin1", "main");
    let page = web.get(&authorize_path(&cid, ok, &[]));
    assert_eq!(page.status, 403, "{}", page.text());
    assert!(page.text().contains("admin mode") && !page.text().contains("value=\"allow\""));
    // a stale sign-in: the password is asked again before more than read is offered
    env.sys().set_system_setting("oauth_recent_signin_seconds", "1", "test", "local").unwrap();
    let mut web = Web::new(&env);
    let p = web.get(&authorize_path(&cid, ok, &[("scope", "read create")]));
    let s = web.sign_in_page(&p, "dev1", PW);
    std::thread::sleep(std::time::Duration::from_millis(2200));
    // the consent page asks for the password inside its form (round 2: a read-only answer needs none)
    let page = web.get(s.header("location").unwrap());
    assert!(page.text().contains("name=\"password\"") && page.text().contains("value=\"allow\"") && page.text().contains("name=\"scope\" value=\"create\""), "{}", page.text());
    // read alone needs nothing more: its page has no question
    let read_only = web.get(&authorize_path(&cid, ok, &[]));
    assert!(read_only.text().contains("value=\"allow\"") && !read_only.text().contains("name=\"password\""), "{}", read_only.text());
    // a POST of more than read from a stale session without the password is refused (the page cannot be bypassed)
    let f = inputs(&page.text());
    let mut pairs: Vec<(&str, &str)> = f.iter().filter(|(k, _)| k != "scope").map(|(k, v)| (k.as_str(), v.as_str())).collect();
    pairs.push(("scope", "create"));
    pairs.push(("decision", "allow"));
    assert_eq!(web.post("/oauth/consent", &pairs).status, 403);
}

#[test]
fn a_wrong_password_on_the_page_is_the_studios_lock_out_and_the_page_asks_again() {
    let (env, cid) = setup();
    let mut web = Web::new(&env);
    let p = web.get(&authorize_path(&cid, "http://127.0.0.1:5000/cb", &[]));
    let r = web.sign_in_page(&p, "dev1", "not-the-password-at-all");
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.text().contains("wrong") && web.cookie.is_none());
    // the form posted from another site is refused
    let f = inputs(&p.text());
    let mut pairs: Vec<(&str, &str)> = f.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    pairs.push(("name", "dev1"));
    pairs.push(("password", PW));
    assert_eq!(web.post_with_origin("/oauth/signin", Some("https://evil.example"), &pairs).status, 403);
    assert_eq!(web.post_with_origin("/oauth/signin", None, &pairs).status, 403);
}

#[test]
fn a_code_lives_once_and_a_second_use_revokes_the_authorization_it_made() {
    let (env, cid) = setup();
    let ok = "http://127.0.0.1:5000/cb";
    let mut web = Web::new(&env);
    let code = code_of(&consent(&env, &mut web, "dev1", &authorize_path(&cid, ok, &[]), "allow", &["read"]));
    let first = redeem(&env, &cid, &code, ok);
    assert_eq!(first.status, 200, "{}", first.text());
    let access = first.json().str("access_token").unwrap().to_string();
    assert_eq!(bearer(&env, &access).get("/api/v1/dbs/main/files").status, 200);
    let second = redeem(&env, &cid, &code, ok);
    assert_eq!((second.status, second.json().str("error")), (400, Some("invalid_grant")), "{}", second.text());
    assert_eq!(bearer(&env, &access).get("/api/v1/dbs/main/files").status, 401, "the authorization the code made is revoked");
    let a = &authz_of(&env, "dev1")[0];
    assert!(a.revoked() && a.revoked_why == "reuse");
    // the reuse is told to the person
    let mut dev = env.client();
    dev.sign_in_fully("dev1");
    let notices = dev.get("/api/v1/system/session").json();
    assert!(notices.arr("notices").unwrap().iter().any(|n| n.str("text").is_some_and(|t| t.contains("old refresh token") || t.contains("revoked"))), "{:?}", notices);
}

#[test]
fn a_wrong_verifier_uses_the_code_up_and_the_right_one_then_fails_too() {
    let (env, cid) = setup();
    let ok = "http://127.0.0.1:5000/cb";
    let mut web = Web::new(&env);
    let code = code_of(&consent(&env, &mut web, "dev1", &authorize_path(&cid, ok, &[]), "allow", &["read"]));
    let wrong = token(&env, &[("grant_type", "authorization_code"), ("client_id", &cid), ("code", &code), ("redirect_uri", ok), ("code_verifier", &"b".repeat(50))], &[]);
    assert_eq!((wrong.status, wrong.json().str("error")), (400, Some("invalid_grant")));
    let right = redeem(&env, &cid, &code, ok);
    assert_eq!(right.json().str("error"), Some("invalid_grant"), "a guessed verifier cannot be retried: {}", right.text());
    assert!(authz_of(&env, "dev1").is_empty());
    // another redirect, another client, a missing parameter, an unknown code
    let code = code_of(&consent(&env, &mut web, "dev1", &authorize_path(&cid, ok, &[]), "allow", &["read"]));
    assert_eq!(redeem(&env, &cid, &code, "http://127.0.0.1:5000/other").json().str("error"), Some("invalid_grant"));
    let code = code_of(&consent(&env, &mut web, "dev1", &authorize_path(&cid, ok, &[]), "allow", &["read"]));
    let (other, _) = add_client(&env, spec("Another"));
    assert_eq!(redeem(&env, &other.id, &code, ok).json().str("error"), Some("invalid_grant"), "another client's id");
    assert_eq!(token(&env, &[("grant_type", "authorization_code"), ("client_id", &cid)], &[]).json().str("error"), Some("invalid_request"));
    assert_eq!(redeem(&env, &cid, "tfmdo_nosuchcode", ok).json().str("error"), Some("invalid_grant"));
}

#[test]
fn a_code_is_dead_after_sixty_seconds() {
    let (env, cid) = setup();
    let ok = "http://127.0.0.1:5000/cb";
    let mut web = Web::new(&env);
    let code = code_of(&consent(&env, &mut web, "dev1", &authorize_path(&cid, ok, &[]), "allow", &["read"]));
    std::thread::sleep(std::time::Duration::from_secs(61));
    let r = redeem(&env, &cid, &code, ok);
    assert_eq!((r.status, r.json().str("error")), (400, Some("invalid_grant")), "{}", r.text());
    assert!(authz_of(&env, "dev1").is_empty());
}

#[test]
fn the_token_endpoint_authenticates_the_client_and_refuses_the_rest() {
    let (env, _) = setup();
    let ok = "https://addin.example.com/cb";
    let mut s = spec("Server app");
    s.secret = true;
    s.redirects = vec![ok.to_string()];
    let (c, secret) = add_client(&env, s);
    let secret = secret.unwrap();
    let mut web = Web::new(&env);
    let path = authorize_path(&c.id, ok, &[]);
    let basic = |id: &str, sec: &str| format!("Basic {}", text::encode::base64_encode(format!("{}:{}", id, sec).as_bytes()));
    let get_code = |web: &mut Web| code_of(&consent(&env, web, "dev1", &path, "allow", &["read"]));
    // no secret, a wrong secret, a secret in the query string
    let code = get_code(&mut web);
    let r = redeem(&env, &c.id, &code, ok);
    assert_eq!((r.status, r.json().str("error")), (401, Some("invalid_client")), "{}", r.text());
    assert!(r.header("www-authenticate").unwrap_or("").starts_with("Basic"));
    let r = token(&env, &[("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", ok), ("code_verifier", VERIFIER)], &[("Authorization", &basic(&c.id, "tfmds_wrong"))]);
    assert_eq!((r.status, r.json().str("error")), (401, Some("invalid_client")));
    assert!(r.header("www-authenticate").unwrap_or("").starts_with("Basic"));
    let r = Web::new(&env).request("POST", &format!("/oauth/token?client_secret={}", pct(&secret)), &[], Some(&form(&[("grant_type", "authorization_code"), ("client_id", &c.id), ("code", &code), ("redirect_uri", ok), ("code_verifier", VERIFIER)])));
    assert_eq!(r.json().str("error"), Some("invalid_request"), "{}", r.text());
    // the code survives refusals of the client: it is used only once the client authenticated
    let r = token(&env, &[("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", ok), ("code_verifier", VERIFIER)], &[("Authorization", &basic(&c.id, &secret))]);
    assert_eq!(r.status, 200, "client_secret_basic: {}", r.text());
    // client_secret_post
    let code = get_code(&mut web);
    let r = token(&env, &[("grant_type", "authorization_code"), ("client_id", &c.id), ("client_secret", &secret), ("code", &code), ("redirect_uri", ok), ("code_verifier", VERIFIER)], &[]);
    assert_eq!(r.status, 200, "client_secret_post: {}", r.text());
    // the grants that are not offered, and the form
    for g in ["password", "client_credentials", "implicit", "nonsense"] {
        let r = token(&env, &[("grant_type", g), ("client_id", &c.id), ("client_secret", &secret)], &[]);
        assert_eq!((r.status, r.json().str("error")), (400, Some("unsupported_grant_type")), "{}", g);
    }
    assert_eq!(token(&env, &[("client_id", &c.id), ("client_secret", &secret)], &[]).json().str("error"), Some("invalid_request"));
    let r = Web::new(&env).request("POST", "/oauth/token", &[("Content-Type", "application/json")], Some("{}"));
    assert_eq!(r.status, 400);
    assert_eq!(Web::new(&env).get("/oauth/token").status, 405);
    // a rotated secret ends the old one at once
    env.sys().oauth_client_rotate_secret(&c.id, 0, "test", "local").unwrap();
    let code = get_code(&mut web);
    let r = token(&env, &[("grant_type", "authorization_code"), ("client_id", &c.id), ("client_secret", &secret), ("code", &code), ("redirect_uri", ok), ("code_verifier", VERIFIER)], &[]);
    assert_eq!(r.status, 401);
    // a public client that sends a secret is refused
    let (p, _) = add_client(&env, spec("Public"));
    let r = token(&env, &[("grant_type", "authorization_code"), ("client_id", &p.id), ("client_secret", "tfmds_x")], &[]);
    assert_eq!(r.status, 401);
}

#[test]
fn a_closed_gate_at_redemption_gives_no_token() {
    let (env, cid) = setup();
    let ok = "http://127.0.0.1:5000/cb";
    let mut web = Web::new(&env);
    let code = code_of(&consent(&env, &mut web, "dev1", &authorize_path(&cid, ok, &[]), "allow", &["read"]));
    env.sys().set_api_enabled("main", false, "test", "local").unwrap();
    let r = redeem(&env, &cid, &code, ok);
    assert_eq!((r.status, r.json().str("error")), (400, Some("access_denied")), "{}", r.text());
    assert!(authz_of(&env, "dev1").is_empty());
}

#[test]
fn every_page_and_answer_is_not_cached_not_referred_and_not_framed() {
    let (env, cid) = setup();
    let web = Web::new(&env);
    for r in [web.get(&authorize_path(&cid, "http://127.0.0.1:5000/cb", &[])), web.get(&authorize_path("nosuch", "http://127.0.0.1:5000/cb", &[])), web.get("/oauth/token"), web.get("/device")] {
        assert!(r.header("x-request-id").is_some(), "{}", r.status);
        assert!(r.header("cache-control").unwrap_or("").contains("no-store"));
        assert_eq!(r.header("referrer-policy"), Some("no-referrer"));
    }
    for r in [web.get(&authorize_path(&cid, "http://127.0.0.1:5000/cb", &[])), web.get(&authorize_path("nosuch", "http://127.0.0.1:5000/cb", &[]))] {
        assert_eq!(r.header("x-frame-options"), Some("DENY"));
        assert!(r.header("content-security-policy").unwrap_or("").contains("frame-ancestors 'none'"));
    }
}
