// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Interface step V4, parts 4 and 5: refresh rotation, the 30-second grace, a reuse revoking the authorization with the person's
//! notice; the device flow.  Real waits where the design has times (the grace is 30 seconds).

mod common;
mod v4_web;

use auth::jx::Get;
use common::*;
use std::time::Duration;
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

/// Signs `dev1` in and returns (access, refresh) of the code flow.
fn login(env: &Env, cid: &str, scopes: &[&str]) -> (String, String) {
    let mut web = Web::new(env);
    let code = code_of(&consent(env, &mut web, "dev1", &authorize_path(cid, OK, &[("scope", &scopes.join(" "))]), "allow", scopes));
    let r = redeem(env, cid, &code, OK);
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    (j.str("access_token").unwrap().to_string(), j.str("refresh_token").unwrap().to_string())
}

fn refresh(env: &Env, cid: &str, tok: &str, extra: &[(&str, &str)]) -> Resp {
    let mut p = vec![("grant_type", "refresh_token"), ("client_id", cid), ("refresh_token", tok)];
    p.extend_from_slice(extra);
    token(env, &p, &[])
}

fn works(env: &Env, access: &str) -> bool {
    bearer(env, access).get("/api/v1/dbs/main/files").status == 200
}

fn live_app_tokens(env: &Env, user: &str) -> usize {
    let now = auth_now();
    env.sys().tokens().unwrap().iter().filter(|t| t.user == user && t.oauth.is_some() && !t.revoked && t.expires > now).count()
}

#[test]
fn a_refresh_rotates_and_the_grace_gives_the_same_answer_then_an_older_token_revokes() {
    let (env, cid) = setup();
    let (a0, r0) = login(&env, &cid, &["read", "create"]);
    assert_eq!(live_app_tokens(&env, "dev1"), 1);
    let r1 = refresh(&env, &cid, &r0, &[]);
    assert_eq!(r1.status, 200, "{}", r1.text());
    let j1 = r1.json();
    let (a1, t1) = (j1.str("access_token").unwrap().to_string(), j1.str("refresh_token").unwrap().to_string());
    assert!(a1 != a0 && t1 != r0);
    assert_eq!((j1.str("scope"), j1.str("db"), j1.str("token_type")), (Some("read create"), Some("main"), Some("Bearer")));
    // the previous access token still works for the grace; so does the new one; the authorization has one live token (and one retiring)
    assert!(works(&env, &a0) && works(&env, &a1));
    // the same previous token again, by the same client, inside the 30 seconds: the very same pair (nothing new is made)
    let again = refresh(&env, &cid, &r0, &[]);
    assert_eq!(again.status, 200, "{}", again.text());
    assert_eq!((again.json().str("access_token"), again.json().str("refresh_token")), (Some(a1.as_str()), Some(t1.as_str())));
    // another client presenting it is not a theft and not an answer
    let (other, _) = add_client(&env, spec("Another"));
    let r = refresh(&env, &other.id, &r0, &[]);
    assert_eq!((r.status, r.json().str("error")), (400, Some("invalid_grant")));
    assert!(!env.sys().oauth_authorizations().unwrap()[0].revoked());
    // a second rotation
    let r2 = refresh(&env, &cid, &t1, &[]);
    assert_eq!(r2.status, 200);
    let t2 = r2.json().str("refresh_token").unwrap().to_string();
    // after the grace the previous access token ends and the first refresh token is an OLD one: a copied token
    std::thread::sleep(Duration::from_secs(31));
    assert!(!works(&env, &a0), "the retiring access token lived its 30 seconds");
    assert!(works(&env, r2.json().str("access_token").unwrap()));
    let reuse = refresh(&env, &cid, &r0, &[]);
    assert_eq!((reuse.status, reuse.json().str("error")), (400, Some("invalid_grant")), "{}", reuse.text());
    let a = &env.sys().oauth_authorizations().unwrap()[0];
    assert!(a.revoked() && a.revoked_why == "reuse");
    assert!(!works(&env, r2.json().str("access_token").unwrap()), "every token of it is dead");
    assert_eq!(refresh(&env, &cid, &t2, &[]).json().str("error"), Some("invalid_grant"));
    // the person is told
    let mut dev = env.client();
    dev.sign_in_fully("dev1");
    let s = dev.get("/api/v1/system/session").json();
    let notices = s.arr("notices").unwrap();
    assert_eq!(notices.len(), 1, "{:?}", s);
    assert!(notices[0].str("text").unwrap().contains("revoked because an old refresh token was used"), "{:?}", notices[0]);
    assert_eq!(notices[0].str("client"), Some("Desk app"));
    // signing the app in again takes the notice away
    login(&env, &cid, &["read"]);
    assert_eq!(dev.get("/api/v1/system/session").json().arr("notices").unwrap().len(), 0);
}

