// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The canonical sentence of a query tree: the tree written back as the English-like sentence the
//! parser reads (`ast` is the tree, `parse` the other direction).  The sentence is a view of the
//! tree, so a sentence that does not parse back to the SAME tree is never returned:
//! `sentence_of_tree` checks that every time and refuses with the reason when it cannot (a field
//! named like a keyword, a number the lexer does not read, ...).
//!
//! The order is fixed: verb, file, record ids, USING, columns (with their TOTAL / PERCENT / MIN /
//! MAX / AVERAGE prefixes and AS names), WHERE, WHEN, BY, PER, BREAK ON, NO DETAIL, NO ID,
//! LIMIT, HEADING, FOOTING, TO.  Keywords are upper case; names are as the tree has them.

use crate::ast::*;
use crate::error::QueryError;
use crate::parse::{default_binding, parse};
use text::json::Json;

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// A name inside `any(... for x in rel)` is written with the binding in front.
fn expr(e: &Expr, binds: &[String]) -> String {
    let Some(b) = binds.last() else { return e.text() };
    match e {
        Expr::Id => format!("{}.ID", b),
        Expr::Path(p) => format!("{}.{}", b, p.text()),
        Expr::Agg(f, p) => format!("{}({}.{})", f.name().to_uppercase(), b, p.text()),
        Expr::Bucket(u, p) => format!("{}({}.{})", u.name().to_uppercase(), b, p.text()),
    }
}

fn operand(o: &Operand) -> String {
    match o {
        Operand::Str(s) => quote(s),
        Operand::Num(n) => n.clone(),
        Operand::Bool(true) => "TRUE".into(),
        Operand::Bool(false) => "FALSE".into(),
        Operand::Param(p) => format!(":{}", p),
        Operand::Today(0) => "TODAY".into(),
        Operand::Today(d) if *d > 0 => format!("TODAY + {}", d),
        Operand::Today(d) => format!("TODAY - {}", d.unsigned_abs()),
        Operand::TodayMonths(0) => "TODAY".into(),
        Operand::TodayMonths(m) => format!("TODAY {} {} {}", if *m > 0 { '+' } else { '-' }, m.unsigned_abs(), if m.unsigned_abs() == 1 { "MONTH" } else { "MONTHS" }),
        Operand::Now => "NOW".into(),
        Operand::Field(p, q) => format!("{}{}", quant_word(*q), p.text()),
    }
}

fn quant_word(q: Option<Quant>) -> &'static str {
    match q {
        None => "",
        Some(Quant::Any) => "ANY ",
        Some(Quant::Every) => "EVERY ",
        Some(Quant::No) => "NO ",
    }
}

/// The right side of a comparison: a field of the related record is written with the binding in front, as on the left.
fn rhs(o: &Operand, binds: &[String]) -> String {
    match (o, binds.last()) {
        (Operand::Field(p, q), Some(b)) => format!("{}{}.{}", quant_word(*q), b, p.text()),
        _ => operand(o),
    }
}

fn period(p: &Period) -> String {
    let unit = |u: &Unit| u.name().to_uppercase();
    match p {
        Period::This(u) => format!("THIS {}", unit(u)),
        Period::Last(u) => format!("LAST {}", unit(u)),
        Period::LastN(n, u) => format!("LAST {} {}{}", n, unit(u), if *n == 1 { "" } else { "S" }),
        Period::Month(o) => format!("MONTH {}", operand(o)),
        Period::Year(o) => format!("YEAR {}", operand(o)),
    }
}

/// A condition as one term of a larger one: a group of AND / OR goes in parentheses.
fn term(c: &Cond, binds: &[String]) -> String {
    match c {
        Cond::And(_) | Cond::Or(_) => format!("({})", cond(c, binds)),
        _ => cond(c, binds),
    }
}

fn test(t: &Test, binds: &[String]) -> String {
    let quant = match t.quant {
        Quant::Any => "",
        Quant::Every => "EVERY ",
        Quant::No => "NO ",
    };
    let e = expr(&t.expr, binds);
    let rest = match &t.op {
        Op::Eq(o) => format!(" = {}", rhs(o, binds)),
        Op::Ne(o) => format!(" <> {}", rhs(o, binds)),
        Op::Lt(o) => format!(" < {}", rhs(o, binds)),
        Op::Le(o) => format!(" <= {}", rhs(o, binds)),
        Op::Gt(o) => format!(" > {}", rhs(o, binds)),
        Op::Ge(o) => format!(" >= {}", rhs(o, binds)),
        Op::Between(a, b) => format!(" BETWEEN {} AND {}", operand(a), operand(b)),
        Op::In(v) => match v.as_slice() {
            [Operand::Param(p)] => format!(" IN :{}", p),
            _ => format!(" IN [{}]", v.iter().map(operand).collect::<Vec<_>>().join(", ")),
        },
        Op::Like(o) => format!(" LIKE {}", operand(o)),
        Op::Regex(o) => format!(" MATCHES REGEX {}", operand(o)),
        Op::IsEmpty => " IS EMPTY".into(),
        Op::IsMissing => " IS EMPTY".into(),
        Op::IsInvalid => " IS INVALID".into(),
        Op::IsTrue => String::new(),
        Op::InPeriod(p) => format!(" IN {}", period(p)),
    };
    // `ANY f <> x` is "some value differs"; a plain `f <> x` is NOT (f = x), a different tree.
    let any = if t.quant == Quant::Any && matches!(t.op, Op::Ne(_)) { "ANY " } else { "" };
    format!("{}{}{}{}", any, quant, e, rest)
}

