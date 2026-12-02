// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The sentence grammar (query design section 4, and the interface step's section 12: the words `WHERE`, `BY x [EXPLODE] [DESC]`,
//! `BREAK ON`, `NO DETAIL`, `NO ID`, `LIMIT`; a ref or a group's column followed with the dot; lists in brackets; `any(... for x in rel)`
//! for a condition over a related record) parsed into the query tree.  Nothing is silently reinterpreted: mixed AND / OR, SD wildcards
//! in `=`, unknown words, ambiguous dates and retired words are errors that carry a position and, where there is one, the replacement.
//!
//! A second mode, `parse_legacy`, reads the sentences written before the interface step (WITH, `->`, SORT, BY.DSND, ...), and records
//! where each old form stands as an edit: the converter (`convert`) applies those edits and nothing else.

use crate::ast::*;
use crate::error::{nearest, QResult, QueryError};

#[derive(Debug, Clone, PartialEq)]
enum T {
    Word(String),
    Str(String),
    Num(String),
    Op(&'static str),
    LParen,
    RParen,
    LBrack,
    RBrack,
    Comma,
    Arrow,
    Param(String),
    Plus,
    Minus,
}

#[derive(Debug, Clone)]
struct Tok {
    t: T,
    at: usize,
    len: usize,
}

/// How deeply a sentence may nest (brackets, NOT, any / every / no): the limits registry's "Query nesting".
pub const MAX_DEPTH: usize = limits::QUERY_DEPTH;

/// The refusal at the level that passes the limit: `query.too_deep`.
pub fn too_deep(at: usize, len: usize) -> QueryError {
    QueryError::new("query.too_deep", format!("the query is nested too deep: at most {} levels of brackets, NOT and any(...) are allowed, and this passes it", MAX_DEPTH)).at(at, len)
}

fn syntax(m: impl Into<String>, at: usize, len: usize) -> QueryError {
    QueryError::new("query.syntax", m.into()).at(at, len)
}

fn lex(src: &str) -> QResult<Vec<Tok>> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let at = i;
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if c == b'"' || c == b'\'' {
            let q = c;
            i += 1;
            let mut s: Vec<u8> = Vec::new();
            loop {
                if i >= b.len() {
                    return Err(syntax("this string is not closed", at, b.len() - at).suggest(format!("close it with {}", q as char)));
                }
                if b[i] == q {
                    if b.get(i + 1) == Some(&q) {
                        s.push(q);
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                s.push(b[i]);
                i += 1;
            }
            out.push(Tok { t: T::Str(String::from_utf8_lossy(&s).into_owned()), at, len: i - at });
            continue;
        }
        match c {
            b'(' => {
                out.push(Tok { t: T::LParen, at, len: 1 });
                i += 1;
            }
            b')' => {
                out.push(Tok { t: T::RParen, at, len: 1 });
                i += 1;
            }
            b'[' => {
                out.push(Tok { t: T::LBrack, at, len: 1 });
                i += 1;
            }
            b']' => {
                out.push(Tok { t: T::RBrack, at, len: 1 });
                i += 1;
            }
            b',' => {
                out.push(Tok { t: T::Comma, at, len: 1 });
                i += 1;
            }
            b'+' => {
                out.push(Tok { t: T::Plus, at, len: 1 });
                i += 1;
            }
            b'-' if b.get(i + 1) == Some(&b'>') => {
                out.push(Tok { t: T::Arrow, at, len: 2 });
                i += 2;
            }
            b'-' => {
                out.push(Tok { t: T::Minus, at, len: 1 });
                i += 1;
            }
            b'=' => {
                if b.get(i + 1) == Some(&b'=') {
                    return Err(syntax("== is not an operator", at, 2).suggest("="));
                }
                out.push(Tok { t: T::Op("="), at, len: 1 });
                i += 1;
            }
            b'<' => {
                let (op, n) = match b.get(i + 1) {
                    Some(b'=') => ("<=", 2),
                    Some(b'>') => ("<>", 2),
                    _ => ("<", 1),
                };
                out.push(Tok { t: T::Op(op), at, len: n });
                i += n;
            }
            b'>' => {
                let (op, n) = if b.get(i + 1) == Some(&b'=') { (">=", 2) } else { (">", 1) };
                out.push(Tok { t: T::Op(op), at, len: n });
                i += n;
            }
            b'!' if b.get(i + 1) == Some(&b'=') => return Err(syntax("!= is not an operator", at, 2).suggest("<>")),
            b'#' => return Err(syntax("# is not an operator", at, 1).suggest("<>")),
            b'@' => return Err(syntax("@ is not used: the record id is ID", at, 1).suggest("ID")),
            b':' => {
                let s = i + 1;
                let mut j = s;
                while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                    j += 1;
                }
                if j == s {
                    return Err(syntax("a parameter is : followed by a name", at, 1));
                }
                out.push(Tok { t: T::Param(src[s..j].to_string()), at, len: j - at });
                i = j;
            }
            _ if c.is_ascii_digit() => {
                let mut j = i;
                while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'.' || b[j] == b':' || b[j] == b'/' || (b[j] == b'-' && b.get(j + 1) != Some(&b'>'))) {
                    j += 1;
                }
                let w = &src[i..j];
                // `TODAY-3MONTHS`: a number glued to a date unit is the number and the unit
                let digits = w.bytes().take_while(|x| x.is_ascii_digit()).count();
                if digits > 0 && digits < w.len() && unit_word(&w[digits..]).is_some() {
                    out.push(Tok { t: T::Num(w[..digits].to_string()), at, len: digits });
                    out.push(Tok { t: T::Word(w[digits..].to_string()), at: at + digits, len: w.len() - digits });
                    i = j;
                    continue;
                }
                let numeric = w.bytes().all(|x| x.is_ascii_digit() || x == b'.') && w.matches('.').count() <= 1 && !w.ends_with('.');
                out.push(Tok { t: if numeric { T::Num(w.to_string()) } else { T::Word(w.to_string()) }, at, len: j - i });
                i = j;
            }
            _ if c.is_ascii_alphabetic() || c == b'_' || c == b'@' || c >= 0x80 => {
                let mut j = i;
                while j < b.len() {
                    let x = b[j];
                    if x.is_ascii_alphanumeric() || x == b'.' || x == b'_' || x == b'@' || x == b'$' || x >= 0x80 {
                        j += 1;
                    } else if x == b'-' && hyphen_keyword(src, i, j) {
                        j += 1;
                    } else {
                        break;
                    }
                }
                out.push(Tok { t: T::Word(src[i..j].to_string()), at, len: j - i });
                i = j;
            }
            _ => {
                let ch = src[i..].chars().next().unwrap_or(' ');
                return Err(syntax(format!("unexpected character {:?}", ch), at, ch.len_utf8()));
            }
        }
    }
    Ok(out)
}

/// A `-` is never part of a word (`TODAY-30` is TODAY, minus, 30), with three exceptions that are read only to be refused
/// (or converted): the retired keywords `BREAK-ON`, `DET-SUPP` and `ID-SUPP`.  `hy` is the position of the `-`, `start` the
/// start of the word before it.
fn hyphen_keyword(src: &str, start: usize, hy: usize) -> bool {
    let tail_is = |t: &str| {
        src.get(hy + 1..hy + 1 + t.len()).is_some_and(|s| s.eq_ignore_ascii_case(t))
            && !src.as_bytes().get(hy + 1 + t.len()).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-' | b'@' | b'$') || *c >= 0x80)
    };
    match src[start..hy].to_ascii_uppercase().as_str() {
        "BREAK" => tail_is("ON"),
        "DET" | "ID" => tail_is("SUPP"),
        _ => false,
    }
}

/// A date unit after `TODAY - n`, `LAST n` and the like: DAY, WEEK, MONTH, QUARTER, YEAR, singular
/// or plural; the flag says the plural was written.
fn unit_word(w: &str) -> Option<(Unit, bool)> {
    let lw = w.to_ascii_lowercase();
    let (stem, plural) = match lw.strip_suffix('s') {
        Some(s) => (s.to_string(), true),
        None => (lw.clone(), false),
    };
    Unit::parse(&stem).map(|u| (u, plural))
}

