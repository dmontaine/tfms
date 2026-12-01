// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The rules of forms (studio API section 2): the `when` of a rule.
//!
//! A rule's `when` is a **query condition** - the one condition language of tfmd (`query::parse::parse_condition`): a tree of
//! `AND` / `OR` / `NOT`, `=` `<>` `<` `>` `<=` `>=`, `BETWEEN`, `IN [..]`, `IS [NOT] EMPTY`, a bare boolean field, a ref followed
//! with the dot (`holder.region`).  This module has **no parser of its own**: it reads the query crate's tree and keeps the part
//! a form can decide on the values it holds (the evaluator below).  A rule reads single-valued fields of the form only; a list
//! test, a LIKE, a period or a related record's condition belongs in a query and is refused here, saying so.
//!
//! Everything is decided on the stored form of the values and the catalog's type of the field:
//!
//! * numbers compare as decimals, text, refs and the ISO forms of date, time and datetime compare
//!   by code point, booleans are `1` and `0`;
//! * an empty value equals only an empty value; against anything else `=`, `<`, `>`, `<=`, `>=`
//!   are false and `<>` is true; a value that is not valid for a numeric field is not comparable
//!   in the same way;
//! * a bare boolean field (or TRUE / FALSE) is a condition;
//! * AND, OR and NOT are two-valued.
//!
//! The browser evaluates the same rules from the tree the server freezes into the form (`expr_json`; `console/src/rules.js`);
//! the corpus in `api/tests/rules_corpus.json` is run through both.

use auth::jx;
use query::ast::{Cond, Expr as QExpr, Op, Operand as QOperand, Quant};
use std::cmp::Ordering;
use text::json::Json;

/// How a type's values compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fam {
    /// text, ref, date, time, datetime: by code point (the ISO forms sort as they read).
    Text,
    /// number, integer: as decimals.
    Num,
    /// boolean: `1` and `0`.
    Bool,
}

/// The type of a field as a rule sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RType {
    pub fam: Fam,
    /// `date`, `time` or `datetime`: constants must be valid ISO forms of it.
    pub iso: Option<&'static str>,
    /// The field holds a list of values (a test of it says ANY, EVERY or NO).
    pub multi: bool,
}

impl RType {
    pub fn parse(name: &str) -> Option<RType> {
        let n = name.trim().to_ascii_lowercase();
        let n = n.split('(').next().unwrap_or("");
        Some(match n {
            "text" | "ref" | "auto" => RType { fam: Fam::Text, iso: None, multi: false },
            "number" | "integer" => RType { fam: Fam::Num, iso: None, multi: false },
            "date" => RType { fam: Fam::Text, iso: Some("date"), multi: false },
            "time" => RType { fam: Fam::Text, iso: Some("time"), multi: false },
            "datetime" => RType { fam: Fam::Text, iso: Some("datetime"), multi: false },
            "boolean" => RType { fam: Fam::Bool, iso: None, multi: false },
            _ => return None,
        })
    }

