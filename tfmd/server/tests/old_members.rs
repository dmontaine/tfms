// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Every member that V1 renamed is refused, naming its new name, wherever it can be sent: never silently ignored
//! (interface-step.md 11a).  The job's own members are in jobs_schedule.rs; the settings' in roles.rs.

mod common;

use auth::jx::Get;
use common::*;

fn names(r: &Resp, new: &str) {
    assert!(r.status == 400 || r.status == 422, "{}", r.text());
    assert!(r.json().str("detail").unwrap_or("").contains(new) || r.text().contains(new), "the answer names {}: {}", new, r.text());
}

#[test]
fn an_old_member_is_refused_naming_the_new_one_in_every_body() {
    let env = Env::new();
    let admin = env.elevated("admin1");
    // a user's `tier` is `role`
    names(&admin.patch("/api/v1/system/users/dev2", &[], r#"{"tier":"admin"}"#), "role");
    // a grant's `tier`, a new user's `tier`, a token's `tier`
    names(&admin.put("/api/v1/system/users/dev2/grants/main", &[], r#"{"tier":"developer"}"#), "role");
    names(&admin.post("/api/v1/system/users", r#"{"name":"zed","tier":"admin"}"#), "role");
    // an audience's `tiers` is `roles` (the body is read before anything else about the app)
    names(&admin.put("/api/v1/dbs/main/apps/sales/audience", &[], r#"{"tiers":["user"]}"#), "roles");
    // the AI limits' `timeout_secs` is `timeout_seconds`
    names(&admin.patch("/api/v1/system/ai/limits", &[], r#"{"timeout_secs":20}"#), "timeout_seconds");
    // the settings' `*_secs` names
    names(&admin.patch("/api/v1/system/settings", &[], r#"{"elevate_window_secs":600}"#), "elevate_window_seconds");
    // a lock request's `wait_ms`, a call's `time_ms`
    let dev = env.token_client("dev1", auth::Level::Developer);
    names(&dev.post("/api/v1/dbs/main/locks", r#"{"file":"F","id":"1","wait_ms":100}"#), "wait_seconds");
    // nothing of that was applied: the user is still not an admin
    assert!(!env.sys().user("dev2").unwrap().unwrap().admin);
}
