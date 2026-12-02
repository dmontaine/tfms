// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! The owner's own BASIC (`ours/`) must check, lint, format and compile exactly as it did before the first
//! batch of language enhancements.  `samples/ours-baseline.txt` was captured from the tree BEFORE that batch
//! (one line per file: diagnostics, lint findings, formatter output and generated code, each as a count and a
//! hash); this test recomputes the lines and compares.  Set `OURS_BASELINE_WRITE=rewrite-the-baseline` to rewrite
//! the file (only ever done when a change of meaning is intended and approved).  Rewritten on 23 Nov 2026 for batch 2a
//! (the old forms are errors now: every program that used one has more findings); the acceptance of that batch is
//! measured on a converted copy of `ours/` (see the batch's record), never by changing `ours/`.  Rewritten again for names stage 3: the
//! bare `matches` (B0233, 59 places) and the numbered select lists (B0236, 97 places) of the owner's programs are findings now, so 46
//! programs have more of them (the converter writes `matches(x, pattern)`; the numbered lists are the converter's work in stage 7).
//! Rewritten again for W0 (2 Dec 2026, no terminal applications): every use of a terminal statement, function, `@` name or screen
//! position is the error B0276 (70 programs have more findings), and the retired lint codes B2010 / B2019 are no longer counted.
use basic_check::Project;
use basic_compile::{compile, CompileOptions};
use std::path::PathBuf;

fn ours() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ours")
}

fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn diag_lines(ds: &[basic_check::Diagnostic]) -> String {
    let mut v: Vec<String> = ds.iter().map(|d| format!("{}:{}:{}:{}:{}", d.code, d.line, d.col, d.severity.text(), d.message)).collect();
    v.sort();
    v.join("\n")
}

fn baseline_lines() -> Vec<String> {
    let dir = ours().join("basic");
    let mut files = basic_check::collect_files(&dir, false);
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let Some(src) = basic_check::read_source(&f) else { continue };
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let mut o = CompileOptions::default();
        o.check.project = Project::new(Some(ours().join("syscom")));
        o.check.path = Some(f.clone());
        let check = diag_lines(&basic_check::check_source(&name, &src, &o.check));
        let lint = diag_lines(&basic_check::lint_source(&name, &src, &o.check));
        let fmt = match basic_check::format_source(&name, &src) {
            Ok(t) => format!("ok:{:016x}", fnv(&t)),
            Err(ds) => format!("err:{}:{:016x}", ds.len(), fnv(&diag_lines(&ds))),
        };
        // an import runs the fixer first, as ours.rs does
        let fixed = basic_check::fix_source(&name, &src, &o.check).text;
        let comp = match compile(&name, &fixed, &o) {
            Ok(c) => {
                let p = &c.program;
                let code = format!("{:?}|{:?}|{:?}|{}|{:?}|{:?}", p.code, p.consts, p.lines, p.nvars, p.var_names, p.mat_names);
                format!("ok:{:016x}:{}", fnv(&code), p.code.len())
            }
            Err(ds) => format!("err:{}:{:016x}", ds.len(), fnv(&diag_lines(&ds))),
        };
        out.push(format!(
            "{} | check {}:{:016x} | lint {}:{:016x} | fmt {} | compile {}",
            name,
            check.lines().count(),
            fnv(&check),
            lint.lines().count(),
            fnv(&lint),
            fmt,
            comp
        ));
    }
    out
}

/// `OURS_BASELINE_CODES=1`: print how many findings of each code the check makes over the programs (the codes only, never a line of a
/// program), so a change of the language can say which codes moved the baseline.
fn print_code_counts() {
    let dir = ours().join("basic");
    let mut files = basic_check::collect_files(&dir, false);
    files.sort();
    let mut counts: std::collections::BTreeMap<&'static str, (usize, usize)> = std::collections::BTreeMap::new();
    for f in files {
        let Some(src) = basic_check::read_source(&f) else { continue };
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let mut o = CompileOptions::default();
        o.check.project = Project::new(Some(ours().join("syscom")));
        o.check.path = Some(f.clone());
        let mut seen = std::collections::BTreeSet::new();
        for d in basic_check::check_source(&name, &src, &o.check) {
            let e = counts.entry(d.code).or_default();
            e.0 += 1;
            if seen.insert(d.code) {
                e.1 += 1;
            }
        }
    }
    for (code, (n, progs)) in counts {
        println!("OURS_CODES {} findings {} programs {}", code, n, progs);
    }
}

#[test]
fn ours_checks_lints_formats_and_compiles_as_before_the_enhancements() {
    let dir = ours().join("basic");
    if !dir.is_dir() {
        return;
    }
    if std::env::var("OURS_BASELINE_CODES").is_ok() {
        print_code_counts();
    }
    let now = baseline_lines();
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/samples/ours-baseline.txt");
    if std::env::var("OURS_BASELINE_WRITE").is_ok_and(|v| v == "rewrite-the-baseline") {
        std::fs::write(&golden, now.join("\n") + "\n").unwrap();
        return;
    }
    let want = std::fs::read_to_string(&golden).expect("tests/samples/ours-baseline.txt");
    let want: Vec<&str> = want.lines().collect();
    assert_eq!(want.len(), now.len(), "the number of programs in ours/ changed");
    let mut bad = Vec::new();
    for (w, n) in want.iter().zip(now.iter()) {
        if w != n {
            bad.push(format!("was: {}\nnow: {}", w, n));
        }
    }
    assert!(bad.is_empty(), "{} program(s) of ours/ changed meaning:\n{}", bad.len(), bad.join("\n"));
}
