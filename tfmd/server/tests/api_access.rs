// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Token access is closed by default (the person's `api` flag and the database's `api_enabled`
//! switch, both off as delivered) and service users (no password, no sign-in, tokens only, an
//! owning person). Design: cleanroom/shared/api-access-design.md, gaps 1 and 2.

mod common;

use auth::jx::Get;
use auth::{Grant, Level, State};
use common::*;

fn session(env: &Env, user: &str) -> Client {
    let mut c = env.client();
    c.sign_in_fully(user);
    c
}

fn bearer(text: &str, env: &Env) -> Client {
    let mut c = env.client();
    c.bearer = Some(text.to_string());
    c
}

const NEW_TOKEN: &str = "{\"db\":\"main\",\"role\":\"developer\"}";

#[test]
fn both_switches_are_off_as_delivered_and_a_token_needs_both() {
    let env = Env::new();
    assert!(!env.sys().api_enabled("main"));
    assert!(!env.sys().user("dev1").unwrap().unwrap().api);
    let c = session(&env, "dev1");
    // Neither on: the person's flag is named first.
    let r = c.post("/api/v1/system/tokens", NEW_TOKEN);
    assert_gate(&r, "api", "neither switch is on");
    assert!(r.text().contains("api flag"), "{}", r.text());
    // The flag alone is not enough: the refusal now names the database's switch.
    env.sys().set_api("dev1", true, "test").unwrap();
    let r = c.post("/api/v1/system/tokens", NEW_TOKEN);
    assert_gate(&r, "api_enabled", "the flag alone");
    assert!(r.text().contains("api_enabled"), "{}", r.text());
    // The switch alone is not enough either.
    env.sys().set_api("dev1", false, "test").unwrap();
    env.sys().set_api_enabled("main", true, "test", "local").unwrap();
    assert_gate(&c.post("/api/v1/system/tokens", NEW_TOKEN), "api", "the switch alone");
    // Both on: allowed.
    env.sys().set_api("dev1", true, "test").unwrap();
    let r = c.post("/api/v1/system/tokens", NEW_TOKEN);
    assert_eq!(r.status, 201, "{}", r.text());
    // The command line refuses the same way, and an administrator makes a token for another person only when that person's flag is on.
    let a = env.elevated("admin1");
    let r = a.post("/api/v1/system/tokens", "{\"db\":\"main\",\"role\":\"user\",\"user\":\"user1\"}");
    assert_gate(&r, "api", "another person's flag is off");
}

#[test]
fn an_administrator_changes_the_flag_and_the_switch_through_the_api_and_it_is_audited() {
    let env = Env::new();
    // A person cannot turn on their own flag, nor a developer the database's switch.
    let dev = session(&env, "dev1");
    let r = dev.send("PATCH", "/api/v1/system/users/dev1", &[("X-CSRF-Token", "x")], Some("{\"api\":true}"));
    assert!(matches!(r.status, 403), "{}", r.text());
    let a = env.elevated("admin1");
    let patch = |path: &str, body: &str| a.send("PATCH", path, &[], Some(body));
    let r = patch("/api/v1/system/users/user1", "{\"api\":true}");
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().get("user").unwrap().boolean("api"), Some(true));
    let r = patch("/api/v1/dbs/main/settings", "{\"api_enabled\":true}");
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().boolean("api_enabled"), Some(true));
    assert_eq!(patch("/api/v1/dbs/main/settings", "{\"api_enabled\":\"yes\"}").status, 422);
    assert!(env.sys().api_enabled("main") && env.sys().user("user1").unwrap().unwrap().api);
    // The person sees both in their own standing.
    let me = session(&env, "user1").get("/api/v1/system/session/access").json();
    assert_eq!(me.boolean("api"), Some(true));
    assert_eq!(me.arr("databases").unwrap()[0].boolean("api_enabled"), Some(true));
    // Off again, and every change is an entry that says what it did.
    assert_eq!(patch("/api/v1/system/users/user1", "{\"api\":false}").status, 200);
    assert_eq!(patch("/api/v1/dbs/main/settings", "{\"api_enabled\":false}").status, 200);
    let entries = env.sys().journals().audit.entries(0, 100_000).unwrap();
    let said: Vec<String> = entries.iter().map(|(_, e)| String::from_utf8_lossy(e.after.as_deref().unwrap_or(b"")).into_owned()).collect();
    for want in ["api access on", "api access off", "api_enabled on", "api_enabled off"] {
        assert!(said.iter().any(|s| s.contains(want)), "no audit entry says {:?}", want);
    }
    assert!(entries.iter().any(|(_, e)| e.actor == "admin1 (elevated)" && String::from_utf8_lossy(e.after.as_deref().unwrap_or(b"")).contains("api access on")));
}

