// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! The language against the measured examples of basic-describe (tests are named by section).
mod common;
use basic_vm::*;
use common::*;

// ---- 3.1 precedence and operators
#[test]
fn s3_1_arithmetic() {
    assert_eq!(out("print 10/4\nprint (0-7)/2\nprint idiv(7, 2)\nprint idiv(0-7, 2)\nprint 1:2+3\n"), "2.5\n-3.5\n3\n-3\n15\n");
    assert_eq!(out("print (2**3)**2\n"), "64\n", "a grouped power chain");
}

#[test]
fn s3_1_power_chain_and_mixed_logic_are_compile_errors() {
    assert!(compile_err("print 2**3**2\n").iter().any(|e| e.starts_with("B0121")), "** chain");
    assert!(compile_err("x = 1 or 0 and 0\nprint x\n").iter().any(|e| e.starts_with("B0120")), "and / or mixed");
    assert!(compile_err("print -2**2\n").iter().any(|e| e.starts_with("B0122")), "unary minus with **");
}

#[test]
fn s3_1_comparisons_measured() {
    assert_eq!(out("print '10' < '9'\nprint '1.0' = '1'\nprint '' = 0\nprint ' 1' = '1'\nprint '1e2' = 100\n"), "0\n1\n0\n0\n0\n");
    assert_eq!(out("print 'ABC' ~= 'abc'\nprint not('0.0')\nprint (1 and 'x')\n"), "1\n1\n1\n");
}

#[test]
fn s3_1_and_stops_at_the_first_answer_as_andalso_did() {
    let src = "n = 0\ndeffun bump() local\ny = (0 and bump())\nprint n\nz = (0 andalso bump())\nprint n\nlocal function bump()\n   n = n + 1\n   return 1\nend\n";
    assert_eq!(out(src), "0\n0\n", "AND and OR (and the converted ANDALSO) work out the right side only when it can change the answer");
}

#[test]
fn s3_5_assignment_forms() {
    assert_eq!(out("x = 5\nprint x\nx += 2\nprint x\nx *= 3\nprint x\nx -= 1\nprint x\nx /= 4\nprint x\nx := 'z'\nprint x\n"), "5\n7\n21\n20\n5\n5z\n");
}

#[test]
fn s3_2_field_and_substring_references() {
    let src = "a = 'one':@fm:'two':@vm:'three':@fm:'four'\nprint a<2>\nprint a<2,2>\nprint a<1>[1,2]\ns = 'a,b,c,d'\nprint s[',',2,2]\nprint s[3]\nprint s[2,3]\n";
    assert_eq!(out(src), "two\u{1e}three\nthree\non\nb,c\nc,d\n,b,\n");
}

#[test]
fn s3_2_field_assignment_and_substring_overlay() {
    let src = "a = ''\na<2> = 'b'\na<1,2> = 'x'\nprint oconv(a, 'MCU')\ns = 'abcdef'\ns[2,2] = 'XY'\nprint s\ns[2] = '99'\nprint s\n";
    assert_eq!(out(src), "\u{1e}X\u{1d}B\naXYdef\naXYd99\n");
}

// ---- 4 control flow
#[test]
fn s4_1_if_forms() {
    let src = "x = 1\nif x then print 'a' else print 'b'\nif 0 then print 'c' else print 'd'\nif x then\n   print 'e'\nend else\n   print 'f'\nend\nif 0 else print 'g'\nif x then print 'h' ; print 'i'\nif 0 then print 'j' ; print 'k'\nprint 'l'\n";
    assert_eq!(out(src), "a\nd\ne\ng\nh\ni\nl\n");
}

#[test]
fn s4_2_case() {
    let src = "for i = 1 to 3\n   begin case\n      case i = 1\n         print 'one'\n      case i = 2\n         print 'two'\n      case 1\n         print 'other'\n   end case\nnext i\nbegin case\n   case 0\n      print 'never'\nend case\nprint 'done'\n";
    assert_eq!(out(src), "one\ntwo\nother\ndone\n");
}

#[test]
fn s4_3_loop_while_until_continue_exit() {
    let src = "i = 0\nloop\n   i += 1\n   if i = 2 then continue\n   while i < 5 do\n   print i\nrepeat\nj = 10\nloop\n   j -= 1\nuntil j < 8 do\nrepeat\nprint j\nloop\n   exit\nrepeat\nprint 'out'\n";
    assert_eq!(out(src), "1\n3\n4\n7\nout\n");
}