/// Three refreshes at once with the same token all get the same successor pair, even when the first is slow after letting go of the
/// guard (the test seam holds it there; it is honoured in debug builds only, so this test is too).
#[cfg(debug_assertions)]
#[test]
fn three_refreshes_at_once_with_one_token_all_get_the_same_pair() {
    use std::sync::atomic::Ordering;
    let (env, cid) = setup();
    let (_, r0) = login(&env, &cid, &["read"]);
    api::TEST_REFRESH_DELAY_MS.store(1500, Ordering::SeqCst);
    let body = form(&[("grant_type", "refresh_token"), ("client_id", &cid), ("refresh_token", &r0)]);
    let webs: Vec<Web> = (0..3).map(|_| Web::new(&env)).collect();
    let hs: Vec<_> = webs
        .into_iter()
        .enumerate()
        .map(|(i, web)| {
            let body = body.clone();
            std::thread::spawn(move || {
                // the others come after the first has taken the guard
                std::thread::sleep(Duration::from_millis(100 * i as u64));
                web.request("POST", "/oauth/token", &[], Some(&body))
            })
        })
        .collect();
    let rs: Vec<Resp> = hs.into_iter().map(|h| h.join().unwrap()).collect();
    api::TEST_REFRESH_DELAY_MS.store(0, Ordering::SeqCst);
    for r in &rs {
        assert_eq!(r.status, 200, "{}", r.text());
    }
    let first = rs[0].json();
    for r in &rs[1..] {
        let j = r.json();
        assert_eq!((j.str("access_token"), j.str("refresh_token")), (first.str("access_token"), first.str("refresh_token")));
    }
    assert!(!env.sys().oauth_authorizations().unwrap()[0].revoked());
}

#[test]
fn a_previous_token_after_a_restart_is_invalid_and_revokes_nothing() {
    let (mut env, cid) = setup();
    let (_, r0) = login(&env, &cid, &["read"]);
    let r1 = refresh(&env, &cid, &r0, &[]);
    assert_eq!(r1.status, 200);
    let t1 = r1.json().str("refresh_token").unwrap().to_string();
    env.restart();
    let r = refresh(&env, &cid, &r0, &[]);
    assert_eq!((r.status, r.json().str("error")), (400, Some("invalid_grant")), "{}", r.text());
    assert!(!env.sys().oauth_authorizations().unwrap()[0].revoked(), "the pair is gone, the sign-in is not");
    // the newest token still works
    let r2 = refresh(&env, &cid, &t1, &[]);
    assert_eq!(r2.status, 200, "{}", r2.text());
}

