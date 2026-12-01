// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Importing an SD dictionary into the catalog (query design section 9, as changed by the catalog
//! rework and the owner's decision of 24 Nov 2026): `tfmd conv DATA --dict DICT ...`. The
//! dictionary's items become the catalog definition of the imported data file, and the data is
//! converted to match (scaled integers to decimals, day numbers to dates stored as `YYYYMMDD`,
//! seconds to times stored as `HHMMSSCC`). Import never rejects data and never guesses: every imported field is described and not
//! enforced (unchecked), a value that does not convert is kept as it was and counted, and
//! everything uncertain is a line of the report.
//!
//! What an item becomes (field 1 is its type; 2 the position or expression; 3 the conversion;
//! 4 the heading; 5 the format; 6 S or M; 7 the association):
//! - `D` -> ONE stored field per position. When several D items name one position, the one whose
//!   typed conversion converts every value of the data is the field, else the first by id. Each
//!   other item is a COMPUTED view of the field (expression: the field's name, `needs review`),
//!   unless it is identical to the field in conversion and heading: then it is only listed.
//! - `D` 0 other than `@ID` -> the name of the id.
//! - `I` -> a computed field marked `needs review`, compiled by the BASIC compiler; an error is
//!   reported and the field is kept uncompiled, not dropped.
//! - `L`, and `TRANS(...)` inside an `I` -> a suggestion of a ref, never applied.
//! - `PH` -> listed in the report, not created.
//! - anything else (`X`, `A`, `S`, `C`, `E`) -> listed as not created.

use catalog::jx;
use catalog::model::{name_problem, positional, RESERVED};
use catalog::value::{parse_date, FieldType, Validity};
use std::collections::{BTreeMap, HashMap, HashSet};
use text::json::Json;

const FM: char = '\u{1d}';
const VM: char = '\u{1e}';
const SVM: char = '\u{1f}';

/// SD's day 0 is 31 December 1967.
fn day_zero() -> i64 {
    catalog::value::days_from_civil(1967, 12, 31)
}

#[derive(Debug, Clone)]
struct Item {
    id: String,
    kind: String,
    f: Vec<String>,
}

impl Item {
    fn field(&self, n: usize) -> &str {
        self.f.get(n).map(|s| s.trim()).unwrap_or("")
    }
}

/// What a conversion (field 3) says about the stored form.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Conv {
    None,
    /// Stored as integers scaled by 10^`div`; shown with `places` decimals. `flagged`: it has
    /// display options tfmd has no equivalent for.
    Scaled { div: u8, places: u8, flagged: bool },
    Date { flagged: bool },
    Time { flagged: bool },
    /// Text with a display pattern that has a direct equivalent.
    Pattern(&'static str),
    /// Anything else: kept as written, for a person to review.
    Legacy,
}

impl Conv {
    /// The converting kinds: they change the stored value.
    fn converts(&self) -> bool {
        matches!(self, Conv::Scaled { .. } | Conv::Date { .. } | Conv::Time { .. })
    }
}

fn parse_conv(c: &str) -> Conv {
    let u = c.trim().to_ascii_uppercase();
    if u.is_empty() {
        return Conv::None;
    }
    if let Some(rest) = u.strip_prefix("MD") {
        let digits: Vec<u8> = rest.bytes().take_while(|b| b.is_ascii_digit()).map(|b| b - b'0').collect();
        let (n, m) = match digits.as_slice() {
            [] => (0, 0),
            [n] => (*n, *n),
            [n, m, ..] => (*n, *m),
        };
        let options = &rest[digits.len().min(2)..];
        let extra_digits = digits.len() > 2;
        let flagged = !options.is_empty() || extra_digits || (m != 0 && n != m);
        return Conv::Scaled { div: m, places: n, flagged };
    }
    if let Some(rest) = u.strip_prefix("MT") {
        return Conv::Time { flagged: !(rest.is_empty() || rest == "S") };
    }
    if let Some(rest) = u.strip_prefix('D') {
        // D, D2, D4, D/, D2/, D4-: a whole date. DY, DM, DW...: parts of a date, not a date.
        let r: Vec<char> = rest.chars().collect();
        let (digit, sep) = match r.as_slice() {
            [] => (false, false),
            [d] if d.is_ascii_digit() => (true, false),
            [s] if !s.is_alphanumeric() => (false, true),
            [d, s] if d.is_ascii_digit() && !s.is_alphanumeric() => (true, true),
            _ => return Conv::Legacy,
        };
        return Conv::Date { flagged: digit || sep };
    }
    match u.as_str() {
        "MCU" => Conv::Pattern("upper"),
        "MCL" => Conv::Pattern("lower"),
        "MCT" => Conv::Pattern("title"),
        _ => Conv::Legacy,
    }
}

