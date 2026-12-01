// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! BASIC batch 2b (the part that needs no storage step) at run time: `format` and `parse` with their named formats,
//! patterns and options, Invalid values, the named values, `use`, the one type vocabulary, and the two defects the
//! verifier found (FOR EACH over a list value; the decimals of a mask).  Expected outputs are written by hand.
mod common;
use basic_check::Project;
use basic_compile::{compile, CompileOptions, Deployment};
use basic_vm::*;
use common::*;
use std::sync::Arc;

#[test]
fn parse_reads_what_a_person_typed_and_format_writes_what_a_person_reads() {
    let src = "d = parse('11/23/2026', 'date')\nprint d\nprint format(d, 'date.short')\nprint format(d, 'date.long')\nprint format(d, 'date.iso')\n\
               t = parse('3:05 PM', 'time')\nprint t\nprint format(t, 'time.short')\nprint format(t, 'time.iso')\n\
               dt = parse('11/23/2026 3:05 PM', 'datetime')\nprint dt\nprint format(dt, 'datetime.short')\nprint format(dt, 'datetime.iso')\n\
               print parse('2026-11-23', 'date')\nprint parse('23 Nov 2026', 'date')\nprint parse('November 23, 2026', 'date')\n";
    assert_eq!(
        out(src),
        // a parsed date, time and datetime are the stored digits; format writes them for a person
        "20261123\n11/23/2026\nNovember 23, 2026\n2026-11-23\n15050000\n3:05 PM\n15:05:00\n2026112315050000\n11/23/2026 3:05 PM\n2026-11-23T15:05:00\n20261123\n20261123\n20261123\n"
    );
}

#[test]
fn numbers_are_parsed_in_the_stored_form_and_formatted_by_name_and_options() {
    let src = "m = parse('$1,234.50', 'number(2)', 'money')\nprint m\nprint format(m, 'money')\nprint format(m, 'number')\nprint format(m)\nprint format(m, thousands = true)\n\
               print format(0.255, 'percent')\nprint parse('25%', 'number', 'percent')\nprint format(1234.5, 'number', decimals = 2)\n\
               print format(-1234.5, 'money', negative = 'parentheses')\nprint format(1234.5, decimals = 1, currency = true, thousands = true)\n\
               print format(60, decimals = 2)\nprint parse('7', 'integer')\nprint parse('yes', 'boolean'):parse('off', 'boolean')\n";
    assert_eq!(out(src), "1234.50\n$1,234.50\n1,234.50\n1234.50\n1,234.50\n25.5%\n0.25\n1,234.50\n($1,234.50)\n$1,234.5\n60.00\n7\n10\n");
}

#[test]
fn width_align_and_fill_make_a_fixed_width_column() {
    let src = "print '[':format(60, decimals = 2, width = 8):']'\nprint '[':format('ab', width = 5):']'\nprint '[':format('ab', width = 5, align = 'right'):']'\n\
               print '[':format('ab', width = 6, align = 'center'):']'\nprint '[':format(7, width = 4, fill = '0'):']'\nprint '[':format(-5, width = 6, fill = '0'):']'\n\
               print '[':format(60, decimals = 2, width = 5):']'\nprint '[':format('abcdef', width = 3):']'\n";
    assert_eq!(out(src), "[   60.00]\n[ab   ]\n[   ab]\n[  ab  ]\n[0007]\n[-00005]\n[60.00]\n[abc]\n");
}

#[test]
fn the_decimals_of_a_mask_apply_with_or_without_a_width() {
    // the verifier's defect: fmt(60, 'R2') printed 60; it is format(60, decimals = 2), and the converter writes it so
    assert_eq!(out("print format(60, decimals = 2)\nprint format(60, decimals = 2, width = 8)\n"), "60.00\n   60.00\n");
    let src = "x = 60\nprint fmt(x, 'R2')\nprint fmt(x, 'R2#8')\nprint fmt('ab', 'L#5'):'|'\n";
    assert_eq!(out(&modern(src)), "60.00\n   60.00\nab   |\n");
    assert_eq!(basic_vm::format_value("60", "R2").unwrap(), "60.00");
}

