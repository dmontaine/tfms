// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! Fix round 4: a GOSUB block becomes a routine that raises no diagnostic of its own - a label with statements on its line,
//! a block named like a built-in word or like a variable - and a refused rewrite says what it would have added.

use basic_check::convert::convert_source;
use basic_check::Options;

fn convert(src: &str) -> basic_check::convert::FileResult {
    convert_source("t.bas", src, &Options::default(), None)
}

#[test]
fn a_label_with_statements_on_its_own_line_becomes_a_routine() {
    let r = convert("gosub inc\ngosub show.it\nprint a\nend\ninc: a = a + 1\n   return\nshow.it: print a ; return\n");
    assert!(r.reports.is_empty(), "{:?}\n{}", r.reports, r.text);
    assert!(!r.text.to_lowercase().contains("gosub"), "{}", r.text);
    // the `shared` line comes before the body, never after a `return` of the label's line
    assert!(r.text.contains("subroutine show_it\n   shared a\n   print a ; return\nend subroutine"), "{}", r.text);
    assert!(r.text.contains("subroutine inc\n   shared a\n   a = a + 1\n   return\nend subroutine"), "{}", r.text);
}

#[test]
fn a_block_named_like_a_builtin_word_is_renamed_not_refused() {
    let r = convert("total = 0\ngosub show\ngosub clear\nprint total\nend\nshow:\n   print total\n   return\nclear:\n   total = 0\n   return\n");
    assert!(r.reports.is_empty(), "{:?}\n{}", r.reports, r.text);
    assert!(r.text.contains("call sub_show") && r.text.contains("call sub_clear"), "{}", r.text);
}

#[test]
fn a_block_named_like_a_variable_is_renamed_not_refused() {
    let r = convert("total = 0\ngosub total\nprint total\nend\ntotal:\n   total = total + 1\n   return\n");
    assert!(r.reports.is_empty(), "{:?}\n{}", r.reports, r.text);
    assert!(r.text.contains("call sub_total"), "{}", r.text);
}

#[test]
fn a_block_that_assigns_the_callers_variables_and_calls_another_block_converts() {
    let r = convert(
        "total = 0\ngosub addit\ngosub reader\nprint total\nend\naddit:\n   total = total + 1\n   gosub inner\n   return\ninner:\n   count = count + 1\n   return\nreader:\n   read rec from f, id else\n      print 'none'\n   end\n   return\n",
    );
    assert!(r.reports.is_empty(), "{:?}\n{}", r.reports, r.text);
    assert!(r.text.contains("end if"), "{}", r.text);
    assert!(r.text.contains("shared"), "{}", r.text);
}

#[test]
fn a_gosub_block_in_a_file_that_begins_with_program_becomes_a_local_routine() {
    let r = convert("program p\ngosub show.it\nprint a\nend\nshow.it:\n   print a\n   return\n");
    assert!(r.reports.is_empty(), "{:?}\n{}", r.reports, r.text);
    assert!(r.text.contains("call show_it") && r.text.contains("end subroutine"), "{}", r.text);
}

#[test]
fn a_gosub_block_in_a_whole_file_subroutine_becomes_a_local_routine() {
    let r = convert("subroutine s(a)\ngosub blk\nprint a\nreturn\nblk:\n   a = 2\n   return\n");
    assert!(r.reports.is_empty(), "{:?}\n{}", r.reports, r.text);
    assert!(r.text.starts_with("subroutine s(byref a)") || r.text.starts_with("subroutine s(a)"), "{}", r.text);
    assert!(r.text.contains("call blk") && r.text.contains("end subroutine"), "{}", r.text);
}

#[test]
fn a_variable_named_like_a_header_word_is_no_second_header() {
    for w in ["program", "function", "subroutine", "test"] {
        let src = format!("program p\n{w} = 3\n{w}<2> = 4\n{w} += 1\nprint {w}\nend\n");
        let ds = basic_check::check_source("t.bas", &src, &Options::default());
        assert!(!ds.iter().any(|d| d.code == "B0012"), "{}: {:?}", w, ds.iter().map(|d| format!("{}: {}", d.code, d.message)).collect::<Vec<_>>());
    }
    // ... and a block that uses such a variable still converts
    let r = convert("program p\ngosub b1\nprint a\nend\nb1:\n   program = 3\n   function = program + 1\n   a = function\n   return\n");
    assert!(r.reports.is_empty(), "{:?}\n{}", r.reports, r.text);
}

#[test]
fn a_real_second_header_is_still_refused() {
    let ds = basic_check::check_source("t.bas", "program p\nprint 1\nprogram q\n", &Options::default());
    assert!(ds.iter().any(|d| d.code == "B0012"), "{:?}", ds.iter().map(|d| d.code).collect::<Vec<_>>());
    let ds = basic_check::check_source("t.bas", "subroutine s(a)\nprint 1\nsubroutine t(b)\n", &Options::default());
    assert!(ds.iter().any(|d| d.code == "B0012"), "{:?}", ds.iter().map(|d| d.code).collect::<Vec<_>>());
}

/// A routine made from a GOSUB block is closed `end subroutine` by the block rewrite itself - never by a bare `end` that a later pass
/// has to name (and could take for an `if`'s closer when an earlier `end` is hard to pair).
#[test]
fn every_converted_block_ends_end_subroutine_however_hard_the_earlier_ends_are_to_pair() {
    let src = "x = 1\ny = 1\nopen 'f' to f else stop\nif x then\n   if y then\n      z = 1\n   end else\n      z = 2\n   end\nend else\n   if y then z = 3\n   z = 4\nend\ngosub a1\ngosub a2\ngosub a3\nprint 1\nend\n\
a1:\n   if x then\n      y = 1\n   end else\n      if y then\n         y = 2\n      end else\n         y = 3\n      end\n   end\n   return\n\
a2:\n   begin case\n      case x = 1\n         loop\n            y += 1\n         while y < 3 do\n         repeat\n   end case\n   z = (if x then 1 else 2)\n   return\n\
a3:\n   read r from f, 1 else\n      read q from f, 2 then\n         print 1\n      end else\n         print 2\n      end\n   end\n   return\n";
    let r = convert(src);
    assert!(r.reports.is_empty(), "{:?}\n{}", r.reports, r.text);
    assert_eq!(r.text.matches("\nend subroutine").count(), 3, "{}", r.text);
    // no `end if` stands in column 0 straight after a `return`
    let lines: Vec<&str> = r.text.lines().collect();
    for w in lines.windows(2) {
        assert!(!(w[0].trim() == "return" && w[1].starts_with("end if")), "{}", r.text);
    }
    let ds = basic_check::check_source("t.bas", &r.text, &Options::default());
    assert!(!ds.iter().any(|d| d.severity == basic_syntax::codes::Severity::Error), "{:?}\n{}", ds.iter().map(|d| format!("{}: {}", d.code, d.message)).collect::<Vec<_>>(), r.text);
}

#[test]
fn a_refused_rewrite_says_what_it_would_have_added() {
    // a local subroutine with no closing `end` cannot be written the one way: the refusal names the diagnostics it would raise
    let r = convert("n = 0\ncall bump\ncall plus(n, 5)\nprint n\nend\nlocal subroutine bump\n   n += 1\n   return\nlocal subroutine plus(a, k)\n   a += k\n   return\n");
    let b = r.reports.iter().find(|x| x.code == "B0241").expect("a B0241 left");
    assert!(b.why.contains("it would add B00"), "{}", b.why);
}
