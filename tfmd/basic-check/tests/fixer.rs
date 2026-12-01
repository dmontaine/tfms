// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Precedence and associativity as measured, in the tree and through the fixer: the fixed source parses
//! to a tree with the same meaning, and the fixer declines where a substitution hides the grouping.

use basic_check::*;
use basic_syntax::walk::strip_program_parens;
use basic_syntax::*;

fn has(ds: &[Diagnostic], code: &str) -> bool {
    ds.iter().any(|d| d.code == code)
}

/// Fix `src`, then check: it parses, none of the fixed codes remain, and the meaning is unchanged.
fn fixed(src: &str) -> String {
    let r = fix_source("t.bas", src, &Options::default());
    assert!(r.applied > 0, "nothing was fixed in {:?}", src);
    let mut before = parse(src);
    let after = parse(&r.text);
    assert!(after.errors.is_empty(), "fixed text does not parse: {:?}\n{}", after.errors, r.text);
    // the COMMON fix states the lifetime SD had implicitly (SESSION); everything else must be identical
    for s in before.program.body.iter_mut() {
        if let StmtKind::Common { name: Some(_), lifetime, .. } = &mut s.kind {
            lifetime.get_or_insert_with(|| "session".to_string());
        }
    }
    assert_eq!(strip_program_parens(&before.program), strip_program_parens(&after.program), "meaning changed:\n{}\n->\n{}", src, r.text);
    for c in ["B2001", "B2002", "B2003", "B2009"] {
        assert!(!has(&r.remaining, c), "{} remains after fixing {:?}: {}", c, src, r.text);
    }
    // and the compile errors are gone too
    let ds = check_source("t.bas", &r.text, &Options::default());
    for c in ["B0120", "B0121", "B0122", "B0130"] {
        assert!(!has(&ds, c), "{} remains in {}", c, r.text);
    }
    r.text
}

#[test]
fn and_or_left_to_right_in_the_tree() {
    // 1 or 0 and 0 is (1 or 0) and 0
    let p = parse("x = 1 or 0 and 0\n");
    match &p.program.body[0].kind {
        StmtKind::Assign { value: Expr::Binary(BinOp::And, l, _, _), .. } => assert!(matches!(**l, Expr::Binary(BinOp::Or, ..))),
        other => panic!("{:?}", other),
    }
}

#[test]
fn mixed_and_or_is_fixed_to_sds_own_grouping() {
    assert_eq!(fixed("x = a and b or c\n"), "x = (a and b) or c\n");
    assert_eq!(fixed("x = a or b and c\n"), "x = (a or b) and c\n");
    assert_eq!(fixed("x = a and b or c and d\n"), "x = ((a and b) or c) and d\n");
    assert_eq!(fixed("x = a & b ! c\n"), "x = (a & b) ! c\n");
    // the chain inside a larger expression, and inside a statement's other parts
    assert_eq!(fixed("if a = 1 and b = 2 or c then print 1\n"), "if (a = 1 and b = 2) or c then print 1\n");
    // an unmixed chain is left alone
    let r = lint_source("t.bas", "x = a and b and c\ny = a or b or c\n", &Options::default());
    assert!(!has(&r, "B2001"));
    // an already parenthesised mix is fine
    let r = lint_source("t.bas", "x = (a and b) or c\ny = a and (b or c)\n", &Options::default());
    assert!(!has(&r, "B2001"));
}

#[test]
fn pow_chains_and_unary_minus_are_fixed() {
    assert_eq!(fixed("x = 2 ** 3 ** 2\n"), "x = (2 ** 3) ** 2\n");
    assert_eq!(fixed("x = 2 ** 3 ** 2 ** 2\n"), "x = ((2 ** 3) ** 2) ** 2\n");
    assert_eq!(fixed("x = -2 ** 2\n"), "x = (-2) ** 2\n");
    assert_eq!(fixed("x = 2 ** -2\n"), "x = 2 ** (-2)\n");
    assert_eq!(fixed("x = 2 ^ 3 ^ 2\n"), "x = (2 ^ 3) ^ 2\n");
    // one ** between plain operands is fine
    let r = lint_source("t.bas", "x = 2 ** 3\ny = (2 ** 3) ** 2\n", &Options::default());
    assert!(!has(&r, "B2002") && !has(&r, "B2003"));
}

#[test]
fn common_gets_session() {
    assert_eq!(fixed("common /blk/ a, b\nprint a, b\n"), "common /blk/ a, b session\nprint a, b\n");
    assert_eq!(fixed("common /blk/ a ;* shared\nprint a\n"), "common /blk/ a session ;* shared\nprint a\n");
    let r = lint_source("t.bas", "common /blk/ a run\ncommon // x\nprint a, x\n", &Options::default());
    assert!(!has(&r, "B2009"));
}

