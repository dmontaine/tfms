// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The nesting limit of a BASIC run, at the boundary and one past it, with the number of the limits
//! registry (`limits::CALL_DEPTH`).  (A GOSUB of old code becomes a local subroutine, which the call depth
//! counts; the separate GOSUB depth is checked only as a default, by the registry's own test.)

mod common;
use basic_vm::*;
use common::*;

/// A chain of `n` nested CALLs below the main program.
fn call_chain(n: usize) -> Run {
    let sub = "subroutine deep(n, max)\nif n < max then call deep(n + 1, max)\nreturn\n";
    run_with(&format!("call deep(1, {})\nprint 'done'\n", n), cfg(), &[], &[("deep", sub)], None, None)
}

/// Source nested to the limit (256 levels: `basic_syntax::MAX_DEPTH`) is compiled and run, whatever kind of nesting it is; one past it
/// is refused at compile time with `basic.too_deep`, and far past it (100,000 levels) too, with no recursion past the limit in the
/// parser, the checker or the code generator.  (A thread with a large stack: a program at the limit needs more than a test thread
/// has in a debug build; the server's workers have 32 MiB.)
#[test]
fn nested_source_is_compiled_to_the_limit_and_refused_past_it() {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(|| {
            let limit = limits::BASIC_DEPTH;
            let parens = |n: usize| format!("x = {}1{}\nprint x + 1\nend\n", "(".repeat(n), ")".repeat(n));
            let calls = |n: usize| format!("x = {}1{}\nprint x + 1\nend\n", "abs(".repeat(n), ")".repeat(n));
            let minus = |n: usize| format!("x = {}1\nprint x + 1\nend\n", "- ".repeat(n));
            let ifs = |n: usize| format!("{}print 2\n{}end\n", "if 1 then\n".repeat(n), "end if\n".repeat(n));
            let sum = |n: usize| format!("x = 1{}\nprint x\nend\n", " + 1".repeat(n));
            let builders: [(&str, &dyn Fn(usize) -> String); 5] = [("brackets", &parens), ("calls", &calls), ("minus", &minus), ("blocks", &ifs), ("a chain", &sum)];
            for (what, build) in builders {
                let ok = basic_compile::compile("t.bas", &build(limit), &Default::default());
                assert!(ok.is_ok(), "{}: {} levels compile: {:?}", what, limit, ok.err().map(|d| d.iter().map(|x| x.code).collect::<Vec<_>>()));
                for n in [limit + 1, 100_000] {
                    let refused = basic_compile::compile("t.bas", &build(n), &Default::default());
                    let Err(ds) = refused else { panic!("{}: {} levels are refused", what, n) };
                    assert!(ds.iter().any(|d| d.code == "basic.too_deep"), "{} {}: {:?}", what, n, ds.iter().map(|x| x.code).collect::<Vec<_>>());
                }
            }
            // the run of the program at the limit gives the right answer
            let r = run_with(&parens(limit), cfg(), &[], &[], None, None);
            assert_eq!(r.out, "2\n", "{:?}", r.result.as_ref().err().map(|e| e.code.clone()));
        })
        .unwrap()
        .join()
        .expect("nested source");
}

/// Robust 2, T1: a MATCHES pattern of 1,000 elements runs, one of 1,001 stops the run with `value.pattern_too_long`.
#[test]
fn a_matches_pattern_of_a_thousand_and_one_elements_stops_the_run() {
    let run = |n: usize| {
        // (the function form: the operator `matches` is refused since names stage 3)
        let src = format!("v = '{}'\nprint matches(v, '{}')\n", "a".repeat(n), "1A".repeat(n));
        run_with(&src, cfg(), &[], &[], None, None)
    };
    let r = run(limits::MATCHES_ELEMENTS);
    assert_eq!(r.out, "1\n","{:?}", r.result.as_ref().err().map(|e| e.code.clone()));
    let r = run(limits::MATCHES_ELEMENTS + 1);
    assert_eq!(r.result.unwrap_err().code, "value.pattern_too_long");
}

#[test]
fn basic_depth_at_and_past_the_limit() {
    // The main program is one frame, so a chain of CALL_DEPTH - 1 nested calls is the deepest.
    let at = limits::CALL_DEPTH - 1;
    let r = call_chain(at);
    assert_eq!(r.out, "done\n", "{} nested CALLs run: {:?}", at, r.result.as_ref().err().map(|e| e.code.clone()));
    let r = call_chain(at + 1);
    assert_eq!(r.result.unwrap_err().code, "sys.limit.call_depth", "one more nested CALL is refused");
    // and the defaults are the registry's
    let d = Limits::default();
    assert_eq!((d.call_depth, d.gosub_depth), (limits::CALL_DEPTH, limits::GOSUB_DEPTH));
}
