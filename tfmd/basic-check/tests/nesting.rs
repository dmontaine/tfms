// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Nesting (robust 1, R3): source nested to the limit (256 levels) is read; one level past it is refused with the diagnostic
//! `basic.too_deep` naming the line and the limit; 100,000 levels are refused the same way and the process survives - through the
//! checker, the linter, the formatter and the command line (`check` and `fmt --check` exit 1).  The depth is counted on the way
//! down, so no recursion past the limit is ever made.

use basic_check::*;
use basic_syntax::MAX_DEPTH;

/// Runs `f` on a thread with a large stack: a program nested to the limit needs more room than a test thread has in a debug build
/// (the command line has the main thread's 8 MiB and the server's workers 32 MiB).
fn big<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new().stack_size(64 << 20).spawn(f).unwrap().join().expect("the thread overflowed or panicked")
}

fn parens(n: usize) -> String {
    format!("x = {}1{}\nprint x\nend\n", "(".repeat(n), ")".repeat(n))
}
fn calls(n: usize) -> String {
    format!("x = {}1{}\nprint x\nend\n", "abs(".repeat(n), ")".repeat(n))
}
fn minuses(n: usize) -> String {
    format!("x = {}1\nprint x\nend\n", "-".repeat(n))
}
fn nots(n: usize) -> String {
    format!("x = {}1\nprint x\nend\n", "not ".repeat(n))
}
fn ifs(n: usize) -> String {
    // (each block is closed by `end if`: a bare `end` is refused in every program since names s2c, and the test is about depth)
    format!("{}x = 1\n{}print x\nend\n", "if 1 then\n".repeat(n), "end if\n".repeat(n))
}
fn inline_ifs(n: usize) -> String {
    format!("{}x = 1\nprint x\nend\n", "if 1 then ".repeat(n))
}
fn fors(n: usize) -> String {
    let open: String = (0..n).map(|k| format!("for i{} = 1 to 2\n", k)).collect();
    let close: String = (0..n).rev().map(|k| format!("next i{}\n", k)).collect();
    format!("{}x = 1\n{}print x\nend\n", open, close)
}
fn tries(n: usize) -> String {
    format!("{}x = 1\n{}print x\nend\n", "try\n".repeat(n), "catch\nend try\n".repeat(n))
}
fn sums(n: usize) -> String {
    format!("x = 1{}\nprint x\nend\n", " + 1".repeat(n))
}
fn joins(n: usize) -> String {
    format!("x = 'a'{}\nprint x\nend\n", " : 'a'".repeat(n))
}
fn if_expressions(n: usize) -> String {
    format!("x = {}2\nprint x\nend\n", "if 1 then 1 else ".repeat(n))
}
fn lists(n: usize) -> String {
    format!("x = {}1{}\nprint x\nend\n", "[".repeat(n), "]".repeat(n))
}
fn interpolations(n: usize) -> String {
    // $'{ $"{ ... }" }': the three quote characters take turns, so this nests as far as the lexer lets it
    let q = ['\'', '"', '\\'];
    let mut s = String::from("1");
    for k in 0..n.min(3) {
        let d = q[k % 3];
        s = format!("$ {d}{{{inner}}}{d}", d = d, inner = s).replace("$ ", "$");
    }
    format!("x = {}\nprint x\nend\n", s)
}

type Build = fn(usize) -> String;

/// Every construct of the language that recurses, by name.
const KINDS: &[(&str, Build)] = &[
    ("brackets", parens),
    ("call arguments", calls),
    ("unary minus", minuses),
    ("NOT", nots),
    ("IF blocks", ifs),
    ("inline IF", inline_ifs),
    ("FOR blocks", fors),
    ("TRY blocks", tries),
    ("operator chain +", sums),
    ("operator chain :", joins),
    ("IF expressions", if_expressions),
    ("list literals", lists),
];

fn too_deep(ds: &[Diagnostic]) -> Option<&Diagnostic> {
    ds.iter().find(|d| d.code == "basic.too_deep")
}