/// Words SD had and WebMV removed, with what to use instead.
pub fn removed_keyword(up: &str) -> Option<&'static str> {
    Some(match up {
        "LPTR" => "printing is done from the result (text or PDF output), not by a keyword",
        "PAN" | "SCROLL" | "NO.PAGE" | "NO.SPLIT" | "NEW.PAGE" => "terminal paging does not exist: the API pages results (page size and cursor)",
        "BOXED" | "STYLE" | "OVERLAY" | "PAGESEQ" | "DBL.SPC" | "LEFT.MARGIN" | "MARGIN" | "COL.SPACES" | "FORCE" | "VERTICALLY" | "REPEATING" | "RPT" => {
            "layout belongs to the output (text, PDF), not to the sentence"
        }
        "COL.HDG" => "use AS name",
        "FMT" | "CONV" => "presentation (heading, width, pattern) belongs to the field's catalog entry",
        "COL.SUP" | "HDR.SUP" | "COL.HDR.SUP" | "COL.HDG.ID" => "headings are chosen when the result is shown",
        "BREAK.ON" | "BREAK.SUP" => "BREAK ON",
        "DET.SUP" => "NO DETAIL",
        "ID.SUP" => "NO ID",
        "SAMPLED" => "LIMIT n takes the first n records in the requested order",
        "SORTED.SAMPLE" => "LIST file BY field LIMIT n",
        "UNLIKE" => "NOT field LIKE \"pattern\"",
        "NO.CASE" => "mark the field case-insensitive (ci) in the catalog",
        "SAID" => "there is no soundex: use LIKE or MATCHES REGEX",
        "NOT.IN" => "NOT field IN [...]",
        "FROM" => "USING listname",
        "SAVING" => "SELECT file ... TO name makes a list of ids",
        "SSELECT" => "LIST file BY field",
        "SEARCH" | "SCAN" => "WHERE field LIKE \"%text%\"",
        "LIST.ITEM" | "SORT.ITEM" | "LIST.LABEL" | "SORT.LABEL" | "REFORMAT" | "SREFORMAT" | "SHOW" => "LIST with the columns wanted; labels and reformatting are not queries",
        "ENUMERATE" => "COUNT(field)",
        "PERCENTAGE" => "PERCENT",
        "CUMULATIVE" | "MEDIAN" | "MODE" | "RANGE" | "CALC" => "no such accumulation: use SUM, AVERAGE, MIN, MAX or COUNT",
        "EVAL" | "ELEMENT" => "a computed field in the catalog",
        "CSV" | "JSON" | "XML" | "JSON.LINES" | "APPENDING" | "NO.QUERY" | "DELIMITER" | "TO.FILE" => "the output format is chosen by the caller (wmv query run --as csv|json|text, or the API)",
        "NO.INDEX" | "REQUIRE.INDEX" => "the planner chooses by fixed rules; EXPLAIN shows its plan",
        "ID.ONLY" => "name the columns wanted",
        "ASSOC" | "ASSOC.WITH" | "MULTI.VALUE" | "SINGLE.VALUE" | "DISPLAY.LIKE" => "shape and groups belong to the catalog",
        "LOCKING" | "REPORTING" | "DEBUGGING" | "REQUIRE.SELECT" | "ABSENT.IGNORE" | "ABSENT.NULL" | "COUNT.SUP" | "GRAND.TOTAL" | "NO.NULLS" | "FOOTING.SUP" => {
            "this keyword has no effect in WebMV and was removed"
        }
        "BEFORE" | "AFTER" | "EQUAL" | "GREATER" | "LESS" | "MATCHING" | "NOT.MATCHING" | "SPOKEN" => "use = < > <= >= <> or LIKE",
        // the interface step's words
        "WITH" => "WHERE",
        "SORT" => "LIST (with BY for the order)",
        "SAMPLE" => "LIMIT",
        "BY.DSND" => "BY key DESC",
        "BY.EXP" => "BY key EXPLODE",
        "BY.EXP.DSND" => "BY key EXPLODE DESC",
        "PER.EXP" => "PER key EXPLODE",
        "BREAK-ON" => "BREAK ON",
        "DET-SUPP" => "NO DETAIL",
        "ID-SUPP" => "NO ID",
        "DESCENDING" => "DESC",
        _ => return None,
    })
}

const VERBS: &[&str] = &["LIST", "COUNT", "SUM", "AVERAGE", "MIN", "MAX", "SELECT"];

/// One change the converter makes: the text from `start` to `end` becomes `with`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub with: String,
}

/// A path met while reading an old sentence, with the relationships it was read inside (the converter resolves it to find a bare
/// group column, which becomes `group.column`).
#[derive(Debug, Clone)]
pub struct PathNote {
    pub path: Path,
    pub scope: Vec<Path>,
    /// Set when this path is the subject of a test written with no quantifier word: the start of the test, and whether it is `<>`.
    pub plain_test: Option<(usize, bool)>,
}

/// What reading an old sentence found: the tree, the edits that write it in the new words, and the paths the converter must look up.
#[derive(Debug, Clone)]
pub struct Legacy {
    pub query: Query,
    pub edits: Vec<Edit>,
    pub notes: Vec<PathNote>,
    /// True when some word or form of the old language was found (a sentence with none is already in the new words).
    pub old: bool,
}

/// Names the binding of a converted `any(... for NAME in REL)`: given the relationships already open (outermost first) and this one.
pub type Binder<'a> = &'a dyn Fn(&[Path], &Path) -> String;

struct Bind {
    name: String,
    /// Opened by an old `rel->( ... )` being rewritten: its bare names get the binding put in front.
    from_old: bool,
}

struct Parser<'a> {
    src: &'a str,
    toks: Vec<Tok>,
    i: usize,
    /// Inside a WHEN clause the parts that follow are not this one's.
    in_when: bool,
    legacy: bool,
    binder: Option<Binder<'a>>,
    edits: Vec<Edit>,
    notes: Vec<PathNote>,
    old: bool,
    scope: Vec<Path>,
    binds: Vec<Bind>,
    /// How many brackets, NOTs and any(...) forms enclose the cursor: counted on the way DOWN, so the parser never recurses past `MAX_DEPTH`.
    depth: usize,
}

