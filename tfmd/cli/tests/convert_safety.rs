// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `wmv basic explain` with no code prints its usage, naming the command, as every other subcommand does (the rename check, RN7).

use std::process::Command;

fn wmv() -> Command {
    Command::new(env!("CARGO_BIN_EXE_wmv"))
}

#[test]
fn explain_with_no_code_prints_the_usage_naming_the_command() {
    let o = wmv().args(["basic", "explain"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(String::from_utf8_lossy(&o.stderr), "usage: wmv basic explain CODE\n");
    assert_eq!(String::from_utf8_lossy(&o.stdout), "");
}

#[test]
fn explain_of_the_new_code_answers() {
    let o = wmv().args(["basic", "explain", "B0275"]).output().unwrap();
    assert_eq!(o.status.code(), Some(0));
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(out.contains("B0275") && out.contains("end if"), "{}", out);
}
