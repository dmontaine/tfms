// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Fix-ups of batch 2a: the terminal form of a diagnostic wherever the source is no longer at hand, `a // b` read as
//! a division, and the two-word `GO SUB`.

use basic_check::convert::convert_source;
use basic_check::*;

const HEAD: &str = "a = 8\nb = 2\ns = 'abc'\nx = 1\n";

fn convert(src: &str) -> convert::FileResult {
    convert_source("t.bas", src, &Options::default(), None)
}

fn codes(src: &str) -> Vec<&'static str> {
    check_source("t.bas", src, &Options::default()).iter().map(|d| d.code).collect()
}

#[test]
fn a_diagnostic_found_by_the_checker_carries_its_source_line_for_the_terminal_form() {
    let src = "print neverset\n";
    let ds = check_source("t.bas", src, &Options::default());
    let d = ds.iter().find(|d| d.severity == basic_syntax::codes::Severity::Error).expect("an error");
    // the source is no longer needed to show it, and the form is the same as when it is given
    assert_eq!(d.terminal(), d.render(src));
    let t = d.terminal();
    assert!(t.starts_with("error[") && t.contains("--> t.bas:1:") && t.contains("1 | print neverset") && t.contains('^'), "{}", t);
    // never the old one-line form
    assert!(!t.contains("t.bas:1:7: error["), "{}", t);
}

#[test]
fn a_double_slash_warns_only_before_a_number_or_a_bracket() {
    for tail in ["2", "(b+1)"] {
        let src = format!("{}y = a // {}\nprint y\n", HEAD, tail);
        assert!(codes(&src).contains(&"B0192"), "`a // {}` must warn: {:?}", tail, codes(&src));
    }
    // ordinary comments, names included, stay quiet
    for quiet in ["y = a // total\n", "y = a // the count\n", "x = 1 // total\n", "// the total\n", "return // done\n"] {
        let src = format!("{}{}", HEAD, quiet);
        assert!(!codes(&src).contains(&"B0192"), "{:?} is a comment: {:?}", quiet, codes(&src));
    }
}

#[test]
fn the_converter_never_rewrites_a_double_slash_it_reports_the_flagged_line() {
    for old in ["y = a // 2\n", "y = a // (b+1)\n", "y = a // total\n", "y = x + a // b\n"] {
        let src = format!("{}{}print y\n", HEAD, old);
        let r = convert(&src);
        assert!(r.text.contains(old.trim_end()) && !r.text.contains("idiv"), "{:?} must stay as it is:\n{}", old, r.text);
        let flagged = !old.contains("total") && !old.contains("+ a // b");
        assert_eq!(r.reports.iter().any(|x| x.code == "B0192"), flagged, "{:?}: {:?}", old, r.reports);
    }
    // a second run changes nothing
    let src = format!("{}y = a // 2\nprint y\n", HEAD);
    let once = convert(&src);
    assert_eq!(convert(&once.text).text, once.text);
}

#[test]
fn the_two_word_go_sub_is_rewritten_as_one_call() {
    for kw in ["go sub", "GO SUB", "go  sub", "go\tsub", "gosub"] {
        let src = format!("x = 1\n{} twice(x)\nprint x\nend\nlocal subroutine twice(n)\n   n = n * 2\n   return\nend\n", kw);
        let r = convert(&src);
        assert!(r.text.contains("\ncall twice(x)\n"), "{:?} became:\n{}", kw, r.text);
        assert!(r.reports.is_empty(), "{:?}: {:?}", kw, r.reports);
        assert!(!check_source("t.bas", &r.text, &Options::default()).iter().any(|d| d.severity == basic_syntax::codes::Severity::Error), "{}", r.text);
    }
}

#[test]
fn a_labelled_block_entered_by_go_sub_becomes_a_local_subroutine() {
    // (the block was called `show`, a built-in word: it is now renamed on the way - `a_block_named_like_a_builtin_word_is_renamed_not_refused`
    // in convert_blocks.rs - so this test names it with a word that is no built-in)
    let r = convert("go sub shout\nstop\nshout:\n   print 3\n   return\nend\n");
    // (it was left as `local subroutine show` only because the built-in name made the last rewrite refused; now it is written the one way)
    assert!(r.text.contains("call shout") && r.text.contains("subroutine shout") && r.text.contains("end subroutine"), "{}", r.text);
    assert!(!r.text.to_lowercase().contains("go sub"), "{}", r.text);
}
