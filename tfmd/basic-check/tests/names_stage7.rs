// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! Names stage 7 (rows 232-259 of cleanroom/shared/basic-2b2-names.md): the converter.  Each program is made up; each test names the
//! row and the shape.  The converted text must check clean against the catalog, and the old program's meaning must be kept (the
//! run-time half is in `basic-vm/tests/names_stage7.rs`).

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
    let mut c = Catalog::default().with_file("orders", &["odate", "amount", "status"]).with_file("parts", &["name", "price"]);
    c.detail.insert("orders".into(), file("orders", &[("odate", "date"), ("amount", "number(2)"), ("status", "text")]));
    c.detail.insert("parts".into(), file("parts", &[("name", "text"), ("price", "number(2)")]));
    c
}

fn opts() -> Options {
    Options { catalog: Some(catalog()), ..Default::default() }
}

fn conv(src: &str) -> FileResult {
    convert_source("t.bas", src, &opts(), None)
}

fn errors(text: &str) -> Vec<String> {
    check_source("t.bas", text, &opts()).into_iter().filter(|d| d.severity == Severity::Error).map(|d| format!("{} line {}: {}", d.code, d.line, d.message)).collect()
}

fn clean(r: &FileResult) {
    assert!(r.reports.is_empty(), "left for a person: {:?}\n{}", r.reports.iter().map(|x| format!("{} line {}: {}", x.code, x.line, x.why)).collect::<Vec<_>>(), r.text);
    let e = errors(&r.text);
    assert!(e.is_empty(), "{:?}\n{}", e, r.text);
    // and it is the converter's fixed point
    let again = conv(&r.text);
    assert_eq!(again.text, r.text, "a second conversion changes the text");
}

// ---------------------------------------------------------------- 233, 234: `<n>` on a described file, `open` and the clause tails

#[test]
fn row_233_a_position_on_a_described_file_becomes_the_fields_name() {
    let r = conv("open 'orders' to f else stop 'no orders'\nread r from f, 'O1' else stop 'no O1'\nprint r<2> : ' ' : r<3>\n");
    assert!(r.text.contains("print r.amount : ' ' : r.status"), "{}", r.text);
    assert!(!r.text.contains("open") && !r.text.contains("<2>") && !r.text.contains("<3>"), "{}", r.text);
    clean(&r);
}

#[test]
fn row_233_a_position_assigned_and_read_back() {
    let r = conv("open 'orders' to f else stop 'no orders'\nread r from f, 'O1' else stop 'no O1'\nr<3> = 'DONE'\nprint r<3>\n");
    assert!(r.text.contains("r.status = 'DONE'") && r.text.contains("print r.status"), "{}", r.text);
    clean(&r);
}

#[test]
fn row_233_a_position_the_catalog_does_not_name_is_left_for_a_person() {
    let r = conv("open 'orders' to f else stop 'no orders'\nread r from f, 'O1' else stop 'no O1'\nprint r<9>\n");
    assert!(r.reports.iter().any(|x| x.code == "B0222" && x.line >= 1), "{:?}\n{}", r.reports, r.text);
    assert!(r.text.contains("print r<9>"), "{}", r.text);
}

#[test]
fn row_234_no_open_and_no_clause_tail() {
    let r = conv("open 'orders' to f else stop 'no orders'\nread r from f, 'O1' then\n   print 'found'\nend else\n   print 'missing'\nend\nprint r.status\n");
    assert!(!r.text.contains("open") && !r.text.contains(" from f"), "{}", r.text);
    assert!(r.text.contains("if has(orders, 'O1') then") && r.text.contains("r = read(orders, 'O1')"), "{}", r.text);
    assert!(r.text.contains("end if") && !r.text.contains("end else") && !r.text.contains("\n end"), "{}", r.text);
    clean(&r);
}

// ---------------------------------------------------------------- 235, 236: locks

#[test]
fn row_235_a_readu_write_pair_is_a_transaction() {
    let r = conv("open 'orders' to f else stop 'no orders'\nreadu r from f, 'O1' else stop 'no O1'\nr<3> = 'DONE'\nwrite r to f, 'O1'\nprint 'ok'\n");
    assert!(r.text.starts_with("transaction\n") && r.text.contains("end transaction") && !r.text.contains("readu") && !r.text.contains("writeu"), "{}", r.text);
    assert!(r.text.contains("r.status = 'DONE'"), "{}", r.text);
    clean(&r);
}

