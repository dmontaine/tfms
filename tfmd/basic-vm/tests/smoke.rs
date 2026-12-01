// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
mod common;
use common::*;

#[test]
fn hello() {
    assert_eq!(out("print 'hello'\n"), "hello\n");
    assert_eq!(out("x = 2 + 3\nprint x\n"), "5\n");
}
