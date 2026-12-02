// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! The converter never changes a program's meaning (names table `convert-safety-names.md`): each made-up OLD program is converted AND
//! run, and what it prints is compared with what the MultiValue meaning prints (written in each test, with the reason).  The converted
//! text itself is checked in `basic-check/tests/convert_safety.rs`.

mod common;
use basic_check::convert::{convert_source, FileResult};
use basic_check::Options;
use basic_compile::{compile, CompileOptions, Deployment};
use basic_vm::harness::*;
use basic_vm::*;
use common::*;
use std::sync::Arc;

fn db() -> MemDb {
    let mut cat = SimpleCatalog::default();
    let f = |n: &str, t: FieldType| FieldInfo { name: n.into(), ty: t, checked: false };
    let sh = || FieldShape { list: false, group: None, refto: None };
    cat.add_shaped("orders", vec![f("odate", FieldType::Date), f("amount", FieldType::Number { scale: 2 }), f("status", FieldType::Text)], vec![sh(), sh(), sh()]);
    MemDb::new(cat)
}

const FM: char = '\u{1d}';

fn seeded() -> MemDb {
    let d = db();
    let ks = d.catalog.file("orders").unwrap().keyspace;
    let mut s = d.session();
    s.write(ks, b"O1", format!("20261123{FM}100.00{FM}OPEN").as_bytes()).unwrap();
    s.write(ks, b"O2", format!("20261124{FM}50.00{FM}SHIPPED").as_bytes()).unwrap();
    drop(s);
    d
}

fn conv(old: &str) -> FileResult {
    convert_source("t.bas", old, &Options::default(), None)
}

/// The old program converted, with nothing left for a person, run on the seeded database: what it prints.
fn prints(old: &str) -> String {
    let r = conv(old);
    assert!(r.reports.is_empty(), "left for a person: {:?}\n{}", r.reports.iter().map(|x| format!("{} line {}: {}", x.code, x.line, x.why)).collect::<Vec<_>>(), r.text);
    let prog = match compile("t.bas", &r.text, &CompileOptions::default()) {
        Ok(c) => Arc::new(c.program),
        Err(ds) => panic!("compile failed:\n{}\n{}", ds.iter().map(|x| x.text()).collect::<Vec<_>>().join("\n"), r.text),
    };
    let d = seeded();
    let mut vm = Vm::new(cfg(), Arc::new(Deployment::new()), prog, vec![]);
    let buf = SharedBuffer::new();
    vm.set_output(Box::new(buf.clone()));
    vm.set_db(d.context());
    let res = vm.run();
    assert!(matches!(res, Ok(Outcome::Finished)), "{:?} (output {:?})\n{}", res, buf.text(), r.text);
    buf.text()
}

// The owner's trap, as an old program: the THEN branch of `if mode` ends in a one-line `if`, then `end else`.
fn eight(mode: u32) -> String {
    format!("mode = {}\nif mode then\nif mode > 1 then crt 'big'\nend else\ncrt 'off'\nend\ncrt 'after'\nend\n", mode)
}

#[test]
fn the_one_line_if_before_end_else_keeps_its_meaning() {
    // MultiValue: the `else` is `if mode`'s (the `end` closed the THEN branch) and `crt 'after'` runs always.
    assert_eq!(prints(&eight(0)), "off\nafter\n");
    // mode 1: the THEN branch runs, its one-line `if` does nothing
    assert_eq!(prints(&eight(1)), "after\n");
    assert_eq!(prints(&eight(2)), "big\nafter\n");
}

#[test]
fn a_one_line_if_with_its_own_else_before_end_else_keeps_its_meaning() {
    let old = |mode: u32| format!("mode = {}\nif mode then\nif mode > 1 then crt 'big' else crt 'mid'\nend else\ncrt 'off'\nend\ncrt 'after'\nend\n", mode);
    assert_eq!(prints(&old(0)), "off\nafter\n");
    assert_eq!(prints(&old(1)), "mid\nafter\n");
    assert_eq!(prints(&old(2)), "big\nafter\n");
}

// `read ... else` as the last statement of the THEN branch (the converter rewrites the read; the `else` after it stays the outer one's).
fn read_else(flag: u32, id: &str) -> String {
    format!("open 'orders' to f else stop 'no orders'\nflag = {}\nif flag then\nread r from f, '{}' else crt 'missing'\nend else\ncrt 'off'\nend\ncrt 'after'\nend\n", flag, id)
}

#[test]
fn a_read_with_an_else_before_end_else_keeps_its_meaning() {
    // MultiValue: flag 0 -> off; flag 1 -> the read finds the record (nothing printed) or prints `missing`; `after` always
    assert_eq!(prints(&read_else(0, "O1")), "off\nafter\n");
    assert_eq!(prints(&read_else(1, "O1")), "after\n");
    assert_eq!(prints(&read_else(1, "NOPE")), "missing\nafter\n");
}

// `delete ... else` as the last statement of the THEN branch.
fn delete_else(flag: u32, id: &str) -> String {
    format!("open 'orders' to f else stop 'no orders'\nflag = {}\nif flag then\ndelete f, '{}' else crt 'missing'\nend else\ncrt 'off'\nend\ncrt 'after'\nend\n", flag, id)
}

#[test]
fn a_delete_with_an_else_before_end_else_keeps_its_meaning() {
    assert_eq!(prints(&delete_else(0, "O2")), "off\nafter\n");
    assert_eq!(prints(&delete_else(1, "O2")), "after\n");
    assert_eq!(prints(&delete_else(1, "NOPE")), "missing\nafter\n");
}

// The B0258 then B0240 two-step: a read with THEN and ELSE blocks whose THEN ends in a statement that could take the `else`.
#[test]
fn a_read_then_block_ending_in_a_one_line_if_keeps_its_meaning() {
    let old = |id: &str| format!("open 'orders' to f else stop 'no orders'\nread r from f, '{}' then\nif r = 'x' then crt 'x'\nend else\ncrt 'missing'\nend\ncrt 'after'\nend\n", id);
    // found: the record is not 'x' (it is a stored record), so nothing; missing: the else
    assert_eq!(prints(&old("O1")), "after\n");
    assert_eq!(prints(&old("NOPE")), "missing\nafter\n");
}

// CS9: a GOTO to an exit block.
#[test]
fn a_goto_to_an_exit_block_runs_the_block_and_stops() {
    let old = |bad: u32| format!("bad = {}\ncrt 'start'\nif bad then goto finish\ncrt 'work'\nfinish:\n   crt 'cleanup'\nstop\n", bad);
    // MultiValue: bad -> start, cleanup; not bad -> start, work, then the code falls into `finish`: cleanup
    assert_eq!(prints(&old(1)), "start\ncleanup\n");
    assert_eq!(prints(&old(0)), "start\nwork\ncleanup\n");
}

#[test]
fn an_exit_block_that_runs_to_the_programs_end_stops_there() {
    let old = |bad: u32| format!("bad = {}\nif bad then goto done\ncrt 'work'\ndone:\n   crt 'cleanup'\nend\n", bad);
    assert_eq!(prints(&old(1)), "cleanup\n");
    assert_eq!(prints(&old(0)), "work\ncleanup\n");
}

#[test]
fn the_helpers_of_this_file_are_the_ones_the_other_suites_use() {
    // (the run harness is the shared one: a program run the plain way prints the same)
    let r = run_with("crt 'x'\n", cfg(), &[], &[], None, None);
    assert_eq!(r.out, "x\n");
}
