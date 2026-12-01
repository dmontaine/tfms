// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! Stage 7 round 2: the converter's gaps (brief-s7b).  Made-up programs; each test names the item of the brief.

use basic_check::convert::{convert_source, FileResult};
use basic_check::{check_source, Catalog, FieldDetail, FileDetail, Options};
use basic_syntax::codes::Severity;
use std::collections::BTreeMap;

fn catalog() -> Catalog {
    let file = |name: &str, fields: &[(&str, &str)]| {
        let mut m = BTreeMap::new();
        for (i, (n, t)) in fields.iter().enumerate() {
            m.insert(n.to_string(), FieldDetail { name: n.to_string(), ty: t.to_string(), pos: i as u32 + 1, ..Default::default() });
        }
        FileDetail { name: name.to_string(), fields: m, ..Default::default() }
    };
    let mut c = Catalog::default().with_file("orders", &["odate", "amount", "status"]).with_file("tally", &["n"]);
    c.detail.insert("orders".into(), file("orders", &[("odate", "date"), ("amount", "number(2)"), ("status", "text")]));
    c.detail.insert("tally".into(), file("tally", &[("n", "number")]));
    c
}

fn conv_with(src: &str, o: &Options) -> FileResult {
    convert_source("t.bas", src, o, None)
}

fn conv(src: &str) -> FileResult {
    conv_with(src, &Options { catalog: Some(catalog()), ..Default::default() })
}

fn conv_plain(src: &str) -> FileResult {
    conv_with(src, &Options::default())
}

fn errors(text: &str, o: &Options) -> Vec<String> {
    check_source("t.bas", text, o).into_iter().filter(|d| d.severity == Severity::Error).map(|d| format!("{} line {}: {}", d.code, d.line, d.message)).collect()
}

fn says(r: &FileResult) -> Vec<String> {
    r.reports.iter().map(|x| format!("{} line {}: {}", x.code, x.line, x.why)).collect()
}

// ---------------------------------------------------------------- item 1: the converter repeats its own passes

#[test]
fn item1_a_position_inside_a_converted_reads_then_branch_is_renamed() {
    let r = conv("open 'orders' to f else stop 'no orders'\nread r from f, 'O2' then print r<3> else print 'none'\n");
    assert!(r.text.contains("print r.status"), "{}", r.text);
    assert!(!r.text.contains("<3>"), "{}", r.text);
    assert!(r.reports.is_empty(), "{:?}", says(&r));
    assert!(errors(&r.text, &Options { catalog: Some(catalog()), ..Default::default() }).is_empty(), "{}", r.text);
}

#[test]
fn item1_the_person_is_never_told_to_run_it_again() {
    let r = conv("open 'orders' to f else stop 'no orders'\nread r from f, 'O2' then print r<3> else print 'none'\nopen 'tally' to t else stop 'x'\nread a from t, 'A1' else stop 'no'\nprint a<1>\n");
    for x in &r.reports {
        assert!(!x.why.contains("again"), "{:?}", says(&r));
    }
    assert!(!r.text.contains("<"), "{}", r.text);
}

// ---------------------------------------------------------------- item 2: a report's line is the source line

#[test]
fn item2_a_lock_across_input_names_the_source_line() {
    let r = conv("open 'tally' to t else stop 'no tally'\nreadu a from t, 'A9' else stop 'locked'\ninput answer\nwrite a to t, 'A9'\n");
    let rep = r.reports.iter().find(|x| x.code == "B0260").unwrap_or_else(|| panic!("{:?}\n{}", says(&r), r.text));
    assert_eq!(rep.line, 2, "the READU is on line 2 of the program as written; line {}: {:?}\n{}", rep.line, says(&r), r.text);
}

#[test]
fn item2_a_report_below_several_rewrites_keeps_its_source_line() {
    // the OPEN is dropped (one line less), the READ becomes four lines (three more): the later report still names its source line
    let src = "open 'orders' to f else stop 'x'\nread r from f, 'O1' then print 'y' else print 'n'\nx = 1\ny = 3 // 2\nz = 4\nprint x : y : z\n";
    let r = conv(src);
    // `y = 3 // 2` is the comment-or-division finding: it is on source line 4
    let rep = r.reports.iter().find(|x| x.code == "B0192").unwrap_or_else(|| panic!("{:?}\n{}", says(&r), r.text));
    assert_eq!(rep.line, 4, "{:?}\n{}", says(&r), r.text);
}