#[test]
fn row_236_a_lock_held_across_input_is_reported_with_its_line_and_not_rewritten() {
    let src = "x = 0\nopen 'orders' to f else stop 'no orders'\nreadu r from f, 'O1' else stop 'no O1'\ninput x\nr<3> = x\nwrite r to f, 'O1'\n";
    let r = conv(src);
    // (the line is the READU's line of the program as written, the OPEN above it counted: names row 13)
    assert!(r.reports.iter().any(|x| x.code == "B0260" && x.line == 3 && x.col >= 1), "{:?}\n{}", r.reports, r.text);
    assert_eq!(r.text.lines().nth(1), Some("readu r from orders, 'O1' else stop 'no O1'"), "{}", r.text);
    assert!(r.text.contains("readu r from orders, 'O1'") && !r.text.contains("transaction"), "{}", r.text);
}

#[test]
fn a_lock_clause_left_for_a_person_keeps_its_own_closers() {
    // (names decision 7(e): no stray `end if` after the `end else` of a READU ... LOCKED)
    let r = conv("open 'orders' to f else stop 'no orders'\nreadu r from f, 'O1' locked\n   print 'locked'\nend else\n   print 'missing'\nend\nprint r\n");
    assert!(r.reports.iter().any(|x| x.code == "B0260"), "{:?}", r.reports);
    assert!(r.text.contains("end else\n   print 'missing'\nend\nprint r"), "{}", r.text);
    assert!(!r.text.contains("end if"), "{}", r.text);
}

// ---------------------------------------------------------------- 239: old spellings

#[test]
fn row_239_the_old_spellings() {
    let r = conv("* a comment\nif exists(orders, 'O1') then print 'y'\nx = ''\nif is_empty(x) then print 'e'\nif is_invalid(x) then print 'i'\nif is.invalid(x) then print 'j'\nd = date_add(today(), 3)\nn = date_diff(today(), d)\nprint n\n");
    for want in ["// a comment", "if has(orders, 'O1')", "(x is empty)", "(x is invalid)", "add_days(today(), 3)", "days_between(today(), d)"] {
        assert!(r.text.contains(want), "{}: {}", want, r.text);
    }
    for gone in ["\n*", "exists(", "is_empty", "is_invalid", "is.invalid", "date_add", "date_diff"] {
        assert!(!r.text.contains(gone) && !r.text.starts_with(gone.trim_start_matches('\n')), "{}: {}", gone, r.text);
    }
    clean(&r);
}

#[test]
fn row_239_a_bang_comment_and_a_star_comment_after_code_are_double_slash_too() {
    let r = conv("! old\nx = 1\n* new\nprint x\n");
    assert!(r.text.starts_with("// old\nx = 1\n// new\nprint x"), "{}", r.text);
    assert!(r.edits.iter().filter(|e| e.code == "B0184").count() >= 2);
    clean(&r);
}

// ---------------------------------------------------------------- 243, 244: names

#[test]
fn row_243_a_variable_named_like_a_new_word_gains_an_underscore() {
    let r = conv("no = 3\nprint no\nby = 1\nany = 2\nevery = 3\nto = 4\nin = 5\nwhere = 6\nfor = 7\nis = 8\nprint by + any + every + to + in + where + for + is\nfor i = 1 to 2\n   print i\nnext i\n");
    assert!(r.text.contains("no_ = 3\nprint no_\n"), "{}", r.text);
    for w in ["by_", "any_", "every_", "to_", "in_", "where_", "for_", "is_"] {
        assert!(r.text.contains(&format!("{} = ", w)), "{}: {}", w, r.text);
    }
    assert!(r.text.contains("print by_ + any_ + every_ + to_ + in_ + where_ + for_ + is_"), "{}", r.text);
    // the keyword of a statement is not a name
    assert!(r.text.contains("for i = 1 to 2"), "{}", r.text);
    clean(&r);
}

#[test]
fn row_243_a_name_already_taken_is_not_renamed_onto() {
    let r = conv("to = 1\nto_ = 2\nprint to + to_\n");
    assert!(r.text.contains("to = 1"), "the rename would collide: {}", r.text);
}

