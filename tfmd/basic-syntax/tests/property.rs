// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A property test over generated programs: every generated program parses without error,
//! formats, re-parses to the same tree, and formatting again changes nothing.

use basic_syntax::*;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[self.below(xs.len() as u64) as usize]
    }
}

const NAMES: &[&str] = &["a", "b", "cust.name", "TOTAL", "x1", "rec", "line.no", "Id", "m"];
const STRS: &[&str] = &["'abc'", "\"it's\"", "\\both ' \"\\", "''", "'R#5'", "'D4/'"];

fn name(r: &mut Rng) -> String {
    let n = r.pick(NAMES);
    // random case: names fold
    if r.below(4) == 0 { n.to_uppercase() } else { n.to_string() }
}

fn expr(r: &mut Rng, depth: u32) -> String {
    if depth == 0 {
        return match r.below(6) {
            0 => format!("{}", r.below(1000)),
            1 => r.pick(STRS).to_string(),
            2 => name(r),
            3 => format!("@{}", r.pick(&["fm", "vm", "true", "id", "record", "date"])),
            4 => format!("{}.{}", r.below(10), r.below(100)),
            _ => name(r),
        };
    }
    let d = depth - 1;
    match r.below(16) {
        0 => format!("{} {} {}", expr(r, d), r.pick(&["+", "-", "*", "/"]), expr(r, d)),
        1 => format!("{} {} {}", expr(r, d), r.pick(&["=", "<>", "<", ">", "<=", ">=", "#", "eq", "ne", "lt", "gt", "~=", "matches"]), expr(r, d)),
        2 => format!("{} {} {}", expr(r, d), r.pick(&["and", "or", "&", "!", "andalso", "orelse"]), expr(r, d)),
        3 => format!("{}:{}", expr(r, d), expr(r, d)),
        4 => format!("{} ** {}", expr(r, d), expr(r, d)),
        5 => format!("-{}", expr(r, 0)),
        6 => format!("({})", expr(r, d)),
        7 => format!("{}<{}>", name(r), expr(r, 0)),
        8 => format!("{}<{}, {}>", name(r), r.below(5), r.below(5)),
        9 => format!("{}({}, {})", r.pick(&["oconv", "fmt", "extract", "field"]), expr(r, d), expr(r, 0)),
        10 => format!("{}[{}, {}]", name(r), r.below(5) + 1, r.below(5) + 1),
        11 => format!("if {} then {} else {}", expr(r, d), expr(r, d), expr(r, d)),
        12 => format!("{} {}", expr(r, 0), r.pick(&["'R#5'", "'L#3'"])),
        13 => format!("not({})", expr(r, d)),
        14 => format!("{}<orders::order.date>", name(r)),
        _ => format!("{}{{'k'}}", name(r)),
    }
}

fn simple(r: &mut Rng) -> String {
    match r.below(12) {
        0 => format!("{} = {}", name(r), expr(r, 2)),
        1 => format!("{} += {}", name(r), expr(r, 1)),
        2 => format!("print {}", expr(r, 2)),
        3 => format!("print {}, {} :", expr(r, 1), expr(r, 1)),
        4 => format!("{}<{}> = {}", name(r), r.below(4) + 1, expr(r, 1)),
        5 => format!("call sub{}({}, {})", r.below(3), expr(r, 1), name(r)),
        6 => format!("gosub lab{}", r.below(3)),
        7 => format!("{}[{}, {}] = {}", name(r), r.below(5) + 1, r.below(5) + 1, expr(r, 1)),
        8 => "null".to_string(),
        9 => format!("write {} to f, {}", name(r), expr(r, 1)),
        10 => format!("execute {} capturing {}", expr(r, 1), name(r)),
        _ => format!("data {}, {}", expr(r, 1), expr(r, 1)),
    }
}