#[test]
fn s4_4_for_measured() {
    // the limit is re-evaluated on every pass; the variable keeps the last value the body saw
    assert_eq!(out("lim = 3\nfor i = 1 to lim\n   if i = 1 then lim = 5\n   print i\nnext i\nprint i\n"), "1\n2\n3\n4\n5\n5\n");
    assert_eq!(out("st = 1\nfor i = 1 to 5 step st\n   print i\n   st = 2\nnext i\n"), "1\n3\n5\n");
    assert_eq!(out("for i = 5 to 1\n   print 'x'\nnext i\nprint i\n"), "5\n", "a loop that never ran leaves the start value");
    assert_eq!(out("for i = 1 to 6 step 2\nnext i\nprint i\nfor k = 3 to 1 step -1\n   print k\nnext k\n"), "5\n3\n2\n1\n");
    assert_eq!(out("for i = 1 to 10\n   i = i + 3\n   print i\nnext i\n"), "4\n8\n12\n", "assigning the control variable changes the sequence");
    assert_eq!(out("n = 0\nfor x = 0 to 1 step 0.1\n   n += 1\nnext x\nprint n\n"), "11\n");
}

#[test]
fn s4_4_for_each() {
    assert_eq!(out("s = 'a':@vm:'b':@fm:'c'\nfor each e in s\n   print e\nnext e\nfor each w in 'x,y,z' delimiter ','\n   print w\nnext w\n"), "a\nb\nc\nx\ny\nz\n");
}

#[test]
fn s4_5_goto_is_removed_and_gosub_blocks_convert() {
    // GOTO, ON ... GOTO and RETURN TO are compile errors that name LOCAL SUBROUTINE
    let e = compile_err("goto fin\nprint 'skipped'\nfin:\nprint 'x'\n");
    assert!(e.iter().any(|m| m.starts_with("B0174") && m.contains("LOCAL SUBROUTINE")), "{:?}", e);
    // a GOSUB block is converted (a GOSUB with ON ... out of range goes to the last label, as before)
    let src = "gosub sub1\nprint 'back'\non 5 gosub lc, ld\nprint 'after'\nstop\nsub1:\nprint 'in sub'\nreturn\nlc:\nprint 'c'\nreturn\nld:\nprint 'd'\nreturn\n";
    assert_eq!(out(src), "in sub\nback\nd\nafter\n");
}

#[test]
fn s4_5_on_else_and_return_to() {
    // the ELSE of ON ... GOSUB becomes CASE ELSE
    assert_eq!(out("on 9 gosub la, lb else print 'else'\nprint 'next'\nstop\nla:\nprint 'a'\nreturn\nlb:\nprint 'b'\nreturn\n"), "else\nnext\n");
    assert!(compile_err("gosub s1\nprint 'not here'\nlab:\nprint 'here'\nstop\ns1:\nreturn to lab\n").iter().any(|m| m.starts_with("B0174")));
}

#[test]
fn s4_5_return_without_gosub_ends_quietly() {
    assert_eq!(out("print 'a'\nreturn\nprint 'b'\n"), "a\n");
}

#[test]
fn s4_5_gosub_depth_limit() {
    // GOSUB is removed; a routine that calls itself without end is stopped by the depth limit of calls
    let e = fails("call a\nend\nlocal subroutine a\n   call a\n   return\nend\n");
    assert!(e.code.starts_with("sys."), "{}", e.code);
}

#[test]
fn s4_9_local_routines_and_deffun() {
    let src = "deffun twice(n) local\nprint twice(5)\ngosub tally(3, 4, ans)\nprint ans\nstop\nlocal subroutine tally(a, b, c)\n   private w\n   w = a + b ; c = w\n   return\nend\nlocal function twice(n)\n   return n * 2\nend\n";
    assert_eq!(out(src), "10\n7\n");
}

#[test]
fn s4_6_stop_and_abort() {
    assert_eq!(out("stop 'bye'\nprint 'no'\n"), "bye\n");
    // ABORT is removed (the converter writes stop); throw raises an error
    assert!(compile_err("abort 'bad thing'\n").iter().any(|m| m.starts_with("B0185") && m.contains("stop")));
    let e = fails("throw 'bad.thing'\n");
    assert_eq!(e.code, "bad.thing");
}