#[test]
fn a_date_pattern_is_readable_with_names_from_the_locale() {
    let src = "d = parse('2026-11-23', 'date')\nprint format(d, 'yyyy-mm-dd')\nprint format(d, 'dd/mm/yyyy')\nprint format(d, 'dddd, mmmm d, yyyy')\nprint format(d, 'ddd mmm dd yy')\n\
               dt = parse('2026-11-23T09:07:05', 'datetime')\nprint format(dt, 'dd/mm/yyyy hh:mm')\nprint format(dt, 'hh:mi:ss')\nprint format(dt, 'yyyy-mm-dd hh:mi')\n\
               print parse('23/11/2026', 'date', 'dd/mm/yyyy')\nprint parse('9:07', 'time', 'hh:mm')\n";
    assert_eq!(out(src), "2026-11-23\n23/11/2026\nMonday, November 23, 2026\nMon Nov 23 26\n23/11/2026 09:07\n09:07:05\n2026-11-23 09:07\n20261123\n09070000\n");
}

#[test]
fn a_value_that_does_not_fit_is_invalid_keeps_its_text_and_propagates() {
    let src = "x = parse('11/12/26', 'date')\nprint is.invalid(x):is.invalid('a')\nprint original(x)\nprint x\nprint (x + 1)\nprint x : 'a'\nprint date.add(x, 3)\nprint len(x)\n\
               print (x = x):(x <> x):(x < 5):(x > 5):(x between 1 and 9):(x in (1, 2))\nprint not (x = x)\nprint format(x)\nprint '[':format(x, width = 20):']'\n\
               total = 5\ntotal = total + x\nprint total\nprint is.invalid(total)\nif x then print 'yes' else print 'no'\nif x = x then print 'same' else print 'never matches'\n";
    let r = run(src);
    assert!(matches!(r.result, Ok(Outcome::Finished)), "{:?}", r.result);
    assert_eq!(
        r.out,
        "10\n11/12/26\n<invalid: 11/12/26>\n<invalid: 11/12/26>\n11/12/26a\n<invalid: 11/12/26>\n<invalid: 11/12/26>\n000000\n1\n<invalid: 11/12/26>\n[<invalid: 11/12/26> ]\n<invalid: 11/12/26>\n1\nno\nnever matches\n"
    );
    assert_eq!(r.vm.invalid_counts(), InvalidCounts { read: 0, made: 5, written: 0 });
    // (made counts each operation that produces an Invalid value: the parse, then `x + 1`, `date.add(x, 3)`, `len(x)` and `total + x`)
}

#[test]
fn text_that_cannot_be_parsed_is_invalid_for_every_kind_and_empty_text_stays_empty() {
    let src = "print is.invalid(parse('13/45/2026', 'date'))\nprint is.invalid(parse('25:00', 'time'))\nprint is.invalid(parse('12.345', 'number(2)'))\nprint is.invalid(parse('12.5', 'integer'))\n\
               print is.invalid(parse('maybe', 'boolean'))\nprint is.invalid(parse('{bad', 'json'))\nprint is.invalid(parse('1,23', 'number'))\nprint is.invalid(parse('', 'date'))\nprint '[':parse('', 'number'):']'\n";
    let r = run(src);
    assert_eq!(r.out, "1\n1\n1\n1\n1\n1\n1\n0\n[]\n");
    assert_eq!(r.vm.invalid_counts().made, 7);
}

#[test]
fn an_invalid_value_goes_into_a_typed_variable_and_a_typed_variable_still_refuses_a_wrong_kind() {
    assert_eq!(out("local d as date\nd = parse('nope', 'date')\nprint is.invalid(d)\n"), "1\n");
    let e = fails("local d as date\nd = 'nope'\n");
    assert_eq!(e.code, "sys.program.datatype.mismatch");
    // arithmetic on a date where the kind is known stays a mistake of the program
    assert_eq!(fails("d = parse('2026-11-23', 'date')\nx = d + 1\n").code, "value.wrong_kind");
}

