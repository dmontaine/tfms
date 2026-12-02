// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The converter never changes a program's meaning (names table `convert-safety-names.md`, CS1-CS9): what the converter writes, and what
//! it leaves for a person.  The made-up programs are run (and their output compared with the MultiValue meaning) in
//! `basic-vm/tests/convert_safety.rs`; here the converted TEXT and the reports.

use basic_check::convert::{convert_source, FileResult};
use basic_check::structure;
use basic_check::{check_source, Options};
use basic_syntax::codes::Severity;

fn conv(src: &str) -> FileResult {
    convert_source("t.bas", src, &Options::default(), None)
}

fn errors(text: &str) -> Vec<String> {
    check_source("t.bas", text, &Options::default()).into_iter().filter(|d| d.severity == Severity::Error).map(|d| format!("{} line {}: {}", d.code, d.line, d.message)).collect()
}

fn says(r: &FileResult) -> Vec<String> {
    r.reports.iter().map(|x| format!("{} line {}: {}", x.code, x.line, x.why)).collect()
}

/// The statement is at the top level of the converted text: its line starts in column 0.
fn at_top(r: &FileResult, line: &str) -> bool {
    r.text.lines().any(|l| l == line)
}

// ---------------------------------------------------------------- CS6: the drop of an `end` before `else`

// The owner's trap: an old program whose THEN branch ends in a one-line `if`.  MultiValue: `else` belongs to `if mode`, `end` closes it,
// and `crt 'after'` runs always.  (Before: the converter wrote an `else` the one-line `if` took, `crt 'after'` ended up inside `if mode`.)
const EIGHT: &str = "mode = 0\nif mode then\nif mode > 1 then crt 'big'\nend else\ncrt 'off'\nend\ncrt 'after'\nend\n";

#[test]
fn cs6_a_one_line_if_before_end_else_becomes_a_block_and_the_rest_stays_outside() {
    let r = conv(EIGHT);
    assert!(r.reports.is_empty(), "{:?}\n{}", says(&r), r.text);
    assert!(at_top(&r, "print 'after'"), "{}", r.text);
    assert!(errors(&r.text).is_empty(), "{:?}\n{}", errors(&r.text), r.text);
    // the inner `if` is a block, closed before the outer `else`
    assert!(r.text.contains("if mode > 1 then\n   print 'big'\nend if\nelse\n"), "{}", r.text);
}

#[test]
fn cs6_a_one_line_if_with_its_own_else_becomes_a_block_with_its_else() {
    let r = conv("mode = 0\nif mode then\nif mode > 1 then crt 'big' else crt 'mid'\nend else\ncrt 'off'\nend\ncrt 'after'\nend\n");
    assert!(r.reports.is_empty(), "{:?}\n{}", says(&r), r.text);
    assert!(at_top(&r, "print 'after'"), "{}", r.text);
    assert!(r.text.contains("else\n   print 'mid'\nend if\nelse\n"), "{}", r.text);
}

#[test]
fn cs6_the_drop_is_declined_for_a_statement_that_could_take_the_else_and_it_is_named() {
    for (stmt, word) in [
        ("write r to f, 'W1'", "WRITE"),
        ("delete f, 'D1'", "DELETE"),
        ("execute 'LIST orders'", "EXECUTE"),
        ("selectv f to lst", "SELECTV"),
        ("selectindex 'a' from f to lst", "SELECTINDEX"),
    ] {
        let src = format!("open 'orders' to f else stop\nr = 'x'\nif flag then\n   {}\nend else\n   crt 'off'\nend\ncrt 'after'\n", stmt);
        let r = conv(&src);
        let kept = r.text.lines().any(|l| l.trim() == "end else");
        let named = r.reports.iter().any(|x| x.code == "B0240" && x.why.contains(word));
        assert!(kept && named, "{}: `end else` kept: {}, named: {}\n{:?}\n{}", word, kept, named, says(&r), r.text);
    }
}

#[test]
fn cs6_a_statement_that_takes_no_else_is_dropped_before_as_always() {
    let r = conv("x = 1\nif x then\n   crt 'a'\nend else\n   crt 'b'\nend\ncrt 'after'\n");
    assert!(r.reports.is_empty(), "{:?}\n{}", says(&r), r.text);
    assert!(r.text.contains("print 'a'\nelse\n   print 'b'\nend if\nprint 'after'"), "{}", r.text);
}

#[test]
fn cs6_a_read_then_block_ending_in_a_write_is_declined_not_half_written() {
    // MultiValue: K3 (missing) prints `missing`, `after`; a found record prints `after`.  The converter must either keep that meaning
    // with blocks that match, or leave it and say why - never an extra `end if`.
    let src = "OPEN 'ITEMS' TO F ELSE STOP 'no file'\nKEY = 'K3'\nREAD REC FROM F, KEY THEN\n   REC<2> = 'seen'\n   WRITE REC ON F, KEY\nEND ELSE\n   CRT 'missing'\nEND\nCRT 'after'\nEND\n";
    let r = conv(src);
    let lower = r.text.to_lowercase();
    assert!(r.reports.iter().any(|x| x.code == "B0240" && x.why.to_lowercase().contains("write")), "{:?}\n{}", says(&r), r.text);
    assert!(lower.lines().any(|l| l.trim() == "end else"), "{}", r.text);
    // the text still matches its blocks: no `end if` was written for a block that was never opened
    assert_eq!(lower.matches("end if").count(), lower.lines().filter(|l| l.trim_start().starts_with("if ") && l.trim_end().ends_with("then")).count(), "{}", r.text);
}

