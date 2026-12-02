// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Convert-safety (names table CS1-CS5): an `else` that starts a line belongs only to a block `if`; B0275; the formatter's
//! blocks.  Each test says what the MultiValue meaning is.

use basic_syntax::*;

fn codes(src: &str) -> Vec<&'static str> {
    parse(src).errors.iter().map(|e| e.code).collect()
}

/// parse -> format -> parse gives the same tree, and formatting twice gives the same text.
fn fmt_fixed(src: &str) -> String {
    let p = parse(src);
    assert!(p.errors.is_empty(), "errors {:?} in:\n{}", p.errors, src);
    let text = format_program(&p.program);
    let q = parse(&text);
    assert!(q.errors.is_empty(), "formatted text has errors {:?}:\n{}\n-- from --\n{}", q.errors, text, src);
    assert_eq!(p.program, q.program, "tree changed by formatting:\n{}\n-- from --\n{}", text, src);
    assert_eq!(text, format_program(&q.program), "format is not idempotent for:\n{}", src);
    text
}

fn late(src: &str) -> Vec<&'static str> {
    parse(src).late_errors.iter().map(|e| e.code).collect()
}

// CS1 (revised, 3b): with no open block `if` THEN part around it, a line-leading `else` continues the one-line statement above it (the
// MultiValue meaning), with the warning B0275.
#[test]
fn cs1_a_line_leading_else_at_the_top_level_continues_the_one_line_if() {
    let p = parse("if c then crt 1\nelse crt 2\n");
    assert!(p.errors.is_empty(), "{:?}", p.errors);
    assert_eq!(late("if c then crt 1\nelse crt 2\n"), vec!["B0275"]);
    let StmtKind::Generic { clauses, .. } = &p.program.body[0].kind else { panic!("not a statement") };
    assert_eq!(clauses.len(), 2);
    // inside a loop (no open block `if` around it) the same
    let q = parse("for i = 1 to 2\n   if c then crt 1\n   else crt 2\nnext i\n");
    assert!(q.errors.is_empty(), "{:?}", q.errors);
    assert_eq!(q.late_errors.iter().map(|e| e.code).collect::<Vec<_>>(), vec!["B0275"]);
}

#[test]
fn cs1_the_old_end_else_pair_gives_no_warning() {
    assert!(late("read r from f, k then\n   crt 1\nend\nelse\n   crt 2\nend\n").iter().all(|c| *c != "B0275"));
}

// CS3: a one-line `if ... else ...` on ONE line is unchanged.
#[test]
fn cs3_one_line_if_else_on_one_line_is_unchanged() {
    assert!(codes("if c then crt 1 else crt 2\n").is_empty());
    assert!(codes("if c else crt 2\n").is_empty());
}

// CS4 follows CS1: the other statements that take an ELSE continue with it at the top level.
#[test]
fn cs4_write_delete_execute_select_read_take_a_line_leading_else_at_the_top_level() {
    for stmt in [
        "write r to f, k",
        "delete f, k",
        "execute 'LIST X'",
        "selectv x to y",
        "selectindex 'a' from f to y",
        "read r from f, k",
        "readnext id from 1",
        "locate x in y setting p",
        "open 'f' to f",
    ] {
        let src = format!("{}\nelse crt 2\n", stmt);
        assert!(codes(&src).is_empty(), "the else after `{}` was not taken: {:?}", stmt, codes(&src));
        assert_eq!(late(&src), vec!["B0275"], "{}", stmt);
    }
}

// CS2 (revised): the old reading of the same text inside an open block `if` continues the one-line `if` (MultiValue), no error.
#[test]
fn cs2_an_old_program_reads_the_else_after_a_one_line_if_as_the_inner_ifs() {
    let src = "if mode then\n   if mode > 1 then crt 'big'\n   else crt 'mid'\nend else\n   crt 'off'\nend\n";
    let p = parse_old(src);
    assert!(p.errors.is_empty(), "{:?}", p.errors);
    let StmtKind::Generic { clauses, .. } = &p.program.body[0].kind else { panic!("not a statement") };
    assert_eq!(clauses.len(), 2, "the outer if has its THEN and its `end else`");
    let StmtKind::Generic { clauses: inner, .. } = &clauses[0].body[0].kind else { panic!("not a statement") };
    assert_eq!(inner.len(), 2, "the inner one-line if took the else");
    // the formatter's text of it reads the same in WebMV
    let text = format_program(&p.program);
    let q = parse(&text);
    assert!(q.errors.is_empty(), "{:?}\n{}", q.errors, text);
    assert_eq!(text, format_program(&q.program));
}

