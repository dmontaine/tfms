// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Dynamic arrays: the tables of strings-describe sections 1, 2, 3, 5 and 4.5 with the old
//! marks translated (`^` field, `]` value, `\` subvalue, `{T}` text, `{I}` item).

use text::darray::*;
use text::{marks as m, Value};

const S: &str = r"a^b1]b2\b3^c";

fn base() -> String {
    m(S)
}

#[test]
fn s1_extract_table() {
    let s = base();
    let cases: &[(i64, i64, i64, &str)] = &[
        (1, 0, 0, "a"),
        (2, 0, 0, r"b1]b2\b3"),
        (2, 2, 0, r"b2\b3"),
        (2, 2, 2, "b3"),
        (2, 0, 1, r"b1]b2\b3"),
        (2, 1, 0, "b1"),
        (1, 1, 0, "a"),
        (1, 1, 1, "a"),
        (1, 2, 0, ""),
        (2, 3, 0, ""),
        (2, 2, 3, ""),
        (4, 0, 0, ""),
        (0, 0, 0, ""),
        (-1, 0, 0, ""),
        (0, 1, 0, ""),
        (2, -1, 0, ""),
        (2, 2, -1, ""),
        (2, -1, 1, ""),
    ];
    for &(f, v, sv, want) in cases {
        assert_eq!(extract(&s, f, v, sv), m(want), "<{f},{v},{sv}>");
    }
}

#[test]
fn s1_extract_trailing_mark_and_marks_as_data() {
    assert_eq!(extract(&m("a^"), 2, 0, 0), "");
    assert_eq!(extract(&m("a^"), 1, 0, 0), "a");
    assert_eq!(extract(&m("a{T}b{I}c^d"), 1, 0, 0), m("a{T}b{I}c"));
}

#[test]
fn s2_1_replace_table() {
    let s = base();
    let cases: &[(i64, i64, i64, &str, &str)] = &[
        (2, 0, 0, "X", "a^X^c"),
        (2, 2, 0, "X", r"a^b1]X^c"),
        (2, 2, 2, "X", r"a^b1]b2\X^c"),
        (5, 0, 0, "X", r"a^b1]b2\b3^c^^X"),
        (2, 5, 0, "X", r"a^b1]b2\b3]]]X^c"),
        (2, 2, 5, "X", r"a^b1]b2\b3\\\X^c"),
        (-1, 0, 0, "X", r"a^b1]b2\b3^c^X"),
        (-1, -1, 0, "X", r"a^b1]b2\b3^c^X"),
        (-1, 0, 2, "X", r"a^b1]b2\b3^c^X"),
        (-1, 2, 0, "X", r"a^b1]b2\b3^c^]X"),
        (2, -1, 0, "X", r"a^b1]b2\b3]X^c"),
        (2, -1, -1, "X", r"a^b1]b2\b3]X^c"),
        (2, 2, -1, "X", r"a^b1]b2\b3\X^c"),
        (3, -1, 0, "X", r"a^b1]b2\b3^c]X"),
        (4, -1, 0, "X", r"a^b1]b2\b3^c^X"),
        (3, 1, -1, "X", r"a^b1]b2\b3^c\X"),
        (3, -1, 2, "X", r"a^b1]b2\b3^c]\X"),
        (0, 0, 0, "X", r"X^b1]b2\b3^c"),
        (1, 0, 2, "X", r"X^b1]b2\b3^c"),
        (1, 1, 0, "X", r"X^b1]b2\b3^c"),
        (0, 2, 0, "X", r"a]X^b1]b2\b3^c"),
        (1, 2, 0, "X", r"a]X^b1]b2\b3^c"),
        (2, 0, -1, "X", "a^X^c"),
        (2, 0, 0, "", "a^^c"),
    ];
    for &(f, v, sv, new, want) in cases {
        assert_eq!(replace(&s, f, v, sv, new).unwrap(), m(want), "<{f},{v},{sv}> = {new:?}");
    }
}

#[test]
fn s2_1_replace_marks_in_new_become_structure() {
    let s = base();
    assert_eq!(replace(&s, 2, 2, 0, &m("P^Q")).unwrap(), m(r"a^b1]P^Q^c"));
}

#[test]
fn s2_1_replace_start_matrix() {
    // columns: <-1>, <2>, <1,-1>, <1,1,-1>, <2,2>, <1,2,-1>
    let cols: [(i64, i64, i64); 6] = [(-1, 0, 0), (2, 0, 0), (1, -1, 0), (1, 1, -1), (2, 2, 0), (1, 2, -1)];
    let rows: &[(&str, [&str; 6])] = &[
        ("", ["X", "^X", "X", "X", "^]X", "]X"]),
        ("a", ["a^X", "a^X", "a]X", r"a\X", "a^]X", "a]X"]),
        ("a^", ["a^^X", "a^X", "a]X^", r"a\X^", "a^]X", "a]X^"]),
        ("a]", ["a]^X", "a]^X", "a]]X", r"a\X]", "a]^]X", "a]X"]),
        ("^", ["^^X", "^X", "X^", "X^", "^]X", "]X^"]),
        (r"a\", [r"a\^X", r"a\^X", r"a\]X", r"a\\X", r"a\^]X", r"a\]X"]),
    ];
    for (start, wants) in rows {
        for (k, &(f, v, sv)) in cols.iter().enumerate() {
            assert_eq!(
                replace(&m(start), f, v, sv, "X").unwrap(),
                m(wants[k]),
                "start {start:?} col {k}"
            );
        }
    }
}

