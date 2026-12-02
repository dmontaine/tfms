// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Large queries (self-configuration stage 2b, `cleanroom/shared/selfconfig-2b-names.md` rows 133-136 and clarification (e)): a query the
//! planner answers by SCANNING a file of more than `large_records` records, because of a condition or a sort no index serves, asks the
//! request's gate for a heavy slot before it runs and holds it while it runs; an indexed or id query, a scan of a small file, and a list
//! with no condition (or sorted by the id) take none.  And the held results draw their cells from one budget, shared by every engine.

mod common;

use common::*;
use query::{HeldBudget, Input, OpenHost, Params, RunCtx};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// A file of `n` records with an unindexed field X and an indexed field Y, and an engine for which more than `large` records is large.
fn env(n: usize, large: usize) -> Env {
    let mut e = Env::empty();
    e.op(r#"{"op":"create_file","file":"BIG"}"#);
    e.op(r#"{"op":"define_field","file":"BIG","name":"X","pos":1,"type":"text"}"#);
    e.op(r#"{"op":"define_field","file":"BIG","name":"Y","pos":2,"type":"text","indexed":true}"#);
    let recs: Vec<(String, Vec<u8>)> = (0..n).map(|i| (format!("r{:05}", i), rec(&[&format!("x{}", i % 7), &format!("y{}", i % 5)]))).collect();
    e.put("BIG", &recs);
    e.eng.limits.large_records = large;
    e
}

/// Runs the sentence once, with the indexes, with a gate that counts the slots asked for (`busy`: the gate says the server is busy).
fn run(e: &Env, sentence: &str, busy: bool) -> (Result<usize, query::QueryError>, u32, u32) {
    let (asked, held) = (Rc::new(Cell::new(0u32)), Rc::new(Cell::new(0u32)));
    let (a2, h2) = (asked.clone(), held.clone());
    struct Slot(Rc<Cell<u32>>);
    impl Drop for Slot {
        fn drop(&mut self) {
            self.0.set(self.0.get() - 1);
        }
    }
    let _g = catalog::computed::set_scan_gate(Arc::new(move || {
        a2.set(a2.get() + 1);
        if busy {
            return Err("A heavy request waited for a free slot as long as it may.".to_string());
        }
        h2.set(h2.get() + 1);
        Ok(Box::new(Slot(h2.clone())) as Box<dyn std::any::Any>)
    }));
    let st = e.cat.state();
    let snap = e.db.store().snapshot().unwrap();
    let r = e.eng.run(&snap.as_ref(), &st, &OpenHost, "tester", Input::Sentence(sentence), &Params::new(), &mut RunCtx::default());
    drop(snap);
    // (the slot is given back when the query has run)
    let left = held.get();
    (r.map(|o| o.result.rows.len()), asked.get(), left)
}

#[test]
fn a_scan_of_more_than_the_large_records_by_a_condition_takes_a_slot_and_gives_it_back() {
    let e = env(300, 100);
    let (r, asked, left) = run(&e, "LIST BIG X WHERE X = \"x3\"", false);
    assert_eq!(r.unwrap(), 43, "the answer is the answer");
    assert_eq!((asked, left), (1, 0), "one slot asked for, and given back when the query ended");
    // a condition no index serves, on a sort too
    let (r, asked, _) = run(&e, "LIST BIG X BY X", false);
    assert_eq!((r.unwrap(), asked), (300, 1), "a sort by a field is a sort no index serves");
    // the plan itself says so
    let st = e.cat.state();
    let snap = e.db.store().snapshot().unwrap();
    let out = e.eng.run(&snap.as_ref(), &st, &OpenHost, "tester", Input::Sentence("COUNT BIG WHERE X = \"x1\""), &Params::new(), &mut RunCtx::default()).unwrap();
    assert!(out.plan.large && out.plan.strategy == "scan");
}

#[test]
fn an_indexed_or_id_query_a_small_scan_and_a_list_with_no_condition_take_no_slot() {
    let e = env(300, 100);
    // an index serves it (Y is indexed: the 60 records of one value are fewer than half the file)
    let (r, asked, _) = run(&e, "LIST BIG X WHERE Y = \"y2\"", false);
    assert_eq!((r.unwrap(), asked), (60, 0), "an indexed query of any size takes no slot");
    // a record named by its id
    let (r, asked, _) = run(&e, "LIST BIG WHERE ID = \"r00007\"", false);
    assert_eq!((r.unwrap(), asked), (1, 0));
    // no condition, no sort: clarification (e) - not a scan because of a condition
    let (r, asked, _) = run(&e, "LIST BIG X", false);
    assert_eq!((r.unwrap(), asked), (300, 0), "a list with no condition takes no slot");
    // and a scan of a file of up to the large number of records (100 records, large is 100: not more than)
    let small = env(100, 100);
    let (r, asked, _) = run(&small, "LIST BIG X WHERE X = \"x3\"", false);
    assert_eq!((r.unwrap(), asked), (14, 0), "100 records is not more than 100");
    let one_more = env(101, 100);
    let (r, asked, _) = run(&one_more, "LIST BIG X WHERE X = \"x3\"", false);
    assert_eq!((r.unwrap(), asked), (14, 1), "101 records is");
    // a thread with no gate (the command line, a job's own thread) never waits
    let st = e.cat.state();
    let snap = e.db.store().snapshot().unwrap();
    assert!(e.eng.run(&snap.as_ref(), &st, &OpenHost, "tester", Input::Sentence("LIST BIG X WHERE X = \"x3\""), &Params::new(), &mut RunCtx::default()).is_ok());
}

#[test]
fn a_large_query_that_finds_the_server_busy_is_refused_before_it_runs() {
    let e = env(300, 100);
    let (r, asked, _) = run(&e, "LIST BIG X WHERE X = \"x3\"", true);
    let err = r.unwrap_err();
    assert_eq!((err.code, asked), ("server.busy", 1));
    assert!(err.message.contains("waited for a free slot"), "{}", err.message);
}

#[test]
fn every_engine_draws_its_held_cells_from_the_one_budget() {
    // rows 113, 124: the cap is the SERVER's - two databases' engines share it
    let budget = HeldBudget::new(1000);
    let (ea, eb) = (query::Engine::with_budget(budget.clone()), query::Engine::with_budget(budget.clone()));
    let big = |n: usize| env(n, 100).q("LIST BIG X Y");
    // 300 rows of 3 columns (the ID column too) = 900 cells
    let r900 = big(300);
    assert_eq!(r900.cells(), 900);
    let id_a = ea.results.put("ann", r900).expect("900 of 1000 fits");
    assert_eq!(budget.usage().cells, 900);
    // 40 rows = 120 cells: 900 + 120 passes 1000, for the OTHER engine as for this one
    let err = eb.results.put("bob", big(40)).unwrap_err();
    assert_eq!(err.code, "server.busy");
    assert!(err.message.contains("held") && err.message.contains("fetch or let") && err.message.contains("narrow the query"), "{}", err.message);
    let u = budget.usage();
    assert_eq!((u.cells, u.results, u.refused, u.cap), (900, 1, 1, 1000));
    // 30 rows = 90 cells fits beside it
    let id_b = eb.results.put("bob", big(30)).expect("90 more fits");
    assert_eq!(budget.usage().cells, 990);
    // dropping one gives its cells back; so does an expiry, and so does an engine that goes away
    assert!(ea.results.drop_result("ann", &id_a));
    assert_eq!((budget.usage().cells, budget.usage().results), (90, 1));
    drop(eb);
    assert_eq!((budget.usage().cells, budget.usage().results), (0, 0));
    let _ = id_b;
    let short = query::Results::with_budget(Duration::from_millis(100), budget.clone());
    short.put("cy", big(10)).unwrap();
    assert_eq!(budget.usage().cells, 30);
    std::thread::sleep(Duration::from_millis(250));
    assert!(short.list("cy").is_empty());
    assert_eq!(budget.usage().cells, 0, "an expired result gave its cells back");
}
