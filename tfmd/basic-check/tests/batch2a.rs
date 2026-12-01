// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! BASIC batch 2a: every removed form is a compile error that names its replacement and says that
//! `tfmd basic convert` rewrites it, and the converter rewrites it (or reports it) and the result checks clean.

use basic_check::convert::convert_source;
use basic_check::*;
use basic_syntax::codes::Severity;

/// Names the programs below read, so the only findings are the ones under test.
const HEAD: &str = "a = 1\nb = 2\ns = 'abc'\nt = 'ABC'\nlst = 'x' : fm : 'y'\n";

fn errors(src: &str) -> Vec<Diagnostic> {
    check_source("t.bas", src, &Options::default()).into_iter().filter(|d| d.severity == Severity::Error).collect()
}

fn find<'a>(ds: &'a [Diagnostic], code: &str) -> &'a Diagnostic {
    ds.iter().find(|d| d.code == code).unwrap_or_else(|| panic!("{} not found in {:?}", code, ds.iter().map(|d| (d.code, d.message.clone())).collect::<Vec<_>>()))
}

fn convert(src: &str) -> (String, convert::FileResult) {
    let r = convert_source("t.bas", src, &Options::default(), None);
    (r.text.clone(), r)
}

/// (old statement, code, text the message must contain, text the converted program must contain)
const REMOVED: &[(&str, &str, &str, &str)] = &[
    ("if a eq b then print 1\n", "B0177", "`=`", "if a = b then"),
    ("if a ne b then print 1\n", "B0177", "`<>`", "if a <> b then"),
    ("if a # b then print 1\n", "B0177", "`<>`", "if a <> b then"),
    ("if a >< b then print 1\n", "B0177", "`<>`", "if a <> b then"),
    ("if a lt b then print 1\n", "B0177", "`<`", "if a < b then"),
    ("if a gt b then print 1\n", "B0177", "`>`", "if a > b then"),
    ("if a le b then print 1\n", "B0177", "`<=`", "if a <= b then"),
    ("if a ge b then print 1\n", "B0177", "`>=`", "if a >= b then"),
    ("if a =< b then print 1\n", "B0177", "`<=`", "if a <= b then"),
    ("if a => b then print 1\n", "B0177", "`>=`", "if a >= b then"),
    ("if a #> b then print 1\n", "B0177", "`<=`", "if a <= b then"),
    ("if a #< b then print 1\n", "B0177", "`>=`", "if a >= b then"),
    // (the old `match` spelling no longer has a row here: its rewrite `matches` is itself refused since names stage 3, B0233 naming
    // `matches regex` - `row_134_the_old_match_spelling_is_two_findings` in names_stage3.rs proves both words; this row proves the same
    // thing for another operator spelling inside a longer condition)
    ("if a lt b and b gt a then print 1\n", "B0177", "`<`", "if a < b and b > a then"),
    ("x = a & b\nprint x\n", "B0178", "`and`", "x = a and b"),
    ("x = a ! b\nprint x\n", "B0178", "`or`", "x = a or b"),
    ("x = a andalso b\nprint x\n", "B0178", "`and`", "x = a and b"),
    ("x = a orelse b\nprint x\n", "B0178", "`or`", "x = a or b"),
    ("x = a ^ b\nprint x\n", "B0179", "`**`", "x = a ** b"),
    ("x = s cat t\nprint x\n", "B0180", "`:`", "x = s : t"),
    ("x = s ~= t\nprint x\n", "B0181", "upcase", "x = upcase(s) = upcase(t)"),
    ("x = a 'R2'\nprint x\n", "B0182", "format(x, decimals = 2", "x = format(a, decimals = 2)"),
    // batch 2b: FMT, OCONV, ICONV, @ variables, USE, types
    ("x = fmt(a, 'R2#10')\nprint x\n", "B0199", "decimals", "x = format(a, decimals = 2, width = 10)"),
    ("x = fmt(a, 'L#20')\nprint x\n", "B0199", "decimals", "x = format(a, width = 20, align = 'left')"),
    ("x = fmt(a, 'R2,#12')\nprint x\n", "B0199", "decimals", "x = format(a, decimals = 2, thousands = true, width = 12)"),
    ("x = fmt(a, 'R%6')\nprint x\n", "B0199", "decimals", "x = format(a, width = 6, align = 'right', fill = '0')"),
    ("x = oconv(a, 'MCU')\nprint x\n", "B0198", "upcase", "x = upcase(a)"),
    // a scaled number is an integer only in a $LEGACY_FORMS program (anywhere else it is a stored decimal: see batch2b.rs)
    ("$legacy_forms\nx = oconv(a, 'MD2')\nprint x\n", "B0198", "format", "x = format(a / 100, decimals = 2)"),
    ("$legacy_forms\nx = oconv(a, 'MD2,')\nprint x\n", "B0198", "format", "x = format(a / 100, 'number', decimals = 2)"),
    ("x = oconv(date(), 'D4/')\nprint x\n", "B0198", "format", "x = format(today(), 'date.short')"),
    ("x = oconv(a, 'D4-')\nprint x\n", "B0198", "format", "x = format(iso_date(a), 'MM-DD-YYYY')"),
    ("x = oconv(a, 'G1*2')\nprint x\n", "B0198", "format", "x = field(a, '*', 2, 2)"),
    ("x = iconv(a, 'D')\nprint x\n", "B0198", "parse", "x = day_number(parse(a, 'date'))"),
    ("$legacy_forms\nx = iconv(a, 'MD2')\nprint x\n", "B0198", "parse", "x = (parse(a, 'number(2)') * 100)"),
    ("x = oconv(@date, 'D4/')\nprint x\n", "B0198", "format", "x = format(today(), 'date.short')"),
    ("x = @fm : @vm\nprint x\n", "B0203", "fm", "x = fm : vm"),
    ("x = @date\nprint x\n", "B0203", "today()", "x = today()"),
    ("x = @logname\nprint x\n", "B0203", "session.user", "x = session.user"),
    ("$include keys.h\nprint 1\n", "B0204", "use", "use keys\n"),
    ("local n as string\nn = 'a'\nprint n\n", "B0205", "text", "local n as text"),
    ("local n as decimal(2)\nn = 1.5\nprint n\n", "B0205", "number", "local n as number(2)"),
    ("crt 1\n", "B0183", "print", "print 1"),
    ("display 1\n", "B0183", "print", "print 1"),
    ("print 1 ;* note\n", "B0184", "`//`", "print 1 // note"),
    ("! old comment\nprint 1\n", "B0184", "`*`", "// old comment"),
    ("abort 'no'\n", "B0185", "stop", "stop 'no'"),
    ("begin case\n   case a = 1\n      print 1\n   case 1\n      print 2\nend case\n", "B0187", "CASE ELSE", "case else"),
    ("equate k to 5\nprint k\n", "B0188", "CONST", "const k = 5"),
    ("x = minimum(lst)\nprint x\n", "B0189", "min(", "x = min(lst)"),
    ("x = maximum(lst)\nprint x\n", "B0189", "max(", "x = max(lst)"),
    ("x = length(s)\nprint x\n", "B0189", "len(", "x = len(s)"),
    // (`jparse` is `parse(s, 'json')` now, B0252: the converter takes the old name through both steps)
    ("x = jsonparse(s)\nprint x\n", "B0189", "jparse(", "x = parse(s, 'json')"),
    ("x = getenv(s)\nprint x\n", "B0189", "env(", "x = env(s)"),
    ("x = div(a, b)\nprint x\n", "B0189", "a / b", "x = (a / b)"),
    ("x = pwr(a, b)\nprint x\n", "B0189", "a ** b", "x = (a ** b)"),
    ("x = change(s, 'a', 'z')\nprint x\n", "B0189", "replace(", "x = replace(s, 'a', 'z')"),
    ("x = swap(s, 'a', 'z')\nprint x\n", "B0189", "replace(", "x = replace(s, 'a', 'z')"),
    ("x = replace(lst, 1, 0, 0, 'q')\nprint x\n", "B0189", "replace_at", "x = replace_at(lst, 1, 0, 0, 'q')"),
    ("x = extract(lst, 2, 0, 0)\nprint x\n", "B0191", "<f, v, sv>", "x = lst<2>"),
    ("x = s[1, 2]\nprint x\n", "B0191", "left(", "x = left(s, 2)"),
    ("x = s[2, 1]\nprint x\n", "B0191", "mid(", "x = mid(s, 2, 1)"),
    ("x = s[2]\nprint x\n", "B0191", "right(", "x = right(s, 2)"),
    ("x = s[',', 1, 1]\nprint x\n", "B0191", "field(", "x = field(s, ',', 1, 1)"),
    ("locate 'x' in lst setting p then print p else null\n", "B0190", "find(", "p = find(lst, 'x')\nif p <> 0 then print p else null"),
    ("locate 'x' in lst by 'AL' setting p else lst<p> = 'x'\n", "B0190", "insert_sorted", "p = insert_at(lst, 'x', 'code')\nif find(lst, 'x') <> 0"),
];

