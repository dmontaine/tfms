// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! What a person sees in the terminal from `tfmd basic run`: the diagnostics in the one terminal form that
//! `tfmd basic check` uses, and, when a CALLed program does not compile, that program's own diagnostics.

use std::path::PathBuf;
use std::process::Command;

fn tfmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tfmd"))
}

fn dir(tag: &str) -> PathBuf {
    let d = PathBuf::from(format!("/tmp/tfmd-bfix-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn basic_run_refusing_a_program_shows_the_terminal_form_and_check_shows_the_same() {
    let d = dir("run");
    let prog = d.join("bad.bas");
    std::fs::write(&prog, "x = 1\nprint neverset\n").unwrap();
    let run = tfmd().args(["basic", "run"]).arg(&prog).output().unwrap();
    assert_eq!(run.status.code(), Some(1));
    let err = String::from_utf8_lossy(&run.stderr).into_owned();
    assert!(err.starts_with("error["), "{}", err);
    assert!(err.contains("--> ") && err.contains("bad.bas:2:") && err.contains("2 | print neverset") && err.contains('^'), "{}", err);
    assert!(!err.contains("    fix:") && !err.contains("bad.bas:2:7: error["), "the old one-line form is gone: {}", err);
    // `check` shows exactly the same text for the same finding
    let check = tfmd().args(["basic", "check"]).arg(&prog).output().unwrap();
    let out = String::from_utf8_lossy(&check.stdout).into_owned();
    assert!(out.contains(err.trim_end()), "run: {}\ncheck: {}", err, out);
    // --json keeps the data form of the check
    let j = tfmd().args(["basic", "check", "--format", "json"]).arg(&prog).output().unwrap();
    assert!(String::from_utf8_lossy(&j.stdout).contains("\"code\""));
    // an old query sentence in an execute literal is an error on its line, naming the new words; `convert` rewrites it
    let old = d.join("old_sentence.bas");
    std::fs::write(&old, "x = 1\nexecute 'list orders with status = \"A\"'\nprint x\n").unwrap();
    let c = tfmd().args(["basic", "check"]).arg(&old).output().unwrap();
    let out = String::from_utf8_lossy(&c.stdout).into_owned();
    assert_eq!(c.status.code(), Some(1), "{}", out);
    assert!(out.contains("B0142") && out.contains("old_sentence.bas:2:") && out.contains("WHERE"), "{}", out);
    let cv = tfmd().args(["basic", "convert", "--write"]).arg(&old).output().unwrap();
    assert_eq!(cv.status.code(), Some(0), "{}", String::from_utf8_lossy(&cv.stderr));
    assert!(std::fs::read_to_string(&old).unwrap().contains("WHERE status"), "converted");
    assert_eq!(tfmd().args(["basic", "check"]).arg(&old).output().unwrap().status.code(), Some(0));
    // EVERY retired word is named with its new form, and a doubled quote in a value does not hide the sentence
    let many = d.join("many_words.bas");
    std::fs::write(&many, "execute 'sort orders with name = \"O''Brien\" by.dsnd qty'\nexecute \"list orders with name = 'O''Brien' sample 3\"\nend\n").unwrap();
    let c = tfmd().args(["basic", "check"]).arg(&many).output().unwrap();
    let out = String::from_utf8_lossy(&c.stdout).into_owned();
    for want in ["WITH is retired: write WHERE", "SORT is retired: write LIST", "BY.DSND is retired: write BY key DESC", "SAMPLE is retired: write LIMIT", "many_words.bas:1:", "many_words.bas:2:"] {
        assert!(out.contains(want), "{}: {}", want, out);
    }
    // a sentence built up from parts is never touched, and is reported with its line: left as it was
    let built = d.join("built_up.bas");
    std::fs::write(&built, "v = 'A'\nexecute 'list orders with status = ' : v\nprint v\n").unwrap();
    let cv = tfmd().args(["basic", "convert"]).arg(&built).output().unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&cv.stdout), String::from_utf8_lossy(&cv.stderr));
    assert!(said.contains("left as it was") && said.contains("built from parts") && said.contains("2"), "{}", said);
    assert!(std::fs::read_to_string(&built).unwrap().contains("with status"), "the sentence is left as it was");
    // the global flags are accepted by every BASIC tool, wherever they stand after the verb
    for verb in ["check", "lint", "fmt", "convert"] {
        let g = tfmd().args(["basic", verb, "--data-dir", "/nonexistent", "--key-file", "/nonexistent/key"]).arg(&prog).output().unwrap();
        assert_ne!(g.status.code(), Some(2), "basic {} refused the global flags: {}", verb, String::from_utf8_lossy(&g.stderr));
        let g = tfmd().args(["basic", verb]).arg(&prog).args(["--data-dir", "/nonexistent"]).output().unwrap();
        assert_ne!(g.status.code(), Some(2), "basic {} refused --data-dir after the path: {}", verb, String::from_utf8_lossy(&g.stderr));
    }
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn basic_run_names_a_called_program_that_does_not_compile_and_shows_its_errors() {
    let d = dir("callee");
    std::fs::write(d.join("callee.bas"), "subroutine callee(x)\n   print neverset\n   return\nend\n").unwrap();
    let main = d.join("main.bas");
    std::fs::write(&main, "call callee(1)\n").unwrap();
    let o = tfmd().args(["basic", "run"]).arg(&main).output().unwrap();
    assert_eq!(o.status.code(), Some(1));
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(err.contains("CALLEE") && err.contains("does not compile") && err.contains("callee.bas"), "{}", err);
    assert!(err.contains("error[") && err.contains("print neverset"), "the callee's own diagnostics: {}", err);
    let _ = std::fs::remove_dir_all(&d);
}

/// An Invalid value (the parse of bad text) written through `open` to a CHECKED field raises `record.invalid`, which a
/// program catches; nothing is stored.
#[test]
fn an_invalid_value_written_to_a_checked_field_is_caught_as_record_invalid_and_nothing_is_stored() {
    let d = dir("checked");
    let key = d.join("k");
    std::fs::write(&key, format!("{}\n", "ab".repeat(32))).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let run = |args: &[&str]| {
        let o = tfmd().args(args).arg("--data-dir").arg(d.join("data")).arg("--key-file").arg(&key).output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    };
    assert_eq!(run(&["db", "create", "main"]).0, 0);
    assert_eq!(run(&["catalog", "define", "ORDERS", "--db", "main"]).0, 0);
    assert_eq!(run(&["catalog", "field", "ORDERS", "ODATE", "--pos", "1", "--type", "date", "--db", "main"]).0, 0);
    assert_eq!(run(&["catalog", "field", "ORDERS", "AMOUNT", "--pos", "2", "--type", "number(2)", "--db", "main"]).0, 0);
    // (the word is needed: `catalog checked ORDERS AMOUNT` alone is a usage error, exit 2, and the field stays unchecked)
    assert_eq!(run(&["catalog", "checked", "ORDERS", "AMOUNT", "--db", "main"]).0, 2);
    let c = run(&["catalog", "checked", "ORDERS", "AMOUNT", "on", "--db", "main"]);
    assert_eq!(c.0, 0, "{}", c.2);
    assert!(c.1.contains("\"checked\":true"), "{}", c.1);
    let prog = d.join("p.bas");
    std::fs::write(&prog, "r = '2026-01-01':fm:parse('twelve', 'number(2)')\ntry\n   write r to ORDERS, 'O2'\ncatch 'record.invalid' as err\n   print 'refused'\nend try\nif has(ORDERS, 'O2') then print 'stored' else print 'absent'\n").unwrap();
    let r = run(&["basic", "run", prog.to_str().unwrap(), "--db", "main"]);
    assert_eq!(r.0, 0, "{}", r.2);
    assert!(r.1.starts_with("refused\nabsent\n"), "{}", r.1);
    assert!(r.1.contains("0 written") || r.2.contains("0 written"), "{} {}", r.1, r.2);
    // uncaught, the same write ends the run with the code
    std::fs::write(&prog, "r = '2026-01-01':fm:parse('twelve', 'number(2)')\nwrite r to ORDERS, 'O3'\n").unwrap();
    let r = run(&["basic", "run", prog.to_str().unwrap(), "--db", "main"]);
    assert_eq!(r.0, 1, "{} {}", r.1, r.2);
    assert!(r.2.contains("record.invalid") && r.2.contains("AMOUNT"), "{}", r.2);
    // `off` says so: then the same value is stored as written
    assert_eq!(run(&["catalog", "checked", "ORDERS", "AMOUNT", "off", "--db", "main"]).0, 0);
    let r = run(&["basic", "run", prog.to_str().unwrap(), "--db", "main"]);
    assert_eq!(r.0, 0, "{} {}", r.1, r.2);
    let _ = std::fs::remove_dir_all(&d);
}