#[test]
fn turning_either_off_stops_existing_tokens_at_once_and_says_which_and_back_on_restores_them() {
    let env = Env::new();
    let t = env.token_client("dev1", Level::Developer);
    assert_eq!(t.get("/api/v1/dbs/main/files").status, 200);
    // The person's flag off.
    env.sys().set_api("dev1", false, "test").unwrap();
    let r = t.get("/api/v1/dbs/main/files");
    assert_gate(&r, "api", "the person's flag is off");
    assert!(r.text().contains("api flag"), "{}", r.text());
    // Nothing was deleted or revoked.
    let kept: Vec<_> = env.sys().tokens().unwrap().into_iter().filter(|k| k.user == "dev1").collect();
    assert_eq!(kept.len(), 1);
    assert!(!kept[0].revoked);
    env.sys().set_api("dev1", true, "test").unwrap();
    assert_eq!(t.get("/api/v1/dbs/main/files").status, 200, "back on: the same token works again");
    // The database's switch off.
    env.sys().set_api_enabled("main", false, "test", "local").unwrap();
    let r = t.get("/api/v1/dbs/main/files");
    assert_gate(&r, "api_enabled", "the database's switch is off");
    assert!(r.text().contains("api_enabled"), "{}", r.text());
    // A person's own session is not a token: the switches do not touch the studio.
    assert_eq!(session(&env, "dev1").get("/api/v1/dbs/main/files").status, 200);
    env.sys().set_api_enabled("main", true, "test", "local").unwrap();
    assert_eq!(t.get("/api/v1/dbs/main/files").status, 200);
    // Another database's switch does not matter.
    env.sys().set_api_enabled("other", false, "test", "local").unwrap();
    assert_eq!(t.get("/api/v1/dbs/main/files").status, 200);
}

#[test]
fn an_agent_token_needs_the_api_flag_as_well_as_the_ai_flag() {
    let env = Env::new();
    env.sys().set_ai("dev1", true, "test").unwrap();
    env.sys().set_ai_enabled("main", true, "test", "local").unwrap();
    let t = env.token_client("dev1", Level::Developer);
    let ping = |c: &Client| {
        let meta = r#"{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"tester","version":"1.2"},"io.modelcontextprotocol/clientCapabilities":{}}"#;
        let b = format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\",\"params\":{{\"_meta\":{}}}}}", meta);
        c.send("POST", "/mcp", &[("Accept", "application/json, text/event-stream"), ("MCP-Protocol-Version", "2026-07-28"), ("Mcp-Method", "tools/list")], Some(&b))
    };
    assert_eq!(ping(&t).status, 200, "ai and api both on");
    env.sys().set_api("dev1", false, "test").unwrap();
    let r = ping(&t);
    assert_gate(&r, "api", "mcp with the flag off");
    env.sys().set_api("dev1", true, "test").unwrap();
    env.sys().set_api_enabled("main", false, "test", "local").unwrap();
    assert_gate(&ping(&t), "api_enabled", "mcp with the switch off");
    // And api on without ai is still the ai refusal.
    env.sys().set_api_enabled("main", true, "test", "local").unwrap();
    env.sys().set_ai("dev1", false, "test").unwrap();
    assert_gate(&ping(&t), "ai", "the person's ai flag is off");
}

// ---- service users --------------------------------------------------------------------------------------

