// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Name resolution: the query tree against the catalog, the caller's rights and the
//! parameters. Names resolve in the base file only; other files are reached through paths
//! (`->`). Permissions are applied here, so a column the caller may not read is an error that
//! names it and a masked field is only ever shown masked. Literals are typed by the field they
//! meet. The fan-out rule is enforced here.

use crate::ast::*;
use crate::error::{nearest, QResult, QueryError};
use crate::Host;
use catalog::model::{positional, same_name, Shape};
use catalog::value::{self, FieldType, Validity};
use catalog::{FieldDef, FileMeta, RefSpec, State};
use std::collections::BTreeMap;
use std::rc::Rc;
use text::json::Json;

pub type Params = BTreeMap<String, Json>;

#[derive(Debug, Clone)]
pub enum Hop {
    /// Follow a ref field of `from` to the record(s) it names in `target`.
    Fwd { from: String, field: FieldDef, spec: RefSpec, target: String, target_ks: u32, from_meta: Rc<FileMeta> },
    /// Follow a relationship backwards: the records of `file` whose ref field `field` holds
    /// this record.
    Rev { from: String, file: String, ks: u32, field: FieldDef, spec: RefSpec, target_meta: Rc<FileMeta>, src_meta: Rc<FileMeta> },
    /// Follow a same-key member (round C-SK): the record of `file` that shares this record's key.  `from_by` is this file's joining field
    /// (None: its id), `by` the member's (None: its id); the partner is read by key, or through the unique index of `by`.
    SameKey { from: String, set: String, name: String, file: String, ks: u32, from_by: Option<FieldDef>, by: Option<FieldDef>, target_meta: Rc<FileMeta> },
}

