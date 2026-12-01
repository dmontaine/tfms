// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Interface step V3, part 1: the doorway, `version`, `/health/ready`, `llms.txt`, `whoami` and the rate-limit headers.

mod common;

use auth::jx::Get;
use auth::Level;
use common::*;
use text::json::Json;

#[test]
fn the_root_document_links_every_entry_point_and_each_plain_link_resolves() {
    let env = Env::new();
    let c = env.client();
    let r = c.get("/api/v1/");
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    let Some(Json::Obj(links)) = j.get("links") else { panic!("no links: {}", r.text()) };
    for want in ["whoami", "version", "problems", "openapi", "dbs", "mcp", "health", "ready", "llms"] {
        assert!(links.iter().any(|(k, _)| k == want), "the root document lacks {}: {}", want, r.text());
    }
    for (name, v) in links {
        let Json::Str(href) = v else { panic!("{} is not a text", name) };
        if href.contains('{') {
            continue;
        }
        let got = c.get(href);
        // a link resolves: the route exists (a protected one asks for a sign-in, the agent door wants a POST)
        assert!(got.status != 404, "{} -> {} answers {}", name, href, got.status);
    }
}

#[test]
fn version_and_ready_need_no_sign_in() {
    let env = Env::new();
    let c = env.client();
    let v = c.get("/api/v1/version");
    assert_eq!(v.status, 200);
    assert!(v.json().str("version").is_some_and(|s| !s.is_empty()));
    assert_eq!(c.get("/api/v1/openapi.json").json().get("info").unwrap().str("version"), v.json().str("version"), "info.version is the build's");
    let r = c.get("/health/ready");
    assert_eq!((r.status, r.json().str("status").map(String::from)), (200, Some("ready".to_string())));
    assert_eq!(c.get("/health").status, 200);
}

#[test]
fn ready_answers_503_while_the_server_is_not_ready() {
    let env = Env::new();
    env.server.as_ref().unwrap().api().set_ready(false);
    let c = env.client();
    assert_eq!(c.get("/health/ready").status, 503);
    assert_eq!(c.get("/health").status, 200, "liveness is a different question");
    env.server.as_ref().unwrap().api().set_ready(true);
    assert_eq!(c.get("/health/ready").status, 200);
}

#[test]
fn llms_txt_names_the_doorway_the_catalogue_paging_and_idempotency() {
    let env = Env::new();
    let r = env.client().get("/llms.txt");
    assert_eq!(r.status, 200);
    let t = r.text();
    for word in ["/api/v1/", "/api/v1/problems", "/api/v1/whoami", "Idempotency-Key", "cursor", "page_size"] {
        assert!(t.contains(word), "llms.txt does not name {}", word);
    }
}

#[test]
fn whoami_says_who_a_token_is() {
    let env = Env::new();
    let d = env.token_client_scoped("dev1", "main", Level::Developer, &["read".to_string(), "create".to_string()]);
    let r = d.get("/api/v1/whoami");
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    assert_eq!(j.str("user"), Some("dev1"));
    assert_eq!(j.str("kind"), Some("token"));
    assert_eq!(j.str("db"), Some("main"));
    assert_eq!(j.str("role"), Some("developer"));
    assert_eq!(j.get("scopes"), Some(&auth::jx::arr_s(["read", "create"])));
    assert_eq!(j.get("rights"), Some(&auth::jx::arr_s(["read", "create"])), "the rights are the role's, narrowed to the scopes");
    assert!(j.str("expires_at").is_some(), "a token expires");
    let g = j.get("gates").unwrap();
    assert_eq!(g.get("api"), Some(&Json::Bool(true)));
    assert_eq!(g.get("api_enabled"), Some(&Json::Bool(true)));
    assert_eq!(g.get("ai"), Some(&Json::Bool(false)));
    assert!(j.get("quotas").unwrap().get("requests_per_minute").is_some());
}

#[test]
fn whoami_says_who_a_session_is_and_a_closed_gate_is_a_403_gate() {
    let env = Env::new();
    let mut c = env.client();
    c.sign_in_fully("dev1");
    let j = c.get("/api/v1/whoami?db=main").json();
    assert_eq!((j.str("kind"), j.str("user"), j.str("db"), j.str("role")), (Some("session"), Some("dev1"), Some("main"), Some("developer")));
    assert!(j.str("expires_at").is_some());
    let none = c.get("/api/v1/whoami").json();
    assert_eq!(none.get("db"), Some(&Json::Null));
    assert_eq!(c.get("/api/v1/whoami?db=nowhere").status, 404);
    // a token whose gate was closed afterwards is refused, on whoami too
    let d = env.token_client("dev2", Level::Developer);
    env.sys().set_api_enabled("main", false, "test", "local").unwrap();
    assert_gate(&d.get("/api/v1/whoami"), "api_enabled", "whoami with the database's API switch off");
    assert_eq!(env.client().get("/api/v1/whoami").status, 401);
}

#[test]
fn every_signed_in_answer_carries_the_rate_limit_headers_problems_included() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    for path in ["/api/v1/dbs", "/api/v1/dbs/main/files/nope/records", "/api/v1/whoami"] {
        let r = d.get(path);
        let policy = r.header("RateLimit-Policy").unwrap_or_else(|| panic!("{} {}: no RateLimit-Policy", path, r.status));
        let limit = r.header("RateLimit").unwrap_or_else(|| panic!("{} {}: no RateLimit", path, r.status));
        assert!(policy.starts_with("\"default\";q=") && policy.ends_with(";w=60"), "{}", policy);
        assert!(limit.starts_with("\"default\";r=") && limit.contains(";t="), "{}", limit);
    }
    // the remaining allowance falls as requests are made
    let n = |r: &Resp| -> u64 { r.header("RateLimit").unwrap().split(';').nth(1).unwrap().trim_start_matches("r=").parse().unwrap() };
    let (a, b) = (d.get("/api/v1/dbs"), d.get("/api/v1/dbs"));
    assert_eq!(n(&a), n(&b) + 1);
    assert!(env.client().get("/api/v1/dbs").header("RateLimit").is_none(), "an answer to nobody has no allowance to show");
}
