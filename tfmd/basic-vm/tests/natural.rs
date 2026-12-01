// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! Natural numeric order in BASIC (names table `natural-sort-names.md`, row 9): the order words 'natural' and 'natural.desc' of
//! `sort` and `insert.sorted`, and `for each ... by KEY natural [desc]`.  The default orders are unchanged.
mod common;
use common::*;

#[test]
fn sort_takes_natural_and_natural_desc() {
    let src = "print sort(['file10', 'file2', 'file1', 'file100', 'file20'], 'natural')\nprint sort(['file10', 'file2', 'file1', 'file100', 'file20'], 'natural.desc')\n";
    assert_eq!(
        out(src),
        "[\"file1\",\"file2\",\"file10\",\"file20\",\"file100\"]\n[\"file100\",\"file20\",\"file10\",\"file2\",\"file1\"]\n"
    );
    // the row-5 lists, shuffled
    assert_eq!(out("print sort(['v1.10', 'v2.0', 'v1.2', 'v1.9'], 'natural')\n"), "[\"v1.2\",\"v1.9\",\"v1.10\",\"v2.0\"]\n");
    assert_eq!(out("print sort(['x8', 'x007', 'x7', 'x07'], 'natural')\n"), "[\"x7\",\"x07\",\"x007\",\"x8\"]\n");
    assert_eq!(out("print sort(['Room 11', 'Room 10b', 'Room 9', 'Room 10a', 'Room 10'], 'natural')\n"), "[\"Room 9\",\"Room 10\",\"Room 10a\",\"Room 10b\",\"Room 11\"]\n");
    // a dynamic array stays one
    assert_eq!(out("d = 'file10' : @fm : 'file2'\nprint replace(sort(d, 'natural'), @fm, ',')\n"), "file2,file10\n");
}

#[test]
fn the_default_sort_is_unchanged() {
    // the collation: file10 before file2
    assert_eq!(out("print sort(['file2', 'file10', 'file1'])\n"), "[\"file1\",\"file10\",\"file2\"]\n");
    assert_eq!(out("print sort(['file2', 'file10', 'file1'], 'text')\n"), "[\"file1\",\"file10\",\"file2\"]\n");
    assert_eq!(out("print sort(['file2', 'file10', 'file1'], 'code')\n"), "[\"file1\",\"file10\",\"file2\"]\n");
}

#[test]
fn insert_sorted_takes_natural() {
    assert_eq!(out("l = ['file1', 'file2', 'file20']\nl = insert.sorted(l, 'file10', 'natural')\nprint l\n"), "[\"file1\",\"file2\",\"file10\",\"file20\"]\n");
    assert_eq!(out("l = ['file20', 'file2', 'file1']\nl = insert.sorted(l, 'file10', 'natural.desc')\nprint l\n"), "[\"file20\",\"file10\",\"file2\",\"file1\"]\n");
    // without it the text order puts file10 before file2
    assert_eq!(out("l = ['file1', 'file2']\nl = insert.sorted(l, 'file10')\nprint l\n"), "[\"file1\",\"file10\",\"file2\"]\n");
    assert_eq!(fails("l = ['a']\nl = insert.sorted(l, 'b', 'natural.nonsense')\n").code, "sys.program.invalid_order");
}

#[test]
fn for_each_by_key_natural() {
    let src = "for each f in ['file10', 'file2', 'file1', 'file100'] by f natural\n   print f\nnext f\n";
    assert_eq!(out(src), "file1\nfile2\nfile10\nfile100\n");
    let src = "for each f in ['file10', 'file2', 'file1', 'file100'] by f natural desc\n   print f\nnext f\n";
    assert_eq!(out(src), "file100\nfile10\nfile2\nfile1\n");
    let src = "for each f in ['file10', 'file2', 'file1', 'file100'] by f desc natural\n   print f\nnext f\n";
    assert_eq!(out(src), "file100\nfile10\nfile2\nfile1\n");
    // with a where, and without natural the loop is as it was (the collation)
    let src = "for each f in ['file10', 'file2', 'file1', 'x'] where f <> 'x' by f natural\n   print f\nnext f\n";
    assert_eq!(out(src), "file1\nfile2\nfile10\n");
    let src = "for each f in ['file10', 'file2', 'file1', 'file100'] by f\n   print f\nnext f\n";
    assert_eq!(out(src), "file1\nfile10\nfile100\nfile2\n");
    // a second key: the first natural, the second not
    let src = "for each f in ['a10', 'a2', 'b2'] by f[1,1], f natural\n   print f\nnext f\n";
    assert_eq!(out(src), "a2\na10\nb2\n");
}