#[test]
fn several_fixes_in_one_file_apply_together() {
    let src = "common /c/ a\nx = a and b or c\ny = 2 ** 3 ** 2\nz = -2 ** 2\nif p and q or r then print x, y, z\n";
    let t = fixed(src);
    assert!(t.contains("common /c/ a session"));
    assert!(t.contains("x = (a and b) or c"));
    assert!(t.contains("y = (2 ** 3) ** 2"));
    assert!(t.contains("z = (-2) ** 2"));
    // fixing twice changes nothing more
    let r = fix_source("t.bas", &t, &Options::default());
    assert_eq!(r.applied, 0);
    assert_eq!(r.text, t);
}

#[test]
fn the_fixer_declines_across_substitutions() {
    // an EQUATE whose value is itself an OR meets an AND: the grouping depends on the substitution
    let src = "equate either to p or q\nx = either and r\nprint x\n";
    let r = fix_source("t.bas", src, &Options::default());
    assert_eq!(r.applied, 0);
    assert_eq!(r.text, src);
    let d = r.remaining.iter().find(|d| d.code == "B2001").expect("still reported");
    assert!(d.fix.is_none());
    assert!(d.fix_declined.as_ref().unwrap().contains("substitution"));
    // a mixed chain that merely mentions an equated name is declined too
    let src = "equate k to 5\nx = a and b or k\nprint x\n";
    let r = fix_source("t.bas", src, &Options::default());
    assert_eq!(r.applied, 0);
    assert!(r.remaining.iter().any(|d| d.code == "B2001" && d.fix_declined.is_some()));
    // a $define from an include counts as a substitution as well
    let dir = std::env::temp_dir().join(format!("tfmd-basic-fix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("defs.h"), "$define limit 10\n").unwrap();
    let opts = Options { project: Project::new(Some(dir.clone())), ..Default::default() };
    let src = "$include defs.h\nx = a and b or limit\nprint x\n";
    let ds = lint_source("t.bas", src, &opts);
    let d = ds.iter().find(|d| d.code == "B2001").unwrap();
    assert!(d.fix.is_none() && d.fix_declined.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_errors_carry_the_same_fix() {
    let ds = check_source("t.bas", "x = a and b or c\n", &Options::default());
    let d = ds.iter().find(|d| d.code == "B0120").unwrap();
    let f = d.fix.as_ref().unwrap();
    assert_eq!(f.edits.len(), 2);
    let (text, n) = apply_fixes("x = a and b or c\n", std::slice::from_ref(d));
    assert_eq!(n, 1);
    assert_eq!(text, "x = (a and b) or c\n");
}

// ----------------------------------------------------------------- a property test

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
}

fn atom(r: &mut Rng) -> String {
    match r.below(5) {
        0 => format!("{}", r.below(9)),
        1 => "-3".to_string(),
        2 => ["a", "b", "c", "d"][r.below(4) as usize].to_string(),
        3 => format!("f({})", r.below(5)),
        _ => format!("r<{}>", r.below(3) + 1),
    }
}

fn gen(r: &mut Rng, depth: u32) -> String {
    if depth == 0 {
        return atom(r);
    }
    match r.below(8) {
        0 | 1 => format!("{} {} {}", gen(r, depth - 1), ["and", "or", "&", "!"][r.below(4) as usize], gen(r, depth - 1)),
        2 | 3 => format!("{} ** {}", gen(r, depth - 1), gen(r, depth - 1)),
        4 => format!("-{}", atom(r)),
        5 => format!("({})", gen(r, depth - 1)),
        6 => format!("{} + {}", gen(r, depth - 1), gen(r, depth - 1)),
        _ => format!("{} = {}", gen(r, depth - 1), atom(r)),
    }
}

#[test]
fn fixing_generated_expressions_preserves_their_meaning() {
    let mut r = Rng(0xC0FFEE1234567);
    let mut fixed_count = 0;
    for case in 0..600 {
        let src = format!("x = {}\nprint x\n", gen(&mut r, 3));
        let parsed = parse(&src);
        if !parsed.errors.is_empty() {
            continue;
        }
        let res = fix_source("t.bas", &src, &Options::default());
        let after = parse(&res.text);
        assert!(after.errors.is_empty(), "case {}: fixed text does not parse\n{}\n->\n{}", case, src, res.text);
        assert_eq!(strip_program_parens(&parsed.program), strip_program_parens(&after.program), "case {}: meaning changed\n{}\n->\n{}", case, src, res.text);
        for c in ["B2001", "B2002", "B2003"] {
            assert!(!has(&res.remaining, c), "case {}: {} remains\n{}\n->\n{}", case, c, src, res.text);
        }
        if res.applied > 0 {
            fixed_count += 1;
        }
    }
    assert!(fixed_count > 50, "the generator should hit the fixer often (fixed {})", fixed_count);
}
