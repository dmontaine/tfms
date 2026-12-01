// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Batch 2c in the reader: the doubled quote in a string, the backslash that is no longer a delimiter, and a bare
//! collection key that keeps its case.

use basic_syntax::*;

fn first_string(src: &str) -> String {
    let p = parse(src);
    assert!(p.errors.is_empty(), "{:?} in {:?}", p.errors, src);
    let StmtKind::Assign { value, .. } = &p.program.body[0].kind else { panic!("assignment") };
    match value {
        Expr::Str(s, _, _) => s.clone(),
        other => panic!("not a string: {:?}", other),
    }
}

#[test]
fn a_doubled_quote_is_one_quote_of_the_text() {
    assert_eq!(first_string("x = 'O''Brien'\n"), "O'Brien");
    assert_eq!(first_string("x = \"say \"\"hi\"\"\"\n"), "say \"hi\"");
    assert_eq!(first_string("x = ''''\n"), "'");
    // the empty string is still the empty string
    assert_eq!(first_string("x = ''\n"), "");
    assert_eq!(first_string("x = \"\"\n"), "");
}

#[test]
fn the_formatter_writes_a_text_with_both_quotes_by_doubling_the_single_one() {
    let p = parse("x = 'it''s \"q\"'\n");
    assert!(p.errors.is_empty());
    let text = format_program(&p.program);
    assert_eq!(text, "x = 'it''s \"q\"'\n");
    assert_eq!(parse(&text).program, p.program);
    // a text with one kind of quote uses the other
    let p = parse("x = 'O''Brien'\n");
    assert_eq!(format_program(&p.program), "x = \"O'Brien\"\n");
}

#[test]
fn a_bare_collection_key_keeps_its_case() {
    let p = parse("c = collection { userName: 1, 'Odd Key': 2, plain: 3 }\n");
    assert!(p.errors.is_empty(), "{:?}", p.errors);
    let StmtKind::Assign { value: Expr::CollLit(entries, _), .. } = &p.program.body[0].kind else { panic!("collection literal") };
    let keys: Vec<&str> = entries.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, vec!["userName", "Odd Key", "plain"]);
    // written back: a key with capitals is quoted, so reading it again gives the same key
    let text = format_program(&p.program);
    assert!(text.contains("'userName': 1"), "{}", text);
    assert_eq!(parse(&text).program, p.program);
}