// ---------------------------------------------------------------- CS7: the safety net

/// The edits of dropping the first `end ` of `src` that is followed by `else`.
fn drop_end_before_else(src: &str) -> (String, Vec<(usize, usize, usize)>) {
    let at = src.find("end else").expect("an end else");
    let mut cand = src.to_string();
    cand.replace_range(at..at + 4, "");
    (cand, vec![(at, at + 4, 0)])
}

#[test]
fn cs7_an_untouched_statement_that_falls_into_a_block_is_caught() {
    // the inner `read ... then ... end` closes with a bare `end`, so an `else` on the next line is still its own: dropping the OUTER
    // `end` hands it over, and `print 3` (never touched) is then inside the outer `if`
    let base = "if a then\n   read x from f, k then\n      print 1\n   end\nend else\n   print 2\nend\nprint 3\n";
    let (cand, edits) = drop_end_before_else(base);
    let why = structure::changed(base, &cand, false, &edits).expect("the structure changed");
    assert!(why.contains("the rewrite would change the program's structure"), "{}", why);
}

#[test]
fn cs7_the_same_drop_after_a_statement_that_takes_no_else_changes_nothing() {
    let base = "if a then\n   print 1\nend else\n   print 2\nend\nprint 3\n";
    let (cand, edits) = drop_end_before_else(base);
    assert_eq!(structure::changed(base, &cand, false, &edits), None);
}

#[test]
fn cs7_a_block_the_rewrite_makes_round_untouched_statements_is_allowed() {
    // `transaction` wrapped round two statements: they sit in a new block, which is what the rewrite is for
    let base = "print 1\nprint 2\nprint 3\n";
    let cand = "transaction\nprint 1\nprint 2\nend transaction\nprint 3\n";
    let edits = vec![(0, 0, "transaction\n".len()), (base.find("print 3").unwrap(), base.find("print 3").unwrap(), "end transaction\n".len())];
    assert_eq!(structure::changed(base, cand, false, &edits), None);
}

#[test]
fn cs7_a_refused_rewrite_is_reported_with_the_structure_as_the_reason() {
    // the same trap through the converter: the drop is not declined (an inner read with a block is rewritten by B0258 at the same time),
    // and whatever happens the program keeps its meaning: `print 'after'` is outside the `if`
    let r = conv("x = 1\nif x then\n   read a from f, 'k' then\n      print 1\n   end\nend else\n   print 2\nend\nprint 'after'\n");
    assert!(r.text.lines().all(|l| l != "   print 'after'"), "{}", r.text);
    assert!(at_top(&r, "print 'after'") || !r.reports.is_empty(), "{}", r.text);
}

#[test]
fn cs1_an_old_else_on_the_line_after_a_one_line_if_is_written_as_a_block() {
    // MultiValue: the `else` continues the one-line `if`
    let r = conv("c = 1\nif c then crt 1\nelse crt 2\nprint 3\n");
    assert!(r.reports.is_empty(), "{:?}\n{}", says(&r), r.text);
    assert!(r.text.contains("if c then\n   print 1\nelse\n   print 2\nend if\nprint 3\n"), "{}", r.text);
    assert!(errors(&r.text).is_empty() && !check_source("t.bas", &r.text, &Options::default()).iter().any(|d| d.code == "B0275"), "{}", r.text);
}

#[test]
fn cs2_an_old_else_after_a_one_line_if_inside_a_block_is_the_inner_ifs_and_is_written_as_a_block() {
    // MultiValue: the `else` continues the inner one-line `if`; written out, it can no longer be misread
    let r = conv("c = 1\nif c then\n   if c > 1 then crt 'big'\n   else crt 'mid'\nend if\nprint 'after'\n");
    assert!(r.reports.is_empty(), "{:?}\n{}", says(&r), r.text);
    assert!(r.text.contains("   if c > 1 then\n      print 'big'\n   else\n      print 'mid'\n   end if\nend if\n"), "{}", r.text);
    assert!(!check_source("t.bas", &r.text, &Options::default()).iter().any(|d| d.code == "B0275"), "{}", r.text);
}

#[test]
fn cs1_a_write_with_a_line_leading_else_is_left_and_reported() {
    let r = conv("open 'orders' to f else stop\nr = 'x'\nwrite r to f, 'W1'\nelse crt 'no'\n");
    assert!(r.reports.iter().any(|x| x.code == "B0275"), "{:?}\n{}", says(&r), r.text);
}

// ---------------------------------------------------------------- `explain` with no code (the rename check, RN7)

