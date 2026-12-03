// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! W2b: the form designer's server side - `POST /dbs/{db}/project/diff`, a fragment placed twice (its second placement's control
//! ids prefixed with the placement's id and `__`) and the `control` member of a diagnostic that is about a control.  The designer
//! page itself is held by `browser_designer` and the Deno tests (`formdesignlib_test.js`).

mod common;

use auth::jx::Get;
use auth::Level;
use common::*;
use text::json::{self, Json};

const DB: &str = "/api/v1/dbs/main";
const APP: &str = "/api/v1/dbs/main/apps/shop";

fn esc(s: &str) -> String {
    let mut o = String::new();
    json::write_string(&mut o, s);
    o
}

fn change(dev: &Client, body: &str) {
    let r = dev.post(&format!("{}/catalog/changes", DB), body);
    assert_eq!(r.status, 200, "{} -> {}", body, r.text());
}

struct Fx {
    #[allow(dead_code)]
    env: Env,
    dev: Client,
    admin: Client,
}

/// ORDERS (STATUS, QTY, NOTE) over a promoting environment.
fn catalog() -> Fx {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    assert_eq!(dev.post(&format!("{}/files", DB), r#"{"name":"ORDERS"}"#).status, 201);
    for (n, pos, ty) in [("STATUS", 1, "text"), ("QTY", 2, "integer"), ("NOTE", 3, "text")] {
        change(&dev, &format!(r#"{{"op":"define_field","file":"ORDERS","name":"{}","pos":{},"type":"{}"}}"#, n, pos, ty));
    }
    let admin = env.elevated("admin1");
    Fx { env, dev, admin }
}

fn deploy(fx: &Fx, files: &[(String, String)]) -> Resp {
    let f: Vec<String> = files.iter().map(|(n, s)| format!("{}:{}", esc(n), esc(s))).collect();
    fx.dev.post(&format!("{}/deployments", DB), &format!("{{\"programs\":{{}},\"files\":{{{}}}}}", f.join(",")))
}

fn go_live(fx: &Fx, files: &[(String, String)]) {
    let r = deploy(fx, files);
    assert_eq!(r.status, 201, "{}", r.text());
    assert_eq!(fx.dev.promote_as_dev1("main", r.json().num("version").unwrap()).status, 200);
    assert_eq!(fx.admin.send("PATCH", &format!("{}/settings", DB), &[], Some(r#"{"apps_enabled":true}"#)).status, 200);
    assert_eq!(fx.admin.send("PUT", &format!("{}/audience", APP), &[], Some(r#"{"roles":["user"],"people":["dev1"]}"#)).status, 200);
}

fn app() -> (String, String) {
    ("apps/shop.app.json".to_string(), r#"{"webmv":1,"title":"Shop","menu":[{"label":"Orders","form":"f"}]}"#.to_string())
}

fn diff(fx: &Fx, files: &[(&str, &str)]) -> Resp {
    let f: Vec<String> = files.iter().map(|(n, s)| format!("{}:{}", esc(n), esc(s))).collect();
    fx.dev.post(&format!("{}/project/diff", DB), &format!("{{\"files\":{{{}}}}}", f.join(",")))
}

fn lists(j: &Json, path: &str) -> (Vec<String>, Vec<String>, Vec<String>) {
    let f = j.get("files").unwrap().get(path).unwrap_or_else(|| panic!("no {} in {}", path, j.to_text()));
    let l = |k: &str| f.arr(k).unwrap().iter().map(|x| x.as_str_owned()).collect::<Vec<String>>();
    (l("added"), l("removed"), l("changed"))
}

trait Own {
    fn as_str_owned(&self) -> String;
}
impl Own for Json {
    fn as_str_owned(&self) -> String {
        match self {
            Json::Str(s) => s.clone(),
            other => panic!("not a string: {}", other.to_text()),
        }
    }
}

const FORM: &str = r#"{"webmv":1,"file":"ORDERS","allow":["read","update"],"controls":[
  {"id":"main","kind":"section","label":"Order","controls":[
    {"id":"status","kind":"field","bind":{"field":"status"}},
    {"id":"qty","kind":"field","bind":{"field":"qty"},"anchor":{"desktop":2}}]},
  {"id":"intro","kind":"text","label":"Hello"},
  {"id":"save","kind":"button","label":"Save","action":"save"}]}"#;

const BAR: &str = r#"{"webmv":1,"title":"Bar","controls":[{"id":"hello","kind":"text","label":"Hi"},{"id":"go","kind":"button","label":"Save","action":"save"}]}"#;

#[test]
fn the_diff_lists_the_controls_added_removed_and_changed_by_id_against_the_live_version() {
    let fx = catalog();
    go_live(&fx, &[("forms/f.form.json".into(), FORM.into()), app()]);
    // a file that is the same (members in another order too) has three empty lists
    let same = r#"{"file":"ORDERS","webmv":1,"allow":["read","update"],"controls":[
      {"kind":"section","id":"main","label":"Order","controls":[
        {"id":"status","kind":"field","bind":{"field":"status"}},
        {"id":"qty","kind":"field","anchor":{"desktop":2},"bind":{"field":"qty"}}]},
      {"id":"intro","kind":"text","label":"Hello"},
      {"id":"save","kind":"button","label":"Save","action":"save"}]}"#;
    let r = diff(&fx, &[("forms/f.form.json", same)]);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().to_text(), r#"{"files":{"forms/f.form.json":{"added":[],"removed":[],"changed":[]}}}"#);
    // one control added, one removed, one changed
    let edited = FORM.replace(r#"{"id":"intro","kind":"text","label":"Hello"}"#, r#"{"id":"outro","kind":"text","label":"Bye"}"#).replace(r#""anchor":{"desktop":2}"#, r#""anchor":{"desktop":4}"#);
    let (a, r_, c) = lists(&diff(&fx, &[("forms/f.form.json", &edited)]).json(), "forms/f.form.json");
    assert_eq!((a, r_, c), (vec!["outro".to_string()], vec!["intro".to_string()], vec!["qty".to_string()]));
    // a move to another parent is changed, never a remove plus an add; so is a move within the same parent
    let moved = r#"{"webmv":1,"file":"ORDERS","allow":["read","update"],"controls":[
      {"id":"main","kind":"section","label":"Order","controls":[
        {"id":"status","kind":"field","bind":{"field":"status"}}]},
      {"id":"qty","kind":"field","bind":{"field":"qty"},"anchor":{"desktop":2}},
      {"id":"save","kind":"button","label":"Save","action":"save"},
      {"id":"intro","kind":"text","label":"Hello"}]}"#;
    let (a, r_, c) = lists(&diff(&fx, &[("forms/f.form.json", moved)]).json(), "forms/f.form.json");
    assert!(a.is_empty() && r_.is_empty(), "{:?} {:?}", a, r_);
    assert!(c.contains(&"qty".to_string()) && c.contains(&"intro".to_string()) || c.contains(&"qty".to_string()) && c.contains(&"save".to_string()), "{:?}", c);
    // a new file has every control added; a fragment is diffed by its controls' ids
    let r = diff(&fx, &[("forms/new.form.json", FORM), ("fragments/bar.fragment.json", BAR)]);
    let j = r.json();
    let (a, r_, c) = lists(&j, "forms/new.form.json");
    assert_eq!((a, r_.len(), c.len()), (vec!["main", "status", "qty", "intro", "save"].into_iter().map(String::from).collect(), 0, 0));
    assert_eq!(lists(&j, "fragments/bar.fragment.json").0, ["hello", "go"]);
}

#[test]
fn the_diff_refuses_what_is_not_files_of_the_project_and_is_for_a_developer_and_stores_nothing() {
    let fx = catalog();
    go_live(&fx, &[("forms/f.form.json".into(), FORM.into()), app()]);
    let before = fx.dev.get(&format!("{}/deployments", DB)).json().to_text();
    for body in [r#"{"files":[]}"#, r#"{"files":"x"}"#, "{}", r#"{"files":{"forms/f.form.json":5}}"#, r#"{"files":{"nothing.txt":"{}"}}"#, r#"{"files":{"forms/f.form.json":"{not json"}}"#] {
        let r = fx.dev.post(&format!("{}/project/diff", DB), body);
        assert_eq!((r.status, r.json().str("code").map(String::from)), (400, Some("request.invalid".into())), "{} -> {}", body, r.text());
    }
    let user = fx.env.token_client("user1", Level::User);
    assert_eq!(user.post(&format!("{}/project/diff", DB), r#"{"files":{}}"#).status, 403);
    assert_eq!(fx.dev.get(&format!("{}/deployments", DB)).json().to_text(), before, "the diff stores nothing");
    // OpenAPI lists the route as agent-callable
    let doc = fx.dev.get("/api/v1/openapi.json").json();
    let op = doc.get("paths").unwrap().get("/dbs/{db}/project/diff").and_then(|p| p.get("post")).expect("the route is in the document");
    assert_eq!(op.str("operationId"), Some("diffProject"));
}

#[test]
fn a_fragment_placed_twice_prefixes_the_ids_of_every_placement_after_the_first() {
    let fx = catalog();
    let form = r#"{"webmv":1,"file":"ORDERS","allow":["read","update"],"controls":[
      {"id":"top","kind":"fragment","use":"bar"},
      {"id":"status","kind":"field","bind":{"field":"status"}},
      {"id":"bottom","kind":"fragment","use":"bar"}]}"#;
    go_live(&fx, &[("forms/f.form.json".into(), form.into()), ("fragments/bar.fragment.json".into(), BAR.into()), app()]);
    let menu = fx.dev.get(APP).json();
    let resolved = menu.arr("menu").unwrap()[0].get("resolved").unwrap().clone();
    let ids: Vec<&str> = resolved.arr("controls").unwrap().iter().map(|c| c.str("id").unwrap()).collect();
    assert_eq!(ids, ["hello", "go", "status", "bottom__hello", "bottom__go"]);
    // pull keeps the placements, not the placed controls
    let v = fx.dev.get(&format!("{}/deployments", DB)).json();
    let live = v.num("live").unwrap();
    let d = fx.dev.get(&format!("{}/deployments/{}?source=true", DB, live)).json();
    let text = d.arr("files").unwrap().iter().find(|f| f.str("path") == Some("forms/f.form.json")).unwrap().str("text").unwrap().to_string();
    assert!(text.contains(r#""use":"bar""#) && !text.contains("bottom__"), "{}", text);
    // a form that already has the prefixed id clashes after prefixing: refused, naming the id and the control
    let clash = form.replace(r#"{"id":"status","kind":"field","bind":{"field":"status"}}"#, r#"{"id":"bottom__go","kind":"text","label":"x"}"#);
    let r = deploy(&fx, &[("forms/f.form.json".into(), clash), ("fragments/bar.fragment.json".into(), BAR.into()), app()]);
    assert_eq!(r.status, 422, "{}", r.text());
    let ds = r.json();
    let d = ds.arr("diagnostics").unwrap().iter().find(|d| d.str("code") == Some("form.duplicate_id")).unwrap_or_else(|| panic!("{}", r.text())).clone();
    assert!(d.str("message").unwrap().contains("bottom__go"), "{}", d.to_text());
    assert_eq!(d.str("control"), Some("bottom__go"));
}

#[test]
fn a_diagnostic_about_a_control_names_it_in_a_control_member() {
    let fx = catalog();
    let form = r#"{"webmv":1,"file":"ORDERS","allow":["read"],"controls":[
      {"id":"ok","kind":"field","bind":{"field":"status"}},
      {"id":"ghost","kind":"field","bind":{"field":"nosuch"}},
      {"id":"mute","kind":"button","label":"Nothing"},
      {"id":"ok2","kind":"section","controls":[{"id":"deep","kind":"field","bind":{"field":"zzz"}}]}]}"#;
    let r = fx.dev.post(&format!("{}/check", DB), &format!("{{\"kind\":\"project\",\"programs\":{{}},\"files\":{{\"forms/f.form.json\":{}}}}}", esc(form)));
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    let ds = j.arr("diagnostics").unwrap();
    let of = |code: &str| ds.iter().find(|d| d.str("code") == Some(code)).unwrap_or_else(|| panic!("no {} in {}", code, r.text())).str("control").map(String::from);
    assert_eq!(of("form.button_no_action"), Some("mute".into()));
    let controls: Vec<Option<&str>> = ds.iter().map(|d| d.str("control")).collect();
    assert!(controls.contains(&Some("ghost")) && controls.contains(&Some("deep")), "{}", r.text());
    // `resolve: true` (the designer's preview) adds the forms of a clean bundle as they would be frozen; without it the answer has no `forms`
    let good = |resolve: &str| fx.dev.post(&format!("{}/check", DB), &format!("{{\"kind\":\"project\",\"programs\":{{}}{},\"files\":{{\"forms/f.form.json\":{}}}}}", resolve, esc(FORM)));
    let r = good(",\"resolve\":true");
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    let forms = j.arr("forms").unwrap_or_else(|| panic!("no forms in {}", r.text()));
    assert_eq!(forms.len(), 1);
    assert_eq!(forms[0].str("name"), Some("f"));
    assert_eq!(forms[0].arr("controls").unwrap().len(), 5);
    // as an app describes it: the binds name the stable ids of the answer's fields (STATUS is field 1), not their places
    let status = forms[0].arr("controls").unwrap().iter().find(|c| c.str("id") == Some("status")).unwrap();
    assert_eq!(status.get("bind").unwrap().to_text(), r#"{"field":"1"}"#);
    assert_eq!(forms[0].get("capabilities").unwrap().get("update"), Some(&Json::Bool(true)));
    assert!(good("").json().get("forms").is_none());
    // a diagnostic that is about no control has no such member
    let r = fx.dev.post(&format!("{}/check", DB), &format!("{{\"kind\":\"project\",\"programs\":{{}},\"files\":{{\"forms/f.form.json\":{}}}}}", esc(r#"{"webmv":1,"file":"NOSUCH"}"#)));
    for d in r.json().arr("diagnostics").unwrap() {
        assert!(d.get("control").is_none(), "{}", d.to_text());
    }
}