impl Parser<'_> {
    /// One level deeper (a bracket, a NOT, an any / every / no form); refused, naming the limit, where the depth passes it.
    fn descend(&mut self, at: usize, len: usize) -> QResult<()> {
        if self.depth >= MAX_DEPTH {
            return Err(too_deep(at, len));
        }
        self.depth += 1;
        Ok(())
    }
    fn ascend(&mut self) {
        self.depth -= 1;
    }
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i)
    }
    fn peek_at(&self, n: usize) -> Option<&Tok> {
        self.toks.get(self.i + n)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.i).cloned();
        if t.is_some() {
            self.i += 1;
        }
        t
    }
    fn eof(&self) -> bool {
        self.i >= self.toks.len()
    }
    fn end_at(&self) -> usize {
        self.src.len()
    }
    fn word_is(&self, n: usize, w: &str) -> bool {
        matches!(self.peek_at(n), Some(Tok { t: T::Word(x), .. }) if x.eq_ignore_ascii_case(w))
    }
    fn removed_error(&self, up: &str, at: usize, len: usize) -> Option<QueryError> {
        removed_keyword(up).map(|r| QueryError::new("query.removed_keyword", format!("{} was removed: {}", up, r)).at(at, len).suggest(r.to_string()))
    }
    /// The end of the token before the cursor.
    fn prev_end(&self) -> usize {
        let t = &self.toks[self.i - 1];
        t.at + t.len
    }

    /// An old form met: refused naming the new one, or (reading an old sentence) noted as an edit.
    fn retired(&mut self, old: &str, new: &str, at: usize, len: usize, edit: Option<Edit>) -> QResult<()> {
        if self.legacy {
            self.old = true;
            if let Some(e) = edit {
                self.edits.push(e);
            }
            return Ok(());
        }
        Err(QueryError::new("query.removed_keyword", format!("{} was retired: write {}", old, new)).at(at, len).suggest(new.to_string()))
    }

    fn expect_word(&mut self, what: &str) -> QResult<(String, usize, usize)> {
        match self.next() {
            Some(Tok { t: T::Word(w), at, len }) => Ok((w, at, len)),
            Some(t) => Err(syntax(format!("expected {}", what), t.at, t.len)),
            None => Err(syntax(format!("the sentence ends where {} is expected", what), self.end_at(), 0)),
        }
    }

    fn parse(&mut self) -> QResult<Query> {
        let mut q = Query::default();
        let (mut verb, mut vat, mut vlen) = self.expect_word("a verb (LIST, COUNT, SUM, AVERAGE, MIN, MAX or SELECT)")?;
        if verb.eq_ignore_ascii_case("EXPLAIN") {
            q.explain = true;
            let n = self.expect_word("a verb after EXPLAIN")?;
            verb = n.0;
            vat = n.1;
            vlen = n.2;
        }
        let up = verb.to_ascii_uppercase();
        q.verb = Some(match up.as_str() {
            "LIST" => Verb::List,
            "SORT" => {
                self.retired("SORT", "LIST", vat, vlen, Some(Edit { start: vat, end: vat + vlen, with: "LIST".into() }))?;
                Verb::List
            }
            "COUNT" => {
                if self.word_is(0, "DISTINCT") {
                    self.i += 1;
                    Verb::CountDistinct
                } else {
                    Verb::Count
                }
            }
            "SUM" => Verb::Sum,
            "AVERAGE" => Verb::Average,
            "MIN" => Verb::Min,
            "MAX" => Verb::Max,
            "SELECT" => Verb::Select,
            _ => {
                if let Some(e) = self.removed_error(&up, vat, vlen) {
                    return Err(e);
                }
                return Err(QueryError::new("query.unknown_word", format!("{} is not a verb", verb))
                    .at(vat, vlen)
                    .suggest_all(nearest(&verb, &VERBS.iter().map(|s| s.to_string()).collect::<Vec<_>>())));
            }
        });
        let (file, fat, _) = self.expect_word("a file name")?;
        q.file = file;
        q.file_at = fat;
        let mut seen_clause = false;
        let mut pending: Vec<AggFn> = Vec::new();
        let mut pending_percent = false;
        while !self.eof() {
            let t = self.peek().cloned().expect("not eof");
            match &t.t {
                T::Str(s) => {
                    if seen_clause {
                        return Err(syntax("a string here is not a condition's value", t.at, t.len).suggest("for several values use IN [\"a\", \"b\"]").suggest("record ids go right after the file name or after ID"));
                    }
                    q.ids.get_or_insert_with(Vec::new).push(s.clone());
                    self.i += 1;
                }
                T::Word(w) => {
                    let up = w.to_ascii_uppercase();
                    match up.as_str() {
                        "WHERE" | "WITH" | "WHEN" => {
                            self.i += 1;
                            if up == "WITH" {
                                self.retired("WITH", "WHERE", t.at, t.len, Some(Edit { start: t.at, end: t.at + t.len, with: "WHERE".into() }))?;
                            }
                            self.in_when = up == "WHEN";
                            let c = self.parse_cond();
                            self.in_when = false;
                            let c = c?;
                            seen_clause = true;
                            if up != "WHEN" {
                                q.select = Some(match q.select.take() {
                                    None => c,
                                    Some(Cond::And(mut v)) => {
                                        v.push(c);
                                        Cond::And(v)
                                    }
                                    Some(prev) => Cond::And(vec![prev, c]),
                                });
                            } else {
                                q.when.push(c);
                            }
                        }
                        "AND" | "OR" => return Err(syntax(format!("{} has no condition before it", up), t.at, t.len)),
                        "BY" | "BY.DSND" | "BY.EXP" | "BY.EXP.DSND" => {
                            self.i += 1;
                            let old = up != "BY";
                            if old {
                                let new = removed_keyword(&up).unwrap_or("BY");
                                self.retired(&up, new, t.at, t.len, Some(Edit { start: t.at, end: t.at + t.len, with: "BY".into() }))?;
                            }
                            let e = self.parse_expr()?;
                            let after = self.prev_end();
                            let (mut desc, mut explode) = (up.ends_with("DSND"), up.contains("EXP"));
                            if old {
                                let tail = format!("{}{}", if explode { " EXPLODE" } else { "" }, if desc { " DESC" } else { "" });
                                self.edits.push(Edit { start: after, end: after, with: tail });
                            }
                            let mut natural = false;
                            loop {
                                if self.word_is(0, "EXPLODE") && !explode {
                                    self.i += 1;
                                    explode = true;
                                } else if self.word_is(0, "NATURAL") && !natural {
                                    self.i += 1;
                                    natural = true;
                                } else if self.word_is(0, "DESC") && !desc {
                                    self.i += 1;
                                    desc = true;
                                } else if self.word_is(0, "DESCENDING") {
                                    let x = self.peek().cloned().expect("word");
                                    return Err(QueryError::new("query.removed_keyword", "DESCENDING was retired: write DESC".into()).at(x.at, x.len).suggest("DESC"));
                                } else {
                                    break;
                                }
                            }
                            q.sort.push(SortKey { expr: e, desc, explode, natural });
                        }
                        "PER" | "PER.EXP" => {
                            self.i += 1;
                            let old = up == "PER.EXP";
                            if old {
                                self.retired("PER.EXP", "PER key EXPLODE", t.at, t.len, Some(Edit { start: t.at, end: t.at + t.len, with: "PER".into() }))?;
                            }
                            let e = self.parse_expr()?;
                            if old {
                                let after = self.prev_end();
                                self.edits.push(Edit { start: after, end: after, with: " EXPLODE".into() });
                            }
                            let mut explode = old;
                            if self.word_is(0, "EXPLODE") && !explode {
                                self.i += 1;
                                explode = true;
                            }
                            q.per.push(PerKey { expr: e, explode });
                        }
                        "TOTAL" | "PERCENT" | "MIN" | "MAX" | "AVERAGE" | "SUM" | "COUNT" if !matches!(self.peek_at(1), Some(Tok { t: T::LParen, .. })) => {
                            self.i += 1;
                            match up.as_str() {
                                "TOTAL" => pending.push(AggFn::Sum),
                                "PERCENT" => pending_percent = true,
                                "MIN" => pending.push(AggFn::Min),
                                "MAX" => pending.push(AggFn::Max),
                                "AVERAGE" => pending.push(AggFn::Average),
                                _ => return Err(syntax(format!("{} is a verb; as a function it is written {}(field)", up, up), t.at, t.len)),
                            }
                            if self.eof() || !matches!(self.peek(), Some(Tok { t: T::Word(_), .. })) {
                                return Err(syntax(format!("{} needs a column after it", up), t.at, t.len));
                            }
                        }
                        "BREAK" | "BREAK-ON" => {
                            self.i += 1;
                            if up == "BREAK-ON" {
                                self.retired("BREAK-ON", "BREAK ON", t.at, t.len, Some(Edit { start: t.at, end: t.at + t.len, with: "BREAK ON".into() }))?;
                            } else if self.word_is(0, "ON") {
                                self.i += 1;
                            } else {
                                return Err(syntax("BREAK is BREAK ON field", t.at, t.len).suggest("BREAK ON field"));
                            }
                            if let Some(Tok { t: T::Str(_), .. }) = self.peek() {
                                self.i += 1;
                            }
                            let e = self.parse_expr()?;
                            q.break_on.push(e);
                        }
                        "DET-SUPP" => {
                            self.i += 1;
                            self.retired("DET-SUPP", "NO DETAIL", t.at, t.len, Some(Edit { start: t.at, end: t.at + t.len, with: "NO DETAIL".into() }))?;
                            q.no_detail = true;
                        }
                        "ID-SUPP" => {
                            self.i += 1;
                            self.retired("ID-SUPP", "NO ID", t.at, t.len, Some(Edit { start: t.at, end: t.at + t.len, with: "NO ID".into() }))?;
                            q.no_id = true;
                        }
                        "NO" if self.word_is(1, "DETAIL") => {
                            self.i += 2;
                            q.no_detail = true;
                        }
                        "NO" if self.word_is(1, "ID") => {
                            self.i += 2;
                            q.no_id = true;
                        }
                        "SAMPLE" | "LIMIT" => {
                            self.i += 1;
                            if up == "SAMPLE" {
                                self.retired("SAMPLE", "LIMIT", t.at, t.len, Some(Edit { start: t.at, end: t.at + t.len, with: "LIMIT".into() }))?;
                            }
                            let n = match self.next() {
                                Some(Tok { t: T::Num(n), at, len }) => n.parse::<u64>().map_err(|_| syntax(format!("{} takes a whole number of records", up), at, len))?,
                                Some(x) => return Err(syntax(format!("{} takes a number of records", up), x.at, x.len)),
                                None => return Err(syntax(format!("{} takes a number of records", up), self.end_at(), 0)),
                            };
                            // SAMPLE n and LIMIT n both took the first n records: one cap now, the smaller wins
                            q.limit = Some(q.limit.map_or(n, |m| m.min(n)));
                        }
                        "HEADING" | "FOOTING" => {
                            self.i += 1;
                            match self.next() {
                                Some(Tok { t: T::Str(s), .. }) => {
                                    if up == "HEADING" {
                                        q.heading = Some(s)
                                    } else {
                                        q.footing = Some(s)
                                    }
                                }
                                Some(x) => return Err(syntax(format!("{} takes a quoted text", up), x.at, x.len)),
                                None => return Err(syntax(format!("{} takes a quoted text", up), self.end_at(), 0)),
                            }
                        }
                        "USING" | "TO" => {
                            self.i += 1;
                            let (name, _, _) = self.expect_word("a list name")?;
                            if up == "USING" {
                                q.using = Some(name)
                            } else {
                                q.to = Some(name);
                                if self.word_is(0, "SAVE") {
                                    let x = self.peek().cloned().expect("word");
                                    return Err(QueryError::new("query.removed_keyword", "SAVE was retired: keep a held result with POST /dbs/{db}/results/{id}/save (a permanent definition is a saved query)".into())
                                        .at(x.at, x.len)
                                        .suggest("POST /dbs/{db}/results/{id}/save"));
                                }
                            }
                        }
                        "EVAL" if self.binds.is_empty() => {
                            self.i += 1;
                            match self.peek().cloned() {
                                Some(Tok { t: T::Str(s), at, .. }) => {
                                    self.i += 1;
                                    let name = if q.evals.is_empty() { "eval".to_string() } else { format!("eval_{}", q.evals.len() + 1) };
                                    q.evals.push((name.clone(), s));
                                    q.columns.push(Column { expr: Expr::Path(Path { steps: vec![Step { name, at }] }), as_name: None, accum: std::mem::take(&mut pending), percent: std::mem::take(&mut pending_percent) });
                                }
                                Some(x) => return Err(syntax("EVAL takes a quoted formula: EVAL \"amount * 2\"", x.at, x.len)),
                                None => return Err(syntax("EVAL takes a quoted formula: EVAL \"amount * 2\"", self.end_at(), 0)),
                            }
                        }
                        "AS" => {
                            self.i += 1;
                            let (name, at, len) = self.expect_word("a name after AS")?;
                            match q.columns.last_mut() {
                                Some(c) => c.as_name = Some(name),
                                None => return Err(syntax("AS names a column: put it after one", at, len)),
                            }
                        }
                        "ID" if self.binds.is_empty() => {
                            self.i += 1;
                            if let Some(Tok { t: T::Str(_), .. }) = self.peek() {
                                while let Some(Tok { t: T::Str(s), .. }) = self.peek().cloned() {
                                    q.ids.get_or_insert_with(Vec::new).push(s);
                                    self.i += 1;
                                }
                            } else {
                                q.columns.push(Column { expr: Expr::Id, as_name: None, accum: std::mem::take(&mut pending), percent: std::mem::take(&mut pending_percent) });
                            }
                        }
                        "DISTINCT" => return Err(syntax("DISTINCT follows COUNT: COUNT DISTINCT file field", t.at, t.len)),
                        "DESC" | "EXPLODE" | "NATURAL" | "DESCENDING" => {
                            if up == "DESCENDING" {
                                return Err(QueryError::new("query.removed_keyword", "DESCENDING was retired: write DESC".into()).at(t.at, t.len).suggest("DESC"));
                            }
                            return Err(syntax(format!("{} follows a BY or PER key: BY field {}", up, up), t.at, t.len));
                        }
                        "NOT" | "IN" | "BETWEEN" | "LIKE" | "IS" | "MATCHES" | "NO" | "EVERY" | "ANY" => {
                            return Err(syntax(format!("{} belongs inside a WHERE or WHEN condition", up), t.at, t.len));
                        }
                        _ => {
                            if let Some(e) = self.removed_error(&up, t.at, t.len) {
                                return Err(e);
                            }
                            let e = self.parse_expr()?;
                            q.columns.push(Column { expr: e, as_name: None, accum: std::mem::take(&mut pending), percent: std::mem::take(&mut pending_percent) });
                        }
                    }
                }
                T::Minus => {
                    // A name such as ORDER-DATE is TODAY-30's cousin: the minus is never part of a word.
                    let glued = self.i > 0 && self.toks[self.i - 1].at + self.toks[self.i - 1].len == t.at && self.peek_at(1).is_some_and(|n| n.at == t.at + 1);
                    let e = syntax(if glued { "- is never part of a name: a field called A-B cannot be written in a sentence" } else { "this does not belong here" }, t.at, t.len);
                    return Err(if glued { e.suggest("give the field an alias without the hyphen in the catalog") } else { e.suggest("a sentence is: VERB file columns WHERE conditions BY keys") });
                }
                _ => return Err(syntax("this does not belong here", t.at, t.len).suggest("a sentence is: VERB file columns WHERE conditions BY keys")),
            }
        }
        Ok(q)
    }

    /// An expression: ID, a path, an aggregate `SUM(path)` or a bucket `MONTH(path)`.
    fn parse_expr(&mut self) -> QResult<Expr> {
        let Some(t) = self.peek().cloned() else { return Err(syntax("an expression is expected here", self.end_at(), 0)) };
        let T::Word(w) = &t.t else { return Err(syntax("a field name is expected here", t.at, t.len)) };
        let up = w.to_ascii_uppercase();
        if matches!(self.peek_at(1), Some(Tok { t: T::LParen, .. })) {
            let agg = AggFn::parse(&up.to_ascii_lowercase());
            let unit = Unit::parse(&up.to_ascii_lowercase());
            if agg.is_some() || unit.is_some() {
                self.i += 2;
                let p = self.parse_path()?;
                match self.next() {
                    Some(Tok { t: T::RParen, .. }) => {}
                    Some(x) => return Err(syntax("expected )", x.at, x.len)),
                    None => return Err(syntax("expected )", self.end_at(), 0)),
                }
                return Ok(match (agg, unit) {
                    (Some(a), _) => Expr::Agg(a, p),
                    (_, Some(u)) => Expr::Bucket(u, p),
                    _ => unreachable!(),
                });
            }
        }
        if up == "ID" {
            if self.binds.is_empty() {
                self.i += 1;
                return Ok(Expr::Id);
            }
            if self.legacy && self.binds.last().is_some_and(|b| b.from_old) {
                self.i += 1;
                let name = self.binds.last().map(|b| b.name.clone()).unwrap_or_default();
                self.edits.push(Edit { start: t.at, end: t.at, with: format!("{}.", name) });
                return Ok(Expr::Id);
            }
        }
        if let Some(e) = self.removed_error(&up, t.at, t.len) {
            return Err(e);
        }
        let p = self.parse_path()?;
        if !self.binds.is_empty() && !self.legacy && p.steps.len() == 1 && p.steps[0].name.eq_ignore_ascii_case("ID") {
            return Ok(Expr::Id);
        }
        Ok(Expr::Path(p))
    }

    /// A path: names joined by the dot (`customer.name`, `lines.qty`).  Inside `any(... for x in rel)` it starts with the binding, which
    /// is dropped (the tree's paths are relative to the related record); the old `->` is refused (or converted).
    fn parse_path(&mut self) -> QResult<Path> {
        let (w, at, len) = self.expect_word("a field name")?;
        let mut steps: Vec<Step> = Vec::new();
        let push_word = |steps: &mut Vec<Step>, w: &str, at: usize, len: usize| -> QResult<()> {
            // a position of an undescribed file keeps its dot: F3.2 is the second value of field 3
            if catalog::model::positional(w).is_some() {
                steps.push(Step { name: w.to_string(), at });
                return Ok(());
            }
            let mut off = 0;
            for seg in w.split('.') {
                if seg.is_empty() {
                    return Err(syntax("a name is expected between the dots: a.b", at + off, 1).suggest("write each step of the path as a name: customer.name"));
                }
                steps.push(Step { name: seg.to_string(), at: at + off });
                off += seg.len() + 1;
            }
            let _ = len;
            Ok(())
        };
        push_word(&mut steps, &w, at, len)?;
        while let Some(Tok { t: T::Arrow, .. }) = self.peek() {
            if matches!(self.peek_at(1), Some(Tok { t: T::LParen, .. })) {
                break;
            }
            let arrow = self.peek().cloned().expect("arrow");
            let before_end = self.prev_end();
            self.i += 1;
            let (w, wat, wlen) = self.expect_word("a field name after .")?;
            self.retired("->", ".", arrow.at, arrow.len, Some(Edit { start: before_end, end: wat, with: ".".into() }))?;
            push_word(&mut steps, &w, wat, wlen)?;
        }
        let mut p = Path { steps };
        if let Some(b) = self.binds.last() {
            if self.legacy && b.from_old {
                let first = p.steps[0].at;
                let name = b.name.clone();
                self.edits.push(Edit { start: first, end: first, with: format!("{}.", name) });
            } else if p.steps.len() >= 2 && p.steps[0].name.eq_ignore_ascii_case(&b.name) {
                p.steps.remove(0);
            } else {
                let (n, a) = (b.name.clone(), p.steps[0].at);
                return Err(syntax(format!("inside any(... for {n} in ...) a field of the related record is written {n}.name"), a, p.steps[0].name.len()).suggest(format!("{}.{}", n, p.steps[0].name)));
            }
        }
        if self.legacy && !self.in_when {
            self.notes.push(PathNote { path: p.clone(), scope: self.scope.clone(), plain_test: None });
        }
        Ok(p)
    }

    /// The index of the `(` when a relationship group `a->b->( ... )` starts at the cursor.
    fn group_ahead(&self) -> Option<usize> {
        let mut j = self.i;
        if !matches!(self.toks.get(j), Some(Tok { t: T::Word(_), .. })) {
            return None;
        }
        loop {
            match (self.toks.get(j + 1).map(|t| &t.t), self.toks.get(j + 2).map(|t| &t.t)) {
                (Some(T::Arrow), Some(T::LParen)) => return Some(j + 2),
                (Some(T::Arrow), Some(T::Word(_))) => j += 2,
                _ => return None,
            }
        }
    }

    fn parse_cond(&mut self) -> QResult<Cond> {
        let first = self.parse_term()?;
        let mut items = vec![first];
        let mut kind: Option<&'static str> = None;
        loop {
            let Some(t) = self.peek().cloned() else { break };
            let T::Word(w) = &t.t else { break };
            let up = w.to_ascii_uppercase();
            let k: &'static str = match up.as_str() {
                "AND" => "AND",
                "OR" => "OR",
                _ => break,
            };
            if let Some(prev) = kind {
                if prev != k {
                    return Err(QueryError::new("query.mixed_and_or", "AND and OR are mixed without parentheses: WebMV will not choose an order for you".into())
                        .at(t.at, t.len)
                        .suggest("(a AND b) OR c")
                        .suggest("a AND (b OR c)"));
                }
            }
            kind = Some(k);
            self.i += 1;
            if self.word_is(0, "WITH") {
                let x = self.peek().cloned().expect("word");
                let end = self.peek_at(1).map_or(x.at + x.len, |n| n.at);
                self.i += 1;
                self.retired("WITH", "WHERE", x.at, x.len, Some(Edit { start: x.at, end, with: String::new() }))?;
            }
            items.push(self.parse_term()?);
        }
        Ok(match kind {
            None => items.pop().expect("one item"),
            Some("OR") => Cond::Or(items),
            Some(_) => Cond::And(items),
        })
    }

    fn parse_term(&mut self) -> QResult<Cond> {
        let Some(t) = self.peek().cloned() else { return Err(syntax("a condition is expected here", self.end_at(), 0)) };
        match &t.t {
            T::LParen => {
                self.descend(t.at, t.len)?;
                self.i += 1;
                let c = self.parse_cond();
                self.ascend();
                let c = c?;
                match self.next() {
                    Some(Tok { t: T::RParen, .. }) => Ok(c),
                    Some(x) => Err(syntax("expected ) to close the condition", x.at, x.len)),
                    None => Err(syntax("a ( is not closed", t.at, 1)),
                }
            }
            T::Word(w) => {
                let up = w.to_ascii_uppercase();
                if up == "NOT" {
                    self.descend(t.at, t.len)?;
                    self.i += 1;
                    let c = self.parse_term();
                    self.ascend();
                    return Ok(Cond::Not(Box::new(c?)));
                }
                if matches!(up.as_str(), "ANY" | "NO" | "EVERY") && matches!(self.peek_at(1), Some(Tok { t: T::LParen, .. })) {
                    return self.parse_rows_form(&up, &t);
                }
                let mut quant = Quant::Any;
                let mut quant_tok = None;
                if matches!(up.as_str(), "NO" | "EVERY" | "ANY") {
                    quant = match up.as_str() {
                        "NO" => Quant::No,
                        "EVERY" => Quant::Every,
                        _ => Quant::Any,
                    };
                    quant_tok = Some(t.clone());
                    self.i += 1;
                }
                if let Some(lp) = self.group_ahead() {
                    return self.parse_old_group(lp);
                }
                let start = self.peek().cloned();
                let expr = self.parse_expr()?;
                let at = start.as_ref().map_or(t.at, |s| s.at);
                self.parse_test(quant, quant_tok, expr, at)
            }
            _ => Err(syntax("a condition starts with a field name", t.at, t.len)),
        }
    }

    /// `any(cond for x in rel)`, `no(...)`: the condition holds for one related record (for none of them).
    fn parse_rows_form(&mut self, kw: &str, kwt: &Tok) -> QResult<Cond> {
        let open = self.i + 1;
        let mut depth = 0usize;
        let mut for_i = None;
        let mut close = None;
        for j in open..self.toks.len() {
            match &self.toks[j].t {
                T::LParen => depth += 1,
                T::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(j);
                        break;
                    }
                }
                T::Word(w) if depth == 1 && w.eq_ignore_ascii_case("FOR") => {
                    for_i = Some(j);
                }
                _ => {}
            }
        }
        let Some(close) = close else { return Err(syntax("a ( is not closed", self.toks[open].at, 1)) };
        let shape = format!("{}(condition for NAME in COLLECTION)", kw.to_ascii_lowercase());
        let Some(for_i) = for_i else { return Err(syntax(format!("{} needs the rows it ranges over: {}", kw.to_ascii_lowercase(), shape), kwt.at, kwt.len).suggest("any(line.qty > 1 for line in lines)")) };
        let name = match (self.toks.get(for_i + 1), self.toks.get(for_i + 2), self.toks.get(for_i + 3), self.toks.get(for_i + 4)) {
            (Some(Tok { t: T::Word(n), .. }), Some(Tok { t: T::Word(inw), .. }), Some(Tok { t: T::Word(rel), at, len }), Some(Tok { .. })) if inw.eq_ignore_ascii_case("IN") && for_i + 4 == close => (n.clone(), rel.clone(), *at, *len),
            _ => {
                let x = &self.toks[for_i];
                return Err(syntax(format!("the rows are named as: {}", shape), x.at, x.len));
            }
        };
        let (bind, rel, rat, rlen) = name;
        let mut steps = Vec::new();
        let mut off = 0;
        for seg in rel.split('.') {
            if seg.is_empty() {
                return Err(syntax("a name is expected between the dots", rat + off, 1));
            }
            steps.push(Step { name: seg.to_string(), at: rat + off });
            off += seg.len() + 1;
        }
        let _ = rlen;
        if let Some(b) = self.binds.last() {
            if steps.len() >= 2 && steps[0].name.eq_ignore_ascii_case(&b.name) {
                steps.remove(0);
            } else if self.legacy {
                // not reached: a legacy sentence has no any(...)
            } else {
                let n = b.name.clone();
                return Err(syntax(format!("inside any(... for {n} in ...) the collection is written {n}.name"), rat, rel.len()));
            }
        }
        self.descend(kwt.at, kwt.len)?;
        self.i = open + 1;
        self.binds.push(Bind { name: bind, from_old: false });
        let c = self.parse_cond();
        self.binds.pop();
        self.ascend();
        let c = c?;
        if self.i != for_i {
            let x = self.peek().cloned().unwrap_or(self.toks[for_i].clone());
            return Err(syntax("expected for NAME in COLLECTION after the condition", x.at, x.len));
        }
        self.i = close + 1;
        Ok(match kw {
            "EVERY" => Cond::Every(Path { steps }, Box::new(c)),
            "NO" => Cond::Not(Box::new(Cond::Group(Path { steps }, Box::new(c)))),
            _ => Cond::Group(Path { steps }, Box::new(c)),
        })
    }

    /// The old `rel->( cond AND cond )`: refused, or (reading an old sentence) rewritten to `any(... for x in rel)`.
    fn parse_old_group(&mut self, lparen: usize) -> QResult<Cond> {
        let first = self.toks[self.i].clone();
        let lp = self.toks[lparen].clone();
        self.retired("rel->( ... )", "any(... for x in rel)", first.at, lp.at + 1 - first.at, None)?;
        // the relationship's own path, written with dots
        let mut steps = Vec::new();
        let mut text = String::new();
        let mut j = self.i;
        while j < lparen {
            if let T::Word(w) = &self.toks[j].t {
                let mut off = 0;
                for seg in w.split('.') {
                    steps.push(Step { name: seg.to_string(), at: self.toks[j].at + off });
                    off += seg.len() + 1;
                }
                if !text.is_empty() {
                    text.push('.');
                }
                text.push_str(w);
            }
            j += 1;
        }
        let rel = Path { steps };
        let bind = match &self.binder {
            Some(f) => f(&self.scope, &rel),
            None => default_binding(&rel.text()),
        };
        let prefix = self.binds.last().map(|b| format!("{}.", b.name)).unwrap_or_default();
        self.i = lparen + 1;
        self.edits.push(Edit { start: first.at, end: lp.at + 1, with: "any(".into() });
        self.descend(first.at, first.len)?;
        self.scope.push(rel.clone());
        self.binds.push(Bind { name: bind.clone(), from_old: true });
        let c = self.parse_cond();
        self.binds.pop();
        self.scope.pop();
        self.ascend();
        let c = c?;
        match self.next() {
            Some(Tok { t: T::RParen, at, .. }) => {
                self.edits.push(Edit { start: at, end: at, with: format!(" for {} in {}{}", bind, prefix, text) });
            }
            Some(x) => return Err(syntax("expected ) to close the group", x.at, x.len)),
            None => return Err(syntax("a ( is not closed", self.end_at(), 0)),
        }
        Ok(Cond::Group(rel, Box::new(c)))
    }

    /// One test.
    fn parse_test(&mut self, quant: Quant, quant_tok: Option<Tok>, expr: Expr, at: usize) -> QResult<Cond> {
        let start = quant_tok.as_ref().map_or(at, |t| t.at);
        let bare_word = quant_tok.is_none();
        let explicit_any = quant_tok.as_ref().is_some_and(|t| matches!(&t.t, T::Word(w) if w.eq_ignore_ascii_case("ANY")));
        let c = self.parse_test_inner(quant, quant_tok, expr.clone(), at, explicit_any)?;
        if self.legacy && bare_word {
            let ne = matches!(&c, Cond::Not(_));
            let skip = matches!(&c, Cond::Test(Test { op: Op::IsEmpty | Op::IsInvalid | Op::IsMissing | Op::IsTrue, .. }));
            if let (Expr::Path(p), false) = (&expr, skip) {
                // the converter looks the path up: a list or a group's column gains ANY
                if let Some(n) = self.notes.iter_mut().rev().find(|n| n.path.steps.first().map(|s| s.at) == p.steps.first().map(|s| s.at) && n.plain_test.is_none()) {
                    n.plain_test = Some((start, ne));
                }
            }
        }
        Ok(c)
    }

    fn parse_test_inner(&mut self, quant: Quant, quant_tok: Option<Tok>, expr: Expr, at: usize, explicit_any: bool) -> QResult<Cond> {
        let Some(t) = self.peek().cloned() else {
            return self.bare(quant, quant_tok, expr, at);
        };
        let is_bare = quant_tok.is_none();
        let mk = |op: Op| Cond::Test(Test { quant, expr: expr.clone(), op, at, bare: is_bare, natural: false });
        // `f <> x` with no quantifier is NOT (f = x); `ANY f <> x` is "some value differs".
        let ne = |rhs: Operand| {
            if quant == Quant::Any && !explicit_any {
                Cond::Not(Box::new(Cond::Test(Test { quant, expr: expr.clone(), op: Op::Eq(rhs), at, bare: is_bare, natural: false })))
            } else {
                Cond::Test(Test { quant, expr: expr.clone(), op: Op::Ne(rhs), at, bare: is_bare, natural: false })
            }
        };
        match &t.t {
            T::Op(o) => {
                self.i += 1;
                let rhs = self.parse_cmp_rhs(matches!(*o, "=" | "<>"))?;
                Ok(match *o {
                    "=" => mk(Op::Eq(rhs)),
                    "<>" => ne(rhs),
                    "<" => mk(Op::Lt(rhs)),
                    "<=" => mk(Op::Le(rhs)),
                    ">" => mk(Op::Gt(rhs)),
                    _ => mk(Op::Ge(rhs)),
                })
            }
            T::Word(w) => {
                let up = w.to_ascii_uppercase();
                match up.as_str() {
                    "EQ" | "NE" | "LT" | "LE" | "GT" | "GE" => {
                        self.i += 1;
                        let rhs = self.parse_cmp_rhs(matches!(up.as_str(), "EQ" | "NE"))?;
                        Ok(match up.as_str() {
                            "EQ" => mk(Op::Eq(rhs)),
                            "NE" => ne(rhs),
                            "LT" => mk(Op::Lt(rhs)),
                            "LE" => mk(Op::Le(rhs)),
                            "GT" => mk(Op::Gt(rhs)),
                            _ => mk(Op::Ge(rhs)),
                        })
                    }
                    "BETWEEN" => {
                        self.i += 1;
                        let lo = self.parse_operand(false)?;
                        if !self.word_is(0, "AND") {
                            let (a, l) = self.peek().map_or((self.end_at(), 0), |x| (x.at, x.len));
                            return Err(syntax("BETWEEN is BETWEEN low AND high", a, l));
                        }
                        self.i += 1;
                        let hi = self.parse_operand(false)?;
                        Ok(mk(Op::Between(lo, hi)))
                    }
                    "IN" => {
                        self.i += 1;
                        if let Some(Tok { t: T::Param(p), .. }) = self.peek().cloned() {
                            self.i += 1;
                            return Ok(mk(Op::In(vec![Operand::Param(p)])));
                        }
                        if self.word_is(0, "THIS") || self.word_is(0, "LAST") || self.word_is(0, "MONTH") || self.word_is(0, "YEAR") {
                            let p = self.parse_period()?;
                            return Ok(mk(Op::InPeriod(p)));
                        }
                        let open = match self.next() {
                            Some(x @ Tok { t: T::LBrack, .. }) => x,
                            Some(x @ Tok { t: T::LParen, .. }) => {
                                // the old list in parentheses: refused, or rewritten to brackets
                                self.retired("IN (a, b)", "IN [a, b]", x.at, x.len, Some(Edit { start: x.at, end: x.at + 1, with: "[".into() }))?;
                                x
                            }
                            Some(x) if matches!(x.t, T::Word(_)) => {
                                return Err(syntax("IN takes a list in brackets, or a period with its year: IN THIS MONTH, IN LAST 30 DAYS, IN MONTH \"2026-04\", IN YEAR 2026 (a period without a year, such as IN APRIL, is not understood)", x.at, x.len)
                                    .suggest("IN [\"a\", \"b\"]")
                                    .suggest("IN MONTH \"2026-04\""))
                            }
                            Some(x) => return Err(syntax("IN takes a list in brackets: IN [\"a\", \"b\"]", x.at, x.len)),
                            None => return Err(syntax("IN takes a list in brackets", self.end_at(), 0)),
                        };
                        let square = matches!(open.t, T::LBrack);
                        let mut v = vec![self.parse_operand(false)?];
                        loop {
                            match self.next() {
                                Some(Tok { t: T::Comma, .. }) => v.push(self.parse_operand(false)?),
                                Some(Tok { t: T::RBrack, .. }) if square => break,
                                Some(Tok { t: T::RParen, at, .. }) if !square => {
                                    if self.legacy {
                                        self.edits.push(Edit { start: at, end: at + 1, with: "]".into() });
                                    }
                                    break;
                                }
                                Some(x) => return Err(syntax(if square { "expected , or ] in the list" } else { "expected , or ) in the list" }, x.at, x.len)),
                                None => return Err(syntax("the list is not closed", self.end_at(), 0)),
                            }
                        }
                        Ok(mk(Op::In(v)))
                    }
                    "LIKE" => {
                        self.i += 1;
                        let rhs = self.parse_operand(false)?;
                        Ok(mk(Op::Like(rhs)))
                    }
                    "MATCHES" => {
                        self.i += 1;
                        if !self.word_is(0, "REGEX") {
                            return Err(QueryError::new("query.syntax", "MATCHES is MATCHES REGEX \"pattern\" (SD's BASIC patterns are not used)".into()).at(t.at, t.len).suggest("MATCHES REGEX \"^[A-Z]+$\"").suggest("LIKE \"A%\""));
                        }
                        self.i += 1;
                        let rhs = self.parse_operand(false)?;
                        Ok(mk(Op::Regex(rhs)))
                    }
                    "NOT" => Err(QueryError::new("query.syntax", "NOT after a field was SD's not-equal; in WebMV NOT negates a whole condition".into())
                        .at(t.at, t.len)
                        .suggest("<>")
                        .suggest("NOT (field = value)")),
                    "IS" => {
                        self.i += 1;
                        let mut neg = false;
                        if self.word_is(0, "NOT") {
                            self.i += 1;
                            neg = true;
                        }
                        let (w, wat, wlen) = self.expect_word("EMPTY or INVALID after IS")?;
                        let op = match w.to_ascii_uppercase().as_str() {
                            "EMPTY" => Op::IsEmpty,
                            "MISSING" => {
                                self.retired("IS MISSING", "IS EMPTY", wat, wlen, Some(Edit { start: wat, end: wat + wlen, with: "EMPTY".into() }))?;
                                Op::IsEmpty
                            }
                            "INVALID" => Op::IsInvalid,
                            _ => return Err(syntax("IS is followed by EMPTY or INVALID (IS NOT EMPTY, IS NOT INVALID)", wat, wlen)),
                        };
                        let c = mk(op);
                        Ok(if neg { Cond::Not(Box::new(c)) } else { c })
                    }
                    _ => {
                        if let Some(e) = self.removed_error(&up, t.at, t.len) {
                            if !matches!(up.as_str(), "AND" | "OR") {
                                return Err(e);
                            }
                        }
                        self.bare(quant, quant_tok, expr, at)
                    }
                }
            }
            _ => self.bare(quant, quant_tok, expr, at),
        }
    }

    /// A bare field is true when it is a boolean field whose value is true (the resolver refuses
    /// any other type, naming IS NOT EMPTY).
    fn bare(&mut self, quant: Quant, quant_tok: Option<Tok>, expr: Expr, at: usize) -> QResult<Cond> {
        if quant == Quant::Every {
            let t = quant_tok.expect("quantifier token");
            return Err(syntax("EVERY needs a comparison: WHERE EVERY field > 1", t.at, t.len));
        }
        let bare = quant_tok.is_none();
        Ok(Cond::Test(Test { quant, expr, op: Op::IsTrue, at, bare, natural: false }))
    }

    /// After `IN`: THIS unit | LAST unit | LAST n units | MONTH "YYYY-MM" | YEAR yyyy.
    fn parse_period(&mut self) -> QResult<Period> {
        let t = self.next().expect("a period word");
        let T::Word(w) = &t.t else { unreachable!() };
        let up = w.to_ascii_uppercase();
        let need_unit = |this: &mut Self, what: &str| -> QResult<(Unit, bool, Tok)> {
            match this.next() {
                Some(u) => match &u.t {
                    T::Word(w) => match unit_word(w) {
                        Some((unit, plural)) => Ok((unit, plural, u.clone())),
                        None => Err(syntax(format!("{} is followed by a unit: WEEK, MONTH, QUARTER or YEAR", what), u.at, u.len)),
                    },
                    _ => Err(syntax(format!("{} is followed by a unit: WEEK, MONTH, QUARTER or YEAR", what), u.at, u.len)),
                },
                None => Err(syntax(format!("{} is followed by a unit: WEEK, MONTH, QUARTER or YEAR", what), this.end_at(), 0)),
            }
        };
        match up.as_str() {
            "THIS" | "LAST" if up == "LAST" && matches!(self.peek(), Some(Tok { t: T::Num(_), .. })) => {
                let Some(Tok { t: T::Num(n), at, len }) = self.next() else { unreachable!() };
                let n: i64 = n.parse().ok().filter(|n| *n >= 1).ok_or_else(|| syntax("LAST takes a whole number of units, at least 1", at, len))?;
                let (u, _, _) = need_unit(self, "LAST n")?;
                Ok(Period::LastN(n, u))
            }
            "THIS" | "LAST" => {
                let (u, plural, ut) = need_unit(self, &up)?;
                if plural {
                    let uw = if let T::Word(x) = &ut.t { x.to_ascii_uppercase() } else { String::new() };
                    return Err(syntax(format!("{} {} is one unit: write {} {}, or LAST n {}", up, uw, up, uw.trim_end_matches('S'), uw), ut.at, ut.len).suggest(format!("LAST 3 {}", uw)));
                }
                if u == Unit::Day {
                    return Err(syntax(format!("{} DAY is written as a date: TODAY, TODAY - 1, or LAST n DAYS", up), ut.at, ut.len).suggest("= TODAY").suggest("= TODAY - 1"));
                }
                Ok(if up == "THIS" { Period::This(u) } else { Period::Last(u) })
            }
            "MONTH" | "YEAR" => {
                let o = match self.next() {
                    Some(Tok { t: T::Str(s), .. }) => Operand::Str(s),
                    Some(Tok { t: T::Param(p), .. }) => Operand::Param(p),
                    Some(Tok { t: T::Num(n), .. }) if up == "YEAR" => Operand::Num(n),
                    Some(x) => {
                        return Err(syntax(
                            if up == "MONTH" { "MONTH takes the year and month in quotes, IN MONTH \"2026-04\": a month without its year is not understood" } else { "YEAR takes a year, IN YEAR 2026" },
                            x.at,
                            x.len,
                        ))
                    }
                    None => return Err(syntax(if up == "MONTH" { "MONTH takes the year and month in quotes, IN MONTH \"2026-04\"" } else { "YEAR takes a year, IN YEAR 2026" }, self.end_at(), 0)),
                };
                Ok(if up == "MONTH" { Period::Month(o) } else { Period::Year(o) })
            }
            _ => unreachable!(),
        }
    }

    /// The right side of a comparison: a value, or another field of the record (`WHERE shipped_qty < ordered_qty`,
    /// `amount > buyer.credit_limit`), with ANY / EVERY / NO in front of it when it holds several values.
    fn parse_cmp_rhs(&mut self, equality: bool) -> QResult<Operand> {
        let Some(Tok { t: T::Word(w), at, len }) = self.peek().cloned() else { return self.parse_operand(equality) };
        let up = w.to_ascii_uppercase();
        let mut quant = None;
        let mut skip = 0;
        if matches!(up.as_str(), "ANY" | "EVERY" | "NO") && matches!(self.peek_at(1), Some(Tok { t: T::Word(_), .. })) {
            quant = Some(match up.as_str() {
                "ANY" => Quant::Any,
                "EVERY" => Quant::Every,
                _ => Quant::No,
            });
            skip = 1;
        }
        let name_tok = if skip == 1 { self.peek_at(1).cloned() } else { Some(Tok { t: T::Word(w.clone()), at, len }) };
        let Some(Tok { t: T::Word(name), .. }) = name_tok else { return self.parse_operand(equality) };
        let nu = name.to_ascii_uppercase();
        let literal_word = matches!(nu.as_str(), "TODAY" | "NOW" | "TRUE" | "FALSE");
        let digit_first = name.chars().next().is_some_and(|c| c.is_ascii_digit());
        if literal_word || digit_first || self.removed_error(&nu, at, len).is_some() || (skip == 0 && matches!(nu.as_str(), "AND" | "OR")) {
            return self.parse_operand(equality);
        }
        if skip == 0 && matches!(nu.as_str(), "ANY" | "EVERY" | "NO") {
            return Err(syntax(format!("{} on the right of a comparison is followed by the field: a < {} b", nu, nu), at, len));
        }
        self.i += skip;
        let p = self.parse_path()?;
        Ok(Operand::Field(p, quant))
    }

    fn parse_operand(&mut self, equality: bool) -> QResult<Operand> {
        let Some(t) = self.next() else { return Err(syntax("a value is expected here", self.end_at(), 0)) };
        match t.t {
            T::Str(s) => {
                if equality {
                    if s.contains("...") || s.contains("[]") {
                        let like = s.replace("...", "%");
                        return Err(QueryError::new("query.wildcard_in_equals", "a wildcard inside = was SD's pattern syntax; WebMV compares exactly and has LIKE for patterns".into())
                            .at(t.at, t.len)
                            .suggest(format!("LIKE \"{}\"", like)));
                    }
                    if s.is_empty() {
                        return Err(syntax("an empty value is tested with IS EMPTY, not = \"\"", t.at, t.len).suggest("IS EMPTY"));
                    }
                }
                Ok(Operand::Str(s))
            }
            T::Num(n) => Ok(Operand::Num(n)),
            T::Minus => match self.next() {
                Some(Tok { t: T::Num(n), .. }) => Ok(Operand::Num(format!("-{}", n))),
                Some(x) => Err(syntax("a number follows the minus sign", x.at, x.len)),
                None => Err(syntax("a number follows the minus sign", self.end_at(), 0)),
            },
            T::Param(p) => Ok(Operand::Param(p)),
            T::Word(w) => {
                let up = w.to_ascii_uppercase();
                match up.as_str() {
                    "TODAY" => {
                        const SHAPE: &str = "TODAY plus or minus a whole number: of days, or of WEEKS, MONTHS or YEARS";
                        let mut days = 0i64;
                        let mut months = 0i64;
                        if let Some(Tok { t: sign @ (T::Plus | T::Minus), .. }) = self.peek().cloned() {
                            self.i += 1;
                            match self.next() {
                                Some(Tok { t: T::Num(n), at, len }) => {
                                    let d: i64 = n.parse().map_err(|_| syntax(SHAPE, at, len))?;
                                    let d = if sign == T::Minus { -d } else { d };
                                    let unit = match self.peek() {
                                        Some(Tok { t: T::Word(w), .. }) => unit_word(w),
                                        _ => None,
                                    };
                                    let big = || syntax("that many units is out of range", at, len);
                                    match unit {
                                        None | Some((Unit::Day, _)) => days = d,
                                        Some((u, _)) => {
                                            match u {
                                                Unit::Week => days = d.checked_mul(7).ok_or_else(big)?,
                                                Unit::Month => months = d,
                                                Unit::Quarter => months = d.checked_mul(3).ok_or_else(big)?,
                                                _ => months = d.checked_mul(12).ok_or_else(big)?,
                                            }
                                        }
                                    }
                                    if unit.is_some() {
                                        self.i += 1;
                                    }
                                }
                                Some(x) => return Err(syntax(SHAPE, x.at, x.len)),
                                None => return Err(syntax(SHAPE, self.end_at(), 0)),
                            }
                        }
                        Ok(if months != 0 { Operand::TodayMonths(months) } else { Operand::Today(days) })
                    }
                    "NOW" => Ok(Operand::Now),
                    "TRUE" => Ok(Operand::Bool(true)),
                    "FALSE" => Ok(Operand::Bool(false)),
                    _ => {
                        if let Some(e) = self.removed_error(&up, t.at, t.len) {
                            return Err(e);
                        }
                        let first_digit = w.chars().next().is_some_and(|c| c.is_ascii_digit());
                        if first_digit {
                            Err(QueryError::new("query.ambiguous_date", format!("{} is not a quoted value: dates and times are written in quotes, as ISO text", w)).at(t.at, t.len).suggest("\"2026-11-23\"").suggest("TODAY - 30"))
                        } else {
                            Err(QueryError::new("query.unknown_word", format!("{} is not a value: text values are quoted (\"{}\"); another field is named only on the right of = <> < <= > >=", w, w)).at(t.at, t.len).suggest(format!("\"{}\"", w)))
                        }
                    }
                }
            }
            _ => Err(syntax("a value is expected here", t.at, t.len)),
        }
    }
}

