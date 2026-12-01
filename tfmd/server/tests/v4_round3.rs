// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Interface step V4, round 3: X1 to X9, each with its test.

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

fn login(env: &Env, cid: &str) -> (String, String) {
    let mut web = Web::new(env);
    let code = code_of(&consent(env, &mut web, "dev1", &authorize_path(cid, OK, &[]), "allow", &["read"]));
    let j = redeem(env, cid, &code, OK).json();
    (j.str("access_token").unwrap().to_string(), j.str("refresh_token").unwrap().to_string())
}

fn refresh(env: &Env, cid: &str, tok: &str) -> Resp {
    token(env, &[("grant_type", "refresh_token"), ("client_id", cid), ("refresh_token", tok)], &[])
}

fn works(env: &Env, access: &str) -> bool {
    bearer(env, access).get("/api/v1/dbs/main/files").status == 200
}

#[test]
fn x1_whoami_answers_an_mcp_token_with_its_audience_and_database() {
    let env = Env::new();
    open_gates(&env, "dev1", "main");
    turn_on(&env);
    let mut s = spec("Agent");
    s.audiences = vec!["mcp".to_string()];
    let (c, _) = add_client(&env, s);
    let mut web = Web::new(&env);
    let code = code_of(&consent(&env, &mut web, "dev1", &authorize_path(&c.id, OK, &[]), "allow", &["read"]));
    let j = redeem(&env, &c.id, &code, OK).json();
    let app = bearer(&env, j.str("access_token").unwrap());
    let w = app.get("/api/v1/whoami");
    assert_eq!(w.status, 200, "{}", w.text());
    assert_eq!((w.json().str("audience"), w.json().str("db"), w.json().str("client_id")), (Some("mcp"), Some("main"), Some(c.id.as_str())));
    assert!(w.json().str("authorization").is_some());
    // the rest of the API is still not for it
    assert_eq!(app.get("/api/v1/dbs/main/files").status, 401);
    assert_eq!(app.get("/api/v1/dbs").status, 401);
}

#[test]
fn x2_a_new_access_token_ends_every_one_but_the_one_before_it() {
    let (env, cid) = setup();
    let (a0, r0) = login(&env, &cid);
    let r1 = refresh(&env, &cid, &r0).json();
    let (a1, t1) = (r1.str("access_token").unwrap().to_string(), r1.str("refresh_token").unwrap().to_string());
    let r2 = refresh(&env, &cid, &t1).json();
    let a2 = r2.str("access_token").unwrap().to_string();
    assert!(!works(&env, &a0), "a0 ends at once when a2 is made");
    assert!(works(&env, &a1), "a1 keeps its grace");
    assert!(works(&env, &a2));
}

#[test]
fn x3_the_previous_token_after_a_restart_revokes_nothing_and_the_successor_works() {
    let (mut env, cid) = setup();
    let (_, r0) = login(&env, &cid);
    let r1 = refresh(&env, &cid, &r0).json();
    let (a1, t1) = (r1.str("access_token").unwrap().to_string(), r1.str("refresh_token").unwrap().to_string());
    env.restart();
    // however long it takes: the pair is gone with the process
    std::thread::sleep(std::time::Duration::from_secs(32));
    let r = refresh(&env, &cid, &r0);
    assert_eq!((r.status, r.json().str("error")), (400, Some("invalid_grant")), "{}", r.text());
    assert!(!env.sys().oauth_authorizations().unwrap()[0].revoked(), "nothing is revoked");
    assert!(works(&env, &a1), "the successor's access token keeps working");
    assert_eq!(refresh(&env, &cid, &t1).status, 200, "and its refresh token");
}