#[test]
fn row_244_a_variable_named_like_a_file_is_renamed_everywhere_and_reported() {
    let r = conv("open 'parts' to pf else stop 'no parts'\nread parts from pf, 'P1' else stop 'no P1'\nprint parts<2>\nprint parts<1>\nx = parts\nprint x\n");
    assert!(r.text.contains("parts_rec = read(parts, 'P1')") && r.text.contains("print parts_rec.price") && r.text.contains("print parts_rec.name") && r.text.contains("x = parts_rec"), "{}", r.text);
    let said: Vec<_> = r.reports.iter().filter(|x| x.code == "B0228").collect();
    assert_eq!(said.len(), 1, "{:?}", r.reports);
    assert!(said[0].why.contains("parts_rec") && said[0].line >= 1);
    assert!(r.reports.iter().all(|x| x.code == "B0228"), "{:?}", r.reports);
    assert!(errors(&r.text).is_empty(), "{:?}\n{}", errors(&r.text), r.text);
}

#[test]
fn row_244_in_a_plain_assignment_too() {
    let r = conv("parts = 'x'\nfor i = 1 to 2\n   parts = parts : i\nnext i\nprint parts\n");
    assert!(r.text.contains("parts_rec = 'x'") && r.text.contains("parts_rec = parts_rec : i") && r.text.contains("print parts_rec"), "{}", r.text);
}

// ---------------------------------------------------------------- 246, 250, 251

#[test]
fn row_246_byref_on_each_parameter_a_routine_assigns_through_a_path_too() {
    let r = conv("subroutine setit(rec, x, y)\n   rec<3> = x\n   y = 4\n   return\nend\n");
    assert!(r.text.contains("subroutine setit(byref rec, x, byref y)"), "{}", r.text);
    let r = conv("subroutine setamt(rec, x, y)\n   rec.amount = 5\n   print x\n   return\nend\n");
    assert!(r.text.contains("subroutine setamt(byref rec, x, y)"), "only the one it assigns: {}", r.text);
    // a routine among other statements
    let r = conv("call bump(order)\nprint order.amount\nend\nlocal subroutine bump(rec, n)\n   rec.amount = n\n   return\nend\n");
    assert!(r.text.contains("subroutine bump(byref rec, n)"), "{}", r.text);
}

#[test]
fn row_250_begin_transaction_and_commit() {
    let r = conv("begin transaction\nwrite 'a' to orders, 'O9'\nwrite 'b' to orders, 'O8'\ncommit\nend transaction\nprint 'done'\n");
    assert!(r.text.starts_with("transaction\nwrite 'a' to orders, 'O9'\nwrite 'b' to orders, 'O8'\nend transaction\nprint 'done'"), "{}", r.text);
}

#[test]
fn row_251_list_jparse_dcount_and_date_format() {
    let r = conv("t = '{\"a\":1}'\nj = jparse(t)\nl = LIST(1, 2, 3)\nn = dcount('a:b:c', ':')\nm = dcount(l, @vm)\ns = date_format(today(), 'dd/mm/yyyy')\nprint n : m : s : j\n");
    for want in ["j = parse(t, 'json')", "l = [1, 2, 3]", "n = count(split('a:b:c', ':'))", "m = count(l, vm)", "s = format(today(), 'dd/mm/yyyy')"] {
        assert!(r.text.contains(want), "{}: {}", want, r.text);
    }
    clean(&r);
}

// ---------------------------------------------------------------- 252, 253

#[test]
fn row_252_a_numbered_select_list_walked_at_once_is_a_for_each() {
    let r = conv("select orders to 2\nloop\n   readnext id from 2 else exit\n   print id\nrepeat\n");
    assert!(r.text.starts_with("for each row2 in orders\n   id = row2.id\n   print id\nnext row2"), "{}", r.text);
    assert!(!r.text.contains("select orders") && !r.text.contains("readnext"), "{}", r.text);
    clean(&r);
}

#[test]
fn row_252_a_numbered_select_list_in_any_other_shape_is_reported_with_its_line() {
    let r = conv("select orders to 2\nprint 'between'\nreadnext id from 2 else null\nprint id\n");
    assert!(r.reports.iter().any(|x| x.code == "B0236" && x.line == 1), "{:?}", r.reports);
    assert!(r.reports.iter().any(|x| x.code == "B0236" && x.line == 3), "{:?}", r.reports);
    assert!(r.text.contains("select orders to 2"), "never silently changed: {}", r.text);
    // a list the loop shares with another statement
    let r = conv("select orders to 2\nloop\n   readnext id from 2 else exit\n   print id\nrepeat\nreadnext z from 2 else null\n");
    assert!(r.reports.iter().any(|x| x.code == "B0236"), "{:?}", r.reports);
}

