// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! The loud rule: nothing the compiler or VM accepts may be silently ignored.
mod common;
use basic_vm::harness::*;
use basic_vm::*;
use common::*;

#[test]
fn hush_suppresses_terminal_output_and_echo_controls_data_echo() {
    assert_eq!(out("print 'a'\nhush on\nprint 'b'\nhush off\nprint 'c'\nhush 1\nprint 'd'\nhush 0\nprint 'e'\n"), "a\nc\ne\n");
    assert_eq!(out("data 'x'\ninput a\necho off\ndata 'y'\ninput b\necho on\nprint a:b\n"), "x\nxy\n");
}

#[test]
fn heading_footing_and_page_breaks() {
    let mut c = cfg();
    c.limits.time = None;
    c.page_length = 6;
    let src = "heading \"Report 'P'\"\nfooting '-- end --'\nfor i = 1 to 5\n   print 'l':i\nnext i\n";
    let r = run_with(&src, c, &[], &[], None, None);
    assert!(r.result.is_ok(), "{:?}", r.result);
    assert_eq!(r.out, "Report 1\nl1\nl2\nl3\nl4\n-- end --\n\u{c}Report 2\nl5\n-- end --\n");
}

#[test]
fn page_statement_heading_codes_and_unknown_code() {
    let r = run("heading \"H 'D' 'T'\"\nprint 'x'\n");
    assert!(r.result.is_ok());
    assert_eq!(r.out, "H 23 NOV 2026 10:30:00\nx\n");
    assert_eq!(out("heading \"P='P'\"\nprint 'a'\npage\nprint 'b'\n"), "P=1\na\n\u{c}P=2\nb\n");
    let e = fails("heading \"x 'C'\"\n");
    assert_eq!(e.code, "sys.feature.not_yet_available");
}

#[test]
fn statements_that_would_do_nothing_are_errors() {
    for stmt in ["printer on", "break off", "como on 'x'", "setpu 1, 2, 3", "save.screen", "keyedit 1, 2", "casing on", "mark.mapping off", "csv.mode 1", "inputtrap 'x' goto done"] {
        let src = format!("{}\ndone:\nprint 'ran'\n", stmt);
        match basic_compile::compile("t.bas", &src, &Default::default()) {
            Err(_) => continue, // refused at compile time is loud too
            Ok(c) => {
                let mut vm = Vm::new(cfg(), std::sync::Arc::new(Default::default()), std::sync::Arc::new(c.program), vec![]);
                let e = vm.run().unwrap_err();
                assert_eq!(e.code, "sys.feature.not_yet_available", "{}", stmt);
            }
        }
    }
}

#[test]
fn keywords_that_would_be_ignored_are_errors() {
    let db_src = [
        "open 'f' readonly to fv then null else null\n",
        "open 'f' sync to fv then null else null\n",
        "execute 'x' passlist l\n",
        "readnext id, vp, sp else null\n",
        "precision inherit\n",
        "input a waiting 5\n",
    ];
    for src in db_src {
        let full = format!("l = ''\nvp = ''\nsp = ''\n{}", src);
        match basic_compile::compile("t.bas", &full, &Default::default()) {
            Err(_) => {}
            Ok(c) => {
                let mut vm = Vm::new(cfg(), std::sync::Arc::new(Default::default()), std::sync::Arc::new(c.program), vec![]);
                assert_eq!(vm.run().unwrap_err().code, "sys.feature.not_yet_available", "{}", src);
            }
        }
    }
}

#[test]
fn directives_and_loop_control_that_would_be_ignored_are_compile_errors() {
    assert!(compile_err("$mode uv.locate\nprint 1\n").iter().any(|m| m.starts_with("B01")));
    assert!(compile_err("continue\nprint 1\n").iter().any(|m| m.starts_with("B0146")));
    assert!(compile_err("exit\nprint 1\n").iter().any(|m| m.starts_with("B0146")));
}

#[test]
fn task_locks_do_something() {
    let mut cat = SimpleCatalog::default();
    cat.add("x", vec![]);
    let db = MemDb::new(cat);
    let src = "lock 3 then print 'got' else print 'busy'\nunlock 3\nlock 3 then print 'got again' else print 'busy'\n";
    let a = run_with(src, cfg(), &[], &[], Some(&db), None);
    assert_eq!(a.out, "got\ngot again\n");
    // session `a` still holds task lock 3: another session is refused (ELSE) until it ends
    let b = run_with("lock 3 then print 'got' else print 'busy'\n", cfg(), &[], &[], Some(&db), None);
    assert_eq!(b.out, "busy\n");
    drop(a);
    let c = run_with("lock 3 then print 'got' else print 'busy'\n", cfg(), &[], &[], Some(&db), None);
    assert_eq!(c.out, "got\n");
}

fn scale_db() -> MemDb {
    let mut cat = SimpleCatalog::default();
    cat.add("orders", vec![FieldInfo { name: "AMOUNT".into(), ty: FieldType::Number { scale: 2 }, checked: false }]);
    MemDb::new(cat)
}

#[test]
fn money_is_never_rounded_silently_on_write() {
    let db = scale_db();
    let w = |v: &str| format!("open 'orders' to f then null else stop 'x'\nrec = ''\nrec<1> = {}\nwrite rec to f, 'A'\n", v);
    let e = run_with(&w("19.99 * 1.0825"), cfg(), &[], &[], Some(&db), None).result.unwrap_err();
    assert_eq!(e.code, "sys.data.scale");
    assert!(e.message.contains("ROUND"), "{}", e.message);
    // rounded by the program: accepted, stored at the field's scale
    let ok = run_with(&w("round(19.99 * 1.0825, 2)"), cfg(), &[], &[], Some(&db), None);
    assert!(ok.result.is_ok(), "{:?}", ok.result);
    let ks = db.catalog.file("orders").unwrap().keyspace;
    assert_eq!(db.session().read(ks, b"A").unwrap().unwrap(), b"21.64");
    // OCONV also rounds; fewer decimals are padded
    assert!(run_with(&w("oconv(19.999, 'MD0')"), cfg(), &[], &[], Some(&db), None).result.is_ok());
    assert!(run_with(&w("7"), cfg(), &[], &[], Some(&db), None).result.is_ok());
    assert_eq!(db.session().read(ks, b"A").unwrap().unwrap(), b"7.00");
}
