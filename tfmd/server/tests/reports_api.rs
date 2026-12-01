// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Reports over HTTP: the developer door (list, read, run, check, the generated default report) and the user's
//! only door, an app's menu (`report`, with an optional `scope_form`).  A run is under the CALLER's grants (a
//! field they may not read in clear shows `***`), an HTML answer is a page with a style and no script under its
//! own policy, a value that looks like markup is shown as text, and a user reaches a report only when a
//! published app lists it.

mod common;

#[path = "../../report/tests/common/fake_ipp.rs"]
mod fake_ipp;

use auth::jx::Get;
use auth::{Grant, Level};
use common::*;
use text::json::{self, Json};

const DB: &str = "/api/v1/dbs/main";
const APP: &str = "/api/v1/dbs/main/apps/rep";

fn esc(s: &str) -> String {
    let mut o = String::new();
    json::write_string(&mut o, s);
    o
}

fn change(dev: &Client, body: &str) {
    let r = dev.post(&format!("{}/catalog/changes", DB), body);
    assert_eq!(r.status, 200, "{} -> {}", body, r.text());
}

const QUERY: &str = r#"{"tfmd":1,"title":"Orders by status","sentence":"LIST ORDERS STATUS QTY OWNER SECRET WHERE STATUS = :status","params":[{"name":"status","type":"text","required":true}]}"#;
const REPORT: &str = r#"{"tfmd":1,"title":"Orders","data":{"query":"orders"},"params":[{"name":"status","type":"text","default":"open","label":"Status"}],
"detail":[{"field":"ID","width":16},{"field":"STATUS","width":20},{"field":"QTY","width":16},{"field":"OWNER","width":20},{"field":"SECRET","width":28}],
"report_footer":[{"text":"{count} order(s)"}]}"#;
const FORM: &str = r#"{"tfmd":1,"file":"ORDERS","where":"OWNER = :me","sections":[{"fields":["status","owner"]}]}"#;
const APP_JSON: &str = r#"{"tfmd":1,"title":"Reports","menu":[{"label":"Orders","form":"mine"},{"label":"My orders","report":"orders","scope_form":"mine"},{"label":"All orders","report":"orders_all"}]}"#;

struct Fx {
    env: Env,
    dev: Client,
    user: Client,
    /// An admin in admin mode (a one-time code makes a second one impossible in the same step).
    admin: Client,
}

