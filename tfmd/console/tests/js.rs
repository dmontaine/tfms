// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The console's JavaScript unit tests (`tests/js/*_test.js`) run by Deno, the development-only tool
//! at the project's third-party directory: offline (`--no-remote`), no prompts, reading files only.
//! When Deno is not there the tests are skipped with a message (nothing is ever fetched).  The pages
//! import `./rules.js`, which the console serves from `src/rules.js`; an import map says so here.

use std::path::PathBuf;
use std::process::Command;

const DENO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../thirdparty/extracted/deno/deno");

#[test]
fn the_javascript_unit_tests_pass_under_deno() {
    let deno = PathBuf::from(DENO);
    if !deno.exists() {
        eprintln!("SKIPPED: no Deno at {} - the console's JavaScript unit tests were not run", DENO);
        return;
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).canonicalize().unwrap();
    let map = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("console-import-map.json");
    let from = format!("file://{}/assets/rules.js", root.display());
    let to = format!("file://{}/src/rules.js", root.display());
    std::fs::write(&map, format!("{{\"imports\":{{\"{}\":\"{}\"}}}}", from, to)).unwrap();
    let out = Command::new(&deno)
        .current_dir(root.join("tests/js"))
        .env("NO_COLOR", "1")
        .env("DENO_DIR", PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("deno-cache"))
        .arg("test")
        .arg("--no-remote")
        .arg("--no-prompt")
        .arg("--no-check")
        .arg(format!("--allow-read={}", root.display()))
        .arg(format!("--import-map={}", map.display()))
        .arg(".")
        .output()
        .expect("deno runs");
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    eprintln!("{}", text.lines().filter(|l| l.contains("ok |") || l.contains("FAILED") || l.contains("passed")).collect::<Vec<_>>().join("\n"));
    assert!(out.status.success(), "the JavaScript tests failed:\n{}", text);
}