fn cond(c: &Cond, binds: &[String]) -> String {
    match c {
        Cond::And(v) => v.iter().map(|x| term(x, binds)).collect::<Vec<_>>().join(" AND "),
        Cond::Or(v) => v.iter().map(|x| term(x, binds)).collect::<Vec<_>>().join(" OR "),
        Cond::Not(x) => match x.as_ref() {
            // IS NOT EMPTY reads better than NOT field IS EMPTY, and is the same tree
            Cond::Test(t) if t.quant == Quant::Any && matches!(t.op, Op::IsEmpty | Op::IsMissing | Op::IsInvalid) => {
                let word = match t.op {
                    Op::IsEmpty | Op::IsMissing => "EMPTY",
                    _ => "INVALID",
                };
                format!("{} IS NOT {}", expr(&t.expr, binds), word)
            }
            // `f <> x` is the sentence form of NOT (f = x)
            Cond::Test(t) if t.quant == Quant::Any && matches!(t.op, Op::Eq(_)) => {
                let Op::Eq(o) = &t.op else { unreachable!() };
                format!("{} <> {}", expr(&t.expr, binds), operand(o))
            }
            other => format!("NOT {}", term(other, binds)),
        },
        Cond::Group(p, x) | Cond::Every(p, x) => {
            let word = if matches!(c, Cond::Every(..)) { "every" } else { "any" };
            let mut b = default_binding(&p.text());
            if binds.iter().any(|o| o.eq_ignore_ascii_case(&b)) {
                b = "x".into();
            }
            let rel = match binds.last() {
                Some(o) => format!("{}.{}", o, p.text()),
                None => p.text(),
            };
            let mut inner = binds.to_vec();
            inner.push(b.clone());
            // a group is `any(condition for x in rel)`; "no" of it is NOT any(...), written NOT
            format!("{}({} for {} in {})", word, cond(x, &inner), b, rel)
        }
        Cond::Test(t) => test(t, binds),
    }
}

impl Query {
    /// The sentence of this query, as the parser reads it.  It is NOT checked to parse back: use
    /// `sentence_of_tree` for that.
    pub fn to_sentence(&self) -> String {
        let mut out: Vec<String> = Vec::new();
        out.push(match self.verb() {
            Verb::List => "LIST".into(),
            Verb::Count => "COUNT".into(),
            Verb::CountDistinct => "COUNT DISTINCT".into(),
            Verb::Sum => "SUM".into(),
            Verb::Average => "AVERAGE".into(),
            Verb::Min => "MIN".into(),
            Verb::Max => "MAX".into(),
            Verb::Select => "SELECT".into(),
        });
        out.push(self.file.clone());
        for id in self.ids.iter().flatten() {
            out.push(quote(id));
        }
        if let Some(u) = &self.using {
            out.push(format!("USING {}", u));
        }
        for c in &self.columns {
            for a in &c.accum {
                out.push(
                    match a {
                        AggFn::Sum => "TOTAL",
                        AggFn::Average => "AVERAGE",
                        AggFn::Min => "MIN",
                        AggFn::Max => "MAX",
                        AggFn::Count => "COUNT",
                    }
                    .into(),
                );
            }
            if c.percent {
                out.push("PERCENT".into());
            }
            out.push(expr(&c.expr, &[]));
            if let Some(n) = &c.as_name {
                out.push(format!("AS {}", n));
            }
        }
        if let Some(s) = &self.select {
            out.push(format!("WHERE {}", cond(s, &[])));
        }
        for w in &self.when {
            out.push(format!("WHEN {}", cond(w, &[])));
        }
        for k in &self.sort {
            out.push(format!("BY {}{}{}{}", expr(&k.expr, &[]), if k.explode { " EXPLODE" } else { "" }, if k.natural { " NATURAL" } else { "" }, if k.desc { " DESC" } else { "" }));
        }
        for k in &self.per {
            out.push(format!("PER {}{}", expr(&k.expr, &[]), if k.explode { " EXPLODE" } else { "" }));
        }
        for e in &self.break_on {
            out.push(format!("BREAK ON {}", expr(e, &[])));
        }
        if self.no_detail {
            out.push("NO DETAIL".into());
        }
        if self.no_id {
            out.push("NO ID".into());
        }
        if let Some(n) = self.limit {
            out.push(format!("LIMIT {}", n));
        }
        if let Some(h) = &self.heading {
            out.push(format!("HEADING {}", quote(h)));
        }
        if let Some(f) = &self.footing {
            out.push(format!("FOOTING {}", quote(f)));
        }
        if let Some(t) = &self.to {
            out.push(format!("TO {}", t));
        }
        out.join(" ")
    }
}

/// The canonical sentence of a query tree, or why there is none: the tree is not a query, or its
/// sentence would not parse back to the same tree.
pub fn sentence_of_tree(tree: &Json) -> Result<String, QueryError> {
    let q = Query::from_json(tree)?;
    let sentence = q.to_sentence();
    let back = parse(&sentence).map_err(|e| QueryError::new("query.not_expressible", format!("this query cannot be written as a sentence ({}): the tree is still valid", e.message)))?;
    if back.to_json().to_text() != q.to_json().to_text() {
        return Err(QueryError::new("query.not_expressible", "this query cannot be written as a sentence that reads back as the same query: the tree is still valid".to_string()));
    }
    Ok(sentence)
}