// ---------------------------------------------------------------- item 3: byref through a path

#[test]
fn item3_byref_through_a_dotted_path() {
    let r = conv_plain("subroutine set_it(rec)\n   rec.amount = 5\nend subroutine\n");
    assert!(r.text.contains("subroutine set_it(byref rec)"), "{}\n{:?}", r.text, says(&r));
}

#[test]
fn item3_byref_through_a_position() {
    let r = conv_plain("subroutine set_pos(rec)\n   rec<3> = 'x'\nend subroutine\n");
    assert!(r.text.contains("subroutine set_pos(byref rec)"), "{}\n{:?}", r.text, says(&r));
}

#[test]
fn item3_a_parameter_only_read_gets_no_byref() {
    let r = conv_plain("subroutine plain(rec)\n   x = rec.amount\n   print x\nend subroutine\n");
    assert!(!r.text.contains("byref"), "{}", r.text);
}

// ---------------------------------------------------------------- item 5: the GOSUB-to-routine cascade

/// The converted program is clean: no report, no error, no GOSUB / label left, and a second conversion changes nothing.
fn fully(src: &str) -> String {
    let r = conv_plain(src);
    assert!(r.reports.is_empty(), "left for a person: {:?}\n{}", says(&r), r.text);
    let e = errors(&r.text, &Options::default());
    assert!(e.is_empty(), "{:?}\n{}", e, r.text);
    let low = r.text.to_ascii_lowercase();
    assert!(!low.contains("gosub") && !low.contains("goto"), "{}", r.text);
    let again = conv_plain(&r.text);
    assert_eq!(again.text, r.text, "a second conversion changes the text");
    r.text
}

#[test]
fn item5_several_blocks() {
    let t = fully("gosub a\ngosub b\nprint 'end'\nstop\n\na:\n   print 'a'\n   return\n\nb:\n   print 'b'\n   return\n");
    assert!(t.contains("subroutine a\n") && t.contains("subroutine b\n") && t.contains("call a\ncall b\n"), "{}", t);
}

#[test]
fn item5_a_block_calling_a_block_after_it() {
    fully("gosub outer\nstop\n\nouter:\n   print 'outer'\n   gosub inner\n   print 'again'\n   return\n\ninner:\n   print 'inner'\n   return\n");
}

#[test]
fn item5_a_block_calling_a_block_before_it() {
    fully("gosub outer\nstop\n\ninner:\n   print 'inner'\n   return\n\nouter:\n   print 'outer'\n   gosub inner\n   return\n");
}

#[test]
fn item5_three_deep() {
    fully("gosub a\nprint 'main'\nstop\n\na:\n   print 'a'\n   gosub b\n   return\n\nb:\n   print 'b'\n   gosub c\n   return\n\nc:\n   print 'c'\n   return\n");
}

#[test]
fn item5_a_block_that_falls_into_a_label_nothing_calls() {
    fully("gosub a\nprint 'main'\nstop\n\na:\n   print 'a'\n\nb:\n   print 'b'\n   return\n");
}

#[test]
fn item5_a_block_that_falls_into_the_next_which_is_called_too() {
    let t = fully("gosub a\ngosub b\nprint 'main'\nstop\n\na:\n   print 'a'\n\nb:\n   print 'b'\n   return\n");
    assert!(t.contains("subroutine b\n") && t.contains("call b\nreturn"), "{}", t);
}

#[test]
fn item5_a_label_called_from_two_places() {
    fully("gosub show\nx = 1\ngosub other\nprint x\nstop\n\nother:\n   x = x + 1\n   gosub show\n   return\n\nshow:\n   print 'show'\n   return\n");
}

#[test]
fn item5_main_ending_in_return() {
    fully("gosub a\nprint 'main'\nreturn\n\na:\n   print 'a'\n   return\n");
}

