// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
#![allow(dead_code)]

use basic_compile::{compile, CompileOptions, Deployment};
use basic_vm::harness::{MemDb, StubExecutor};
use basic_vm::*;
use std::sync::Arc;

pub struct Run {
    pub result: Result<Outcome, RunError>,
    pub out: String,
    pub vm: Vm,
}

pub fn clock() -> Clock {
    // 2026-11-23 10:30:00 UTC
    Clock::parse("2026-11-23T10:30:00", 0).unwrap()
}

pub fn cfg() -> Config {
    Config { clock: clock(), seed: 7, ..Default::default() }
}

/// The test programs of the older suites were written with the forms batch 2a removed (CRT, GOSUB, LOCATE, `x[1,2]` ...):
/// they are run through the converter first, so what they check (the run-time behaviour) is still checked, now on the
/// program `wmv basic convert` makes of them.  `compile_err` takes its text as written.
pub fn modern(src: &str) -> String {
    basic_check::convert::convert_source("t.bas", src, &basic_check::Options::default(), None).text
}

pub fn build(src: &str) -> Arc<basic_compile::Program> {
    let src = &modern(src);
    match compile("t.bas", src, &CompileOptions::default()) {
        Ok(c) => Arc::new(c.program),
        Err(ds) => panic!("compile failed:\n{}", ds.iter().map(|d| d.text()).collect::<Vec<_>>().join("\n")),
    }
}

/// A VM ready to run `src` (no database yet).
pub fn build_vm(src: &str) -> Vm {
    Vm::new(cfg(), Arc::new(Deployment::new()), build(src), vec![])
}

pub fn compile_err(src: &str) -> Vec<String> {
    match compile("t.bas", src, &CompileOptions::default()) {
        Ok(_) => panic!("expected a compile error"),
        Err(ds) => ds.iter().map(|d| format!("{}: {}", d.code, d.message)).collect(),
    }
}

/// `args` are the values of the program's parameters, in order (there is no terminal to type at).
pub fn run_with(src: &str, cfg: Config, args: &[&str], deps: &[(&str, &str)], db: Option<&MemDb>, exec: Option<StubExecutor>) -> Run {
    let prog = build(src);
    let mut d = Deployment::new();
    for (n, s) in deps {
        d.add(n, &format!("{}.bas", n), &modern(s), &CompileOptions::default()).unwrap_or_else(|e| panic!("dep {}: {:?}", n, e.iter().map(|x| x.text()).collect::<Vec<_>>()));
    }
    let mut vm = Vm::new(cfg, Arc::new(d), prog, args.iter().map(|s| s.to_string()).collect());
    let buf = SharedBuffer::new();
    vm.set_output(Box::new(buf.clone()));
    if let Some(db) = db {
        vm.set_db(db.context());
    }
    if let Some(e) = exec {
        vm.set_executor(Box::new(e));
    }
    let result = vm.run();
    Run { result, out: buf.text(), vm }
}

pub fn run(src: &str) -> Run {
    run_with(src, cfg(), &[], &[], None, None)
}

/// Run and expect success; the output.
pub fn out(src: &str) -> String {
    let r = run(src);
    match r.result {
        Ok(Outcome::Finished) => r.out,
        other => panic!("run did not finish: {:?}\noutput so far: {:?}", other, r.out),
    }
}

/// Run and expect a failure; its code.
pub fn fails(src: &str) -> RunError {
    let r = run(src);
    match r.result {
        Err(e) => e,
        Ok(o) => panic!("expected a run-time error, got {:?} with output {:?}", o, r.out),
    }
}
