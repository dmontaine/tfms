// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! `wmv basic run FILE --db BASE` against a real database file.
use basic_vm::harness::run_basic_cmd;
use std::sync::Arc;

fn args(v: &[&str]) -> Vec<Vec<u8>> {
    v.iter().map(|s| s.as_bytes().to_vec()).collect()
}

#[test]
fn basic_run_fills_the_parameters_from_arg_and_refuses_input() {
    let dir = std::env::temp_dir().join(format!("tfmd-run-arg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let prog = dir.join("greet.bas");
    std::fs::write(&prog, "subroutine greet(a, b)\n   print 'hello ':a:' ':b\nend subroutine\n").unwrap();
    let p = prog.to_str().unwrap();
    // the values fill the parameters in order
    assert_eq!(run_basic_cmd(&args(&["run", p, "--arg", "Ann", "--arg", "Bo"])), 0);
    // more values than parameters: refused, exit 2
    assert_eq!(run_basic_cmd(&args(&["run", p, "--arg", "1", "--arg", "2", "--arg", "3"])), 2);
    // a value is needed after --arg
    assert_eq!(run_basic_cmd(&args(&["run", p, "--arg"])), 2);
    // --input is gone: refused, exit 2, naming --arg
    assert_eq!(run_basic_cmd(&args(&["run", p, "--input", "Ann"])), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn basic_run_writes_to_a_real_database_and_reports_errors() {
    let dir = std::env::temp_dir().join(format!("tfmd-run-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let base = dir.join("shop");
    let key = db::master::generate(&db::master::next_to(&base)).unwrap();
    {
        let d = db::Database::create(&base, &key).unwrap();
        let mut s = d.session();
        s.write(store::ks::FILES, b"orders", &catalog::filerec::bare("orders", 40)).unwrap();
    }
    let prog = dir.join("add.bas");
    std::fs::write(&prog, "write 'a':fm:'b' to orders, 'R1'\nr = read(orders, 'R1')\nprint 'wrote ':r<2>\n").unwrap();
    let rc = run_basic_cmd(&args(&["run", prog.to_str().unwrap(), "--db", base.to_str().unwrap()]));
    assert_eq!(rc, 0);
    {
        let d = Arc::new(db::Database::open(&base, &key).unwrap());
        let mut s = d.session();
        let rec = s.read(40, b"R1").unwrap().unwrap();
        assert_eq!(rec, b"a\x1db");
    }
    // a failing program: exit 1, and the structured error is printed
    let bad = dir.join("bad.bas");
    std::fs::write(&bad, "x = 0\nprint 1 / x\n").unwrap();
    assert_eq!(run_basic_cmd(&args(&["run", bad.to_str().unwrap(), "--format", "json"])), 1);
    // a program that does not compile: exit 1, nothing runs
    let worse = dir.join("worse.bas");
    std::fs::write(&worse, "print neverset\n").unwrap();
    assert_eq!(run_basic_cmd(&args(&["run", worse.to_str().unwrap()])), 1);
    assert_eq!(run_basic_cmd(&args(&["run"])), 2);
    assert_eq!(run_basic_cmd(&args(&["frobnicate"])), 2);
    let _ = std::fs::remove_dir_all(&dir);
}