impl Hop {
    pub fn to_many(&self) -> bool {
        match self {
            Hop::Fwd { field, .. } => field.shape != Shape::Single,
            Hop::Rev { .. } => true,
            Hop::SameKey { .. } => false,
        }
    }
    /// The file the hop arrives at.
    pub fn arrives(&self) -> (&str, u32) {
        match self {
            Hop::Fwd { target, target_ks, .. } => (target, *target_ks),
            Hop::Rev { file, ks, .. } => (file, *ks),
            Hop::SameKey { file, ks, .. } => (file, *ks),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Last {
    Id,
    Field {
        pos: u32,
        shape: Shape,
        /// A position with no definition: a single value shows as a value, several as a list.
        dynamic: bool,
        /// `F3.2`: one value (and subvalue) of the field.
        value_pos: Option<(u32, Option<u32>)>,
        field_id: Option<u32>,
        masked: bool,
        encrypted: bool,
        /// A virtual computed field: no stored value, evaluated for each record.
        virt: bool,
    },
}

#[derive(Debug, Clone)]
pub struct RPath {
    pub text: String,
    pub hops: Vec<Hop>,
    pub last: Last,
    /// The file the final field belongs to and its keyspace.
    pub file: String,
    pub ks: u32,
    pub meta: Rc<FileMeta>,
    pub ty: FieldType,
    pub ci: bool,
    /// A natural-order text field: its keys, its index and every order on it are natural.
    pub natural: bool,
    pub to_many: bool,
    pub heading: String,
    pub sensitive: bool,
}

impl RPath {
    pub fn encrypted(&self) -> bool {
        matches!(self.last, Last::Field { encrypted: true, .. })
    }
    pub fn masked(&self) -> bool {
        matches!(self.last, Last::Field { masked: true, .. })
    }
}

#[derive(Debug, Clone)]
pub enum RExpr {
    Path(RPath),
    Agg(AggFn, RPath),
    Bucket(Unit, RPath),
}

impl RExpr {
    pub fn path(&self) -> &RPath {
        match self {
            RExpr::Path(p) | RExpr::Agg(_, p) | RExpr::Bucket(_, p) => p,
        }
    }
    /// The type of the value the expression gives.
    pub fn ty(&self) -> FieldType {
        match self {
            RExpr::Path(p) => p.ty.clone(),
            RExpr::Agg(AggFn::Count, _) => FieldType::Integer,
            // a total keeps the scale of the field it sums; an average has its own precision
            RExpr::Agg(AggFn::Sum, p) if matches!(p.ty, FieldType::Number(Some(_))) => p.ty.clone(),
            RExpr::Agg(AggFn::Sum | AggFn::Average, _) => FieldType::Number(None),
            RExpr::Agg(_, p) => p.ty.clone(),
            RExpr::Bucket(..) => FieldType::Text,
        }
    }
    /// True when one record gives several values (shown as a nested cell).
    pub fn many(&self) -> bool {
        match self {
            RExpr::Path(p) => p.to_many || matches!(p.last, Last::Field { shape: Shape::Multi | Shape::Multi2, value_pos: None, dynamic: false, .. }),
            _ => false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Lit {
    pub key: Vec<u8>,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LikeTok {
    Any,
    One,
    Ch(char),
}

#[derive(Debug, Clone)]
pub enum ROp {
    Cmp(Cmp, Lit),
    /// The test compares the field with another field of the same record: the right side and which of its values are meant.
    CmpField(Cmp, Box<RExpr>, Quant),
    Between(Lit, Lit),
    In(Vec<Lit>),
    Like(Vec<LikeTok>),
    Regex(Rc<text::regex::Regex>),
    IsEmpty,
    IsMissing,
    IsInvalid,
}

#[derive(Debug, Clone)]
pub struct RTest {
    pub quant: Quant,
    pub expr: RExpr,
    pub op: ROp,
    /// The test compares the field's text in natural order though the field is not a natural field (a tree's `natural`): its leaves are
    /// re-keyed, and no index (which holds the collation order) is used for it.
    pub natural_leaf: bool,
}

#[derive(Debug, Clone)]
pub enum RCond {
    And(Vec<RCond>),
    Or(Vec<RCond>),
    Not(Box<RCond>),
    Test(RTest),
    Group { hops: Vec<Hop>, file: String, cond: Box<RCond> },
    /// One row of a catalog group (the i-th values of its columns) satisfies the condition.
    Rows { group: String, cond: Box<RCond> },
}

#[derive(Debug, Clone)]
pub struct RColumn {
    pub name: String,
    pub heading: String,
    pub expr: Option<RExpr>,
    pub is_id: bool,
    pub accum: Vec<AggFn>,
    pub percent: bool,
}

#[derive(Debug, Clone)]
pub struct RSort {
    pub expr: Option<RExpr>,
    pub desc: bool,
    pub explode: bool,
    /// `BY key NATURAL`: the values are compared in natural numeric order (a text key).
    pub natural: bool,
}

#[derive(Debug, Clone)]
pub struct RWhen {
    pub group: String,
    pub cond: RCond,
}

#[derive(Debug, Clone)]
pub struct Resolved {
    pub verb: Verb,
    pub file: String,
    pub ks: u32,
    pub meta: Rc<FileMeta>,
    pub ids: Option<Vec<String>>,
    pub using: Option<String>,
    pub to: Option<String>,
    pub columns: Vec<RColumn>,
    pub select: Option<RCond>,
    pub when: Vec<RWhen>,
    pub sort: Vec<RSort>,
    pub per: Vec<(Option<RExpr>, bool, String)>,
    pub breaks: Vec<RSort>,
    pub no_detail: bool,
    pub no_id: bool,
    pub limit: Option<u64>,
    pub heading: Option<String>,
    pub footing: Option<String>,
    pub tz: oslayer::tz::Zone,
    pub explain: bool,
    pub id_type: FieldType,
}

pub struct Resolver<'a> {
    pub st: &'a State,
    pub host: &'a dyn Host,
    pub params: &'a Params,
    pub now: i64,
    cache: std::cell::RefCell<BTreeMap<String, Rc<FileMeta>>>,
    /// Things worth saying that are not errors; they travel with the result.
    pub warnings: std::cell::RefCell<Vec<String>>,
    /// Reading an old sentence for the converter: a bare group column is noted (the position and the group) instead of refused.
    pub legacy: std::cell::Cell<bool>,
    /// Inside WHEN a group's field is named bare (WHEN filters the values of the one group).
    bare_group_ok: std::cell::Cell<bool>,
    /// Inside `any(... for x in group)`: a column of the group names the value of the one row.
    in_rows: std::cell::Cell<bool>,
    pub rewrites: std::cell::RefCell<Vec<(usize, String)>>,
    /// A stored condition (a form's rule, `where_fixed`, a bulk plan, an MCP condition): a list or a group's column is compared with ANY,
    /// EVERY or NO written out; the bare comparison of a sentence typed at a prompt (which means ANY) is refused.
    pub explicit_lists: std::cell::Cell<bool>,
    /// Paths named by an `IS EMPTY` / `IS NOT EMPTY` beside the test being resolved.
    covered: std::cell::RefCell<Vec<String>>,
    /// The test being resolved is on a natural-order field: its literals take natural keys.
    lit_natural: std::cell::Cell<bool>,
}

fn err(code: &'static str, m: String, at: usize, len: usize) -> QueryError {
    QueryError::new(code, m).at_known(at, len)
}

/// `BY f NATURAL` on a field that is not text: natural order is for text that holds numbers.
fn natural_not_text(name: &str, ty: &FieldType, at: usize, len: usize) -> QueryError {
    err(
        "query.natural_not_text",
        format!("{} is {}: NATURAL (digit runs by value) is for a text field; a number field already sorts by value", name, ty.name()),
        at,
        len,
    )
    .suggest(format!("BY {}", name))
}

impl<'a> Resolver<'a> {
    pub fn new(st: &'a State, host: &'a dyn Host, params: &'a Params, now: i64) -> Resolver<'a> {
        Resolver { st, host, params, now, cache: Default::default(), warnings: Default::default(), legacy: Default::default(), bare_group_ok: Default::default(), in_rows: Default::default(), rewrites: Default::default(), explicit_lists: Default::default(), covered: Default::default(), lit_natural: Default::default() }
    }

    fn meta_of(&self, name: &str) -> Rc<FileMeta> {
        self.cache.borrow_mut().entry(name.to_string()).or_insert_with(|| Rc::new(self.st.files.get(name).cloned().expect("known file"))).clone()
    }

    fn find_file(&self, name: &str, at: usize) -> QResult<Rc<FileMeta>> {
        match self.st.file(name) {
            Ok(Some(m)) => {
                if !self.host.may_read(&m.row.name) {
                    return Err(err("query.permission", format!("you may not read file {}", m.row.name), at, name.len()));
                }
                Ok(self.meta_of(&m.row.name))
            }
            Ok(None) => {
                let names: Vec<String> = self.st.files.keys().filter(|n| self.host.may_read(n)).cloned().collect();
                Err(err("query.unknown_file", format!("there is no file {}", name), at, name.len()).suggest_all(nearest(name, &names)))
            }
            Err(n) => Err(err("query.unknown_file", format!("{} names several files ({}): use the exact name", name, n.join(", ")), at, name.len())),
        }
    }


    pub fn resolve(&self, q: &Query) -> QResult<Resolved> {
        let verb = q.verb();
        self.explicit_lists.set(q.explicit_lists);
        let meta = self.find_file(&q.file, q.file_at)?;
        let file = meta.row.name.clone();
        let id_type = meta.def.as_ref().map_or(FieldType::Text, |d| d.id_type.clone());
        let mut r = Resolved {
            verb,
            file: file.clone(),
            ks: meta.row.ks,
            meta: meta.clone(),
            ids: q.ids.clone(),
            using: q.using.clone(),
            to: q.to.clone(),
            columns: Vec::new(),
            select: None,
            when: Vec::new(),
            sort: Vec::new(),
            per: Vec::new(),
            breaks: Vec::new(),
            no_detail: q.no_detail,
            no_id: q.no_id,
            limit: q.limit,
            heading: q.heading.clone(),
            footing: q.footing.clone(),
            tz: self.st.tz.clone(),
            explain: q.explain,
            id_type,
        };
        if verb == Verb::Select {
            if !q.columns.is_empty() {
                return Err(QueryError::new("query.syntax", "SELECT makes a list of ids: columns are not part of it".into()).suggest("LIST for columns; SELECT file WHERE ... TO name for a list"));
            }
        }
        if verb.aggregates() && !q.sort.is_empty() {
            return Err(QueryError::new("query.syntax", format!("{} gives groups (PER) or one row: BY sorts records, so it does not apply; groups come out in the order of their PER keys", verb.name().to_uppercase())));
        }
        if verb.aggregates() && (!q.break_on.is_empty() || q.no_detail) {
            return Err(QueryError::new("query.syntax", "BREAK ON and NO DETAIL are for LIST".into()));
        }
        if !verb.aggregates() && !q.per.is_empty() {
            return Err(QueryError::new("query.syntax", "PER groups an aggregate: COUNT, SUM, AVERAGE, MIN or MAX (BY only sorts)".into()).suggest(format!("SUM {} field PER key", q.file)));
        }
        // Columns: a name that is a column list of the file (an imported phrase) stands for its
        // columns; a list named `default` is what a LIST with no columns shows.
        let as_columns = |names: &[String], at: usize, template: Option<&Column>| -> Vec<Column> {
            names
                .iter()
                .map(|n| Column {
                    expr: Expr::Path(Path { steps: vec![Step { name: n.clone(), at }] }),
                    as_name: None,
                    accum: template.map(|c| c.accum.clone()).unwrap_or_default(),
                    percent: template.is_some_and(|c| c.percent),
                })
                .collect()
        };
        let mut qcols: Vec<Column> = Vec::new();
        for c in &q.columns {
            if let (Expr::Path(p), None) = (&c.expr, &c.as_name) {
                if let [step] = p.steps.as_slice() {
                    let list = meta.def.as_ref().and_then(|d| if d.field(&step.name).is_none() { d.column_lists.iter().find(|l| same_name(&l.name, &step.name)) } else { None });
                    if let Some(l) = list {
                        qcols.extend(as_columns(&l.columns, step.at, Some(c)));
                        continue;
                    }
                }
            }
            qcols.push(c.clone());
        }
        if qcols.is_empty() && verb == Verb::List {
            if let Some(l) = meta.def.as_ref().and_then(|d| d.column_lists.iter().find(|l| l.name.eq_ignore_ascii_case("default"))) {
                qcols = as_columns(&l.columns, 0, None);
            }
        }
        let explicit_id = qcols.iter().any(|c| matches!(c.expr, Expr::Id));
        if verb == Verb::List {
            if !q.no_id && !explicit_id {
                r.columns.push(RColumn { name: "ID".into(), heading: meta.def.as_ref().and_then(|d| d.id_name.clone()).unwrap_or_else(|| "ID".into()), expr: None, is_id: true, accum: vec![], percent: false });
            }
            if qcols.is_empty() {
                if let Some(d) = &meta.def {
                    for f in &d.fields {
                        if let Some(e) = f.computed.as_ref().and_then(|c| c.error.as_ref()) {
                            self.warnings.borrow_mut().push(format!("computed field {} does not compile yet ({}) and was left out of the columns", f.name, e));
                            continue;
                        }
                        // one that cannot even be built (a definition made before a rule, say) must not stop every LIST of the file:
                        // it is left out of the default columns and said so; naming it asks for it, and gets the reason
                        if f.computed.is_some() {
                            if let Some(Err(e)) = self.st.built(&meta.row.name, f.id) {
                                self.warnings.borrow_mut().push(format!("computed field {} cannot be evaluated ({}) and was left out of the columns", f.name, e));
                                continue;
                            }
                        }
                        // a computed field that reads a file the caller may not read is not among the columns nobody asked for (naming it is refused)
                        if let Some((target, _)) = catalog::computed::first_unreadable(self.st, &meta.row.name, f, &|n| self.host.may_read(n)) {
                            self.warnings.borrow_mut().push(format!("computed field {} reads file {}, which you may not read, and was left out of the columns", f.name, target));
                            continue;
                        }
                        let p = self.path_for_field(&meta, f)?;
                        if p.masked() && false {
                            continue;
                        }
                        r.columns.push(RColumn { name: f.name.clone(), heading: f.heading(), expr: Some(RExpr::Path(p)), is_id: false, accum: vec![], percent: false });
                    }
                }
            }
        }
        for c in &qcols {
            let col = self.column(&meta, c, verb)?;
            if q.no_id && col.is_id {
                continue;
            }
            r.columns.push(col);
        }
        if verb.aggregates() {
            self.aggregate_columns_ok(&r, q)?;
        }
        // Selection.
        if let Some(c) = &q.select {
            r.select = Some(self.cond(&meta, c)?);
        }
        for w in &q.when {
            r.when.push(self.when(&meta, w)?);
        }
        let mut explodes = 0;
        for k in &q.sort {
            let s = self.sort_key(&meta, &k.expr, k.desc, k.explode, k.natural)?;
            if s.explode {
                explodes += 1;
            }
            r.sort.push(s);
        }
        for e in &q.break_on {
            let s = self.sort_key(&meta, e, false, false, false)?;
            r.breaks.push(s);
        }
        for k in &q.per {
            let (e, name) = match &k.expr {
                Expr::Id => (None, "ID".to_string()),
                other => {
                    let re = self.expr(&meta, other)?;
                    let p = re.path();
                    if p.encrypted() {
                        return Err(err("query.encrypted", format!("{} is encrypted: it cannot group", p.text), other.at(), 0));
                    }
                    if re.many() && !k.explode && !matches!(re, RExpr::Agg(..)) {
                        return Err(self.fan_out_error(q, other));
                    }
                    if k.explode && matches!(p.last, Last::Field { virt: true, .. }) {
                        return Err(err("query.computed", format!("{} is a virtual computed field: it cannot be exploded (make it stored)", p.text), other.at(), 0));
                    }
                    if k.explode {
                        explodes += 1;
                    }
                    (Some(re), other.text())
                }
            };
            r.per.push((e, k.explode, name));
        }
        if explodes > 1 {
            return Err(QueryError::new("query.fan_out", "at most one path may be exploded in a query (EXPLODE): two would multiply the rows".into()));
        }
        if verb == Verb::CountDistinct && r.columns.len() != 1 {
            return Err(QueryError::new("query.syntax", "COUNT DISTINCT counts the distinct values of ONE field: COUNT DISTINCT file field".into()));
        }
        if matches!(verb, Verb::Sum | Verb::Average | Verb::Min | Verb::Max) && r.columns.is_empty() {
            return Err(QueryError::new("query.syntax", format!("{} needs the field(s) to {}", verb.name().to_uppercase(), verb.name())).suggest(format!("{} {} AMOUNT", verb.name().to_uppercase(), q.file)));
        }
        Ok(r)
    }

    fn aggregate_columns_ok(&self, r: &Resolved, _q: &Query) -> QResult<()> {
        for c in &r.columns {
            let Some(e) = &c.expr else { continue };
            let p = e.path();
            if matches!(r.verb, Verb::Sum | Verb::Average) && !e.ty().is_numeric() {
                return Err(err("query.type", format!("{} needs a number: {} is {}", r.verb.name().to_uppercase(), c.name, e.ty().name()), 0, 0));
            }
            if p.encrypted() {
                return Err(err("query.encrypted", format!("{} is encrypted: it cannot be aggregated", c.name), 0, 0));
            }
        }
        Ok(())
    }

    fn fan_out_error(&self, q: &Query, e: &Expr) -> QueryError {
        let verb = q.verb().name().to_uppercase();
        let cols: Vec<String> = q.columns.iter().map(|c| c.expr.text()).collect();
        let key = e.text();
        let col = cols.first().cloned().unwrap_or_else(|| "AMOUNT".into());
        QueryError::new(
            "query.fan_out",
            format!("{} is one-to-many: grouping {} records by it would count each record once for every related value, so totals would be wrong", key, q.file),
        )
        .at_known(e.at(), key.len())
        .suggest(format!("aggregate per record, then group: {} {} {} PER <a single-valued field>", verb, q.file, col))
        .suggest(format!("or, if counting a record once per value is what you want: {} {} {} PER {} EXPLODE", verb, q.file, col, key))
    }

    fn column(&self, meta: &Rc<FileMeta>, c: &Column, verb: Verb) -> QResult<RColumn> {
        match &c.expr {
            Expr::Id => Ok(RColumn { name: c.as_name.clone().unwrap_or_else(|| "ID".into()), heading: c.as_name.clone().unwrap_or_else(|| meta.def.as_ref().and_then(|d| d.id_name.clone()).unwrap_or_else(|| "ID".into())), expr: None, is_id: true, accum: c.accum.clone(), percent: c.percent }),
            e => {
                let re = self.expr(meta, e)?;
                let p = re.path();
                let name = c.as_name.clone().unwrap_or_else(|| e.text());
                let heading = c.as_name.clone().unwrap_or_else(|| if matches!(e, Expr::Path(_)) { p.heading.clone() } else { e.text() });
                if matches!(re, RExpr::Agg(AggFn::Sum | AggFn::Average, _)) && !p.ty.is_numeric() {
                    return Err(err("query.type", format!("{} needs a number: {} is {}", e.text(), p.text, p.ty.name()), e.at(), 0));
                }
                if !c.accum.is_empty() || c.percent {
                    if verb.aggregates() {
                        return Err(QueryError::new("query.syntax", "TOTAL and the other accumulations are for LIST columns".into()));
                    }
                    if !re.ty().is_numeric() && c.accum.iter().any(|a| matches!(a, AggFn::Sum | AggFn::Average)) || (c.percent && !re.ty().is_numeric()) {
                        return Err(err("query.type", format!("{} is not a number: it cannot be totalled", name), e.at(), 0));
                    }
                }
                Ok(RColumn { name, heading, expr: Some(re), is_id: false, accum: c.accum.clone(), percent: c.percent })
            }
        }
    }

    fn sort_key(&self, meta: &Rc<FileMeta>, e: &Expr, desc: bool, explode: bool, natural: bool) -> QResult<RSort> {
        match e {
            Expr::Id => {
                let id_type = meta.def.as_ref().map_or(FieldType::Text, |d| d.id_type.clone());
                if natural && id_type != FieldType::Text {
                    return Err(natural_not_text("ID", &id_type, e.at(), 2));
                }
                Ok(RSort { expr: None, desc, explode: false, natural })
            }
            other => {
                let re = self.expr(meta, other)?;
                let p = re.path();
                if natural && re.ty() != FieldType::Text {
                    return Err(natural_not_text(&p.text, &re.ty(), other.at(), p.text.len()));
                }
                if p.encrypted() {
                    return Err(err("query.encrypted", format!("{} is encrypted: only equality is possible, so it cannot sort", p.text), other.at(), p.text.len()));
                }
                if p.ty == FieldType::Binary {
                    return Err(err("query.type", format!("{} is binary: it cannot sort", p.text), other.at(), p.text.len()));
                }
                let path_many = p.to_many;
                if path_many && !explode && !matches!(re, RExpr::Agg(..)) {
                    return Err(err(
                        "query.fan_out_sort",
                        format!("{} is one-to-many: sorting by it has no single value per record", p.text),
                        other.at(),
                        p.text.len(),
                    )
                    .suggest(format!("BY {} EXPLODE makes one row per related value", p.text))
                    .suggest("or sort by an aggregate of it, e.g. BY MAX(...)".to_string()));
                }
                if explode && !re.many() {
                    return Err(err("query.syntax", format!("{} has one value per record: EXPLODE explodes a multivalued field or a one-to-many path", p.text), other.at(), p.text.len()));
                }
                if explode && matches!(p.last, Last::Field { virt: true, .. }) {
                    return Err(err("query.computed", format!("{} is a virtual computed field: it cannot be exploded (make it stored)", p.text), other.at(), p.text.len()));
                }
                Ok(RSort { expr: Some(re), desc, explode, natural })
            }
        }
    }

    fn expr(&self, meta: &Rc<FileMeta>, e: &Expr) -> QResult<RExpr> {
        Ok(match e {
            Expr::Id => RExpr::Path(self.path(meta, &Path { steps: vec![Step { name: "ID".into(), at: 0 }] })?),
            Expr::Path(p) => RExpr::Path(self.path(meta, p)?),
            Expr::Agg(f, p) => {
                let rp = self.path(meta, p)?;
                if rp.encrypted() {
                    return Err(err("query.encrypted", format!("{} is encrypted: it cannot be aggregated", rp.text), p.at(), rp.text.len()));
                }
                if matches!(f, AggFn::Sum | AggFn::Average) && !rp.ty.is_numeric() {
                    return Err(err("query.type", format!("{}({}) needs a number: {} is {}", f.name().to_uppercase(), rp.text, rp.text, rp.ty.name()), p.at(), rp.text.len()));
                }
                RExpr::Agg(*f, rp)
            }
            Expr::Bucket(u, p) => {
                let rp = self.path(meta, p)?;
                if !matches!(rp.ty, FieldType::Date | FieldType::DateTime) {
                    return Err(err("query.type", format!("{}({}) needs a date or datetime: {} is {}", u.name().to_uppercase(), rp.text, rp.text, rp.ty.name()), p.at(), rp.text.len()));
                }
                if rp.to_many {
                    return Err(err("query.fan_out", format!("{} is one-to-many: bucket one value per record", rp.text), p.at(), rp.text.len()));
                }
                RExpr::Bucket(*u, rp)
            }
        })
    }

    fn candidates(&self, meta: &FileMeta) -> Vec<String> {
        let mut v = vec!["ID".to_string()];
        if let Some(d) = &meta.def {
            for f in &d.fields {
                v.push(f.name.clone());
            }
        }
        v.extend(self.st.reverse_of(&meta.row.name).iter().map(|r| r.name.clone()));
        v.extend(self.st.same_key_reaches(&meta.row.name).into_iter().map(|r| r.name));
        v
    }

    fn path_for_field(&self, meta: &Rc<FileMeta>, f: &FieldDef) -> QResult<RPath> {
        let encrypted = f.pos != 0 && meta.is_encrypted(f.pos);
        let masked = encrypted && !self.host.may_decrypt(&meta.row.name, f.pos);
        let mut sensitive = f.sensitive || meta.row.sensitive;
        if let Some(c) = &f.computed {
            if let Some(e) = &c.error {
                return Err(QueryError::new("query.computed", format!("computed field {} does not compile yet ({}): fix it with the catalog's computed change", f.name, e)));
            }
            // A formula that follows a same-key member reads that member's file for the caller: one who may not read it may not use
            // the field (nothing partial)
            if let Some((target, step)) = catalog::computed::first_unreadable(self.st, &meta.row.name, f, &|n| self.host.may_read(n)) {
                return Err(QueryError::new("query.permission", format!("{} reads file {} through {}, which you may not read", f.name, target, step)));
            }
            // A value computed from sensitive fields is as sensitive as they are.
            if let Some(d) = &meta.def {
                sensitive |= c.refs.iter().filter_map(|r| d.field_by_id(*r)).any(|g| g.sensitive);
            }
        }
        Ok(RPath {
            text: f.name.clone(),
            hops: vec![],
            last: Last::Field { pos: f.pos, shape: f.shape, dynamic: false, value_pos: None, field_id: Some(f.id), masked, encrypted, virt: f.is_virtual() },
            file: meta.row.name.clone(),
            ks: meta.row.ks,
            meta: meta.clone(),
            ty: f.ty.clone(),
            ci: f.ci,
            natural: f.natural,
            to_many: false,
            heading: f.heading(),
            sensitive,
        })
    }

    /// Resolves `a->b->c` starting in `base`.
    pub fn path(&self, base: &Rc<FileMeta>, p: &Path) -> QResult<RPath> {
        let mut cur = base.clone();
        let mut hops: Vec<Hop> = Vec::new();
        let n = p.steps.len();
        let mut i = 0;
        while i < n {
            let mut step = &p.steps[i];
            i += 1;
            // `lines.qty`: a group's name and then its column is the one field
            let mut via_group: Option<String> = None;
            if i < n {
                if let Some(g) = cur.def.as_ref().and_then(|d| d.groups.iter().find(|g| same_name(&g.name, &step.name))) {
                    let col = &p.steps[i];
                    let member = cur.def.as_ref().and_then(|d| d.field(&col.name)).filter(|f| f.group.as_deref().is_some_and(|fg| same_name(fg, &g.name)));
                    match member {
                        Some(_) => {
                            via_group = Some(g.name.clone());
                            step = col;
                            i += 1;
                        }
                        None => {
                            let members: Vec<String> = cur.def.as_ref().map(|d| d.group_members(&g.name).iter().map(|f| f.name.clone()).collect()).unwrap_or_default();
                            return Err(err("query.path", format!("{} is not a column of the group {}", col.name, g.name), col.at, col.name.len()).suggest_all(nearest(&col.name, &members)));
                        }
                    }
                }
            }
            let last = i == n;
            let name = step.name.as_str();
            let (at, len) = (step.at, name.len());
            let cur_name = cur.row.name.clone();
            // The id.
            if name.eq_ignore_ascii_case("ID") || cur.def.as_ref().and_then(|d| d.id_name.as_deref()).is_some_and(|n| same_name(n, name)) {
                if !last {
                    return Err(err("query.path", format!("{} is the record id, a value: a path cannot continue after it", name), at, len));
                }
                return self.finish(&cur, hops, Last::Id, p, cur.def.as_ref().map_or(FieldType::Text, |d| d.id_type.clone()), false, "ID".into());
            }
            // A defined field (by name).
            if let Some(d) = &cur.def {
                if let Some(f) = d.field(name) {
                    if let (Some(g), None) = (&f.group, &via_group) {
                        // (a row formula is read by its own name: one answer for each row, as a list)
                        if !self.bare_group_ok.get() && !f.is_virtual() {
                            if self.legacy.get() {
                                self.rewrites.borrow_mut().push((at, g.clone()));
                            } else {
                                return Err(err("query.path", format!("{} is a column of the group {}: write {}.{}", f.name, g, g, name), at, len).suggest(format!("{}.{}", g, name)));
                            }
                        }
                    }
                    if f.is_ref() && !last {
                        let spec = f.refspec.clone().ok_or_else(|| err("query.path", format!("{} has no relationship", f.name), at, len))?;
                        let target = self.find_file(&spec.file, 0).map_err(|e| e.at_known(at, len))?;
                        hops.push(Hop::Fwd { from: cur_name.clone(), field: f.clone(), spec, target: target.row.name.clone(), target_ks: target.row.ks, from_meta: cur.clone() });
                        cur = target;
                        continue;
                    }
                    if !last {
                        return Err(err("query.path", format!("{} is not a ref: -> follows relationships only", f.name), at, len).suggest(format!("declare it with: wmv catalog ref {} {} <file> --reverse <name>", cur_name, f.name)));
                    }
                    let mut rp = self.path_for_field(&cur, f)?;
                    return self.finish_field(rp.last.clone(), &mut rp, hops, p, &cur);
                }
            }
            // A relationship seen from here (reverse name).
            if let Some(rev) = self.st.reverse_named(&cur_name, name) {
                let Some(src) = self.st.files.get(&rev.file) else { continue };
                let Some(f) = self.st.field_of(&rev.file, rev.field_id) else { continue };
                if !self.host.may_read(&rev.file) {
                    return Err(err("query.permission", format!("{} leads to file {}, which you may not read", name, rev.file), at, len));
                }
                let spec = f.refspec.clone().expect("a reverse names a ref");
                let src_meta = self.meta_of(&src.row.name);
                hops.push(Hop::Rev { from: cur_name.clone(), file: src.row.name.clone(), ks: src.row.ks, field: f.clone(), spec, target_meta: cur.clone(), src_meta: src_meta.clone() });
                cur = src_meta;
                if last {
                    // A relationship named last gives the related records' ids.
                    return self.finish(&cur, hops, Last::Id, p, cur.def.as_ref().map_or(FieldType::Text, |d| d.id_type.clone()), false, name.to_string());
                }
                continue;
            }
            // A member of a same-key set this file belongs to: the one record that shares this record's key (round C-SK).  A person who may
            // not read the member's file may not use it in any way: nothing partial.
            if let Some(r) = self.st.same_key_reach(&cur_name, name) {
                if !self.host.may_read(&r.file) {
                    return Err(err("query.permission", format!("{} leads to file {}, which you may not read", name, r.file), at, len));
                }
                let target = self.meta_of(&r.file);
                let by_of = |m: &FileMeta, fid: Option<u32>| fid.and_then(|id| m.def.as_ref().and_then(|d| d.field_by_id(id)).cloned());
                hops.push(Hop::SameKey { from: cur_name.clone(), set: r.set.clone(), name: r.name.clone(), file: r.file.clone(), ks: target.row.ks, from_by: by_of(&cur, r.from_by), by: by_of(&target, r.by), target_meta: target.clone() });
                cur = target;
                if last {
                    // a member named last is the partner's id (empty when there is none): `IS EMPTY` tells whether a partner exists
                    return self.finish(&cur, hops, Last::Id, p, cur.def.as_ref().map_or(FieldType::Text, |d| d.id_type.clone()), false, name.to_string());
                }
                continue;
            }
            // A position of an undefined (or defined) file: F3, F3.2.
            if let Some((fpos, vpos, spos)) = positional(name) {
                if !last {
                    return Err(err("query.path", format!("{} is a plain position, not a relationship", name), at, len));
                }
                let def_f = cur.def.as_ref().and_then(|d| d.field_at(fpos)).cloned();
                if let Some(f) = def_f {
                    let mut rp = self.path_for_field(&cur, &f)?;
                    if let Last::Field { value_pos, .. } = &mut rp.last {
                        if let Some(v) = vpos {
                            *value_pos = Some((v, spos));
                        }
                    }
                    rp.text = p.text();
                    let l = rp.last.clone();
                    return self.finish_field(l, &mut rp, hops, p, &cur);
                }
                let encrypted = cur.is_encrypted(fpos);
                let masked = encrypted && !self.host.may_decrypt(&cur.row.name, fpos);
                let last = Last::Field { pos: fpos, shape: Shape::Multi2, dynamic: true, value_pos: vpos.map(|v| (v, spos)), field_id: None, masked, encrypted, virt: false };
                return self.finish(&cur, hops, last, p, FieldType::Auto, false, name.to_string());
            }
            let names = self.candidates(&cur);
            let mut e = err("query.unknown_word", format!("{} is not a field or relationship of {}", name, cur_name), at, len).suggest_all(nearest(name, &names));
            if cur.def.is_none() {
                e = e.suggest(format!("{} has no catalog entry: name fields by position (F1, F2, F3.2)", cur_name));
            }
            // the dot means only "a member of": names hold none (an old name with a dot is read with `_`)
            if name.contains('.') {
                e = e.suggest(format!("names hold no dot (it means \"a member of\"): write {}", name.replace('.', "_")));
            }
            return Err(e);
        }
        Err(QueryError::new("query.path", "an empty path".into()))
    }

    fn finish_field(&self, last: Last, rp: &mut RPath, hops: Vec<Hop>, p: &Path, cur: &Rc<FileMeta>) -> QResult<RPath> {
        let to_many = hops.iter().any(|h| h.to_many()) || matches!(last, Last::Field { shape: Shape::Multi | Shape::Multi2, value_pos: None, dynamic: false, .. }) && !hops.is_empty();
        let _ = cur;
        let mut out = rp.clone();
        out.hops = hops;
        out.to_many = to_many || out.hops.iter().any(|h| h.to_many());
        out.text = p.text();
        // Rights of the file the field lives in were checked when the hop was resolved.
        if !self.host.may_read(&out.file) {
            return Err(QueryError::new("query.permission", format!("you may not read file {}", out.file)));
        }
        Ok(out)
    }

    fn finish(&self, cur: &Rc<FileMeta>, hops: Vec<Hop>, last: Last, p: &Path, ty: FieldType, ci: bool, heading: String) -> QResult<RPath> {
        let to_many = hops.iter().any(|h| h.to_many());
        Ok(RPath { text: p.text(), hops, last, file: cur.row.name.clone(), ks: cur.row.ks, meta: cur.clone(), ty, ci, natural: false, to_many, heading, sensitive: cur.row.sensitive })
    }

    /// One relationship followed from `cur`: the hop and the file it arrives at.
    fn arrive(&self, cur: &Rc<FileMeta>, step: &Step) -> QResult<(Hop, Rc<FileMeta>)> {
        let sub = Path { steps: vec![step.clone()] };
        let rp = self.path(cur, &sub)?;
        Ok(match rp.hops.into_iter().next() {
            Some(h) => {
                let (n, _) = h.arrives();
                let m = self.meta_of(&n.to_string());
                (h, m)
            }
            None => {
                // A forward ref named as the last step of a path is a field, not a hop.
                let d = cur.def.as_ref().and_then(|d| d.field(&step.name)).cloned();
                let Some(f) = d.filter(|f| f.is_ref()) else {
                    return Err(err("query.path", format!("{} is not a relationship: any(... for x in {}) needs one", step.name, step.name), step.at, step.name.len()));
                };
                let spec = f.refspec.clone().expect("ref");
                let target = self.find_file(&spec.file, 0)?;
                (Hop::Fwd { from: cur.row.name.clone(), field: f, spec: spec.clone(), target: target.row.name.clone(), target_ks: target.row.ks, from_meta: cur.clone() }, target)
            }
        })
    }

    /// The file a chain of relationships (each a path of its own, outermost first) arrives at, starting at `base`.
    pub fn scope_meta(&self, base: &Rc<FileMeta>, scope: &[Path]) -> QResult<Rc<FileMeta>> {
        let mut cur = base.clone();
        for p in scope {
            for step in &p.steps {
                cur = self.arrive(&cur, step)?.1;
            }
        }
        Ok(cur)
    }

    pub fn base_meta(&self, file: &str) -> QResult<Rc<FileMeta>> {
        self.find_file(file, 0)
    }

    pub fn expr_many(&self, meta: &Rc<FileMeta>, e: &Expr) -> QResult<bool> {
        Ok(self.expr(meta, e)?.many())
    }

    /// Names a file answers to inside a sentence: its fields and the relationships that end at it.
    pub fn names_of(&self, meta: &FileMeta) -> Vec<String> {
        self.candidates(meta)
    }

    // ---- conditions ------------------------------------------------------------------------

    fn cond(&self, meta: &Rc<FileMeta>, c: &Cond) -> QResult<RCond> {
        Ok(match c {
            Cond::And(v) | Cond::Or(v) => {
                // An EVERY test that sits beside `f IS EMPTY` (OR) or `f IS NOT EMPTY` (AND) has
                // said what it means for no values: it gets no transition warning.
                let is_or = matches!(c, Cond::Or(_));
                let before = self.covered.borrow().len();
                for x in v {
                    let t = match x {
                        Cond::Test(t) if is_or => Some(t),
                        Cond::Not(n) if !is_or => match n.as_ref() {
                            Cond::Test(t) => Some(t),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(Test { op: Op::IsEmpty, expr: Expr::Path(p), .. }) = t {
                        self.covered.borrow_mut().push(p.text());
                    }
                }
                let items: QResult<Vec<RCond>> = v.iter().map(|x| self.cond(meta, x)).collect();
                self.covered.borrow_mut().truncate(before);
                if is_or {
                    RCond::Or(items?)
                } else {
                    RCond::And(items?)
                }
            }
            Cond::Not(x) => RCond::Not(Box::new(self.cond(meta, x)?)),
            Cond::Group(path, inner) => self.group_cond(meta, path, inner)?,
            // every(c for x in rel) is: there is one, and none fails c.  Over no rows it is false.
            Cond::Every(path, inner) => {
                let some = self.group_cond(meta, path, inner)?;
                let failing = self.group_cond(meta, path, &Cond::Not(inner.clone()))?;
                RCond::And(vec![some, RCond::Not(Box::new(failing))])
            }
            Cond::Test(t) => RCond::Test(self.test(meta, t)?),
        })
    }

    /// `any(cond for x in COLLECTION)`: the collection is a group of the file (its rows) or a chain of relationships
    /// (the condition then applies to ONE related record).
    fn group_cond(&self, meta: &Rc<FileMeta>, path: &Path, inner: &Cond) -> QResult<RCond> {
        if let [step] = path.steps.as_slice() {
            let group = meta.def.as_ref().and_then(|d| d.groups.iter().find(|g| same_name(&g.name, &step.name))).map(|g| g.name.clone());
            if let Some(group) = group {
                let (b0, r0) = (self.bare_group_ok.replace(true), self.in_rows.replace(true));
                let c = self.cond(meta, inner);
                self.bare_group_ok.set(b0);
                self.in_rows.set(r0);
                return Ok(RCond::Rows { group, cond: Box::new(c?) });
            }
        }
        let mut cur = meta.clone();
        let mut hops = Vec::new();
        for step in &path.steps {
            let (hop, arrives) = self.arrive(&cur, step)?;
            hops.push(hop);
            cur = arrives;
        }
        let file = cur.row.name.clone();
        Ok(RCond::Group { hops, file, cond: Box::new(self.cond(&cur, inner)?) })
    }

    fn test(&self, meta: &Rc<FileMeta>, t: &Test) -> QResult<RTest> {
        let expr = self.expr(meta, &t.expr)?;
        let p = expr.path().clone();
        let ty = expr.ty();
        let ci = p.ci;
        if t.natural && ty != FieldType::Text {
            return Err(natural_not_text(&p.text, &ty, t.at, p.text.len()));
        }
        // a tree's `natural` on a field that is not natural itself: the leaves are keyed naturally (eval), the literals the same
        let natural_leaf = t.natural && !p.natural;
        self.lit_natural.set((p.natural || t.natural) && ty == FieldType::Text);
        if p.masked() {
            return Err(err(
                "query.encrypted",
                format!("{} is encrypted and you may not decrypt it: it cannot select records", p.text),
                t.at,
                p.text.len(),
            ));
        }
        let at = t.at;
        let lit = |o: &Operand| self.literal(&ty, ci, o, &p.text, at);
        let ordered_only = |what: &str| -> QResult<()> {
            if p.encrypted() {
                return Err(err("query.encrypted", format!("{} is encrypted: only = <> and IN are possible, not {}", p.text, what), at, p.text.len()));
            }
            Ok(())
        };
        if self.explicit_lists.get() && !self.in_rows.get() && t.bare && expr.many() && !matches!(t.op, Op::IsEmpty | Op::IsInvalid | Op::IsMissing | Op::IsTrue) {
            let q = &p.text;
            return Err(err(
                "query.syntax",
                format!("{q} holds several values: in a stored condition say which test is meant, with ANY, EVERY or NO in front"),
                at,
                q.len(),
            )
            .suggest(format!("ANY {q} ..."))
            .suggest(format!("EVERY {q} ..."))
            .suggest(format!("NO {q} ...")));
        }
        if let Some((cmp, rpath, rq)) = field_cmp(&t.op) {
            return self.field_test(meta, t, expr, cmp, rpath, rq);
        }
        let mut quant = t.quant;
        if let Op::Eq(o) | Op::Ne(o) = &t.op {
            let text = match o {
                Operand::Str(s) => Some(s.clone()),
                Operand::Param(n) => match self.params.get(n) {
                    Some(Json::Str(s)) => Some(s.clone()),
                    _ => None,
                },
                _ => None,
            };
            if let Some(s) = text.filter(|s| s.contains('*') || s.contains('?')) {
                let like = s.replace('%', "\\%").replace('_', "\\_").replace('*', "%").replace('?', "_");
                self.warnings.borrow_mut().push(format!(
                    "{} {} \"{}\" compares exactly: * and ? are ordinary characters in a value, as in SD; did you mean LIKE \"{}\"?",
                    p.text,
                    t.op.symbol(),
                    s,
                    like
                ));
            }
        }
        let op = match &t.op {
            Op::Eq(o) => ROp::Cmp(Cmp::Eq, lit(o)?),
            Op::Ne(o) => ROp::Cmp(Cmp::Ne, lit(o)?),
            Op::Lt(o) => {
                ordered_only("<")?;
                ROp::Cmp(Cmp::Lt, lit(o)?)
            }
            Op::Le(o) => {
                ordered_only("<=")?;
                ROp::Cmp(Cmp::Le, lit(o)?)
            }
            Op::Gt(o) => {
                ordered_only(">")?;
                ROp::Cmp(Cmp::Gt, lit(o)?)
            }
            Op::Ge(o) => {
                ordered_only(">=")?;
                ROp::Cmp(Cmp::Ge, lit(o)?)
            }
            Op::Between(a, b) => {
                ordered_only("BETWEEN")?;
                ROp::Between(lit(a)?, lit(b)?)
            }
            Op::In(list) => {
                let mut v = Vec::new();
                for o in list {
                    if let Operand::Param(name) = o {
                        if let Some(Json::Arr(items)) = self.params.get(name) {
                            for it in items {
                                v.push(self.literal_json(&ty, ci, it, &p.text, at, name)?);
                            }
                            continue;
                        }
                    }
                    v.push(lit(o)?);
                }
                ROp::In(v)
            }
            Op::Like(o) => {
                ordered_only("LIKE")?;
                let s = self.text_operand(o, at)?;
                let toks = like_tokens(&if ci { text::compare::fold_full(&s) } else { s });
                if toks.len() > text::matches::MAX_ELEMENTS {
                    return Err(err("query.pattern_too_long", format!("the LIKE pattern has more than {} elements", text::matches::MAX_ELEMENTS), at, 0));
                }
                ROp::Like(toks)
            }
            Op::Regex(o) => {
                ordered_only("MATCHES REGEX")?;
                let s = self.text_operand(o, at)?;
                let re = text::regex::Regex::new(&s).map_err(|e| err("query.bad_literal", format!("the pattern is not a valid regular expression: {}", e), at, 0))?;
                ROp::Regex(Rc::new(re))
            }
            Op::IsEmpty => ROp::IsEmpty,
            Op::IsMissing => ROp::IsMissing,
            Op::IsInvalid => ROp::IsInvalid,
            Op::IsTrue => {
                let q = &p.text;
                if ty == FieldType::Boolean {
                    ROp::Cmp(Cmp::Eq, lit(&Operand::Bool(true))?)
                } else if t.quant == Quant::No {
                    // NO field and field IS EMPTY are one meaning.
                    quant = Quant::Any;
                    ROp::IsEmpty
                } else {
                    return Err(err(
                        "query.bare_field",
                        format!("{q} is {}, not a boolean: a field written on its own is true or false, so only a boolean field can be; it used to mean 'has a value', which also matched 0 and false", ty.name()),
                        at,
                        q.len(),
                    )
                    .suggest(format!("{q} IS NOT EMPTY"))
                    .suggest(format!("{q} IS EMPTY")));
                }
            }
            Op::InPeriod(per) => {
                ordered_only("IN <period>")?;
                let (first, last) = self.period_days(per, &p.text, at)?;
                match ty {
                    FieldType::Date => ROp::Between(lit(&Operand::Str(value::format_date(first)))?, lit(&Operand::Str(value::format_date(last)))?),
                    FieldType::DateTime => {
                        let lo = value::format_datetime_utc(self.st.tz.midnight_utc(first));
                        let hi = value::format_datetime_utc(self.st.tz.midnight_utc(last + 1) - 1);
                        ROp::Between(lit(&Operand::Str(lo))?, lit(&Operand::Str(hi))?)
                    }
                    _ => return Err(err("query.bad_literal", format!("IN {} compares with a date or datetime; {} is {}", per_name(per), p.text, ty.name()), at, 0)),
                }
            }
        };
        Ok(RTest { quant, expr, op, natural_leaf })
    }

    /// A comparison of the field with another field of the same record.
    fn field_test(&self, meta: &Rc<FileMeta>, t: &Test, left: RExpr, cmp: Cmp, rpath: &Path, rq: Option<Quant>) -> QResult<RTest> {
        let at = t.at;
        let lp = left.path().clone();
        let right = self.expr(meta, &Expr::Path(rpath.clone())).map_err(|mut e| {
            // a word where a value was meant: it is read as a field, so say how a text value is written
            if e.code == "query.unknown_word" && rpath.steps.len() == 1 {
                let w = &rpath.steps[0].name;
                e.message = format!("{} (a text value is written in quotes: \"{}\")", e.message, w);
                e = e.suggest(format!("\"{}\"", w));
            }
            e
        })?;
        let rp = right.path().clone();
        if rp.masked() {
            return Err(err("query.encrypted", format!("{} is encrypted and you may not decrypt it: it cannot select records", rp.text), at, rp.text.len()));
        }
        if matches!(cmp, Cmp::Lt | Cmp::Le | Cmp::Gt | Cmp::Ge) {
            for p in [&lp, &rp] {
                if p.encrypted() {
                    return Err(err("query.encrypted", format!("{} is encrypted: only = and <> are possible, not an order", p.text), at, p.text.len()));
                }
            }
        }
        let (lt, rt) = (left.ty(), right.ty());
        if field_kind(&lt).zip(field_kind(&rt)).is_none_or(|(a, b)| !kinds_meet(a, b)) {
            return Err(err("query.type", format!("{} is {} and {} is {}: two fields of those kinds cannot be compared", lp.text, lt.name(), rp.text, rt.name()), at, lp.text.len())
                .suggest("compare fields of one kind (a date with a date, a number with a number, text with text)"));
        }
        if matches!(cmp, Cmp::Lt | Cmp::Le | Cmp::Gt | Cmp::Ge) && (lt == FieldType::Boolean || rt == FieldType::Boolean) {
            return Err(err("query.type", format!("{} and {}: a boolean is compared with = or <> only", lp.text, rp.text), at, lp.text.len()));
        }
        if self.explicit_lists.get() && !self.in_rows.get() && rq.is_none() && right.many() {
            let q = &rp.text;
            return Err(err("query.syntax", format!("{q} holds several values: in a stored condition say which test is meant, with ANY, EVERY or NO in front of it"), at, q.len())
                .suggest(format!("ANY {q}"))
                .suggest(format!("EVERY {q}"))
                .suggest(format!("NO {q}")));
        }
        Ok(RTest { quant: t.quant, expr: left, op: ROp::CmpField(cmp, Box::new(right), rq.unwrap_or(Quant::Any)), natural_leaf: false })
    }

    /// The first and last day (local, in the database's time zone) of a named period.
    fn period_days(&self, per: &Period, name: &str, at: usize) -> QResult<(i64, i64)> {
        let today = self.st.tz.local_day(self.now);
        let bad = |m: String| err("query.bad_literal", m, at, 0);
        Ok(match per {
            Period::This(u) => span(*u, today),
            Period::Last(u) => span(*u, shift(today, -1, *u)),
            Period::LastN(n, u) => {
                if *n > 1_000_000 {
                    return Err(bad(format!("LAST {} {}S is too many", n, u.name().to_uppercase())));
                }
                (shift(today, -*n, *u) + 1, today)
            }
            Period::Month(o) => {
                let s = self.period_text(o, at)?;
                let b = s.as_bytes();
                let ok = b.len() == 7 && b[4] == b'-' && b[..4].iter().chain(&b[5..]).all(|c| c.is_ascii_digit());
                let (y, m) = if ok { (s[..4].parse::<i64>().unwrap_or(0), s[5..].parse::<i64>().unwrap_or(0)) } else { (0, 0) };
                if !ok || y < 1 || !(1..=12).contains(&m) {
                    return Err(bad(format!("'{}' is not a month of a year (the type of IN MONTH, tested against {}): write the year and the month, \"2026-04\"", s, name)));
                }
                let first = value::days_from_civil(y, m, 1);
                (first, first + value::days_in_month(y, m) - 1)
            }
            Period::Year(o) => {
                let s = self.period_text(o, at)?;
                let y: i64 = s.trim().parse().ok().filter(|y| (1..=9999).contains(y)).ok_or_else(|| bad(format!("'{}' is not a year (IN YEAR 2026)", s)))?;
                (value::days_from_civil(y, 1, 1), value::days_from_civil(y, 12, 31))
            }
        })
    }

    fn period_text(&self, o: &Operand, at: usize) -> QResult<String> {
        match o {
            Operand::Str(s) | Operand::Num(s) => Ok(s.clone()),
            Operand::Param(p) => match self.params.get(p) {
                Some(Json::Str(s)) | Some(Json::Num(s)) => Ok(s.clone()),
                Some(_) => Err(err("query.bad_literal", format!("parameter :{} must be text or a number here", p), at, 0)),
                None => Err(err("query.param_missing", format!("parameter :{} was not given", p), at, 0)),
            },
            _ => Err(err("query.bad_literal", "a month is text such as \"2026-04\" and a year a number".into(), at, 0)),
        }
    }

    fn text_operand(&self, o: &Operand, at: usize) -> QResult<String> {
        match o {
            Operand::Str(s) => Ok(s.clone()),
            Operand::Param(p) => match self.params.get(p) {
                Some(Json::Str(s)) => Ok(s.clone()),
                Some(_) => Err(err("query.bad_literal", format!("parameter :{} must be text here", p), at, 0)),
                None => Err(err("query.param_missing", format!("parameter :{} was not given", p), at, 0)),
            },
            _ => Err(err("query.bad_literal", "a pattern is a quoted text".into(), at, 0)),
        }
    }

    fn literal(&self, ty: &FieldType, ci: bool, o: &Operand, name: &str, at: usize) -> QResult<Lit> {
        match o {
            Operand::Param(p) => {
                let v = self.params.get(p).ok_or_else(|| err("query.param_missing", format!("parameter :{} was not given", p), at, 0))?;
                self.literal_json(ty, ci, v, name, at, p)
            }
            Operand::Field(p, _) => Err(err("query.syntax", format!("{} is a field: a field is compared with = <> < <= > >= only", p.text()), at, 0)),
            Operand::Str(s) => self.typed(ty, ci, s, name, at, true),
            Operand::Num(n) => {
                if matches!(ty, FieldType::Date | FieldType::Time | FieldType::DateTime) {
                    return Err(err("query.bad_literal", format!("{} is a {}: compare it with a quoted ISO value, TODAY or NOW, not the number {}", name, ty.name(), n), at, 0));
                }
                self.typed(ty, ci, n, name, at, false)
            }
            Operand::Bool(b) => match ty {
                FieldType::Boolean => self.typed(ty, ci, if *b { "1" } else { "0" }, name, at, false),
                _ => Err(err("query.bad_literal", format!("{} is {}, not a boolean", name, ty.name()), at, 0)),
            },
            Operand::Today(_) | Operand::TodayMonths(_) => {
                let base = self.st.tz.local_day(self.now);
                let today = match o {
                    Operand::Today(d) => base + d,
                    Operand::TodayMonths(m) => add_months(base, *m),
                    _ => base,
                };
                match ty {
                    FieldType::Date => self.typed(ty, ci, &value::format_date(today), name, at, false),
                    FieldType::DateTime => {
                        let secs = self.st.tz.midnight_utc(today);
                        self.typed(ty, ci, &value::format_datetime_utc(secs), name, at, false)
                    }
                    _ => Err(err("query.bad_literal", format!("TODAY compares with a date or datetime; {} is {}", name, ty.name()), at, 0)),
                }
            }
            Operand::Now => match ty {
                FieldType::DateTime => self.typed(ty, ci, &value::format_datetime_utc(self.now), name, at, false),
                FieldType::Date => {
                    let today = self.st.tz.local_day(self.now);
                    self.typed(ty, ci, &value::format_date(today), name, at, false)
                }
                FieldType::Time => {
                    let local = (self.now + self.st.tz.offset_at(self.now) as i64).rem_euclid(86400);
                    self.typed(ty, ci, &format!("{:02}:{:02}:{:02}", local / 3600, (local % 3600) / 60, local % 60), name, at, false)
                }
                _ => Err(err("query.bad_literal", format!("NOW compares with a date, time or datetime; {} is {}", name, ty.name()), at, 0)),
            },
        }
    }

    fn literal_json(&self, ty: &FieldType, ci: bool, v: &Json, name: &str, at: usize, p: &str) -> QResult<Lit> {
        match v {
            Json::Str(s) => self.typed(ty, ci, s, name, at, true),
            Json::Num(n) => self.typed(ty, ci, n, name, at, false),
            Json::Bool(b) => match ty {
                FieldType::Boolean => self.typed(ty, ci, if *b { "1" } else { "0" }, name, at, false),
                _ => Err(err("query.bad_literal", format!("parameter :{} is a boolean but {} is {}", p, name, ty.name()), at, 0)),
            },
            _ => Err(err("query.bad_literal", format!("parameter :{} must be a text, number or boolean", p), at, 0)),
        }
    }

    /// A literal typed by the field it meets; a value that does not fit is an error that says so.
    fn typed(&self, ty: &FieldType, ci: bool, s: &str, name: &str, at: usize, quoted: bool) -> QResult<Lit> {
        let _ = quoted;
        let s2: String;
        let mut text = s;
        match ty {
            FieldType::Date => {
                let parts: Vec<&str> = s.split(['-', '/', '.']).collect();
                let numeric_parts = parts.len() == 3 && parts.iter().all(|x| !x.is_empty() && x.bytes().all(|c| c.is_ascii_digit()));
                let iso_shape = parts.first().is_some_and(|p| p.len() == 4) && s.matches('-').count() == 2 && !s.contains('/') && !s.contains('.');
                if value::parse_date_iso(s).is_none() && value::parse_date(s).is_none() && numeric_parts && !iso_shape {
                    return Err(err("query.ambiguous_date", format!("'{}' could be day-month or month-day: dates are ISO, YYYY-MM-DD, or TODAY - n", s), at, 0).suggest("\"2026-11-23\"").suggest("TODAY - 30"));
                }
                // a literal in ISO form is the value it names: the stored form is digits
                if let Some(c) = value::date_from_iso(s) {
                    s2 = c;
                    text = &s2;
                }
            }
            FieldType::Time => {
                if let Some(c) = value::time_from_iso(s) {
                    s2 = c;
                    text = &s2;
                }
            }
            FieldType::DateTime => {
                // a date alone is midnight of that day
                if let Some(d) = value::date_from_iso(s).or_else(|| value::parse_date(s).map(|_| s.to_string())) {
                    s2 = format!("{}00000000", d);
                    text = &s2;
                } else if let Some(c) = value::datetime_from_iso(s) {
                    s2 = c;
                    text = &s2;
                } else if s.contains('/') {
                    return Err(err("query.ambiguous_date", format!("'{}' could be day-month or month-day: datetimes are ISO UTC, YYYY-MM-DDTHH:MM:SSZ", s), at, 0).suggest("\"2026-11-23T15:05:00Z\""));
                }
            }
            FieldType::Boolean => {
                s2 = match s.to_ascii_lowercase().as_str() {
                    "true" => "1".into(),
                    "false" => "0".into(),
                    _ => s.to_string(),
                };
                text = &s2;
            }
            _ => {}
        }
        match ty.key_n(text, ci, self.lit_natural.get()) {
            Some(k) => Ok(Lit { key: k, text: text.to_string() }),
            None => {
                if text.is_empty() {
                    return Err(err("query.bad_literal", "an empty value is tested with IS EMPTY".into(), at, 0));
                }
                Err(err("query.bad_literal", format!("'{}' is not a valid {} (the type of {})", s, ty.name(), name), at, 0).suggest(type_hint(ty)))
            }
        }
    }

    fn when(&self, meta: &Rc<FileMeta>, c: &Cond) -> QResult<RWhen> {
        let mut group: Option<String> = None;
        fn walk(r: &Resolver, meta: &Rc<FileMeta>, c: &Cond, group: &mut Option<String>) -> QResult<()> {
            match c {
                Cond::And(v) | Cond::Or(v) => v.iter().try_for_each(|x| walk(r, meta, x, group)),
                Cond::Not(x) => walk(r, meta, x, group),
                Cond::Group(p, _) | Cond::Every(p, _) => Err(err("query.when_target", "WHEN filters the values of a group of the base file; a condition over related records belongs in WHERE".into(), p.at(), 0)),
                Cond::Test(t) => {
                    let Expr::Path(p) = &t.expr else { return Err(err("query.when_target", "WHEN tests fields of one group".into(), t.at, 0)) };
                    let qualified = p.steps.len() == 2 && meta.def.as_ref().is_some_and(|d| d.groups.iter().any(|g| same_name(&g.name, &p.steps[0].name)));
                    if p.steps.len() != 1 && !qualified {
                        return Err(err("query.when_target", format!("WHEN filters the values of a group of {}: {} is reached through a path, so it cannot", meta.row.name, p.text()), t.at, 0).suggest("WHERE selects records by a path; WHEN filters the group's parallel values"));
                    }
                    let name = &p.steps[p.steps.len() - 1].name;
                    let f = meta.def.as_ref().and_then(|d| d.field(name));
                    let Some(f) = f else {
                        return Err(err("query.when_target", format!("{} is not a defined field: WHEN needs fields in a group", name), t.at, name.len()));
                    };
                    if f.shape == Shape::Single {
                        return Err(err("query.when_target", format!("{} is single-valued: there are no values to filter; use WHERE", f.name), t.at, name.len()).suggest(format!("WHERE {} ...", f.name)));
                    }
                    let Some(g) = &f.group else {
                        return Err(err("query.when_target", format!("{} is multivalued but not in a group: WHEN needs the parallel values of a group", f.name), t.at, name.len()).suggest("define a group in the catalog (--group NAME on its fields)"));
                    };
                    match group {
                        None => *group = Some(g.clone()),
                        Some(h) if h != g => return Err(err("query.when_target", format!("a WHEN condition tests one group: {} and {} differ", h, g), t.at, name.len())),
                        _ => {}
                    }
                    Ok(())
                }
            }
        }
        walk(self, meta, c, &mut group)?;
        self.bare_group_ok.set(true);
        let cond = self.cond(meta, c);
        self.bare_group_ok.set(false);
        let cond = cond?;
        Ok(RWhen { group: group.unwrap_or_default(), cond })
    }
}

/// A day plus `n` calendar months: the day of the month is kept, or the last day of a shorter month.
pub fn add_months(day: i64, n: i64) -> i64 {
    let n = n.clamp(-1_200_000, 1_200_000);
    let (y, m, d) = value::civil_from_days(day);
    let total = y * 12 + (m - 1) + n;
    let (ny, nm) = (total.div_euclid(12), total.rem_euclid(12) + 1);
    value::days_from_civil(ny, nm, d.min(value::days_in_month(ny, nm)))
}

/// A day moved by `n` units (a quarter is 3 months, a week 7 days).
fn shift(day: i64, n: i64, unit: Unit) -> i64 {
    match unit {
        Unit::Day => day + n,
        Unit::Week => day + 7 * n,
        Unit::Month => add_months(day, n),
        Unit::Quarter => add_months(day, 3 * n),
        Unit::Year => add_months(day, 12 * n),
    }
}

/// The first and last day of the week (Monday first), month, quarter or year that holds `day`.
fn span(unit: Unit, day: i64) -> (i64, i64) {
    let (y, m, _) = value::civil_from_days(day);
    match unit {
        Unit::Day => (day, day),
        Unit::Week => {
            let s = day - value::weekday(day);
            (s, s + 6)
        }
        Unit::Month => {
            let s = value::days_from_civil(y, m, 1);
            (s, s + value::days_in_month(y, m) - 1)
        }
        Unit::Quarter => {
            let s = value::days_from_civil(y, (m - 1) / 3 * 3 + 1, 1);
            (s, add_months(s, 3) - 1)
        }
        Unit::Year => (value::days_from_civil(y, 1, 1), value::days_from_civil(y, 12, 31)),
    }
}

fn per_name(p: &Period) -> String {
    match p {
        Period::This(u) => format!("THIS {}", u.name().to_uppercase()),
        Period::Last(u) => format!("LAST {}", u.name().to_uppercase()),
        Period::LastN(n, u) => format!("LAST {} {}S", n, u.name().to_uppercase()),
        Period::Month(_) => "MONTH".into(),
        Period::Year(_) => "YEAR".into(),
    }
}

/// The comparison of an operator, and the field it is compared with, when the right side is a field.
fn field_cmp(op: &Op) -> Option<(Cmp, &Path, Option<Quant>)> {
    let (c, o) = match op {
        Op::Eq(o) => (Cmp::Eq, o),
        Op::Ne(o) => (Cmp::Ne, o),
        Op::Lt(o) => (Cmp::Lt, o),
        Op::Le(o) => (Cmp::Le, o),
        Op::Gt(o) => (Cmp::Gt, o),
        Op::Ge(o) => (Cmp::Ge, o),
        _ => return None,
    };
    match o {
        Operand::Field(p, q) => Some((c, p, *q)),
        _ => None,
    }
}

/// How a field's values compare with another field's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Num,
    Text,
    Date,
    Time,
    DateTime,
    Bool,
    Auto,
}

pub fn field_kind(ty: &FieldType) -> Option<FieldKind> {
    Some(match ty {
        FieldType::Number(_) | FieldType::Integer => FieldKind::Num,
        FieldType::Text | FieldType::Ref => FieldKind::Text,
        FieldType::Date => FieldKind::Date,
        FieldType::Time => FieldKind::Time,
        FieldType::DateTime => FieldKind::DateTime,
        FieldType::Boolean => FieldKind::Bool,
        FieldType::Auto => FieldKind::Auto,
        FieldType::Binary => return None,
    })
}

fn kinds_meet(a: FieldKind, b: FieldKind) -> bool {
    a == b || (a == FieldKind::Auto && matches!(b, FieldKind::Num | FieldKind::Text)) || (b == FieldKind::Auto && matches!(a, FieldKind::Num | FieldKind::Text))
}

fn type_hint(ty: &FieldType) -> String {
    match ty {
        FieldType::Number(_) | FieldType::Integer => "a number such as 12 or -3.5".into(),
        FieldType::Date => "an ISO date such as \"2026-11-23\"".into(),
        FieldType::Time => "an ISO time such as \"07:05:00\"".into(),
        FieldType::DateTime => "an ISO UTC datetime such as \"2026-11-23T15:05:00Z\"".into(),
        FieldType::Boolean => "1, 0, TRUE or FALSE".into(),
        _ => "a value of that type".into(),
    }
}

/// `%` any run, `_` one character, `\` escapes the next character.
pub fn like_tokens(p: &str) -> Vec<LikeTok> {
    let mut out = Vec::new();
    let mut it = p.chars();
    while let Some(c) = it.next() {
        match c {
            '%' => {
                if out.last() != Some(&LikeTok::Any) {
                    out.push(LikeTok::Any)
                }
            }
            '_' => out.push(LikeTok::One),
            '\\' => out.push(LikeTok::Ch(it.next().unwrap_or('\\'))),
            c => out.push(LikeTok::Ch(c)),
        }
    }
    out
}

pub fn like_match(toks: &[LikeTok], s: &str) -> bool {
    let c: Vec<char> = s.chars().collect();
    let (mut ti, mut ci) = (0usize, 0usize);
    let (mut star, mut mark) = (None::<usize>, 0usize);
    while ci < c.len() {
        match toks.get(ti) {
            Some(LikeTok::Any) => {
                star = Some(ti);
                mark = ci;
                ti += 1;
            }
            Some(LikeTok::One) => {
                ti += 1;
                ci += 1;
            }
            Some(LikeTok::Ch(x)) if *x == c[ci] => {
                ti += 1;
                ci += 1;
            }
            _ => match star {
                Some(s) => {
                    ti = s + 1;
                    mark += 1;
                    ci = mark;
                }
                None => return false,
            },
        }
    }
    while let Some(LikeTok::Any) = toks.get(ti) {
        ti += 1;
    }
    ti == toks.len()
}

/// True when the value is valid for the type (used by tests of IS INVALID).
pub fn is_invalid(ty: &FieldType, s: &str) -> bool {
    ty.validity(s) == Validity::Invalid
}
