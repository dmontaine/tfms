// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Interface step V4, part 6: CORS is absent as delivered; once an administrator lists exact origins, those origins (and only those)
//! are answered, with `Vary: Origin`, never with credentials; a cross-origin request that carries a cookie is refused.

mod common;
mod v4_web;

use common::*;
use v4_web::*;

const SHOP: &str = "https://shop.example.com";

fn has_cors(r: &Resp) -> bool {
    r.headers.iter().any(|(k, _)| k.to_ascii_lowercase().starts_with("access-control-"))
}

fn vary_origin(r: &Resp) -> bool {
    r.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("vary") && v.contains("Origin"))
}

#[test]
fn as_delivered_nothing_is_added_for_any_origin() {
    let env = Env::new();
    turn_on(&env);
    let w = Web::new(&env);
    for p in ["/.well-known/oauth-authorization-server", "/api/v1/dbs/main/files", "/oauth/token"] {
        let r = w.request("GET", p, &[("Origin", SHOP)], None);
        assert!(!has_cors(&r) && !vary_origin(&r), "{}: {:?}", p, r.headers);
    }
    let pre = w.request("OPTIONS", "/oauth/token", &[("Origin", SHOP), ("Access-Control-Request-Method", "POST")], None);
    assert!(!has_cors(&pre) && pre.status != 204, "a preflight is not answered: {}", pre.status);
}

#[test]
fn a_listed_origin_is_answered_with_vary_and_never_with_credentials() {
    let env = Env::new();
    turn_on(&env);
    env.sys().set_system_setting("cors_origins", &format!("[\"{}\"]", SHOP), "test", "local").unwrap();
    let w = Web::new(&env);
    // the metadata, the token endpoint, the API, the agent door
    for (m, p) in [("GET", "/.well-known/oauth-authorization-server"), ("GET", "/.well-known/oauth-protected-resource/mcp"), ("POST", "/oauth/token"), ("POST", "/oauth/revoke"), ("GET", "/api/v1/dbs/main/files"), ("POST", "/mcp")] {
        let r = w.request(m, p, &[("Origin", SHOP)], if m == "POST" { Some("") } else { None });
        assert_eq!(r.header("access-control-allow-origin"), Some(SHOP), "{} {}: {:?}", m, p, r.headers);
        assert!(vary_origin(&r), "{}", p);
        assert!(r.header("access-control-allow-credentials").is_none(), "never credentials");
        assert!(r.header("access-control-expose-headers").unwrap_or("").contains("WWW-Authenticate") && r.header("access-control-expose-headers").unwrap_or("").contains("X-Request-Id"));
    }
    // an origin that is not listed gets no CORS headers (the answer still varies by origin so a cache cannot mix them)
    for o in ["https://evil.example", "null", "https://shop.example.com.evil.example", "http://shop.example.com", "https://SHOP.example.com"] {
        let r = w.request("GET", "/.well-known/oauth-authorization-server", &[("Origin", o)], None);
        assert!(r.header("access-control-allow-origin").is_none(), "{}", o);
        assert!(vary_origin(&r));
    }
    // a request with no Origin varies too, and has none
    let r = w.get("/.well-known/oauth-authorization-server");
    assert!(vary_origin(&r) && r.header("access-control-allow-origin").is_none());
    // the preflight
    let pre = w.request("OPTIONS", "/api/v1/dbs/main/records", &[("Origin", SHOP), ("Access-Control-Request-Method", "POST"), ("Access-Control-Request-Headers", "authorization")], None);
    assert_eq!(pre.status, 204, "{:?}", pre.headers);
    assert_eq!(pre.header("access-control-allow-origin"), Some(SHOP));
    assert_eq!(pre.header("access-control-max-age"), Some("600"));
    let h = pre.header("access-control-allow-headers").unwrap_or("");
    for want in ["Authorization", "Content-Type", "If-Match", "If-None-Match", "Idempotency-Key", "MCP-Protocol-Version", "Mcp-Session-Id"] {
        assert!(h.contains(want), "{} is allowed: {}", want, h);
    }
    assert!(pre.header("access-control-allow-credentials").is_none());
    let pre = w.request("OPTIONS", "/oauth/token", &[("Origin", "https://evil.example"), ("Access-Control-Request-Method", "POST")], None);
    assert!(pre.header("access-control-allow-origin").is_none() && pre.status != 204);
    // the device endpoint is not for a browser: no CORS, not even a preflight
    let r = w.request("POST", "/oauth/device_authorization", &[("Origin", SHOP)], Some(""));
    assert!(!has_cors(&r) && !vary_origin(&r), "{:?}", r.headers);
    let pre = w.request("OPTIONS", "/oauth/device_authorization", &[("Origin", SHOP), ("Access-Control-Request-Method", "POST")], None);
    assert!(!has_cors(&pre));
}

#[test]
fn a_cross_origin_request_that_carries_a_cookie_is_refused_and_the_sites_own_is_not() {
    let env = Env::new();
    turn_on(&env);
    env.sys().set_system_setting("cors_origins", &format!("[\"{}\"]", SHOP), "test", "local").unwrap();
    let mut dev = env.client();
    dev.sign_in_fully("dev1");
    let cookie = dev.cookie.clone().unwrap();
    let mut web = Web::new(&env);
    web.cookie = Some(cookie);
    // the studio's own page of the site itself (Origin of the site, or none): served
    for origin in [None, Some(ISSUER), Some("https://tfmd.example.com")] {
        let r = match origin {
            Some(o) => web.request("GET", "/api/v1/dbs/main/files", &[("Origin", o)], None),
            None => web.request("GET", "/api/v1/dbs/main/files", &[], None),
        };
        assert_ne!(r.status, 403, "{:?}: {}", origin, r.text());
    }
    // a listed origin or another one, with the cookie: refused (and still never credentials)
    for o in [SHOP, "https://evil.example"] {
        let r = web.request("GET", "/api/v1/dbs/main/files", &[("Origin", o)], None);
        assert_eq!(r.status, 403, "{}: {}", o, r.text());
        assert!(r.header("access-control-allow-credentials").is_none());
    }
    // the same origin with a bearer token and no cookie is served
    let tok = env.token_client("dev1", auth::Level::Developer);
    let r = tok.send("GET", "/api/v1/dbs/main/files", &[("Origin", SHOP)], None);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.header("access-control-allow-origin"), Some(SHOP));
}