// ---- 2 data
#[test]
fn s2_2_unassigned_variable_is_loud() {
    let e = fails("x = 0\nif x then\n   y = 2\nend\nprint y\n");
    assert_eq!(e.code, "sys.program.datatype.unassigned");
    assert!(e.message.contains("Unassigned variable Y"), "{}", e.message);
    assert_eq!(e.line, 5);
}

// batch 2b: matrices and COMMON are removed (a compile error naming what replaces them)
#[test]
fn s2_3_matrices_are_removed() {
    for src in ["dim m(3)\nm(1) = 'a'\nprint m(1)\n", "dim g(2,3)\ng(2,3) = 'x'\n", "mat m = 'z'\n", "matparse m from 'p'\n", "matbuild s from m\n"] {
        let e = compile_err(src);
        assert!(e.iter().any(|m| m.starts_with("B0201") && (m.contains("list") || m.contains("collection") || m.contains("record value"))), "{:?}", e);
    }
    let e = compile_err("matread r from f, 'k' else null\n");
    assert!(e.iter().any(|m| m.starts_with("B0201") && m.contains("READ")), "{:?}", e);
}

#[test]
fn s2_4_common_is_removed() {
    for src in ["common a, b\nprint a\n", "common /blk/ x session\nx = 1\n", "common /w/ n run\nn = n + 1\n", "clearcommon\n"] {
        let e = compile_err(src);
        assert!(e.iter().any(|m| m.starts_with("B0202")), "{:?}", e);
    }
    let e = compile_err("common /blk/ x session\nx = 1\n");
    assert!(e.iter().any(|m| m.contains("module-level variables") && m.contains("session values")), "{:?}", e);
}

// ---- 4.7 CALL
#[test]
fn s4_7_call_by_reference_and_copies() {
    // (names decision 1, 30 Nov 2026: an argument goes by value; `byref c` hands the sum back, and the caller's x is not touched)
    let sub = "subroutine addto(a, b, byref c)\nc = a + b\nreturn\n";
    let main = "x = 1\ny = 2\ncall addto(x, y, z)\nprint z:' ':x\nw = 5\ncall addto((w), 1, q)\nprint w:' ':q\ncall addto(7, 1, r)\nprint r\n";
    let r = run_with(main, cfg(), &[], &[("addto", sub)], None, None);
    assert!(r.result.is_ok(), "{:?}", r.result);
    assert_eq!(r.out, "3 1\n5 6\n8\n");
}

#[test]
fn s4_7_call_errors() {
    let sub = "subroutine two(a, b)\nreturn\n";
    let r = run_with("call two(1)\n", cfg(), &[], &[("two", sub)], None, None);
    let e = r.result.unwrap_err();
    assert_eq!(e.code, "sys.program.invalid_argct");
    assert!(e.message.contains("Argument count mismatch calling TWO (Call=1, subr=2)"));
    let r = run_with("call nothere(1)\n", cfg(), &[], &[], None, None);
    assert_eq!(r.result.unwrap_err().code, "sys.program.not_found");
}

#[test]
fn s4_7_recursion_and_call_depth_limit() {
    let sub = "subroutine fact(n, r)\nif n <= 1 then r = 1 else\n   call fact(n - 1, r)\n   r = r * n\nend\nreturn\n";
    let r = run_with("call fact(10, x)\nprint x\n", cfg(), &[], &[("fact", sub)], None, None);
    assert_eq!(r.out, "3628800\n");
    let rec = "subroutine deep(n)\ncall deep(n + 1)\nreturn\n";
    let mut c = cfg();
    c.limits.call_depth = 50;
    let r = run_with("call deep(1)\n", c, &[], &[("deep", rec)], None, None);
    let e = r.result.unwrap_err();
    assert_eq!(e.code, "sys.limit.call_depth");
    assert!(e.stack.len() >= 50, "the structured error carries the call stack");
    assert_eq!(e.stack[0].program, "deep");
}

#[test]
fn s4_7_function_programs_via_deffun() {
    let f = "function double(n)\nreturn n * 2\n";
    let r = run_with("deffun double(n)\nprint double(21)\n", cfg(), &[], &[("double", f)], None, None);
    assert_eq!(r.out, "42\n");
}