#[test]
fn for_each_over_a_list_value_gives_each_element_in_turn() {
    // the verifier's defect: `for each v in list` gave the whole list once
    assert_eq!(out("l = ['a', 'b', 'c']\nfor each v in l\n   print v\nnext v\n"), "a\nb\nc\n");
    assert_eq!(out("l = list(1, 2, 3)\ns = 0\nfor each v in l\n   s = s + v\nnext v\nprint s\n"), "6\n");
    assert_eq!(out("l = [['x', 'y'], ['z']]\nfor each v in l\n   print count(v)\nnext v\n"), "2\n1\n");
    // a dynamic array and the pair form still work
    assert_eq!(out("d = 'p' : fm : 'q'\nfor each v in d\n   print v\nnext v\n"), "p\nq\n");
    assert_eq!(out("l = ['a', 'b']\nfor each i, v in l\n   print i:v\nnext i\n"), "1a\n2b\n");
}

#[test]
fn the_marks_and_the_named_values_stand_where_the_at_variables_did() {
    assert_eq!(out("print (fm = char(29)):(vm = char(30)):(sm = char(31)):(tm = char(26))\nprint true:false\n"), "1111\n10\n");
    assert_eq!(out("print today()\nprint session.language\nprint '[':session.user:']'\nprint '[':session.database:']'\n"), "20261123\nen\n[]\n[]\n");
    // a host sets the session values
    let prog = build("print session.user:' ':session.database:' ':session.language\n");
    let mut vm = Vm::new(cfg(), Arc::new(Deployment::new()), prog, vec![]);
    let buf = SharedBuffer::new();
    vm.set_output(Box::new(buf.clone()));
    let mut s = SessionState::default();
    s.lists = vec![None; 11];
    s.at_vars.insert("session.user".into(), "ann".into());
    s.at_vars.insert("session.database".into(), "main".into());
    vm.set_session(s);
    vm.run().unwrap();
    assert_eq!(buf.text(), "ann main en\n");
    // the old spellings are compile errors that name the new form
    for (old, new) in [("x = @fm\n", "fm"), ("x = @date\n", "today()"), ("x = @logname\n", "session.user"), ("x = @year4\n", "year(today())")] {
        let e = compile_err(old);
        assert!(e.iter().any(|m| m.starts_with("B0203") && m.contains(new)), "{} -> {:?}", old, e);
    }
    assert!(compile_err("fm = 1\nprint fm\n").iter().any(|m| m.starts_with("B0206")));
    assert!(compile_err("session.user = 'x'\n").iter().any(|m| m.starts_with("B0206")));
}