fn stmts(r: &mut Rng, depth: u32, indent: &str, out: &mut String) {
    let n = 1 + r.below(4);
    for _ in 0..n {
        let k = if depth == 0 { 0 } else { r.below(14) };
        let tail = match r.below(6) {
            0 => " ;* a comment",
            1 => " ; * spaced",
            _ => "",
        };
        if r.below(7) == 0 {
            out.push('\n');
        }
        match k {
            0..=5 => {
                if r.below(5) == 0 {
                    out.push_str(&format!("{}{} ; {}{}\n", indent, simple(r), simple(r), tail));
                } else {
                    out.push_str(&format!("{}{}{}\n", indent, simple(r), tail));
                }
            }
            6 => {
                out.push_str(&format!("{}if {} then {} else {}{}\n", indent, expr(r, 2), simple(r), simple(r), tail));
            }
            7 => {
                out.push_str(&format!("{}IF {} THEN{}\n", indent, expr(r, 2), tail));
                stmts(r, depth - 1, &format!("{}   ", indent), out);
                if r.below(2) == 0 {
                    out.push_str(&format!("{}END ELSE\n", indent));
                    stmts(r, depth - 1, &format!("{}   ", indent), out);
                }
                out.push_str(&format!("{}END\n", indent));
            }
            8 => {
                out.push_str(&format!("{}for i = {} to {}\n", indent, expr(r, 0), expr(r, 1)));
                stmts(r, depth - 1, &format!("{}   ", indent), out);
                out.push_str(&format!("{}next i\n", indent));
            }
            9 => {
                out.push_str(&format!("{}loop\n", indent));
                stmts(r, depth - 1, &format!("{}   ", indent), out);
                out.push_str(&format!("{}   while {} do\n{}repeat\n", indent, expr(r, 1), indent));
            }
            10 => {
                out.push_str(&format!("{}begin case\n", indent));
                for _ in 0..(1 + r.below(3)) {
                    out.push_str(&format!("{}   case {}\n", indent, expr(r, 2)));
                    stmts(r, depth - 1, &format!("{}      ", indent), out);
                }
                out.push_str(&format!("{}end case\n", indent));
            }
            11 => {
                out.push_str(&format!("{}try\n", indent));
                stmts(r, depth - 1, &format!("{}   ", indent), out);
                out.push_str(&format!("{}catch sys.any\n", indent));
                stmts(r, depth - 1, &format!("{}   ", indent), out);
                out.push_str(&format!("{}end\n", indent));
            }
            12 => {
                out.push_str(&format!("{}read r from f, id then\n", indent));
                stmts(r, depth - 1, &format!("{}   ", indent), out);
                out.push_str(&format!("{}end else\n", indent));
                stmts(r, depth - 1, &format!("{}   ", indent), out);
                out.push_str(&format!("{}end\n", indent));
            }
            _ => {
                out.push_str(&format!("lab{}:\n", r.below(3)));
            }
        }
    }
}

#[test]
fn generated_programs_roundtrip() {
    let mut r = Rng(0x9E3779B97F4A7C15);
    for case in 0..400 {
        let mut src = String::new();
        if r.below(3) == 0 {
            src.push_str("subroutine gen(a, b)\n");
        }
        stmts(&mut r, 3, "", &mut src);
        src.push_str("end\n");
        let p = parse(&src);
        assert!(p.errors.is_empty(), "case {} errors {:?}\n{}", case, p.errors, src);
        let text = format_program(&p.program);
        let q = parse(&text);
        assert!(q.errors.is_empty(), "case {} formatted errors {:?}\n{}\n--from--\n{}", case, q.errors, text, src);
        assert_eq!(p.program, q.program, "case {} tree changed\n{}\n--from--\n{}", case, text, src);
        assert_eq!(text, format_program(&q.program), "case {} not idempotent", case);
    }
}

#[test]
fn every_error_has_a_position_and_never_panics() {
    // truncated and mangled variants of a valid program never panic and always report in range
    let base = "subroutine s(a, b)\nfor i = 1 to 10\n   if a<i> = b then\n      print 'x' : i\n   end else x = (1 + 2\nnext i\nbegin case\n   case a\n      null\nend case\nend\n";
    for cut in 0..base.len() {
        if !base.is_char_boundary(cut) {
            continue;
        }
        let p = parse(&base[..cut]);
        for e in &p.errors {
            assert!(e.span.line >= 1 && e.span.col >= 1);
            assert!(e.span.start <= base.len());
        }
        let _ = format_program(&p.program);
    }
    let mut r = Rng(12345);
    let junk = ['<', '>', '(', ')', '\'', '"', ';', '~', ',', '*', '!', ':', '[', ']', '{', '}', '@', '$', '\\', '\n', ' ', 'a', '1', '=', '-'];
    for _ in 0..500 {
        let mut s = String::new();
        for _ in 0..r.below(60) {
            s.push(junk[r.below(junk.len() as u64) as usize]);
        }
        let _ = parse(&s);
    }
}