// ---- 7.3 TRY / CATCH / THROW
#[test]
fn s7_3_try_catch_throw_prefix_matching() {
    let src = "try\n   throw 'account.invalid.closed', 'id9'\ncatch acc\n   print 'acc'\ncatch account\n   print 'caught ':@exception:' ':@exception.data\nend\nprint 'after'\n";
    assert_eq!(out(src), "caught account.invalid.closed id9\nafter\n");
}

#[test]
fn s7_3_runtime_errors_become_sys_exceptions() {
    let src = "try\n   x = 1 / 0\ncatch sys.program.div_zero\n   print 'div'\nend\ntry\n   if 0 then y = 1\n   print y\ncatch sys$any\n   print @exception\nend\n";
    assert_eq!(out(src), "div\nsys.program.datatype.unassigned\n");
}

#[test]
fn s7_3_unwinds_calls_and_nested_try() {
    let sub = "subroutine thrower\nthrow 'boom'\nreturn\n";
    let src = "try\n   try\n      call thrower\n   catch other\n      print 'no'\n   end\ncatch boom\n   print 'outer'\nend\n";
    let r = run_with(src, cfg(), &[], &[("thrower", sub)], None, None);
    assert_eq!(r.out, "outer\n");
}

#[test]
fn s7_3_unhandled_throw_is_a_structured_error() {
    let e = fails("print 'a'\nthrow 'nobody.catches'\n");
    assert_eq!(e.code, "nobody.catches");
    assert_eq!(e.line, 2);
    let j = e.to_json();
    assert!(j.contains("\"code\":\"nobody.catches\"") && j.contains("\"stack\""), "{}", j);
}

#[test]
fn s7_3_caught_function() {
    assert_eq!(out("print caught('x.y')\ntry\n   print caught('x.y')\ncatch x\nend\n"), "0\n1\n");
}

#[test]
fn s7_3_sys_unhandled_only_when_nothing_outside_names_it() {
    let src = "try\n   throw 'zz'\ncatch sys$unhandled\n   print 'last resort'\nend\n";
    assert_eq!(out(src), "last resort\n");
}

// ---- functions
#[test]
fn s3_6_string_functions() {
    let src = "print len('héllo')\nprint upcase('abc'):downcase('DEF')\nprint index('abcabc', 'bc', 2)\nprint count('aXbXc', 'X')\nprint dcount('a,b,c', ',')\nprint field('a,b,c', ',', 2)\nprint change('aaa', 'a', 'b')\nprint trim('  a   b  ')\nprint str('ab', 3)\nprint space(3):'|'\nprint fmt('ab', 'R#5'):'|'\nprint fmt('ab', '5L'):'|'\nprint fmt('ab', 'C#6'):'|'\nprint seq('A'):' ':char(66)\n";
    assert_eq!(out(src), "5\nABCdef\n5\n2\n3\nb\nbbb\na b\nababab\n   |\n   ab|\nab   |\n  ab  |\n65 B\n");
}

#[test]
fn s3_6_numeric_functions() {
    assert_eq!(out("print abs(0-3):' ':int(7.9):' ':mod(7,3):' ':sqrt(16):' ':round(2.567,2):' ':pwr(2,10)\n"), "3 7 1 4 2.57 1024\n");
    assert_eq!(out("precision 2\nprint 1/3\nprecision 6\nprint 1/3\nprint 0.1+0.2\n"), "0.33\n0.333333\n0.3\n");
}

#[test]
fn s3_6_dynamic_array_functions() {
    let src = "a = 1:@vm:2:@vm:3\nprint adds(a, a)\nprint dcount(a, @vm)\nb = 'x':@fm:'y'\nins 'n' before b<2>\nprint b<2>:b<3>\ndel b<1>\nprint b\nlocate 'y' in b setting p then print 'found ':p else print 'no'\n";
    assert_eq!(out(src), "2\u{1e}4\u{1e}6\n3\nny\nn\u{1d}y\nfound 2\n");
}

#[test]
fn s3_6_matches_and_compare() {
    // (the operator `x matches 'pattern'` is refused since names stage 3, B0233 naming `matches regex`; the function form is the same test)
    assert_eq!(out("print matches('ABC123', '3A0N')\nprint matches('abc', '3N')\nprint compare('a','b')\n"), "1\n0\n-1\n");
}

