// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! E2b in BASIC: FMT and FOLD measure display columns; LOCATE with `AU` / `DU` orders by the
//! collation (SORTKEY) while `AL` / `DL` stay code point order and `AR` numeric.
mod common;
use common::*;

#[test]
fn fmt_pads_and_cuts_by_display_columns() {
    // a CJK character is two columns: 日本語 is 6 wide
    assert_eq!(out("print fmt('日本語', '10L'):'|'\nprint fmt('日本語', '10R'):'|'\nprint fmt('日本語', 'C#10'):'|'\n"), "日本語    |\n    日本語|\n  日本語  |\n");
    // a combining mark takes no column: e + U+0301 is one column
    assert_eq!(out("x = 'cafe':char(769)\nprint len(x):' ':fmt(x, '6R'):'|'\n"), "5 \u{20}\u{20}cafe\u{301}|\n");
    // cutting: the cut never splits a character and the result is still padded to the width
    assert_eq!(out("print fmt('日本語', '5L'):'|'\nprint fmt('日本語', '5R'):'|'\nprint fmt('日本語', '2L'):'|'\nprint fmt('日本語', '1L'):'|'\n"), "日本 |\n 本語|\n日|\n |\n");
    // a grapheme (letter plus marks) is kept whole
    assert_eq!(out("x = 'ab':char(769):'c'\nprint fmt(x, '2L'):'|'\n"), "ab\u{301}|\n");
    // ASCII is unchanged
    assert_eq!(out("print fmt('ab', 'R#5'):'|'\nprint fmt('abcdef', '4L'):'|'\n"), "   ab|\nabcd|\n");
}

#[test]
fn fold_breaks_by_display_columns_and_glen_counts_graphemes() {
    assert_eq!(out("f = fold('日本語日本語', 6)\nprint dcount(f, @fm):' ':f<1>:' ':f<2>\n"), "2 日本語 日本語\n");
    assert_eq!(out("f = fold('one two three', 7)\nprint dcount(f, @fm):' ':f<1>:'|':f<2>:'|':f<3>\n"), "2 one two|three|\n");
    assert_eq!(out("print glen('cafe':char(769)):' ':len('cafe':char(769))\n"), "4 5\n");
}

#[test]
fn locate_au_follows_the_collation_al_the_code_points_ar_the_numbers() {
    let list = "a = 'apple':@fm:'eclair':@fm:'zebra'\n";
    // the collation puts éclair after eclair and before zebra; code points put it after zebra
    let au = format!("{}locate 'éclair' in a by 'AU' setting p then print 'found ':p else print 'missing ':p\n", list);
    assert_eq!(out(&au), "missing 3\n");
    let al = format!("{}locate 'éclair' in a by 'AL' setting p then print 'found ':p else print 'missing ':p\n", list);
    assert_eq!(out(&al), "missing 4\n");
    let hit = format!("{}locate 'eclair' in a by 'AU' setting p then print 'found ':p else print 'missing ':p\n", list);
    assert_eq!(out(&hit), "found 2\n");
    // descending: the same order reversed
    let d = "a = 'zebra':@fm:'éclair':@fm:'apple'\nlocate 'eclair' in a by 'DU' setting p then print 'found ':p else print 'missing ':p\n";
    assert_eq!(out(d), "missing 3\n");
    // numbers keep their value order
    let ar = "a = '2':@fm:'10':@fm:'100'\nlocate '5' in a by 'AR' setting p then print 'found ':p else print 'missing ':p\n";
    assert_eq!(out(ar), "missing 2\n");
}
