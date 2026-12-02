// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! W1a over HTTP: `POST /dbs/{db}/queries/{name}/run` (a saved query by name, as the developer who asks), the `dashboard` kind through
//! the deploy check and the schema route, and an app's dashboard entry - its tiles run through the APP's route, as the person, so a
//! field they may not read in clear shows `***` and a saved query the app does not reach is not theirs to run.

mod common;

use auth::jx::Get;
use auth::{Grant, Level};
use common::*;
use text::json::{self, Json};

const DB: &str = "/api/v1/dbs/main";
const APP: &str = "/api/v1/dbs/main/apps/dash";

fn esc(s: &str) -> String {
    let mut o = String::new();
    json::write_string(&mut o, s);
    o
}

fn change(dev: &Client, body: &str) {
    let r = dev.post(&format!("{}/catalog/changes", DB), body);
    assert_eq!(r.status, 200, "{} -> {}", body, r.text());
}

const BY_STATUS: &str = r#"{"webmv":1,"title":"Orders by status","sentence":"LIST ORDERS STATUS QTY SECRET WHERE STATUS = :status","params":[{"name":"status","type":"text","required":true}]}"#;
const ALL: &str = r#"{"webmv":1,"title":"All orders","sentence":"LIST ORDERS STATUS QTY SECRET"}"#;
const OTHER: &str = r#"{"webmv":1,"title":"Owners","sentence":"LIST ORDERS OWNER"}"#;
const BOARD: &str = r#"{"webmv":1,"title":"Board","params":[{"name":"status","type":"text","default":"open","label":"Status"}],
"tiles":[
 {"title":"Quantity","query":"all_orders","figure":{"column":"QTY","aggregate":"sum"},"width":1},
 {"title":"By status","query":"all_orders","chart":{"chart":"bar","x":"STATUS","y":["QTY"],"title":"Quantity by status"},"width":3},
 {"title":"Chosen","query":"by_status","params":{"status":":status"},"table":{"columns":["STATUS","QTY","SECRET"],"rows":5},"width":4}
]}"#;
const APP_JSON: &str = r#"{"webmv":1,"title":"Dash","menu":[{"label":"Board","dashboard":"board"}]}"#;

struct Fx {
    env: Env,
    dev: Client,
    user: Client,
    admin: Client,
}