/// True when the query language does not read `n` as one column name (a word it removed or
/// keeps: SHOW, ...), so a field of that name could not be used in a sentence.
fn query_word(n: &str) -> bool {
    match query::parse::parse(&format!("LIST F {}", n)) {
        Ok(q) => !(q.columns.len() == 1 && q.select.is_none() && matches!(&q.columns[0].expr, query::ast::Expr::Path(p) if p.steps.len() == 1 && p.steps[0].name == n)),
        Err(_) => true,
    }
}

fn clean_name(raw: &str, taken: &mut HashSet<String>, renames: &mut Vec<String>) -> String {
    // the dot means only "a member of": a dotted dictionary name becomes its `_` form (ORDER.PRICE -> order_price is
    // written ORDER_PRICE; the case of the dictionary's name is kept), and the report lists each rename
    let mut n: String = raw.chars().map(|c| if c.is_alphanumeric() || c == '_' { c } else { '_' }).collect();
    if n.is_empty() {
        n = "F_".into();
    }
    if !n.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') {
        n = format!("F_{}", n);
    }
    n.truncate(128);
    while name_problem(&n).is_some() || taken.contains(&n.to_ascii_lowercase()) || query_word(&n) {
        n.push('_');
        if n.len() > 128 {
            n = n[..120].to_string();
        }
    }
    if n != raw {
        let why = if RESERVED.contains(&raw.to_ascii_uppercase().as_str()) || query_word(raw) && name_problem(raw).is_none() {
            "a query keyword cannot be a name"
        } else if positional(raw).is_some() {
            "a name that looks like a position (F1, F3.2) cannot be a name"
        } else if raw.contains('.') {
            "the dot means only \"a member of\", so names hold none (letters, digits and '_')"
        } else {
            "the name is not a valid name here (letters, digits and '_')"
        };
        renames.push(format!("{} was renamed {}: {}", raw, n, why));
    }
    taken.insert(n.to_ascii_lowercase());
    n
}

fn width_of(format: &str) -> Option<u32> {
    let digits: String = format.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok().filter(|w| *w > 0 && *w <= 1000)
}

fn heading_of(h: &str) -> Option<String> {
    let h = h.trim();
    if h.is_empty() || h == "\\" {
        None
    } else {
        Some(h.to_string())
    }
}

/// One field created (a stored field at a position).
#[derive(Debug, Clone)]
pub struct FieldLine {
    pub name: String,
    pub pos: u32,
    pub ty: String,
    pub shape: String,
    pub group: Option<String>,
    /// The SD dictionary item it came from.
    pub item: String,
    /// Why this type.
    pub why: String,
    pub pattern: Option<String>,
    pub heading: Option<String>,
    /// Values converted to the field's stored form.
    pub converted: u64,
    /// Values the conversion could not convert, kept as they were.
    pub kept: u64,
    /// Values that `catalog check` would report as invalid for the field's type.
    pub invalid: u64,
    pub examples: Vec<String>,
}

/// One computed field created.
#[derive(Debug, Clone)]
pub struct ComputedLine {
    pub name: String,
    pub ty: String,
    pub item: String,
    pub expr: String,
    /// `Some(field)`: a computed view of that stored field (a second D item on its position).
    pub view_of: Option<String>,
    pub why: String,
}

/// An item of the dictionary that was not created.
#[derive(Debug, Clone)]
pub struct NotCreated {
    pub item: String,
    pub kind: String,
    pub why: String,
}

/// A ref the report suggests; nothing is applied.
#[derive(Debug, Clone)]
pub struct Suggestion {
    pub from: String,
    pub file: String,
    pub field: String,
    pub text: String,
    pub command: String,
}

/// One change of the catalog and what it is about (for a refusal's message).
#[derive(Debug, Clone)]
pub struct PlanOp {
    pub op: Json,
    pub subject: String,
}

/// The result of reading the dictionary: catalog changes to apply, the converted records, and
/// the report's parts.
pub struct Plan {
    pub ops: Vec<PlanOp>,
    pub records: Vec<(Vec<u8>, Vec<u8>)>,
    pub fields: Vec<FieldLine>,
    pub computed: Vec<ComputedLine>,
    pub groups: Vec<(String, Vec<String>)>,
    pub not_created: Vec<NotCreated>,
    pub suggestions: Vec<Suggestion>,
    /// Things for a person to look at (renames, disagreements, legacy conversions, values).
    pub review: Vec<String>,
    /// Facts that need no action.
    pub notes: Vec<String>,
    pub summary: String,
}

impl Plan {
    /// Total values the conversion left as they were.
    pub fn kept_total(&self) -> u64 {
        self.fields.iter().map(|f| f.kept).sum()
    }
    /// Total values `catalog check` would report as not fitting their field's type.
    pub fn invalid_total(&self) -> u64 {
        self.fields.iter().map(|f| f.invalid).sum()
    }
}

