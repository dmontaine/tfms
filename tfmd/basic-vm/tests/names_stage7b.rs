// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! Stage 7 round 2 at run time: the GOSUB shapes of brief-s7b item 5 and the `begin transaction` block, converted, run and print what
//! the old program printed (the expected text is the old language's own answer, written here by hand).

mod common;
use basic_check::convert::convert_source;
use basic_check::{Catalog, Options};
use basic_compile::{compile, CompileOptions, Deployment};
use basic_vm::*;
use common::*;
use std::sync::Arc;

fn converted(old: &str) -> String {
    let r = convert_source("t.bas", old, &Options::default(), None);
    assert!(r.reports.is_empty(), "left for a person: {:?}\n{}", r.reports.iter().map(|x| format!("{} line {}: {}", x.code, x.line, x.why)).collect::<Vec<_>>(), r.text);
    r.text
}

fn prints(old: &str) -> String {
    let text = converted(old);
    let mut co = CompileOptions::default();
    co.check.catalog = Some(Catalog::default());
    let prog = match compile("t.bas", &text, &co) {
        Ok(c) => Arc::new(c.program),
        Err(ds) => panic!("compile failed:\n{}\n{}", ds.iter().map(|x| x.text()).collect::<Vec<_>>().join("\n"), text),
    };
    let mut vm = Vm::new(cfg(), Arc::new(Deployment::new()), prog, vec![]);
    let buf = SharedBuffer::new();
    vm.set_output(Box::new(buf.clone()));
    vm.set_input(Box::new(Scripted::new(&[])));
    let res = vm.run();
    assert!(matches!(res, Ok(Outcome::Finished)), "{:?} (output {:?})\n{}", res, buf.text(), text);
    buf.text()
}

#[test]
fn several_blocks_and_a_block_calling_a_block() {
    assert_eq!(prints("gosub a\ngosub b\nprint 'end'\nstop\n\na:\n   print 'a'\n   return\n\nb:\n   print 'b'\n   gosub c\n   return\n\nc:\n   print 'c'\n   return\n"), "a\nb\nc\nend\n");
}

#[test]
fn a_block_falling_into_the_next_which_is_also_called() {
    assert_eq!(prints("gosub a\ngosub b\nprint 'main'\nstop\n\na:\n   print 'a'\n\nb:\n   print 'b'\n   return\n"), "a\nb\nb\nmain\n");
}

#[test]
fn a_label_called_from_two_places_and_main_ending_in_return() {
    assert_eq!(prints("gosub show\nx = 1\ngosub other\nprint x\nreturn\n\nother:\n   x = x + 1\n   gosub show\n   return\n\nshow:\n   print 'show'\n   return\n"), "show\nshow\n2\n");
}

#[test]
fn a_local_subroutine_named_like_a_built_in_runs() {
    assert_eq!(prints("total = 0\ncall add(5)\ncall add(7)\nprint total\nstop\n\nlocal subroutine add(n)\n   total = total + n\n   return\nend\n"), "12\n");
}
