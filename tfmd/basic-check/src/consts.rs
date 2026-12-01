// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Constant expressions: what a parameter default, a `CONST` and an `ENUM` value may be, evaluated at
//! compile time.  Literals, `@true` / `@false` / the marks, other constants and enum members, unary
//! minus, `+ - *` on exact decimals and `:` joining text.  Anything else (a variable, a function call,
//! division) is not constant: the checker names it and the compiler never has to guess.

use basic_syntax::*;
use std::collections::BTreeMap;

/// Constant names (EQUATE, `$define`, CONST, `enum.member`) and the expression each stands for.
pub type ConstMap = BTreeMap<String, Expr>;

/// An exact decimal as (mantissa, scale): `12.50` is (1250, 2).
fn parse_dec(s: &str) -> Option<(i128, u32)> {
    let (neg, body) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s),
    };
    if body.is_empty() {
        return None;
    }
    let (int, frac) = match body.split_once('.') {
        Some((i, f)) => (i, f),
        None => (body, ""),
    };
    if int.is_empty() && frac.is_empty() {
        return None;
    }
    if !int.chars().all(|c| c.is_ascii_digit()) || !frac.chars().all(|c| c.is_ascii_digit()) || frac.len() > 18 || int.len() + frac.len() > 30 {
        return None;
    }
    let digits = format!("{}{}", int, frac);
    let m: i128 = digits.parse().ok()?;
    Some((if neg { -m } else { m }, frac.len() as u32))
}

/// The canonical text of a decimal: no trailing zeros, no `-0`.
fn show_dec(m: i128, scale: u32) -> String {
    let mut m = m;
    let mut s = scale;
    while s > 0 && m % 10 == 0 {
        m /= 10;
        s -= 1;
    }
    let neg = m < 0;
    let digits = m.unsigned_abs().to_string();
    let body = if s == 0 {
        digits
    } else {
        let s = s as usize;
        let padded = if digits.len() <= s { format!("{}{}", "0".repeat(s + 1 - digits.len()), digits) } else { digits };
        let (i, f) = padded.split_at(padded.len() - s);
        format!("{}.{}", i, f)
    };
    if neg {
        format!("-{}", body)
    } else {
        body
    }
}

fn align(a: (i128, u32), b: (i128, u32)) -> Option<(i128, i128, u32)> {
    let s = a.1.max(b.1);
    let x = a.0.checked_mul(10i128.checked_pow(s - a.1)?)?;
    let y = b.0.checked_mul(10i128.checked_pow(s - b.1)?)?;
    Some((x, y, s))
}

/// The marks and booleans `@name` stands for as constants.
pub fn at_const(n: &str) -> Option<&'static str> {
    Some(match n {
        "fm" => "\u{1d}",
        "vm" => "\u{1e}",
        "sm" => "\u{1f}",
        "tm" => "\u{1a}",
        "im" => "\u{1c}",
        "true" => "1",
        "false" => "0",
        _ => return None,
    })
}

/// Evaluate `e` as a constant expression.  `Err` says why it is not one.
pub fn eval(e: &Expr, consts: &ConstMap) -> Result<String, String> {
    eval_depth(e, consts, 0)
}