#[test]
fn every_removed_form_is_a_loud_error_and_the_converter_rewrites_it() {
    for (old, code, names, expect) in REMOVED {
        let src = format!("{}{}", HEAD, old);
        let ds = errors(&src);
        let d = find(&ds, code);
        assert!(d.message.contains(names) || d.fix.as_ref().is_some_and(|f| f.description.contains(names)) || d.message.to_lowercase().contains(&names.to_lowercase()), "{}: the message does not name {:?}: {}", code, names, d.message);
        let (text, r) = convert(&src);
        assert!(text.contains(expect), "{:?} was not rewritten to {:?}:\n{}", old, expect, text);
        assert!(r.reports.iter().all(|x| x.code != *code), "{:?} was reported as well as rewritten: {:?}", old, r.reports);
        let after = errors(&text);
        assert!(after.is_empty(), "the converted program has errors for {:?}: {:?}\n{}", old, after.iter().map(|d| (d.code, d.message.clone())).collect::<Vec<_>>(), text);
        // and it does not change again
        let again = convert(&text);
        assert_eq!(again.0, text, "the converter is not idempotent on {:?}", old);
    }
}

#[test]
fn the_messages_say_that_convert_rewrites_them() {
    for (old, code, _, _) in REMOVED {
        let ds = errors(&format!("{}{}", HEAD, old));
        let d = find(&ds, code);
        assert!(d.message.contains("convert") || d.fix.is_some(), "{}: {}", code, d.message);
    }
}