    /// The kind as a person names it, in a message.
    pub fn kind_name(&self) -> &'static str {
        match (self.iso, self.fam) {
            (Some(k), _) => k,
            (None, Fam::Num) => "number",
            (None, Fam::Bool) => "boolean",
            (None, Fam::Text) => "text",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleError {
    pub code: &'static str,
    pub message: String,
    /// Byte offset in the `when` text.
    pub at: usize,
}

fn err<T>(at: usize, code: &'static str, message: impl Into<String>) -> Result<T, RuleError> {
    Err(RuleError { code, message: message.into(), at })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operand {
    /// A field of the form (its key, lower-cased; `holder.region` for a ref followed with the dot).
    Field(String),
    Str(String),
    Num(String),
    Bool(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Or(Vec<Expr>),
    And(Vec<Expr>),
    Not(Box<Expr>),
    /// `op` is one of eq, ne, lt, gt, le, ge.
    Cmp(&'static str, Operand, Operand, usize),
    /// A comparison with ANY / EVERY / NO written on a side (`None`: written with none): over the values of a list field, or of
    /// a single one.  `op` as for `Cmp`.
    Qc(&'static str, Operand, Option<Quant>, Operand, Option<Quant>, usize),
    In(Operand, Vec<Operand>, usize),
    IsEmpty(Operand, bool),
    Bare(Operand, usize),
}

// ---- reading a condition ------------------------------------------------------------------------

/// Reads a rule's `when`: the query condition language, over the form's file `file`.  The retired words and forms are refused as
/// the query language refuses them (`->` names `.`, a bare list comparison names ANY).
pub fn parse(file: &str, src: &str) -> Result<Expr, RuleError> {
    if src.trim().is_empty() {
        return err(0, "rule.syntax", "the rule is empty");
    }
    let q = query::parse::parse_condition(file, src).map_err(|e| {
        let mut message = e.message.clone();
        for s in &e.suggestions {
            if !message.contains(s.as_str()) {
                message.push_str(&format!(" (use {})", s));
            }
        }
        RuleError { code: e.code, message, at: e.pos.map_or(0, |p| p.0) }
    })?;
    match &q.select {
        Some(c) => from_cond(c),
        None => err(0, "rule.syntax", "the rule is empty"),
    }
}

/// Reads a frozen rule's `when`: the sentence's words, or (when a rule was written as a tree) the tree's JSON text.
pub fn parse_frozen(file: &str, src: &str) -> Result<Expr, RuleError> {
    if src.trim_start().starts_with('{') {
        let j = text::json::parse(src).map_err(|e| RuleError { code: "rule.syntax", message: e.to_string(), at: 0 })?;
        let c = query::ast::cond_from(&j).map_err(|e| RuleError { code: e.code, message: e.message, at: 0 })?;
        return from_cond(&c);
    }
    parse(file, src)
}

fn operand(o: &QOperand, at: usize) -> Result<Operand, RuleError> {
    Ok(match o {
        QOperand::Str(s) => Operand::Str(s.clone()),
        QOperand::Num(n) => Operand::Num(n.clone()),
        QOperand::Bool(b) => Operand::Bool(*b),
        // another field of the form's record (a ref followed with the dot is the key `holder.region`)
        QOperand::Field(p, _) => Operand::Field(p.text().to_ascii_lowercase()),
        _ => return err(at, "rule.unsupported", "a rule compares a field with text, a number, TRUE or FALSE; a parameter, TODAY or NOW is not known to a form"),
    })
}

fn field(e: &QExpr, at: usize) -> Result<Operand, RuleError> {
    match e {
        QExpr::Path(p) => Ok(Operand::Field(p.text().to_ascii_lowercase())),
        QExpr::Id => Ok(Operand::Field("id".into())),
        _ => err(at, "rule.unsupported", "a rule reads fields of the form, not totals"),
    }
}

/// The query condition as the form's evaluator reads it.
pub fn from_cond(c: &Cond) -> Result<Expr, RuleError> {
    Ok(match c {
        Cond::And(v) => Expr::And(v.iter().map(from_cond).collect::<Result<_, _>>()?),
        Cond::Or(v) => Expr::Or(v.iter().map(from_cond).collect::<Result<_, _>>()?),
        Cond::Not(x) => Expr::Not(Box::new(from_cond(x)?)),
        Cond::Group(p, _) | Cond::Every(p, _) => return err(p.at(), "rule.unsupported", "a rule reads the fields of the form: a condition over related records or the rows of a group belongs in a query"),
        Cond::Test(t) => {
            let at = t.at;
            let f = field(&t.expr, at)?;
            // a comparison that says ANY / EVERY / NO on a side keeps the quantifiers: its fields may hold lists
            let (name, rhs) = match &t.op {
                Op::Eq(o) => ("eq", Some(o)),
                Op::Ne(o) => ("ne", Some(o)),
                Op::Lt(o) => ("lt", Some(o)),
                Op::Le(o) => ("le", Some(o)),
                Op::Gt(o) => ("gt", Some(o)),
                Op::Ge(o) => ("ge", Some(o)),
                _ => ("", None),
            };
            if let Some(o) = rhs {
                let rq = match o {
                    QOperand::Field(_, q) => *q,
                    _ => None,
                };
                let lq = if t.bare { None } else { Some(t.quant) };
                if lq.is_some() || rq.is_some() {
                    return Ok(Expr::Qc(name, f, lq, operand(o, at)?, rq, at));
                }
            }
            let e = match &t.op {
                Op::Eq(o) => Expr::Cmp("eq", f, operand(o, at)?, at),
                Op::Ne(o) => Expr::Cmp("ne", f, operand(o, at)?, at),
                Op::Lt(o) => Expr::Cmp("lt", f, operand(o, at)?, at),
                Op::Le(o) => Expr::Cmp("le", f, operand(o, at)?, at),
                Op::Gt(o) => Expr::Cmp("gt", f, operand(o, at)?, at),
                Op::Ge(o) => Expr::Cmp("ge", f, operand(o, at)?, at),
                Op::Between(a, b) => Expr::And(vec![Expr::Cmp("ge", f.clone(), operand(a, at)?, at), Expr::Cmp("le", f, operand(b, at)?, at)]),
                Op::In(v) => Expr::In(f, v.iter().map(|o| operand(o, at)).collect::<Result<_, _>>()?, at),
                Op::IsEmpty | Op::IsMissing => Expr::IsEmpty(f, false),
                Op::IsTrue => Expr::Bare(f, at),
                _ => return err(at, "rule.unsupported", "a rule uses = <> < > <= >=, BETWEEN, IN [..], IS EMPTY and a boolean field; LIKE, a pattern, IS INVALID and a period belong in a query"),
            };
            // the right side's own quantifier (`a = NO b`); a rule reads single values, so it only negates
            let right_no = matches!(&t.op, Op::Eq(QOperand::Field(_, Some(Quant::No))) | Op::Ne(QOperand::Field(_, Some(Quant::No))) | Op::Lt(QOperand::Field(_, Some(Quant::No))) | Op::Le(QOperand::Field(_, Some(Quant::No))) | Op::Gt(QOperand::Field(_, Some(Quant::No))) | Op::Ge(QOperand::Field(_, Some(Quant::No))));
            let e = if right_no { Expr::Not(Box::new(e)) } else { e };
            if t.quant == Quant::No {
                Expr::Not(Box::new(e))
            } else {
                e
            }
        }
    })
}

fn operand_json(o: &Operand) -> Json {
    match o {
        Operand::Field(f) => jx::obj(vec![("k", jx::s("field")), ("v", jx::s(f))]),
        Operand::Str(s) => jx::obj(vec![("k", jx::s("str")), ("v", jx::s(s))]),
        Operand::Num(n) => jx::obj(vec![("k", jx::s("num")), ("v", jx::s(n))]),
        Operand::Bool(b) => jx::obj(vec![("k", jx::s("bool")), ("v", jx::b(*b))]),
    }
}

/// The tree the server freezes into a form for the browser's evaluator (`console/src/rules.js` `evaluate`).
pub fn expr_json(e: &Expr) -> Json {
    match e {
        Expr::Or(v) => jx::obj(vec![("t", jx::s("or")), ("items", Json::Arr(v.iter().map(expr_json).collect()))]),
        Expr::And(v) => jx::obj(vec![("t", jx::s("and")), ("items", Json::Arr(v.iter().map(expr_json).collect()))]),
        Expr::Not(x) => jx::obj(vec![("t", jx::s("not")), ("x", expr_json(x))]),
        Expr::Cmp(op, l, r, _) => jx::obj(vec![("t", jx::s("cmp")), ("op", jx::s(op)), ("l", operand_json(l)), ("r", operand_json(r))]),
        Expr::Qc(op, l, lq, r, rq, _) => {
            let q = |q: &Option<Quant>| jx::s(match q.unwrap_or(Quant::Any) {
                Quant::Any => "any",
                Quant::Every => "every",
                Quant::No => "no",
            });
            jx::obj(vec![("t", jx::s("qcmp")), ("op", jx::s(op)), ("l", operand_json(l)), ("lq", q(lq)), ("r", operand_json(r)), ("rq", q(rq))])
        }
        Expr::In(l, items, _) => jx::obj(vec![("t", jx::s("in")), ("l", operand_json(l)), ("items", Json::Arr(items.iter().map(operand_json).collect()))]),
        Expr::IsEmpty(l, negated) => jx::obj(vec![("t", jx::s("isempty")), ("l", operand_json(l)), ("negated", jx::b(*negated))]),
        Expr::Bare(o, _) => jx::obj(vec![("t", jx::s("bare")), ("o", operand_json(o))]),
    }
}

// ---- checking a rule against the types ----------------------------------------------------------

/// What the checker asks of the form: the type of a form field and whether it is multivalued;
/// None when the form does not show such a field.
pub type FieldLookup<'a> = &'a dyn Fn(&str) -> Option<(RType, bool)>;

fn const_fam(o: &Operand) -> Option<Fam> {
    match o {
        Operand::Str(_) => Some(Fam::Text),
        Operand::Num(_) => Some(Fam::Num),
        Operand::Bool(_) => Some(Fam::Bool),
        Operand::Field(_) => None,
    }
}

fn op_name(o: &Operand) -> String {
    match o {
        Operand::Field(f) => f.clone(),
        Operand::Str(s) => format!("{:?}", s),
        Operand::Num(n) => n.clone(),
        Operand::Bool(b) => b.to_string(),
    }
}

fn iso_valid(kind: &str, s: &str) -> bool {
    use catalog::FieldType;
    let t = match kind {
        "date" => FieldType::Date,
        "time" => FieldType::Time,
        _ => FieldType::DateTime,
    };
    // a form rule reads the ISO 8601 form the form shows
    catalog::value::from_iso(&t, s).is_some()
}

/// Checks a parsed rule: every field is one the form shows and single-valued, and every comparison is
/// between things of one kind.  The first problem is returned.
pub fn check(e: &Expr, fields: FieldLookup) -> Result<(), RuleError> {
    fn ty_of(o: &Operand, at: usize, fields: FieldLookup) -> Result<Option<RType>, RuleError> {
        ty_of_q(o, at, fields, false)
    }
    /// `said`: ANY, EVERY or NO is written on this side, so a list field is allowed.
    fn ty_of_q(o: &Operand, at: usize, fields: FieldLookup, said: bool) -> Result<Option<RType>, RuleError> {
        match o {
            Operand::Field(f) => match fields(f) {
                None => err(at, "rule.unknown_field", format!("the rule reads {}, which is not a field the form shows", f)),
                Some((_, true)) if !said => err(at, "rule.multivalued", format!("the rule reads {}, which holds several values: say which is meant, with ANY, EVERY or NO in front of it", f)),
                Some((t, _)) => Ok(Some(t)),
            },
            _ => Ok(None),
        }
    }
    fn kinds(l: &Operand, a: RType, r: &Operand, b: RType, at: usize) -> Result<(), RuleError> {
        if a.fam != b.fam || a.iso != b.iso {
            return err(at, "rule.type", format!("{} ({}) and {} ({}) are different kinds and cannot be compared", op_name(l), a.kind_name(), op_name(r), b.kind_name()));
        }
        Ok(())
    }
    fn fits(c: &Operand, t: RType, at: usize) -> Result<(), RuleError> {
        let Some(cf) = const_fam(c) else { return Ok(()) };
        if cf != t.fam {
            return err(at, "rule.type", format!("a {} is compared with a {} field", match cf { Fam::Text => "text", Fam::Num => "number", Fam::Bool => "TRUE or FALSE" }, match t.fam { Fam::Text => "text", Fam::Num => "numeric", Fam::Bool => "boolean" }));
        }
        if let (Some(kind), Operand::Str(s)) = (t.iso, c) {
            if !s.is_empty() && !iso_valid(kind, s) {
                return err(at, "rule.type", format!("{:?} is not a valid {} (a rule reads the ISO 8601 form the form shows)", s, kind));
            }
        }
        Ok(())
    }
    /// The two sides of one comparison (a `Cmp` and a `Qc` alike) are of one kind.
    fn cmp_check(name: &str, l: &Operand, lt: Option<RType>, r: &Operand, rt: Option<RType>, at: usize) -> Result<(), RuleError> {
        let fam = match (lt, rt) {
            (Some(a), Some(b)) => {
                kinds(l, a, r, b, at)?;
                Some(a)
            }
            (Some(a), None) => {
                fits(r, a, at)?;
                Some(a)
            }
            (None, Some(b)) => {
                fits(l, b, at)?;
                Some(b)
            }
            (None, None) => None,
        };
        if let Some(t) = fam {
            if t.fam == Fam::Bool && !matches!(name, "eq" | "ne") {
                return err(at, "rule.type", "a boolean is compared with = or <> only");
            }
        }
        Ok(())
    }
    match e {
        Expr::Or(v) | Expr::And(v) => v.iter().try_for_each(|x| check(x, fields)),
        Expr::Not(x) => check(x, fields),
        Expr::Cmp(name, l, r, at) => cmp_check(name, l, ty_of(l, *at, fields)?, r, ty_of(r, *at, fields)?, *at),
        Expr::Qc(name, l, lq, r, rq, at) => cmp_check(name, l, ty_of_q(l, *at, fields, lq.is_some())?, r, ty_of_q(r, *at, fields, rq.is_some())?, *at),
        Expr::In(l, items, at) => {
            let lt = ty_of(l, *at, fields)?;
            for i in items {
                let it = ty_of(i, *at, fields)?;
                match (lt, it) {
                    (Some(a), Some(b)) if a.fam != b.fam => return err(*at, "rule.type", "a list holds things of another kind than the field"),
                    (Some(a), None) => fits(i, a, *at)?,
                    (None, Some(b)) => fits(l, b, *at)?,
                    _ => {}
                }
            }
            Ok(())
        }
        Expr::IsEmpty(l, _) => ty_of(l, 0, fields).map(|_| ()),
        Expr::Bare(o, at) => match o {
            Operand::Bool(_) => Ok(()),
            Operand::Field(_) => match ty_of(o, *at, fields)? {
                Some(t) if t.fam == Fam::Bool => Ok(()),
                _ => err(*at, "rule.type", "a field alone is a condition only when it is boolean: compare it, or use IS EMPTY"),
            },
            _ => err(*at, "rule.type", "a text or number alone is not a condition"),
        },
    }
}

/// The fields a rule reads (lower case, once each, in order of appearance).
pub fn fields_of(e: &Expr) -> Vec<String> {
    fn op(o: &Operand, out: &mut Vec<String>) {
        if let Operand::Field(f) = o {
            if !out.contains(f) {
                out.push(f.clone());
            }
        }
    }
    fn walk(e: &Expr, out: &mut Vec<String>) {
        match e {
            Expr::Or(v) | Expr::And(v) => v.iter().for_each(|x| walk(x, out)),
            Expr::Not(x) => walk(x, out),
            Expr::Cmp(_, l, r, _) | Expr::Qc(_, l, _, r, _, _) => {
                op(l, out);
                op(r, out);
            }
            Expr::In(l, items, _) => {
                op(l, out);
                items.iter().for_each(|i| op(i, out));
            }
            Expr::IsEmpty(l, _) | Expr::Bare(l, _) => op(l, out),
        }
    }
    let mut out = Vec::new();
    walk(e, &mut out);
    out
}

// ---- evaluating --------------------------------------------------------------------------------

/// What evaluation asks of the record: a field's stored value ("" when empty) and its type.
pub trait Env {
    fn value(&self, field: &str) -> String;
    fn rtype(&self, field: &str) -> RType;
    /// The values of a field that holds a list (none when empty); a single-valued field gives its one value.
    fn values(&self, field: &str) -> Vec<String> {
        let v = self.value(field);
        if v.is_empty() {
            Vec::new()
        } else {
            vec![v]
        }
    }
}

fn valid_decimal(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    if i < b.len() && b[i] == b'-' {
        i += 1;
    }
    let ds = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i == ds {
        return false;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let fs = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == fs {
            return false;
        }
    }
    i == b.len()
}

/// Compares two valid decimals exactly.
fn dec_cmp(a: &str, b: &str) -> Ordering {
    fn split(s: &str) -> (bool, String, String) {
        let (neg, body) = match s.strip_prefix('-') {
            Some(r) => (true, r),
            None => (false, s),
        };
        let (i, f) = body.split_once('.').unwrap_or((body, ""));
        let i = i.trim_start_matches('0').to_string();
        let f = f.trim_end_matches('0').to_string();
        let zero = i.is_empty() && f.is_empty();
        (neg && !zero, i, f)
    }
    let (an, ai, af) = split(a);
    let (bn, bi, bf) = split(b);
    if an != bn {
        return if an { Ordering::Less } else { Ordering::Greater };
    }
    let mag = ai.len().cmp(&bi.len()).then_with(|| ai.cmp(&bi)).then_with(|| {
        let n = af.len().max(bf.len());
        let pa = format!("{:0<w$}", af, w = n);
        let pb = format!("{:0<w$}", bf, w = n);
        pa.cmp(&pb)
    });
    if an {
        mag.reverse()
    } else {
        mag
    }
}

fn op_val(o: &Operand, env: &dyn Env) -> (String, Option<RType>) {
    match o {
        Operand::Field(f) => (env.value(f), Some(env.rtype(f))),
        Operand::Str(s) => (s.clone(), None),
        Operand::Num(n) => (n.clone(), None),
        Operand::Bool(b) => ((if *b { "1" } else { "0" }).to_string(), None),
    }
}

/// `=`: equal, or both empty.
fn equal(l: &Operand, r: &Operand, env: &dyn Env) -> bool {
    let (lv, lt) = op_val(l, env);
    let (rv, rt) = op_val(r, env);
    if lv.is_empty() && rv.is_empty() {
        return true;
    }
    if lv.is_empty() || rv.is_empty() {
        return false;
    }
    matches!(order(&lv, lt, const_fam(l), &rv, rt, const_fam(r)), Some(Ordering::Equal))
}

fn order(lv: &str, lt: Option<RType>, lc: Option<Fam>, rv: &str, rt: Option<RType>, rc: Option<Fam>) -> Option<Ordering> {
    let fam = lt.map(|t| t.fam).or(rt.map(|t| t.fam)).or(lc).or(rc).unwrap_or(Fam::Text);
    // a constant of another kind than the field never compares (checking refuses such a rule)
    for (c, t) in [(lc, lt), (rc, rt)] {
        if let (Some(c), None) = (c, t) {
            if c != fam {
                return None;
            }
        }
    }
    match fam {
        Fam::Num => {
            if valid_decimal(lv) && valid_decimal(rv) {
                Some(dec_cmp(lv, rv))
            } else {
                None
            }
        }
        // code point order: the byte order of UTF-8
        Fam::Text | Fam::Bool => Some(lv.cmp(rv)),
    }
}

fn compare(name: &str, l: &Operand, r: &Operand, env: &dyn Env) -> bool {
    match name {
        "eq" => equal(l, r, env),
        "ne" => !equal(l, r, env),
        _ => {
            let (lv, lt) = op_val(l, env);
            let (rv, rt) = op_val(r, env);
            if lv.is_empty() || rv.is_empty() {
                return false;
            }
            match order(&lv, lt, const_fam(l), &rv, rt, const_fam(r)) {
                None => false,
                Some(o) => match name {
                    "lt" => o == Ordering::Less,
                    "gt" => o == Ordering::Greater,
                    "le" => o != Ordering::Greater,
                    _ => o != Ordering::Less,
                },
            }
        }
    }
}

/// A comparison with ANY / EVERY / NO: the left quantifier over the left side's values, and for each the right one over the right
/// side's.  `EVERY` over no values is false, `NO` over none is true.  Two single-valued fields with no quantifier of weight
/// (ANY) are compared as `compare` does (two empty values are equal).
fn qcompare(name: &str, l: &Operand, lq: Option<Quant>, r: &Operand, rq: Option<Quant>, env: &dyn Env) -> bool {
    let (lq, rq) = (lq.unwrap_or(Quant::Any), rq.unwrap_or(Quant::Any));
    let multi = |o: &Operand| matches!(o, Operand::Field(f) if env.rtype(f).multi);
    if !multi(l) && !multi(r) && lq == Quant::Any && rq == Quant::Any {
        return compare(name, l, r, env);
    }
    let values = |o: &Operand| -> Vec<String> {
        match o {
            Operand::Field(f) => env.values(f).into_iter().filter(|v| !v.is_empty()).collect(),
            _ => vec![op_val(o, env).0],
        }
    };
    let ty = |o: &Operand| match o {
        Operand::Field(f) => Some(env.rtype(f)),
        _ => None,
    };
    let (lt, rt, lc, rc) = (ty(l), ty(r), const_fam(l), const_fam(r));
    let (lv, rv) = (values(l), values(r));
    let pair = |a: &String, b: &String| -> bool {
        let o = order(a, lt, lc, b, rt, rc);
        match name {
            "eq" => o == Some(Ordering::Equal),
            "ne" => o != Some(Ordering::Equal),
            "lt" => o == Some(Ordering::Less),
            "gt" => o == Some(Ordering::Greater),
            "le" => matches!(o, Some(Ordering::Less | Ordering::Equal)),
            _ => matches!(o, Some(Ordering::Greater | Ordering::Equal)),
        }
    };
    let inner = |a: &String| match rq {
        Quant::Any => rv.iter().any(|b| pair(a, b)),
        Quant::Every => !rv.is_empty() && rv.iter().all(|b| pair(a, b)),
        Quant::No => !rv.iter().any(|b| pair(a, b)),
    };
    match lq {
        Quant::Any => lv.iter().any(inner),
        Quant::Every => !lv.is_empty() && lv.iter().all(inner),
        Quant::No => !lv.iter().any(inner),
    }
}

pub fn eval(e: &Expr, env: &dyn Env) -> bool {
    match e {
        Expr::Or(v) => v.iter().any(|x| eval(x, env)),
        Expr::And(v) => v.iter().all(|x| eval(x, env)),
        Expr::Not(x) => !eval(x, env),
        Expr::Cmp(name, l, r, _) => compare(name, l, r, env),
        Expr::Qc(name, l, lq, r, rq, _) => qcompare(name, l, *lq, r, *rq, env),
        Expr::In(l, items, _) => items.iter().any(|i| equal(l, i, env)),
        Expr::IsEmpty(l, negated) => {
            let (v, _) = op_val(l, env);
            v.is_empty() != *negated
        }
        Expr::Bare(o, _) => op_val(o, env).0 == "1",
    }
}

// ---- the effect of rules on a field --------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Then {
    Show,
    Hide,
    Require,
    Readonly,
}

impl Then {
    pub fn parse(s: &str) -> Option<Then> {
        Some(match s {
            "show" => Then::Show,
            "hide" => Then::Hide,
            "require" => Then::Require,
            "readonly" => Then::Readonly,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Then::Show => "show",
            Then::Hide => "hide",
            Then::Require => "require",
            Then::Readonly => "readonly",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldState {
    pub shown: bool,
    pub required: bool,
    pub readonly: bool,
}

/// What the rules that hold (`matched`) make of a field that is, before them, `base`.
///
/// Precedence, the same everywhere: `hide` beats `show`; **`require` beats `hide`** (a required
/// field is shown); `readonly` is a one-way switch.  A write is allowed when the form allows it
/// AND the field is not readonly: **`readonly` beats update** (`can_write`).
pub fn resolve_state(base: FieldState, matched: &[Then]) -> FieldState {
    let has = |t: Then| matched.contains(&t);
    let required = base.required || has(Then::Require);
    let readonly = base.readonly || has(Then::Readonly);
    let shown = required || (!has(Then::Hide) && (base.shown || has(Then::Show)));
    FieldState { shown, required, readonly }
}

pub fn can_write(form_allows: bool, st: &FieldState) -> bool {
    form_allows && !st.readonly
}

/// One rule of a form, read.
#[derive(Debug, Clone)]
pub struct Rule {
    pub when: Expr,
    pub then: Then,
    /// Lower-case field names.
    pub fields: Vec<String>,
}

/// The state of `field` for the record `env` holds, under `rules`.
pub fn state_of(rules: &[Rule], env: &dyn Env, field: &str, base: FieldState) -> FieldState {
    let f = field.to_ascii_lowercase();
    let matched: Vec<Then> = rules.iter().filter(|r| r.fields.iter().any(|x| *x == f) && eval(&r.when, env)).map(|r| r.then).collect();
    resolve_state(base, &matched)
}