/// A service user `shop` owned by dev1, with a developer grant in main and both switches on.
fn shop(env: &Env) {
    env.sys().add_service_user("shop", "Web shop", "dev1", "test").unwrap();
    env.sys().set_grant("shop", "main", Some(Grant::new(Level::Developer)), "test").unwrap();
    env.api_on("shop", "main");
}

#[test]
fn a_service_user_is_made_by_an_elevated_admin_has_no_password_and_shows_its_kind() {
    let env = Env::new();
    // A person may not make one; an elevated admin may; an owner is needed and must be a person.
    let u = session(&env, "user1");
    assert_eq!(u.post("/api/v1/system/users", "{\"name\":\"shop\",\"service\":true,\"owner\":\"dev1\"}").status, 403);
    let a = env.elevated("admin1");
    let r = a.post("/api/v1/system/users", "{\"name\":\"shop\",\"service\":true}");
    assert_eq!((r.status, r.code()), (422, "user.invalid".to_string()), "{}", r.text());
    let r = a.post("/api/v1/system/users", "{\"name\":\"shop\",\"service\":true,\"owner\":\"nosuch\"}");
    assert_eq!(r.status, 422, "{}", r.text());
    let r = a.post("/api/v1/system/users", "{\"name\":\"shop\",\"service\":true,\"owner\":\"dev1\",\"password\":\"a-long-password-1\"}");
    assert_eq!(r.status, 422, "a service user has no password: {}", r.text());
    let r = a.post("/api/v1/system/users", "{\"name\":\"shop\",\"service\":true,\"owner\":\"dev1\",\"admin\":true}");
    assert_eq!(r.status, 422, "{}", r.text());
    let r = a.post("/api/v1/system/users", "{\"name\":\"shop\",\"display\":\"Web shop\",\"service\":true,\"owner\":\"dev1\"}");
    assert_eq!(r.status, 201, "{}", r.text());
    let j = r.json();
    assert!(!r.text().contains("one_time_password"), "{}", r.text());
    let user = j.get("user").unwrap();
    assert_eq!((user.str("kind"), user.str("owner"), user.boolean("api")), (Some("service"), Some("dev1"), Some(false)));
    // A service user cannot own one; neither can it be owned by a disabled person.
    let r = a.post("/api/v1/system/users", "{\"name\":\"shop2\",\"service\":true,\"owner\":\"shop\"}");
    assert_eq!(r.status, 422, "{}", r.text());
    // The users list shows the kind.
    let list = a.get("/api/v1/system/users").json();
    let kinds: Vec<(String, String)> = list.arr("items").unwrap().iter().map(|u| (u.str("name").unwrap().to_string(), u.str("kind").unwrap().to_string())).collect();
    assert!(kinds.contains(&("shop".to_string(), "service".to_string())) && kinds.contains(&("dev1".to_string(), "person".to_string())), "{:?}", kinds);
    // No password, no role, no second factor, ever.
    let r = a.send("PATCH", "/api/v1/system/users/shop", &[], Some("{\"reset_password\":true}"));
    assert_eq!(r.status, 422, "{}", r.text());
    let r = a.send("PATCH", "/api/v1/system/users/shop", &[], Some("{\"password\":\"a-long-password-1\"}"));
    assert_eq!(r.status, 422, "{}", r.text());
    let r = a.send("PATCH", "/api/v1/system/users/shop", &[], Some("{\"role\":\"admin\"}"));
    assert_eq!(r.status, 422, "{}", r.text());
    assert!(env.sys().set_totp("shop", &[1u8; 20], "test").is_err());
    assert!(!env.sys().user("shop").unwrap().unwrap().admin);
}

#[test]
fn a_service_user_never_signs_in_whatever_the_password_and_the_refusal_is_audited() {
    let env = Env::new();
    shop(&env);
    for pw in ["", "a-long-password-1", "shop", PW, "wmv_000000000000_x", "tfmd_000000000000_x"] {
        let mut c = env.client();
        let r = c.sign_in("shop", pw);
        assert_eq!((r.status, r.code()), (401, "auth.invalid_credentials".to_string()), "{:?}: {}", pw, r.text());
    }
    // The stored record holds no password hash to guess at.
    assert!(env.sys().user("shop").unwrap().unwrap().hash.is_empty());
    let entries = env.sys().journals().audit.entries(0, 100_000).unwrap();
    assert!(
        entries.iter().any(|(_, e)| e.actor == "shop" && e.action == journal::audit::Action::SignIn && String::from_utf8_lossy(e.after.as_deref().unwrap_or(b"")).contains("a service user never signs in")),
        "the refusal is an entry under the service user's own name"
    );
}