#[test]
fn what_cannot_be_rewritten_with_certainty_is_reported_and_left_alone() {
    let cases: &[(&str, &str)] = &[
        ("chain 'prog'\n", "B0186"),
        ("enter prog\n", "B0186"),
        ("x = sortl(lst)\nprint x\n", "B0189"),
        ("goto done\ndone:\nprint 1\n", "B0174"),
        ("x = s[',', 1, *]\nprint x\n", "B0191"),
        ("equate k to a\nprint k\n", "B0188"),
        ("print 1\nheading 'h'\ncrt 2\n", "B0183"),
        ("locate 'x' in lst setting p else null\nprint p\n", "B0190"),
        ("x = s ~= upcase(t)\nprint x\n", "B0181"),
    ];
    for (old, code) in cases {
        let src = format!("{}{}", HEAD, old);
        let (text, r) = convert(&src);
        assert!(r.reports.iter().any(|x| x.code == *code && !x.why.is_empty()), "{:?} was not reported as {}: {:?}", old, code, r.reports);
        assert!(errors(&text).iter().any(|d| d.code == *code), "{:?}: the old form is gone but was reported", old);
    }
}

#[test]
fn goto_is_an_error_naming_local_subroutine_and_loop() {
    let ds = errors("goto done\ndone:\nprint 1\nend\n");
    let d = find(&ds, "B0174");
    assert!(d.message.contains("LOCAL SUBROUTINE") && d.message.contains("LOOP"), "{}", d.message);
    assert!(ds.iter().any(|d| d.code == "B0176"), "the label is an error too");
    // GO TO is the same statement
    assert!(errors("go to done\ndone:\nprint 1\n").iter().any(|d| d.code == "B0174"));
    // ON ... GOTO and RETURN TO
    assert!(errors("a = 1\non a goto one, two\none:\ntwo:\nprint 1\n").iter().any(|d| d.code == "B0174"));
}

#[test]
fn a_gosub_block_becomes_a_local_subroutine() {
    let src = "n = 0\ngosub bump\ngosub bump\nprint n\nstop\nbump:\n   n += 1\n   return\nend\n";
    assert!(errors(src).iter().any(|d| d.code == "B0175" && d.message.contains("LOCAL SUBROUTINE")));
    let (text, r) = convert(src);
    assert!(r.reports.is_empty(), "{:?}", r.reports);
    // the block becomes a `local subroutine` and that is written the one way (names stage 4): no `local`, the program's names it uses in
    // a `shared` line, closed by `end subroutine`
    assert!(text.contains("call bump") && text.contains("subroutine bump") && !text.contains("local") && text.contains("shared n") && text.contains("end subroutine") && !text.contains("gosub") && !text.contains("bump:"), "{}", text);
    assert!(errors(&text).is_empty(), "{:?}\n{}", errors(&text).iter().map(|d| d.message.clone()).collect::<Vec<_>>(), text);
}