#[test]
fn x4_any_person_may_enrol_a_second_factor() {
    let env = Env::new();
    let mut u = env.client();
    u.sign_in_fully("user1");
    assert!(env.sys().user("user1").unwrap().unwrap().totp.is_none());
    let r = u.post("/api/v1/system/session/totp", "{}");
    assert_eq!(r.status, 200, "{}", r.text());
    let b32 = r.json().str("secret").unwrap().to_string();
    assert!(r.json().str("uri").unwrap().starts_with("otpauth://"));
    // the session owes nothing meanwhile: other calls work
    assert_eq!(u.get("/api/v1/whoami").status, 200);
    // a wrong code, then the right one
    assert_eq!(u.post("/api/v1/system/session/totp", r#"{"code":"000000"}"#).status, 401);
    let secret = auth::totp::base32_decode(&b32).unwrap();
    let code = format!("{:06}", auth::totp::totp(&secret, auth_now() / 1000, 6));
    let r = u.post("/api/v1/system/session/totp", &format!("{{\"code\":\"{}\"}}", code));
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(env.sys().user("user1").unwrap().unwrap().totp.is_some());
    // enrolled: nothing more to enrol
    assert_eq!(u.post("/api/v1/system/session/totp", "{}").status, 409);
    // a code without asking for a secret first
    let mut v = env.client();
    v.sign_in_fully("nobody");
    assert_eq!(v.post("/api/v1/system/session/totp", r#"{"code":"123456"}"#).status, 409);
}

#[test]
fn x5_a_new_second_factor_for_a_person_who_has_one_revokes_their_apps() {
    let (env, cid) = setup();
    env.sys().set_totp("dev1", &secret_of("dev1"), "test").unwrap();
    let (a, _) = {
        let mut web = Web::new(&env);
        let p = web.get(&authorize_path(&cid, OK, &[]));
        let s = {
            let html = p.text();
            let mut f = inputs(&html[html.find("/oauth/signin\"").unwrap()..]);
            f.retain(|(k, _)| k != "name" && k != "password" && k != "code");
            let code = code_now("dev1");
            let mut pairs: Vec<(&str, &str)> = f.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            pairs.extend([("name", "dev1"), ("password", PW), ("code", &code)]);
            web.post("/oauth/signin", &pairs)
        };
        assert_eq!(s.status, 303, "{}", s.text());
        web.keep_cookie(&s);
        let page = web.get(s.header("location").unwrap());
        let f = inputs(&page.text());
        let mut pairs: Vec<(&str, &str)> = f.iter().filter(|(k, _)| k != "scope").map(|(k, v)| (k.as_str(), v.as_str())).collect();
        pairs.extend([("scope", "read"), ("decision", "allow")]);
        let code = code_of(&web.post("/oauth/consent", &pairs));
        let j = redeem(&env, &cid, &code, OK).json();
        (j.str("access_token").unwrap().to_string(), ())
    };
    assert!(works(&env, &a));
    // `tfmd user totp NAME` sets a new one
    env.sys().set_totp("dev1", &auth::System::new_totp_secret(), "test").unwrap();
    assert!(!works(&env, &a));
    assert_eq!(env.sys().oauth_authorizations().unwrap()[0].revoked_why, "factor_reset");
}

#[test]
fn x6_the_authorization_rows_have_the_members_of_the_design() {
    let (env, cid) = setup();
    login(&env, &cid);
    let admin = env.elevated("admin1");
    let mut dev = env.client();
    dev.sign_in_fully("dev1");
    for j in [admin.get("/api/v1/system/oauth/authorizations").json(), dev.get("/api/v1/system/session/authorizations").json()] {
        let row = &j.arr("items").unwrap()[0];
        for k in ["id", "client_id", "client_name", "user", "audience", "db", "scopes", "via", "created_at", "expires_at", "last_used_at", "revoked_at", "revoked_why"] {
            assert!(row.get(k).is_some(), "the row lacks {}: {:?}", k, row);
        }
        assert!(row.get("client").is_none() && row.get("database").is_none(), "{:?}", row);
        assert_eq!((row.str("client_name"), row.str("db")), (Some("Desk app"), Some("main")));
    }
}

#[test]
fn x7_an_arrival_with_no_cookie_offers_continue_which_leads_to_consent_without_a_password() {
    let (env, cid) = setup();
    let mut web = Web::new(&env);
    // the person is signed in on tfmd (the cookie is set)
    let p = web.get(&authorize_path(&cid, OK, &[]));
    web.sign_in_page(&p, "dev1", PW);
    let cookie = web.cookie.clone().unwrap();
    // a later app arrives from another site: no cookie
    let arrival = Web::new(&env).get(&authorize_path(&cid, OK, &[("scope", "read")]));
    let t = arrival.text();
    assert!(t.contains("id=\"continue\"") && t.contains("method=\"get\"") && t.contains("name=\"continue\" value=\"1\""), "{}", t);
    // the Continue form is a same-site request: it carries the cookie and gets the consent page, with no password
    let form_fields = inputs(&t[..t.find("/oauth/signin\"").unwrap()]);
    let cont: Vec<(&str, &str)> = form_fields.iter().filter(|(k, _)| !matches!(k.as_str(), "name" | "password" | "code")).map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let mut web2 = Web::new(&env);
    web2.cookie = Some(cookie);
    let r = web2.get(&format!("/oauth/authorize?{}", form(&cont)));
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.text().contains("value=\"allow\"") && r.text().contains("Signed in as") && !r.text().contains("name=\"password\""), "{}", r.text());
    // Continue with no session behind it is the sign-in form, with no second Continue
    let r = Web::new(&env).get(&format!("/oauth/authorize?{}", form(&cont)));
    assert!(r.text().contains("name=\"password\"") && !r.text().contains("id=\"continue\""), "{}", r.text());
}

#[test]
fn x8_a_parameter_sent_empty_is_a_parameter_left_out() {
    let (env, cid) = setup();
    let mut s = spec("Terminal");
    s.flows = vec!["device".to_string()];
    s.redirects = vec![];
    let did = add_client(&env, s).0.id;
    let r = token(&env, &[("grant_type", "urn:ietf:params:oauth:grant-type:device_code"), ("client_id", &did), ("device_code", "")], &[]);
    assert_eq!((r.status, r.json().str("error")), (400, Some("invalid_request")), "{}", r.text());
    for p in [("code", ""), ("refresh_token", ""), ("code_verifier", "")] {
        let g = if p.0 == "refresh_token" { "refresh_token" } else { "authorization_code" };
        let r = token(&env, &[("grant_type", g), ("client_id", &cid), p], &[]);
        assert_eq!(r.json().str("error"), Some("invalid_request"), "{:?}: {}", p, r.text());
    }
    assert_eq!(token(&env, &[("grant_type", ""), ("client_id", &cid)], &[]).json().str("error"), Some("invalid_request"));
    // an empty state or scope in the authorize request is a left-out one
    let r = Web::new(&env).get(&authorize_path(&cid, OK, &[("scope", ""), ("state", "")]));
    assert_eq!(r.status, 200, "{}", r.text());
    // an empty redirect_uri is a missing one: the error page
    let r = Web::new(&env).get(&authorize_path(&cid, "", &[]));
    assert_eq!(r.status, 400);
    assert_eq!(Web::new(&env).request("POST", "/oauth/revoke", &[], Some(&form(&[("client_id", &cid), ("token", "")]))).json().str("error"), Some("invalid_request"));
}

#[test]
fn x9_the_device_consent_is_audited_as_consent_given_or_refused() {
    let (env, _) = setup();
    let mut s = spec("Terminal");
    s.flows = vec!["device".to_string()];
    s.redirects = vec![];
    let cid = add_client(&env, s).0.id;
    let start = |env: &Env| Web::new(env).request("POST", "/oauth/device_authorization", &[], Some(&form(&[("client_id", &cid), ("resource", "https://tfmd.example.com/api/v1/dbs/main")]))).json();
    let answer = |uc: &str, decision: &str| {
        let mut web = Web::new(&env);
        let page = web.get("/device");
        web.sign_in_page(&page, "dev1", PW);
        let f = inputs(&web.get("/device").text());
        let csrf = f.iter().find(|(k, _)| k == "csrf").unwrap().1.clone();
        let c = web.post("/device", &[("csrf", &csrf), ("user_code", uc)]);
        let f = inputs(&c.text());
        let mut p: Vec<(&str, &str)> = f.iter().filter(|(k, _)| k != "scope").map(|(k, v)| (k.as_str(), v.as_str())).collect();
        p.extend([("scope", "read"), ("decision", decision)]);
        assert_eq!(web.post("/device", &p).status, 200);
    };
    answer(start(&env).str("user_code").unwrap(), "allow");
    answer(start(&env).str("user_code").unwrap(), "cancel");
    let admin = env.elevated("admin1");
    let log = admin.get("/api/v1/system/audit?page_size=1000").text();
    assert!(log.contains("oauth.consent_given") && log.contains("oauth.consent_refused"), "{}", log.len());
    assert!(!log.contains("oauth.device_allowed") && !log.contains("oauth.device_refused"));
    assert!(log.contains("device consent"));
}