#[test]
fn basic_nesting_at_and_past_the_limit() {
    assert_eq!(MAX_DEPTH, 256);
    assert_eq!(MAX_DEPTH, limits::BASIC_DEPTH);
    big(|| {
        for (what, build) in KINDS {
            // exactly at the limit: read (and formatted)
            let at = build(MAX_DEPTH);
            let ds = check_source("t.bas", &at, &Options::default());
            assert!(too_deep(&ds).is_none(), "{}: {} levels are read: {:?}", what, MAX_DEPTH, ds.iter().map(|d| d.code).collect::<Vec<_>>());
            assert!(too_deep(&lint_source("t.bas", &at, &Options::default())).is_none(), "{} (lint)", what);
            assert!(basic_syntax::parse(&at).errors.is_empty(), "{}: parses clean at the limit", what);
            // one past it: refused, naming the line and the limit, as an error
            let past = build(MAX_DEPTH + 1);
            let ds = check_source("t.bas", &past, &Options::default());
            let d = too_deep(&ds).unwrap_or_else(|| panic!("{}: {} levels are refused: {:?}", what, MAX_DEPTH + 1, ds.iter().map(|d| d.code).collect::<Vec<_>>()));
            assert_eq!(d.severity, basic_syntax::codes::Severity::Error, "{}", what);
            assert!(d.message.contains("256") && d.message.contains(&format!("line {}", d.line)), "{}: {}", what, d.message);
            assert!(too_deep(&lint_source("t.bas", &past, &Options::default())).is_some(), "{} (lint)", what);
            let f = format_source("t.bas", &past).expect_err("the formatter refuses it too");
            assert!(too_deep(&f).is_some(), "{} (fmt)", what);
            assert!(format_source("t.bas", &at).is_ok(), "{}: the formatter writes {} levels", what, MAX_DEPTH);
            // far past it: refused the same way, and we are still here
            let far = build(100_000);
            let ds = check_source("t.bas", &far, &Options::default());
            assert!(too_deep(&ds).is_some(), "{}: 100,000 levels are refused", what);
            assert!(too_deep(&format_source("t.bas", &far).expect_err("refused")).is_some(), "{} (fmt)", what);
            assert!(too_deep(&lint_source("t.bas", &far, &Options::default())).is_some(), "{} (lint)", what);
        }
    });
}

#[test]
fn the_refusal_is_one_error_not_a_flood() {
    big(|| {
        let ds = check_source("t.bas", &parens(100_000), &Options::default());
        let errors: Vec<_> = ds.iter().filter(|d| d.severity == basic_syntax::codes::Severity::Error).collect();
        assert_eq!(errors.len(), 1, "{:?}", errors.iter().map(|d| (d.code, &d.message)).collect::<Vec<_>>());
        assert_eq!(errors[0].code, "basic.too_deep");
    });
}

#[test]
fn nesting_that_is_not_deep_is_untouched() {
    // many statements side by side, long argument lists and many small blocks one after the other are not nested
    big(|| {
        let mut src = String::new();
        for k in 0..2000 {
            src.push_str(&format!("if {} then\n x{} = ({} + 1)\nend\n", k, k % 7, k));
        }
        src.push_str("print x1\nend\n");
        assert!(too_deep(&check_source("t.bas", &src, &Options::default())).is_none());
        let args = (0..5000).map(|k| k.to_string()).collect::<Vec<_>>().join(", ");
        let src = format!("crt {}\nend\n", args);
        assert!(too_deep(&check_source("t.bas", &src, &Options::default())).is_none());
        // blocks and brackets add: 128 blocks around 128 brackets are 256 levels
        let src = format!("{}x = {}1{}\n{}print x\nend\n", "if 1 then\n".repeat(128), "(".repeat(128), ")".repeat(128), "end\n".repeat(128));
        assert!(too_deep(&check_source("t.bas", &src, &Options::default())).is_none(), "256 levels in all");
        let src = format!("{}x = {}1{}\n{}print x\nend\n", "if 1 then\n".repeat(128), "(".repeat(129), ")".repeat(129), "end\n".repeat(128));
        assert!(too_deep(&check_source("t.bas", &src, &Options::default())).is_some(), "257 levels in all");
    });
}

#[test]
fn the_interpolated_string_nests_no_deeper_than_its_quotes_allow() {
    big(|| {
        for n in [1, 2, 3] {
            let ds = check_source("t.bas", &interpolations(n), &Options::default());
            assert!(too_deep(&ds).is_none(), "{} levels of interpolation: {:?}", n, ds.iter().map(|d| d.code).collect::<Vec<_>>());
        }
    });
}

#[test]
fn the_command_line_exits_1_and_survives() {
    let dir = std::env::temp_dir().join(format!("tfmd-nesting-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("deep.bas");
    // the command line works on the main thread's stack: the same room as the test above, on a big one here
    let (p2, d2) = (path.clone(), dir.clone());
    big(move || {
        for (what, build) in KINDS {
            for n in [MAX_DEPTH + 1, 100_000] {
                std::fs::write(&p2, build(n)).unwrap();
                let a = vec!["check".to_string(), p2.to_string_lossy().to_string()];
                assert_eq!(cli::run("tfmd basic", &a), 1, "{}: check at {} levels", what, n);
                let a = vec!["fmt".to_string(), "--check".to_string(), p2.to_string_lossy().to_string()];
                assert_eq!(cli::run("tfmd basic", &a), 1, "{}: fmt --check at {} levels", what, n);
            }
            // at the limit the formatter has nothing to refuse for this reason: an unformatted file is 1 for its own reason, a
            // formatted one is 0
            let at = build(MAX_DEPTH);
            std::fs::write(&p2, &at).unwrap();
            let formatted = format_source("t.bas", &at).expect("formats at the limit");
            std::fs::write(&p2, &formatted).unwrap();
            let a = vec!["fmt".to_string(), "--check".to_string(), p2.to_string_lossy().to_string()];
            assert_eq!(cli::run("tfmd basic", &a), 0, "{}: a formatted file at the limit is clean", what);
        }
        let _ = std::fs::remove_dir_all(&d2);
    });
}