#[test]
fn a_service_user_holds_a_token_with_the_right_flags_and_grants_and_is_audited_under_its_own_name() {
    let env = Env::new();
    env.sys().add_service_user("shop", "", "dev1", "test").unwrap();
    env.sys().set_grant("shop", "main", Some(Grant::new(Level::Developer)), "test").unwrap();
    let a = env.elevated("admin1");
    // It needs the api flag like anyone.
    let r = a.post("/api/v1/system/tokens", "{\"db\":\"main\",\"role\":\"developer\",\"user\":\"shop\",\"scopes\":[\"create\",\"update\"],\"name\":\"orders\"}");
    assert_gate(&r, "api", "a service user without the flag");
    env.sys().set_api("shop", true, "test").unwrap();
    assert_gate(&a.post("/api/v1/system/tokens", "{\"db\":\"main\",\"role\":\"developer\",\"user\":\"shop\"}"), "api_enabled", "a database without the switch");
    env.sys().set_api_enabled("main", true, "test", "local").unwrap();
    // A longer lifetime than a person's: 730 days, not 731; a person's stops at 365.
    let r = a.post("/api/v1/system/tokens", "{\"db\":\"main\",\"role\":\"developer\",\"user\":\"shop\",\"days\":731}");
    assert_eq!((r.status, r.code()), (422, "token.not_acceptable".to_string()), "{}", r.text());
    assert_eq!(r.json().str("field"), Some("days"));
    assert!(r.text().contains("730"), "{}", r.text());
    let r = a.post("/api/v1/system/tokens", "{\"db\":\"main\",\"role\":\"user\",\"user\":\"user1\",\"days\":366}");
    assert_eq!(r.status, 422, "{}", r.text());
    assert!(r.text().contains("365"), "{}", r.text());
    let r = a.post("/api/v1/system/tokens", "{\"db\":\"main\",\"role\":\"developer\",\"user\":\"shop\",\"scopes\":[\"create\",\"update\"],\"name\":\"orders\",\"days\":730}");
    assert_eq!(r.status, 201, "{}", r.text());
    let (text, id) = (r.json().str("token").unwrap().to_string(), r.json().str("id").unwrap().to_string());
    assert_eq!(r.json().str("user"), Some("shop"));
    // The token works within the service user's own grants (a file it may not touch is refused).
    let dev = env.token_client("dev1", Level::Developer);
    make_described(&dev, "ORDERS", &[("NOTE", "text")]);
    let t = bearer(&text, &env);
    let r = t.put("/api/v1/dbs/main/files/ORDERS/records/o1", &[("If-None-Match", "*")], &recn(&[("NOTE", "first")]));
    assert_eq!(r.status, 201, "{}", r.text());
    let mut narrow = Grant::new(Level::Developer);
    narrow.files.insert("ORDERS".into(), auth::Rights::NONE);
    env.sys().set_grant("shop", "main", Some(narrow), "test").unwrap();
    assert_denied(&t.put("/api/v1/dbs/main/files/ORDERS/records/o2", &[("If-None-Match", "*")], &recn(&[("NOTE", "second")])), "grant", "a file the grant takes away");
    // Audit: the write is under "token <id> (shop)", and so is the creation's subject.
    let log = a.get("/api/v1/dbs/main/audit").text();
    assert!(log.contains(&format!("token {} (shop)", id)), "the record write names the service user: {}", log);
    let sys_entries = env.sys().journals().audit.entries(0, 100_000).unwrap();
    assert!(sys_entries.iter().any(|(_, e)| e.record_id == id.as_bytes() && e.actor == "admin1 (elevated)"), "creation is audited under the admin");
    // A service token never administers: it is a token like any other.
    assert_denied(&t.get("/api/v1/system/users"), "role", "a service token never administers");
}

