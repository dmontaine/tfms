// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! W2a: the form format grows (`controls`, `anchor`, fragments) and the project explorer (`/project/tree`, `/project/uses`).
//! The first test is the backward-compatibility rule: forms written before the round deploy, and the resolved form an app's answer
//! carries is byte for byte what the build before the round made of them (the strings below were recorded from that build).

mod common;

use auth::jx::Get;
use auth::Level;
use common::*;
use text::json;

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

/// The catalog the forms are over: CUSTOMERS (NAME), ORDERS (STATUS, QTY, PAID, NOTE, CUSTOMER ref, LINES group of ITEM and LQTY, TAGS).
fn catalog() -> Fx {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    for f in ["CUSTOMERS", "ORDERS"] {
        assert_eq!(dev.post(&format!("{}/files", DB), &format!("{{\"name\":\"{}\"}}", f)).status, 201);
    }
    change(&dev, r#"{"op":"define_field","file":"CUSTOMERS","name":"NAME","pos":1,"type":"text"}"#);
    for (n, pos, ty, extra) in [
        ("CUSTOMER", 1, "ref", r#","ref":{"file":"CUSTOMERS","reverse":"ORDERS_PLACED"}"#),
        ("STATUS", 2, "text", ""),
        ("QTY", 3, "integer", ""),
        ("PAID", 4, "boolean", ""),
        ("NOTE", 5, "text", ""),
        ("ITEM", 6, "text", r#","shape":"multi","group":"LINES""#),
        ("LQTY", 7, "integer", r#","shape":"multi","group":"LINES""#),
        ("TAGS", 8, "text", r#","shape":"multi""#),
    ] {
        change(&dev, &format!(r#"{{"op":"define_field","file":"ORDERS","name":"{}","pos":{},"type":"{}"{}}}"#, n, pos, ty, extra));
    }
    let admin = env.elevated("admin1");
    Fx { env, dev, admin }
}

/// Deploys `files` (path, text) and `programs`, promotes the version, switches the apps on and gives the app `shop` to the role user.
fn deploy(fx: &Fx, programs: &[(&str, &str)], files: &[(String, String)]) -> Resp {
    let p: Vec<String> = programs.iter().map(|(n, s)| format!("{}:{}", esc(n), esc(s))).collect();
    let f: Vec<String> = files.iter().map(|(n, s)| format!("{}:{}", esc(n), esc(s))).collect();
    fx.dev.post(&format!("{}/deployments", DB), &format!("{{\"programs\":{{{}}},\"files\":{{{}}}}}", p.join(","), f.join(",")))
}

fn go_live(fx: &Fx, files: &[(String, String)], programs: &[(&str, &str)]) {
    let r = deploy(fx, programs, files);
    assert_eq!(r.status, 201, "{}", r.text());
    assert_eq!(fx.dev.promote_as_dev1("main", r.json().num("version").unwrap()).status, 200);
    let r = fx.admin.send("PATCH", &format!("{}/settings", DB), &[], Some(r#"{"apps_enabled":true}"#));
    assert_eq!(r.status, 200, "{}", r.text());
    let r = fx.admin.send("PUT", &format!("{}/audience", APP), &[], Some(r#"{"roles":["user"],"people":["dev1"]}"#));
    assert_eq!(r.status, 200, "{}", r.text());
}

fn app_of(menu: &[(&str, &str)]) -> (String, String) {
    let items: Vec<String> = menu.iter().map(|(l, f)| format!(r#"{{"label":"{}","form":"{}"}}"#, l, f)).collect();
    ("apps/shop.app.json".to_string(), format!(r#"{{"webmv":1,"title":"Shop","menu":[{}]}}"#, items.join(",")))
}

const SAVE_PROG: &str = "subroutine order_save(record as json, result as json out) api\n   result = '{}'\n   return\nend\n";

// ---- forms written before this round -----------------------------------------------------------------

const OLD_GEN: &str = r#"{"webmv":1,"file":"ORDERS","allow":["read","create","update"]}"#;
const OLD_PLAIN: &str = r#"{"webmv":1,"file":"ORDERS","sections":[{"fields":["status","qty"]}]}"#;
const OLD_RICH: &str = r#"{
  "webmv": 1, "title": "Orders", "file": "ORDERS",
  "allow": ["read", "create", "update", "delete"],
  "where": "STATUS <> 'void'",
  "list": {"columns": ["status", "qty"], "sort": [{"field": "qty", "desc": true}], "filters": ["status"]},
  "sections": [
    {"title": "Order", "fields": ["status", {"field": "qty", "label": "How many", "help": "Units ordered"}, "paid", "customer", "customer.name", {"field": "note", "widget": "textarea", "hidden": true}]},
    {"title": "Lines", "fields": ["item", "lqty", "tags"]}
  ],
  "defaults": {"status": "open"},
  "rules": [{"when": "paid = TRUE", "then": "readonly", "fields": ["qty"]}, {"when": "status = 'rush'", "then": "require", "fields": ["note"]}],
  "handlers": {"save": "order_save"}
}"#;
const OLD_SELECTED: &str = r#"{"webmv":1,"title":"Read only","file":"ORDERS","sections":[{"fields":[{"field":"status","readonly":true},{"ref":"customer.name"}]}]}"#;

/// What the build before this round answered for each form (the `resolved` member of the app's menu entry).
const GOLDEN_GEN: &str = r#"{"name":"gen","title":null,"capabilities":{"read":true,"create":true,"update":true,"delete":false},"fields":[{"id":"1","key":"customer","name":"CUSTOMER","label":"CUSTOMER","type":"ref","shape":"single","widget":"lookup","help":null,"hidden":false,"readonly":false,"writable":true,"required":false,"allowed":[],"masked":false,"group":null,"path":[]},{"id":"2","key":"status","name":"STATUS","label":"STATUS","type":"text","shape":"single","widget":"text","help":null,"hidden":false,"readonly":false,"writable":true,"required":false,"allowed":[],"masked":false,"group":null,"path":[]},{"id":"3","key":"qty","name":"QTY","label":"QTY","type":"integer","shape":"single","widget":"number","help":null,"hidden":false,"readonly":false,"writable":true,"required":false,"allowed":[],"masked":false,"group":null,"path":[]},{"id":"4","key":"paid","name":"PAID","label":"PAID","type":"boolean","shape":"single","widget":"checkbox","help":null,"hidden":false,"readonly":false,"writable":true,"required":false,"allowed":[],"masked":false,"group":null,"path":[]},{"id":"5","key":"note","name":"NOTE","label":"NOTE","type":"text","shape":"single","widget":"text","help":null,"hidden":false,"readonly":false,"writable":true,"required":false,"allowed":[],"masked":false,"group":null,"path":[]},{"id":"6","key":"item","name":"ITEM","label":"ITEM","type":"text","shape":"multi","widget":"text","help":null,"hidden":false,"readonly":false,"writable":true,"required":false,"allowed":[],"masked":false,"group":"LINES","path":[]},{"id":"7","key":"lqty","name":"LQTY","label":"LQTY","type":"integer","shape":"multi","widget":"number","help":null,"hidden":false,"readonly":false,"writable":true,"required":false,"allowed":[],"masked":false,"group":"LINES","path":[]},{"id":"8","key":"tags","name":"TAGS","label":"TAGS","type":"text","shape":"multi","widget":"text","help":null,"hidden":false,"readonly":false,"writable":true,"required":false,"allowed":[],"masked":false,"group":null,"path":[]}],"sections":[{"title":null,"fields":["1","2","3","4","5","6","7","8"]}],"groups":[{"name":"LINES","members":["6","7"]}],"defaults":{},"rules":[],"list":null,"handlers":{"load":false,"save":false}}"#;
const GOLDEN_PLAIN: &str = r#"{"name":"plain","title":null,"capabilities":{"read":true,"create":false,"update":false,"delete":false},"fields":[{"id":"2","key":"status","name":"STATUS","label":"STATUS","type":"text","shape":"single","widget":"text","help":null,"hidden":false,"readonly":true,"writable":false,"required":false,"allowed":[],"masked":false,"group":null,"path":[]},{"id":"3","key":"qty","name":"QTY","label":"QTY","type":"integer","shape":"single","widget":"number","help":null,"hidden":false,"readonly":true,"writable":false,"required":false,"allowed":[],"masked":false,"group":null,"path":[]}],"sections":[{"title":null,"fields":["2","3"]}],"groups":[],"defaults":{},"rules":[],"list":null,"handlers":{"load":false,"save":false}}"#;
const GOLDEN_RICH: &str = r#"{"name":"rich","title":"Orders","capabilities":{"read":true,"create":true,"update":true,"delete":true},"fields":[{"id":"2","key":"status","name":"STATUS","label":"STATUS","type":"text","shape":"single","widget":"text","help":null,"hidden":false,"readonly":false,"writable":true,"required":false,"allowed":[],"masked":false,"group":null,"path":[]},{"id":"3","key":"qty","name":"QTY","label":"How many","type":"integer","shape":"single","widget":"number","help":"Units ordered","hidden":false,"readonly":false,"writable":true,"required":false,"allowed":[],"masked":false,"group":null,"path":[]},{"id":"4","key":"paid","name":"PAID","label":"PAID","type":"boolean","shape":"single","widget":"checkbox","help":null,"hidden":false,"readonly":false,"writable":true,"required":false,"allowed":[],"masked":false,"group":null,"path":[]},{"id":"1","key":"customer","name":"CUSTOMER","label":"CUSTOMER","type":"ref","shape":"single","widget":"lookup","help":null,"hidden":false,"readonly":false,"writable":true,"required":false,"allowed":[],"masked":false,"group":null,"path":[]},{"id":"1.1","key":"customer.name","name":"NAME","label":"NAME","type":"text","shape":"single","widget":"text","help":null,"hidden":false,"readonly":true,"writable":false,"required":false,"allowed":[],"masked":false,"group":null,"path":["CUSTOMER"]},{"id":"5","key":"note","name":"NOTE","label":"NOTE","type":"text","shape":"single","widget":"textarea","help":null,"hidden":true,"readonly":false,"writable":false,"required":false,"allowed":[],"masked":false,"group":null,"path":[]},{"id":"6","key":"item","name":"ITEM","label":"ITEM","type":"text","shape":"multi","widget":"text","help":null,"hidden":false,"readonly":false,"writable":true,"required":false,"allowed":[],"masked":false,"group":"LINES","path":[]},{"id":"7","key":"lqty","name":"LQTY","label":"LQTY","type":"integer","shape":"multi","widget":"number","help":null,"hidden":false,"readonly":false,"writable":true,"required":false,"allowed":[],"masked":false,"group":"LINES","path":[]},{"id":"8","key":"tags","name":"TAGS","label":"TAGS","type":"text","shape":"multi","widget":"text","help":null,"hidden":false,"readonly":false,"writable":true,"required":false,"allowed":[],"masked":false,"group":null,"path":[]}],"sections":[{"title":"Order","fields":["2","3","4","1","1.1","5"]},{"title":"Lines","fields":["6","7","8"]}],"groups":[{"name":"LINES","members":["6","7"]}],"defaults":{"status":"open"},"rules":[{"when":"paid = TRUE","tree":{"t":"cmp","op":"eq","l":{"k":"field","v":"paid"},"r":{"k":"bool","v":true}},"then":"readonly","fields":["qty"]},{"when":"status = 'rush'","tree":{"t":"cmp","op":"eq","l":{"k":"field","v":"status"},"r":{"k":"str","v":"rush"}},"then":"require","fields":["note"]}],"list":{"columns":["status","qty"],"sort":[{"field":"qty","desc":true}],"filters":["status"]},"handlers":{"load":false,"save":true}}"#;
const GOLDEN_SELECTED: &str = r#"{"name":"selected","title":"Read only","capabilities":{"read":true,"create":false,"update":false,"delete":false},"fields":[{"id":"2","key":"status","name":"STATUS","label":"STATUS","type":"text","shape":"single","widget":"text","help":null,"hidden":false,"readonly":true,"writable":false,"required":false,"allowed":[],"masked":false,"group":null,"path":[]},{"id":"1.1","key":"customer.name","name":"NAME","label":"NAME","type":"text","shape":"single","widget":"text","help":null,"hidden":false,"readonly":true,"writable":false,"required":false,"allowed":[],"masked":false,"group":null,"path":["CUSTOMER"]}],"sections":[{"title":null,"fields":["2","1.1"]}],"groups":[],"defaults":{},"rules":[],"list":null,"handlers":{"load":false,"save":false}}"#;

fn old_files() -> Vec<(String, String)> {
    vec![
        ("forms/gen.form.json".into(), OLD_GEN.into()),
        ("forms/plain.form.json".into(), OLD_PLAIN.into()),
        ("forms/rich.form.json".into(), OLD_RICH.into()),
        ("forms/selected.form.json".into(), OLD_SELECTED.into()),
        app_of(&[("Generated", "gen"), ("Plain", "plain"), ("Rich", "rich"), ("Selected", "selected")]),
    ]
}

#[test]
fn forms_written_before_the_round_resolve_byte_for_byte_as_they_did() {
    let fx = catalog();
    go_live(&fx, &old_files(), &[("order_save", SAVE_PROG)]);
    let r = fx.dev.get(APP);
    assert_eq!(r.status, 200, "{}", r.text());
    let menu = r.json();
    let menu = menu.arr("menu").unwrap().clone();
    let resolved: Vec<String> = menu.iter().map(|m| m.get("resolved").unwrap().to_text()).collect();
    let mut changed = String::new();
    for (i, (name, golden)) in [("gen", GOLDEN_GEN), ("plain", GOLDEN_PLAIN), ("rich", GOLDEN_RICH), ("selected", GOLDEN_SELECTED)].iter().enumerate() {
        if &resolved[i] != golden {
            changed.push_str(&format!("\nthe resolved form {} changed:\n{}\n", name, resolved[i]));
        }
    }
    assert!(changed.is_empty(), "{}", changed);
}

#[test]
fn the_old_forms_still_check_clean_beside_new_ones_and_say_nothing_of_controls() {
    let fx = catalog();
    let mut files = old_files();
    files.push(("forms/ctl.form.json".into(), CTL_FORM.into()));
    files.push(("fragments/notes.fragment.json".into(), NOTES_FRAGMENT.into()));
    go_live(&fx, &files, &[("order_save", SAVE_PROG)]);
    let menu = fx.dev.get(APP).json();
    for m in menu.arr("menu").unwrap() {
        let r = m.get("resolved").unwrap();
        // only a form written with controls carries the member, and an old form carries it in no shape at all
        assert_eq!(r.get("controls").is_some(), r.str("name") == Some("ctl"), "{}", r.to_text());
    }
}

// ---- controls ------------------------------------------------------------------------------------------------

const CTL_FORM: &str = r#"{
  "webmv": 1, "title": "Order", "file": "ORDERS", "allow": ["read", "create", "update", "delete"],
  "controls": [
    {"id": "main", "kind": "section", "label": "Order", "controls": [
      {"id": "status", "kind": "field", "bind": {"field": "status"}, "anchor": {"phone": "full", "tablet": 2, "desktop": 2}},
      {"id": "qty", "kind": "field", "bind": {"field": "qty"}, "label": "How many", "help": "Units ordered", "anchor": {"desktop": 2, "grow": true}},
      {"id": "cust", "kind": "field", "bind": {"field": "customer"}},
      {"id": "cname", "kind": "field", "bind": {"ref": "customer.name"}},
      {"id": "intro", "kind": "text", "label": "Fill in the order", "anchor": {"phone": "hide"}}
    ]},
    {"id": "tabs1", "kind": "tabs", "controls": [
      {"id": "t_lines", "kind": "tab", "label": "Lines", "controls": [{"id": "lines", "kind": "table", "bind": {"group": "LINES"}}]},
      {"id": "t_more", "kind": "tab", "label": "More", "controls": [
        {"id": "cols", "kind": "columns", "count": 2, "controls": [
          {"id": "note", "kind": "field", "bind": {"field": "note"}},
          {"id": "tags", "kind": "field", "bind": {"field": "tags"}}
        ]}
      ]}
    ]},
    {"id": "save", "kind": "button", "label": "Save it", "action": "save"},
    {"id": "total", "kind": "computed", "label": "Total"}
  ]
}"#;

const NOTES_FRAGMENT: &str = r#"{"webmv":1,"title":"Notes","controls":[{"id":"note","kind":"field","bind":{"field":"note"}},{"id":"tags","kind":"field","bind":{"field":"tags"},"anchor":{"desktop":2}}]}"#;

fn ids_of(form: &Json) -> Vec<String> {
    form.arr("controls").unwrap().iter().map(|c| c.str("id").unwrap().to_string()).collect()
}

fn resolved_of(fx: &Fx, name: &str) -> Json {
    let menu = fx.dev.get(APP).json();
    menu.arr("menu").unwrap().iter().find(|m| m.str("form") == Some(name)).unwrap_or_else(|| panic!("no form {}", name)).get("resolved").unwrap().clone()
}

use text::json::Json;

#[test]
fn a_form_of_controls_deploys_and_the_answer_lists_them_depth_first_with_their_binds_and_anchors() {
    let fx = catalog();
    go_live(&fx, &[("forms/ctl.form.json".into(), CTL_FORM.into()), app_of(&[("Order", "ctl")])], &[]);
    let r = resolved_of(&fx, "ctl");
    assert_eq!(ids_of(&r), ["main", "status", "qty", "cust", "cname", "intro", "tabs1", "t_lines", "lines", "t_more", "cols", "note", "tags", "save", "total"]);
    let c = |id: &str| r.arr("controls").unwrap().iter().find(|c| c.str("id") == Some(id)).unwrap().clone();
    // the nesting: kind, depth and the container's id
    assert_eq!((c("status").str("kind"), c("status").num("depth"), c("status").str("parent")), (Some("field"), Some(1), Some("main")));
    assert_eq!((c("main").num("depth"), c("main").get("parent")), (Some(0), Some(&Json::Null)));
    assert_eq!((c("note").num("depth"), c("note").str("parent")), (Some(3), Some("cols")));
    assert_eq!(c("cols").num("count"), Some(2));
    // a bind is resolved to the stable field id of the answer's `fields`
    assert_eq!(c("status").get("bind").unwrap().to_text(), r#"{"field":"2"}"#);
    assert_eq!(c("cname").get("bind").unwrap().to_text(), r#"{"ref":"1.1"}"#);
    assert_eq!(c("lines").get("bind").unwrap().to_text(), r#"{"group":"LINES","fields":["6","7"]}"#);
    assert!(c("intro").get("bind").is_none() && c("total").get("bind").is_none());
    // anchors, labels, help and the button's action are carried
    assert_eq!(c("status").get("anchor").unwrap().to_text(), r#"{"phone":"full","tablet":2,"desktop":2}"#);
    assert_eq!(c("qty").get("anchor").unwrap().to_text(), r#"{"desktop":2,"grow":true}"#);
    assert_eq!((c("qty").str("label"), c("qty").str("help")), (Some("How many"), Some("Units ordered")));
    assert_eq!((c("save").str("action"), c("intro").str("label")), (Some("save"), Some("Fill in the order")));
    // the fields the controls show are the form's fields, in that order, with the same members as ever
    let keys: Vec<&str> = r.arr("fields").unwrap().iter().map(|f| f.str("key").unwrap()).collect();
    assert_eq!(keys, ["status", "qty", "customer", "customer.name", "item", "lqty", "note", "tags"]);
    assert_eq!(r.arr("sections").unwrap().len(), 1);
    assert_eq!(r.arr("groups").unwrap().len(), 1);
    // the label of a field control is the field's own when none is given
    let status = r.arr("fields").unwrap().iter().find(|f| f.str("key") == Some("status")).unwrap();
    assert_eq!(status.str("label"), Some("STATUS"));
    let qty = r.arr("fields").unwrap().iter().find(|f| f.str("key") == Some("qty")).unwrap();
    assert_eq!((qty.str("label"), qty.str("help"), qty.boolean("writable")), (Some("How many"), Some("Units ordered"), Some(true)));
    // the same form still serves its records through the form's fields
    let put = fx.dev.put(&format!("{}/forms/ctl/records/N1", APP), &[("If-None-Match", "*")], r#"{"fields":{"status":"open","qty":"3","note":"x","tags":["a","b"]}}"#);
    assert_eq!(put.status, 201, "{}", put.text());
}

fn check_codes(fx: &Fx, files: &[(String, String)]) -> Vec<String> {
    let f: Vec<String> = files.iter().map(|(n, s)| format!("{}:{}", esc(n), esc(s))).collect();
    let r = fx.dev.post(&format!("{}/check", DB), &format!("{{\"kind\":\"project\",\"programs\":{{}},\"files\":{{{}}}}}", f.join(",")));
    assert_eq!(r.status, 200, "{}", r.text());
    r.json().arr("diagnostics").unwrap().iter().filter(|d| d.str("severity") != Some("warning")).map(|d| d.str("code").unwrap().to_string()).collect()
}

fn form_with(controls: &str) -> Vec<(String, String)> {
    vec![("forms/f.form.json".into(), format!(r#"{{"webmv":1,"file":"ORDERS","allow":["read","update"],"controls":{}}}"#, controls))]
}

#[test]
fn what_is_not_built_yet_is_valid_to_write_and_refused_at_deploy_naming_its_round() {
    let fx = catalog();
    let one = |ctl: &str| check_codes(&fx, &form_with(&format!("[{}]", ctl)));
    // events and rights: accepted by the schema, refused with the round that builds them
    assert_eq!(one(r#"{"id":"s","kind":"field","bind":{"field":"status"},"events":["on_change"]}"#), ["form.event_not_built"]);
    assert_eq!(one(r#"{"id":"s","kind":"field","bind":{"field":"status"},"events":{"on_change":"s__on_change"}}"#), ["form.event_not_built"]);
    assert_eq!(one(r#"{"id":"s","kind":"field","bind":{"field":"status"},"rights":{"read":["user"]}}"#), ["form.rights_not_built"]);
    // binds: same_key, children, param
    for bind in [r#"{"same_key":"CREDIT.LIMIT"}"#, r#"{"children":"ORDER_LINES"}"#, r#"{"param":"region"}"#] {
        assert_eq!(one(&format!(r#"{{"id":"s","kind":"field","bind":{}}}"#, bind)), ["form.bind_not_built"], "{}", bind);
    }
    // lookups are F12 / F13: refused, never silently shown as a plain ref
    assert_eq!(one(r#"{"id":"s","kind":"lookup","bind":{"field":"customer"}}"#), ["form.kind_not_built"]);
    assert_eq!(one(r#"{"id":"s","kind":"list_lookup","bind":{"field":"customer"}}"#), ["form.kind_not_built"]);
    // the message names the round
    let r = fx.dev.post(&format!("{}/check", DB), &format!("{{\"kind\":\"project\",\"programs\":{{}},\"files\":{{{}:{}}}}}", esc("forms/f.form.json"), esc(&form_with(r#"[{"id":"s","kind":"field","bind":{"children":"X"}}]"#)[0].1)));
    assert!(r.text().contains("W2d"), "{}", r.text());
    let r = fx.dev.post(&format!("{}/check", DB), &format!("{{\"kind\":\"project\",\"programs\":{{}},\"files\":{{{}:{}}}}}", esc("forms/f.form.json"), esc(&form_with(r#"[{"id":"s","kind":"field","bind":{"same_key":"A.B"}}]"#)[0].1)));
    assert!(r.text().contains("C-SK"), "{}", r.text());
    let r = fx.dev.post(&format!("{}/check", DB), &format!("{{\"kind\":\"project\",\"programs\":{{}},\"files\":{{{}:{}}}}}", esc("forms/f.form.json"), esc(&form_with(r#"[{"id":"s","kind":"field","bind":{"field":"status"},"events":["on_click"]}]"#)[0].1)));
    assert!(r.text().contains("W2c"), "{}", r.text());
    let r = fx.dev.post(&format!("{}/check", DB), &format!("{{\"kind\":\"project\",\"programs\":{{}},\"files\":{{{}:{}}}}}", esc("forms/f.form.json"), esc(&form_with(r#"[{"id":"s","kind":"field","bind":{"field":"status"},"rights":["x"]}]"#)[0].1)));
    assert!(r.text().contains("W7"), "{}", r.text());
}

#[test]
fn buttons_need_an_allowed_built_in_action_and_the_other_rules_of_controls_hold() {
    let fx = catalog();
    let one = |ctl: &str| check_codes(&fx, &form_with(&format!("[{}]", ctl)));
    // the form allows read and update only
    for ok in ["save", "cancel", "next", "previous"] {
        assert!(one(&format!(r#"{{"id":"b","kind":"button","action":"{}"}}"#, ok)).is_empty(), "{}", ok);
    }
    assert_eq!(one(r#"{"id":"b","kind":"button","action":"new"}"#), ["form.button_not_allowed"]);
    assert_eq!(one(r#"{"id":"b","kind":"button","action":"delete"}"#), ["form.button_not_allowed"]);
    assert_eq!(one(r#"{"id":"b","kind":"button","label":"Go"}"#), ["form.button_no_action"]);
    assert_eq!(one(r#"{"id":"b","kind":"button","action":"explode"}"#), ["format.enum"]);
    // ids are unique; a text has its words; a field control is bound; a section is not
    assert_eq!(one(r#"{"id":"a","kind":"text","label":"x"},{"id":"a","kind":"text","label":"y"}"#), ["form.duplicate_id"]);
    assert_eq!(one(r#"{"id":"a","kind":"text"}"#), ["form.text_needs_label"]);
    assert_eq!(one(r#"{"id":"a","kind":"field"}"#), ["form.bind_missing"]);
    assert_eq!(one(r#"{"id":"a","kind":"section","bind":{"field":"status"}}"#), ["form.bind_not_allowed"]);
    assert_eq!(one(r#"{"id":"A","kind":"text","label":"x"}"#), ["format.pattern"]);
    // containers: tabs hold tabs, a tab is inside tabs, only containers hold controls
    assert_eq!(one(r#"{"id":"t","kind":"tabs","controls":[{"id":"x","kind":"text","label":"x"}]}"#), ["form.tabs_children"]);
    assert_eq!(one(r#"{"id":"t","kind":"tab","label":"x"}"#), ["form.tab_outside"]);
    assert_eq!(one(r#"{"id":"t","kind":"text","label":"x","controls":[]}"#), ["form.controls_not_here"]);
    assert_eq!(one(r#"{"id":"c","kind":"columns","count":5}"#), ["format.range"]);
    // binds resolve against the catalog; a table shows a group; a field is shown once
    assert_eq!(one(r#"{"id":"a","kind":"field","bind":{"field":"nosuch"}}"#), ["form.unknown_field"]);
    assert_eq!(one(r#"{"id":"a","kind":"field","bind":{"group":"NOSUCH"}}"#), ["form.unknown_group"]);
    assert_eq!(one(r#"{"id":"a","kind":"table","bind":{"field":"status"}}"#), ["form.table_needs_group"]);
    assert_eq!(one(r#"{"id":"a","kind":"field","bind":{"field":"status"}},{"id":"b","kind":"field","bind":{"field":"status"}}"#), ["form.duplicate_field"]);
    assert_eq!(one(r#"{"id":"a","kind":"field","bind":{"field":"status"},"props":{"widget":"checkbox"}}"#), ["form.widget_type"]);
    // a form has controls or sections, never both
    let both = vec![("forms/f.form.json".to_string(), r#"{"webmv":1,"file":"ORDERS","sections":[{"fields":["status"]}],"controls":[{"id":"a","kind":"field","bind":{"field":"qty"}}]}"#.to_string())];
    assert_eq!(check_codes(&fx, &both), ["form.sections_and_controls"]);
    // the whole good form is clean
    let good = vec![("forms/ctl.form.json".to_string(), CTL_FORM.to_string())];
    assert!(check_codes(&fx, &good).is_empty());
}

#[test]
fn a_fragment_is_resolved_at_deploy_and_holds_no_other_fragment() {
    let fx = catalog();
    let form = r#"{"webmv":1,"file":"ORDERS","allow":["read","update"],"controls":[{"id":"status","kind":"field","bind":{"field":"status"}},{"id":"more","kind":"fragment","use":"notes"},{"id":"end","kind":"text","label":"The end"}]}"#;
    go_live(&fx, &[("forms/f.form.json".into(), form.into()), ("fragments/notes.fragment.json".into(), NOTES_FRAGMENT.into()), app_of(&[("F", "f")])], &[]);
    let r = resolved_of(&fx, "f");
    // the placement is replaced by the fragment's controls, in place, depth first
    assert_eq!(ids_of(&r), ["status", "note", "tags", "end"]);
    let tags = r.arr("controls").unwrap().iter().find(|c| c.str("id") == Some("tags")).unwrap();
    assert_eq!(tags.get("anchor").unwrap().to_text(), r#"{"desktop":2}"#);
    assert_eq!(tags.get("bind").unwrap().to_text(), r#"{"field":"8"}"#);
    // problems: no such fragment, a fragment in a fragment, a fragment that places itself, an id taken twice
    let place = |frag: &str| vec![("forms/f.form.json".to_string(), form.replace("\"notes\"", &format!("\"{}\"", frag))), ("fragments/notes.fragment.json".to_string(), NOTES_FRAGMENT.to_string())];
    assert_eq!(check_codes(&fx, &place("nosuch")), ["form.unknown_fragment"]);
    let nested = r#"{"webmv":1,"controls":[{"id":"inner","kind":"fragment","use":"notes"}]}"#;
    let mut files = place("notes");
    files.push(("fragments/outer.fragment.json".into(), nested.into()));
    assert_eq!(check_codes(&fx, &files), ["fragment.nested"]);
    let mut files = place("outer");
    files.push(("fragments/outer.fragment.json".into(), nested.into()));
    let codes = check_codes(&fx, &files);
    assert!(codes.contains(&"fragment.nested".to_string()), "{:?}", codes);
    // a placement says only which fragment (the same fragment placed twice is W2b's: its second placement's ids are prefixed)
    let extra = form.replace(r#""use":"notes""#, r#""use":"notes","label":"x""#);
    assert_eq!(check_codes(&fx, &[("forms/f.form.json".to_string(), extra), ("fragments/notes.fragment.json".to_string(), NOTES_FRAGMENT.to_string())]), ["form.fragment_extra"]);
    let twice = form.replace(r#"{"id":"end","kind":"text","label":"The end"}"#, r#"{"id":"again","kind":"fragment","use":"notes"}"#);
    let codes = check_codes(&fx, &[("forms/f.form.json".to_string(), twice), ("fragments/notes.fragment.json".to_string(), NOTES_FRAGMENT.to_string())]);
    // the ids no longer clash (W2b), but a field is still shown once: the second placement's fields repeat the first's
    assert!(!codes.contains(&"form.duplicate_id".to_string()) && codes.contains(&"form.duplicate_field".to_string()), "{:?}", codes);
    // a fragment on its own is checked for its shape and its ids
    let dup = r#"{"webmv":1,"controls":[{"id":"a","kind":"text","label":"x"},{"id":"a","kind":"text","label":"y"}]}"#;
    assert_eq!(check_codes(&fx, &[("fragments/d.fragment.json".to_string(), dup.to_string())]), ["fragment.duplicate_id"]);
    assert_eq!(check_codes(&fx, &[("fragments/d.fragment.json".to_string(), r#"{"webmv":1,"controls":[]}"#.to_string())]), ["format.too_few"]);
    // a fragment file outside its folder is misplaced
    assert_eq!(check_codes(&fx, &[("forms/notes.fragment.json".to_string(), NOTES_FRAGMENT.to_string())]), ["project.misplaced"]);
}

#[test]
fn the_fragment_schema_is_served_and_a_form_schema_knows_controls() {
    let env = Env::new();
    let anon = env.client();
    let r = anon.get("/api/v1/schemas/fragment-1.json");
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().str("$id"), Some("urn:webmv:schema:fragment-1"));
    let f = anon.get("/api/v1/schemas/form-1.json").text();
    for w in ["controls", "anchor", "list_lookup", "same_key", "children", "param", "action", "count"] {
        assert!(f.contains(&format!("\"{}\"", w)), "{}", w);
    }
}

// ---- the project explorer -------------------------------------------------------------------------------------

fn walk(j: &Json, out: &mut Vec<(String, String, String)>) {
    if let (Some(k), Some(n), Some(o)) = (j.str("kind"), j.str("name"), j.str("open")) {
        out.push((k.to_string(), n.to_string(), o.to_string()));
    }
    if let Some(c) = j.arr("children") {
        c.iter().for_each(|x| walk(x, out));
    }
}

fn nodes(j: &Json) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    j.arr("nodes").unwrap().iter().for_each(|n| walk(n, &mut out));
    out
}

const QUERY_ALL: &str = r#"{"webmv":1,"title":"All","sentence":"LIST ORDERS STATUS QTY"}"#;
const REPORT_ALL: &str = r#"{"webmv":1,"title":"Orders","data":{"query":"allorders"},"detail":[{"field":"STATUS"},{"field":"QTY"}],"report_header":[{"text":"Orders"}]}"#;
const DASH: &str = r#"{"webmv":1,"title":"Board","tiles":[{"title":"By status","query":"allorders","chart":{"chart":"bar","x":"STATUS","y":["QTY"]}}]}"#;
const TOUCH: &str = "subroutine touch(x as text) api\n   y = 'ORDERS STATUS'\n   return\nend\n";

fn explorer_fixture() -> Fx {
    let fx = catalog();
    let mut files = old_files();
    files.push(("forms/ctl.form.json".into(), CTL_FORM.into()));
    files.push(("fragments/notes.fragment.json".into(), NOTES_FRAGMENT.into()));
    files.push(("queries/allorders.query.json".into(), QUERY_ALL.into()));
    files.push(("reports/allorders.report.json".into(), REPORT_ALL.into()));
    files.push(("dashboards/board.dashboard.json".into(), DASH.into()));
    // the app lists one of each
    files.retain(|(n, _)| n != "apps/shop.app.json");
    files.push(("apps/shop.app.json".into(), r#"{"webmv":1,"title":"Shop","menu":[{"label":"Plain","form":"plain"},{"label":"Rich","form":"rich"},{"label":"Selected","form":"selected"},{"label":"Gen","form":"gen"},{"label":"Order","form":"ctl"},{"label":"All","query":"allorders"}]}"#.into()));
    go_live(&fx, &files, &[("order_save", SAVE_PROG), ("touch", TOUCH)]);
    fx
}

#[test]
fn the_project_tree_lists_every_kind_with_its_name_and_the_page_that_opens_it() {
    let fx = explorer_fixture();
    let r = fx.dev.get(&format!("{}/project/tree", DB));
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    assert!(j.num("version").unwrap() >= 1);
    let all = nodes(&j);
    let has = |k: &str, n: &str| all.iter().any(|(kk, nn, _)| kk == k && nn == n);
    let open = |k: &str, n: &str| all.iter().find(|(kk, nn, _)| kk == k && nn == n).map(|x| x.2.clone()).unwrap_or_default();
    // files: fields, refs, indexes
    assert!(has("file", "ORDERS") && has("file", "CUSTOMERS"));
    assert!(has("field", "STATUS") && has("ref", "CUSTOMER") && has("field", "NAME"));
    // forms and their controls (depth first, nested), an old form's fields as controls
    assert!(has("form", "ctl") && has("form", "rich") && has("control", "tabs1") && has("control", "note") && has("control", "status"));
    let ctl = j.arr("nodes").unwrap().iter().find(|g| g.str("kind") == Some("forms")).unwrap().arr("children").unwrap().iter().find(|f| f.str("name") == Some("ctl")).unwrap().clone();
    let top: Vec<&str> = ctl.arr("children").unwrap().iter().map(|c| c.str("name").unwrap()).collect();
    assert_eq!(top, ["main", "tabs1", "save", "total"], "the controls nest: {}", ctl.to_text());
    // reports (bands, elements), queries, dashboards, programs, apps, fragments
    assert!(has("report", "allorders") && has("band", "detail") && has("band", "report_header") && has("element", "STATUS"));
    assert!(has("query", "allorders") && has("dashboard", "board") && has("tile", "By status") && has("program", "touch") && has("app", "shop") && has("fragment", "notes"));
    // each node says where it opens
    assert_eq!(open("file", "ORDERS"), "#/db/main/f/ORDERS");
    assert_eq!(open("report", "allorders"), "#/db/main/reports/allorders");
    assert_eq!(open("dashboard", "board"), "#/db/main/dashboards/board");
    assert_eq!(open("app", "shop"), "#/db/main/apps/shop");
    assert_eq!(open("form", "ctl"), "#/db/main/apps/shop/f/ctl");
    assert_eq!(open("query", "allorders"), "#/db/main/apps/shop/q/allorders");
    assert!(open("program", "touch").starts_with("#/db/main/project"), "{}", open("program", "touch"));
    // a program's routines are its children, each opening the program at that routine
    assert!(has("routine", "touch") && has("routine", "order_save"));
    assert_eq!(open("routine", "touch"), format!("{}&routine=touch", open("program", "touch")));
    // the groups are always there
    let groups: Vec<&str> = j.arr("nodes").unwrap().iter().map(|g| g.str("kind").unwrap()).collect();
    assert_eq!(groups, ["files", "forms", "reports", "queries", "dashboards", "programs", "apps", "jobs", "diagrams", "fragments"]);
}

#[test]
fn the_project_tree_leaves_out_the_files_a_grant_does_not_reach_and_is_for_a_developer() {
    let fx = explorer_fixture();
    let dev2 = fx.env.token_client("dev2", Level::Developer);
    let mut g = auth::Grant::new(Level::Developer);
    g.files.insert("CUSTOMERS".into(), auth::Rights::NONE);
    g.files.insert("ORDERS".into(), auth::Rights::ALL);
    fx.env.sys().set_grant("dev2", "main", Some(g), "test").unwrap();
    let all = nodes(&dev2.get(&format!("{}/project/tree", DB)).json());
    assert!(all.iter().any(|(k, n, _)| k == "file" && n == "ORDERS") && !all.iter().any(|(k, n, _)| k == "file" && n == "CUSTOMERS"));
    let user = fx.env.token_client("user1", Level::User);
    assert_eq!(user.get(&format!("{}/project/tree", DB)).status, 403);
    assert_eq!(user.get(&format!("{}/project/uses?field=ORDERS.STATUS", DB)).status, 403);
}

fn uses(c: &Client, field: &str) -> Resp {
    c.get(&format!("{}/project/uses?field={}", DB, field))
}

fn used_by(r: &Resp) -> Vec<(String, String)> {
    r.json().arr("items").unwrap().iter().map(|u| (u.str("kind").unwrap().to_string(), u.str("name").unwrap().to_string())).collect()
}

#[test]
fn where_a_field_is_used_names_the_forms_reports_queries_dashboards_and_programs() {
    let fx = explorer_fixture();
    let r = uses(&fx.dev, "ORDERS.STATUS");
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().str("field"), Some("ORDERS.STATUS"));
    let u = used_by(&r);
    for want in [("form", "plain"), ("form", "rich"), ("form", "selected"), ("form", "gen"), ("form", "ctl"), ("query", "allorders"), ("report", "allorders"), ("dashboard", "board"), ("program", "touch")] {
        assert!(u.iter().any(|(k, n)| (k.as_str(), n.as_str()) == want), "{:?} is not in {:?}", want, u);
    }
    // a control names itself: the form's entry says which
    let ctl = r.json().arr("items").unwrap().iter().find(|x| x.str("name") == Some("ctl")).unwrap().clone();
    assert_eq!(ctl.str("via"), Some("control status"));
    assert_eq!(ctl.str("open"), Some("#/db/main/apps/shop/f/ctl"));
    // a field of the other file, reached through the ref
    let u = used_by(&uses(&fx.dev, "CUSTOMERS.NAME"));
    assert!(u.contains(&("form".to_string(), "rich".to_string())) && u.contains(&("form".to_string(), "ctl".to_string())) && u.contains(&("form".to_string(), "selected".to_string())), "{:?}", u);
    assert!(!u.iter().any(|(k, _)| k == "report" || k == "query" || k == "dashboard"), "{:?}", u);
    // a field nothing reads
    assert!(used_by(&uses(&fx.dev, "ORDERS.PAID")).iter().all(|(k, n)| !(k == "report" || k == "dashboard" || n == "touch")));
    // paged like every list
    let one = fx.dev.get(&format!("{}/project/uses?field=ORDERS.STATUS&page_size=2", DB));
    assert_eq!(one.json().arr("items").unwrap().len(), 2);
    assert!(one.json().str("next").is_some());
}

#[test]
fn where_used_refuses_what_it_cannot_answer() {
    let fx = explorer_fixture();
    assert_eq!(fx.dev.get(&format!("{}/project/uses", DB)).status, 400);
    assert_eq!(fx.dev.get(&format!("{}/project/uses?field=ORDERS", DB)).status, 400);
    let r = uses(&fx.dev, "NOSUCH.STATUS");
    assert_eq!((r.status, r.code().as_str()), (404, "file.not_found"));
    let r = uses(&fx.dev, "ORDERS.NOSUCH");
    assert_eq!((r.status, r.code().as_str()), (422, "field.unknown"));
    // a developer whose grant does not reach the file
    let dev2 = fx.env.token_client("dev2", Level::Developer);
    let mut g = auth::Grant::new(Level::Developer);
    g.files.insert("CUSTOMERS".into(), auth::Rights::NONE);
    g.files.insert("ORDERS".into(), auth::Rights::ALL);
    fx.env.sys().set_grant("dev2", "main", Some(g), "test").unwrap();
    let r = uses(&dev2, "CUSTOMERS.NAME");
    assert_eq!((r.status, r.code().as_str(), r.json().str("reason")), (403, "permission.denied", Some("grant")), "{}", r.text());
    assert_eq!(uses(&dev2, "ORDERS.STATUS").status, 200);
}
