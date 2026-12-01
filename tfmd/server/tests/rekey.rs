// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd key rekey DB` seen through the running server (rotation step R2a, key-rotation-names.md sections 15-16): the write hold of phase 1
//! (`409 backup.busy` with a `Retry-After`, reads go on), the same database served after the swap under its new keys (values stored as
//! `e3:2:`, the clinician still reads them in clear, the clerk still sees the mask), every record ETag changed at the root switch (row 54, N25),
//! a client's old ETag refused, and a new write sealed under the new generation.

mod common;

use auth::jx::Get;
use auth::{Grant, Level};
use common::*;
use text::json::Json;

const FILES: &str = "/api/v1/dbs/main/files";

fn jstr(s: &str) -> String {
    Json::Str(s.to_string()).to_text()
}

fn body(pairs: &[(&str, &str)]) -> String {
    let f: Vec<String> = pairs.iter().map(|(k, v)| format!("{}:{}", jstr(k), jstr(v))).collect();
    format!("{{\"fields\":{{{}}}}}", f.join(","))
}

fn val(r: &Resp, name: &str) -> String {
    r.json().get("fields").and_then(|f| f.str(name)).unwrap_or("<none>").to_string()
}

#[test]
fn a_database_is_served_under_new_keys_after_a_rekey_and_refuses_writes_while_its_files_are_rebuilt() {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    let r = d.post(FILES, "{\"name\":\"pat\"}");
    assert_eq!(r.status, 201, "{}", r.text());
    for (i, n) in ["NAME", "DX"].iter().enumerate() {
        let b = format!("{{\"op\":\"define_field\",\"file\":\"pat\",\"name\":{},\"pos\":{},\"type\":\"text\"}}", jstr(n), i + 1);
        assert_eq!(d.post("/api/v1/dbs/main/catalog/changes", &b).status, 200);
    }
    let admin = env.elevated("admin2");
    assert_eq!(admin.send("PATCH", &format!("{}/pat", FILES), &[], Some("{\"encrypted\":[\"DX\"]}")).status, 200);
    let mut g = Grant::new(Level::Developer);
    g.decrypt.insert("pat".into(), vec![2]);
    env.sys().add_user("clin", "", PW, false, false, "test").unwrap();
    env.sys().set_grant("clin", "main", Some(g), "test").unwrap();
    env.sys().set_grant("user1", "main", Some(Grant::new(Level::Developer)), "test").unwrap();
    let clin = env.token_client("clin", Level::Developer);
    let clerk = env.token_client("user1", Level::Developer);
    let p1 = format!("{}/pat/records/p1", FILES);
    let r = clin.put(&p1, &[("If-None-Match", "*")], &body(&[("NAME", "Smith"), ("DX", "diagnosis")]));
    assert_eq!(r.status, 201, "{}", r.text());
    let before = clin.get(&p1);
    let etag_before = before.header("etag").unwrap().to_string();
    let dbh = env.server.as_ref().unwrap().api().dbs.get("main").unwrap().unwrap();
    let raw_ks = dbh.file("pat").unwrap().unwrap().ks;
    // the second field of a record as it is stored now, whichever handle of the database the API serves
    let stored = |id: &[u8]| {
        let dbh = env.server.as_ref().unwrap().api().dbs.get("main").unwrap().unwrap();
        let v = store::Reader::get(dbh.db.store().as_ref(), raw_ks, id).unwrap().unwrap();
        v.split(|&b| b == 0x1d).nth(1).unwrap().to_vec()
    };
    assert!(stored(b"p1").starts_with(b"\x01e2:"));

    // phase 1's write hold: a write is refused with `backup.busy` and a Retry-After, a read goes on
    {
        let _hold = db::rekey::hold(&dbh.db.paths().base);
        let r = clin.put(&format!("{}/pat/records/p9", FILES), &[("If-None-Match", "*")], &body(&[("NAME", "Late"), ("DX", "x")]));
        assert_eq!((r.status, r.code()), (409, "backup.busy".to_string()), "{}", r.text());
        assert_eq!(r.header("retry-after"), Some("5"));
        assert_eq!(val(&clin.get(&p1), "DX"), "diagnosis", "reads go on");
        let _ = &_hold;
    }
    let r = clin.put(&format!("{}/pat/records/p9", FILES), &[("If-None-Match", "*")], &body(&[("NAME", "Late"), ("DX", "x")]));
    assert_eq!(r.status, 201, "the hold ended: {}", r.text());

    // the rekey, as the server runs it for the command line
    let rec = env.sys().rekey_database("main", "test", "local").unwrap_or_else(|e| panic!("{:?}", e));
    assert_eq!((rec.state.as_str(), rec.n, rec.field_root_generation), ("finished", 2, 2));
    let dbh = env.server.as_ref().unwrap().api().dbs.get("main").unwrap().unwrap();
    assert_eq!(dbh.db.generations(), (1, 2, 2), "the API serves the database it opened again");
    assert!(stored(b"p1").starts_with(b"\x01e3:2:") && stored(b"p9").starts_with(b"\x01e3:2:"));

    // the clinician reads in clear, the clerk the mask; every ETag changed at the root switch (the purpose key is new)
    let after = clin.get(&p1);
    assert_eq!((val(&after, "NAME"), val(&after, "DX")), ("Smith".to_string(), "diagnosis".to_string()));
    let etag_after = after.header("etag").unwrap().to_string();
    assert_ne!(etag_before, etag_after, "a record's ETag changes with the field root");
    assert_eq!(val(&clerk.get(&p1), "DX"), "***");
    // an editor holding the old ETag is told the record changed
    let r = clin.put(&p1, &[("If-Match", &etag_before)], &body(&[("NAME", "Smythe"), ("DX", "diagnosis")]));
    assert!(r.status == 412 || r.status == 409, "{} {}", r.status, r.text());
    // reading again and writing with the new one works, and the write is sealed under the new generation
    let r = clin.put(&p1, &[("If-Match", &etag_after)], &body(&[("NAME", "Smythe"), ("DX", "second opinion")]));
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(stored(b"p1").starts_with(b"\x01e3:2:"));
    assert_eq!(val(&clin.get(&p1), "DX"), "second opinion");
    let r = clin.put(&format!("{}/pat/records/p3", FILES), &[("If-None-Match", "*")], &body(&[("NAME", "New"), ("DX", "fresh")]));
    assert_eq!(r.status, 201, "{}", r.text());
    assert!(stored(b"p3").starts_with(b"\x01e3:2:"));
    // `key status`'s view of it and the audit
    let st = env.sys().key_status_json();
    let main = match st.get("databases") {
        Some(Json::Arr(a)) => a.iter().find(|x| x.str("db") == Some("main")).cloned().unwrap(),
        _ => panic!("no databases"),
    };
    assert_eq!((main.num("db_key_generation"), main.num("field_root_generation"), main.str("state")), (Some(2), Some(2), Some("current")));
}