// A block `if` still takes its `else` on its own line (`else` closes the THEN block).
#[test]
fn a_block_if_takes_a_line_leading_else() {
    let src = "if c then\n   crt 1\nelse\n   crt 2\nend if\n";
    assert!(codes(src).is_empty());
    let p = parse(src);
    let StmtKind::Generic { clauses, .. } = &p.program.body[0].kind else { panic!("not a statement") };
    assert_eq!(clauses.len(), 2);
}

// The old `end` / `else` pair is still read (the converter rewrites it): the `end` closes the THEN block, the `else` is the statement's.
#[test]
fn the_old_end_then_else_on_the_next_line_is_still_the_statements_own() {
    let p = parse("read r from f, k then\n   crt 1\nend\nelse\n   crt 2\nend\n");
    assert!(!p.errors.iter().any(|e| e.code == "B0007"), "{:?}", p.errors);
    let StmtKind::Generic { clauses, .. } = &p.program.body[0].kind else { panic!("not a statement") };
    assert_eq!(clauses.len(), 2);
}

// CS2: the `else` right after a one-line `if` inside a block `if`'s THEN is an error naming both readings and the fix.
#[test]
fn cs2_an_else_after_a_one_line_if_in_a_then_block_is_b0275() {
    // MultiValue reads this `else` as the outer if's; the plain reading (a one-line if ends with its line) is the same, the
    // hand-written new-language text bound it to the inner if - so it is refused, never guessed.
    let p = parse("if mode then\n   if mode > 1 then crt 'big'\nelse\n   crt 'off'\nend if\ncrt 'after'\n");
    assert_eq!(p.errors.len(), 1, "{:?}", p.errors);
    let e = &p.errors[0];
    assert_eq!(e.code, "B0275");
    assert!(e.message.contains("block") && e.message.contains("end if"), "{}", e.message);
    assert!(e.message.contains("line 2") && e.message.contains("line 1"), "names the inner and the outer if: {}", e.message);
    assert_eq!(e.span.line, 3);
}

#[test]
fn cs2_the_inner_if_written_as_a_block_is_fine() {
    let src = "if mode then\n   if mode > 1 then\n      crt 'big'\n   end if\nelse\n   crt 'off'\nend if\ncrt 'after'\n";
    assert!(codes(src).is_empty());
    let p = parse(src);
    let StmtKind::Generic { clauses, .. } = &p.program.body[0].kind else { panic!("not a statement") };
    assert_eq!(clauses.len(), 2, "the else is the outer if's");
}

// CS5: the formatter never joins a THEN block onto one line when that would hand the `else` to the statement before it.
#[test]
fn cs5_fmt_keeps_a_write_before_else_as_a_block() {
    // MultiValue: the `else` is the outer if's, whatever the statement before it
    let text = fmt_fixed("if c then\n   write r to f, k\nelse\n   crt 'x'\nend if\n");
    assert_eq!(text, "if c then\n   write r to f, k\nelse\n   crt 'x'\nend if\n");
}

#[test]
fn cs5_fmt_keeps_an_inner_one_statement_if_as_a_block_before_else() {
    let text = fmt_fixed("if a then\n   if b then\n      crt 1\n   end if\nelse\n   crt 2\nend if\n");
    assert_eq!(text, "if a then\n   if b then\n      crt 1\n   end if\nelse\n   crt 2\nend if\n");
}

#[test]
fn cs5_fmt_still_joins_plain_statements() {
    let text = fmt_fixed("if c then\n   crt 1\nelse\n   crt 2\nend if\n");
    assert_eq!(text, "if c then crt 1 else crt 2\n");
}

#[test]
fn cs5_fmt_of_the_old_read_write_else_is_a_fixed_point() {
    // the analyst's side finding: `read ... then write ... end else release ...` became one line whose `else` belonged to the write
    let first = format_program(&parse("read r from f, k then\n   write r to f, k\nend else\n   release f, k\nend\n").program);
    let q = parse(&first);
    assert!(!q.errors.iter().any(|e| e.code == "B0007"), "{:?}\n{}", q.errors, first);
    assert_eq!(first, format_program(&q.program));
    assert!(first.lines().count() > 1, "not joined onto one line:\n{}", first);
}