#[test]
fn on_gosub_becomes_a_case_that_calls_each() {
    let src = "k = 2\non k gosub one, two, three\nstop\none:\n   print 1\n   return\ntwo:\n   print 2\n   return\nthree:\n   print 3\n   return\nend\n";
    let (text, r) = convert(src);
    assert!(r.reports.is_empty(), "{:?}", r.reports);
    assert!(text.contains("begin case k") && text.contains("call one") && text.contains("call three") && text.contains("case is <= 1") && text.contains("case is >= 3"), "{}", text);
    assert!(errors(&text).is_empty(), "{}", text);
    // with an ELSE the out-of-range value goes to it
    let src = "k = 2\non k gosub one, two else print 0\nstop\none:\n   print 1\n   return\ntwo:\n   print 2\n   return\nend\n";
    let (text, _) = convert(src);
    assert!(text.contains("case else") && text.contains("print 0") && text.contains("case 1"), "{}", text);
    assert!(errors(&text).is_empty(), "{}", text);
}

#[test]
fn gosub_cases_the_converter_leaves_to_a_person() {
    // the code above runs on into the label (names stage 7): the block is entered by falling through as well as by GOSUB, so the
    // fall-through is written out - `call` and the `return` that ended the program there - and the block is a subroutine
    let (t, r) = convert("print 1\ngosub p\np:\n   print 2\n   return\nend\n");
    assert!(r.reports.is_empty(), "{:?}", r.reports);
    assert!(t.contains("call p\nreturn\n\nsubroutine p"), "{}", t);
    // also reached by a GOTO
    let (_, r) = convert("gosub p\ngoto p\nstop\np:\n   print 2\n   return\nend\n");
    assert!(r.reports.iter().any(|x| x.why.contains("GOTO")), "{:?}", r.reports);
    // RETURN TO
    let (_, r) = convert("gosub p\nstop\nq:\nprint 3\np:\n   return to q\nend\n");
    assert!(r.reports.iter().any(|x| x.code == "B0174"), "{:?}", r.reports);
}

#[test]
fn a_label_nothing_jumps_to_is_removed() {
    let (text, r) = convert("print 1\nnowhere:\nprint 2\nend\n");
    assert!(r.reports.is_empty() && !text.contains("nowhere"), "{}", text);
    assert!(errors("print 1\nnowhere:\nprint 2\n").iter().any(|d| d.code == "B0176"));
}

#[test]
fn a_gosub_with_arguments_is_a_call() {
    let src = "x = 1\ngosub twice(x)\nprint x\nend\nlocal subroutine twice(n)\n   n = n * 2\n   return\nend\n";
    let (text, r) = convert(src);
    assert!(r.reports.is_empty() && text.contains("call twice(x)"), "{}", text);
    assert!(errors(&text).is_empty());
}

#[test]
fn double_slash_is_a_comment_and_a_division_looking_one_warns() {
    let ds = check_source("t.bas", "x = 4\ny = x // 2\nprint y\n", &Options::default());
    let d = find(&ds, "B0192");
    assert_eq!(d.severity, Severity::Warning);
    assert!(d.message.contains("idiv"));
    // an ordinary comment is quiet, and the COMMON // block is still a block
    let ds = check_source("t.bas", "x = 4 // the count\nprint x\n", &Options::default());
    assert!(!ds.iter().any(|d| d.code == "B0192"));
}

#[test]
fn trailing_comments_are_written_with_double_slash_by_the_formatter() {
    let out = format_source("t.bas", "x = 1 // a note\nprint x\n").unwrap();
    assert_eq!(out, "x = 1 // a note\nprint x\n");
    let out = format_source("t.bas", "x = 1 ;* old\nprint x\n").unwrap();
    assert_eq!(out, "x = 1 // old\nprint x\n");
}