/// `1250` with divisor 10^2 and scale 2 is `12.50`: digits only (and a sign), never rounded.
fn scaled_text(v: &str, div: u8, scale: u8) -> Option<String> {
    let t = v.trim();
    let (neg, digits) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut d = digits.trim_start_matches('0').to_string();
    while d.len() < div as usize + 1 {
        d.insert(0, '0');
    }
    let at = d.len() - div as usize;
    let int = d[..at].to_string();
    let mut frac = d[at..].to_string();
    while frac.len() < scale as usize {
        frac.push('0');
    }
    let s = if frac.is_empty() { int } else { format!("{}.{}", int, frac) };
    let zero = s.bytes().all(|b| b == b'0' || b == b'.');
    Some(if neg && !zero { format!("-{}", s) } else { s })
}

fn convert_value(c: &Conv, v: &str) -> Option<String> {
    match c {
        Conv::Scaled { div, places, .. } => scaled_text(v, *div, (*div).max(*places)),
        Conv::Date { .. } => {
            let t = v.trim();
            let n: i64 = t.parse().ok()?;
            if t.starts_with('+') || n.abs() > 3_000_000 {
                return None;
            }
            let s = catalog::value::format_date(day_zero() + n);
            parse_date(&s).map(|_| s)
        }
        Conv::Time { .. } => {
            let t = v.trim();
            let n: i64 = t.parse().ok().filter(|n| (0..86400).contains(n))?;
            if t.starts_with('+') {
                return None;
            }
            // the stored form of a time is HHMMSSCC
            Some(format!("{:02}{:02}{:02}00", n / 3600, (n % 3600) / 60, n % 60))
        }
        _ => None,
    }
}

/// The type a conversion gives: (type, display pattern, why).
fn type_of(conv: &Conv, raw: &str) -> (String, Option<String>, String) {
    let legacy = || Some(format!("legacy conversion: {}", raw.trim()));
    match conv {
        Conv::None => ("text".into(), None, String::new()),
        Conv::Scaled { div, places, flagged } => {
            let scale = (*div).max(*places);
            let ty = if scale == 0 { "integer".to_string() } else { format!("number({})", scale) };
            let why = if scale == 0 {
                format!("{}: whole numbers", raw.trim())
            } else {
                format!("{}: stored integers become decimals with {} place(s)", raw.trim(), scale)
            };
            (ty, flagged.then(legacy).flatten(), why)
        }
        Conv::Date { flagged } => ("date".into(), flagged.then(legacy).flatten(), format!("{}: day numbers become dates (stored as YYYYMMDD)", raw.trim())),
        Conv::Time { flagged } => ("time".into(), flagged.then(legacy).flatten(), format!("{}: seconds become times (stored as HHMMSSCC)", raw.trim())),
        Conv::Pattern(p) => ("text".into(), Some(p.to_string()), format!("{}: shown {} case (display pattern {})", raw.trim(), p, p)),
        Conv::Legacy => ("text".into(), legacy(), format!("{}: no direct equivalent, kept as text flagged `legacy conversion`", raw.trim())),
    }
}

/// Every non-empty value (leaf) of a field's text.
fn leaves(field: &str) -> impl Iterator<Item = &str> {
    field.split(VM).flat_map(|v| v.split(SVM)).filter(|s| !s.is_empty())
}

/// For data with no conversion: `integer` or `number` when every value is written in the
/// canonical form of that type, else None.
fn numeric_kind(vals: &[&str]) -> Option<&'static str> {
    if vals.is_empty() {
        return None;
    }
    let canon = |s: &str| catalog::value::Num::parse(s).is_some_and(|n| n.canonical() == s);
    if !vals.iter().all(|v| canon(v)) {
        return None;
    }
    Some(if vals.iter().all(|v| !v.contains('.')) { "integer" } else { "number" })
}

/// A TRANS(file, id-expression, field, code) in an expression: the file and the id expression.
fn trans_calls(expr: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let up = expr.to_ascii_uppercase();
    let mut from = 0;
    while let Some(p) = ["TRANS(", "RTRANS(", "XLATE("].iter().filter_map(|k| up[from..].find(k).map(|i| (i + from, k.len()))).min() {
        let (start, klen) = p;
        let body_start = start + klen;
        let mut depth = 1;
        let mut args: Vec<String> = Vec::new();
        let mut cur = String::new();
        let mut quote: Option<char> = None;
        let mut end = expr.len();
        for (i, ch) in expr[body_start..].char_indices() {
            if let Some(q) = quote {
                cur.push(ch);
                if ch == q {
                    quote = None;
                }
                continue;
            }
            match ch {
                '"' | '\'' => {
                    quote = Some(ch);
                    cur.push(ch);
                }
                '(' => {
                    depth += 1;
                    cur.push(ch);
                }
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = body_start + i;
                        break;
                    }
                    cur.push(ch);
                }
                ',' if depth == 1 => args.push(std::mem::take(&mut cur)),
                _ => cur.push(ch),
            }
        }
        args.push(cur);
        if args.len() >= 2 {
            let file = args[0].trim().trim_start_matches("DICT ").trim().to_string();
            out.push((file, args[1].trim().to_string()));
        }
        from = end.max(body_start);
        if from >= expr.len() {
            break;
        }
        let _ = start;
    }
    out
}

