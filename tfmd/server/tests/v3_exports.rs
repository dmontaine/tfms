// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Interface step V3, part 6: streamed exports (CSV and NDJSON from one snapshot, the closing line).

mod common;

use auth::jx::Get;
use auth::Level;
use common::*;
use text::json::{self, Json};

const DB: &str = "/api/v1/dbs/main";

/// The body of a chunked answer, put together; None when the chunks do not end properly (the stream was cut short).
fn dechunk(body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut i = 0;
    loop {
        let line_end = body[i..].windows(2).position(|w| w == b"\r\n")? + i;
        let n = usize::from_str_radix(std::str::from_utf8(&body[i..line_end]).ok()?.trim(), 16).ok()?;
        i = line_end + 2;
        if n == 0 {
            return Some(out);
        }
        out.extend_from_slice(body.get(i..i + n)?);
        i += n;
        if body.get(i..i + 2)? != b"\r\n" {
            return None;
        }
        i += 2;
    }
}

fn setup(n: usize) -> (Env, Client) {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    make_described(&d, "f", &[("A", "text"), ("B", "text")]);
    let items: Vec<String> = (0..n).map(|i| format!("{{\"op\":\"put\",\"file\":\"f\",\"id\":\"r{:04}\",\"fields\":{{\"A\":\"a{}\",\"B\":\"has, comma {}\"}}}}", i, i, i)).collect();
    for part in items.chunks(1000) {
        let r = d.post(&format!("{}/batch", DB), &format!("{{\"items\":[{}]}}", part.join(",")));
        assert_eq!(r.status, 200, "{}", &r.text()[..r.text().len().min(300)]);
    }
    (env, d)
}

#[test]
fn ndjson_is_one_record_a_line_from_one_snapshot_and_ends_with_the_closing_line() {
    let (_env, d) = setup(1200);
    let r = d.send("GET", &format!("{}/files/f/records", DB), &[("Accept", "application/x-ndjson")], None);
    assert_eq!(r.status, 200);
    assert_eq!(r.header("Transfer-Encoding"), Some("chunked"));
    assert_eq!(r.header("Vary"), Some("Accept"));
    assert!(r.header("Content-Type").unwrap().starts_with("application/x-ndjson"));
    let body = String::from_utf8(dechunk(&r.body).expect("well-formed chunks")).unwrap();
    let lines: Vec<&str> = body.lines().collect();
    assert_eq!(lines.len(), 1201, "every record (no paging: more than a page of 1,000) and the closing line");
    let first = json::parse(lines[0]).unwrap();
    assert_eq!((first.str("id"), first.get("fields").unwrap().str("A")), (Some("r0000"), Some("a0")));
    assert!(first.str("etag").is_some());
    let last = json::parse(lines[1200]).unwrap();
    assert_eq!(last.str("end"), Some("complete"));
    assert_eq!(last.num("count"), Some(1200));
}

#[test]
fn csv_is_a_header_a_row_a_record_and_a_closing_line_and_where_and_fields_narrow_it() {
    let (_env, d) = setup(30);
    let r = d.send("GET", &format!("{}/files/f/records?fields=B", DB), &[("Accept", "text/csv")], None);
    assert_eq!(r.status, 200);
    assert_eq!(r.header("Vary"), Some("Accept"));
    let body = String::from_utf8(dechunk(&r.body).unwrap()).unwrap();
    let lines: Vec<&str> = body.split("\r\n").filter(|l| !l.is_empty()).collect();
    assert_eq!(lines[0], "id,B");
    assert_eq!(lines[1], "r0000,\"has, comma 0\"");
    assert_eq!(*lines.last().unwrap(), "#end,complete,30");
    assert_eq!(lines.len(), 32);
    let w = d.send("GET", &format!("{}/files/f/records?where=A%20%3D%20%22a7%22", DB), &[("Accept", "application/x-ndjson")], None);
    let body = String::from_utf8(dechunk(&w.body).unwrap()).unwrap();
    let lines: Vec<&str> = body.lines().collect();
    assert_eq!(lines.len(), 2, "{}", body);
    assert_eq!(json::parse(lines[0]).unwrap().str("id"), Some("r0007"));
    assert_eq!(json::parse(lines[1]).unwrap().num("count"), Some(1));
}

#[test]
fn json_is_still_the_default_and_an_accept_the_route_cannot_answer_is_406() {
    let (_env, d) = setup(3);
    for accept in ["application/json", "*/*", "text/html, */*;q=0.8"] {
        let r = d.send("GET", &format!("{}/files/f/records", DB), &[("Accept", accept)], None);
        assert_eq!(r.status, 200, "{}", accept);
        assert_eq!(r.json().arr("items").unwrap().len(), 3);
        assert_eq!(r.header("Vary"), Some("Accept"));
    }
    let r = d.send("GET", &format!("{}/files/f/records", DB), &[("Accept", "application/xml")], None);
    assert_eq!(r.status, 406, "{}", r.text());
    assert!(matches!(r.json(), Json::Obj(_)) && r.json().str("code").is_some());
}

#[test]
fn a_sensitive_file_is_audited_per_record_and_a_file_the_caller_may_not_read_is_refused() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    make_described(&d, "s", &[("A", "text")]);
    let admin = env.elevated("admin1");
    assert_eq!(admin.patch(&format!("{}/files/s", DB), &[], "{\"sensitive\":true}").status, 200);
    d.put(&format!("{}/files/s/records/x", DB), &[("If-None-Match", "*")], &recn(&[("A", "1")]));
    let r = d.send("GET", &format!("{}/files/s/records", DB), &[("Accept", "text/csv")], None);
    let body = String::from_utf8(dechunk(&r.body).unwrap()).unwrap();
    assert!(body.contains("x,1\r\n#end,complete,1"), "{}", body);
    let audit = admin.get(&format!("{}/audit?file=s", DB)).text();
    assert!(audit.contains("\"read\""), "the export of a sensitive file is a read of each record: {}", audit);
    let u = env.token_client("user1", Level::User);
    assert_denied(&u.send("GET", &format!("{}/files/s/records", DB), &[("Accept", "text/csv")], None), "gate", "a user exporting while users_read_raw is off");
}
