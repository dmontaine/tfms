// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Interface step V3, part 5: the change feed (`GET /dbs/{db}/changes?since=`), its retention (`changes_keep`, `410 changes.gap`) and
//! its live tail.

mod common;

use auth::jx::Get;
use auth::{Grant, Level, Rights};
use common::*;
use std::time::Duration;
use text::json::Json;

const DB: &str = "/api/v1/dbs/main";

fn put(d: &Client, file: &str, id: &str, v: &str) -> Resp {
    d.put(&format!("{}/files/{}/records/{}", DB, file, id), &[("If-None-Match", "*")], &recn(&[("A", v)]))
}

#[test]
fn the_feed_lists_the_changes_after_a_number_in_order_and_next_continues_it() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    make_described(&d, "f", &[("A", "text")]);
    let before = head(&d);
    let a = put(&d, "f", "a", "1");
    put(&d, "f", "b", "2");
    let etag = a.header("etag").unwrap().to_string();
    assert_eq!(d.patch(&format!("{}/files/f/records/a", DB), &[("If-Match", &etag)], &recn(&[("A", "1b")])).status, 200);
    let tag_b = d.get(&format!("{}/files/f/records/b", DB)).header("etag").unwrap().to_string();
    assert_eq!(d.delete(&format!("{}/files/f/records/b", DB), &[("If-Match", &tag_b)]).status, 204);
    let r = d.get(&format!("{}/changes?since={}", DB, before));
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    let items = j.arr("items").unwrap();
    let words: Vec<String> = items.iter().map(|i| format!("{}:{}:{}", i.str("file").unwrap(), i.str("id").unwrap(), i.str("action").unwrap())).collect();
    assert_eq!(words, vec!["f:a:write", "f:b:write", "f:a:write", "f:b:delete"]);
    let seqs: Vec<u64> = items.iter().map(|i| i.num("seq").unwrap()).collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]) && seqs[0] > before, "{:?}", seqs);
    assert!(items[0].str("at").is_some());
    assert_eq!(items[0].str("etag"), Some(a.header("etag").unwrap()), "the ETag of the record as the caller sees it");
    assert_eq!(items[3].get("etag"), Some(&Json::Null), "a delete has none");
    // F1: since is exclusive; an up-to-date caller gets an empty page whose next is null, and polls again with the last seq it read
    assert_eq!(j.get("next"), Some(&Json::Null), "the last page has no next");
    let last = *seqs.last().unwrap();
    let more = d.get(&format!("{}/changes?since={}", DB, last)).json();
    assert_eq!((more.arr("items").unwrap().len(), more.get("next")), (0, Some(&Json::Null)));
    put(&d, "f", "c", "3");
    let more = d.get(&format!("{}/changes?since={}", DB, last)).json();
    assert_eq!(more.arr("items").unwrap().len(), 1);
}

/// F2: paging with `next` as `cursor` and a `Link` header, to the same changes, ending with a null `next` and no `Link`.
/// F3: `?file=` keeps one file's changes; an unknown file is 404.  F4: bad input before the gap.
#[test]
fn the_feed_pages_with_a_cursor_and_a_link_filters_by_file_and_refuses_bad_input_before_the_gap() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    make_described(&d, "f", &[("A", "text")]);
    make_described(&d, "g", &[("A", "text")]);
    let before = head(&d);
    for i in 0..6 {
        put(&d, if i % 2 == 0 { "f" } else { "g" }, &format!("r{}", i), "v");
    }
    let all: Vec<String> = d.get(&format!("{}/changes?since={}", DB, before)).json().arr("items").unwrap().iter().map(|i| i.str("id").unwrap().to_string()).collect();
    assert_eq!(all.len(), 6);
    let mut walked = Vec::new();
    let mut url = format!("{}/changes?since={}&page_size=2", DB, before);
    let mut pages = 0;
    loop {
        let r = d.get(&url);
        assert_eq!(r.status, 200, "{}", r.text());
        let j = r.json();
        walked.extend(j.arr("items").unwrap().iter().map(|i| i.str("id").unwrap().to_string()));
        pages += 1;
        match j.str("next") {
            Some(n) => {
                let link = r.header("link").expect("a page with a next has a Link");
                assert!(link.contains("rel=\"next\"") && link.contains(n), "{}", link);
                url = format!("{}/changes?since={}&page_size=2&cursor={}", DB, before, n);
            }
            None => {
                assert!(r.header("link").is_none(), "the last page has no Link");
                break;
            }
        }
    }
    assert_eq!((pages, walked), (3, all));
    // F3
    let only: Vec<(String, String)> = d.get(&format!("{}/changes?since={}&file=g", DB, before)).json().arr("items").unwrap().iter().map(|i| (i.str("file").unwrap().to_string(), i.str("id").unwrap().to_string())).collect();
    assert_eq!(only, vec![("g".to_string(), "r1".to_string()), ("g".to_string(), "r3".to_string()), ("g".to_string(), "r5".to_string())]);
    assert_eq!(d.get(&format!("{}/changes?file=nope", DB)).code(), "file.not_found");
    // F5: the tail takes the same filter
    let mut s = Sse::open(&d, &format!("{}/changes?file=g", DB), None);
    put(&d, "f", "x1", "v");
    put(&d, "g", "x2", "v");
    let e = s.next(Duration::from_secs(5)).expect("an event");
    assert_eq!(text::json::parse(&e.data).unwrap().str("id"), Some("x2"), "f's change was not told on a tail of g");
    // F4: with a gap in reach, bad input is refused first
    env.sys().set_db_setting("main", "changes_keep", "10", "test", "local").unwrap();
    for i in 0..15 {
        put(&d, "f", &format!("k{}", i), "v");
    }
    assert_eq!(d.get(&format!("{}/changes?since=0&page_size=5000", DB)).code(), "request.invalid");
    assert_eq!(d.get(&format!("{}/changes?since=0&page_size=5", DB)).code(), "changes.gap");
    assert_eq!(d.get(&format!("{}/changes?since=0&file=nope", DB)).code(), "file.not_found");
}