#[test]
fn s2_1_append_on_empty_adds_no_mark() {
    assert_eq!(append("", "X").unwrap(), "X");
    let s = append("", "").unwrap();
    assert_eq!(append(&s, "Y").unwrap(), "Y");
    assert_eq!(append("a", "").unwrap(), m("a^"));
}

#[test]
fn s2_1_replace_too_large_is_an_error() {
    assert!(replace("a", 2_000_000_000, 0, 0, "x").is_err());
}

#[test]
fn s2_2_insert_table() {
    let s = base();
    let cases: &[(i64, i64, i64, &str, &str)] = &[
        (2, 0, 0, "X", r"a^X^b1]b2\b3^c"),
        (2, 2, 0, "X", r"a^b1]X]b2\b3^c"),
        (2, 2, 2, "X", r"a^b1]b2\X\b3^c"),
        (2, 2, 1, "X", r"a^b1]X\b2\b3^c"),
        (0, 0, 0, "X", r"X^a^b1]b2\b3^c"),
        (2, 0, 2, "X", r"a^X^b1]b2\b3^c"),
        (1, 1, 0, "X", r"X]a^b1]b2\b3^c"),
        (1, 1, 1, "X", r"X\a^b1]b2\b3^c"),
        (1, 2, 0, "X", r"a]X^b1]b2\b3^c"),
        (2, 3, 0, "X", r"a^b1]b2\b3]X^c"),
        (2, -1, 0, "X", r"a^b1]b2\b3]X^c"),
        (2, 1, 2, "X", r"a^b1\X]b2\b3^c"),
        (5, 0, 0, "X", r"a^b1]b2\b3^c^^X"),
        (-1, 2, 0, "X", r"a^b1]b2\b3^c^]X"),
        (2, 0, 0, "", r"a^^b1]b2\b3^c"),
        (2, 2, 0, "", r"a^b1]]b2\b3^c"),
    ];
    for &(f, v, sv, new, want) in cases {
        assert_eq!(insert(&s, f, v, sv, new).unwrap(), m(want), "ins {new:?} <{f},{v},{sv}>");
    }
    assert_eq!(insert(&s, 2, 2, 0, &m("P^Q")).unwrap(), m(r"a^b1]P^Q]b2\b3^c"));
}

#[test]
fn s2_2_insert_start_matrix() {
    // columns: <1>, <2>, <-1>, <1,1>, <1,2>, <1,-1>, <2,1>
    let cols: [(i64, i64, i64); 7] = [(1, 0, 0), (2, 0, 0), (-1, 0, 0), (1, 1, 0), (1, 2, 0), (1, -1, 0), (2, 1, 0)];
    let rows: &[(&str, [&str; 7])] = &[
        ("", ["X", "^X", "X", "X", "]X", "X", "^X"]),
        ("a", ["X^a", "a^X", "a^X", "X]a", "a]X", "a]X", "a^X"]),
        ("a^", ["X^a^", "a^X", "a^^X", "X]a^", "a]X^", "a]X^", "a^X"]),
        ("a]", ["X^a]", "a]^X", "a]^X", "X]a]", "a]X", "a]]X", "a]^X"]),
        ("^b", ["X^^b", "^X^b", "^b^X", "X^b", "]X^b", "X^b", "^X]b"]),
    ];
    for (start, wants) in rows {
        for (k, &(f, v, sv)) in cols.iter().enumerate() {
            assert_eq!(insert(&m(start), f, v, sv, "X").unwrap(), m(wants[k]), "start {start:?} col {k}");
        }
    }
}

#[test]
fn s2_3_delete_table() {
    let s = base();
    let cases: &[(i64, i64, i64, &str)] = &[
        (1, 0, 0, r"b1]b2\b3^c"),
        (0, 0, 0, r"b1]b2\b3^c"),
        (1, 0, 2, r"b1]b2\b3^c"),
        (2, 0, 0, "a^c"),
        (3, 0, 0, r"a^b1]b2\b3"),
        (2, 1, 0, r"a^b2\b3^c"),
        (2, 2, 0, r"a^b1^c"),
        (2, 2, 1, r"a^b1]b3^c"),
        (2, 2, 2, r"a^b1]b2^c"),
        (2, 1, 1, r"a^]b2\b3^c"),
        (1, 1, 0, r"^b1]b2\b3^c"),
        (1, 1, 1, r"^b1]b2\b3^c"),
        (4, 0, 0, S),
        (2, 3, 0, S),
        (2, 2, 3, S),
        (-1, 0, 0, S),
        (2, -1, 0, S),
    ];
    for &(f, v, sv, want) in cases {
        assert_eq!(delete(&s, f, v, sv), m(want), "del <{f},{v},{sv}>");
    }
}

