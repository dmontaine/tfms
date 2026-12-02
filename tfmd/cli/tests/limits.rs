// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd limits`: the list, `--format json` and `table` are the limits registry's, and the command needs no
//! data directory (it reads no database).

use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_tfmd");

fn run(args: &[&str]) -> (i32, String, String) {
    let o = Command::new(BIN).args(args).output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

#[test]
fn the_command_prints_the_registry() {
    let (code, out, err) = run(&["limits", "--format", "json"]);
    assert_eq!(code, 0, "{}", err);
    // (the rows worked out from the machine carry the value they have here, which the static registry cannot know: every other row is the registry's)
    let shown = text::json::parse(out.trim_end()).unwrap();
    let fixed = text::json::parse(&limits::json()).unwrap();
    let (text::json::Json::Obj(a), text::json::Json::Obj(b)) = (&shown, &fixed) else { panic!("objects") };
    let (text::json::Json::Arr(a), text::json::Json::Arr(b)) = (&a[0].1, &b[0].1) else { panic!("lists") };
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(b) {
        if !x.to_text().contains("\"kind\":\"auto\"") {
            assert_eq!(x, y);
        }
    }
    let (code, out, _) = run(&["limits", "table"]);
    assert_eq!(code, 0);
    assert_eq!(out, limits::docs_body());
    let (code, out, _) = run(&["limits"]);
    assert_eq!(code, 0);
    assert_eq!(out, limits::list_text());
    // every limit is listed with its name, its id and its value (`key.kept_slots` among them)
    assert!(out.contains("Record size (") && out.contains(") = 67,108,864 bytes (64 MiB)"), "{}", out);
    assert!(out.contains("(key.kept_slots) = 1,024 slots"), "{}", out);
    // a format that is not one is refused, and says so
    let (code, _, err) = run(&["limits", "--format", "xml"]);
    assert_ne!(code, 0);
    assert!(err.contains("--format is text or json"), "{}", err);
    // it is in the list of commands
    let (_, out, err) = run(&["--help"]);
    assert!(out.contains("limits") || err.contains("limits"), "{}{}", out, err);
}
