// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! `wmv test` itself, on sample TEST programs (design section 2).
use basic_compile::{compile, CompileOptions, Deployment};
use basic_vm::harness::*;
use std::path::PathBuf;
use std::sync::Arc;

fn dir(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("samples").join(name)
}

fn run_one(d: &str, file: &str) -> TestResult {
    let root = dir(d);
    let path = root.join(file);
    let src = std::fs::read_to_string(&path).unwrap();
    let mut o = CompileOptions::default();
    o.check.path = Some(path.clone());
    let (dep, errs) = Deployment::from_dir(&root, &o);
    assert!(errs.is_empty(), "{:?}", errs.iter().map(|e| e.text()).collect::<Vec<_>>());
    let prog = compile(&path.to_string_lossy(), &src, &o).unwrap().program;
    let spec = load_spec(&path.with_extension("json")).unwrap();
    run_test_program(Arc::new(prog), Arc::new(dep), spec, file)
}

fn args(v: &[&str]) -> Vec<Vec<u8>> {
    v.iter().map(|s| s.as_bytes().to_vec()).collect()
}

#[test]
fn a_test_with_fixtures_stubs_clock_args_and_output_passes() {
    let r = run_one("good", "order_total.bas");
    assert_eq!(r.status, "passed", "{} {:?}", r.message, r.error);
    assert_eq!(r.output, "total    14.40\n");
    // line coverage: every executable line of the test ran
    assert_eq!(r.executed, r.total, "missed lines {:?}", r.missed);
    assert!(r.to_json().contains("\"status\":\"passed\"") && r.to_json().contains("\"coverage\""));
}

#[test]
fn a_tests_subroutine_block_runs_with_the_sidecar_args_as_its_parameters() {
    let r = run_one("good", "t_args.bas");
    assert_eq!(r.status, "passed", "{} {:?}", r.message, r.error);
    assert_eq!(r.output, "X Y\n");
    // a wrong argument fails the assert inside it: the body really ran
    let tmp = std::env::temp_dir().join(format!("tfmd-targs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::copy(dir("good").join("t_args.bas"), tmp.join("t_args.bas")).unwrap();
    std::fs::write(tmp.join("t_args.json"), "{\"args\":[\"Z\",\"Y\"]}").unwrap();
    assert_eq!(run_test_cmd(&args(&[tmp.to_str().unwrap()])), 1);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn a_test_can_call_a_real_subroutine_of_the_deployment() {
    let r = run_one("good", "helper_test.bas");
    assert_eq!(r.status, "passed", "{} {:?}", r.message, r.error);
}

#[test]
fn a_failed_assert_is_a_structured_failure_with_line_and_message() {
    let r = run_one("bad", "failing.bas");
    assert_eq!(r.status, "failed");
    assert_eq!(r.output, "before\n", "the test stops at the first failed assertion");
    let e = r.error.as_ref().unwrap();
    assert_eq!(e.code, "test.assert");
    assert_eq!(e.line, 3);
    assert!(e.message.contains("1 = 2") && e.message.contains("one is not two"), "{}", e.message);
    assert!(r.missed.contains(&4), "the line after the failure was not covered: {:?}", r.missed);
    let j = r.to_json();
    assert!(j.contains("\"status\":\"failed\"") && j.contains("\"line\":3"), "{}", j);
}

#[test]
fn a_run_time_error_is_reported_as_an_error_not_a_failure() {
    let r = run_one("bad", "erroring.bas");
    assert_eq!(r.status, "error");
    assert_eq!(r.error.as_ref().unwrap().code, "sys.program.div_zero");
}

#[test]
fn the_command_exit_codes_and_the_same_result_every_time() {
    assert_eq!(run_test_cmd(&args(&["--format", "json", dir("good").to_str().unwrap()])), 0);
    assert_eq!(run_test_cmd(&args(&[dir("bad").to_str().unwrap()])), 1);
    assert_eq!(run_test_cmd(&args(&[])), 2);
    // determinism: two runs give identical results
    let a = run_one("good", "order_total.bas").to_json();
    let b = run_one("good", "order_total.bas").to_json();
    assert_eq!(a, b);
}

#[test]
fn a_path_that_does_not_exist_is_refused_not_reported_as_zero_passed() {
    let gone = std::env::temp_dir().join(format!("tfmd-no-such-test-{}", std::process::id()));
    assert_eq!(run_test_cmd(&args(&[gone.to_str().unwrap()])), 2);
    // one missing path among good ones refuses the whole run: nothing is half-run
    assert_eq!(run_test_cmd(&args(&[dir("good").to_str().unwrap(), gone.to_str().unwrap()])), 2);
}

#[test]
fn a_misspelt_sidecar_key_is_refused_naming_the_nearest_key() {
    let d = std::env::temp_dir().join(format!("tfmd-sidecar-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let side = d.join("t.json");
    for (bad, near) in [("expect_ouput", "expect_output"), ("fixture", "fixtures"), ("stub", "stubs"), ("clok", "clock")] {
        std::fs::write(&side, format!("{{\"{}\":1}}", bad)).unwrap();
        let e = load_spec(&side).err().unwrap_or_else(|| panic!("{} was ignored", bad));
        assert!(e.contains(bad) && e.contains(&format!("did you mean \"{}\"", near)), "{}", e);
    }
    // a key that is nothing like any gets the list of keys
    std::fs::write(&side, "{\"zzzzzzzzzzzz\":1}").unwrap();
    assert!(load_spec(&side).err().unwrap().contains("the keys are"));
    // W0: the sidecar's `input` is refused naming `args`
    std::fs::write(&side, "{\"input\":[\"a\"]}").unwrap();
    let e = load_spec(&side).err().expect("input is refused");
    assert!(e.contains("\"input\"") && e.contains("`args`"), "{}", e);
    std::fs::write(&side, "{\"args\":[\"a\",\"b\"]}").unwrap();
    assert_eq!(load_spec(&side).unwrap().args, vec!["a".to_string(), "b".to_string()]);
    // the right keys are accepted
    std::fs::write(&side, "{\"clock\":\"2026-11-23T10:30:00\",\"seed\":3,\"expect_output\":\"x\"}").unwrap();
    assert!(load_spec(&side).is_ok());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn wrong_expected_output_fails_the_test() {
    let root = dir("good");
    let src = std::fs::read_to_string(root.join("helper_test.bas")).unwrap();
    let mut o = CompileOptions::default();
    o.check.path = Some(root.join("helper_test.bas"));
    let prog = compile("helper_test.bas", &src, &o).unwrap().program;
    let (dep, _) = Deployment::from_dir(&root, &o);
    let spec = TestSpec { seed: 1, expect_output: Some("something else".into()), ..Default::default() };
    let r = run_test_program(Arc::new(prog), Arc::new(dep), spec, "helper_test.bas");
    assert_eq!(r.status, "failed");
}
