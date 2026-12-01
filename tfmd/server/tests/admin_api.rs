// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! E7c-1: what the studio's administration pages need of the API, over HTTP. `GET /system/session/access`
//! (a person's own standing, read only), `GET /dbs/{db}/grant-targets` (the names an admin grants by),
//! the fields a person's record now carries for the People page (`ai`, `unlocks_at`, `last_signin_at`),
//! `reset_totp` on `PATCH /system/users/{name}`, and the version in the system settings. The permission matrix
//! covers the two new routes for every role (`matrix.rs`); here is what they say.

mod common;

use auth::jx::Get;
use auth::{Grant, Level, Right, Rights};
use common::*;

const DB: &str = "/api/v1/dbs/main";

fn catalog(dev: &Client, body: &str) {
    let r = dev.post(&format!("{}/catalog/changes", DB), body);
    assert_eq!(r.status, 200, "{} -> {}", body, r.text());
}

#[test]
fn my_access_shows_the_persons_own_grants_narrowing_decrypt_and_flags_and_nothing_else() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    make_described(&dev, "PAT", &[("NAME", "text"), ("DX", "text")]);
    encrypt_fields(&env.elevated("admin1"), "PAT", &["DX"]);
    let mut g = Grant::new(Level::User);
    g.files.insert("PAT".into(), Rights::of(&[Right::Read]));
    g.decrypt.insert("PAT".into(), vec![2]);
    env.sys().set_grant("user1", "main", Some(g), "test").unwrap();
    env.sys().set_ai("user1", true, "test").unwrap();
    let mut c = env.client();
    c.sign_in_fully("user1");
    let r = c.get("/api/v1/system/session/access");
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    assert_eq!((j.str("user"), j.str("role"), j.boolean("elevated"), j.boolean("ai")), (Some("user1"), Some("none"), Some(false), Some(true)), "{}", r.text());
    let dbs = j.arr("databases").unwrap();
    assert_eq!(dbs.len(), 1, "only the databases the person holds a role in: {}", r.text());
    let d = &dbs[0];
    assert_eq!((d.str("name"), d.str("role")), (Some("main"), Some("user")));
    assert_eq!(d.get("files").unwrap().to_text(), r#"{"PAT":["read"]}"#, "the narrowing as it is");
    assert_eq!(d.get("decrypt").unwrap().to_text(), r#"{"PAT":["DX"]}"#, "an encrypted field is shown by its name");
    assert_eq!((d.boolean("users_read_raw"), d.boolean("apps_enabled"), d.boolean("ai_enabled")), (Some(false), Some(false), Some(false)));
    // nothing of anyone else, no secret: not the hash, not another person's grants
    let t = r.text();
    assert!(!t.contains("hash") && !t.contains("dev1") && !t.contains("totp\":\""), "{}", t);
    // a person with no grant sees none; an admin sees the admin role and admin mode
    let mut n = env.client();
    n.sign_in_fully("nobody");
    assert_eq!(n.get("/api/v1/system/session/access").json().arr("databases").unwrap().len(), 0);
    let admin = env.elevated("admin2");
    let a = admin.get("/api/v1/system/session/access").json();
    assert_eq!((a.str("role"), a.boolean("elevated"), a.boolean("admin_password_set")), (Some("admin"), Some(true), Some(true)), "{}", a.to_text());
    assert!(seconds_until(&a, "expires_at").unwrap() > 800, "{}", a.to_text());
    assert_eq!(j.get("expires_at"), Some(&text::json::Json::Null), "not in admin mode: expires_at is null");
    // a token never reads it (it is the person's, in a signed-in session), and an anonymous caller is refused
    let t = env.token_client("dev1", Level::Developer).get("/api/v1/system/session/access");
    assert_denied(&t, "role", "a token reads the person's own standing");
    assert_eq!(env.client().get("/api/v1/system/session/access").status, 401);
}

#[test]
fn grant_targets_names_the_files_and_their_encrypted_fields_for_an_admin_who_holds_no_grant() {
    let env = Env::new();
    let dev = env.token_client("dev1", Level::Developer);
    assert_eq!(make_file(&dev, "PAT", "").status, 201);
    assert_eq!(make_file(&dev, "PLAIN", "").status, 201);
    catalog(&dev, r#"{"op":"define_field","file":"PAT","name":"DX","pos":2,"type":"text"}"#);
    encrypt_fields(&env.elevated("admin1"), "PAT", &["DX", "F3"]);
    // admin2 holds no role in main: the files are not a developer's view for them, this route is
    let admin = env.elevated("admin2");
    assert_eq!(admin.get(&format!("{}/files", DB)).status, 404, "no developer's view of a database they hold no grant in");
    let r = admin.get(&format!("{}/grant-targets", DB));
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    assert_eq!(j.str("db"), Some("main"));
    assert!(j.get("files").is_none() && j.get("next").is_some(), "the files are the items: {}", r.text());
    let files = j.arr("items").unwrap().clone();
    let pat = files.iter().find(|f| f.str("name") == Some("PAT")).unwrap();
    assert_eq!(pat.get("encrypted").unwrap().to_text(), r#"["DX","F3"]"#, "a field the catalog does not name is shown as F and its number");
    let plain = files.iter().find(|f| f.str("name") == Some("PLAIN")).unwrap();
    assert_eq!(plain.get("encrypted").unwrap().to_text(), "[]");
    // not for a developer, a person, or an admin out of admin mode
    for who in ["dev1", "user1"] {
        let mut c = env.client();
        c.sign_in_fully(who);
        assert_denied(&c.get(&format!("{}/grant-targets", DB)), "role", who);
    }
    let mut a = env.client();
    a.sign_in_fully_at("admin2", 1);
    let r = a.get(&format!("{}/grant-targets", DB));
    assert_denied(&r, "admin_mode", "grant-targets outside admin mode");
    assert_eq!(admin.get("/api/v1/dbs/nodb/grant-targets").status, 404);
}

#[test]
fn the_people_list_carries_what_the_page_shows_and_the_admin_resets_a_second_factor() {
    let env = Env::new();
    let admin = env.elevated("admin2");
    // before anyone signed in, last_signin_at is null and the ai flag is off
    let list = admin.get("/api/v1/system/users").json();
    let find = |l: &text::json::Json, n: &str| l.arr("items").unwrap().iter().find(|u| u.str("name") == Some(n)).unwrap().clone();
    let dev1 = find(&list, "dev1");
    assert_eq!((dev1.boolean("ai"), dev1.get("unlocks_at"), dev1.get("last_signin_at")), (Some(false), Some(&text::json::Json::Null), Some(&text::json::Json::Null)), "{}", dev1.to_text());
    assert!(dev1.get("locked_until").is_none() && dev1.get("last_signin").is_none() && dev1.get("tier").is_none(), "{}", dev1.to_text());
    assert_eq!(find(&list, "admin1").boolean("totp_enrolled"), Some(true));
    let mut c = env.client();
    c.sign_in_fully("dev1");
    assert!(http::timefmt::parse_iso8601(find(&admin.get("/api/v1/system/users").json(), "dev1").str("last_signin_at").unwrap()).unwrap() > 0, "the last sign-in is recorded as an RFC 3339 time");
    // the ai flag and a lock show
    assert_eq!(admin.send("PATCH", "/api/v1/system/users/dev1", &[], Some(r#"{"ai":true,"locked":true}"#)).status, 200);
    let u = find(&admin.get("/api/v1/system/users").json(), "dev1");
    assert_eq!((u.boolean("ai"), u.str("state")), (Some(true), Some("locked")));
    // reset_totp: the second factor is forgotten, the person's sessions end, the next sign-in enrols a new one, audited
    let other = env.elevated("admin1");
    assert_eq!(other.get("/api/v1/system/session").status, 200);
    let r = admin.send("PATCH", "/api/v1/system/users/admin1", &[], Some(r#"{"reset_totp":true}"#));
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().get("user").unwrap().boolean("totp_enrolled"), Some(false));
    assert_eq!(other.get("/api/v1/system/session").status, 401, "their sessions ended");
    let mut again = env.client();
    let s = again.sign_in("admin1", PW);
    assert_eq!((s.status, s.json().str("state")), (200, Some("mfa_enrol")), "{}", s.text());
    let audit = admin.get("/api/v1/system/audit?page_size=1000").text();
    assert!(audit.contains("second factor reset; a new one is enrolled at the next sign-in"), "{}", audit);
    // a person with no second factor has none to reset; the reply says so in words; nothing else was changed
    let r = admin.send("PATCH", "/api/v1/system/users/dev2", &[], Some(r#"{"reset_totp":true}"#));
    assert_eq!((r.status, r.code()), (422, "user.invalid".to_string()), "{}", r.text());
    assert!(r.text().contains("no second factor to reset"));
    // only an admin in admin mode
    let mut dev = env.client();
    dev.sign_in_fully("dev2");
    assert_denied(&dev.send("PATCH", "/api/v1/system/users/admin2", &[], Some(r#"{"reset_totp":true}"#)), "role", "a developer resets a second factor");
    assert_eq!(env.sys().user("admin2").unwrap().unwrap().totp.is_some(), true);
}

#[test]
fn the_system_settings_say_the_version() {
    let env = Env::new();
    let admin = env.elevated("admin1");
    let j = admin.get("/api/v1/system/settings").json();
    assert!(j.str("version").is_some_and(|v| !v.is_empty()), "{}", j.to_text());
    // the version is read only: a patch of it changes nothing
    let r = admin.send("PATCH", "/api/v1/system/settings", &[], Some(r#"{"version":"9.9.9"}"#));
    assert_eq!((r.status, r.code()), (422, "settings.invalid".to_string()), "a name that is not a setting is refused, not ignored");
    assert_ne!(admin.get("/api/v1/system/settings").json().str("version"), Some("9.9.9"));
}