/// The last change number of the feed (0 when there is none).
fn head(d: &Client) -> u64 {
    let mut since = 0;
    loop {
        let j = d.get(&format!("{}/changes?since={}&page_size=1000", DB, since)).json();
        match j.arr("items").unwrap().last().and_then(|i| i.num("seq")) {
            Some(s) if j.str("next").is_some() => since = s,
            Some(s) => return s,
            None => return since,
        }
    }
}

#[test]
fn the_feed_shows_only_what_the_caller_may_read_and_a_user_needs_raw_reading() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    make_described(&d, "open", &[("A", "text")]);
    make_described(&d, "closed", &[("A", "text")]);
    let before = head(&d);
    put(&d, "open", "o1", "x");
    put(&d, "closed", "c1", "y");
    let mut g = Grant::new(Level::Developer);
    g.files.insert("open".into(), Rights::of(&[auth::Right::Read]));
    env.sys().set_grant("dev2", "main", Some(g), "test").unwrap();
    let other = env.token_client("dev2", Level::Developer);
    let items = other.get(&format!("{}/changes?since={}", DB, before)).json();
    let files: Vec<&str> = items.arr("items").unwrap().iter().map(|i| i.str("file").unwrap()).collect();
    assert_eq!(files, vec!["open"], "a file the caller may not read is not told");
    let u = env.token_client("user1", Level::User);
    assert_denied(&u.get(&format!("{}/changes", DB)), "gate", "a user reading raw records while users_read_raw is off");
}

#[test]
fn an_older_since_than_the_retention_is_410_changes_gap_and_the_setting_is_a_database_setting() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    make_described(&d, "f", &[("A", "text")]);
    env.sys().set_db_setting("main", "changes_keep", "10", "test", "local").unwrap();
    assert!(env.sys().set_db_setting("main", "changes_keep", "9", "test", "local").is_err(), "at least 10");
    for i in 0..15 {
        assert_eq!(put(&d, "f", &format!("r{}", i), "v").status, 201);
    }
    let r = d.get(&format!("{}/changes?since=0", DB));
    assert_eq!((r.status, r.code()), (410, "changes.gap".to_string()), "{}", r.text());
    // from the newest it is fine, and with no since the feed starts at the oldest it keeps
    let newest = d.get(&format!("{}/changes", DB)).json();
    assert_eq!(newest.arr("items").unwrap().len() <= 10, true);
    let again = d.get(&format!("{}/changes?since={}", DB, newest.arr("items").unwrap().last().unwrap().num("seq").unwrap()));
    assert_eq!(again.status, 200);
    let sse = env.token_client("dev2", Level::Developer);
    let s = Sse::open(&sse, &format!("{}/changes?since=0", DB), None);
    assert_eq!(s.status, 410, "a gap is a problem answered before the stream starts");
}

#[test]
fn the_live_tail_tells_each_change_as_a_record_event_and_resumes_by_last_event_id() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    make_described(&d, "f", &[("A", "text")]);
    let mut s = Sse::open(&d, &format!("{}/changes", DB), None);
    assert_eq!(s.status, 200);
    put(&d, "f", "live1", "x");
    let e = s.next(Duration::from_secs(5)).expect("an event");
    assert_eq!(e.name, "record");
    let j = text::json::parse(&e.data).unwrap();
    assert_eq!((j.str("file"), j.str("id"), j.str("action")), (Some("f"), Some("live1"), Some("write")));
    assert_eq!(e.id.as_deref(), Some(j.num("seq").unwrap().to_string().as_str()), "the event id is the sequence number");
    let last = e.id.unwrap();
    put(&d, "f", "live2", "y");
    put(&d, "f", "live3", "z");
    // a new connection resumes after the last event it saw
    let mut s2 = Sse::open(&d, &format!("{}/changes", DB), Some(&last));
    let ids: Vec<String> = (0..2).map(|_| text::json::parse(&s2.next(Duration::from_secs(5)).expect("a resumed event").data).unwrap().str("id").unwrap().to_string()).collect();
    assert_eq!(ids, vec!["live2", "live3"]);
}