#[test]
fn s4_remove_and_convert_swap() {
    let src = "s = 'a':@fm:'b':@vm:'c'\nremove x from s setting f\nprint x:' ':f\nremove x from s setting f\nprint x:' ':f\nremove x from s setting f\nprint x:' ':f\nconvert 'ab' to 'xy' in t\n";
    let r = run(&src.replace("convert 'ab' to 'xy' in t\n", "t = 'aabb'\nconvert 'ab' to 'xy' in t\nprint t\nswap 'xx' with 'Q' in t\nprint t\n"));
    assert_eq!(r.out, "a 2\nb 3\nc 0\nxxyy\nQyy\n");
}

#[test]
fn s6_output_forms() {
    assert_eq!(out("print 'a','b':'c'\nprint 'x':\nprint 'y'\nprint\nprint 1+1\n"), "a\tbc\nxy\n\n2\n");
    assert_eq!(out("print @(0,0):'x'\n"), "\u{1b}[1;1Hx\n");
    assert_eq!(out("print @(-1):@(5,2):'z'\n"), "\u{1b}[2J\u{1b}[H\u{1b}[3;6Hz\n");
}

#[test]
fn s5_5_data_and_input() {
    let r = run_with("input a\ninput b, 2\nprint a:'/':b\n", cfg(), &["first", "xyz"], &[], None, None);
    assert!(r.result.is_ok(), "{:?}", r.result);
    assert_eq!(r.out, "??first/xy\n");
}

// ---- 8 limits and cancellation
#[test]
fn s8_time_limit_stops_a_loop() {
    let mut c = cfg();
    c.limits.time = Some(std::time::Duration::from_millis(50));
    let r = run_with("loop\nrepeat\n", c, &[], &[], None, None);
    assert_eq!(r.result.unwrap_err().code, "sys.limit.time");
}

#[test]
fn s8_output_limit() {
    let mut c = cfg();
    c.limits.output = 100;
    let r = run_with("loop\n   print 'xxxxxxxxxx'\nrepeat\n", c, &[], &[], None, None);
    assert_eq!(r.result.unwrap_err().code, "sys.limit.output");
}

#[test]
fn s8_memory_accounting() {
    let mut c = cfg();
    c.limits.memory = 100_000;
    let r = run_with("s = 'x'\nloop\n   s = s:s\nrepeat\n", c, &[], &[], None, None);
    assert_eq!(r.result.unwrap_err().code, "sys.limit.memory");
}

#[test]
fn s8_limits_are_not_catchable() {
    let mut c = cfg();
    c.limits.time = Some(std::time::Duration::from_millis(30));
    let r = run_with("try\n   loop\n   repeat\ncatch sys$any\n   print 'swallowed'\nend\n", c, &[], &[], None, None);
    assert_eq!(r.result.unwrap_err().code, "sys.limit.time");
}

#[test]
fn s8_cancellation_inside_a_long_change() {
    // no loop, no call: the only place the run can notice the cancellation is inside CHANGE itself
    let tok = CancelToken::new();
    tok.cancel();
    let src = "s = str('a', 2000000)\nt = change(s, 'a', 'bb')\nprint len(t)\n";
    let mut c = cfg();
    c.limits.time = None;
    c.limits.memory = 1 << 30;
    let mut vm = Vm::new(c, std::sync::Arc::new(Default::default()), build(src), vec![]);
    vm.set_cancel(tok);
    let e = vm.run().unwrap_err();
    assert_eq!(e.code, "sys.cancelled");
    assert_eq!(e.line, 2, "stopped inside the CHANGE statement");
}

#[test]
fn s8_time_limit_inside_a_long_change() {
    let src = "s = str('a', 4000000)\nt = change(s, 'a', 'bb')\nprint len(t)\n";
    let mut c = cfg();
    c.limits.time = Some(std::time::Duration::from_millis(0));
    c.limits.memory = 1 << 30;
    let r = run_with(src, c, &[], &[], None, None);
    assert_eq!(r.result.unwrap_err().code, "sys.limit.time");
}

#[test]
fn s8_cancel_before_start_stops_at_the_first_back_edge() {
    let tok = CancelToken::new();
    tok.cancel();
    let mut vm = Vm::new(cfg(), std::sync::Arc::new(Default::default()), build("loop\nrepeat\n"), vec![]);
    vm.set_cancel(tok);
    assert_eq!(vm.run().unwrap_err().code, "sys.cancelled");
}

