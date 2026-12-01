// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The query as data: what a sentence parses into and what the canonical JSON tree (specified
//! in `cleanroom/modules/query/tree.md`) holds. The sentence is a view of the tree.

use crate::error::QueryError;
use catalog::jx::{self, Get};
use text::json::Json;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    List,
    Count,
    CountDistinct,
    Sum,
    Average,
    Min,
    Max,
    Select,
}

impl Verb {
    pub fn name(self) -> &'static str {
        match self {
            Verb::List => "list",
            Verb::Count => "count",
            Verb::CountDistinct => "count_distinct",
            Verb::Sum => "sum",
            Verb::Average => "average",
            Verb::Min => "min",
            Verb::Max => "max",
            Verb::Select => "select",
        }
    }
    pub fn parse(s: &str) -> Option<Verb> {
        Some(match s {
            "list" => Verb::List,
            "count" => Verb::Count,
            "count_distinct" => Verb::CountDistinct,
            "sum" => Verb::Sum,
            "average" => Verb::Average,
            "min" => Verb::Min,
            "max" => Verb::Max,
            "select" => Verb::Select,
            _ => return None,
        })
    }
    /// True for the verbs that group and aggregate.
    pub fn aggregates(self) -> bool {
        matches!(self, Verb::Count | Verb::CountDistinct | Verb::Sum | Verb::Average | Verb::Min | Verb::Max)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AggFn {
    Count,
    Sum,
    Average,
    Min,
    Max,
}

impl AggFn {
    pub fn name(self) -> &'static str {
        match self {
            AggFn::Count => "count",
            AggFn::Sum => "sum",
            AggFn::Average => "average",
            AggFn::Min => "min",
            AggFn::Max => "max",
        }
    }
    pub fn parse(s: &str) -> Option<AggFn> {
        Some(match s {
            "count" => AggFn::Count,
            "sum" => AggFn::Sum,
            "average" | "avg" => AggFn::Average,
            "min" => AggFn::Min,
            "max" => AggFn::Max,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

impl Unit {
    pub fn name(self) -> &'static str {
        match self {
            Unit::Day => "day",
            Unit::Week => "week",
            Unit::Month => "month",
            Unit::Quarter => "quarter",
            Unit::Year => "year",
        }
    }
    pub fn parse(s: &str) -> Option<Unit> {
        Some(match s {
            "day" => Unit::Day,
            "week" => Unit::Week,
            "month" => Unit::Month,
            "quarter" => Unit::Quarter,
            "year" => Unit::Year,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub name: String,
    /// Byte offset in the sentence (0 for a tree).
    pub at: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Path {
    pub steps: Vec<Step>,
}

impl Path {
    pub fn text(&self) -> String {
        self.steps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(".")
    }
    pub fn at(&self) -> usize {
        self.steps.first().map_or(0, |s| s.at)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Id,
    Path(Path),
    Agg(AggFn, Path),
    Bucket(Unit, Path),
}

impl Expr {
    pub fn text(&self) -> String {
        match self {
            Expr::Id => "ID".into(),
            Expr::Path(p) => p.text(),
            Expr::Agg(f, p) => format!("{}({})", f.name().to_uppercase(), p.text()),
            Expr::Bucket(u, p) => format!("{}({})", u.name().to_uppercase(), p.text()),
        }
    }
    pub fn at(&self) -> usize {
        match self {
            Expr::Id => 0,
            Expr::Path(p) | Expr::Agg(_, p) | Expr::Bucket(_, p) => p.at(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operand {
    Str(String),
    Num(String),
    Bool(bool),
    Param(String),
    /// Today, plus or minus this many days.
    Today(i64),
    /// Today, plus or minus this many calendar months (a year is 12); the day of the month is
    /// kept, or the last day of a shorter month (31 March less one month is 28 or 29 February).
    TodayMonths(i64),
    Now,
    /// Another field of the same record (a name, or refs followed with the dot), compared with = <> < <= > >= only.  The quantifier
    /// says which of its values are meant when it holds several (`None`: written with none, which a stored condition refuses for a list).
    Field(Path, Option<Quant>),
}

/// A named period of dates (`IN THIS MONTH`): resolved in the database's time zone to a range of
/// days, so it works on a date and on a datetime field alike.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Period {
    /// The week (Monday first), month, quarter or year that holds today.
    This(Unit),
    /// The one before it (the previous calendar month, ...).
    Last(Unit),
    /// The n units that end today, today included: after `TODAY - n units`, up to and including today.
    LastN(i64, Unit),
    /// `IN MONTH "2026-04"`: the operand is text `YYYY-MM` (or a parameter holding it).
    Month(Operand),
    /// `IN YEAR 2026`: the operand is a number (or a parameter holding one).
    Year(Operand),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quant {
    Any,
    Every,
    No,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Eq(Operand),
    Ne(Operand),
    Lt(Operand),
    Le(Operand),
    Gt(Operand),
    Ge(Operand),
    Between(Operand, Operand),
    In(Vec<Operand>),
    Like(Operand),
    Regex(Operand),
    IsEmpty,
    IsMissing,
    IsInvalid,
    /// A bare field: its value is true. Only a boolean field may be written bare; any other field
    /// is the error `query.bare_field` (and `NO field` over one is `field IS EMPTY`).
    IsTrue,
    InPeriod(Period),
}

impl Op {
    pub fn symbol(&self) -> &'static str {
        match self {
            Op::Eq(_) => "=",
            Op::Ne(_) => "<>",
            Op::Lt(_) => "<",
            Op::Le(_) => "<=",
            Op::Gt(_) => ">",
            Op::Ge(_) => ">=",
            Op::Between(..) => "between",
            Op::In(_) => "in",
            Op::Like(_) => "like",
            Op::Regex(_) => "regex",
            Op::IsEmpty => "is_empty",
            Op::IsMissing => "is_missing",
            Op::IsInvalid => "is_invalid",
            Op::IsTrue => "is_true",
            Op::InPeriod(_) => "in_period",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Test {
    pub quant: Quant,
    pub expr: Expr,
    pub op: Op,
    pub at: usize,
    /// Written in a sentence with no quantifier word (a tree always says which): over a list or a group's column it
    /// means ANY at a typed query, and is refused in a stored condition.
    pub bare: bool,
    /// A tree's `"natural": true`: this comparison takes the field's text in natural numeric order even where the field is not a
    /// natural field (a table's keyset paging of a column sorted naturally).  A sentence has no way to say it.
    pub natural: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cond {
    And(Vec<Cond>),
    Or(Vec<Cond>),
    Not(Box<Cond>),
    Test(Test),
    /// Conditions that must hold for ONE related record: `path->( cond )`.
    Group(Path, Box<Cond>),
    /// `every(cond for x in rel)`: the related records (or a group's rows) all satisfy it, and there is at least one
    /// (over no rows it is false).
    Every(Path, Box<Cond>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub expr: Expr,
    pub as_name: Option<String>,
    /// Accumulations shown on the total line and at breaks: TOTAL (sum), AVERAGE, MIN, MAX.
    pub accum: Vec<AggFn>,
    /// Each value as a percent of the column's total.
    pub percent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortKey {
    pub expr: Expr,
    pub desc: bool,
    pub explode: bool,
    /// `NATURAL`: digit runs in the text compare by value for this sentence (a text field only).
    pub natural: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerKey {
    pub expr: Expr,
    pub explode: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Query {
    pub verb: Option<Verb>,
    pub file: String,
    pub file_at: usize,
    /// The records to visit: `None` is no restriction (every record), `Some(empty)` is no records.
    pub ids: Option<Vec<String>>,
    pub using: Option<String>,
    pub to: Option<String>,
    pub columns: Vec<Column>,
    pub select: Option<Cond>,
    /// `WHEN`: the condition on the values of a group's rows (the tree's `values_where`).
    pub when: Vec<Cond>,
    pub sort: Vec<SortKey>,
    pub per: Vec<PerKey>,
    pub break_on: Vec<Expr>,
    pub no_detail: bool,
    pub no_id: bool,
    pub limit: Option<u64>,
    pub heading: Option<String>,
    pub footing: Option<String>,
    pub explain: bool,
    /// Set for a stored condition (never part of the tree): lists and group columns are compared with ANY, EVERY or NO written out.
    pub explicit_lists: bool,
    /// `EVAL "formula"` columns: the name the column has (`eval`, `eval_2` ...) and the formula text, in the formula language of a
    /// computed field.  The engine reads the file as if the catalog held them for this one sentence.
    pub evals: Vec<(String, String)>,
}

impl Query {
    pub fn verb(&self) -> Verb {
        self.verb.unwrap_or(Verb::List)
    }
}

// ---- the canonical JSON tree -----------------------------------------------------------------

fn path_json(p: &Path) -> Json {
    jx::arr_s(p.steps.iter().map(|s| s.name.as_str()))
}

fn expr_json(e: &Expr) -> Json {
    match e {
        Expr::Id => jx::obj(vec![("id", jx::b(true))]),
        Expr::Path(p) => jx::obj(vec![("path", path_json(p))]),
        Expr::Agg(f, p) => jx::obj(vec![("agg", jx::s(f.name())), ("path", path_json(p))]),
        Expr::Bucket(u, p) => jx::obj(vec![("bucket", jx::s(u.name())), ("path", path_json(p))]),
    }
}

fn operand_json(o: &Operand) -> Json {
    match o {
        Operand::Str(s) => jx::obj(vec![("string", jx::s(s))]),
        Operand::Num(n) => jx::obj(vec![("number", jx::s(n))]),
        Operand::Bool(b) => jx::obj(vec![("bool", jx::b(*b))]),
        Operand::Param(p) => jx::obj(vec![("param", jx::s(p))]),
        Operand::Today(d) => jx::obj(vec![("today", Json::Num(d.to_string()))]),
        Operand::TodayMonths(m) => jx::obj(vec![("today", Json::Num(m.to_string())), ("unit", jx::s("month"))]),
        Operand::Now => jx::obj(vec![("now", jx::b(true))]),
        // a field is never a value of the tree: a test names it in `field_right` (see `cond_json_x`)
        Operand::Field(p, _) => jx::obj(vec![("field", jx::s(&p.text()))]),
    }
}

fn period_json(p: &Period) -> Json {
    match p {
        Period::This(u) => jx::obj(vec![("this", jx::s(u.name()))]),
        Period::Last(u) => jx::obj(vec![("last", jx::s(u.name()))]),
        Period::LastN(n, u) => jx::obj(vec![("last", Json::Num(n.to_string())), ("unit", jx::s(u.name()))]),
        Period::Month(o) => jx::obj(vec![("month", operand_json(o))]),
        Period::Year(o) => jx::obj(vec![("year", operand_json(o))]),
    }
}

fn period_from(j: &Json) -> Result<Period, QueryError> {
    let unit = |s: &str, whole: bool| -> Result<Unit, QueryError> {
        match Unit::parse(s) {
            Some(Unit::Day) if whole => Err(tree_err("a period of one unit is week, month, quarter or year; for a day use TODAY (or {\"today\": -1})".into())),
            Some(u) => Ok(u),
            None => Err(tree_err(format!("{} is not a unit (day, week, month, quarter, year)", s))),
        }
    };
    if let Some(u) = j.str("this") {
        return Ok(Period::This(unit(u, true)?));
    }
    if let Some(u) = j.str("last") {
        return Ok(Period::Last(unit(u, true)?));
    }
    if let Some(Json::Num(n)) = j.get("last") {
        let n: i64 = n.parse().map_err(|_| tree_err("last is a whole number of units".into()))?;
        if n < 1 {
            return Err(tree_err("last is a whole number of units, at least 1".into()));
        }
        let u = j.str("unit").ok_or_else(|| tree_err("last n needs unit (day, week, month, quarter, year)".into()))?;
        return Ok(Period::LastN(n, unit(u, false)?));
    }
    if let Some(m) = j.get("month") {
        return Ok(Period::Month(operand_from(m)?));
    }
    if let Some(y) = j.get("year") {
        return Ok(Period::Year(operand_from(y)?));
    }
    Err(tree_err("a period is one of {this}, {last}, {last, unit}, {month}, {year}".into()))
}

fn quant_name(q: Quant) -> &'static str {
    match q {
        Quant::Any => "any",
        Quant::Every => "every",
        Quant::No => "no",
    }
}

pub fn cond_json(c: &Cond) -> Json {
    cond_json_x(c, false)
}

/// `mark_bare`: a stored condition's tree says which tests were written with no ANY / EVERY / NO (`"bare": true`), so the rule that a
/// list is compared with one written out holds when the tree is run.
fn cond_json_x(c: &Cond, mark_bare: bool) -> Json {
    match c {
        Cond::And(v) => jx::obj(vec![("and", Json::Arr(v.iter().map(|x| cond_json_x(x, mark_bare)).collect()))]),
        Cond::Or(v) => jx::obj(vec![("or", Json::Arr(v.iter().map(|x| cond_json_x(x, mark_bare)).collect()))]),
        Cond::Not(x) => jx::obj(vec![("not", cond_json_x(x, mark_bare))]),
        Cond::Group(p, x) => jx::obj(vec![("group", jx::obj(vec![("path", path_json(p)), ("cond", cond_json_x(x, mark_bare))]))]),
        Cond::Every(p, x) => jx::obj(vec![("every", jx::obj(vec![("path", path_json(p)), ("cond", cond_json_x(x, mark_bare))]))]),
        Cond::Test(t) => {
            let mut items = vec![("quant", jx::s(quant_name(t.quant))), ("expr", expr_json(&t.expr)), ("op", jx::s(t.op.symbol()))];
            if mark_bare && t.bare {
                items.push(("bare", jx::b(true)));
            }
            if t.natural {
                items.push(("natural", jx::b(true)));
            }
            match &t.op {
                Op::Eq(Operand::Field(p, q)) | Op::Ne(Operand::Field(p, q)) | Op::Lt(Operand::Field(p, q)) | Op::Le(Operand::Field(p, q)) | Op::Gt(Operand::Field(p, q)) | Op::Ge(Operand::Field(p, q)) => {
                    items.push(("field_right", jx::s(&p.text())));
                    match q {
                        Some(q) => items.push(("quant_right", jx::s(quant_name(*q)))),
                        None if mark_bare => items.push(("bare_right", jx::b(true))),
                        None => {}
                    }
                }
                Op::Eq(o) | Op::Ne(o) | Op::Lt(o) | Op::Le(o) | Op::Gt(o) | Op::Ge(o) | Op::Like(o) | Op::Regex(o) => items.push(("value", operand_json(o))),
                Op::Between(a, b) => items.push(("values", Json::Arr(vec![operand_json(a), operand_json(b)]))),
                Op::In(v) => items.push(("values", Json::Arr(v.iter().map(operand_json).collect()))),
                Op::InPeriod(p) => items.push(("period", period_json(p))),
                _ => {}
            }
            jx::obj(vec![("test", jx::obj(items))])
        }
    }
}

impl Query {
    /// The canonical JSON tree.
    pub fn to_json(&self) -> Json {
        let cols: Vec<Json> = self
            .columns
            .iter()
            .map(|c| {
                let mut v = vec![("expr", expr_json(&c.expr))];
                if let Some(a) = &c.as_name {
                    v.push(("as", jx::s(a)));
                }
                if !c.accum.is_empty() {
                    v.push(("accum", jx::arr_s(c.accum.iter().map(|a| a.name()))));
                }
                if c.percent {
                    v.push(("percent", jx::b(true)));
                }
                jx::obj(v)
            })
            .collect();
        let sort: Vec<Json> = self
            .sort
            .iter()
            .map(|k| {
                let mut v = vec![("expr", expr_json(&k.expr)), ("desc", jx::b(k.desc)), ("explode", jx::b(k.explode))];
                if k.natural {
                    v.push(("natural", jx::b(true)));
                }
                jx::obj(v)
            })
            .collect();
        let per: Vec<Json> = self.per.iter().map(|k| jx::obj(vec![("expr", expr_json(&k.expr)), ("explode", jx::b(k.explode))])).collect();
        let opt_s = |o: &Option<String>| o.as_deref().map_or(Json::Null, jx::s);
        let opt_n = |o: Option<u64>| o.map_or(Json::Null, jx::n);
        let mut tree = jx::obj(vec![
            ("verb", jx::s(self.verb().name())),
            ("file", jx::s(&self.file)),
            ("ids", self.ids.as_ref().map_or(Json::Null, |v| jx::arr_s(v.iter().map(|s| s.as_str())))),
            ("using", opt_s(&self.using)),
            ("to", opt_s(&self.to)),
            ("columns", Json::Arr(cols)),
            ("where", self.select.as_ref().map_or(Json::Null, |c| cond_json_x(c, self.explicit_lists))),
            ("values_where", Json::Arr(self.when.iter().map(cond_json).collect())),
            ("sort", Json::Arr(sort)),
            ("per", Json::Arr(per)),
            ("break_on", Json::Arr(self.break_on.iter().map(expr_json).collect())),
            ("no_detail", jx::b(self.no_detail)),
            ("no_id", jx::b(self.no_id)),
            ("limit", opt_n(self.limit)),
            ("heading", opt_s(&self.heading)),
            ("footing", opt_s(&self.footing)),
        ]);
        // a stored condition (read by `parse_condition`) keeps the rule that a list is compared with ANY, EVERY or NO written out
        if let (true, Json::Obj(m)) = (self.explicit_lists, &mut tree) {
            m.push(("explicit_lists".to_string(), jx::b(true)));
        }
        tree
    }

    pub fn from_json(j: &Json) -> Result<Query, QueryError> {
        let mut q = Query::default();
        for (old, new) in [("when", "values_where"), ("det_supp", "no_detail"), ("id_supp", "no_id"), ("sample", "limit"), ("save", "POST /dbs/{db}/results/{id}/save")] {
            if j.get(old).is_some() {
                return Err(QueryError::new("query.removed_keyword", format!("the tree member {} was removed: use {}", old, new)).suggest(new.to_string()));
            }
        }
        let verb = j.str("verb").unwrap_or("list");
        if verb == "sort" {
            return Err(QueryError::new("query.removed_keyword", "the verb sort was removed: use list, with BY for the order".into()).suggest("list"));
        }
        q.verb = Some(Verb::parse(verb).ok_or_else(|| tree_err(format!("verb {} is not one of list, count, count_distinct, sum, average, min, max, select", verb)))?);
        q.file = j.str("file").ok_or_else(|| tree_err("file is required".into()))?.to_string();
        // absent or null: no restriction (all records); a list, even an empty one, is exactly those records
        q.ids = match j.get("ids") {
            None | Some(Json::Null) => None,
            Some(Json::Arr(a)) => {
                let mut v = Vec::with_capacity(a.len());
                for x in a {
                    match x {
                        Json::Str(s) => v.push(s.clone()),
                        _ => return Err(tree_err("ids is a list of record id strings (or null for every record)".into())),
                    }
                }
                Some(v)
            }
            Some(_) => return Err(tree_err("ids is a list of record id strings (or null for every record)".into())),
        };
        q.using = j.str("using").map(str::to_string);
        q.to = j.str("to").map(str::to_string);
        if let Some(Json::Arr(cols)) = j.get("columns") {
            for c in cols {
                let e = expr_from(c.get("expr").ok_or_else(|| tree_err("a column needs expr".into()))?)?;
                let accum: Vec<AggFn> = c.strs("accum").unwrap_or_default().iter().filter_map(|a| AggFn::parse(a)).collect();
                q.columns.push(Column { expr: e, as_name: c.str("as").map(str::to_string), accum, percent: c.boolean("percent").unwrap_or(false) });
            }
        }
        match j.get("where") {
            None | Some(Json::Null) => {}
            Some(c) => q.select = Some(cond_from(c)?),
        }
        if let Some(Json::Arr(w)) = j.get("values_where") {
            for c in w {
                q.when.push(cond_from(c)?);
            }
        }
        if let Some(Json::Arr(s)) = j.get("sort") {
            for k in s {
                q.sort.push(SortKey { expr: expr_from(k.get("expr").ok_or_else(|| tree_err("a sort key needs expr".into()))?)?, desc: k.boolean("desc").unwrap_or(false), explode: k.boolean("explode").unwrap_or(false), natural: k.boolean("natural").unwrap_or(false) });
            }
        }
        if let Some(Json::Arr(s)) = j.get("per") {
            for k in s {
                q.per.push(PerKey { expr: expr_from(k.get("expr").ok_or_else(|| tree_err("a per key needs expr".into()))?)?, explode: k.boolean("explode").unwrap_or(false) });
            }
        }
        if let Some(Json::Arr(s)) = j.get("break_on") {
            for k in s {
                q.break_on.push(expr_from(k)?);
            }
        }
        q.no_detail = j.boolean("no_detail").unwrap_or(false);
        q.no_id = j.boolean("no_id").unwrap_or(false);
        q.limit = j.num("limit");
        q.heading = j.str("heading").map(str::to_string);
        q.footing = j.str("footing").map(str::to_string);
        q.explicit_lists = j.boolean("explicit_lists").unwrap_or(false);
        Ok(q)
    }
}

fn tree_err(m: String) -> QueryError {
    QueryError::new("query.tree", m)
}

fn path_from(j: &Json) -> Result<Path, QueryError> {
    let names = match j {
        Json::Arr(a) => a.iter().map(|x| if let Json::Str(s) = x { Ok(s.clone()) } else { Err(tree_err("a path is an array of names".into())) }).collect::<Result<Vec<_>, _>>()?,
        _ => return Err(tree_err("a path is an array of names".into())),
    };
    if names.is_empty() {
        return Err(tree_err("a path needs at least one name".into()));
    }
    Ok(Path { steps: names.into_iter().map(|name| Step { name, at: 0 }).collect() })
}

fn expr_from(j: &Json) -> Result<Expr, QueryError> {
    if j.boolean("id") == Some(true) {
        return Ok(Expr::Id);
    }
    let p = path_from(j.get("path").ok_or_else(|| tree_err("an expression needs path (or id)".into()))?)?;
    if let Some(a) = j.str("agg") {
        return Ok(Expr::Agg(AggFn::parse(a).ok_or_else(|| tree_err(format!("{} is not an aggregate (count, sum, average, min, max)", a)))?, p));
    }
    if let Some(b) = j.str("bucket") {
        return Ok(Expr::Bucket(Unit::parse(b).ok_or_else(|| tree_err(format!("{} is not a bucket (day, week, month, quarter, year)", b)))?, p));
    }
    Ok(Expr::Path(p))
}

fn operand_from(j: &Json) -> Result<Operand, QueryError> {
    if let Some(s) = j.str("string") {
        return Ok(Operand::Str(s.to_string()));
    }
    if let Some(n) = j.str("number") {
        return Ok(Operand::Num(n.to_string()));
    }
    if let Some(Json::Num(n)) = j.get("number") {
        return Ok(Operand::Num(n.clone()));
    }
    if let Some(b) = j.boolean("bool") {
        return Ok(Operand::Bool(b));
    }
    if let Some(p) = j.str("param") {
        return Ok(Operand::Param(p.to_string()));
    }
    if let Some(Json::Num(d)) = j.get("today") {
        let n: i64 = d.parse().map_err(|_| tree_err("today is a whole number (of days, or of the unit)".into()))?;
        let big = || tree_err("today is out of range".into());
        return Ok(match j.str("unit").unwrap_or("day") {
            "day" => Operand::Today(n),
            "week" => Operand::Today(n.checked_mul(7).ok_or_else(big)?),
            "month" => Operand::TodayMonths(n),
            "year" => Operand::TodayMonths(n.checked_mul(12).ok_or_else(big)?),
            u => return Err(tree_err(format!("{} is not a unit of today (day, week, month, year)", u))),
        });
    }
    if j.boolean("now") == Some(true) {
        return Ok(Operand::Now);
    }
    Err(tree_err("a value is one of {string}, {number}, {bool}, {param}, {today}, {today, unit}, {now}".into()))
}

pub fn cond_from(j: &Json) -> Result<Cond, QueryError> {
    cond_from_at(j, 0)
}

/// A condition of a tree at `depth` enclosing levels: the depth is counted on the way down and refused past `query::MAX_DEPTH`
/// (the JSON reader's own limit holds a tree to that shape first; this keeps the tree reader safe on its own).
fn cond_from_at(j: &Json, depth: usize) -> Result<Cond, QueryError> {
    if depth > crate::parse::MAX_DEPTH {
        return Err(crate::parse::too_deep(0, 0));
    }
    let d = depth + 1;
    if let Some(Json::Arr(a)) = j.get("and") {
        return Ok(Cond::And(a.iter().map(|x| cond_from_at(x, d)).collect::<Result<_, _>>()?));
    }
    if let Some(Json::Arr(a)) = j.get("or") {
        return Ok(Cond::Or(a.iter().map(|x| cond_from_at(x, d)).collect::<Result<_, _>>()?));
    }
    if let Some(x) = j.get("not") {
        return Ok(Cond::Not(Box::new(cond_from_at(x, d)?)));
    }
    if let Some(g) = j.get("group") {
        return Ok(Cond::Group(path_from(g.get("path").ok_or_else(|| tree_err("a group needs path".into()))?)?, Box::new(cond_from_at(g.get("cond").ok_or_else(|| tree_err("a group needs cond".into()))?, d)?)));
    }
    if let Some(g) = j.get("every") {
        return Ok(Cond::Every(path_from(g.get("path").ok_or_else(|| tree_err("an every needs path".into()))?)?, Box::new(cond_from_at(g.get("cond").ok_or_else(|| tree_err("an every needs cond".into()))?, d)?)));
    }
    if let Some(t) = j.get("test") {
        return test_from(t);
    }
    // the short form of a test: {"field": "a", "op": "<", "field_right": "b"} (or "value")
    if j.get("field").is_some() && j.get("op").is_some() {
        return test_from(j);
    }
    Err(tree_err("a condition is one of and, or, not, group, every, test".into()))
}

/// A field named in a tree: the text `customer.name` (names joined by the dot), or an array of names.
fn field_path(j: &Json) -> Result<Path, QueryError> {
    match j {
        Json::Str(s) => {
            let names: Vec<&str> = s.split('.').collect();
            if names.iter().any(|n| n.is_empty()) {
                return Err(tree_err(format!("{:?} is not a field: write names joined by the dot (customer.name)", s)));
            }
            Ok(Path { steps: names.into_iter().map(|name| Step { name: name.to_string(), at: 0 }).collect() })
        }
        Json::Arr(_) => path_from(j),
        _ => Err(tree_err("a field is its name, or a path written with the dot".into())),
    }
}

fn quant_from(s: &str) -> Result<Quant, QueryError> {
    match s {
        "any" => Ok(Quant::Any),
        "every" => Ok(Quant::Every),
        "no" => Ok(Quant::No),
        q => Err(tree_err(format!("quant {} is any, every or no", q))),
    }
}

fn test_from(t: &Json) -> Result<Cond, QueryError> {
    {
        let quant = quant_from(t.str("quant").unwrap_or("any"))?;
        let expr = match (t.get("expr"), t.get("field")) {
            (Some(e), _) => expr_from(e)?,
            (None, Some(f)) => Expr::Path(field_path(f)?),
            (None, None) => return Err(tree_err("a test needs expr".into())),
        };
        let field_right = match t.get("field_right") {
            None => None,
            Some(f) => {
                if t.get("value").is_some() || t.get("values").is_some() {
                    return Err(tree_err("a test sends one or the other: value or field_right".into()));
                }
                // no quantifier written: bare, which a stored condition refuses for a list
                let q = match t.str("quant_right") {
                    Some(q) => Some(quant_from(q)?),
                    None => None,
                };
                Some(Operand::Field(field_path(f)?, q))
            }
        };
        let one = || match &field_right {
            Some(o) => Ok(o.clone()),
            None => operand_from(t.get("value").ok_or_else(|| tree_err("this operator needs value (or field_right)".into()))?),
        };
        let only_cmp = |op: &str| -> Result<(), QueryError> {
            if field_right.is_some() {
                return Err(tree_err(format!("field_right is for the comparisons = <> < <= > >=; {} takes values", op)));
            }
            Ok(())
        };
        let many = || -> Result<Vec<Operand>, QueryError> {
            match t.get("values") {
                Some(Json::Arr(a)) => a.iter().map(operand_from).collect(),
                _ => Err(tree_err("this operator needs values".into())),
            }
        };
        let op = match t.str("op").ok_or_else(|| tree_err("a test needs op".into()))? {
            "=" => Op::Eq(one()?),
            "<>" => Op::Ne(one()?),
            "<" => Op::Lt(one()?),
            "<=" => Op::Le(one()?),
            ">" => Op::Gt(one()?),
            ">=" => Op::Ge(one()?),
            "like" => Op::Like(one()?),
            "regex" => Op::Regex(one()?),
            "between" => {
                let v = many()?;
                if v.len() != 2 {
                    return Err(tree_err("between needs two values".into()));
                }
                Op::Between(v[0].clone(), v[1].clone())
            }
            "in" => Op::In(many()?),
            "is_empty" => Op::IsEmpty,
            "is_missing" => return Err(QueryError::new("query.removed_keyword", "the operator is_missing was removed: use is_empty".into()).suggest("is_empty")),
            "is_invalid" => Op::IsInvalid,
            "is_true" => Op::IsTrue,
            "in_period" => Op::InPeriod(period_from(t.get("period").ok_or_else(|| tree_err("in_period needs period".into()))?)?),
            // The old "has a value" test: now the same tree as IS NOT EMPTY (NO: IS EMPTY).
            "not_empty" => {
                let empty = Cond::Test(Test { quant: Quant::Any, expr, op: Op::IsEmpty, at: 0, bare: false, natural: false });
                return Ok(if quant == Quant::No { empty } else { Cond::Not(Box::new(empty)) });
            }
            o => return Err(tree_err(format!("{} is not an operator", o))),
        };
        if !matches!(op, Op::Eq(_) | Op::Ne(_) | Op::Lt(_) | Op::Le(_) | Op::Gt(_) | Op::Ge(_)) {
            only_cmp(op.symbol())?;
        }
        // a tree that says no `quant` is a bare comparison: MV's ANY in a typed sentence, refused for a list in a stored condition
        Ok(Cond::Test(Test { quant, expr, op, at: 0, bare: t.boolean("bare").unwrap_or(t.get("quant").is_none()), natural: t.boolean("natural").unwrap_or(false) }))
    }
}