#[test]
fn a_service_user_is_disabled_with_its_owner_unless_reassigned_first_and_survives_a_reassignment() {
    let env = Env::new();
    shop(&env);
    env.sys().add_service_user("batch", "", "dev1", "test").unwrap();
    env.sys().set_grant("batch", "main", Some(Grant::new(Level::Developer)), "test").unwrap();
    env.api_on("batch", "main");
    let t = env.token_client("shop", Level::Developer);
    let b = env.token_client("batch", Level::Developer);
    assert_eq!(t.get("/api/v1/dbs/main/files").status, 200);
    // Hand `batch` to dev2 first, then lock dev1: batch carries on, shop is disabled.
    env.sys().set_owner("batch", "dev2", "test", "local").unwrap();
    env.sys().set_locked("dev1", true, "test").unwrap();
    assert_eq!(env.sys().user("shop").unwrap().unwrap().state, State::Locked);
    assert_eq!(env.sys().user("batch").unwrap().unwrap().state, State::Active);
    assert_eq!(b.get("/api/v1/dbs/main/files").status, 200, "reassigned in time");
    let r = t.get("/api/v1/dbs/main/files");
    assert_gate(&r, "api", "a service user whose owner is locked");
    assert!(r.text().contains("owner"), "{}", r.text());
    // The tokens were kept, not deleted.
    assert!(env.sys().tokens().unwrap().iter().filter(|k| k.user == "shop").all(|k| !k.revoked));
    // It stays disabled when the owner is unlocked; unlocking it under a disabled owner is refused.
    env.sys().set_locked("dev1", false, "test").unwrap();
    assert_eq!(env.sys().user("shop").unwrap().unwrap().state, State::Locked);
    env.sys().set_locked("dev1", true, "test").unwrap();
    let e = env.sys().set_locked("shop", false, "test").unwrap_err();
    assert!(e.to_lowercase().contains("another person first"), "{}", e);
    // An administrator hands it over and unlocks it: the same token works again.
    assert!(env.sys().set_owner("shop", "dev1", "test", "local").is_err(), "a locked person cannot own one");
    env.sys().set_owner("shop", "dev2", "test", "local").unwrap();
    env.sys().set_locked("shop", false, "test").unwrap();
    assert_eq!(t.get("/api/v1/dbs/main/files").status, 200);
    // The same through the API, and removing the owner disables too.
    let a = env.elevated("admin1");
    assert_eq!(a.send("PATCH", "/api/v1/system/users/dev2", &[], Some("{\"locked\":true}")).status, 200);
    assert_gate(&t.get("/api/v1/dbs/main/files"), "api", "shop with its owner locked");
    assert_gate(&b.get("/api/v1/dbs/main/files"), "api", "batch with its owner locked");
    let r = a.send("PATCH", "/api/v1/system/users/shop", &[], Some("{\"owner\":\"user1\",\"locked\":false}"));
    assert_eq!(r.status, 200, "one request hands it over and enables it: {}", r.text());
    assert_eq!(t.get("/api/v1/dbs/main/files").status, 200);
    assert_eq!(a.delete("/api/v1/system/users/user1", &[]).status, 204);
    assert_eq!(env.sys().user("shop").unwrap().unwrap().state, State::Locked, "removing the owner disables it");
    assert_gate(&t.get("/api/v1/dbs/main/files"), "api", "shop with its owner removed");
    // Each disablement is an entry naming the owner.
    let entries = env.sys().journals().audit.entries(0, 100_000).unwrap();
    assert!(entries.iter().any(|(_, e)| e.record_id == b"shop" && String::from_utf8_lossy(e.after.as_deref().unwrap_or(b"")).contains("service user disabled: its owner dev1 was locked")));
    assert!(entries.iter().any(|(_, e)| e.record_id == b"shop" && String::from_utf8_lossy(e.after.as_deref().unwrap_or(b"")).contains("its owner user1 was removed")));
}