// ---- 8 suspension of INPUT
#[test]
fn s8_input_suspends_and_resumes() {
    let mut vm = Vm::new(cfg(), std::sync::Arc::new(Default::default()), build("input name\nprint 'hello ':name\ninput n2\nprint 'again ':n2\n"), vec![]);
    let buf = SharedBuffer::new();
    vm.set_output(Box::new(buf.clone()));
    vm.set_input(Box::new(Parked));
    assert_eq!(vm.run().unwrap(), Outcome::Suspended { prompt: "?".into() });
    assert_eq!(buf.text(), "?", "the prompt is shown once");
    // the VM is parked as plain data: move it to another thread, then resume it
    let h = std::thread::spawn(move || {
        vm.provide_line("don");
        let r = vm.run().unwrap();
        assert_eq!(r, Outcome::Suspended { prompt: "?".into() });
        vm.provide_line("again");
        assert_eq!(vm.run().unwrap(), Outcome::Finished);
    });
    h.join().unwrap();
    assert_eq!(buf.text(), "?hello don\n?again again\n");
}

// ---- 9 the DATA rule
#[test]
fn s9_data_answers_input_and_leftovers_are_an_error() {
    assert_eq!(out("data 'x', 'yz'\ninput a\ninput b\nprint a:b\n"), "x\nyz\nxyz\n");
    let e = fails("data 'left over'\nprint 'done'\n");
    assert_eq!(e.code, "sys.data.unconsumed");
}

#[test]
fn s9_data_longer_than_length_is_cut() {
    assert_eq!(out("data 'xyz'\ninput v, 2\nprint v\n"), "xyz\nxy\n");
}

// ---- 7 one clock per run
#[test]
fn s7_one_clock_per_run() {
    let src = "d1 = date()\nt1 = time()\nprint d1:' ':t1\nsleep 0\nprint iso.date(date()) = @date\nprint today()\nprint now()\nprint oconv(date(), 'D4/')\nprint timedate()\n";
    assert_eq!(out(src), "21512 37800\n1\n20261123\n2026112310300000\n11/23/2026\n10:30:00 23 NOV 2026\n");
}

#[test]
fn s7_seeded_rnd_is_repeatable() {
    let a = out("for i = 1 to 5\n   print rnd(1000)\nnext i\n");
    let b = out("for i = 1 to 5\n   print rnd(1000)\nnext i\n");
    assert_eq!(a, b);
    let mut c = cfg();
    c.seed = 99;
    let r = run_with("for i = 1 to 5\n   print rnd(1000)\nnext i\n", c, &[], &[], None, None);
    assert_ne!(a, r.out);
}

#[test]
fn s7_date_arithmetic_functions() {
    assert_eq!(out("print date.add('2026-01-31', 1, 'M')\nprint date.diff('2026-12-25', '2026-11-23')\nprint day.number('1967-12-31'):' ':iso.date(1)\n"), "20260228\n32\n0 19680101\n");
}

// ---- 3 loud changes: removed features and checks, each failing with its code
#[test]
fn s3_loud_changes_are_compile_errors() {
    for (src, code) in [("x = kernel(1, 2)\n", "B0108"), ("print y\n", "B0111"), ("x = ttyget()\n", "B0104")] {
        let e = compile_err(src);
        assert!(e.iter().any(|m| m.starts_with(code)), "{} -> {:?}", src, e);
    }
}

#[test]
fn execute_is_refused_without_an_engine_and_os_features_say_not_yet() {
    let e = fails("execute 'WHO' capturing x\n");
    assert_eq!(e.code, "sys.feature.not_yet_available");
    // Sequential files are E5c's: refused unless the run has the user's os grant AND an approval (a run with none says so).
    let e = fails("openseq 'f' to fv then null else null\n");
    assert_eq!(e.code, "sys.os.refused");
    assert!(e.message.contains("OPENSEQ"));
    // Sockets, shell and embedded Python are still not available.
    let e = fails("open.socket 'localhost', 80 to s then null else null\n");
    assert_eq!(e.code, "sys.feature.not_yet_available");
    assert!(e.message.contains("not yet available"));
}