/// A database `main` with the file `pat` (NAME, DX encrypted), the clinician `clin` (may decrypt DX) and the clerk `user1`; record `p1`.
fn pat_env() -> (Env, Client, Client, Client) {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    assert_eq!(d.post(FILES, "{\"name\":\"pat\"}").status, 201);
    for (i, n) in ["NAME", "DX"].iter().enumerate() {
        let b = format!("{{\"op\":\"define_field\",\"file\":\"pat\",\"name\":{},\"pos\":{},\"type\":\"text\"}}", jstr(n), i + 1);
        assert_eq!(d.post("/api/v1/dbs/main/catalog/changes", &b).status, 200);
    }
    let admin = env.elevated("admin2");
    assert_eq!(admin.send("PATCH", &format!("{}/pat", FILES), &[], Some("{\"encrypted\":[\"DX\"]}")).status, 200);
    let mut g = Grant::new(Level::Developer);
    g.decrypt.insert("pat".into(), vec![2]);
    env.sys().add_user("clin", "", PW, false, false, "test").unwrap();
    env.sys().set_grant("clin", "main", Some(g), "test").unwrap();
    env.sys().set_grant("user1", "main", Some(Grant::new(Level::Developer)), "test").unwrap();
    let clin = env.token_client("clin", Level::Developer);
    let clerk = env.token_client("user1", Level::Developer);
    let r = clin.put(&format!("{}/pat/records/p1", FILES), &[("If-None-Match", "*")], &body(&[("NAME", "Smith"), ("DX", "diagnosis")]));
    assert_eq!(r.status, 201, "{}", r.text());
    (env, clin, clerk, admin)
}