fn eval_depth(e: &Expr, consts: &ConstMap, depth: usize) -> Result<String, String> {
    if depth > 32 {
        return Err("constants refer to each other in a circle".into());
    }
    match e {
        Expr::Num(n, _) => Ok(match parse_dec(n) {
            Some((m, s)) => show_dec(m, s),
            None => n.clone(),
        }),
        Expr::Str(s, _, _) => Ok(s.clone()),
        Expr::At(n, _) => at_const(n).map(str::to_string).ok_or_else(|| format!("@{} is not a constant", n.to_uppercase())),
        Expr::Paren(x, _) => eval_depth(x, consts, depth + 1),
        // `status.paid`: a member of an enum
        Expr::Dot(..) if e.dotted_name().is_some_and(|d| consts.contains_key(&d)) => {
            let d = e.dotted_name().unwrap_or_default();
            match consts.get(&d) {
                Some(x) => eval_depth(x, consts, depth + 1),
                None => Err("not a constant".to_string()),
            }
        }
        Expr::Name(n, _) => match consts.get(n) {
            Some(x) => eval_depth(x, consts, depth + 1),
            // the marks and the booleans are constants of the language (batch 2b, 2c)
            None if matches!(n.as_str(), "fm" | "vm" | "sm" | "tm" | "true" | "false") => at_const(n).map(str::to_string).ok_or_else(|| "not a constant".to_string()),
            None => Err(format!("{} is a variable, not a constant", n.to_uppercase())),
        },
        Expr::Unary(op, x, _) => {
            let v = eval_depth(x, consts, depth + 1)?;
            match op {
                UnOp::Plus => parse_dec(&v).map(|_| v.clone()).ok_or_else(|| "unary plus needs a number".to_string()),
                UnOp::Neg => {
                    let (m, s) = parse_dec(&v).ok_or_else(|| "unary minus needs a number".to_string())?;
                    Ok(show_dec(-m, s))
                }
                UnOp::Not => Err("NOT is not allowed in a constant".into()),
            }
        }
        Expr::Binary(op, a, b, _) => {
            let x = eval_depth(a, consts, depth + 1)?;
            let y = eval_depth(b, consts, depth + 1)?;
            match op {
                BinOp::Cat => Ok(format!("{}{}", x, y)),
                BinOp::Add | BinOp::Sub | BinOp::Mul => {
                    let (p, q) = (parse_dec(&x).ok_or_else(|| format!("{:?} is not a number", x))?, parse_dec(&y).ok_or_else(|| format!("{:?} is not a number", y))?);
                    let r = match op {
                        BinOp::Mul => p.0.checked_mul(q.0).map(|m| (m, p.1 + q.1)),
                        _ => align(p, q).and_then(|(u, v, s)| (if *op == BinOp::Add { u.checked_add(v) } else { u.checked_sub(v) }).map(|m| (m, s))),
                    };
                    r.map(|(m, s)| show_dec(m, s)).ok_or_else(|| "the constant is too large".to_string())
                }
                _ => Err(format!("the operator {} is not allowed in a constant (use + - * and :)", op.text().to_uppercase())),
            }
        }
        Expr::Call(n, _, _) => Err(format!("a call of {}() is not constant", n.to_uppercase())),
        _ => Err("only literals, true, false, the marks, other constants, enum members, - + * and : are allowed".into()),
    }
}

/// The members of an `ENUM` with their values: each is `explicit` or one more than the one before,
/// the first 0.  `Err` names a value that is not an integer constant.
pub fn enum_values(members: &[EnumMember], consts: &ConstMap) -> Result<Vec<i128>, (String, String)> {
    let mut next: i128 = 0;
    let mut out = Vec::new();
    for m in members {
        let v = match &m.value {
            Some(e) => {
                let t = eval(e, consts).map_err(|why| (m.name.clone(), why))?;
                match parse_dec(&t) {
                    Some((x, 0)) => x,
                    _ => return Err((m.name.clone(), format!("{:?} is not an integer", t))),
                }
            }
            None => next,
        };
        out.push(v);
        next = v + 1;
    }
    Ok(out)
}

/// Every constant a program declares (CONST and enum members, in source order, nested blocks included)
/// added to `base` (the EQUATEs).  `errors` collects what is not constant or declared twice.
pub fn collect(stmts: &[Stmt], base: &ConstMap) -> (ConstMap, Vec<(Span, String)>) {
    let mut map = base.clone();
    let mut errors: Vec<(Span, String)> = Vec::new();
    let mut declared: BTreeMap<String, Span> = BTreeMap::new();
    walk::walk_stmts(stmts, &mut |s| match &s.kind {
        StmtKind::Const { name, value } => {
            if declared.insert(name.clone(), s.span).is_some() {
                errors.push((s.span, format!("{} is declared twice", name.to_uppercase())));
                return;
            }
            match eval(value, &map) {
                Ok(t) => {
                    let sp = value.span();
                    map.insert(name.clone(), literal_expr(&t, sp));
                }
                Err(why) => errors.push((value.span(), format!("CONST {} is not a constant expression: {}", name.to_uppercase(), why))),
            }
        }
        StmtKind::Enum { name, members, .. } => match enum_values(members, &map) {
            Ok(vals) => {
                for (m, v) in members.iter().zip(vals) {
                    let full = format!("{}.{}", name, m.name);
                    if declared.insert(full.clone(), s.span).is_some() {
                        errors.push((s.span, format!("{} is declared twice", full.to_uppercase())));
                        continue;
                    }
                    map.insert(full, Expr::Num(v.to_string(), s.span));
                }
            }
            Err((m, why)) => errors.push((s.span, format!("ENUM {} member {} is not an integer constant: {}", name.to_uppercase(), m.to_uppercase(), why))),
        },
        _ => {}
    });
    (map, errors)
}

/// A constant's value written back as an expression (numbers as numbers, anything else as text).
pub fn literal_expr(t: &str, span: Span) -> Expr {
    if parse_dec(t).is_some() && show_dec(parse_dec(t).unwrap().0, parse_dec(t).unwrap().1) == t {
        Expr::Num(t.to_string(), span)
    } else {
        Expr::Str(t.to_string(), Layout('\''), span)
    }
}
