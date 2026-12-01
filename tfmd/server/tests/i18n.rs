// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! E11a: the server side of the interface in many languages. The catalogs and their loader are
//! served (the built-in English, and the operator's directory); a person's language and locale are
//! stored with them; the audit trail is written as data (a code, params and the English text), older
//! free-text entries still read, and the chain verifies across both.

mod common;

use auth::jx::Get;
use common::*;
use journal::audit::{Action, Outcome};
use text::json::Json;

fn catalog_dir(tag: &str) -> std::path::PathBuf {
    let d = std::path::PathBuf::from(format!("/tmp/tfmd-i18n-{}-{}", std::process::id(), tag));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn the_catalog_loader_and_catalogs_are_served_and_an_operator_directory_adds_languages() {
    let dir = catalog_dir("a");
    std::fs::write(dir.join("xx.json"), r#"{"meta":{"lang":"xx","name":"Test language","dir":"ltr","plurals":{}},"messages":{"a":"[[a]]"}}"#).unwrap();
    std::fs::write(dir.join("yy.json"), "this is not json").unwrap();
    std::fs::write(dir.join("zz.json"), r#"{"meta":{"name":"no lang"},"messages":{}}"#).unwrap();
    std::fs::write(dir.join("en.json"), r#"{"meta":{"lang":"en","name":"Fake English"},"messages":{"fake":"yes"}}"#).unwrap();
    std::fs::write(dir.join("..x.json"), r#"{"meta":{"lang":"xx","name":"x"},"messages":{}}"#).unwrap();
    let d2 = dir.clone();
    let env = Env::with(Opts { cfg: Box::new(move |c| c.api.i18n_dir = Some(d2.clone())), ..Opts::default() });
    let c = env.client();
    let js = c.get("/console/i18n.js");
    assert_eq!(js.status, 200);
    assert!(js.header("content-type").unwrap().starts_with("text/javascript"));
    assert!(js.text().contains("export function t("), "the loader module is served");
    assert!(js.header("content-security-policy").unwrap().contains("script-src 'self'"));
    let en = c.get("/console/i18n/en.json");
    assert_eq!(en.status, 200);
    assert!(en.header("content-type").unwrap().starts_with("application/json"));
    let j = en.json();
    assert_eq!(j.get("meta").unwrap().str("lang"), Some("en"));
    assert!(j.get("messages").is_some() && !en.text().contains("Fake English"), "the built-in English wins over a file named en.json");
    // The list of languages: English and the valid catalog of the directory only.
    let idx = c.get("/console/i18n/index.json").json();
    let langs: Vec<(String, String)> = idx.arr("languages").unwrap().iter().map(|l| (l.str("lang").unwrap().to_string(), l.str("name").unwrap().to_string())).collect();
    assert_eq!(langs, vec![("en".to_string(), "English".to_string()), ("xx".to_string(), "Test language".to_string())]);
    // A catalog of the directory is served; a broken one, a missing one and a path trick are not.
    let xx = c.get("/console/i18n/xx.json");
    assert_eq!(xx.status, 200);
    assert_eq!(xx.json().get("messages").unwrap().str("a"), Some("[[a]]"));
    for bad in ["yy", "zz", "qq", "..", "xx/..", "%2e%2e", "XX", "x", "xx%2f..%2fen"] {
        let r = c.get(&format!("/console/i18n/{}.json", bad));
        assert_ne!(r.status, 200, "{} must not be served", bad);
    }
    assert_ne!(c.get("/console/i18n/../../etc/passwd").status, 200);
    assert_ne!(c.get("/console/i18n/..x.json").status, 200);
}

#[test]
fn without_a_directory_only_english_is_on_offer() {
    let env = Env::new();
    let c = env.client();
    let idx = c.get("/console/i18n/index.json").json();
    assert_eq!(idx.arr("languages").unwrap().len(), 1);
    assert_ne!(c.get("/console/i18n/xx.json").status, 200);
}

#[test]
fn a_person_sets_reads_and_clears_their_language_and_locale() {
    let env = Env::new();
    let anon = env.client();
    let r = anon.send("PATCH", "/api/v1/system/session/preferences", &[], Some(r#"{"language":"fr"}"#));
    assert_eq!(r.status, 401, "{}", r.text());
    let mut c = env.client();
    let s = c.sign_in_fully("user1");
    assert_eq!((s.json().get("language"), s.json().get("locale")), (Some(&Json::Null), Some(&Json::Null)));
    let patch = |c: &Client, b: &str| c.send("PATCH", "/api/v1/system/session/preferences", &[], Some(b));
    let r = patch(&c, r#"{"language":"fr","locale":"fr-CA"}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!((r.json().str("language"), r.json().str("locale")), (Some("fr"), Some("fr-CA")));
    let s = c.get("/api/v1/system/session").json();
    assert_eq!((s.str("language"), s.str("locale")), (Some("fr"), Some("fr-CA")));
    let a = c.get("/api/v1/system/session/access").json();
    assert_eq!((a.str("language"), a.str("locale")), (Some("fr"), Some("fr-CA")));
    assert_eq!(env.sys().user("user1").unwrap().unwrap().language.as_deref(), Some("fr"));
    // One member alone changes only it; null and "" clear.
    assert_eq!(patch(&c, r#"{"locale":null}"#).json().str("language"), Some("fr"));
    let r = patch(&c, r#"{"language":""}"#);
    assert_eq!((r.json().get("language"), r.json().get("locale")), (Some(&Json::Null), Some(&Json::Null)));
    // Refused: not a tag, too long, wrong type, nothing to set.
    for bad in [r#"{"language":"English"}"#, r#"{"language":"../x"}"#, r#"{"locale":"fr_CA"}"#, &format!("{{\"language\":\"fr-{}\"}}", "a".repeat(40)), r#"{"language":5}"#] {
        let r = patch(&c, bad);
        assert!(r.status == 422 || r.status == 400, "{} -> {} {}", bad, r.status, r.text());
    }
    assert_eq!(patch(&c, "{}").status, 400);
    // It is a change of the person's own: audited as data, and an API token cannot make it.
    let tok = env.token_client_in("user1", "main", auth::Level::User);
    assert_denied(&patch(&tok, r#"{"language":"de"}"#), "role", "a token sets no preference");
}

fn system_audit(admin: &Client) -> Vec<Json> {
    let r = admin.get("/api/v1/system/audit?page_size=1000");
    assert_eq!(r.status, 200, "{}", r.text());
    r.json().arr("items").unwrap().to_vec()
}

#[test]
fn new_audit_entries_are_stored_as_code_and_params_and_older_free_text_still_reads() {
    let env = Env::new();
    // An older entry: free text written the old way.
    env.sys().audit_event("test", "local", Action::PermissionChange, Outcome::Success, "zed", "an old free text note").unwrap();
    env.sys().set_ai("dev1", true, "test").unwrap();
    env.sys().set_grant("dev2", "other", Some(auth::Grant::new(auth::Level::User)), "test").unwrap();
    env.sys().set_preferences("user1", Some(Some("fr".into())), None, "user1", "local").unwrap();
    let mut c = env.client();
    c.sign_in_fully("user1");
    let admin = env.elevated("admin1");
    let entries = system_audit(&admin);
    let by_code = |code: &str| entries.iter().find(|e| e.str("code") == Some(code)).unwrap_or_else(|| panic!("no entry with code {}", code)).clone();
    let ai = by_code("user.ai");
    assert_eq!(ai.str("detail"), Some("ai access on"));
    assert_eq!(ai.get("params").unwrap().boolean("on"), Some(true));
    let g = entries.iter().find(|e| e.str("code") == Some("grant.changed") && e.get("params").and_then(|p| p.str("db")) == Some("other")).expect("the grant on other").clone();
    assert_eq!(g.str("detail"), Some("grant user on other"));
    assert_eq!((g.get("params").unwrap().str("role"), g.get("params").unwrap().str("db")), (Some("user"), Some("other")));
    let p = by_code("preferences.changed");
    assert_eq!(p.get("params").unwrap().str("language"), Some("fr"));
    assert_eq!(p.get("params").unwrap().get("locale"), Some(&Json::Null));
    assert!(p.str("detail").unwrap().contains("language fr"));
    let created = by_code("user.created");
    assert_eq!(created.get("params").unwrap().boolean("admin").is_some(), true);
    assert_eq!(by_code("signin.ok").str("detail"), Some("signed in"));
    // The older entry: its text as it is, no code, no params.
    let old = entries.iter().find(|e| e.str("detail") == Some("an old free text note")).expect("the old entry");
    assert!(old.get("code").is_none() && old.get("params").is_none(), "{}", old.to_text());
    // A refused sign-in is data too.
    let mut bad = env.client();
    assert_eq!(bad.sign_in("user1", "not the password").status, 401);
    let entries = system_audit(&admin);
    let refused = entries.iter().find(|e| e.str("code") == Some("signin.refused")).expect("a refused sign-in");
    assert_eq!(refused.get("params").unwrap().str("why"), Some("wrong_password"));
    assert_eq!(refused.str("detail"), Some("wrong password"));
    // The chain verifies across both kinds.
    let v = admin.get("/api/v1/system/audit/verify");
    assert_eq!(v.status, 200, "{}", v.text());
    assert_eq!(v.json().boolean("ok"), Some(true), "{}", v.text());
}