#[test]
fn a_value_of_a_retired_generation_answers_key_generation_retired_not_a_masked_value() {
    let (env, clin, clerk, _admin) = pat_env();
    let p1 = format!("{}/pat/records/p1", FILES);
    let dbh = env.server.as_ref().unwrap().api().dbs.get("main").unwrap().unwrap();
    let ks = dbh.file("pat").unwrap().unwrap().ks;
    // the record as it is stored under generation 1 (what an old backup's data would hold)
    let old = store::Reader::get(dbh.db.store().as_ref(), ks, b"p1").unwrap().unwrap();
    assert!(old.windows(4).any(|w| w == b"\x01e2:"));
    env.sys().rekey_database("main", "test", "local").unwrap_or_else(|e| panic!("{:?}", e));
    let dbh = env.server.as_ref().unwrap().api().dbs.get("main").unwrap().unwrap();
    assert_eq!(val(&clin.get(&p1), "DX"), "diagnosis", "after the rekey the value reads in clear");
    // the value of generation 1 is put back (a restore without its rotation, an exported value, data kept from before the finish)
    let mut b = store::Batch::new();
    b.put(ks, b"p1", &old);
    dbh.db.commit(b, &[]).unwrap();
    // a read of it answers 500 key.generation_retired with `generation G, retired on DATE`: never a masked value, never "corrupt"
    let r = clin.get(&p1);
    assert_eq!((r.status, r.code()), (500, "key.generation_retired".to_string()), "{}", r.text());
    let detail = r.json().str("detail").unwrap_or("").to_string();
    assert!(detail.contains("generation 1, retired on 20"), "{}", detail);
    assert!(!detail.contains("key id"), "no key id: {}", detail);
    // the same through a list and through a query
    let r = clin.get(&format!("{}/pat/records", FILES));
    assert_eq!((r.status, r.code()), (500, "key.generation_retired".to_string()), "{}", r.text());
    let r = clin.post("/api/v1/dbs/main/query", "{\"sentence\":\"LIST pat\"}");
    assert_eq!((r.status, r.code()), (500, "key.generation_retired".to_string()), "{}", r.text());
    // a person who may not decrypt the field is shown the mask as ever (nothing is opened for them)
    let r = clerk.get(&p1);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(val(&r, "DX"), "***");
    // and a record of the generation in use beside it reads as ever
    let r = clin.put(&format!("{}/pat/records/p2", FILES), &[("If-None-Match", "*")], &body(&[("NAME", "Jones"), ("DX", "other")]));
    assert_eq!(r.status, 201, "{}", r.text());
    assert_eq!(val(&clin.get(&format!("{}/pat/records/p2", FILES)), "DX"), "other");
}

#[test]
fn reads_that_would_write_an_audit_entry_are_refused_with_backup_busy_while_the_files_are_rebuilt() {
    let (env, clin, _clerk, admin) = pat_env();
    let d = env.token_client("dev1", Level::Developer);
    // a sensitive file (its reads are audited) and a plain one (they are not)
    assert_eq!(d.post(FILES, "{\"name\":\"chart\"}").status, 201);
    let b = "{\"op\":\"define_field\",\"file\":\"chart\",\"name\":\"A\",\"pos\":1,\"type\":\"text\"}";
    assert_eq!(d.post("/api/v1/dbs/main/catalog/changes", b).status, 200);
    assert_eq!(admin.send("PATCH", &format!("{}/chart", FILES), &[], Some("{\"sensitive\":true}")).status, 200);
    assert_eq!(d.put(&format!("{}/chart/records/r1", FILES), &[("If-None-Match", "*")], &body(&[("A", "v")])).status, 201);
    let dbh = env.server.as_ref().unwrap().api().dbs.get("main").unwrap().unwrap();
    let audit_count = || dbh.db.journals().audit.count();
    let busy = |r: &Resp, what: &str| {
        assert_eq!((r.status, r.code()), (409, "backup.busy".to_string()), "{}: {}", what, r.text());
        assert_eq!(r.header("retry-after"), Some("5"), "{}", what);
    };
    {
        let _hold = db::rekey::hold(&dbh.db.paths().base);
        let n = audit_count();
        // one of each kind of read that writes an audit entry
        busy(&d.get(&format!("{}/chart/records/r1", FILES)), "one record of a sensitive file");
        busy(&d.get(&format!("{}/chart/records", FILES)), "the list of a sensitive file");
        busy(&d.send("GET", &format!("{}/chart/records", FILES), &[("Accept", "text/csv")], None), "a CSV export of a sensitive file");
        busy(&d.send("GET", &format!("{}/chart/records", FILES), &[("Accept", "application/x-ndjson")], None), "an NDJSON export of a sensitive file");
        busy(&d.post("/api/v1/dbs/main/query", "{\"sentence\":\"LIST chart\"}"), "a query over a sensitive file");
        assert_eq!(audit_count(), n, "no audit entry was written by a refused read");
        // a read that writes nothing goes on
        let r = clin.get(&format!("{}/pat/records/p1", FILES));
        assert_eq!(r.status, 200, "{}", r.text());
        // the audit writer of every read path: it refuses at once (it does not wait for the journal) and says why
        let e = journal::audit::Entry {
            time_ms: journal::audit::now_ms(),
            session: 0,
            actor: "t".into(),
            client: "local".into(),
            database: "main".into(),
            file: 0,
            record_id: b"x".to_vec(),
            fields: Vec::new(),
            action: journal::audit::Action::Read,
            outcome: journal::audit::Outcome::Success,
            before: None,
            after: None,
        };
        let _ = db::rekey::take_busy_read();
        assert!(dbh.audit_append(&[e.clone()]).is_err());
        assert!(db::rekey::take_busy_read(), "the refusal is told to the layer that answers the request");
        assert_eq!(audit_count(), n);
    }
    // the hold ended: the same reads are audited and answered
    let before = audit_count();
    let r = d.get(&format!("{}/chart/records/r1", FILES));
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(audit_count() > before, "the read is audited now");
    assert_eq!(d.get(&format!("{}/chart/records", FILES)).status, 200);
    assert_eq!(d.post("/api/v1/dbs/main/query", "{\"sentence\":\"LIST chart\"}").status, 200);
}