#[test]
fn s2_3_delete_start_matrix() {
    let cols: [(i64, i64, i64); 5] = [(1, 0, 0), (2, 0, 0), (1, 1, 0), (1, 2, 0), (1, 3, 0)];
    let rows: &[(&str, [&str; 5])] = &[
        ("", ["", "", "", "", ""]),
        ("a", ["", "a", "", "a", "a"]),
        ("a^", ["", "a", "^", "a^", "a^"]),
        ("a]", ["", "a]", "", "a", "a]"]),
        ("^b", ["b", "", "^b", "^b", "^b"]),
        ("^", ["", "", "^", "^", "^"]),
        ("a]]b", ["", "a]]b", "]b", "a]b", "a]"]),
    ];
    for (start, wants) in rows {
        for (k, &(f, v, sv)) in cols.iter().enumerate() {
            assert_eq!(delete(&m(start), f, v, sv), m(wants[k]), "start {start:?} col {k}");
        }
    }
}

#[test]
fn s3_dcount_count() {
    assert_eq!(dcount("", "x"), 0);
    assert_eq!(dcount(&m("a^"), &m("^")), 2);
    assert_eq!(dcount(&m("]"), &m("]")), 2);
    assert_eq!(dcount("a::b", "::"), 2);
    assert_eq!(dcount("a,xb", ",x"), 2);
    assert_eq!(count("aaaa", "aa"), 2);
    assert_eq!(count("abc", ""), 3);
    assert_eq!(dcount("abc", ""), 3);
    assert_eq!(count("", ""), 0);
    assert_eq!(dcount(&m("a]b^c"), &m("]")), 2);
    assert_eq!(dcount("12324", "2"), 3);
}

#[test]
fn s3_dcount_counts_characters_not_bytes() {
    assert_eq!(count("é", ""), 1);
    assert_eq!(dcount("héé", ""), 3);
    assert_eq!(dcount("aéb€c", "é"), 2);
}

#[test]
fn s5_remove_walk() {
    let s = m("a^b]c\\d{T}e{I}f^^g");
    let mut r = Remover::new(&s);
    let mut got = Vec::new();
    for _ in 0..9 {
        let (t, c) = r.remove();
        got.push((t.to_string(), c));
    }
    let want = [("a", 2), ("b", 3), ("c", 4), ("d", 5), ("e", 1), ("f", 2), ("", 2), ("g", 0), ("", 0)];
    for (g, w) in got.iter().zip(want.iter()) {
        assert_eq!((g.0.as_str(), g.1), *w);
    }
}

#[test]
fn s5_remove_trailing_mark_and_empty() {
    let s = m("a^");
    let mut r = Remover::new(&s);
    assert_eq!(r.remove(), ("a", 2));
    assert_eq!(r.remove(), ("", 0));
    assert_eq!(r.remove(), ("", 0));
    let mut e = Remover::new("");
    assert_eq!(e.remove(), ("", 0));
}

#[test]
fn s5_rmvd_treats_text_and_item_as_data() {
    let s = m("a{T}b^c");
    let mut r = Remover::new(&s);
    assert_eq!(r.rmvd(), (m("a{T}b").as_str(), 2));
    assert_eq!(r.rmvd(), ("c", 0));
}

#[test]
fn s5_revremove_walk() {
    let s = m("a^b]c");
    let mut r = Remover::new(&s);
    r.setrem(5);
    assert_eq!(r.revremove(), ("c", 3));
    assert_eq!(r.revremove(), ("b", 2));
    assert_eq!(r.revremove(), ("a", 0));
}

#[test]
fn s5_getrem_setrem_count_characters() {
    let s = m("aaa^bbb");
    let mut r = Remover::new(&s);
    assert_eq!(r.getrem(), 0);
    r.remove();
    assert_eq!(r.getrem(), 4);
    let u = m("éé^€€");
    let mut r = Remover::new(&u);
    r.remove();
    assert_eq!(r.getrem(), 3);
    assert_eq!(r.remove(), ("€€", 0));
    r.setrem(1);
    assert_eq!(r.remove(), ("é", 2));
}

#[test]
fn s4_5_find_and_findstr() {
    let s = m("p^q]r");
    assert_eq!(find(&s, "r", 1), Some((2, 2, 1)));
    assert_eq!(find(&s, "p", 1), Some((1, 1, 1)));
    assert_eq!(find(&s, "z", 1), None);
    assert_eq!(findstr(&m("pp^qq]rr"), "q", 1), Some((2, 1, 1)));
    assert_eq!(find(&m("a^a^a"), "a", 3), Some((3, 1, 1)));
    assert_eq!(find(&m("a^a^a"), "a", 4), None);
}

#[test]
fn s1_binary_values_are_not_text() {
    let v = Value::Binary(vec![0xFF, 0x1D, 0x00]);
    assert!(v.as_text().is_err());
    assert!(v.is_binary());
    assert_eq!(v.to_base64(), "/x0A");
    assert!(Value::text_from_bytes(vec![b'a', 0xC3]).is_err());
    assert_eq!(Value::text_from_bytes("é".as_bytes().to_vec()).unwrap().as_text().unwrap(), "é");
}