#[test]
fn item5_main_ending_in_bare_end() {
    fully("gosub a\ngosub b\nprint 'main'\nend\n\na:\n   print 'a'\n   return\n\nb:\n   print 'b'\n   return\n");
}

#[test]
fn item5_a_block_that_ends_in_end_is_said_so_in_every_report_that_depends_on_it() {
    let r = conv_plain("gosub a\nstop\n\na:\n   print 'a'\n   gosub b\n   return\n\nb:\n   print 'b'\n   end\n");
    assert!(!r.reports.is_empty());
    for x in &r.reports {
        assert!(x.why.contains("ENDs") || x.why.contains("ends in END"), "{:?}", says(&r));
        assert!(!x.why.contains("not defined") && !x.why.contains("gain a diagnostic"), "{:?}", says(&r));
    }
}

#[test]
fn item5_a_label_inside_a_routine_is_said_to_be_there() {
    let r = conv_plain("x = 5\ncall show\nstop\n\nlocal subroutine show\n   y = x + 1\n   gosub more\n   return\nmore:\n   print x\n   return\nend\n");
    assert!(r.reports.iter().any(|x| x.code == "B0175" && x.why.contains("MORE is inside the subroutine SHOW")), "{:?}", says(&r));
    assert!(r.reports.iter().all(|x| !x.why.contains("not defined")), "{:?}", says(&r));
}

#[test]
fn item5_a_local_subroutine_named_like_a_built_in_function_is_renamed() {
    let t = fully("for i = 1 to 2\n   call show(i)\nnext i\ncall add(5)\nstop\n\nlocal subroutine show(n)\n   print n\n   return\nend\n\nlocal subroutine add(n)\n   print n + 1\n   return\nend\n");
    assert!(t.contains("subroutine show_(n)") && t.contains("call show_(i)") && t.contains("subroutine add_(n)") && t.contains("call add_(5)"), "{}", t);
}

// ---------------------------------------------------------------- item 6: fmt writes the current comment

#[test]
fn item6_convert_then_fmt_keeps_double_slash_and_fmt_writes_a_star_comment_that_way() {
    let r = conv_plain("* ORDER.TOTAL header\nx = 1 ! old\nprint x\n");
    assert!(r.text.starts_with("// ORDER.TOTAL header\n"), "{}", r.text);
    let f = basic_check::format_source("t.bas", &r.text).expect("formats");
    assert!(f.starts_with("// ORDER.TOTAL header\n"), "{}", f);
    let g = basic_check::format_source("t.bas", "* a star comment\n! a bang comment\nrem a remark\nx = 1\nprint x\n").expect("formats");
    assert!(g.starts_with("// a star comment\n// a bang comment\n"), "{}", g);
}

#[test]
fn item5_a_block_ending_in_an_if_that_returns_both_ways_then_another_block() {
    fully("x = 1\ngosub a\ngosub b\nstop\n\na:\n   if x = 1 then\n      print 'one'\n      return\n   else\n      print 'other'\n      return\n   end\n\nb:\n   print 'b'\n   return\n");
}

#[test]
fn item5_a_gosub_inside_a_loop_and_an_if() {
    fully("for i = 1 to 3\n   if i > 1 then gosub step\nnext i\nstop\n\nstep:\n   print 'step'\n   gosub log\n   return\n\nlog:\n   print 'log'\n   return\n");
}

#[test]
fn item5_a_block_that_returns_in_the_middle_and_at_the_end() {
    fully("x = 2\ngosub a\ngosub b\nstop\n\na:\n   if x = 1 then return\n   print 'a'\n   return\n\nb:\n   print 'b'\n   gosub a\n   return\n");
}

// ---------------------------------------------------------------- item 4: begin transaction / commit

#[test]
fn item4_begin_transaction_commit_is_a_transaction_block() {
    let r = conv("begin transaction\na = read(tally, 'A9')\na.n = 78\nwrite a\ncommit\n");
    assert!(r.text.contains("transaction\n") && r.text.contains("end transaction"), "{}\n{:?}", r.text, says(&r));
    assert!(!r.text.contains("begin transaction") && !r.text.contains("commit"), "{}", r.text);
}