fn order(dev: &Client, id: &str, status: &str, qty: &str, owner: &str, secret: &str) {
    let r = dev.put(&format!("{}/files/ORDERS/records/{}", DB, id), &[("If-None-Match", "*")], &format!(r#"{{"fields":{{"STATUS":{},"QTY":"{}","OWNER":"{}","SECRET":"{}"}}}}"#, esc(status), qty, owner, secret));
    assert_eq!(r.status, 201, "{}", r.text());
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
    order(&dev, "O4", "<script>x</script>", "8", "user1", "s-four");
    let files = [
        ("queries/orders.query.json", QUERY),
        ("reports/orders.report.json", REPORT),
        ("reports/orders_all.report.json", REPORT),
        ("reports/hidden.report.json", REPORT),
        ("forms/mine.form.json", FORM),
        ("apps/rep.app.json", APP_JSON),
    ];
    let f: Vec<String> = files.iter().map(|(n, s)| format!("{}:{}", esc(n), esc(s))).collect();
    let r = dev.post(&format!("{}/deployments", DB), &format!("{{\"programs\":{{}},\"files\":{{{}}}}}", f.join(",")));
    assert_eq!(r.status, 201, "{}", r.text());
    assert_eq!(dev.promote_as_dev1("main", r.json().num("version").unwrap()).status, 200);
    assert_eq!(admin.send("PATCH", &format!("{}/settings", DB), &[], Some(r#"{"apps_enabled":true}"#)).status, 200);
    let r = admin.send("PUT", &format!("{}/audience", APP), &[], Some(r#"{"roles":["user"],"people":["dev1"]}"#));
    assert_eq!(r.status, 200, "{}", r.text());
    let user = env.token_client("user1", Level::User);
    Fx { env, dev, user, admin }
}

fn run(c: &Client, path: &str, body: &str) -> Resp {
    c.post(path, body)
}

/// What a real PDF reader (poppler's `pdftotext`) reads from the bytes; None when it is not on the machine.
fn pdf_text(bytes: &[u8]) -> Option<String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new("pdftotext").args(["-layout", "-", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    child.stdin.take()?.write_all(bytes).ok()?;
    let out = child.wait_with_output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[test]
fn a_developer_lists_reads_and_runs_a_report_in_each_format_under_their_own_grants() {
    let fx = setup();
    let list = fx.dev.get(&format!("{}/reports", DB)).json();
    let mut names: Vec<String> = match list.get("items") {
        Some(Json::Arr(a)) => a.iter().map(|r| r.str("name").unwrap().to_string()).collect(),
        _ => panic!("{}", list.to_text()),
    };
    names.sort();
    assert_eq!(names, vec!["hidden", "orders", "orders_all"]);
    let one = fx.dev.get(&format!("{}/reports/orders", DB)).json();
    assert_eq!(one.str("title"), Some("Orders"));
    let p = match one.get("params") {
        Some(Json::Arr(a)) => a.clone(),
        _ => panic!("{}", one.to_text()),
    };
    assert_eq!((p[0].str("name"), p[0].str("type"), p[0].str("label")), (Some("status"), Some("text"), Some("Status")), "{}", one.to_text());
    assert_eq!(one.get("file").unwrap().get("tfmd"), Some(&Json::Num("1".into())));
    assert_eq!(fx.dev.get(&format!("{}/reports/ghost", DB)).code(), "report.not_found");

    let rp = format!("{}/reports/orders/run", DB);
    // text: the developer may decrypt SECRET, so it is shown
    let r = run(&fx.dev, &rp, r#"{"format":"text","width":80}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.header("content-type").unwrap().starts_with("text/plain"), "{:?}", r.header("content-type"));
    let t = r.text();
    assert!(t.contains("O1") && t.contains("O2") && t.contains("s-one") && t.contains("2 order(s)") && !t.contains("O3"), "{}", t);
    // csv, with a parameter that is typed by its declaration
    let r = run(&fx.dev, &rp, r#"{"format":"csv","params":{"status":"closed"}}"#);
    assert!(r.header("content-type").unwrap().starts_with("text/csv"));
    assert!(r.text().contains("O3") && !r.text().contains("O1"), "{}", r.text());
    // html: a page with a style and no script, under its own policy; a value that looks like markup is only text
    let r = run(&fx.dev, &rp, r#"{"format":"html","params":{"status":"<script>x</script>"}}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.header("content-type").unwrap().starts_with("text/html"));
    let csp = r.header("content-security-policy").unwrap();
    assert!(csp.contains("default-src 'none'") && !csp.contains("script-src") && !csp.contains("'unsafe-eval'"), "{}", csp);
    assert_eq!(r.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case("content-security-policy")).count(), 1, "one policy, not two");
    let page = r.text();
    assert!(page.contains("<style>") && page.contains("&lt;script&gt;x&lt;/script&gt;") && !page.contains("<script"), "{}", page);
    // refusals: an unknown or mistyped parameter, a format, a report that is not there
    for (body, status, code) in [(r#"{"params":{"nope":1}}"#, 422, "report.invalid"), (r#"{"params":{"status":[1]}}"#, 400, "request.invalid"), (r#"{"format":"docx"}"#, 400, "request.invalid"), (r#"{"width":0}"#, 400, "request.invalid")] {
        let r = run(&fx.dev, &rp, body);
        assert_eq!((r.status, r.code().as_str()), (status, code), "{} -> {}", body, r.text());
    }
    // pdf: the same document on pages, inline, with the record count, the same bytes every time
    let r = run(&fx.dev, &rp, r#"{"format":"pdf"}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.header("content-type"), Some("application/pdf"));
    assert_eq!(r.header("content-disposition"), Some("inline; filename=\"orders.pdf\""));
    assert_eq!(r.header("x-report-records"), Some("2"));
    assert!(r.body.starts_with(b"%PDF-") && r.body.windows(12).any(|w| w == b"/FlateDecode"), "a deflated PDF");
    assert_eq!(run(&fx.dev, &rp, r#"{"format":"pdf"}"#).body, r.body, "deterministic bytes");
    if let Some(t) = pdf_text(&r.body) {
        // the developer may decrypt SECRET, so it is shown
        assert!(t.contains("O1") && t.contains("s-one") && t.contains("2 order(s)") && !t.contains("O3"), "{}", t);
    }
    let r = fx.dev.get(&format!("{}/files/ORDERS/report?format=pdf", DB));
    assert_eq!((r.status, r.header("content-type"), r.header("content-disposition")), (200, Some("application/pdf"), Some("inline; filename=\"orders.pdf\"")), "{}", r.text());
    assert_eq!(r.header("x-report-records"), Some("4"));
    assert_eq!(run(&fx.dev, &format!("{}/reports/ghost/run", DB), "{}").status, 404);
    // the generated default report of a file
    let r = fx.dev.get(&format!("{}/files/ORDERS/report?format=text&width=70", DB));
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.text().contains("STATUS") && r.text().contains("4 record(s)"), "{}", r.text());
    assert!(r.header("content-type").unwrap().starts_with("text/plain"));
    assert_eq!(fx.dev.get(&format!("{}/files/ghost/report", DB)).status, 404);
}

#[test]
fn a_designer_checks_a_report_before_deploying_it() {
    let fx = setup();
    let check = format!("{}/check", DB);
    let ok = run(&fx.dev, &check, &format!(r#"{{"kind":"report","report":{}}}"#, REPORT)).json();
    assert_eq!(ok.get("ok"), Some(&Json::Bool(true)), "{}", ok.to_text());
    // the same as text, and a saved query given in the body
    let ok = run(&fx.dev, &check, &format!(r#"{{"kind":"report","report":{}}}"#, esc(REPORT))).json();
    assert_eq!(ok.get("ok"), Some(&Json::Bool(true)), "{}", ok.to_text());
    let bad = REPORT.replace("\"field\":\"OWNER\"", "\"field\":\"OWNR\"");
    let r = run(&fx.dev, &check, &format!(r#"{{"kind":"report","report":{}}}"#, bad)).json();
    assert_eq!(r.get("ok"), Some(&Json::Bool(false)), "{}", r.to_text());
    let probs = match r.get("problems") {
        Some(Json::Arr(a)) => a.clone(),
        _ => panic!("{}", r.to_text()),
    };
    assert!(probs[0].str("message").unwrap().contains("OWNR") && probs[0].str("where").unwrap().contains("detail"), "{}", r.to_text());
    // a file that is not a report is a problem too, not a server error
    let r = run(&fx.dev, &check, r#"{"kind":"report","report":{"tfmd":1}}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().get("ok"), Some(&Json::Bool(false)));
    assert_eq!(run(&fx.dev, &check, r#"{"kind":"report","report":7}"#).status, 400);
    // a check names its kind
    let r = run(&fx.dev, &check, &format!(r#"{{"report":{}}}"#, REPORT));
    assert_eq!((r.status, r.code().as_str()), (400, "request.invalid"), "{}", r.text());
    // a user has no door here
    assert_eq!(run(&fx.user, &check, r#"{"kind":"report"}"#).status, 403);
}

#[test]
fn a_user_reaches_a_report_only_through_an_app_that_lists_it_with_their_grants_and_the_forms_row_scope() {
    let fx = setup();
    // the developer routes are not the user's
    for (m, p) in [("GET", "/reports"), ("GET", "/reports/orders"), ("POST", "/reports/orders/run"), ("GET", "/files/ORDERS/report")] {
        let r = fx.user.send(m, &format!("{}{}", DB, p), &[], if m == "POST" { Some("{}") } else { None });
        assert_eq!(r.status, 403, "{} {}: {}", m, p, r.text());
    }
    // the app shows its report entries, with the parameters they ask for
    let app = fx.user.get(APP).json();
    let menu = match app.get("menu") {
        Some(Json::Arr(a)) => a.clone(),
        _ => panic!("{}", app.to_text()),
    };
    let reps: Vec<&Json> = menu.iter().filter(|e| e.str("report").is_some()).collect();
    assert_eq!(reps.len(), 2, "{}", app.to_text());
    assert_eq!((reps[0].str("report"), reps[0].str("scope_form"), reps[1].str("report")), (Some("orders"), Some("mine"), Some("orders_all")));
    assert!(reps[0].to_text().contains("\"name\":\"status\""), "{}", reps[0].to_text());
    let one = fx.user.get(&format!("{}/reports/orders", APP));
    assert_eq!(one.status, 200, "{}", one.text());
    assert_eq!(one.json().str("scope_form"), Some("mine"));
    // a report the app does not list is not there, though the deployment holds it
    assert_eq!(fx.user.get(&format!("{}/reports/hidden", APP)).code(), "report.not_found");
    assert_eq!(run(&fx.user, &format!("{}/reports/hidden/run", APP), "{}").code(), "report.not_found");
    // an entry with a scope_form shows only the records of the form's row scope (OWNER = :me)
    let r = run(&fx.user, &format!("{}/reports/orders/run", APP), r#"{"format":"csv"}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    let t = r.text();
    assert!(t.contains("O1") && !t.contains("O2"), "only user1's open orders: {}", t);
    // an entry without one shows what the query gives, and a field the caller may not read in clear is masked
    let r = run(&fx.user, &format!("{}/reports/orders_all/run", APP), r#"{"format":"csv"}"#);
    let t = r.text();
    assert!(t.contains("O1") && t.contains("O2") && t.contains("***") && !t.contains("s-one") && !t.contains("s-two"), "{}", t);
    assert!(r.header("x-report-notes").unwrap_or("").contains("SECRET"), "{:?}", r.headers);
    // the scope cannot be widened by a parameter, and a parameter of the app's session is not the person's to set
    let r = run(&fx.user, &format!("{}/reports/orders/run", APP), r#"{"format":"csv","params":{"me":"dev1"}}"#);
    assert_eq!(r.code(), "report.invalid", "{}", r.text());
    // the PDF of the app's report holds to the same rule: the row scope, the masking, the same headers
    let r = run(&fx.user, &format!("{}/reports/orders/run", APP), r#"{"format":"pdf"}"#);
    assert_eq!((r.status, r.header("content-type"), r.header("content-disposition"), r.header("x-report-records")), (200, Some("application/pdf"), Some("inline; filename=\"orders.pdf\""), Some("1")), "{}", r.text());
    if let Some(t) = pdf_text(&r.body) {
        assert!(t.contains("O1") && !t.contains("O2") && !t.contains("s-one") && t.contains("***"), "{}", t);
    }
    let r = run(&fx.user, &format!("{}/reports/orders_all/run", APP), r#"{"format":"pdf"}"#);
    assert_eq!((r.status, r.header("x-report-records")), (200, Some("2")), "{}", r.text());
    assert!(r.header("x-report-notes").unwrap_or("").contains("SECRET"), "{:?}", r.headers);
    assert!(!r.body.windows(5).any(|w| w == b"s-one"), "the secret is not in the file in any form we can see");
    if let Some(t) = pdf_text(&r.body) {
        assert!(t.contains("O1") && t.contains("O2") && t.contains("***") && !t.contains("s-one") && !t.contains("s-two"), "{}", t);
    }
    // html under its own policy here too
    let r = run(&fx.user, &format!("{}/reports/orders_all/run", APP), r#"{"format":"html"}"#);
    assert!(r.header("content-type").unwrap().starts_with("text/html") && !r.text().contains("<script"));
    assert!(r.header("content-security-policy").unwrap().contains("default-src 'none'"));
    // an app the person is not in the audience of is not there at all
    let nobody = env_client_without_audience(&fx);
    assert_eq!(nobody.get(&format!("{}/reports/orders", APP)).code(), "app.not_found");
}

fn env_client_without_audience(fx: &Fx) -> Client {
    // dev2 holds the developer role, which is not in the audience (roles: user; people: dev1)
    fx.env.token_client("dev2", Level::Developer)
}

#[test]
fn a_report_is_printed_on_a_server_printer_an_admin_named_under_the_callers_grants_and_audited() {
    let fx = setup();
    let admin = &fx.admin;
    let list = format!("{}/printers", DB);
    let print = format!("{}/reports/orders/print", DB);
    let aprint = format!("{}/reports/orders/print", APP);
    // printing is off as delivered: the list is empty and nothing prints
    let r = fx.user.get(&list).json();
    assert_eq!(r.get("enabled"), Some(&Json::Bool(false)), "{}", r.to_text());
    assert_eq!(r.arr("items").map(|a| a.len()), Some(0), "{}", r.to_text());
    let r = run(&fx.dev, &print, r#"{"printer":"office"}"#);
    assert_eq!((r.status, r.code().as_str()), (409, "report.printing_off"), "{}", r.text());
    // only an elevated admin names the printers, and a bad queue is refused in words
    assert_eq!(fx.dev.send("PUT", &format!("{}/admin/printers", DB), &[], Some(r#"{"printers":[]}"#)).status, 403);
    let r = admin.send("PUT", &format!("{}/admin/printers", DB), &[], Some(r#"{"printers":[{"queue":"../x","name":"bad"}]}"#));
    assert_eq!((r.status, r.code().as_str()), (422, "report.printer_invalid"), "{}", r.text());
    let r = admin.send("PUT", &format!("{}/admin/printers", DB), &[], Some(r#"{"printers":[{"queue":"Office_Laser","name":"office"}]}"#));
    assert_eq!(r.status, 200, "{}", r.text());
    let j = admin.get(&format!("{}/admin/printers", DB)).json();
    assert_eq!((j.get("enabled"), j.get("items").unwrap().to_text(), j.get("next")), (Some(&Json::Bool(true)), r#"[{"queue":"Office_Laser","name":"office"}]"#.to_string(), Some(&Json::Null)), "{}", j.to_text());
    // a person sees the display names, never the queues
    let seen = fx.user.get(&list).text();
    assert!(seen.contains("office") && !seen.contains("Office_Laser"), "{}", seen);
    assert_eq!(fx.user.get(&format!("{}/admin/printers", DB)).status, 403);
    // a pretend CUPS on the loopback
    let cups = fake_ipp::Fake::start(fake_ipp::Config::default());
    std::env::set_var("TFMD_CUPS", cups.addr());
    // the developer prints: two copies, both sides; the job is the report's PDF as the developer sees it
    let r = run(&fx.dev, &print, r#"{"printer":"OFFICE","copies":2,"duplex":true}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    assert_eq!((j.str("printer"), j.num("copies"), j.get("two_sided")), (Some("office"), Some(2), Some(&Json::Bool(true))), "{}", r.text());
    let job = j.num("job").unwrap();
    let sent: Vec<fake_ipp::Request> = cups.requests().into_iter().filter(|q| q.op == 0x0002).collect();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].document.starts_with(b"%PDF-") && sent[0].path == "/printers/Office_Laser", "{}", sent[0].path);
    assert_eq!(sent[0].int("copies"), Some(2));
    if let Some(t) = pdf_text(&sent[0].document) {
        assert!(t.contains("s-one") && t.contains("2 order(s)"), "{}", t);
    }
    // a person prints through the app: the form's row scope and the masking hold in the file that is sent
    let r = run(&fx.user, &aprint, r#"{"printer":"office"}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    let sent: Vec<fake_ipp::Request> = cups.requests().into_iter().filter(|q| q.op == 0x0002).collect();
    assert_eq!(sent.len(), 2);
    assert!(!sent[1].document.windows(5).any(|w| w == b"s-one"));
    if let Some(t) = pdf_text(&sent[1].document) {
        assert!(t.contains("O1") && !t.contains("O2") && !t.contains("s-one") && t.contains("***"), "{}", t);
    }
    // the job's state, then the refusals: a printer that is not named, a user outside any app, a copy count
    let r = fx.user.get(&format!("{}/printers/office/jobs/{}", DB, job));
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().str("state"), Some("done"), "{}", r.text());
    assert_eq!(run(&fx.dev, &print, r#"{"printer":"front"}"#).code(), "report.no_printer");
    assert_eq!(run(&fx.dev, &print, r#"{"printer":"office","copies":0}"#).status, 400);
    assert_eq!(run(&fx.user, &format!("{}/reports/hidden/print", APP), r#"{"printer":"office"}"#).code(), "report.not_found");
    assert_eq!(run(&fx.user, &print, r#"{"printer":"office"}"#).status, 403);
    assert_eq!(run(&fx.dev, &print, "{}").status, 400, "a printer is named");
    // every print is audited, the content never: who, report, printer, queue, pages, copies, job
    let audit = admin.get(&format!("{}/audit?page_size=1000", DB)).text();
    assert!(audit.contains("print orders on office") && audit.contains("Office_Laser"), "{}", audit);
    assert!(!audit.contains("s-one"), "no content in the trail");
    // a queue that is not accepting jobs is refused before anything is sent, and the refusal is audited too
    let off = fake_ipp::Fake::start(fake_ipp::Config { accepting: false, ..fake_ipp::Config::default() });
    std::env::set_var("TFMD_CUPS", off.addr());
    let r = run(&fx.dev, &print, r#"{"printer":"office"}"#);
    assert!(matches!((r.status, r.code().as_str()), (422, "report.invalid") | (502, "report.print_failed")), "a queue that does not accept jobs is refused: {}", r.text());
    assert!(off.requests().iter().all(|q| q.op != 0x0002), "nothing was sent");
    assert!(admin.get(&format!("{}/audit?page_size=1000", DB)).text().contains("failed"));
    // a non-loopback address is never used
    std::env::set_var("TFMD_CUPS", "192.168.1.20");
    let r = run(&fx.dev, &print, r#"{"printer":"office"}"#);
    assert_eq!((r.status, r.code().as_str()), (500, "server.internal"), "{}", r.text());
    std::env::remove_var("TFMD_CUPS");
}