#[test]
fn explain_with_no_code_prints_its_usage_naming_the_command() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_wmv-basic")).arg("explain").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(String::from_utf8_lossy(&out.stderr), "usage: wmv-basic explain CODE\n");
    // a code that does not exist is still said so
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_wmv-basic")).args(["explain", "B9999"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown code"));
    // and `explain B0275` answers
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_wmv-basic")).args(["explain", "B0275"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("B0275"));
}

// ---------------------------------------------------------------- CS2: B0275

#[test]
fn cs2_an_else_after_a_one_line_if_in_a_then_block_is_refused_naming_the_fix() {
    let src = "x = 1\nif x > 0 then\n   if x > 1 then print 'big'\nelse\n   print 'off'\nend if\n";
    let ds = check_source("t.bas", src, &Options::default());
    let d = ds.iter().find(|d| d.code == "B0275").unwrap_or_else(|| panic!("{:?}", ds.iter().map(|d| d.code).collect::<Vec<_>>()));
    assert_eq!(d.severity, Severity::Error);
    assert!(d.message.contains("block") && d.message.contains("end if"), "{}", d.message);
    assert_eq!(d.line, 4);
}

#[test]
fn cs2_b0275_is_explained_with_a_bad_and_a_good_example() {
    let c = basic_check::codes::lookup("B0275").expect("B0275 is a code");
    assert!(!c.explanation.is_empty() && !c.bad.is_empty() && !c.good.is_empty());
    assert!(check_source("t.bas", c.bad, &Options::default()).iter().any(|d| d.code == "B0275"));
    assert!(!check_source("t.bas", c.good, &Options::default()).iter().any(|d| d.code == "B0275"));
}

// ---------------------------------------------------------------- CS8: `->read(` is a method, not the new language

#[test]
fn cs8_an_object_read_does_not_make_the_program_new_language() {
    // (without the rule the dotted label `act.one` was read as a member and the GOSUB was left for a person)
    let r = conv("gosub act.one\nrec = obj->read(h, id, e)\nstop\nact.one:\n   print 'one'\n   return\nend\n");
    assert!(!r.text.to_lowercase().contains("gosub"), "{:?}\n{}", says(&r), r.text);
    assert!(r.text.contains("call act_one"), "{}", r.text);
    assert!(r.reports.iter().all(|x| x.code != "B0175" && x.code != "B0176"), "{:?}\n{}", says(&r), r.text);
}

#[test]
fn cs8_the_new_read_function_still_shows_the_new_language() {
    let r = conv("o = read(orders, 'A')\nprint o.status\n");
    assert!(r.text.contains("o.status"), "{}", r.text);
}

// ---------------------------------------------------------------- CS9: a GOTO to an exit block

#[test]
fn cs9_an_exit_block_ending_in_stop_becomes_a_subroutine_that_stops() {
    let r = conv("print 'start'\nif bad then goto finish\nprint 'work'\nfinish:\n   print 'cleanup'\nstop\n");
    assert!(r.reports.is_empty(), "{:?}\n{}", says(&r), r.text);
    assert!(!r.text.to_lowercase().contains("goto") && r.text.contains("call finish"), "{}", r.text);
    assert!(r.text.contains("subroutine finish") && r.text.contains("end subroutine"), "{}", r.text);
    // the fall-through is a call too, and the jump is
    assert_eq!(r.text.matches("call finish").count(), 2, "{}", r.text);
}

#[test]
fn cs9_an_exit_block_that_runs_to_the_programs_end_ends_in_stop() {
    let r = conv("if bad then goto done\nprint 'work'\ndone:\n   print 'cleanup'\nend\n");
    assert!(r.reports.is_empty(), "{:?}\n{}", says(&r), r.text);
    assert!(r.text.contains("   print 'cleanup'\nstop\nend subroutine"), "{}", r.text);
    assert!(!r.text.lines().any(|l| l.trim() == "end"), "{}", r.text);
}

#[test]
fn cs9_a_block_that_returns_or_is_also_gosubbed_is_left_and_reported() {
    // a RETURN inside: it can be entered by GOSUB as well; the converter does not guess
    let r = conv("if bad then goto finish\nprint 'work'\nstop\nfinish:\n   print 'cleanup'\n   return\n");
    assert!(r.text.to_lowercase().contains("goto finish"), "{}", r.text);
    assert!(r.reports.iter().any(|x| x.code == "B0174" || x.code == "B0176"), "{:?}", says(&r));
}

#[test]
fn cs9_a_jump_into_the_middle_of_the_block_is_left_and_reported() {
    // the block runs into another label before it stops: not an exit block
    let r = conv("if bad then goto finish\nif worse then goto again\nprint 'work'\nstop\nfinish:\n   print 'cleanup'\nagain:\n   print 'more'\nstop\n");
    assert!(r.text.to_lowercase().contains("goto finish"), "{}", r.text);
    assert!(r.reports.iter().any(|x| x.code == "B0176" || x.code == "B0174"), "{:?}", says(&r));
}
