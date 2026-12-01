// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Interface step V3, part 3: `Idempotency-Key` on every non-read POST.

mod common;

use auth::jx::Get;
use auth::Level;
use common::*;

const DB: &str = "/api/v1/dbs/main";

fn keyed(c: &Client, path: &str, key: &str, body: &str) -> Resp {
    c.send("POST", path, &[("Idempotency-Key", key), ("Content-Type", "application/json")], Some(body))
}

#[test]
fn a_repeat_with_the_same_key_answers_the_first_answer_and_writes_once() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    make_described(&d, "f", &[("A", "text")]);
    let path = format!("{}/files/f/records", DB);
    let first = keyed(&d, &path, "k-1", &recn(&[("A", "x")]));
    assert_eq!(first.status, 201, "{}", first.text());
    assert!(first.header("Idempotent-Replayed").is_none());
    let again = keyed(&d, &path, "k-1", &recn(&[("A", "x")]));
    assert_eq!(again.status, 201);
    assert_eq!(again.header("Idempotent-Replayed"), Some("true"));
    assert_eq!(again.text(), first.text(), "the first answer, as it was");
    assert_eq!(again.header("Location"), first.header("Location"));
    assert_eq!(d.get(&path).json().arr("items").unwrap().len(), 1, "the record was made once");
    // another key is another request
    assert_eq!(keyed(&d, &path, "k-2", &recn(&[("A", "x")])).status, 201);
    assert_eq!(d.get(&path).json().arr("items").unwrap().len(), 2);
    // no key: every request is its own
    assert_eq!(d.post(&path, &recn(&[("A", "x")])).status, 201);
}

#[test]
fn the_same_key_with_another_body_or_route_is_a_mismatch() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    make_described(&d, "f", &[("A", "text")]);
    make_described(&d, "g", &[("A", "text")]);
    let path = format!("{}/files/f/records", DB);
    assert_eq!(keyed(&d, &path, "k", &recn(&[("A", "x")])).status, 201);
    let r = keyed(&d, &path, "k", &recn(&[("A", "different")]));
    assert_eq!((r.status, r.code()), (422, "idempotency.mismatch".to_string()), "{}", r.text());
    let r = keyed(&d, &format!("{}/files/g/records", DB), "k", &recn(&[("A", "x")]));
    assert_eq!((r.status, r.code()), (422, "idempotency.mismatch".to_string()), "{}", r.text());
    assert_eq!(d.get(&path).json().arr("items").unwrap().len(), 1);
}

#[test]
fn a_key_is_bound_to_the_credential() {
    let env = Env::new();
    let a = env.token_client("dev1", Level::Developer);
    let b = env.token_client("dev2", Level::Developer);
    make_described(&a, "f", &[("A", "text")]);
    let path = format!("{}/files/f/records", DB);
    assert_eq!(keyed(&a, &path, "same", &recn(&[("A", "x")])).status, 201);
    let other = keyed(&b, &path, "same", &recn(&[("A", "y")]));
    assert_eq!(other.status, 201, "another credential's key is its own: {}", other.text());
    assert!(other.header("Idempotent-Replayed").is_none());
    assert_eq!(a.get(&path).json().arr("items").unwrap().len(), 2);
}

#[test]
fn a_failure_is_replayed_too_and_a_read_is_not_keyed() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    make_described(&d, "f", &[("A", "text")]);
    let bad = format!("{}/files/f/records", DB);
    let r1 = keyed(&d, &bad, "bad", "{\"fields\":{\"NOPE\":\"x\"}}");
    assert_eq!((r1.status, r1.code()), (422, "field.unknown".to_string()));
    let r2 = keyed(&d, &bad, "bad", "{\"fields\":{\"NOPE\":\"x\"}}");
    assert_eq!((r2.status, r2.header("Idempotent-Replayed")), (422, Some("true")));
    // a query is a POST that only reads: the key is ignored
    let q = keyed(&d, &format!("{}/query", DB), "q", "{\"sentence\":\"LIST f\"}");
    let q2 = keyed(&d, &format!("{}/query", DB), "q", "{\"sentence\":\"LIST f\"}");
    assert!(q.header("Idempotent-Replayed").is_none() && q2.header("Idempotent-Replayed").is_none());
    // a key that is not a key
    assert_eq!(keyed(&d, &bad, "has space", &recn(&[("A", "x")])).status, 400);
}

#[test]
fn a_batch_with_a_key_is_applied_once_and_the_key_survives_a_restart() {
    let mut env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    make_described(&d, "f", &[("A", "text")]);
    let batch = format!("{}/batch", DB);
    let body = "{\"items\":[{\"op\":\"put\",\"file\":\"f\",\"id\":\"b1\",\"fields\":{\"A\":\"1\"}}]}";
    let first = keyed(&d, &batch, "restart-key", body);
    assert_eq!(first.status, 200, "{}", first.text());
    // the token is the same after a restart (tokens are stored); sessions are not
    let token = d.bearer.clone().unwrap();
    env.restart();
    let mut d2 = env.client();
    d2.bearer = Some(token);
    let again = keyed(&d2, &batch, "restart-key", body);
    assert_eq!(again.status, 200, "{}", again.text());
    assert_eq!(again.header("Idempotent-Replayed"), Some("true"), "the key was kept through the restart");
    assert_eq!(again.text(), first.text());
}
