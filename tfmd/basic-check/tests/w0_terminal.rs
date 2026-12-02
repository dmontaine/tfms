// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! W0, no terminal applications (`shared/w0-no-terminal-names.md`): rows T4 to T8, T14 and T15 on the checker and the converter.

use basic_check::codes::{explain_retired, lookup, LINT_CODES};
use basic_check::convert::convert_source;
use basic_check::{check_source, lint_source, Diagnostic, Options};

fn b0276(src: &str) -> Vec<Diagnostic> {
    check_source("t.bas", src, &Options::default()).into_iter().filter(|d| d.code == "B0276").collect()
}

#[test]
fn t4_every_removed_statement_is_b0276() {
    for s in [
        "input a\n",
        "input a, 5\n",
        "input a upcase\n",
        "input a hidden\n",
        "inputif a\n",
        "inputfield a\n",
        "inputnull '*'\n",
        "inputerr 'x'\n",
        "clearinput\n",
        "data 'y'\n",
        "cleardata\n",
        "prompt '>'\n",
        "keyedit 1\n",
        "keyexit 1\n",
        "keytrap 1\n",
        "bindkey 1, 2\n",
        "screen msgbox 'hello' returning r else null\n",
        "save.screen s\n",
        "restore.screen s\n",
        "echo off\n",
        "break off\n",
        "set.break.handler 'x'\n",
        "remove.break.handler\n",
    ] {
        let ds = b0276(s);
        assert!(!ds.is_empty(), "no B0276 for {:?}", s);
    }
    // the answer names the statement in its own words and the way out
    let d = &b0276("input a\n")[0];
    assert!(d.message.contains("INPUT") && d.message.contains("keyboard input") && d.message.contains("parameter") && d.message.contains("form"), "{}", d.message);
}

#[test]
fn t4_inputtrap_may_add_the_goto_error_but_b0276_is_there() {
    let ds = check_source("t.bas", "inputtrap goto done\ndone:\nprint 1\n", &Options::default());
    assert!(ds.iter().any(|d| d.code == "B0276"), "{:?}", ds.iter().map(|d| d.code).collect::<Vec<_>>());
}

#[test]
fn t5_functions_variables_and_positions_are_b0276() {
    for s in ["x = keyin()\nprint x\n", "x = keyinc()\nprint x\n", "x = keyinr(1)\nprint x\n", "x = keyready()\nprint x\n", "x = keycode()\nprint x\n", "x = terminfo('cols')\nprint x\n"] {
        assert!(!b0276(s).is_empty(), "no B0276 for {:?}", s);
    }
    for s in ["print @crtwide\n", "print @crthigh\n", "print @term.type\n", "print @tty\n", "print @data.pending\n", "print @sys.bell\n"] {
        assert!(!b0276(s).is_empty(), "no B0276 for {:?}", s);
    }
    let d = &b0276("print @(5, 3) : 'x'\n")[0];
    assert!(d.message.contains("a screen position"), "{}", d.message);
    assert!(!b0276("print @(-1)\n").is_empty());
    // the printer pass-through keeps its own code
    let ds = check_source("t.bas", "print @(-23)\n", &Options::default());
    assert!(ds.iter().any(|d| d.code == "B0105"));
}

#[test]
fn print_and_parameters_are_untouched() {
    let ok = "subroutine greet(name)\n   print 'hello ' : name\nend subroutine\n";
    assert!(b0276(ok).is_empty());
    assert!(b0276("print 'plain'\nprint @fm\n").is_empty());
}

#[test]
fn t6_the_old_codes_are_reworded_and_the_retired_ones_say_what_replaced_them() {
    for c in ["B0104", "B0105"] {
        let info = lookup(c).unwrap();
        assert!(!info.explanation.to_lowercase().contains("browser terminal"), "{}: {}", c, info.explanation);
    }
    assert!(!LINT_CODES.iter().any(|c| c.code == "B2010" || c.code == "B2019"));
    assert!(lookup("B2010").is_none() && lookup("B2019").is_none());
    for c in ["B2010", "B2019"] {
        let t = explain_retired(c).expect("retired");
        assert!(t.contains("retired") && t.contains("B0276"), "{}", t);
        let t = basic_check::describe::explain(c).expect("explain");
        assert!(t.contains("B0276"));
    }
    // no lint finding for the old cases any more
    let ds = lint_source("t.bas", "data 'y'\nx = keyin()\n", &Options::default());
    assert!(!ds.iter().any(|d| d.code == "B2010" || d.code == "B2019"));
    // the removed statements' own explain names the code
    let t = basic_check::describe::explain_removed("input").unwrap();
    assert!(t.contains("B0276"), "{}", t);
}

#[test]
fn t7_the_reserved_routine_names_are_free_again() {
    for n in ["show", "run", "clear", "key", "at"] {
        let src = format!("print {n}(1)\nfunction {n}(x) as number\n   return x\nend function\n");
        let ds = check_source("t.bas", &src, &Options::default());
        assert!(!ds.iter().any(|d| d.code == "B0247"), "{}: {:?}", n, ds.iter().map(|d| d.message.clone()).collect::<Vec<_>>());
    }
}

#[test]
fn t14_the_converter_reports_each_terminal_line_and_never_drops_it() {
    let src = "x = 1\nprint @(1, 1) : 'Name'\ninput name\ndata 'y'\nprint name\n";
    let r = convert_source("t.bas", src, &Options::default(), None);
    // nothing was dropped
    for w in ["print @(1, 1)", "input name", "data 'y'"] {
        assert!(r.text.contains(w), "{} was dropped: {}", w, r.text);
    }
    let terminal: Vec<_> = r.reports.iter().filter(|x| x.kind == "terminal").collect();
    for line in [2u32, 3, 4] {
        assert!(terminal.iter().any(|x| x.line == line && x.why.contains("no terminal")), "line {} not reported: {:?}", line, terminal.iter().map(|x| (x.line, x.why.clone())).collect::<Vec<_>>());
    }
    // the screen is said once
    let screen = r.reports.iter().filter(|x| x.why.contains("this program is a screen: rebuild it as a form")).count();
    assert_eq!(screen, 1);
    // a program with no screen position does not say it
    let r = convert_source("t.bas", "input name\nprint name\n", &Options::default(), None);
    assert!(r.reports.iter().any(|x| x.kind == "terminal"));
    assert_eq!(r.reports.iter().filter(|x| x.why.contains("this program is a screen")).count(), 0);
    assert!(r.text.contains("input name"));
}
