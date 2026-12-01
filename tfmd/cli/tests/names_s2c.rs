// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! BASIC 2b part 2, the current language for every program: a small program run by `tfmd basic run` reports the Invalid values it
//! made on standard error, and `tfmd basic check` asks no final `end` of it.

use std::path::PathBuf;
use std::process::Command;

fn tfmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tfmd"))
}

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("tfmd-s2c-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn a_run_reports_the_invalid_values_the_program_made_on_standard_error() {
    let d = dir("invalid");
    let prog = d.join("made.bas");
    std::fs::write(&prog, "n = parse('x', 'number')\nprint (n is invalid)\n").unwrap();
    let o = tfmd().args(["basic", "run"]).arg(&prog).output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert_eq!(o.status.code(), Some(0), "{}", err);
    assert_eq!(String::from_utf8_lossy(&o.stdout), "1\n");
    assert!(err.contains("invalid values: 0 read, 1 made, 0 written"), "{}", err);
    // nothing invalid: nothing said
    let clean = d.join("clean.bas");
    std::fs::write(&clean, "n = parse('12', 'number')\nprint n\n").unwrap();
    let o = tfmd().args(["basic", "run"]).arg(&clean).output().unwrap();
    assert_eq!(o.status.code(), Some(0));
    assert!(!String::from_utf8_lossy(&o.stderr).contains("invalid values"), "{}", String::from_utf8_lossy(&o.stderr));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_small_program_is_checked_as_the_current_language() {
    let d = dir("check");
    // no final end is asked of it
    let ok = d.join("ok.bas");
    std::fs::write(&ok, "print 'hello'\n").unwrap();
    let o = tfmd().args(["basic", "check"]).arg(&ok).output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    assert_eq!(o.status.code(), Some(0), "{}", out);
    assert!(!out.contains("B0151"), "{}", out);
    // a bare end names the block it would close, and rollback outside a transaction is refused
    let bad = d.join("bad.bas");
    std::fs::write(&bad, "x = 1\nif x = 1 then\n  print x\nend\nrollback\n").unwrap();
    let o = tfmd().args(["basic", "check"]).arg(&bad).output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    assert_eq!(o.status.code(), Some(1), "{}", out);
    assert!(out.contains("end if") && out.contains("B0265"), "{}", out);
    let _ = std::fs::remove_dir_all(&d);
}