#[test]
fn row_253_the_legacy_forms_line_goes_and_each_day_number_use_is_reported() {
    let r = conv("$legacy_forms\nd = today()\nprint d + 1\nx = d - 3\nprint x\ny = 5 + 2\nprint y\n");
    assert!(!r.text.to_ascii_lowercase().contains("legacy"), "{}", r.text);
    let day: Vec<_> = r.reports.iter().filter(|x| x.kind == "day number").collect();
    assert_eq!(day.len(), 2, "{:?}", r.reports);
    assert_eq!((day[0].line, day[1].line), (3, 4), "the lines of the program as written (names row 13), the $legacy_forms line counted");
}

// ---------------------------------------------------------------- the answer of the command

#[test]
fn rows_12_13_a_report_has_a_message_and_the_exit_is_zero() {
    let dir = std::env::temp_dir().join(format!("tfmd-s7-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("old.bas");
    std::fs::write(&f, "dim a(5)\nmatread a from f, 'S1'\nprint @who\n").unwrap();
    let code = basic_check::convert::run("tfmd basic", &[f.to_string_lossy().to_string(), "--format".into(), "json".into()], None);
    assert_eq!(code, 0, "exit 0 also with reports");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- the parity list (decision 7)

#[test]
fn parity_a_a_gosub_block_ends_at_its_return_and_the_next_label_is_not_inside_it() {
    let r = conv("gosub first\ngosub second\nx = 3\ngosub third\nprint total\nstop\n\nfirst:\n   total = 1\n   if total = 1 then\n      print 'one'\n   end\n   return\n\nsecond:\n   total = total + 1\n   for i = 1 to 3\n      total = total + i\n   next i\n   return\n\nthird:\n   total = total * 2\n   return\n");
    assert!(r.text.contains("subroutine first") && r.text.contains("subroutine second") && r.text.contains("subroutine third"), "{}", r.text);
    assert!(r.reports.iter().all(|x| x.code != "B0175" && x.code != "B0176"), "{:?}", r.reports);
    assert!(errors(&r.text).is_empty(), "{:?}\n{}", errors(&r.text), r.text);
}

#[test]
fn parity_a_a_block_that_returns_on_both_sides_of_an_if_has_no_return_at_its_end() {
    let r = conv("x = 1\ngosub check\ngosub other\nprint 'done'\nstop\n\ncheck:\n   if x = 1 then\n      print 'one'\n      return\n   else\n      print 'other'\n      return\n   end\n\nother:\n   print 'o'\n   if x = 2 then return else return\n");
    assert!(r.reports.is_empty(), "{:?}\n{}", r.reports, r.text);
    assert!(r.text.contains("subroutine check") && r.text.contains("subroutine other") && !r.text.contains("call other\nreturn"), "{}", r.text);
    assert!(errors(&r.text).is_empty(), "{:?}\n{}", errors(&r.text), r.text);
}

#[test]
fn parity_a_blocks_that_call_each_other() {
    let r = conv("x = 1\ngosub setup\nprint x\nstop\n\nsetup:\n   x = x + 1\n   gosub finish\n   return\n\nfinish:\n   x = x * 10\n   return\n");
    assert!(r.reports.is_empty(), "{:?}\n{}", r.reports, r.text);
    assert!(r.text.contains("subroutine setup") && r.text.contains("call finish"), "{}", r.text);
}

#[test]
fn parity_b_a_block_the_code_above_runs_on_into() {
    let r = conv("total = 0\ngosub bump\nprint total\ntotal = total + 100\n\nbump:\n   total = total + 1\n   return\n");
    assert!(r.reports.is_empty(), "{:?}\n{}", r.reports, r.text);
    // the fall-through is a call and the return that ended the program there
    assert!(r.text.contains("total = total + 100\n\ncall bump\nreturn\n\nsubroutine bump"), "{}", r.text);
    assert!(errors(&r.text).is_empty(), "{:?}\n{}", errors(&r.text), r.text);
}

#[test]
fn parity_b_a_block_the_program_starts_in() {
    let r = conv("init:\n   total = 0\n   return\n\nmain:\n   gosub init\n   print total\n   stop\n");
    assert!(r.reports.iter().all(|x| !x.why.contains("runs on into") && !x.why.contains("starts at")), "{:?}\n{}", r.reports, r.text);
}

#[test]
fn parity_c_a_dotted_name_an_include_defines_is_renamed_in_the_include_too() {
    let dir = std::env::temp_dir().join(format!("tfmd-s7c-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ords.h"), "equate order.limit to 100\nequate order.mode to 'X'\n").unwrap();
    let main = dir.join("main.bas");
    std::fs::write(&main, "$include ords.h\nprint order.limit\norder.count = 5\nprint order.count + order.limit\nprint order.mode\n").unwrap();
    let args = vec![main.to_string_lossy().to_string(), "--project".into(), dir.to_string_lossy().to_string(), "--write".into(), "--format".into(), "json".into()];
    let _ = basic_check::convert::run("tfmd basic", &args, None);
    let inc = std::fs::read_to_string(dir.join("ords.h")).unwrap();
    let prog = std::fs::read_to_string(&main).unwrap();
    assert!(inc.contains("order_limit") && !inc.contains("order.limit"), "{}", inc);
    assert!(prog.contains("print order_limit") && prog.contains("order_count") && !prog.contains("order.limit"), "{}", prog);
    let o = Options { project: basic_check::Project::new(Some(dir.clone())), path: Some(main.clone()), ..Default::default() };
    let e: Vec<_> = check_source("main.bas", &prog, &o).into_iter().filter(|d| d.severity == Severity::Error).map(|d| format!("{}: {}", d.code, d.message)).collect();
    assert!(e.is_empty(), "{:?}\n{}", e, prog);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn parity_c_without_write_the_include_is_not_touched_and_neither_is_the_program() {
    let dir = std::env::temp_dir().join(format!("tfmd-s7d-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ords.h"), "equate order.limit to 100\n").unwrap();
    let main = dir.join("main.bas");
    std::fs::write(&main, "$include ords.h\nprint order.limit\n").unwrap();
    let args = vec![main.to_string_lossy().to_string(), "--project".into(), dir.to_string_lossy().to_string()];
    let _ = basic_check::convert::run("tfmd basic", &args, None);
    assert_eq!(std::fs::read_to_string(dir.join("ords.h")).unwrap(), "equate order.limit to 100\n");
    assert_eq!(std::fs::read_to_string(&main).unwrap(), "$include ords.h\nprint order.limit\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn parity_d_end_else_after_a_read_else_block() {
    // a read ... else block holding an if ... end else ... end, and a read inside an if ... end else
    let r = conv("x = 1\nopen 'orders' to f else stop 'no orders'\nread r from f, 'O1' else\n   if x = 1 then\n      print 'a'\n   end else\n      print 'b'\n   end\nend\nif x = 2 then\n   read r2 from f, 'O2' then\n      print r2\n   end else\n      print 'none'\n   end\nend else\n   read r3 from f, 'O3' else print 'no o3'\n   print r3\nend\nprint r\n");
    assert!(r.reports.is_empty(), "{:?}\n{}", r.reports, r.text);
    assert!(!r.text.contains("end else") && !r.text.contains(" else\n") || r.text.contains("\nelse\n"), "{}", r.text);
    assert!(errors(&r.text).is_empty(), "{:?}\n{}", errors(&r.text), r.text);
    assert!(!r.text.contains("\n else"), "the `else` keeps its indentation: {}", r.text);
}

#[test]
fn parity_d_if_then_end_else_loses_the_end_and_its_space() {
    let r = conv("x = 1\nif x = 1 then\n   print 'a'\nend else\n   print 'b'\nend\n");
    assert!(r.text.contains("   print 'a'\nelse\n   print 'b'\nend if"), "{}", r.text);
    clean(&r);
}

#[test]
fn parity_e_no_redundant_empty_assignment_before_the_branchs_own() {
    let r = conv("open 'orders' to f else stop 'no orders'\nread name from f, 'O4' else name = 'UNKNOWN O4'\nprint name\n");
    assert!(r.text.contains("else\n   name = 'UNKNOWN O4'\nend if") && !r.text.contains("name = ''"), "{}", r.text);
    clean(&r);
    // a branch that reads the variable first still gets the empty one
    let r = conv("open 'orders' to f else stop 'no orders'\nread name from f, 'O4' else name = name : '?'\nprint name\n");
    assert!(r.text.contains("name = ''\n"), "{}", r.text);
}