/// A condition written alone (a form's `where` or a rule's `when`, `where_fixed`, a bulk plan's or an MCP tool's condition): the query
/// `LIST file WHERE text`, read as a stored condition (a list or a group's column is compared with ANY, EVERY or NO written out).  A position in an
/// error names the condition's own text.
pub fn parse_condition(file: &str, text: &str) -> QResult<Query> {
    let prefix = format!("LIST {} WHERE ", file);
    let src = format!("{}{}", prefix, text);
    let shift = |mut e: QueryError| {
        e.pos = e.pos.map(|(at, len)| (at.saturating_sub(prefix.len()), len));
        e
    };
    let mut q = parse(&src).map_err(shift)?;
    if !q.columns.is_empty() || !q.sort.is_empty() || !q.per.is_empty() || !q.when.is_empty() || !q.break_on.is_empty() || q.limit.is_some() || q.using.is_some() || q.to.is_some() || q.ids.is_some() || q.no_detail || q.no_id {
        return Err(QueryError::new("query.syntax", "this is a condition: it has no columns, order, limit or other clause of a sentence".into()));
    }
    q.explicit_lists = true;
    Ok(q)
}

/// The binding the converter gives a relationship when it writes `any(... for x in rel)`: the singular of its last name (`line` for
/// `lines`), in the case the name is written in; `x` when there is no plural to take off.
pub fn default_binding(rel: &str) -> String {
    let last = rel.rsplit('.').next().unwrap_or(rel);
    let lower = last.to_ascii_lowercase();
    let single = if let Some(s) = lower.strip_suffix("ies") {
        format!("{}y", s)
    } else if let Some(s) = lower.strip_suffix('s') {
        s.to_string()
    } else {
        String::new()
    };
    if single.is_empty() || single == lower {
        return if last.chars().any(|c| c.is_ascii_lowercase()) { "x".into() } else { "X".into() };
    }
    if last.chars().any(|c| c.is_ascii_lowercase()) {
        single
    } else {
        single.to_ascii_uppercase()
    }
}

/// Parses one sentence into the query tree.  The words of the language before the interface step are refused, each naming the new one
/// (`query.removed_keyword`).
pub fn parse(src: &str) -> QResult<Query> {
    let toks = lex(src)?;
    let mut p = Parser { src, toks, i: 0, in_when: false, legacy: false, binder: None, edits: Vec::new(), notes: Vec::new(), old: false, scope: Vec::new(), binds: Vec::new(), depth: 0 };
    p.parse()
}

/// Reads a sentence written before the interface step, so that the converter can write it in the new words.  A sentence already in
/// the new words reads the same way, with no edits and `old` false.
pub fn parse_legacy(src: &str, binder: Option<Binder>) -> QResult<Legacy> {
    let toks = lex(src)?;
    let mut p = Parser { src, toks, i: 0, in_when: false, legacy: true, binder, edits: Vec::new(), notes: Vec::new(), old: false, scope: Vec::new(), binds: Vec::new(), depth: 0 };
    let query = p.parse()?;
    Ok(Legacy { query, edits: p.edits, notes: p.notes, old: p.old })
}
