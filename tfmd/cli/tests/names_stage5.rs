// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Names stage 5, rows 30 and 194: `tfmd basic check` says how many places of a program are checked only when it runs - in the
//! text form and, in JSON, as one finding of severity `info` (the answer stays a list).

use std::path::PathBuf;
use std::process::Command;

fn tfmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tfmd"))
}

fn dir(tag: &str) -> PathBuf {
    let d = PathBuf::from(format!("/tmp/tfmd-n5-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn check_counts_the_places_that_are_checked_when_the_program_runs() {
    let d = dir("count");
    let prog = d.join("count.bas");
    std::fs::write(&prog, "order = read(orders, 'O1')\nf = 'amount'\nprint order{f}\ng = 'status'\nprint order{g}\nprint order{'status'}\nend\n").unwrap();
    let t = tfmd().args(["basic", "check", "--format", "text"]).arg(&prog).output().unwrap();
    let out = String::from_utf8_lossy(&t.stdout).into_owned();
    assert_eq!(t.status.code(), Some(0), "{}", out);
    assert!(out.contains("2 places checked when the program runs"), "{}", out);
    let j = tfmd().args(["basic", "check", "--format", "json"]).arg(&prog).output().unwrap();
    assert_eq!(j.status.code(), Some(0));
    let v = String::from_utf8_lossy(&j.stdout).into_owned();
    assert!(v.trim_start().starts_with('['), "the answer stays a list: {}", v);
    assert_eq!(v.matches("\"severity\": \"info\"").count(), 1, "{}", v);
    assert!(v.contains("2 places checked when the program runs"), "{}", v);
    // a program with nothing computed says nothing of it
    let plain = d.join("plain.bas");
    std::fs::write(&plain, "print 1\nend\n").unwrap();
    let t = tfmd().args(["basic", "check"]).arg(&plain).output().unwrap();
    assert!(!String::from_utf8_lossy(&t.stdout).contains("places checked"), "{}", String::from_utf8_lossy(&t.stdout));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn check_refuses_a_value_hole_in_an_execute_sentence_naming_using() {
    let d = dir("hole");
    let prog = d.join("hole.bas");
    std::fs::write(&prog, "fname = 'orders'\nlim = 80\nexecute $'LIST {fname} WHERE amount > {lim}'\nend\n").unwrap();
    let t = tfmd().args(["basic", "check"]).arg(&prog).output().unwrap();
    let out = String::from_utf8_lossy(&t.stdout).into_owned();
    assert_eq!(t.status.code(), Some(1), "{}", out);
    assert!(out.contains("B0256") && out.contains("using"), "{}", out);
    let ok = d.join("ok.bas");
    std::fs::write(&ok, "fname = 'orders'\nlim = 80\nexecute $'LIST {fname} WHERE amount > :limit' using limit = lim\nend\n").unwrap();
    let t = tfmd().args(["basic", "check"]).arg(&ok).output().unwrap();
    let out = String::from_utf8_lossy(&t.stdout).into_owned();
    assert_eq!(t.status.code(), Some(0), "{}", out);
    assert!(out.contains("1 places checked when the program runs"), "{}", out);
    let _ = std::fs::remove_dir_all(&d);
}
