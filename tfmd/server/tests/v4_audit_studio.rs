// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Interface step V4, part 7: every step is audited (the person, the client, the request id) and never with a code, a token or a
//! secret; the studio's pages for the person's own apps and the administrator's clients are served and name their words.

mod common;
mod v4_web;

use auth::jx::Get;
use common::*;
use v4_web::*;

const OK: &str = "http://127.0.0.1:5000/cb";

#[test]
fn every_step_is_an_audit_entry_and_none_holds_a_secret() {
    let env = Env::new();
    open_gates(&env, "dev1", "main");
    turn_on(&env);
    let mut s = spec("Audited app");
    s.secret = true;
    s.flows = vec!["code".to_string(), "device".to_string()];
    s.redirects = vec![OK.to_string()];
    let (c, secret) = add_client(&env, s);
    let secret = secret.unwrap();
    let basic = format!("Basic {}", text::encode::base64_encode(format!("{}:{}", c.id, secret).as_bytes()));
    let mut web = Web::new(&env);
    let r = consent(&env, &mut web, "dev1", &authorize_path(&c.id, OK, &[]), "allow", &["read"]);
    let code = code_of(&r);
    let t = token(&env, &[("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", OK), ("code_verifier", VERIFIER)], &[("Authorization", &basic)]);
    assert_eq!(t.status, 200, "{}", t.text());
    let (access, refresh) = (t.json().str("access_token").unwrap().to_string(), t.json().str("refresh_token").unwrap().to_string());
    let r1 = token(&env, &[("grant_type", "refresh_token"), ("refresh_token", &refresh)], &[("Authorization", &basic)]);
    assert_eq!(r1.status, 200, "{}", r1.text());
    // a second use of a code, a cancelled consent, a device code asked for
    let again = token(&env, &[("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", OK), ("code_verifier", VERIFIER)], &[("Authorization", &basic)]);
    assert_eq!(again.json().str("error"), Some("invalid_grant"));
    let _ = consent(&env, &mut web, "dev1", &authorize_path(&c.id, OK, &[]), "cancel", &["read"]);
    let d = Web::new(&env).request("POST", "/oauth/device_authorization", &[("Authorization", &basic)], Some(&form(&[("resource", "https://tfmd.example.com/api/v1/dbs/main")])));
    assert_eq!(d.status, 200, "{}", d.text());
    env.sys().oauth_client_set_disabled(&c.id, true, "test", "local").unwrap();
    env.sys().oauth_client_set_disabled(&c.id, false, "test", "local").unwrap();
    env.sys().oauth_client_rotate_secret(&c.id, 0, "test", "local").unwrap();
    let a = env.sys().oauth_authorizations().unwrap();
    assert!(!a.is_empty());
    let admin = env.elevated("admin1");
    let log = admin.get("/api/v1/system/audit?page_size=1000").text();
    for what in ["oauth.client_added", "oauth.signin", "oauth.consent_given", "oauth.code_issued", "oauth.code_redeemed", "oauth.refresh", "oauth.code_reused", "oauth.revoked", "oauth.consent_refused", "oauth.device_code_issued", "oauth.client_disabled", "oauth.client_enabled", "oauth.client_rekeyed"] {
        assert!(log.contains(what), "the audit has no {}", what);
    }
    assert!(log.contains("req_"), "an entry names the request id");
    assert!(log.contains("dev1") && log.contains(&c.id), "an entry names the person and the client");
    // never a code, a token or a secret
    for secret_value in [secret.as_str(), code.as_str(), access.as_str(), refresh.as_str(), r1.json().str("access_token").unwrap(), r1.json().str("refresh_token").unwrap(), d.json().str("device_code").unwrap()] {
        assert!(!log.contains(secret_value), "the audit holds a secret value");
    }
}

#[test]
fn the_studio_has_the_pages_for_the_persons_apps_and_the_administrators_clients() {
    let env = Env::new();
    turn_on(&env);
    let c = env.client();
    let js = c.get("/console/oauth.js");
    assert_eq!(js.status, 200);
    assert!(js.text().contains("oauthPage") && js.text().contains("appsCard") && js.text().contains("/system/session/authorizations") && js.text().contains("/system/oauth/clients"));
    let app = c.get("/console/app.js").text();
    assert!(app.contains("'oauth'") && app.contains("oauthPage"));
    assert!(js.text().contains("#/oauth"), "the Tokens page links to the Apps page");
    let words = c.get("/console/i18n/en.json");
    assert_eq!(words.status, 200, "{}", words.status);
    for k in ["nav.oauth", "oauth.mine.title", "oauth.notice.reuse", "oauth.health.unused", "oauth.health.public_device", "oauth.admin.title"] {
        assert!(words.text().contains(&format!("\"{}\"", k)), "{}", k);
    }
}