#[test]
fn new_compile_time_checks() {
    // a duplicate CASE value
    let ds = errors("x = 1\nbegin case x\n   case 1\n      print 1\n   case 1, 2\n      print 2\nend case\n");
    assert!(ds.iter().any(|d| d.code == "B0193"));
    // code after RETURN (a warning)
    let ds = check_source("t.bas", "subroutine s\nreturn\nprint 1\nend\n", &Options::default());
    assert_eq!(find(&ds, "B0194").severity, Severity::Warning);
    // a function that can end without RETURN; one that returns on every path is fine
    assert!(errors("x = f(1)\nprint x\nend\nlocal function f(a)\n   if a then return 1\nend\n").iter().any(|d| d.code == "B0195"));
    assert!(!errors("x = f(1)\nprint x\nend\nlocal function f(a)\n   if a then return 1 else return 2\nend\n").iter().any(|d| d.code == "B0195"));
    // a constant condition, and the FOR variable assigned in its loop (warnings)
    let ds = check_source("t.bas", "if 1 then print 1\nfor i = 1 to 3\n   i = 5\nnext i\n", &Options::default());
    assert_eq!(find(&ds, "B0196").severity, Severity::Warning);
    assert_eq!(find(&ds, "B0197").severity, Severity::Warning);
    // a call with too many arguments of a routine of the file
    let ds = errors("call f(1, 2)\nend\nlocal subroutine f(a)\n   return\nend\n");
    assert!(ds.iter().any(|d| d.code == "B0167" && d.message.contains("at most 1")), "{:?}", ds.iter().map(|d| d.message.clone()).collect::<Vec<_>>());
}

#[test]
fn between_and_in_parse_and_check() {
    let src = "x = 5\nif x between 1 and 9 then print 'in'\nif x not between 1 and 3 then print 'out'\nif x in (1, 5, 9) then print 'one of'\nif x not in lst then print 'none'\nlst = 'a'\nend\n";
    assert!(errors(src).is_empty(), "{:?}", errors(src).iter().map(|d| d.message.clone()).collect::<Vec<_>>());
    // the words stay statement words in their statements
    assert!(errors("s = 'a'\nfor each v in s\n   print v\nnext v\nend\n").is_empty());
}

#[test]
fn diagnostics_have_the_terminal_form_and_a_help_member() {
    let src = "x = 1\ncrt x\n";
    let ds = check_source("t.bas", src, &Options::default());
    let d = ds.iter().find(|d| d.code == "B0183").unwrap();
    let text = d.render(src);
    assert!(text.starts_with("error[B0183]: CRT is removed"), "{}", text);
    assert!(text.contains("--> t.bas:2:1") && text.contains("2 | crt x") && text.contains("  | ^^^") && text.contains("help: write print"), "{}", text);
    let j = diagnostics_json(&ds);
    assert!(j.contains("\"help\": \"write print\""), "{}", j);
    // did you mean for a function name
    let ds = check_source("t.bas", "x = lenn('a')\nprint x\n", &Options::default());
    assert!(find(&ds, "B0117").message.contains("did you mean LEN"), "{:?}", ds.iter().map(|d| d.message.clone()).collect::<Vec<_>>());
}

#[test]
fn describe_marks_what_runs_what_is_not_yet_there_and_what_is_removed() {
    let j = describe::describe_json().pretty();
    assert!(j.contains("\"status\": \"removed\"") && j.contains("\"status\": \"runs\"") && j.contains("\"status\": \"not_yet_available\""));
    // explain works for every code of the batch
    for c in ["B0174", "B0175", "B0176", "B0177", "B0178", "B0179", "B0180", "B0181", "B0182", "B0183", "B0184", "B0185", "B0186", "B0187", "B0188", "B0189", "B0190", "B0191", "B0192", "B0193", "B0194", "B0195", "B0196", "B0197"] {
        let t = describe::explain(c).unwrap_or_else(|| panic!("no explanation for {}", c));
        assert!(t.contains("Example that produces it") && t.contains("Corrected"), "{}", t);
    }
    // a removed statement is explained by name
    assert!(describe::explain_removed("crt").unwrap().contains("print"));
    // the statements that stay are not marked removed
    let status = |n: &str| basic_syntax::tables::statement_status(n);
    assert_eq!((status("print"), status("crt"), status("goto"), status("printer")), ("runs", "removed", "removed", "not_yet_available"));
    let f = |n: &str| basic_syntax::tables::function_status(n);
    assert_eq!((f("left"), f("minimum"), f("find"), f("pyrun")), ("runs", "removed", "runs", "not_yet_available"));
}

#[test]
fn convert_reports_an_and_whose_right_side_calls_a_function() {
    let src = "a = 1\nif a and f(a) then print 1\nend\nlocal function f(x)\n   print 'side effect'\n   return 1\nend\n";
    let (_, r) = convert(src);
    assert!(r.reports.iter().any(|x| x.kind == "short-circuit" && x.why.contains("F")), "{:?}", r.reports);
    // plain variables and operators are unchanged in meaning: no report
    let (_, r) = convert("a = 1\nb = 2\nif a and b = 2 then print 1\n");
    assert!(r.reports.is_empty(), "{:?}", r.reports);
}
