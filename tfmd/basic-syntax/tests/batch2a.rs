// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Batch 2a in the reader: BETWEEN and IN, the one comment spelling, and the old spellings it records.

use basic_syntax::*;

fn round_trip(src: &str) -> String {
    let p = parse(src);
    assert!(p.errors.is_empty(), "{:?} in {:?}", p.errors, src);
    let text = format_program(&p.program);
    let q = parse(&text);
    assert!(q.errors.is_empty(), "{:?} in formatted {:?}", q.errors, text);
    assert_eq!(p.program, q.program, "tree changed by formatting: {}", text);
    text
}

#[test]
fn between_and_in_read_and_write_back() {
    assert_eq!(round_trip("if x between 1 and 5 then print 1\n"), "if x between 1 and 5 then print 1\n");
    assert_eq!(round_trip("if x not between a and b + 1 then print 1\n"), "if x not between a and b + 1 then print 1\n");
    assert_eq!(round_trip("if s in ('WA', 'OR') then print 1\n"), "if s in ('WA', 'OR') then print 1\n");
    assert_eq!(round_trip("if s not in lst then print 1\n"), "if s not in lst then print 1\n");
    assert_eq!(round_trip("ok = x between 1 and 5 and y in (1, 2)\n"), "ok = x between 1 and 5 and y in (1, 2)\n");
}

#[test]
fn in_stays_a_statement_word_in_for_each_and_locate() {
    round_trip("for each v in lst\n   print v\nnext v\n");
    let p = parse("locate x in lst setting p then print p else null\n");
    assert!(p.errors.is_empty());
    let StmtKind::Generic { items, .. } = &p.program.body[0].kind else { panic!("locate") };
    assert!(items.iter().any(|i| matches!(i, Item::Kw(k) if k == "in")));
}

#[test]
fn double_slash_comments_trailing_and_the_old_forms_are_recorded() {
    let p = parse("x = 1 // a note\n* a line\nrem another\ny = 2 ;* old\n! older\n");
    assert!(p.errors.is_empty());
    let marks: Vec<&str> = p.removed.iter().map(|r| r.code).collect();
    assert_eq!(marks, vec!["B0184", "B0184"], "only the old forms are recorded: {:?}", p.removed);
    assert_eq!(p.removed[0].edits[0].replacement, "//");
    assert_eq!(p.removed[1].edits[0].replacement, "*");
}

#[test]
fn old_operator_spellings_are_recorded_with_their_rewrite() {
    let p = parse("if a eq b or c # d then x = a & b ! c cat d\n");
    assert!(p.errors.is_empty());
    let reps: Vec<(&str, String)> = p.removed.iter().map(|r| (r.code, r.edits[0].replacement.trim().to_string())).collect();
    assert_eq!(reps, vec![("B0177", "=".into()), ("B0177", "<>".into()), ("B0178", "and".into()), ("B0178", "or".into()), ("B0180", ":".into())]);
}

#[test]
fn go_to_is_goto() {
    let p = parse("go to done\ndone:\n");
    assert!(p.errors.is_empty());
    assert!(matches!(&p.program.body[0].kind, StmtKind::Generic { verb, .. } if verb == "goto"));
}

#[test]
fn common_double_slash_is_still_the_unnamed_block() {
    let p = parse("common // a, b session\n");
    assert!(p.errors.is_empty());
    assert!(matches!(&p.program.body[0].kind, StmtKind::Common { name: None, vars, .. } if vars.len() == 2));
}
