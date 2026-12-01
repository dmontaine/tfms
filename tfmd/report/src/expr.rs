// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A report's formulas: a SMALL arithmetic language, read-only and total (it cannot loop, call a program or
//! reach outside the row).  Numbers, the names of the data's columns, `:param`, `+ - * /`, parentheses,
//! unary minus, and `round(x, n)` and `abs(x)`.  It is NOT BASIC and not the query engine: stage 1 of the
//! report writer evaluates it itself, with exact decimals.  A column holding several values (a group of the
//! record) gives a list and the arithmetic works element by element (`QTY * PRICE` is the list of line
//! totals); a number beside a list is used with each element.  A value that is not a number, a missing
//! value and a division by zero give an EMPTY result, never a wrong number.

use text::Decimal;

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Num(Decimal),
    Name(String),
    Param(String),
    Neg(Box<Expr>),
    Bin(char, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(String),
    Ident(String),
    Param(String),
    Op(char),
}

fn lex(src: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch.is_ascii_digit() {
            let s = i;
            while i < c.len() && c[i].is_ascii_digit() {
                i += 1;
            }
            if i + 1 < c.len() && c[i] == '.' && c[i + 1].is_ascii_digit() {
                i += 1;
                while i < c.len() && c[i].is_ascii_digit() {
                    i += 1;
                }
            }
            out.push(Tok::Num(c[s..i].iter().collect()));
        } else if ch.is_alphabetic() || ch == '_' {
            let s = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '.') {
                i += 1;
            }
            out.push(Tok::Ident(c[s..i].iter().collect()));
        } else if ch == ':' {
            let s = i + 1;
            i += 1;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            if i == s {
                return Err("a parameter is :name".into());
            }
            out.push(Tok::Param(c[s..i].iter().collect()));
        } else if "+-*/(),".contains(ch) {
            out.push(Tok::Op(ch));
            i += 1;
        } else {
            return Err(format!("{:?} is not part of a formula (numbers, column names, :parameters, + - * / and parentheses)", ch));
        }
    }
    Ok(out)
}

/// How deeply a formula may nest (brackets, unary minus, function arguments, and every `+ - * /` of a chain: each is a level
/// of the tree): the limits registry's "Formula nesting".  Counted on the way down.
pub const MAX_DEPTH: usize = limits::FORMULA_DEPTH;

struct P {
    t: Vec<Tok>,
    i: usize,
    /// The levels around the cursor.
    level: usize,
}