fn order(dev: &Client, id: &str, status: &str, qty: &str, owner: &str, secret: &str) {
    let r = dev.put(&format!("{}/files/ORDERS/records/{}", DB, id), &[("If-None-Match", "*")], &format!(r#"{{"fields":{{"STATUS":{},"QTY":"{}","OWNER":"{}","SECRET":"{}"}}}}"#, esc(status), qty, owner, secret));
    assert_eq!(r.status, 201, "{}", r.text());
}

fn deploy(dev: &Client, files: &[(&str, &str)]) -> Resp {
    let f: Vec<String> = files.iter().map(|(n, s)| format!("{}:{}", esc(n), esc(s))).collect();
    dev.post(&format!("{}/deployments", DB), &format!("{{\"programs\":{{}},\"files\":{{{}}}}}", f.join(",")))
}

fn setup() -> Fx {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    assert_eq!(dev.post(&format!("{}/files", DB), r#"{"name":"ORDERS"}"#).status, 201);
    for (n, pos, ty) in [("STATUS", 1, "text"), ("QTY", 2, "integer"), ("OWNER", 3, "text"), ("SECRET", 4, "text")] {
        change(&dev, &format!(r#"{{"op":"define_field","file":"ORDERS","name":"{}","pos":{},"type":"{}"}}"#, n, pos, ty));
    }
    let admin = env.elevated("admin1");
    let r = admin.send("PATCH", &format!("{}/files/ORDERS", DB), &[], Some(r#"{"encrypted":["SECRET"]}"#));
    assert_eq!(r.status, 200, "{}", r.text());
    // dev1 may read SECRET in clear; user1 may not
    let mut g = Grant::new(Level::Developer);
    g.decrypt.insert("ORDERS".into(), vec![4]);
    env.sys().set_grant("dev1", "main", Some(g), "test").unwrap();
    order(&dev, "O1", "open", "5", "user1", "s-one");
    order(&dev, "O2", "open", "6", "dev1", "s-two");
    order(&dev, "O3", "closed", "7", "user1", "s-three");
    order(&dev, "O4", "late", "8", "user1", "s-four");
    let r = deploy(
        &dev,
        &[
            ("queries/by_status.query.json", BY_STATUS),
            ("queries/all_orders.query.json", ALL),
            ("queries/other.query.json", OTHER),
            ("dashboards/board.dashboard.json", BOARD),
            ("apps/dash.app.json", APP_JSON),
        ],
    );
    assert_eq!(r.status, 201, "{}", r.text());
    assert_eq!(dev.promote_as_dev1("main", r.json().num("version").unwrap()).status, 200);
    assert_eq!(admin.send("PATCH", &format!("{}/settings", DB), &[], Some(r#"{"apps_enabled":true}"#)).status, 200);
    let r = admin.send("PUT", &format!("{}/audience", APP), &[], Some(r#"{"roles":["user"],"people":["dev1"]}"#));
    assert_eq!(r.status, 200, "{}", r.text());
    let user = env.token_client("user1", Level::User);
    Fx { env, dev, user, admin }
}

fn rows(j: &Json) -> Vec<Vec<String>> {
    j.arr("rows").unwrap().iter().map(|r| match r {
        Json::Arr(cells) => cells.iter().map(|c| match c { Json::Str(s) => s.clone(), Json::Num(n) => n.clone(), other => other.to_text() }).collect(),
        other => panic!("a row is a list: {}", other.to_text()),
    }).collect()
}

#[test]
fn a_developer_runs_a_saved_query_by_name_with_typed_params_and_the_answer_is_the_query_routes() {
    let fx = setup();
    let all = fx.dev.post(&format!("{}/queries/all_orders/run", DB), "{}");
    assert_eq!(all.status, 200, "{}", all.text());
    let j = all.json();
    let cols: Vec<(String, String)> = j.arr("columns").unwrap().iter().map(|c| (c.str("name").unwrap().to_string(), c.str("type").unwrap().to_string())).collect();
    assert_eq!((cols[0].0.as_str(), cols[1].0.as_str()), ("ID", "STATUS"));
    assert!(cols.iter().any(|(n, t)| n == "QTY" && t.starts_with("integer")), "{:?}", cols);
    assert_eq!(j.num("row_count"), Some(4));
    // the developer's own rights: SECRET in clear
    assert!(rows(&j).iter().any(|r| r.contains(&"s-one".to_string())), "{}", all.text());
    // the same answer the query route gives for the same sentence
    let direct = fx.dev.post(&format!("{}/query", DB), r#"{"sentence":"LIST ORDERS STATUS QTY SECRET"}"#).json();
    assert_eq!(rows(&direct), rows(&j));
    // typed params, the name in any case
    let some = fx.dev.post(&format!("{}/queries/BY_STATUS/run", DB), r#"{"params":{"status":"open"}}"#);
    assert_eq!(some.status, 200, "{}", some.text());
    assert_eq!(some.json().num("row_count"), Some(2));
    // a refusal for each mistake, with its code
    let r = fx.dev.post(&format!("{}/queries/by_status/run", DB), "{}");
    assert_eq!((r.status, r.code().as_str()), (400, "query.missing_param"), "{}", r.text());
    let r = fx.dev.post(&format!("{}/queries/by_status/run", DB), r#"{"params":{"status":"open","nope":1}}"#);
    assert_eq!((r.status, r.code().as_str()), (400, "query.unknown_param"), "{}", r.text());
    let r = fx.dev.post(&format!("{}/queries/nothing/run", DB), "{}");
    assert_eq!((r.status, r.code().as_str()), (404, "query.not_found"), "{}", r.text());
    // a large answer is held and paged, as the query route holds it
    let paged = fx.dev.post(&format!("{}/queries/all_orders/run", DB), r#"{"page_size":2}"#).json();
    assert_eq!(paged.arr("rows").unwrap().len(), 2);
    let (id, next) = (paged.str("result_id").unwrap().to_string(), paged.str("next").unwrap().to_string());
    let more = fx.dev.get(&format!("{}/results/{}?cursor={}&page_size=2", DB, id, next)).json();
    assert_eq!(more.arr("rows").unwrap().len(), 2);
    // a user reaches data only through an app: the developer door is closed to them
    let r = fx.user.post(&format!("{}/queries/all_orders/run", DB), "{}");
    assert_eq!(r.status, 403, "{}", r.text());
    // a read token may run it (it changes nothing)
    let read = fx.env.token_client_scoped("dev1", "main", Level::Developer, &[]);
    assert_eq!(read.post(&format!("{}/queries/all_orders/run", DB), "{}").status, 200);
}

#[test]
fn a_dashboard_is_checked_at_deploy_and_its_schema_is_served() {
    let fx = setup();
    let schema = fx.env.client().get("/api/v1/schemas/dashboard-1.json");
    assert_eq!(schema.status, 200);
    assert!(schema.text().contains("treemap") && schema.text().contains("refresh_seconds"));
    // unknown query, unknown column and a figure on a text column: nothing is deployed and each code is in the diagnostics
    let bad = r#"{"webmv":1,"title":"Bad","tiles":[
        {"title":"a","query":"nope","table":{}},
        {"title":"b","query":"all_orders","chart":{"chart":"bar","x":"STATUZ","y":["QTY"]}},
        {"title":"c","query":"all_orders","figure":{"column":"STATUS","aggregate":"sum"}}]}"#;
    let r = deploy(&fx.dev, &[("queries/all_orders.query.json", ALL), ("dashboards/bad.dashboard.json", bad)]);
    assert_eq!(r.status, 422, "{}", r.text());
    let text = r.text();
    for code in ["dashboard.unknown_query", "dashboard.unknown_column", "chart.not_number"] {
        assert!(text.contains(code), "{} is missing: {}", code, text);
    }
    // one dashboard file on its own is judged against the live deployment's saved queries
    let check = |tile: &str| {
        let text = format!(r#"{{"webmv":1,"title":"D","tiles":[{}]}}"#, tile);
        fx.dev.post(&format!("{}/check", DB), &format!(r#"{{"kind":"project","file":"dashboards/x.dashboard.json","text":{}}}"#, esc(&text)))
    };
    let r = check(r#"{"title":"T","query":"all_orders","chart":{"chart":"bar","x":"STATUS","y":["QTY"]}}"#);
    assert_eq!((r.status, r.json().boolean("ok")), (200, Some(true)), "{}", r.text());
    let r = check(r#"{"title":"T","query":"all_orders","chart":{"chart":"bar","x":"QTY","y":["STATUS"]}}"#);
    assert_eq!((r.status, r.json().boolean("ok")), (200, Some(false)), "{}", r.text());
    assert!(r.text().contains("chart.not_number") && r.text().contains("STATUS"), "{}", r.text());
    let r = check(r#"{"title":"T","query":"nope","table":{}}"#);
    assert_eq!(r.json().boolean("ok"), Some(false), "{}", r.text());
    assert!(r.text().contains("dashboard.unknown_query"), "{}", r.text());
    // a dashboard in the wrong folder is misplaced like any project file
    let r = deploy(&fx.dev, &[("forms/board.dashboard.json", BOARD)]);
    assert_eq!(r.status, 422, "{}", r.text());
    assert!(r.text().contains("project.misplaced"), "{}", r.text());
    // the live version carries the good one, with its source, for the console and for agents
    let dep = fx.dev.get(&format!("{}/deployments", DB)).json();
    let live = dep.num("live").unwrap();
    let src = fx.dev.get(&format!("{}/deployments/{}?source=true", DB, live)).json();
    let board = src.arr("files").unwrap().iter().find(|f| f.str("kind") == Some("dashboard")).expect("the dashboard is in the live version");
    assert_eq!(board.str("path"), Some("dashboards/board.dashboard.json"));
    assert!(board.str("text").unwrap().contains("Quantity by status"));
    // a candidate can be made from the live version plus a tile (what "Save as a dashboard tile" does)
    let more = BOARD.replace(r#""width":1}"#, r#""width":2}"#);
    let r = deploy(
        &fx.dev,
        &[
            ("queries/by_status.query.json", BY_STATUS),
            ("queries/all_orders.query.json", ALL),
            ("queries/other.query.json", OTHER),
            ("dashboards/board.dashboard.json", &more),
            ("apps/dash.app.json", APP_JSON),
        ],
    );
    assert_eq!(r.status, 201, "{}", r.text());
    assert_eq!(r.json().str("state"), Some("candidate"), "never live on its own");
    let live_now = fx.dev.get(&format!("{}/deployments", DB)).json().num("live").unwrap();
    assert_eq!(live_now, live, "the candidate did not go live");
}

#[test]
fn an_apps_dashboard_runs_its_tiles_through_the_apps_route_as_the_person() {
    let fx = setup();
    // the menu entry carries the dashboard: its values, its tiles
    let app = fx.user.get(APP).json();
    let entry = &app.arr("menu").unwrap()[0];
    assert_eq!(entry.str("dashboard"), Some("board"));
    assert_eq!(entry.str("label"), Some("Board"));
    assert_eq!(entry.arr("tiles").unwrap().len(), 3);
    assert_eq!(entry.arr("params").unwrap()[0].str("name"), Some("status"));
    // each tile's query runs at the app's route, as the person: the encrypted SECRET is masked for user1, clear for dev1
    let run = |c: &Client, q: &str, body: &str| c.post(&format!("{}/queries/{}/run", APP, q), body);
    let r = run(&fx.user, "all_orders", "{}");
    assert_eq!(r.status, 200, "{}", r.text());
    let text = r.text();
    assert!(!text.contains("s-one") && text.contains("***"), "{}", text);
    assert_eq!(r.json().num("row_count"), Some(4));
    let r = run(&fx.user, "by_status", r#"{"params":{"status":"open"}}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().num("row_count"), Some(2));
    let clear = run(&fx.dev, "all_orders", "{}");
    assert!(clear.text().contains("s-one"), "{}", clear.text());
    // a saved query that no tile and no menu entry of the app names is not the app's to run
    let r = run(&fx.user, "other", "{}");
    assert_eq!((r.status, r.code().as_str()), (404, "query.not_found"), "{}", r.text());
    // the app's audience check covers the dashboard's queries
    let aud = fx.admin.get(&format!("{}/audience", APP)).json();
    let exact = aud.get("exact").unwrap();
    let dashes = exact.arr("dashboards").unwrap();
    assert_eq!(dashes[0].str("name"), Some("board"));
    let qs: Vec<&str> = dashes[0].arr("queries").unwrap().iter().filter_map(|q| if let Json::Str(s) = q { Some(s.as_str()) } else { None }).collect();
    assert_eq!(qs, vec!["all_orders", "all_orders", "by_status"]);
}

#[test]
fn an_app_without_the_dashboard_in_its_menu_cannot_run_its_queries_and_a_person_outside_the_audience_sees_nothing() {
    let fx = setup();
    // an app whose menu lists only a form: the dashboard's queries are not its own
    let plain = r#"{"webmv":1,"title":"Plain","menu":[{"label":"Orders","form":"mine"}]}"#;
    let form = r#"{"webmv":1,"file":"ORDERS","where":"OWNER = :me","sections":[{"fields":["status","owner"]}]}"#;
    let r = deploy(
        &fx.dev,
        &[
            ("queries/all_orders.query.json", ALL),
            ("queries/by_status.query.json", BY_STATUS),
            ("dashboards/board.dashboard.json", BOARD),
            ("forms/mine.form.json", form),
            ("apps/dash.app.json", APP_JSON),
            ("apps/plain.app.json", plain),
        ],
    );
    assert_eq!(r.status, 201, "{}", r.text());
    assert_eq!(fx.dev.promote_as_dev1("main", r.json().num("version").unwrap()).status, 200);
    let r = fx.admin.send("PUT", "/api/v1/dbs/main/apps/plain/audience", &[], Some(r#"{"roles":["user"],"people":[]}"#));
    assert_eq!(r.status, 200, "{}", r.text());
    let r = fx.user.post("/api/v1/dbs/main/apps/plain/queries/all_orders/run", "{}");
    assert_eq!((r.status, r.code().as_str()), (404, "query.not_found"), "{}", r.text());
    // a user outside the audience of the dashboard app reaches nothing of it
    let r = fx.admin.send("PUT", &format!("{}/audience", APP), &[], Some(r#"{"roles":[],"people":["dev1"]}"#));
    assert_eq!(r.status, 200, "{}", r.text());
    let r = fx.user.post(&format!("{}/queries/all_orders/run", APP), "{}");
    assert_eq!(r.status, 404, "{}", r.text());
}