#[test]
fn use_makes_a_modules_procedures_and_constants_callable() {
    let dir = std::env::temp_dir().join(format!("tfmd-2b-{}-use", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("pricing.bas"), "const vat = 0.2\nlocal function gross(net)\n   return net * (1 + vat)\nend\nlocal subroutine banner(t)\n   print '== ':t\n   return\nend\n").unwrap();
    let main = "use pricing\ncall banner('prices')\nprint gross(10)\nprint vat\nend\n";
    let mpath = dir.join("main_prog.bas");
    std::fs::write(&mpath, main).unwrap();
    let mut o = CompileOptions::default();
    o.check.project = Project::new(Some(dir.clone()));
    o.check.path = Some(mpath.clone());
    let prog = match compile(&mpath.to_string_lossy(), main, &o) {
        Ok(c) => Arc::new(c.program),
        Err(ds) => panic!("{:?}", ds.iter().map(|d| d.text()).collect::<Vec<_>>()),
    };
    let mut vm = Vm::new(cfg(), Arc::new(Deployment::new()), prog, vec![]);
    let buf = SharedBuffer::new();
    vm.set_output(Box::new(buf.clone()));
    vm.run().unwrap();
    assert_eq!(buf.text(), "== prices\n12\n0.2\n");
    // a module written as a function file: its function and its constant are both callable
    std::fs::write(dir.join("taxed.bas"), "const vat = 20\nfunction with_vat(x) as number pure\n   return x * (100 + vat) / 100\nend function\n").unwrap();
    let main2 = "use taxed\nprint with_vat(100)\nprint vat\nend\n";
    let prog = match compile(&mpath.to_string_lossy(), main2, &o) {
        Ok(c) => Arc::new(c.program),
        Err(ds) => panic!("{:?}", ds.iter().map(|d| d.text()).collect::<Vec<_>>()),
    };
    let mut vm = Vm::new(cfg(), Arc::new(Deployment::new()), prog, vec![]);
    let buf = SharedBuffer::new();
    vm.set_output(Box::new(buf.clone()));
    vm.run().unwrap();
    assert_eq!(buf.text(), "120\n20\n");
    // $include is removed: a compile error naming use
    let e = match compile(&mpath.to_string_lossy(), "$include pricing\nprint vat\n", &o) {
        Ok(_) => panic!("expected an error"),
        Err(ds) => ds.iter().map(|d| format!("{}: {}", d.code, d.message)).collect::<Vec<_>>(),
    };
    assert!(e.iter().any(|m| m.starts_with("B0204") && m.contains("USE pricing")), "{:?}", e);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_local_subroutine_returns_to_its_caller_at_its_closing_end() {
    // it used to end the whole run: the closing END of a routine is a return
    let src = "call b('x')\nprint 'after'\nprint g(2)\ncall b('y')\nend\nlocal function g(n)\n   return n * 2\nend\nlocal subroutine b(t)\n   print t\nend\n";
    assert_eq!(out(src), "x\nafter\n4\ny\n");
}

#[test]
fn one_type_vocabulary_serves_locals_parameters_and_api_subroutines() {
    assert_eq!(out("local t as text = 'a'\nlocal n as number = 1.5\nlocal p as number(2) = 3\nlocal i as integer = 4\nlocal b as boolean = true\nprint t:' ':n:' ':p:' ':i:' ':b\n"), "a 1.5 3.00 4 1\n");
    assert_eq!(out("local dt as datetime = '2026-11-23T10:30:00'\nprint dt\nprint format(dt, 'dd/mm/yyyy hh:mm')\n"), "2026112310300000\n23/11/2026 10:30\n");
    let e = fails("local n as number(2)\nn = 1.234\n");
    assert!(e.message.contains("N ") && e.message.contains("2 decimal places"), "{}", e.message);
    let e = fails("local d as datetime\nd = '2026-11-23'\n");
    assert!(e.message.contains("DATETIME"), "{}", e.message);
    for old in ["local x as string\n", "local x as decimal(2)\n", "subroutine s(a as list) api\nreturn\nend\n"] {
        assert!(compile_err(old).iter().any(|m| m.starts_with("B0205")), "{}", old);
    }
}

#[test]
fn removed_forms_are_compile_errors_that_name_format_and_parse() {
    for (src, code, names) in [
        ("x = oconv(5, 'MD2')\n", "B0198", "format"),
        ("x = iconv('a', 'D')\n", "B0198", "parse"),
        ("x = fmt(5, 'R2')\n", "B0199", "decimals"),
        ("x = 5 'R2'\n", "B0182", "decimals"),
        ("x = format(5, 'mony')\n", "B0200", "money"),
        ("x = format(5, decimls = 2)\n", "B0200", "decimals"),
        ("x = format(5, align = 'middle')\n", "B0200", "alignment"),
        ("x = format(5, negative = 'brackets')\n", "B0200", "parentheses"),
        ("x = format(5, fill = 'ab')\n", "B0200", "one character"),
        ("x = format(5, mask = 'R2')\n", "B0200", "not an option"),
        ("x = parse('a', 'dat')\n", "B0200", "kinds"),
    ] {
        let e = compile_err(src);
        assert!(e.iter().any(|m| m.starts_with(code) && m.contains(names)), "{} -> {:?}", src, e);
    }
    // a run-time mistake: a format of the wrong kind for a typed value
    assert_eq!(fails("d = parse('2026-11-23', 'date')\nprint format(d, 'money')\n").code, "sys.format.invalid");
}

#[test]
fn the_run_reports_how_many_invalid_values_it_met() {
    let r = run("a = parse('x', 'date')\nb = parse('y', 'number')\nc = parse('2026-01-01', 'date')\nprint is.invalid(a):is.invalid(b):is.invalid(c)\n");
    assert_eq!(r.out, "110\n");
    assert_eq!(r.vm.invalid_counts(), InvalidCounts { read: 0, made: 2, written: 0 });
    assert_eq!(r.vm.invalid_counts().total(), 2);
}
