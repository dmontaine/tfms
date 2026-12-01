// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A form handler's `record` parameter arrives as a collection, not as JSON text: `record{'name'}` reads, the answer
//! `result = collection {...}` comes back as the JSON the API turns into the person's values, and plain JSON text is still
//! an answer.

use auth::jx::Get;
use basic_compile::{compile, CompileOptions, Deployment};
use basic_vm::{Config, Outcome, Value, Vm};
use programs::apitypes::{from_out, to_record_arg};
use programs::deploy::ParamInfo;
use programs::runner::ArgVal;
use std::sync::Arc;
use text::json::{self, Json};

fn params() -> (ParamInfo, ParamInfo) {
    (ParamInfo { name: "record".into(), ty: Some("json".into()), dir: "in" }, ParamInfo { name: "result".into(), ty: Some("json".into()), dir: "out" })
}

/// Runs the handler `src` with `record` as the server builds the argument; the answer as the API reads it.
fn run_handler(src: &str, record: &str) -> Json {
    let (rp, op) = params();
    let c = compile("h.bas", src, &CompileOptions::default()).unwrap_or_else(|e| panic!("{:?}", e.iter().map(|d| d.text()).collect::<Vec<_>>()));
    let mut vm = Vm::new(Config::default(), Arc::new(Deployment::new()), Arc::new(c.program), Vec::new());
    match to_record_arg(&rp, &json::parse(record).unwrap()).unwrap() {
        ArgVal::Text(t) => vm.set_arg(0, Value::Str(t)),
        ArgVal::Tag(k, t) => vm.set_arg(0, Value::Tag(k, t)),
    }
    match vm.run() {
        Ok(Outcome::Finished) => {}
        other => panic!("the handler did not finish: {:?}", other),
    }
    from_out(&op, vm.out_arg(1).as_deref()).unwrap()
}

#[test]
fn record_is_a_collection_its_members_read_and_a_collection_is_the_answer() {
    let src = "subroutine h_save(record as json, result as json out) api\n   result = { got: record{'name'}, qty: record{'lines'}[1]{'qty'}, n: count(record) }\n   return\nend\n";
    let out = run_handler(src, r#"{"name":"Acme","lines":[{"qty":"5"}]}"#);
    assert_eq!(out.str("got"), Some("Acme"), "{}", out.to_text());
    // a collection built from a value that reads as a number holds a number
    assert_eq!(out.to_text(), r#"{"got":"Acme","qty":5,"n":2}"#);
}

#[test]
fn a_handler_may_still_answer_with_json_text_and_a_load_handler_gets_the_same_record() {
    // the load handler's record is built the same way, and `result = record` hands it back unchanged
    let src = "subroutine h_load(record as json, result as json out) api\n   result = record\n   return\nend\n";
    assert_eq!(run_handler(src, r#"{"status":"open"}"#).to_text(), r#"{"status":"open"}"#);
    let src = "subroutine h_save(record as json, result as json out) api\n   result = '{\"note\":\"from text\"}'\n   return\nend\n";
    assert_eq!(run_handler(src, r#"{"status":"open"}"#).to_text(), r#"{"note":"from text"}"#);
}

#[test]
fn only_a_json_parameter_gets_a_collection() {
    let (_, op) = params();
    let text_param = ParamInfo { name: "record".into(), ty: Some("text".into()), dir: "in" };
    assert!(to_record_arg(&text_param, &json::parse(r#"{"a":1}"#).unwrap()).is_err(), "a TEXT parameter still takes only a JSON string");
    assert!(matches!(to_record_arg(&op, &json::parse("[1,2]").unwrap()).unwrap(), ArgVal::Tag(basic_vm::TagKind::Json, _)), "an array is a list");
}
