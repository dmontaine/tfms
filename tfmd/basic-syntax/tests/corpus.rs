// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Constructs the project's own BASIC uses (one minimal example of our own each), and the whole
//! corpus under `ours/` parsing with zero syntax errors.

use basic_syntax::*;

fn ok(src: &str) {
    let p = parse(src);
    assert!(p.errors.is_empty(), "errors {:?} in:\n{}", p.errors, src);
    let text = format_program(&p.program);
    let q = parse(&text);
    assert!(q.errors.is_empty(), "formatted text has errors {:?}:\n{}", q.errors, text);
    assert_eq!(p.program, q.program, "tree changed by formatting:\n{}", text);
}

#[test]
fn catalogue_routine_names_start_with_bang_underscore_or_dollar() {
    ok("call !sort(a, b, 'A')\ncall $region(x)\ncall _helper(x)\n");
    ok("function !child(n)\nreturn n\nend\n");
    ok("subroutine !svc(a, b)\nreturn\nend\n");
    // `!` elsewhere is still OR
    ok("x = a ! b\n");
}

#[test]
fn statements_named_like_variables_assign() {
    ok("status = 0\ndata = ''\nstatus = os.error()\npage<1, -1> = 'text'\non = 1\nif on # '' then print 1\nif on and a then print 2\n");
    ok("before = arg<1>\nif before = '' or before > n then before = n\nby = 3\n");
    ok("x = not(on)\ny = (a # '' or on # '' or off # '')\ncall !pins(@who, on, its)\n");
}

#[test]
fn newer_statements() {
    ok("void ospath(p, 1)\nset.status 0\nmark.mapping f, off\nmark.mapping f, on\n");
    ok("status st from f then null else st = ''\n");
    ok("create f else null\ncreate g else made = @false\n");
    ok("create.file p dynamic flags 5 on error null\ncreate.file d directory on error\n   print 'x'\nend\n");
    ok("selectleft idx from f setting k to 10\nselectright idx from f setting k to 10\n");
    ok("set.trigger a, b, fileinfo(c, 1)\ncsv.mode system(1043), d, q, e\n");
    ok("o->main\no->run\nobj->close(n)\n");
}

#[test]
fn clauses_on_statements_that_take_only_on_error() {
    ok("weofseq f on error\n   why = 'io'\n   info<6> = status()\nend\nif why # '' then return\n");
    ok("close f on error null\n");
}

#[test]
fn loop_conditions_and_bodies() {
    ok("loop while q > 1 and t[q - 1, 1] = ' ' do q -= 1 repeat\n");
    ok("loop\n   readseq line from f else\n      return 0\n   end\nuntil trim(line) # '' repeat\n");
}

#[test]
fn operator_words_as_variable_names_in_operand_position() {
    ok("execute 'cmd' capturing lt\nexecute 'x' : o trapping aborts capturing lt\n");
}

#[test]
fn trailing_comma_continues_across_a_comment() {
    ok("common /$blk/ a,        ;* first\n              b(5),     ;* second\n              c         ;* third\nprint a\n");
}

#[test]
fn the_whole_corpus_parses_with_no_syntax_errors() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cleanroom/../ours");
    let root = if root.exists() { root } else { std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ours") };
    if !root.exists() {
        eprintln!("no corpus at {:?}: skipped", root);
        return;
    }
    let mut files = Vec::new();
    for sub in ["basic", "syscom"] {
        if let Ok(rd) = std::fs::read_dir(root.join(sub)) {
            for e in rd.flatten() {
                let ext = e.path().extension().map(|x| x.to_string_lossy().to_ascii_lowercase());
                // client-library headers in other languages (.php, .cs ...) sit beside the include records
                if e.path().is_file() && (ext.is_none() || matches!(ext.as_deref(), Some("h" | "inc" | "bas"))) {
                    files.push(e.path());
                }
            }
        }
    }
    let mut bad: Vec<String> = Vec::new();
    let mut n = 0;
    for f in files {
        let Ok(bytes) = std::fs::read(&f) else { continue };
        if bytes.contains(&0) {
            continue;
        }
        n += 1;
        // (the owner's programs are MultiValue: read as an old program, a line-leading `else` continues the statement above it)
        let p = basic_syntax::parse_old(&String::from_utf8_lossy(&bytes));
        for e in &p.errors {
            bad.push(format!("{}:{}:{} {} {}", f.display(), e.span.line, e.span.col, e.code, e.message));
        }
    }
    assert!(bad.is_empty(), "{} file(s) read, syntax errors:\n{}", n, bad.join("\n"));
}
