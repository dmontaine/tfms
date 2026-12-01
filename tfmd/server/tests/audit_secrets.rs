// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A credential has no place in an audit trail. The system database's audit trail says that a
//! password, a second factor or a token was set, changed or revoked - never the value - whether
//! the entry is written now or was written by an older version (redacted on reading; the stored
//! entries, and so the hash chain, are untouched). A database's own trail masks an encrypted field.

mod common;

use auth::jx::Get;
use auth::Level;
use common::*;
use journal::audit::{Action, Entry, Outcome};

const SYSTEM_AUDIT: &str = "/api/v1/system/audit?page_size=1000&anchors=true";

fn system_audit(admin: &Client) -> String {
    let r = admin.get(SYSTEM_AUDIT);
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.json().get("next").is_some_and(|n| matches!(n, text::json::Json::Null)), "the whole trail fits one page");
    r.text()
}

/// Every credential value held in the system database right now: sign-in and admin hashes, the
/// sealed second factors, the token hashes.
fn stored_secrets(env: &Env) -> Vec<String> {
    let mut v = Vec::new();
    for u in env.sys().users().unwrap() {
        v.push(u.hash.clone());
        v.extend(u.admin_hash.clone());
        v.extend(u.totp.clone());
    }
    for t in env.sys().tokens().unwrap() {
        v.push(t.hash.clone());
    }
    assert!(v.iter().all(|s| s.len() >= 16), "the secrets worth scanning for are long: {:?}", v);
    v
}

#[test]
fn the_system_audit_says_a_credential_changed_and_never_shows_its_value() {
    let env = Env::new();
    let sys = env.sys().clone();
    sys.add_user("carol", "Carol", PW, true, false, "admin2").unwrap();
    sys.set_grant("carol", "main", Some(auth::Grant::new(Level::User)), "admin2").unwrap();
    sys.set_password("carol", "carol-new-password-1", false, "admin2").unwrap();
    sys.set_admin_password("carol", "carol-admin-password-1", "admin2").unwrap();
    let first = auth::System::new_totp_secret();
    let first_b32 = sys.set_totp("carol", &first, "admin2").unwrap();
    let first_sealed = sys.user("carol").unwrap().unwrap().totp.unwrap();
    sys.reset_totp("carol", "admin2").unwrap();
    let second = auth::System::new_totp_secret();
    let second_b32 = sys.set_totp("carol", &second, "admin2").unwrap();
    sys.set_api("carol", true, "admin2").unwrap();
    sys.set_api_enabled("main", true, "admin2", "local").unwrap();
    let (tok, tok_text) = sys.create_token("carol", "main", Level::User, &["read".to_string()], "ci", auth_now() + 3_600_000, "admin2", "local").unwrap();
    sys.revoke_token(&tok.id, "admin2", "local").unwrap();
    let secrets = stored_secrets(&env);
    let admin = env.elevated("admin2");
    let a = system_audit(&admin);
    // no value of any credential, in any form
    for (what, value) in [("sign-in hash", "$argon2id$"), ("first secret (base32)", &first_b32), ("second secret (base32)", &second_b32), ("first sealed secret", &first_sealed), ("token text", &tok_text), ("token hash", &tok.hash)] {
        assert!(!a.contains(value), "the audit shows the {}: {}", what, a);
    }
    for s in &secrets {
        assert!(!a.contains(s.as_str()), "the audit shows a stored credential {}", s);
    }
    // and the STORED entries (not only what the route returns) are clean: the redaction is at the source
    let stored = sys.journals().audit.entries(0, 100_000).unwrap();
    assert!(stored.len() > 10);
    for (seq, e) in &stored {
        let bytes = [e.before.clone().unwrap_or_default(), e.after.clone().unwrap_or_default()].concat();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        for s in secrets.iter().map(String::as_str).chain(["$argon2id$", first_b32.as_str(), second_b32.as_str(), tok_text.as_str()]) {
            assert!(!text.contains(s), "stored entry {} holds a credential: {}", seq, text);
        }
    }
    // the plain change notes are there, and the records show a marker where the credential is
    for note in ["password changed", "admin password set", "second factor enrolled", "second factor reset", "token created for carol", "token revoked"] {
        assert!(a.contains(note), "no note {:?} in {}", note, a);
    }
    assert!(a.contains("(secret changed)"), "a changed credential is marked as changed: {}", a);
    assert!(a.contains("(secret)"), "an unchanged credential is marked: {}", a);
    // what may be shown still is: the person's record minus its credentials
    let j = admin.get(&format!("{}&id=carol", SYSTEM_AUDIT)).json();
    let writes: Vec<&text::json::Json> = j.arr("items").unwrap().iter().filter(|e| e.str("action") == Some("write")).collect();
    assert!(!writes.is_empty());
    let after = writes.last().unwrap().str("after").expect("a record is shown as text");
    let rec = text::json::parse(after).unwrap();
    assert_eq!((rec.str("name"), rec.str("display"), rec.str("state")), (Some("carol"), Some("Carol"), Some("active")), "{}", after);
}