impl P {
    /// One level deeper; refused where the depth passes the limit.
    fn down(&mut self) -> Result<(), String> {
        if self.level >= MAX_DEPTH {
            return Err(format!("the formula is nested too deep: at most {} levels of brackets, signs and operators in a row", MAX_DEPTH));
        }
        self.level += 1;
        Ok(())
    }
    fn up(&mut self, n: usize) {
        self.level = self.level.saturating_sub(n);
    }
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn op(&mut self, c: char) -> bool {
        if self.peek() == Some(&Tok::Op(c)) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn sum(&mut self) -> Result<Expr, String> {
        let mut l = self.product()?;
        let mut links = 0;
        loop {
            let o = if self.op('+') {
                '+'
            } else if self.op('-') {
                '-'
            } else {
                self.up(links);
                return Ok(l);
            };
            self.down()?;
            links += 1;
            let r = self.product()?;
            l = Expr::Bin(o, Box::new(l), Box::new(r));
        }
    }
    fn product(&mut self) -> Result<Expr, String> {
        let mut l = self.unary()?;
        let mut links = 0;
        loop {
            let o = if self.op('*') {
                '*'
            } else if self.op('/') {
                '/'
            } else {
                self.up(links);
                return Ok(l);
            };
            self.down()?;
            links += 1;
            let r = self.unary()?;
            l = Expr::Bin(o, Box::new(l), Box::new(r));
        }
    }
    fn unary(&mut self) -> Result<Expr, String> {
        if self.op('-') {
            self.down()?;
            let e = self.unary()?;
            self.up(1);
            return Ok(Expr::Neg(Box::new(e)));
        }
        self.atom()
    }
    fn atom(&mut self) -> Result<Expr, String> {
        let Some(t) = self.t.get(self.i).cloned() else { return Err("the formula ends where a value was expected".into()) };
        self.i += 1;
        match t {
            Tok::Num(n) => Decimal::parse(&n).map(Expr::Num).map_err(|e| format!("{}: {}", n, e)),
            Tok::Param(p) => Ok(Expr::Param(p)),
            Tok::Ident(name) => {
                if self.op('(') {
                    let mut args = Vec::new();
                    if !self.op(')') {
                        loop {
                            self.down()?;
                            args.push(self.sum()?);
                            self.up(1);
                            if self.op(')') {
                                break;
                            }
                            if !self.op(',') {
                                return Err(format!("{}( is closed with )", name));
                            }
                        }
                    }
                    let want = match name.to_ascii_lowercase().as_str() {
                        "round" => 2,
                        "abs" => 1,
                        _ => return Err(format!("{} is not a function of formulas (round and abs)", name)),
                    };
                    if args.len() != want {
                        return Err(format!("{} takes {} argument(s), not {}", name.to_ascii_lowercase(), want, args.len()));
                    }
                    Ok(Expr::Call(name.to_ascii_lowercase(), args))
                } else {
                    Ok(Expr::Name(name))
                }
            }
            Tok::Op('(') => {
                self.down()?;
                let e = self.sum()?;
                self.up(1);
                if !self.op(')') {
                    return Err("a ( is not closed".into());
                }
                Ok(e)
            }
            Tok::Op(c) => Err(format!("{:?} where a value was expected", c)),
        }
    }
}

/// Reads a formula.
pub fn parse(src: &str) -> Result<Expr, String> {
    let t = lex(src)?;
    if t.is_empty() {
        return Err("the formula is empty".into());
    }
    let mut p = P { t, i: 0, level: 0 };
    let e = p.sum()?;
    if p.i != p.t.len() {
        return Err(format!("{:?} does not belong here", p.t[p.i]));
    }
    Ok(e)
}

impl Expr {
    /// The column names and parameter names the formula uses.
    pub fn uses(&self, names: &mut Vec<String>, params: &mut Vec<String>) {
        match self {
            Expr::Num(_) => {}
            Expr::Name(n) => names.push(n.clone()),
            Expr::Param(p) => params.push(p.clone()),
            Expr::Neg(e) => e.uses(names, params),
            Expr::Bin(_, a, b) => {
                a.uses(names, params);
                b.uses(names, params);
            }
            Expr::Call(_, args) => args.iter().for_each(|a| a.uses(names, params)),
        }
    }
}

/// A value of a formula: one number or a list of them; None is "no number".
#[derive(Debug, Clone, PartialEq)]
pub enum V {
    S(Option<Decimal>),
    L(Vec<Option<Decimal>>),
}

/// What a formula reads.
pub trait Env {
    /// The value of a column in the current scope; None when there is no such column.
    fn name(&self, n: &str) -> Option<V>;
    fn param(&self, n: &str) -> Option<V>;
}

fn op2(o: char, a: Option<Decimal>, b: Option<Decimal>) -> Option<Decimal> {
    let (a, b) = (a?, b?);
    match o {
        '+' => a.add(&b).ok(),
        '-' => a.sub(&b).ok(),
        '*' => a.mul(&b).ok(),
        _ => {
            if b.is_zero() {
                None
            } else {
                a.div(&b).ok()
            }
        }
    }
}

fn map1(v: V, f: &dyn Fn(Decimal) -> Option<Decimal>) -> V {
    match v {
        V::S(x) => V::S(x.and_then(f)),
        V::L(l) => V::L(l.into_iter().map(|x| x.and_then(f)).collect()),
    }
}

fn zip(o: char, a: V, b: V) -> V {
    match (a, b) {
        (V::S(x), V::S(y)) => V::S(op2(o, x, y)),
        (V::L(l), V::S(y)) => V::L(l.into_iter().map(|x| op2(o, x, y)).collect()),
        (V::S(x), V::L(l)) => V::L(l.into_iter().map(|y| op2(o, x, y)).collect()),
        (V::L(l), V::L(m)) => {
            let n = l.len().max(m.len());
            V::L((0..n).map(|i| op2(o, l.get(i).copied().flatten(), m.get(i).copied().flatten())).collect())
        }
    }
}

pub fn eval(e: &Expr, env: &dyn Env) -> Result<V, String> {
    Ok(match e {
        Expr::Num(n) => V::S(Some(*n)),
        Expr::Name(n) => env.name(n).ok_or_else(|| format!("there is no column {}", n))?,
        Expr::Param(p) => env.param(p).ok_or_else(|| format!("there is no parameter {}", p))?,
        Expr::Neg(x) => map1(eval(x, env)?, &|d| Some(d.neg())),
        Expr::Bin(o, a, b) => zip(*o, eval(a, env)?, eval(b, env)?),
        Expr::Call(f, args) => {
            let x = eval(&args[0], env)?;
            if f == "abs" {
                map1(x, &|d| Some(d.abs()))
            } else {
                let places = match eval(&args[1], env)? {
                    V::S(Some(n)) => n.to_i64().filter(|n| (0..=28).contains(n)),
                    _ => None,
                };
                let Some(p) = places else { return Err("round(x, n): n is a whole number from 0 to 28".into()) };
                map1(x, &|d| Some(d.round(p as u8)))
            }
        }
    })
}
