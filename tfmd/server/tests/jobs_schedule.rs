// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The scheduler in the server, through the API: a schedule in words, the failure rules of a job (missed runs,
//! retries, the time limit), the overlap rule, and the next run times.  The clock is chosen by the test: a job's
//! stored next time is put a day ahead of the real clock (so the server's own once-a-second pass leaves it alone)
//! and the pass is driven by `api::tick_jobs_at` with a time the test picks.  Only the retry waits use the real
//! clock (a retry is due about a second after the failure, and the server's own pass runs it).

mod common;

use auth::jx::Get;
use auth::Level;
use common::*;
use std::time::{Duration, Instant};
use text::json::{self, Json};

const DB: &str = "/api/v1/dbs/main";

fn esc(s: &str) -> String {
    let mut o = String::new();
    json::write_string(&mut o, s);
    o
}

fn deploy_ok(c: &Client, programs: &[(&str, &str)]) {
    let items: Vec<String> = programs.iter().map(|(n, s)| format!("{}:{}", esc(n), esc(s))).collect();
    let r = c.post(&format!("{}/deployments", DB), &format!("{{\"programs\":{{{}}}}}", items.join(",")));
    assert_eq!(r.status, 201, "{}", r.text());
    let p = c.promote_as_dev1("main", r.json().num("version").unwrap());
    assert_eq!(p.status, 200, "{}", p.text());
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(t0.elapsed() < Duration::from_secs(25), "timed out waiting for {}", what);
        std::thread::sleep(Duration::from_millis(100));
    }
}

struct Fx {
    env: Env,
    dev: Client,
}

const TICK: &str = "n = 0\nif has(counters, 'ticks') then n = read(counters, 'ticks')<1>\nn += 1\nwrite n to counters, 'ticks'\nprint 'tick number ':n\nstop\n";
const BOOM: &str = "x = 1 / 0\nstop\n";
const SPIN: &str = "x = 0\nloop\n   x += 1\nrepeat\nstop\n";