#[test]
fn no_stored_credential_appears_in_the_audit_output_of_a_whole_scripted_session() {
    let env = Env::new();
    let sys = env.sys().clone();
    sys.add_user("temp", "", "one-time-secret", false, true, "test").unwrap();
    sys.set_grant("temp", "main", Some(auth::Grant::new(Level::User)), "test").unwrap();
    let mut out = String::new();
    // people sign in (their records change), one changes the password, tokens are made and revoked
    let mut t = env.client();
    assert_eq!(t.sign_in("temp", "one-time-secret").json().str("state"), Some("password_change"));
    assert_eq!(t.post("/api/v1/system/session/password", "{\"current\":\"one-time-secret\",\"new\":\"a-new-password-1\"}").status, 200);
    let mut u = env.client();
    u.sign_in_fully("user1");
    env.api_on("user1", "main");
    let r = u.post("/api/v1/system/tokens", "{\"name\":\"ci\",\"db\":\"main\",\"role\":\"user\",\"days\":30}");
    assert_eq!(r.status, 201, "{}", r.text());
    let (id, text) = (r.json().str("id").unwrap().to_string(), r.json().str("token").unwrap().to_string());
    assert_eq!(u.delete(&format!("/api/v1/system/tokens/{}", id), &[]).status, 204);
    let admin = env.elevated("admin1");
    assert_eq!(admin.send("PATCH", "/api/v1/system/users/dev1", &[], Some(r#"{"ai":true,"locked":true}"#)).status, 200);
    assert_eq!(admin.send("PATCH", "/api/v1/system/users/admin2", &[], Some(r#"{"reset_totp":true}"#)).status, 200);
    assert_eq!(admin.send("PATCH", "/api/v1/system/users/admin2", &[], Some(r#"{"reset_admin_password":true}"#)).status, 200);
    assert_eq!(admin.post("/api/v1/system/users", r#"{"name":"erin","password":"erin-first-password-1"}"#).status, 201);
    // everything the API says about the audit
    for path in [SYSTEM_AUDIT, "/api/v1/system/audit?page_size=1000", "/api/v1/dbs/main/audit?page_size=1000"] {
        let r = admin.get(path);
        out.push_str(&r.text());
    }
    assert!(out.contains("token revoked") && out.contains("user created"), "the scan reads a real trail: {}", out);
    let mut secrets = stored_secrets(&env);
    secrets.push(text);
    for s in secrets {
        assert!(!out.contains(&s), "the audit output holds a stored credential {}", s);
    }
    assert!(!out.contains("$argon2id$"));
}

#[test]
fn the_system_audit_chain_still_verifies_after_credentials_are_kept_out() {
    let env = Env::new();
    env.sys().set_password("user1", "user1-new-password-1", false, "admin2").unwrap();
    let admin = env.elevated("admin2");
    let r = admin.get("/api/v1/system/audit/verify");
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().boolean("ok"), Some(true), "{}", r.text());
}

#[test]
fn an_entry_written_in_the_old_form_is_redacted_on_reading_and_the_chain_still_verifies() {
    let mut env = Env::new();
    env.stop();
    // A system database as an older version left it: entries that hold whole records, appended
    // to the journal without the redaction (opened as a plain database, not as the system).
    {
        let db = db::Database::open(&env.dir.join(auth::SYSTEM_NAME), &env.master).unwrap();
        let old = |file: u32, id: &str, before: Option<&str>, after: &str| Entry {
            time_ms: auth_now(),
            session: 1,
            actor: "admin2".into(),
            client: "local".into(),
            database: auth::SYSTEM_NAME.into(),
            file,
            record_id: id.as_bytes().to_vec(),
            fields: vec![],
            action: Action::Write,
            outcome: Outcome::Success,
            before: before.map(|b| b.as_bytes().to_vec()),
            after: Some(after.as_bytes().to_vec()),
        };
        let user = |hash: &str| format!(r#"{{"name":"olduser","display":"Old","hash":"{}","totp":"OLDSEALEDTOTP","state":"active","created":1,"last_signin":0,"admin":false,"admin_hash":"$argon2id$OLDADMINHASH","ai":false,"locked_until":0,"grants":{{}},"extra":"LEAK-ME"}}"#, hash);
        let token = r#"{"id":"abc123abc123","name":"ci","user":"olduser","db":"main","role":"user","created":1,"expires":2,"revoked":false,"hash":"OLDTOKENHASH","scopes":["read"]}"#;
        db.journals()
            .audit
            .append(&[
                old(store::ks::USERS, "olduser", None, &user("$argon2id$OLDHASH1")),
                old(store::ks::USERS, "olduser", Some(&user("$argon2id$OLDHASH1")), &user("$argon2id$OLDHASH2")),
                old(auth::system_tokens_ks(), "abc123abc123", None, token),
            ])
            .unwrap();
    }
    env.restart();
    let admin = env.elevated("admin2");
    let a = system_audit(&admin);
    for leaked in ["OLDHASH1", "OLDHASH2", "OLDSEALEDTOTP", "OLDADMINHASH", "OLDTOKENHASH", "LEAK-ME", "$argon2id$"] {
        assert!(!a.contains(leaked), "{} is shown: {}", leaked, a);
    }
    let j = admin.get(&format!("{}&id=olduser", SYSTEM_AUDIT)).json();
    let entries = j.arr("items").unwrap();
    assert_eq!(entries.len(), 2, "{}", j.to_text());
    let created = text::json::parse(entries[0].str("after").unwrap()).unwrap();
    assert_eq!((created.str("name"), created.str("hash"), created.str("totp"), created.str("extra")), (Some("olduser"), Some("(secret changed)"), Some("(secret changed)"), Some("(withheld)")), "a record that is new has every credential 'changed'");
    let changed = text::json::parse(entries[1].str("after").unwrap()).unwrap();
    assert_eq!((changed.str("hash"), changed.str("totp"), changed.str("admin_hash")), (Some("(secret changed)"), Some("(secret)"), Some("(secret)")), "{}", entries[1].to_text());
    assert!(entries[1].str("before").unwrap().contains("(secret)"));
    let tok = admin.get(&format!("{}&id=abc123abc123", SYSTEM_AUDIT)).json();
    let after = tok.arr("items").unwrap()[0].str("after").unwrap();
    assert!(after.contains("\"hash\":\"(secret changed)\"") && after.contains("\"scopes\":[\"read\"]"), "{}", after);
    // the stored entries were not rewritten, so the chain over them still verifies
    let v = admin.get("/api/v1/system/audit/verify");
    assert_eq!((v.status, v.json().boolean("ok")), (200, Some(true)), "{}", v.text());
}

#[test]
fn a_write_to_an_encrypted_field_is_audited_with_the_field_masked() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    make_described(&dev, "pat", &[("NAME", "text"), ("DX", "text")]);
    let admin = env.elevated("admin1");
    encrypt_fields(&admin, "pat", &["DX"]);
    let mut g = auth::Grant::new(Level::Developer);
    g.decrypt.insert("pat".into(), vec![2]);
    env.sys().set_grant("dev1", "main", Some(g), "test").unwrap();
    let p = "/api/v1/dbs/main/files/pat/records/p1";
    let r = dev.put(p, &[("If-None-Match", "*")], &recn(&[("NAME", "Smith"), ("DX", "secret-diagnosis")]));
    assert_eq!(r.status, 201, "{}", r.text());
    let tag = dev.get(p).header("etag").unwrap().to_string();
    let r = dev.put(p, &[("If-Match", &tag)], &recn(&[("NAME", "Smith"), ("DX", "second-diagnosis")]));
    assert_eq!(r.status, 200, "{}", r.text());
    let a = admin.get("/api/v1/dbs/main/audit?file=pat&page_size=1000").text();
    assert!(a.contains("Smith") && a.contains("***"), "the record is audited with the encrypted field masked: {}", a);
    assert!(!a.contains("secret-diagnosis") && !a.contains("second-diagnosis"), "an encrypted field's value is in the audit: {}", a);
}