fn same_conv(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// Reads the dictionary `dict` of the data file `file` (`data`'s records) into a plan.
pub fn plan(file: &str, data: &crate::import::Imported, dict: &crate::import::Imported, dict_label: &str) -> Plan {
    let mut review: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut not_created: Vec<NotCreated> = Vec::new();
    let mut items: Vec<Item> = Vec::new();
    for (id, bytes) in &dict.records {
        let text = String::from_utf8_lossy(bytes).into_owned();
        let f: Vec<String> = text.split(FM).map(|s| s.to_string()).collect();
        let kind = f.first().map(|s| s.trim().to_ascii_uppercase()).unwrap_or_default();
        items.push(Item { id: String::from_utf8_lossy(id).into_owned(), kind, f });
    }
    items.sort_by(|a, b| a.id.cmp(&b.id));
    let record_fields: Vec<(String, Vec<&str>)> = data
        .records
        .iter()
        .map(|(id, d)| (String::from_utf8_lossy(id).into_owned(), std::str::from_utf8(d).unwrap_or("").split(FM).collect::<Vec<&str>>()))
        .collect();
    let values_at = |pos: u32| -> Vec<&str> { record_fields.iter().filter_map(|(_, fs)| fs.get(pos as usize - 1)).flat_map(|t| leaves(t)).collect() };
    let mut taken: HashSet<String> = HashSet::new();
    let mut renames: Vec<String> = Vec::new();
    // Positions.
    let mut by_pos: BTreeMap<u32, Vec<&Item>> = BTreeMap::new();
    let mut id_names: Vec<&Item> = Vec::new();
    for it in items.iter().filter(|i| i.kind.starts_with('D')) {
        match it.field(1).parse::<i64>() {
            Ok(0) => {
                if it.id.eq_ignore_ascii_case("@id") {
                    notes.push(format!("{} (position 0) is the id column's heading ({:?}): the id is headed ID", it.id, it.field(3)));
                } else {
                    id_names.push(it);
                }
            }
            Ok(p) if (1..=9999).contains(&p) => by_pos.entry(p as u32).or_default().push(it),
            _ => not_created.push(NotCreated { item: it.id.clone(), kind: "D".into(), why: format!("its field location {:?} is not a field number", it.field(1)) }),
        }
    }
    // The stored field of each position: the item whose typed conversion fits every value.
    let mut chosen: BTreeMap<u32, &Item> = BTreeMap::new();
    let mut views: BTreeMap<u32, Vec<&Item>> = BTreeMap::new();
    for (pos, its) in &by_pos {
        let vals = values_at(*pos);
        let fits = |it: &Item| {
            let c = parse_conv(it.field(2));
            c.converts() && !vals.is_empty() && vals.iter().all(|v| convert_value(&c, v).is_some())
        };
        let winner = its.iter().position(|it| fits(it)).unwrap_or(0);
        let main = its[winner];
        if its.len() > 1 {
            let because = if fits(main) {
                format!("its conversion {:?} converts all {} value(s) of the data", main.field(2), vals.len())
            } else {
                "no conversion on this position fits every value of the data, so the first by id".to_string()
            };
            notes.push(format!("{} items describe position {} ({}): {} is the field because {}", its.len(), pos, its.iter().map(|i| i.id.as_str()).collect::<Vec<_>>().join(", "), main.id, because));
        }
        chosen.insert(*pos, main);
        for (i, it) in its.iter().enumerate() {
            if i != winner {
                views.entry(*pos).or_default().push(*it);
            }
        }
    }
    // A dotted name becomes its `_` form.  When that form is already another item's name the import REFUSES the dotted
    // item (it is listed in "not created") rather than pick a different name: the person decides.
    {
        let mut owner: HashMap<String, String> = HashMap::new();
        for it in chosen.values().filter(|it| !it.id.contains('.')) {
            owner.insert(it.id.to_ascii_lowercase(), it.id.clone());
        }
        let mut refused: Vec<u32> = Vec::new();
        for (pos, it) in &chosen {
            if it.id.contains('.') {
                let simple = it.id.replace('.', "_").to_ascii_lowercase();
                if let Some(other) = owner.get(&simple) {
                    not_created.push(NotCreated {
                        item: it.id.clone(),
                        kind: "D".into(),
                        why: format!("the dot means only \"a member of\", so {} would be {}, which is already the name of {}: refused; rename one of them in the dictionary", it.id, simple.to_ascii_uppercase(), other),
                    });
                    refused.push(*pos);
                } else {
                    owner.insert(simple, it.id.clone());
                }
            }
        }
        for p in refused {
            chosen.remove(&p);
        }
    }
    // Names: the stored fields first, so a clash renames the view, not the field.
    let mut main_name: BTreeMap<u32, String> = BTreeMap::new();
    let mut name_to_pos: HashMap<String, u32> = HashMap::new();
    let mut new_name_of: HashMap<String, String> = HashMap::new();
    for (pos, it) in &chosen {
        let n = clean_name(&it.id, &mut taken, &mut renames);
        new_name_of.insert(it.id.to_ascii_lowercase(), n.clone());
        name_to_pos.insert(it.id.to_ascii_lowercase(), *pos);
        main_name.insert(*pos, n);
    }
    review.append(&mut renames);
    let mut ops: Vec<PlanOp> = Vec::new();
    let mut desc_op = vec![("op", jx::s("describe_file")), ("file", jx::s(file)), ("description", jx::s(&format!("Imported from the SD dictionary {}; every field is described, none is enforced.", dict_label)))];
    if let Some(first) = id_names.first() {
        let mut rn = Vec::new();
        let n = clean_name(&first.id, &mut taken, &mut rn);
        review.append(&mut rn);
        desc_op.push(("id_name", jx::s(&n)));
        notes.push(format!("{} is the name of the id", n));
        for extra in id_names.iter().skip(1) {
            not_created.push(NotCreated { item: extra.id.clone(), kind: "D".into(), why: format!("it also names the id (position 0): only {} was carried", n) });
        }
    }
    ops.push(PlanOp { op: jx::obj(vec![("op", jx::s("create_file")), ("file", jx::s(file))]), subject: file.to_string() });
    ops.push(PlanOp { op: jx::obj(desc_op), subject: file.to_string() });
    // Shapes from S / M, checked against the data.
    let mut conv_of: BTreeMap<u32, Conv> = BTreeMap::new();
    let mut shape_of: BTreeMap<u32, &'static str> = BTreeMap::new();
    for (pos, main) in &chosen {
        let conv = parse_conv(main.field(2));
        let declared_m = main.field(5).to_ascii_uppercase().starts_with('M');
        let (mut multi, mut subs) = (Vec::new(), 0usize);
        for (id, fs) in &record_fields {
            if let Some(t) = fs.get(*pos as usize - 1) {
                if t.contains(VM) {
                    multi.push(id.clone());
                }
                if t.contains(SVM) {
                    subs += 1;
                }
            }
        }
        let shape = if declared_m {
            if subs > 0 {
                "multi2"
            } else {
                "multi"
            }
        } else {
            "single"
        };
        let nm = &main_name[pos];
        if !declared_m && !multi.is_empty() {
            review.push(format!(
                "{} is single valued (S) in the dictionary but {} record(s) hold several values (e.g. {}): it stays single; change it with `tfmd catalog field` if the data is right",
                nm,
                multi.len(),
                multi.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        if !declared_m && subs > 0 {
            review.push(format!("{} is single valued (S) but {} record(s) hold subvalues", nm, subs));
        }
        if declared_m && subs > 0 {
            notes.push(format!("{} is multivalued (M) and {} record(s) hold subvalues: it is multi2", nm, subs));
        }
        conv_of.insert(*pos, conv);
        shape_of.insert(*pos, shape);
    }
    // Associations become groups (members must be multivalued).
    let mut groups_by: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    for (pos, main) in &chosen {
        let a = main.field(6);
        if a.is_empty() {
            continue;
        }
        if shape_of[pos] == "single" {
            review.push(format!("{} names the association {} but is single valued: it is not in the group", main_name[pos], a));
            continue;
        }
        groups_by.entry(a.to_string()).or_default().push(*pos);
    }
    let mut group_name: BTreeMap<u32, String> = BTreeMap::new();
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for (g, members) in &groups_by {
        if members.len() < 2 {
            notes.push(format!("the association {} has one multivalued member ({}): no group was made", g, main_name[&members[0]]));
            continue;
        }
        let mut gt = HashSet::new();
        let mut rn = Vec::new();
        let n = clean_name(g, &mut gt, &mut rn);
        review.append(&mut rn);
        for m in members {
            group_name.insert(*m, n.clone());
        }
        groups.push((n, members.iter().map(|m| main_name[m].clone()).collect()));
    }
    // A multi2 field belongs in a group (a subvalue list is a list inside a group row): one that is in
    // no association becomes the only member of a new group named FIELD.ROWS, so its values are the
    // rows and its subvalues a list inside each row. The data is unchanged. The import never leaves a
    // multi2 field outside a group.
    {
        let mut used: HashSet<String> = taken.clone();
        for (g, _) in &groups {
            used.insert(g.to_ascii_lowercase());
        }
        for (pos, shape) in &shape_of {
            if *shape != "multi2" || group_name.contains_key(pos) {
                continue;
            }
            let base: String = main_name[pos].chars().take(120).collect();
            let mut rn = Vec::new();
            let g = clean_name(&format!("{}_ROWS", base), &mut used, &mut rn);
            notes.push(format!("{} holds subvalues and is in no association: it is the only member of the new group {}, so its values are the rows and its subvalues a list inside each row", main_name[pos], g));
            group_name.insert(*pos, g.clone());
            groups.push((g, vec![main_name[pos].clone()]));
        }
    }
    // Stored fields.
    let mut fields: Vec<FieldLine> = Vec::new();
    for (pos, main) in &chosen {
        let name = &main_name[pos];
        let conv = &conv_of[pos];
        let raw = main.field(2);
        let (mut ty, pattern, mut why) = type_of(conv, raw);
        if matches!(conv, Conv::None) {
            let fmt = main.field(4).to_ascii_uppercase();
            if fmt.ends_with('R') {
                match numeric_kind(&values_at(*pos)) {
                    Some(k) => {
                        ty = k.to_string();
                        why = format!("no conversion; the format {} is right-justified and every value is written as {}", main.field(4), if k == "integer" { "a whole number" } else { "a number" });
                    }
                    None => why = format!("no conversion; the format {} is right-justified but the values are not all plain numbers: text", main.field(4)),
                }
            } else {
                why = "no conversion and not right-justified: text".into();
            }
        }
        if pattern.as_deref().is_some_and(|p| p.starts_with("legacy conversion")) {
            review.push(format!("{}: the conversion {:?} has no direct equivalent: kept as a `legacy conversion` display pattern", name, raw));
        }
        let heading = heading_of(main.field(3));
        let mut f: Vec<(&str, Json)> = vec![
            ("op", jx::s("define_field")),
            ("file", jx::s(file)),
            ("name", jx::s(name)),
            ("pos", jx::n(*pos as u64)),
            ("type", jx::s(&ty)),
            ("shape", jx::s(shape_of[pos])),
            ("description", jx::s(&format!("imported from SD dictionary item {}", main.id))),
        ];
        if let Some(g) = group_name.get(pos) {
            f.push(("group", jx::s(g)));
        }
        if let Some(h) = &heading {
            f.push(("heading", jx::s(h)));
        }
        if let Some(w) = width_of(main.field(4)) {
            f.push(("width", jx::n(w as u64)));
        }
        if let Some(p) = &pattern {
            f.push(("pattern", jx::s(p)));
        }
        ops.push(PlanOp { op: jx::obj(f), subject: name.clone() });
        fields.push(FieldLine { name: name.clone(), pos: *pos, ty, shape: shape_of[pos].into(), group: group_name.get(pos).cloned(), item: main.id.clone(), why, pattern, heading, converted: 0, kept: 0, invalid: 0, examples: Vec::new() });
    }
    // Computed fields: the other items on a position (views of the field), then the I-types.
    let mut computed: Vec<ComputedLine> = Vec::new();
    let mut computed_ops: Vec<PlanOp> = Vec::new();
    for (pos, vs) in &views {
        let main = chosen[pos];
        let base = fields.iter().find(|f| f.pos == *pos).expect("field").clone();
        for v in vs {
            let identical = same_conv(v.field(2), main.field(2)) && heading_of(v.field(3)) == heading_of(main.field(3));
            if identical {
                not_created.push(NotCreated { item: v.id.clone(), kind: "D".into(), why: format!("a duplicate of {} (position {}): the same conversion and heading", base.name, pos) });
                continue;
            }
            let own = parse_conv(v.field(2));
            let (mut ty, mut pattern, mut why) = type_of(&own, v.field(2));
            if matches!(own, Conv::None) {
                ty = base.ty.clone();
                why = "no conversion of its own: the field's type".into();
            } else if ty != base.ty && !matches!(own, Conv::Pattern(_) | Conv::Legacy) {
                review.push(format!("{} (a view of {}) has the conversion {:?}, which is a {} but the field holds {}: the view has the field's type and the conversion as a `legacy conversion` pattern", v.id, base.name, v.field(2), ty, base.ty));
                pattern = Some(format!("legacy conversion: {}", v.field(2).trim()));
                ty = base.ty.clone();
                why = format!("{}: its own conversion does not fit the field's stored form", v.field(2).trim());
            } else if matches!(own, Conv::Pattern(_) | Conv::Legacy) && base.ty != "text" {
                pattern = Some(format!("legacy conversion: {}", v.field(2).trim()));
                ty = base.ty.clone();
                why = format!("{}: a text conversion over a {} field: kept as a `legacy conversion` pattern", v.field(2).trim(), base.ty);
            }
            let name = clean_name(&v.id, &mut taken, &mut review);
            let mut f: Vec<(&str, Json)> = vec![
                ("op", jx::s("define_field")),
                ("file", jx::s(file)),
                ("name", jx::s(&name)),
                ("type", jx::s(&ty)),
                ("shape", jx::s(if base.shape == "single" { "single" } else { "multi" })),
                ("description", jx::s(&format!("imported from SD dictionary item {}: another view of {} (position {}); needs review", v.id, base.name, pos))),
                ("computed", jx::obj(vec![("expr", jx::s(&base.name)), ("mode", jx::s("virtual")), ("needs_review", jx::b(true)), ("keep_error", jx::b(true)), ("source", jx::s(&base.name))])),
            ];
            let h = heading_of(v.field(3));
            if let Some(h) = &h {
                f.push(("heading", jx::s(h)));
            }
            if let Some(w) = width_of(v.field(4)) {
                f.push(("width", jx::n(w as u64)));
            }
            if let Some(p) = &pattern {
                f.push(("pattern", jx::s(p)));
            }
            computed_ops.push(PlanOp { op: jx::obj(f), subject: name.clone() });
            computed.push(ComputedLine { name, ty, item: v.id.clone(), expr: base.name.clone(), view_of: Some(base.name.clone()), why: format!("kept as a computed view of {}: {}", base.name, why) });
        }
    }
    let mut suggestions: Vec<Suggestion> = Vec::new();
    for it in items.iter().filter(|i| i.kind.starts_with('I')) {
        let name = clean_name(&it.id, &mut taken, &mut review);
        let expr: String = it.field(1).replace([VM, SVM, '\u{1a}'], " ");
        let conv = parse_conv(it.field(2));
        let (ty, pattern, why) = type_of(&conv, it.field(2));
        let mut f: Vec<(&str, Json)> = vec![
            ("op", jx::s("define_field")),
            ("file", jx::s(file)),
            ("name", jx::s(&name)),
            ("type", jx::s(&ty)),
            ("shape", jx::s(if it.field(5).to_ascii_uppercase().starts_with('M') { "multi" } else { "single" })),
            ("description", jx::s(&format!("imported from SD I-type {}: written for SD's stored forms (day numbers, scaled integers); needs review", it.id))),
            ("computed", jx::obj(vec![("expr", jx::s(&expr)), ("mode", jx::s("virtual")), ("needs_review", jx::b(true)), ("keep_error", jx::b(true)), ("source", jx::s(&expr))])),
        ];
        if let Some(h) = heading_of(it.field(3)) {
            f.push(("heading", jx::s(&h)));
        }
        if let Some(w) = width_of(it.field(4)) {
            f.push(("width", jx::n(w as u64)));
        }
        if let Some(p) = &pattern {
            f.push(("pattern", jx::s(p)));
        }
        computed_ops.push(PlanOp { op: jx::obj(f), subject: name.clone() });
        computed.push(ComputedLine { name: name.clone(), ty, item: it.id.clone(), expr: expr.clone(), view_of: None, why: if why.is_empty() { "I-type: no conversion".into() } else { format!("I-type; {}", why) } });
        for (target, idexpr) in trans_calls(&expr) {
            suggest_ref(&mut suggestions, &mut review, &format!("I-type {}", it.id), &target, &idexpr, &name_to_pos, &new_name_of, &main_name, file);
        }
    }
    ops.extend(computed_ops);
    // L items: links to another file.
    for it in items.iter().filter(|i| i.kind.starts_with('L')) {
        let target = it.field(2);
        if target.is_empty() {
            not_created.push(NotCreated { item: it.id.clone(), kind: "L".into(), why: "it names no file".into() });
            continue;
        }
        suggest_ref(&mut suggestions, &mut review, &format!("L item {}", it.id), target, it.field(1), &name_to_pos, &new_name_of, &main_name, file);
    }
    // Phrases and the rest are listed, not created.
    for it in &items {
        if it.kind.starts_with("PH") {
            let text: String = it.f[1..].join(" ").replace([VM, SVM], " ");
            not_created.push(NotCreated { item: it.id.clone(), kind: "PH".into(), why: format!("a phrase (a sentence fragment, not a saved query) is listed, not created; its text: {}", text.trim()) });
        } else if !(it.kind.starts_with('D') || it.kind.starts_with('I') || it.kind.starts_with('L')) {
            let k = if it.kind.is_empty() { "?".to_string() } else { it.kind.clone() };
            not_created.push(NotCreated { item: it.id.clone(), kind: k, why: "X holds free data; A, S and C are not used by tfmd; nothing is created for it".into() });
        }
    }
    // The data, converted.
    let mut records: Vec<(Vec<u8>, Vec<u8>)> = Vec::with_capacity(data.records.len());
    for (id, d) in &data.records {
        let text = String::from_utf8_lossy(d);
        let mut fs: Vec<String> = text.split(FM).map(|s| s.to_string()).collect();
        let mut changed = false;
        for fl in fields.iter_mut() {
            let conv = &conv_of[&fl.pos];
            let ft = FieldType::parse(&fl.ty).unwrap_or(FieldType::Text);
            if !conv.converts() && ft == FieldType::Text {
                continue;
            }
            let Some(field) = fs.get_mut(fl.pos as usize - 1) else { continue };
            if field.is_empty() {
                continue;
            }
            let mut tally = |s: &str| -> String {
                if s.is_empty() {
                    return String::new();
                }
                let out = if conv.converts() {
                    match convert_value(conv, s) {
                        Some(c) => {
                            fl.converted += 1;
                            c
                        }
                        None => {
                            fl.kept += 1;
                            s.to_string()
                        }
                    }
                } else {
                    s.to_string()
                };
                if ft.validity(&out) == Validity::Invalid {
                    fl.invalid += 1;
                    if fl.examples.len() < 3 {
                        fl.examples.push(format!("{}: {:?}", String::from_utf8_lossy(id), s));
                    }
                }
                out
            };
            let converted: Vec<String> = field.split(VM).map(|v| v.split(SVM).map(&mut tally).collect::<Vec<_>>().join(&SVM.to_string())).collect();
            let joined = converted.join(&VM.to_string());
            if joined != *field {
                *field = joined;
                changed = true;
            }
        }
        records.push((id.clone(), if changed { fs.join(&FM.to_string()).into_bytes() } else { d.clone() }));
    }
    for fl in &fields {
        if fl.kept > 0 {
            review.push(format!("{}: {} value(s) did not convert and were left as they were (e.g. {}): they are invalid until fixed", fl.name, fl.kept, fl.examples.join("; ")));
        } else if fl.invalid > 0 {
            review.push(format!("{}: {} value(s) do not fit {} (e.g. {})", fl.name, fl.invalid, fl.ty, fl.examples.join("; ")));
        }
    }
    let view_count = computed.iter().filter(|c| c.view_of.is_some()).count();
    let summary = format!(
        "{} field(s), {} group(s), {} computed field(s) needing review ({} of them views of a field), {} item(s) not created, {} ref suggestion(s)",
        fields.len(),
        groups.len(),
        computed.len(),
        view_count,
        not_created.len(),
        suggestions.len()
    );
    Plan { ops, records, fields, computed, groups, not_created, suggestions, review, notes, summary }
}

#[allow(clippy::too_many_arguments)]
fn suggest_ref(out: &mut Vec<Suggestion>, review: &mut Vec<String>, what: &str, target: &str, idexpr: &str, name_to_pos: &HashMap<String, u32>, new_name_of: &HashMap<String, String>, main_name: &BTreeMap<u32, String>, file: &str) {
    let t = idexpr.trim();
    let up = t.to_ascii_uppercase();
    let resolved: Option<(String, u32)> = if let Some(rest) = up.strip_prefix("@RECORD<").and_then(|r| r.strip_suffix('>')) {
        rest.trim().parse::<u32>().ok().filter(|n| *n > 0).map(|n| (main_name.get(&n).cloned().unwrap_or_else(|| format!("F{}", n)), n))
    } else {
        name_to_pos.get(&t.to_ascii_lowercase()).map(|p| (new_name_of.get(&t.to_ascii_lowercase()).cloned().unwrap_or_default(), *p))
    };
    let target = target.trim_matches(|c| c == '"' || c == '\'');
    match resolved {
        Some((field, pos)) if !target.is_empty() => {
            let positional_name = positional(&field).is_some();
            // names hold no dot: the reverse name is the `_` form (ORDERS_CUSTOMER), the one `catalog ref` would propose
            let reverse = catalog::Catalog::propose_reverse(file, if positional_name { "FIELD" } else { field.as_str() });
            out.push(Suggestion {
                from: what.to_string(),
                file: target.to_string(),
                field: field.clone(),
                text: format!("{} reads file {} by the value of {} (position {}): it may be a ref", what, target, field, pos),
                // The position already holds a text field: the ref replaces it (the `drop_field`
                // change first), so this is a suggestion to read, not a command to paste.
                command: format!("tfmd catalog ref DB {} {} {} --reverse {} --pos {}", file, if positional_name { "NAME" } else { field.as_str() }, target, reverse, pos),
            });
        }
        _ => review.push(format!("{} reads file {} by {:?}, which is not a field name or @RECORD<n>: no ref was suggested", what, target, t)),
    }
}
