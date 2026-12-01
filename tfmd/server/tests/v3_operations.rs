// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Interface step V3, part 4: operations (`Prefer: respond-async` -> 202, the operation document, cancel).

mod common;

use auth::jx::Get;
use auth::Level;
use common::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use text::json::Json;

const DB: &str = "/api/v1/dbs/main";

fn wait_for(c: &Client, loc: &str, states: &[&str]) -> Json {
    let t0 = Instant::now();
    loop {
        let r = c.get(loc);
        assert_eq!(r.status, 200, "{}", r.text());
        let j = r.json();
        if states.contains(&j.str("state").unwrap_or("")) {
            return j;
        }
        assert!(t0.elapsed() < Duration::from_secs(20), "the operation stayed {:?}", j.str("state"));
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn prefer_respond_async_answers_202_with_the_operation_and_without_it_the_route_stays_synchronous() {
    let env = Env::new();
    let a = env.elevated("admin1");
    // synchronous as before
    let sync = a.get(&format!("{}/audit/verify", DB));
    assert_eq!(sync.status, 200, "{}", sync.text());
    let r = a.send("GET", &format!("{}/audit/verify", DB), &[("Prefer", "respond-async")], None);
    assert_eq!(r.status, 202, "{}", r.text());
    let loc = r.header("Location").expect("Location").to_string();
    assert!(loc.starts_with("/api/v1/dbs/main/operations/"), "{}", loc);
    let first = r.json();
    assert_eq!(first.str("kind"), Some("audit_verify"));
    assert!(["queued", "running", "succeeded"].contains(&first.str("state").unwrap()));
    assert!(first.get("progress").unwrap().get("total").is_some());
    let done = wait_for(&a, &loc, &["succeeded", "failed"]);
    assert_eq!(done.str("state"), Some("succeeded"), "{}", done.to_text());
    assert!(done.str("finished_at").is_some() && done.str("started_at").is_some());
    assert_eq!(done.get("result").unwrap().str("head"), sync.json().str("head"), "the result is what the synchronous route answers");
    assert_eq!(done.get("progress").unwrap().num("done"), done.get("progress").unwrap().num("total"));
    // somebody else's operation is not found
    let d = env.token_client("dev1", Level::Developer);
    let other = d.get(&loc);
    assert_eq!((other.status, other.code()), (404, "operation.not_found".to_string()), "{}", other.text());
    // a finished one cannot be cancelled
    let c = a.post(&format!("{}/cancel", loc), "{}");
    assert_eq!((c.status, c.code()), (409, "operation.finished".to_string()), "{}", c.text());
    // an access refusal is answered at once, not as an operation
    let denied = d.send("GET", &format!("{}/audit/verify", DB), &[("Prefer", "respond-async")], None);
    assert_eq!(denied.status, 403);
}

#[test]
fn a_request_that_fails_at_once_is_answered_as_its_problem_not_as_an_operation() {
    let env = Env::new();
    let a = env.elevated("admin1");
    let r = a.send("POST", &format!("{}/deployments/99/promote", DB), &[("Prefer", "respond-async"), ("Content-Type", "application/json")], Some("{}"));
    assert_eq!((r.status, r.code()), (404, "deployment.not_found".to_string()), "{}", r.text());
    assert!(r.header("Location").is_none());
}

#[test]
fn a_running_operation_is_cancelled_and_stays_cancelled() {
    let release = Arc::new(AtomicBool::new(false));
    let hold = release.clone();
    let env = Env::with(Opts {
        cfg: Box::new(move |c| {
            let h = hold.clone();
            c.api.test_hook = Some(Arc::new(move |what: &str| {
                if what == "operation.start" {
                    let t0 = Instant::now();
                    while !h.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(20) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
            }));
        }),
        ..Opts::default()
    });
    let a = env.elevated("admin1");
    let r = a.send("GET", &format!("{}/audit/verify", DB), &[("Prefer", "respond-async")], None);
    assert_eq!(r.status, 202);
    let loc = r.header("Location").unwrap().to_string();
    let running = wait_for(&a, &loc, &["running"]);
    assert!(running.str("started_at").is_some() && running.get("finished_at") == Some(&Json::Null));
    let c = a.post(&format!("{}/cancel", loc), "{}");
    assert_eq!(c.status, 200, "{}", c.text());
    assert_eq!(c.json().str("state"), Some("cancelled"));
    release.store(true, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(400));
    let after = a.get(&loc).json();
    assert_eq!(after.str("state"), Some("cancelled"), "the work finishing does not undo the cancel: {}", after.to_text());
    assert!(after.get("result").is_none());
    // cancelling again: it is finished
    assert_eq!(a.post(&format!("{}/cancel", loc), "{}").code(), "operation.finished");
    assert_eq!(a.get(&format!("{}/operations/nosuch", DB)).code(), "operation.not_found");
}

#[test]
fn a_route_that_is_not_long_ignores_the_preference() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    let r = d.send("GET", &format!("{}/files", DB), &[("Prefer", "respond-async")], None);
    assert_eq!(r.status, 200);
}