#[test]
fn s3_loud_api_reachable_execute_of_built_text_and_non_ascii_names() {
    let mut o = basic_compile::CompileOptions::default();
    o.check.api_reachable = true;
    let r = basic_compile::compile("t.bas", "id = 'x'\nexecute 'LIST ORDERS WITH ID = ':id\n", &o);
    assert!(r.is_err(), "EXECUTE of text built from data is a compile error where an API call can reach it");
    assert!(compile_err("caf\u{e9} = 1\nprint caf\u{e9}\n").iter().any(|m| m.starts_with("B0110")));
}

#[test]
fn every_builtin_the_compiler_accepts_is_implemented_by_the_vm() {
    for (name, lo, _hi) in basic_compile::BUILTINS {
        let args: Vec<&str> = std::iter::repeat_n("'1'", *lo as usize).collect();
        let src = format!("x = {}({})\n", name, args.join(", "));
        let Ok(c) = basic_compile::compile("t.bas", &src, &Default::default()) else { continue };
        let mut vm = Vm::new(cfg(), std::sync::Arc::new(Default::default()), std::sync::Arc::new(c.program), vec![]);
        if let Err(e) = vm.run() {
            assert_ne!(e.code, "sys.program.unknown_function", "{} is in the table but not implemented", name);
        }
    }
}

#[test]
fn s4_3_a_read_statement_as_the_loop_condition() {
    assert_eq!(out("formlist 'a':@fm:'b':@fm:'c'\nloop while readnext id do\n   print id\nrepeat\nprint 'end'\n"), "a\nb\nc\nend\n");
    assert_eq!(out("formlist 'a':@fm:'b'\nn = 0\nloop\n   readnext id else exit\n   n += 1\nuntil n = 1 do\nrepeat\nprint n\n"), "1\n");
}

#[test]
fn s3_6_locate_with_order_codes() {
    let src = "a = 'b':@fm:'d':@fm:'f'\nlocate 'd' in a by 'AL' setting p then print 'found ':p else print 'missing ':p\nlocate 'e' in a by 'AL' setting p then print 'found ':p else print 'missing ':p\nb = 'x':@vm:'y':@fm:'z'\nlocate 'y' in b<1> setting q then print q else print 'no'\n";
    assert_eq!(out(src), "found 2\nmissing 3\n2\n");
}

#[test]
fn s4_1_nested_blocks_and_statement_labels_with_numbers() {
    let src = "for i = 1 to 3\n   for j = 1 to 3\n      if j = 2 then continue\n      if i = 2 then exit\n      print i:j\n   next j\nnext i\nprint 'ten'\n";
    assert_eq!(out(src), "11\n13\n31\n33\nten\n");
}

#[test]
fn deployment_is_one_snapshot_per_run() {
    // the run holds the deployment it started with; a program deployed later is not seen by it
    let mut d = basic_compile::Deployment::new();
    d.add("v", "v.bas", "subroutine v(byref x)\nx = 'one'\nreturn\n", &Default::default()).unwrap();
    let snapshot = std::sync::Arc::new(d.clone());
    d.add("v", "v.bas", "subroutine v(byref x)\nx = 'two'\nreturn\n", &Default::default()).unwrap();
    let mut vm = Vm::new(cfg(), snapshot, build("x = ''\ncall v(x)\nprint x\n"), vec![]);
    let buf = SharedBuffer::new();
    vm.set_output(Box::new(buf.clone()));
    vm.run().unwrap();
    assert_eq!(buf.text(), "one\n");
}

#[test]
fn s7_1_the_error_stack_names_each_program_and_line() {
    let a = "subroutine a(n)\ncall b(n)\nreturn\n";
    let b = "subroutine b(n)\nprint 1 / n\nreturn\n";
    let r = run_with("x = 0\ncall a(x)\n", cfg(), &[], &[("a", a), ("b", b)], None, None);
    let e = r.result.unwrap_err();
    assert_eq!(e.code, "sys.program.div_zero");
    let frames: Vec<(String, u32)> = e.stack.iter().map(|s| (s.program.clone(), s.line)).collect();
    assert_eq!(frames, vec![("b".into(), 2), ("a".into(), 2), ("t".into(), 2)]);
    assert!(!e.to_json().contains("t.bas"), "no file paths in the structured error: {}", e.to_json());
}