#[test]
fn a_refresh_keeps_the_audience_the_database_and_the_scopes() {
    let (env, cid) = setup();
    let (_, r0) = login(&env, &cid, &["read", "create"]);
    // wider scope, an unknown one, another resource: refused, and nothing is used up
    let r = refresh(&env, &cid, &r0, &[("scope", "read create update")]);
    assert_eq!((r.status, r.json().str("error")), (400, Some("invalid_scope")), "{}", r.text());
    assert_eq!(refresh(&env, &cid, &r0, &[("scope", "read nonsense")]).json().str("error"), Some("invalid_scope"));
    for res in ["https://tfmd.example.com/api/v1/dbs/other", "https://tfmd.example.com/mcp", "https://evil.example/api/v1/dbs/main"] {
        let r = refresh(&env, &cid, &r0, &[("resource", res)]);
        assert_eq!((r.status, r.json().str("error")), (400, Some("invalid_target")), "{}: {}", res, r.text());
    }
    // the same resource, and a narrower scope, are honoured
    let r = refresh(&env, &cid, &r0, &[("resource", "https://tfmd.example.com/api/v1/dbs/main/"), ("scope", "read")]);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().str("scope"), Some("read"));
    let tok = bearer(&env, r.json().str("access_token").unwrap());
    assert_eq!(tok.post("/api/v1/dbs/main/files", r#"{"name":"orders"}"#).status, 403, "the token is narrower");
}

#[test]
fn a_refresh_with_a_gate_closed_gives_nothing_and_does_not_use_the_token_up() {
    let (env, cid) = setup();
    let (_, r0) = login(&env, &cid, &["read"]);
    env.sys().set_api_enabled("main", false, "test", "local").unwrap();
    let r = refresh(&env, &cid, &r0, &[]);
    assert_eq!((r.status, r.json().str("error")), (400, Some("access_denied")), "{}", r.text());
    env.sys().set_api_enabled("main", true, "test", "local").unwrap();
    assert_eq!(refresh(&env, &cid, &r0, &[]).status, 200, "the same token still works once the gate is open");
}

#[test]
fn an_app_idle_too_long_or_past_its_absolute_end_must_ask_again() {
    let (env, cid) = setup();
    let (_, r0) = login(&env, &cid, &["read"]);
    env.sys().set_system_setting("oauth_refresh_idle_seconds", "1", "test", "local").unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(refresh(&env, &cid, &r0, &[]).json().str("error"), Some("invalid_grant"));
    env.sys().set_system_setting("oauth_refresh_idle_seconds", "604800", "test", "local").unwrap();
    // the absolute end: the setting is read when the authorization is made
    env.sys().set_system_setting("oauth_authorization_max_seconds", "2", "test", "local").unwrap();
    let (a, r1) = login(&env, &cid, &["read"]);
    assert!(works(&env, &a));
    std::thread::sleep(Duration::from_millis(2500));
    assert!(!works(&env, &a), "the access token ends with the authorization");
    assert_eq!(refresh(&env, &cid, &r1, &[]).json().str("error"), Some("invalid_grant"));
}

#[test]
fn revoking_a_refresh_token_ends_the_authorization_and_an_access_token_only_itself() {
    let (env, cid) = setup();
    let (a0, r0) = login(&env, &cid, &["read"]);
    // it always answers 200
    for v in ["tfmdr_nosuch", "garbage", ""] {
        let r = token_revoke(&env, &cid, v);
        assert_eq!(r.status, if v.is_empty() { 400 } else { 200 }, "{:?}", v);
    }
    // an access token ends that token only
    assert_eq!(token_revoke(&env, &cid, &a0).status, 200);
    assert!(!works(&env, &a0));
    let r = refresh(&env, &cid, &r0, &[]);
    assert_eq!(r.status, 200, "the authorization is whole: {}", r.text());
    // a refresh token of another client is quietly not revoked
    let (other, _) = add_client(&env, spec("Another"));
    assert_eq!(token_revoke(&env, &other.id, r.json().str("refresh_token").unwrap()).status, 200);
    assert!(works(&env, r.json().str("access_token").unwrap()));
    // a refresh token ends everything of the authorization; again, and the same, still 200
    let t = r.json().str("refresh_token").unwrap().to_string();
    assert_eq!(token_revoke(&env, &cid, &t).status, 200);
    assert!(!works(&env, r.json().str("access_token").unwrap()));
    assert_eq!(token_revoke(&env, &cid, &t).status, 200);
    assert_eq!(refresh(&env, &cid, &t, &[]).json().str("error"), Some("invalid_grant"));
}

fn token_revoke(env: &Env, cid: &str, value: &str) -> Resp {
    Web::new(env).request("POST", "/oauth/revoke", &[], Some(&form(&[("client_id", cid), ("token", value)])))
}

// ---- the device flow -----------------------------------------------------------------------------------------------------

fn device_client(env: &Env, name: &str, device_scopes: &[&str]) -> String {
    let mut s = spec(name);
    s.flows = vec!["device".to_string(), "code".to_string()];
    s.scopes = vec!["read".to_string(), "create".to_string(), "update".to_string()];
    s.device_scopes = device_scopes.iter().map(|x| x.to_string()).collect();
    add_client(env, s).0.id
}

fn start(env: &Env, cid: &str, extra: &[(&str, &str)]) -> Resp {
    let mut p = vec![("client_id", cid)];
    p.extend_from_slice(extra);
    Web::new(env).request("POST", "/oauth/device_authorization", &[], Some(&form(&p)))
}

fn poll(env: &Env, cid: &str, device_code: &str) -> Resp {
    token(env, &[("grant_type", "urn:ietf:params:oauth:grant-type:device_code"), ("client_id", cid), ("device_code", device_code)], &[])
}

/// The person signs in, enters the code, and answers.
fn person(env: &Env, user_code: &str, decision: &str, scopes: &[&str]) -> Resp {
    let mut web = Web::new(env);
    let page = web.get("/device");
    assert!(page.text().contains("name=\"password\""), "{}", page.text());
    let s = web.sign_in_page(&page, "dev1", PW);
    assert_eq!(s.status, 303, "{}", s.text());
    let entry = web.get("/device");
    let f = inputs(&entry.text());
    let mut pairs: Vec<(&str, &str)> = f.iter().filter(|(k, _)| k != "user_code").map(|(k, v)| (k.as_str(), v.as_str())).collect();
    pairs.push(("user_code", user_code));
    let confirm = web.post("/device", &pairs);
    assert_eq!(confirm.status, 200, "{}", confirm.text());
    let t = confirm.text();
    assert!(t.contains("A device is asking to sign in as you") && t.contains("It asked at") && t.contains("Only continue if you started this yourself"), "{}", t);
    let f = inputs(&t);
    let mut pairs: Vec<(&str, &str)> = f.iter().filter(|(k, _)| k != "scope").map(|(k, v)| (k.as_str(), v.as_str())).collect();
    for s in scopes {
        pairs.push(("scope", s));
    }
    pairs.push(("decision", decision));
    web.post("/device", &pairs)
}

#[test]
fn a_device_asks_the_person_confirms_and_the_device_gets_a_read_only_token() {
    let (env, _) = setup();
    let cid = device_client(&env, "Terminal", &[]);
    let r = start(&env, &cid, &[("scope", "read create deploy"), ("resource", "https://tfmd.example.com/api/v1/dbs/main")]);
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    let (dc, uc) = (j.str("device_code").unwrap().to_string(), j.str("user_code").unwrap().to_string());
    assert!(dc.starts_with("tfmdv_") && uc.len() == 9 && uc.as_bytes()[4] == b'-', "{}", uc);
    assert!(uc.chars().filter(|c| *c != '-').all(|c| "BCDFGHJKLMNPQRSTVWXZ".contains(c)), "{}", uc);
    assert_eq!((j.str("verification_uri"), j.num("expires_in"), j.num("interval")), (Some("https://tfmd.example.com/device"), Some(600), Some(5)));
    assert_eq!(j.str("verification_uri_complete"), Some(format!("https://tfmd.example.com/device?user_code={}", uc).as_str()));
    // pending, then told to slow down when it polls faster
    let p = poll(&env, &cid, &dc);
    assert_eq!((p.status, p.json().str("error")), (400, Some("authorization_pending")), "{}", p.text());
    let p = poll(&env, &cid, &dc);
    assert_eq!(p.json().str("error"), Some("slow_down"), "{}", p.text());
    // the link only fills the code in; the person always enters and confirms it
    let mut web = Web::new(&env);
    let page = web.get(&format!("/device?user_code={}", uc));
    let s = web.sign_in_page(&page, "dev1", PW);
    let filled = web.get(s.header("location").unwrap());
    assert!(filled.text().contains(&format!("value=\"{}\"", uc)) && !filled.text().contains("A device is asking"), "{}", filled.text());
    // typed in lower case with no dash
    let typed = uc.replace('-', "").to_lowercase();
    let r = person(&env, &typed, "allow", &["read", "create"]);
    assert_eq!(r.status, 200, "{}", r.text());
    // read only: the client's device ceiling is read, so create was never offered
    std::thread::sleep(Duration::from_secs(11));
    let t = poll(&env, &cid, &dc);
    assert_eq!(t.status, 200, "{}", t.text());
    let tj = t.json();
    assert_eq!((tj.str("scope"), tj.str("db")), (Some("read"), Some("main")), "{}", t.text());
    assert!(works(&env, tj.str("access_token").unwrap()));
    let a = env.sys().oauth_authorizations().unwrap().remove(0);
    assert_eq!(a.via, "device");
    assert!(a.expires_at - a.created_at <= 7 * 86_400_000, "seven days at most for a device");
    // a device code used after success is invalid_grant; the user code is dead
    assert_eq!(poll(&env, &cid, &dc).json().str("error"), Some("invalid_grant"));
}

#[test]
fn a_denied_code_is_access_denied_and_dead_and_wrong_codes_lock_the_person_across_a_restart() {
    let (mut env, _) = setup();
    let cid = device_client(&env, "Terminal", &["read", "create"]);
    let j = start(&env, &cid, &[("resource", "https://tfmd.example.com/api/v1/dbs/main")]).json();
    let (dc, uc) = (j.str("device_code").unwrap().to_string(), j.str("user_code").unwrap().to_string());
    let r = person(&env, &uc, "cancel", &[]);
    assert_eq!(r.status, 200, "{}", r.text());
    std::thread::sleep(Duration::from_secs(6));
    let p = poll(&env, &cid, &dc);
    assert_eq!((p.status, p.json().str("error")), (400, Some("access_denied")), "{}", p.text());
    // the code is dead: entering it again is a wrong code; five wrong codes lock the person's page for fifteen minutes
    let mut web = Web::new(&env);
    let page = web.get("/device");
    web.sign_in_page(&page, "dev1", PW);
    let entry = web.get("/device");
    let f = inputs(&entry.text());
    let csrf = f.iter().find(|(k, _)| k == "csrf").unwrap().1.clone();
    let mut last = web.post("/device", &[("csrf", &csrf), ("user_code", &uc)]);
    assert_eq!(last.status, 200, "{}", last.text());
    for _ in 0..4 {
        last = web.post("/device", &[("csrf", &csrf), ("user_code", "BBBB-BBBB")]);
    }
    assert_eq!(last.status, 429, "{}", last.text());
    assert!(last.header("retry-after").is_some());
    assert_eq!(web.get("/device").status, 429);
    // persisted: a restart forgets nothing
    let cookie_user = "dev1";
    env.restart();
    let mut web2 = Web::new(&env);
    let page = web2.get("/device");
    web2.sign_in_page(&page, cookie_user, PW);
    assert_eq!(web2.get("/device").status, 429, "the lock-out is stored, not in memory");
    // another person is not locked
    let mut other = Web::new(&env);
    let page = other.get("/device");
    other.sign_in_page(&page, "user1", PW);
    assert_eq!(other.get("/device").status, 200);
}

#[test]
fn a_device_code_expires_and_the_rate_limits_hold() {
    let (env, _) = setup();
    let cid = device_client(&env, "Terminal", &[]);
    env.sys().set_system_setting("oauth_device_code_seconds", "1", "test", "local").unwrap();
    let j = start(&env, &cid, &[("resource", "https://tfmd.example.com/api/v1/dbs/main")]).json();
    assert_eq!(j.num("expires_in"), Some(1));
    std::thread::sleep(Duration::from_millis(1500));
    let p = poll(&env, &cid, j.str("device_code").unwrap());
    assert_eq!((p.status, p.json().str("error")), (400, Some("expired_token")), "{}", p.text());
    // 1,000 pending codes per client (lowered for the test): beyond them, slow down
    env.sys().set_system_setting("oauth_device_code_seconds", "600", "test", "local").unwrap();
    env.sys().set_system_setting("oauth_device_pending_max", "2", "test", "local").unwrap();
    let cid2 = device_client(&env, "Terminal2", &[]);
    for _ in 0..2 {
        assert_eq!(start(&env, &cid2, &[("resource", "https://tfmd.example.com/api/v1/dbs/main")]).status, 200);
    }
    let r = start(&env, &cid2, &[("resource", "https://tfmd.example.com/api/v1/dbs/main")]);
    assert_eq!((r.status, r.json().str("error")), (429, Some("slow_down")), "{}", r.text());
    // ten a minute per address
    env.sys().set_system_setting("oauth_device_pending_max", "1000", "test", "local").unwrap();
    let mut seen_429 = false;
    for _ in 0..12 {
        let r = start(&env, &cid2, &[("resource", "https://tfmd.example.com/api/v1/dbs/main")]);
        if r.status == 429 {
            seen_429 = true;
            assert!(r.header("retry-after").is_some());
        }
    }
    assert!(seen_429);
}

#[test]
fn a_device_flow_needs_the_flow_a_known_resource_and_never_deploy() {
    let (env, cid) = setup();
    // the code-only client may not use the device flow
    let r = start(&env, &cid, &[]);
    assert_eq!((r.status, r.json().str("error")), (400, Some("unauthorized_client")), "{}", r.text());
    // deploy in the device scopes is refused at registration
    let mut s = spec("Deploys");
    s.flows = vec!["device".to_string()];
    s.redirects = vec![];
    s.scopes = vec!["read".to_string(), "deploy".to_string()];
    s.device_scopes = vec!["deploy".to_string()];
    assert!(env.sys().oauth_client_add(&s, "test", "local").is_err());
    let d = device_client(&env, "Terminal", &["read", "create"]);
    assert_eq!(start(&env, &d, &[("resource", "https://evil.example/mcp")]).json().str("error"), Some("invalid_target"));
    assert_eq!(start(&env, &d, &[("scope", "read nonsense"), ("resource", "https://tfmd.example.com/api/v1/dbs/main")]).json().str("error"), Some("invalid_scope"));
    assert_eq!(poll(&env, &d, "tfmdv_nosuch").json().str("error"), Some("invalid_grant"));
    let other = device_client(&env, "Terminal3", &[]);
    let j = start(&env, &d, &[("resource", "https://tfmd.example.com/api/v1/dbs/main")]).json();
    assert_eq!(poll(&env, &other, j.str("device_code").unwrap()).json().str("error"), Some("invalid_grant"), "another client's id");
    // the confirmation page of a device offers only the device ceiling
    let j = start(&env, &d, &[("scope", "read create update deploy"), ("resource", "https://tfmd.example.com/api/v1/dbs/main")]).json();
    let mut web = Web::new(&env);
    let page = web.get("/device");
    web.sign_in_page(&page, "dev1", PW);
    let f = inputs(&web.get("/device").text());
    let csrf = f.iter().find(|(k, _)| k == "csrf").unwrap().1.clone();
    let confirm = web.post("/device", &[("csrf", &csrf), ("user_code", j.str("user_code").unwrap())]);
    let t = confirm.text();
    assert!(t.contains("value=\"read\"") && t.contains("value=\"create\"") && !t.contains("value=\"update\"") && !t.contains("value=\"deploy\""), "{}", t);
}