fn setup() -> Fx {
    let env = Env::promoting();
    let dev = env.token_client("dev1", Level::Developer);
    assert_eq!(dev.post(&format!("{}/files", DB), r#"{"name":"counters"}"#).status, 201);
    deploy_ok(&dev, &[("tick", TICK), ("boom", BOOM), ("spin", SPIN)]);
    Fx { env, dev }
}

impl Fx {
    fn api(&self) -> &std::sync::Arc<api::Api> {
        self.env.server.as_ref().unwrap().api()
    }

    fn create(&self, body: &str) -> Json {
        let r = self.dev.post(&format!("{}/jobs", DB), body);
        assert_eq!(r.status, 201, "{} -> {}", body, r.text());
        r.json()
    }

    fn job(&self, id: &str) -> Json {
        let r = self.dev.get(&format!("{}/jobs/{}", DB, id));
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()
    }

    fn runs(&self, id: &str) -> Vec<Json> {
        match self.dev.get(&format!("{}/jobs/{}/runs", DB, id)).json().get("items") {
            Some(Json::Arr(a)) => a.clone(),
            _ => Vec::new(),
        }
    }

    /// Puts the job's stored next time a day ahead of the real clock, as a whole second, and returns it: the
    /// server's own pass finds it not due; the test's `tick_at` is what makes it due.
    fn park(&self, id: &str) -> u64 {
        let t = (http::timefmt::now_ms() / 1000 + 86_400) * 1000;
        let dbh = self.api().dbs.get("main").unwrap().unwrap();
        let mut j = programs::jobs::get(dbh.db.store().as_ref(), id).unwrap().unwrap();
        j.next = Some(t);
        programs::jobs::save(&dbh.db, &j, "test", "test").unwrap();
        t
    }

    /// The stored time of a job's next run, in milliseconds (the answer says it as an RFC 3339 `next_at`).
    fn next_ms(&self, id: &str) -> Option<u64> {
        self.job(id).str("next_at").and_then(http::timefmt::parse_iso8601)
    }

    fn tick_at(&self, now: u64) {
        api::tick_jobs_at(self.api(), now);
    }

    fn wait_runs(&self, id: &str, n: usize) -> Vec<Json> {
        wait_for(&format!("{} run(s) of {}", n, id), || self.runs(id).len() >= n);
        self.runs(id)
    }
}

#[test]
fn a_job_takes_a_schedule_in_words_and_shows_its_rules_and_next_times() {
    let fx = setup();
    let jobs = format!("{}/jobs", DB);
    let j = fx.create(r#"{"id":"hb","program":"tick","schedule":"every 1 hours","missed":"run once","retries":2,"retry_wait_seconds":30}"#);
    assert!(j.str("schedule_text").unwrap().starts_with("every"), "{}", j.to_text());
    let pol = j.get("policy").unwrap();
    assert_eq!((pol.str("missed"), pol.num("retries"), pol.num("retry_wait_seconds"), pol.num("attempt")), (Some("run once"), Some(2), Some(30), Some(0)), "{}", j.to_text());
    let times = match j.get("next_runs") {
        Some(Json::Arr(a)) => a.clone(),
        _ => panic!("no next_runs: {}", j.to_text()),
    };
    assert_eq!(times.len(), 5);
    assert!(times.windows(2).all(|w| w[0].str("at") < w[1].str("at")), "{}", j.to_text());
    assert!(times[0].str("at").unwrap().ends_with('Z'), "a time is RFC 3339 UTC: {}", j.to_text());
    assert!(j.str("next_at").unwrap().ends_with('Z'), "{}", j.to_text());
    assert!(times[0].str("local").unwrap().len() > 10);
    // the rules come back on a read, and the delivered defaults when none were given
    assert_eq!(fx.job("hb").get("policy").unwrap().num("retries"), Some(2));
    let d = fx.create(r#"{"id":"plain","program":"tick","schedule":"daily 06:30"}"#);
    let pol = d.get("policy").unwrap();
    assert_eq!((pol.str("missed"), pol.num("retries")), (Some("skip"), Some(0)), "{}", d.to_text());
    // the older forms still work
    assert_eq!(fx.create(r#"{"id":"old","program":"tick","schedule":{"every_seconds":3600}}"#).str("id"), Some("old"));
    // refusals say why and save nothing
    for (body, why) in [
        (r#"{"id":"x1","program":"tick","schedule":"daily 25:00"}"#, "time"),
        (r#"{"id":"x2","program":"tick","schedule":"once 2020-01-01 00:00"}"#, "passed"),
        (r#"{"id":"x3","program":"tick","retries":2}"#, "schedule"),
        (r#"{"id":"x4","program":"tick","schedule":"daily 06:30","retries":11}"#, "retries"),
        (r#"{"id":"x5","program":"tick","schedule":"daily 06:30","missed":"burst"}"#, "missed"),
        (r#"{"id":"x6","program":"tick","schedule":"daily 06:30","retry_wait_seconds":0}"#, "retry wait"),
    ] {
        let r = dev_post(&fx, &jobs, body);
        assert_eq!((r.status, r.code().as_str()), (422, "job.invalid"), "{} -> {}", body, r.text());
        assert!(r.text().to_ascii_lowercase().contains(why), "{} should say {:?}: {}", body, why, r.text());
    }
    assert_eq!(fx.dev.get(&format!("{}/jobs/x1", DB)).status, 404);
    // the next times: counted, from a moment of the database's zone, strictly after it
    fx.create(r#"{"id":"wk","program":"tick","schedule":"weekdays 06:30"}"#);
    let r = fx.dev.get(&format!("{}/jobs/wk/next?count=3&from=2026-11-27T12:00:00Z", DB));
    assert_eq!(r.status, 200, "{}", r.text());
    let t = match r.json().get("items") {
        Some(Json::Arr(a)) => a.clone(),
        _ => panic!("{}", r.text()),
    };
    let local: Vec<&str> = t.iter().map(|x| x.str("local").unwrap()).collect();
    assert!(local[0].starts_with("2026-11-30 06:30") && local[1].starts_with("2026-12-01 06:30") && local[2].starts_with("2026-12-02 06:30"), "{:?}", local);
    assert_eq!(fx.dev.get(&format!("{}/jobs/wk/next?count=0", DB)).status, 400);
    assert_eq!(fx.dev.get(&format!("{}/jobs/wk/next?from=yesterday", DB)).status, 400);
    assert_eq!(fx.dev.get(&format!("{}/jobs/wk/next?from=2026-11-27%2012:00", DB)).status, 400, "a time is an RFC 3339 instant");
    assert_eq!(fx.dev.get(&format!("{}/jobs/ghost/next", DB)).status, 404);
    // an update replaces what is sent: the schedule and the rules, and the retry in progress is dropped
    let r = fx.dev.patch(&format!("{}/jobs/wk", DB), &[], r#"{"schedule":"weekly mon,fri 09:30","retries":1}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    assert_eq!((j.str("schedule_text"), j.get("policy").unwrap().num("retries"), j.str("program")), (Some("weekly mon,fri 09:30"), Some(1), Some("tick")), "{}", j.to_text());
    assert_eq!(fx.dev.patch(&format!("{}/jobs/ghost", DB), &[], "{}").status, 404);
    assert_eq!(fx.dev.patch(&format!("{}/jobs/wk", DB), &[], r#"{"schedule":"daily 99:99"}"#).status, 422);
    // the old verb is gone; defining a job that exists is a 409, and an old member is refused naming the new one
    assert_eq!(fx.dev.put(&format!("{}/jobs/wk", DB), &[], "{}").status, 405);
    let r = fx.dev.post(&format!("{}/jobs", DB), r#"{"id":"wk","program":"tick","schedule":"weekly mon 09:30"}"#);
    assert_eq!((r.status, r.code().as_str()), (409, "job.exists"), "{}", r.text());
    for (body, old) in [(r#"{"retry_wait_ms":5000}"#, "retry_wait_ms"), (r#"{"schedule":{"seconds":5}}"#, "seconds"), (r#"{"tier":"x"}"#, "tier")] {
        let r = fx.dev.patch(&format!("{}/jobs/wk", DB), &[], body);
        assert!(r.status == 400 || r.status == 422, "{} {}", body, r.text());
        assert!(r.json().str("detail").unwrap_or("").contains(old) || r.text().contains(old), "{}", r.text());
    }
    // the list shows the rules and the times too
    let list = fx.dev.get(&jobs).json();
    assert!(list.to_text().contains("\"next_runs\"") && list.to_text().contains("\"policy\""), "{}", list.to_text());
}

fn dev_post(fx: &Fx, path: &str, body: &str) -> Resp {
    fx.dev.post(path, body)
}

#[test]
fn a_due_job_runs_on_schedule_and_a_late_tick_is_not_a_missed_run() {
    let fx = setup();
    fx.create(r#"{"id":"beat","program":"tick","schedule":"every 1 hours"}"#);
    let t = fx.park("beat");
    // not yet: nothing runs
    fx.tick_at(t - 1000);
    std::thread::sleep(Duration::from_millis(300));
    assert!(fx.runs("beat").is_empty());
    // five seconds late is a late tick, not a missed run
    fx.tick_at(t + 5000);
    let runs = fx.wait_runs("beat", 1);
    let r = &runs[0];
    assert_eq!((r.str("status"), r.str("trigger"), r.num("attempt")), (Some("ok"), Some("schedule"), Some(1)), "{}", r.to_text());
    assert_eq!(r.str("output"), Some("tick number 1\n"));
    // it moved on to its next time (an hour after the run, by the real clock the run was recorded with), and nothing is retried
    wait_for("the job to be recorded", || fx.job("beat").str("last_run_at").is_some());
    let j = fx.job("beat");
    assert!(fx.next_ms("beat").unwrap() > http::timefmt::now_ms(), "{}", j.to_text());
    assert_eq!(j.get("policy").unwrap().num("attempt"), Some(0));
    assert_eq!(fx.dev.delete(&format!("{}/jobs/beat", DB), &[]).status, 204);
}

#[test]
fn a_time_that_comes_while_the_run_is_still_going_is_skipped_and_recorded() {
    let fx = setup();
    fx.create(r#"{"id":"slow","program":"tick","schedule":"every 1 hours"}"#);
    let t = fx.park("slow");
    // a run in progress (the registry the server's own runs use)
    let dbh = fx.api().dbs.get("main").unwrap().unwrap();
    let _cancel = dbh.running.begin("slow");
    fx.tick_at(t + 1000);
    let runs = fx.runs("slow");
    assert_eq!(runs.len(), 1, "a skip is a run record");
    let r = &runs[0];
    assert_eq!((r.str("status"), r.num("attempt"), r.str("trigger"), r.str("actor")), (Some("skipped"), Some(0), Some("schedule"), Some("scheduler")), "{}", r.to_text());
    assert_eq!(r.get("error").unwrap().str("code"), Some("job.skipped.overlap"), "{}", r.to_text());
    // the job moved on to its next time, from the tick's moment, and did not run
    assert_eq!(fx.next_ms("slow"), Some(t + 1000 + 3_600_000));
    assert_eq!(fx.job("slow").get("running"), Some(&Json::Bool(true)));
    dbh.running.end("slow");
    assert!(fx.job("slow").str("last_run_at").is_none() || fx.job("slow").get("last_run_at") == Some(&Json::Null), "a skip is not a run");
    // the counter file was never touched
    assert_eq!(fx.dev.get(&format!("{}/files/counters/records/ticks?view=raw", DB)).status, 404);
}

#[test]
fn a_run_missed_while_the_server_was_down_is_skipped_or_run_once_never_a_burst() {
    let fx = setup();
    fx.create(r#"{"id":"m1","program":"tick","schedule":"every 1 hours"}"#);
    fx.create(r#"{"id":"m2","program":"tick","schedule":"every 1 hours","missed":"run once"}"#);
    let (t1, t2) = (fx.park("m1"), fx.park("m2"));
    // ten minutes late (the grace is two): skip says so; run once runs one
    fx.tick_at(t1 + 600_000);
    let r = &fx.runs("m1")[0];
    assert_eq!((r.str("status"), r.num("attempt")), (Some("skipped"), Some(0)), "{}", r.to_text());
    assert_eq!(r.get("error").unwrap().str("code"), Some("job.skipped.missed"), "{}", r.to_text());
    assert_eq!(fx.next_ms("m1"), Some(t1 + 600_000 + 3_600_000));
    let _ = t2;
    let runs = fx.wait_runs("m2", 1);
    assert_eq!((runs[0].str("status"), runs[0].str("trigger"), runs[0].num("attempt")), (Some("ok"), Some("schedule (missed)"), Some(1)), "{}", runs[0].to_text());
    assert_eq!(runs[0].str("output"), Some("tick number 1\n"), "m1 never ran: the counter is 1 after m2's run");
    // one run, however many hours were missed
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(fx.runs("m2").len(), 1);
    assert_eq!(fx.runs("m1").len(), 1);
}

#[test]
fn a_failed_scheduled_run_is_tried_again_after_the_growing_wait_and_a_manual_one_never() {
    let fx = setup();
    fx.create(r#"{"id":"flaky","program":"boom","schedule":"every 1 hours","retries":2,"retry_wait_seconds":1}"#);
    let t = fx.park("flaky");
    fx.tick_at(t + 1000);
    // the failure, then the server's own pass runs the retries (about 1 s, then 2 s later)
    let runs = fx.wait_runs("flaky", 3);
    let attempts: Vec<u64> = runs.iter().map(|r| r.num("attempt").unwrap()).collect();
    assert_eq!(attempts, vec![3, 2, 1], "newest first");
    assert!(runs.iter().all(|r| r.str("status") == Some("error") && r.str("trigger") == Some("schedule")), "{}", Json::Arr(runs.clone()).to_text());
    assert_eq!(runs[0].get("error").unwrap().str("code"), Some("sys.program.div_zero"));
    // out of retries: the count starts again and the job waits for its next scheduled time
    wait_for("the count to clear", || fx.job("flaky").get("policy").unwrap().num("attempt") == Some(0));
    assert!(fx.next_ms("flaky").unwrap() > http::timefmt::now_ms() + 3_000_000, "{}", fx.job("flaky").to_text());
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(fx.runs("flaky").len(), 3, "no fourth try");
    // a run by hand is attempt 1 and starts no retry
    let r = fx.dev.post(&format!("{}/jobs/flaky/run", DB), "{}").json();
    assert_eq!((r.str("status"), r.num("attempt")), (Some("error"), Some(1)), "{}", r.to_text());
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(fx.runs("flaky").len(), 4);
    assert_eq!(fx.job("flaky").get("policy").unwrap().num("attempt"), Some(0));
    // every retry is audited with the run that caused it
    let admin = fx.env.elevated("admin1");
    let audit = admin.get(&format!("{}/audit?page_size=1000", DB)).text();
    assert!(audit.contains("job flaky run 1") && audit.contains("job flaky run 3"), "every try is audited");
    assert_eq!(fx.dev.delete(&format!("{}/jobs/flaky", DB), &[]).status, 204);
}

#[test]
fn a_run_over_its_time_limit_is_stopped_and_recorded_as_a_timeout() {
    let fx = setup();
    fx.create(r#"{"id":"runaway","program":"spin","schedule":"every 1 hours","time_seconds":0.3}"#);
    assert_eq!(fx.job("runaway").get("time_seconds").map(|t| t.to_text()), Some("0.3".to_string()));
    // the old names are refused, naming the new
    for (body, new) in [(r#"{"id":"o1","program":"spin","schedule":"every 1 hours","time_ms":300}"#, "time_seconds"), (r#"{"id":"o2","program":"spin","schedule":"every 1 hours","retry_wait_secs":3}"#, "retry_wait_seconds")] {
        let r = fx.dev.post(&format!("{}/jobs", DB), body);
        assert_eq!((r.status, r.code().as_str()), (422, "job.invalid"), "{}: {}", body, r.text());
        assert!(r.text().contains(new), "{}", r.text());
    }
    let t = fx.park("runaway");
    fx.tick_at(t + 1000);
    let runs = fx.wait_runs("runaway", 1);
    let r = &runs[0];
    assert_eq!((r.str("status"), r.num("attempt"), r.str("trigger")), (Some("timeout"), Some(1), Some("schedule")), "{}", r.to_text());
    assert_eq!(r.get("error").unwrap().str("code"), Some("sys.limit.time"), "{}", r.to_text());
    // a run by hand stops the same way
    let m = fx.dev.post(&format!("{}/jobs/runaway/run", DB), "{}").json();
    assert_eq!(m.str("status"), Some("timeout"), "{}", m.to_text());
    // and a timeout counts as a failure for the retries
    fx.create(r#"{"id":"again","program":"spin","schedule":"every 1 hours","time_seconds":0.2,"retries":1,"retry_wait_seconds":1}"#);
    let t = fx.park("again");
    fx.tick_at(t + 1000);
    let runs = fx.wait_runs("again", 2);
    assert_eq!((runs[0].num("attempt"), runs[0].str("status"), runs[1].str("status")), (Some(2), Some("timeout"), Some("timeout")), "{}", Json::Arr(runs.clone()).to_text());
    assert_eq!(fx.dev.delete(&format!("{}/jobs/runaway", DB), &[]).status, 204);
    assert_eq!(fx.dev.delete(&format!("{}/jobs/again", DB), &[]).status, 204);
}
