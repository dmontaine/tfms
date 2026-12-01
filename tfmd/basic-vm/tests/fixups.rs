// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Fix-ups of batch 2a in the run: `env(name)` answers only from its allow-list, and a CALLed program that does not
//! compile is named with its own diagnostics.  (Kept in one file with one test that touches the environment.)

mod common;

use basic_compile::{CompileOptions, Deployment};
use basic_vm::harness::{callee_failure, terminal_form};
use basic_vm::{Config, Outcome, Vm};
use common::*;
use std::sync::Arc;

#[test]
fn env_answers_only_the_allow_listed_settings_and_an_empty_text_for_everything_else() {
    // one test owns the process environment of this binary
    std::env::set_var("TZ", "Test/Zone");
    std::env::set_var("LANG", "xx_XX");
    std::env::remove_var("LC_ALL");
    std::env::set_var("TFMD_FIXUP_SECRET", "hunter2");
    let r = run_with(
        "print 'tz=':env('TZ')\nprint 'tz=':env('tz')\nprint 'lang=':env('LANG')\nprint 'lc=':env('LC_ALL')\nprint 'secret=':env('TFMD_FIXUP_SECRET')\nprint 'home=':env('HOME')\nprint 'path=':env('PATH')\nprint 'none=':env('NO_SUCH_NAME')\n",
        Config::default(),
        &[],
        &[],
        None,
        None,
    );
    assert!(r.result.is_ok(), "{:?}", r.result);
    assert_eq!(r.out, "tz=Test/Zone\ntz=Test/Zone\nlang=xx_XX\nlc=\nsecret=\nhome=\npath=\nnone=\n");
    assert!(!r.out.contains("hunter2"));
}

#[test]
fn a_called_program_that_does_not_compile_is_named_with_its_own_diagnostics() {
    let dir = std::env::temp_dir().join(format!("tfmd-callee-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("callee.bas"), "subroutine callee(x)\n   print neverset\n   return\nend\n").unwrap();
    std::fs::write(dir.join("main.bas"), "call callee(1)\n").unwrap();
    let (dep, derrs) = Deployment::from_dir(&dir, &CompileOptions::default());
    assert!(derrs.iter().any(|d| d.file.ends_with("callee.bas")), "{:?}", derrs.iter().map(|d| d.text()).collect::<Vec<_>>());
    let prog = dep.get("main").expect("main compiles");
    let mut vm = Vm::new(Config::default(), Arc::new(dep), prog, Vec::new());
    let err = match vm.run() {
        Err(e) => e,
        Ok(Outcome::Finished) => panic!("the call must fail"),
        other => panic!("{:?}", other.is_ok()),
    };
    assert_eq!(err.code, "sys.program.not_found");
    let why = callee_failure(&err.message, &derrs).expect("the callee's own errors are shown");
    assert!(why.contains("CALLEE") && why.contains("does not compile") && why.contains("not in the program that was run"), "{}", why);
    assert!(why.contains("error[") && why.contains("--> ") && why.contains("print neverset") && why.contains('^'), "{}", why);
    // a name that is not in the project, and a different failure, say nothing of this kind
    assert!(callee_failure("Unable to load 'other' object code: the subroutine is not in the deployment", &derrs).is_none());
    assert!(callee_failure("Divide by zero error", &derrs).is_none());
    // the terminal form of several diagnostics is one after another
    assert_eq!(terminal_form(&derrs).matches("error[").count(), derrs.iter().filter(|d| d.severity == basic_syntax::codes::Severity::Error).count());
    let _ = std::fs::remove_dir_all(&dir);
}
