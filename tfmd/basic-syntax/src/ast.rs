// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The syntax tree.  Names are folded to lower case (SD folds case; the formatter writes lower case).
//! Two wrapper types make tree equality mean "same program": [`Span`] and [`Layout`] always compare
//! equal, so a tree re-parsed from formatted text equals the original even though positions, quote
//! characters and blank lines differ.

/// A source range: byte offsets plus the 1-based line and character column of the start.
#[derive(Clone, Copy, Debug, Default)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub line: u32,
    pub col: u32,
}

impl PartialEq for Span {
    fn eq(&self, _: &Span) -> bool {
        true
    }
}
impl Eq for Span {}

impl Span {
    pub fn join(self, other: Span) -> Span {
        if other.line == 0 {
            return self;
        }
        if self.line == 0 {
            return other;
        }
        let first = if other.start < self.start { other } else { self };
        Span { start: self.start.min(other.start), end: self.end.max(other.end), line: first.line, col: first.col }
    }
}

/// A layout-only detail (blank lines, quote character, inline form): ignored by equality.
#[derive(Clone, Copy, Debug, Default)]
pub struct Layout<T>(pub T);

impl<T> PartialEq for Layout<T> {
    fn eq(&self, _: &Layout<T>) -> bool {
        true
    }
}
impl<T> Eq for Layout<T> {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BinOp {
    Pow,
    Mul,
    Div,
    IDiv,
    Add,
    Sub,
    Cat,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    ICaseEq,
    Match,
    And,
    Or,
    AndAlso,
    OrElse,
}

impl BinOp {
    /// The canonical spelling the formatter writes.
    pub fn text(self) -> &'static str {
        match self {
            BinOp::Pow => "**",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::IDiv => "//",
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Cat => ":",
            BinOp::Eq => "=",
            BinOp::Ne => "<>",
            BinOp::Lt => "<",
            BinOp::Gt => ">",
            BinOp::Le => "<=",
            BinOp::Ge => ">=",
            BinOp::ICaseEq => "~=",
            BinOp::Match => "matches",
            BinOp::And => "and",
            BinOp::Or => "or",
            BinOp::AndAlso => "andalso",
            BinOp::OrElse => "orelse",
        }
    }
    /// Precedence level as in the language description (0 tightest).
    pub fn level(self) -> u8 {
        match self {
            BinOp::Pow => 1,
            BinOp::Mul | BinOp::Div | BinOp::IDiv => 2,
            BinOp::Add | BinOp::Sub => 3,
            BinOp::Cat => 5,
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge | BinOp::ICaseEq | BinOp::Match => 6,
            BinOp::And | BinOp::Or | BinOp::AndAlso | BinOp::OrElse => 7,
        }
    }
    pub fn is_logic(self) -> bool {
        self.level() == 7
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Plus,
    Not,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Num(String, Span),
    /// Text without delimiters; the delimiter is layout.
    Str(String, Layout<char>, Span),
    Name(String, Span),
    /// `@fm`, `@true` ... (name without the `@`).
    At(String, Span),
    /// `@(col, row)`.
    AtCall(Vec<Expr>, Span),
    /// `name(args)`: a function call, a matrix element, or `@var(args)` (name starts with `@`).
    Call(String, Vec<Expr>, Span),
    /// `x<f, v, s>`.
    Field(Box<Expr>, Vec<Expr>, Span),
    /// `REC<FILE::FIELD>`.
    Catalog { rec: Box<Expr>, file: String, field: String, span: Span },
    /// `x[s, l]`, `x[n]`, `x[d, i, n]`.
    Substr(Box<Expr>, Vec<Expr>, Span),
    /// A bare `*` inside a substring list (`x[',', 2, *]`).
    Star(Span),
    /// `c{name}` data collection element.
    Coll(Box<Expr>, Vec<Expr>, Span),
    /// `x..name` or `x..name(args)`: the function `name(x, args)` written as a member (a property or operation of the value).
    Member(Box<Expr>, String, Option<Vec<Expr>>, Span),
    /// `o->member` or `o->method(args)`: the arrow of the old object syntax.  It still PARSES (so an old program is read, formatted and
    /// converted) and the checker refuses it, naming `..` and `.` (names stage 1).
    Arrow(Box<Expr>, String, Option<Vec<Expr>>, Span),
    /// `x.name`: the DATA the value holds (a field, a ref followed, a group's column, a collection's key, `order.id`).  `Some(args)` is
    /// the refused form `x.name(args)` (a function after one dot), kept so the checker can say `x..name(args)`.
    Dot(Box<Expr>, String, Option<Vec<Expr>>, Span),
    Unary(UnOp, Box<Expr>, Span),
    Binary(BinOp, Box<Expr>, Box<Expr>, Span),
    /// A value followed directly by a format string, bracket or name.
    Format(Box<Expr>, Box<Expr>, Span),
    IfExpr(Box<Expr>, Box<Expr>, Box<Expr>, Span),
    Paren(Box<Expr>, Span),
    /// `mat name`.
    Mat(String, Span),
    /// `{field}`: a dictionary field of the current record (after `$dict`).
    DictField(String, Span),
    /// `$'text {expr} text'`: an interpolated string (the delimiter is layout).
    Interp(Vec<InterpPart>, Layout<char>, Span),
    /// `[a, b, c]`: a list literal.
    ListLit(Vec<Expr>, Span),
    /// `COLLECTION { name: expr, ... }`: a collection literal (keys as written, lower case for names).
    CollLit(Vec<(String, Expr)>, Span),
    /// `a BETWEEN low AND high` (both ends included); `a NOT BETWEEN ...` when `negated`.
    Between { value: Box<Expr>, low: Box<Expr>, high: Box<Expr>, negated: bool, span: Span },
    /// `x is invalid`, `x is empty`, `x is not invalid` ...: a test of the value itself (`what` is `invalid` or `empty`).
    Is { value: Box<Expr>, what: String, negated: bool, span: Span },
    /// `a IN (x, y, z)`, `a IN list`; `a NOT IN ...` when `negated`.  A single item may be a list value or a dynamic array.
    In { value: Box<Expr>, items: Vec<Expr>, negated: bool, span: Span },
    /// The one argument of `sum` / `any` / `every` / `no` (value shape: `EXPR for NAME in COLL [where FILTER]`) and of `count` /
    /// `select` / `any` ... (filter shape: `NAME in COLL where FILTER`, `value` None).  `NAME` is bound only inside the brackets.
    Over { value: Option<Box<Expr>>, var: String, var_span: Span, coll: Box<Expr>, filter: Option<Box<Expr>>, span: Span },
    /// `any a.tags = 'red'`, `every o.lines.qty > 0`, `no ...`: the quantifier prefix on ONE comparison of a list or a column.
    Quant { word: String, cmp: Box<Expr>, span: Span },
    /// `x like 'A%'`, `x matches regex 'a+'` (and their `not` forms).
    Like { value: Box<Expr>, pattern: Box<Expr>, regex: bool, negated: bool, span: Span },
    /// Placeholder after a parse error.
    Error(Span),
}

/// One piece of an interpolated string.
#[derive(Clone, Debug, PartialEq)]
pub enum InterpPart {
    /// Literal text (braces already unescaped).
    Text(String),
    Expr(Expr),
}

impl Expr {
    /// A chain of plain names read as one dotted word (`status.paid`: an enum member), or None when any link is not a name.
    pub fn dotted_name(&self) -> Option<String> {
        match self {
            Expr::Name(n, _) => Some(n.clone()),
            Expr::Dot(b, m, None, _) => b.dotted_name().map(|b| format!("{}.{}", b, m.to_ascii_lowercase())),
            _ => None,
        }
    }

    pub fn span(&self) -> Span {
        match self {
            Expr::Num(_, s)
            | Expr::Str(_, _, s)
            | Expr::Name(_, s)
            | Expr::At(_, s)
            | Expr::AtCall(_, s)
            | Expr::Call(_, _, s)
            | Expr::Field(_, _, s)
            | Expr::Substr(_, _, s)
            | Expr::Star(s)
            | Expr::Coll(_, _, s)
            | Expr::Member(_, _, _, s)
            | Expr::Arrow(_, _, _, s)
            | Expr::Dot(_, _, _, s)
            | Expr::Unary(_, _, s)
            | Expr::Binary(_, _, _, s)
            | Expr::Format(_, _, s)
            | Expr::IfExpr(_, _, _, s)
            | Expr::Paren(_, s)
            | Expr::Mat(_, s)
            | Expr::DictField(_, s)
            | Expr::Interp(_, _, s)
            | Expr::ListLit(_, s)
            | Expr::CollLit(_, s)
            | Expr::Error(s) => *s,
            Expr::Catalog { span, .. }
            | Expr::Between { span, .. }
            | Expr::In { span, .. }
            | Expr::Is { span, .. }
            | Expr::Over { span, .. }
            | Expr::Quant { span, .. }
            | Expr::Like { span, .. } => *span,
        }
    }

    /// Direct sub-expressions.
    pub fn children(&self) -> Vec<&Expr> {
        match self {
            Expr::AtCall(a, _) | Expr::Call(_, a, _) => a.iter().collect(),
            Expr::Field(b, a, _) | Expr::Substr(b, a, _) | Expr::Coll(b, a, _) => {
                let mut v = vec![&**b];
                v.extend(a.iter());
                v
            }
            Expr::Catalog { rec, .. } => vec![&**rec],
            Expr::Member(b, _, a, _) | Expr::Dot(b, _, a, _) | Expr::Arrow(b, _, a, _) => {
                let mut v = vec![&**b];
                if let Some(a) = a {
                    v.extend(a.iter());
                }
                v
            }
            Expr::Unary(_, e, _) | Expr::Paren(e, _) => vec![&**e],
            Expr::Binary(_, a, b, _) | Expr::Format(a, b, _) => vec![&**a, &**b],
            Expr::IfExpr(a, b, c, _) => vec![&**a, &**b, &**c],
            Expr::Interp(parts, _, _) => parts
                .iter()
                .filter_map(|p| match p {
                    InterpPart::Expr(e) => Some(e),
                    InterpPart::Text(_) => None,
                })
                .collect(),
            Expr::ListLit(a, _) => a.iter().collect(),
            Expr::CollLit(a, _) => a.iter().map(|(_, e)| e).collect(),
            Expr::Between { value, low, high, .. } => vec![&**value, &**low, &**high],
            Expr::Is { value, .. } => vec![&**value],
            Expr::Over { value, coll, filter, .. } => {
                let mut v: Vec<&Expr> = Vec::new();
                if let Some(x) = value {
                    v.push(&**x);
                }
                v.push(&**coll);
                if let Some(f) = filter {
                    v.push(&**f);
                }
                v
            }
            Expr::Quant { cmp, .. } => vec![&**cmp],
            Expr::Like { value, pattern, .. } => vec![&**value, &**pattern],
            Expr::In { value, items, .. } => {
                let mut v = vec![&**value];
                v.extend(items.iter());
                v
            }
            _ => Vec::new(),
        }
    }

    /// The tree with every parenthesis removed: two expressions with equal stripped trees mean the
    /// same thing only when the parentheses were redundant, so this is used to compare a fixed source
    /// with the original where the fixer added parentheses that restate the language's own grouping.
    pub fn strip_parens(&self) -> Expr {
        match self {
            Expr::Paren(e, _) => e.strip_parens(),
            Expr::AtCall(a, s) => Expr::AtCall(a.iter().map(|x| x.strip_parens()).collect(), *s),
            Expr::Call(n, a, s) => Expr::Call(n.clone(), a.iter().map(|x| x.strip_parens()).collect(), *s),
            Expr::Field(b, a, s) => Expr::Field(Box::new(b.strip_parens()), a.iter().map(|x| x.strip_parens()).collect(), *s),
            Expr::Substr(b, a, s) => Expr::Substr(Box::new(b.strip_parens()), a.iter().map(|x| x.strip_parens()).collect(), *s),
            Expr::Coll(b, a, s) => Expr::Coll(Box::new(b.strip_parens()), a.iter().map(|x| x.strip_parens()).collect(), *s),
            Expr::Catalog { rec, file, field, span } => {
                Expr::Catalog { rec: Box::new(rec.strip_parens()), file: file.clone(), field: field.clone(), span: *span }
            }
            Expr::Member(b, m, a, s) => {
                Expr::Member(Box::new(b.strip_parens()), m.clone(), a.as_ref().map(|a| a.iter().map(|x| x.strip_parens()).collect()), *s)
            }
            Expr::Dot(b, m, a, s) => {
                Expr::Dot(Box::new(b.strip_parens()), m.clone(), a.as_ref().map(|a| a.iter().map(|x| x.strip_parens()).collect()), *s)
            }
            Expr::Arrow(b, m, a, s) => {
                Expr::Arrow(Box::new(b.strip_parens()), m.clone(), a.as_ref().map(|a| a.iter().map(|x| x.strip_parens()).collect()), *s)
            }
            Expr::Unary(o, e, s) => Expr::Unary(*o, Box::new(e.strip_parens()), *s),
            Expr::Binary(o, a, b, s) => Expr::Binary(*o, Box::new(a.strip_parens()), Box::new(b.strip_parens()), *s),
            Expr::Format(a, b, s) => Expr::Format(Box::new(a.strip_parens()), Box::new(b.strip_parens()), *s),
            Expr::IfExpr(a, b, c, s) => {
                Expr::IfExpr(Box::new(a.strip_parens()), Box::new(b.strip_parens()), Box::new(c.strip_parens()), *s)
            }
            Expr::Interp(parts, d, s) => Expr::Interp(
                parts
                    .iter()
                    .map(|p| match p {
                        InterpPart::Text(t) => InterpPart::Text(t.clone()),
                        InterpPart::Expr(e) => InterpPart::Expr(e.strip_parens()),
                    })
                    .collect(),
                *d,
                *s,
            ),
            Expr::ListLit(a, s) => Expr::ListLit(a.iter().map(|x| x.strip_parens()).collect(), *s),
            Expr::CollLit(a, s) => Expr::CollLit(a.iter().map(|(k, x)| (k.clone(), x.strip_parens())).collect(), *s),
            Expr::Is { value, what, negated, span } => Expr::Is { value: Box::new(value.strip_parens()), what: what.clone(), negated: *negated, span: *span },
            Expr::Over { value, var, var_span, coll, filter, span } => Expr::Over {
                value: value.as_ref().map(|x| Box::new(x.strip_parens())),
                var: var.clone(),
                var_span: *var_span,
                coll: Box::new(coll.strip_parens()),
                filter: filter.as_ref().map(|x| Box::new(x.strip_parens())),
                span: *span,
            },
            Expr::Quant { word, cmp, span } => Expr::Quant { word: word.clone(), cmp: Box::new(cmp.strip_parens()), span: *span },
            Expr::Like { value, pattern, regex, negated, span } => {
                Expr::Like { value: Box::new(value.strip_parens()), pattern: Box::new(pattern.strip_parens()), regex: *regex, negated: *negated, span: *span }
            }
            Expr::Between { value, low, high, negated, span } => Expr::Between {
                value: Box::new(value.strip_parens()),
                low: Box::new(low.strip_parens()),
                high: Box::new(high.strip_parens()),
                negated: *negated,
                span: *span,
            },
            Expr::In { value, items, negated, span } => {
                Expr::In { value: Box::new(value.strip_parens()), items: items.iter().map(|x| x.strip_parens()).collect(), negated: *negated, span: *span }
            }
            other => other.clone(),
        }
    }
}

/// One piece of a statement after its verb.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Expr(Expr),
    /// A clause keyword (`from`, `to`, `capturing` ...), lower case.
    Kw(String),
    Comma,
    /// A trailing `:` (suppress the line ending, keep the cursor).
    Colon,
    /// A statement used as a loop condition (`loop while readnext id do`).
    Stmt(Box<Stmt>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClauseKind {
    Then,
    Else,
    Locked,
    OnError,
}

impl ClauseKind {
    pub fn text(self) -> &'static str {
        match self {
            ClauseKind::Then => "then",
            ClauseKind::Else => "else",
            ClauseKind::Locked => "locked",
            ClauseKind::OnError => "on error",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clause {
    pub kind: ClauseKind,
    pub body: Vec<Stmt>,
    /// True when the source wrote the body on the clause's own line (not a block closed by `end`).
    pub inline: Layout<bool>,
    /// How a block clause was closed in the source: 0 a bare `end`, 1 `end if`, 2 by the `else` that follows (no closer of its own).
    pub closer: Layout<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub is_mat: bool,
    pub name: String,
    pub default: Option<Expr>,
    /// API signature type (`TEXT`, `NUMBER` ...), lower case.
    pub ty: Option<String>,
    /// `in`, `out` or `inout`.
    pub dir: Option<String>,
    /// `byval` or `byref` as written (None: the old rule, by reference for a variable).
    pub by: Option<String>,
}

/// One test of a `CASE` line.
#[derive(Clone, Debug, PartialEq)]
pub enum CaseTest {
    /// Bare `BEGIN CASE`: a boolean expression.
    Bool(Expr),
    /// `BEGIN CASE expr`: equal to the value.
    Value(Expr),
    /// `lo TO hi`, both ends included.
    Range(Expr, Expr),
    /// `IS > value` (any comparison operator).
    Is(BinOp, Expr),
    /// `CASE ELSE`.
    Else,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CaseArm {
    pub tests: Vec<CaseTest>,
    pub body: Vec<Stmt>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Catch {
    pub items: Vec<Item>,
    pub body: Vec<Stmt>,
    /// The `catch` word (layout: ignored by equality).
    pub span: Layout<Span>,
}

impl Catch {
    /// The variable the caught error goes into: `catch 'record.missing' as err` gives `err`.
    pub fn var(&self) -> Option<&str> {
        let mut after_as = false;
        for it in &self.items {
            match it {
                Item::Kw(k) if k == "as" => after_as = true,
                Item::Expr(Expr::Name(n, _)) if after_as => return Some(n),
                _ => {}
            }
        }
        None
    }

    /// The error codes the clause names (before `as`), each with whether it was written as a quoted text.
    pub fn codes(&self) -> Vec<(String, bool)> {
        let mut out = Vec::new();
        for it in &self.items {
            match it {
                Item::Kw(k) if k == "as" => break,
                Item::Expr(Expr::Str(t, _, _)) => out.push((t.clone(), true)),
                Item::Expr(e) => {
                    if let Some(n) = e.dotted_name() {
                        out.push((n, false));
                    }
                }
                _ => {}
            }
        }
        out
    }
}

/// One member of an `ENUM`; `notes` are the comments (marker, text) written before it.
#[derive(Clone, Debug, PartialEq)]
pub struct EnumMember {
    pub name: String,
    pub value: Option<Expr>,
    pub notes: Vec<(String, String)>,
}

/// One name of a `LOCAL` statement.
#[derive(Clone, Debug, PartialEq)]
pub struct LocalDecl {
    pub name: String,
    /// `AS INTEGER`, `AS DECIMAL(2)` ... lower case.
    pub ty: Option<String>,
    pub init: Option<Expr>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
    /// One or more blank lines preceded this statement.
    pub blank_before: Layout<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StmtKind {
    /// A comment (`*`, `!` or `rem` marker, then the text).  `trailing` = ended a line that held a statement.
    Comment { marker: String, text: String, trailing: bool },
    /// A label (`done:` or `10:`), written alone; the statement it labels follows.
    Label(String),
    /// `$include syscom keys.h`: name without `$`, raw argument text.
    Directive { name: String, args: String },
    Assign { target: Expr, op: String, value: Expr },
    /// A method call used as a statement: `o->add(1)`.
    ExprStmt(Expr),
    /// Every statement made of a verb, its items and its clauses.
    Generic { verb: String, items: Vec<Item>, clauses: Vec<Clause> },
    /// `for`, `loop`, `begin transaction`, `class`: header items, body, and the closing items
    /// (`next i` carries `i`).
    Block { verb: String, items: Vec<Item>, body: Vec<Stmt>, closer: Vec<Item> },
    /// `subject` is the expression of `BEGIN CASE expr` (value cases); None for the bare, boolean form.
    Case { subject: Option<Expr>, leading: Vec<Stmt>, arms: Vec<CaseArm> },
    /// `finally` runs on every way out of the block.
    Try { body: Vec<Stmt>, catches: Vec<Catch>, finally: Option<Vec<Stmt>> },
    /// `LOCAL a, b = 0, c AS INTEGER`.
    Local { decls: Vec<LocalDecl> },
    /// `ENUM name ... END ENUM`: members in order, each with an optional value.
    Enum { name: String, members: Vec<EnumMember>, tail: Vec<(String, String)> },
    /// `CONST name = constant-expression`.
    Const { name: String, value: Expr },
    /// `program`, `subroutine`, `function`, `test`: the program's first statement.
    Header { kind: String, name: String, params: Vec<Param>, flags: Vec<String> },
    /// A local routine or a class member, with its own body closed by `end`.
    Routine { prefix: Vec<String>, kind: String, name: String, params: Vec<Param>, flags: Vec<String>, body: Vec<Stmt> },
    Common { name: Option<String>, vars: Vec<Expr>, lifetime: Option<String> },
    /// Text the parser could not read, kept so the tree covers the whole file.
    Error { text: String },
}

/// A parsed file.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub body: Vec<Stmt>,
}

/// A syntax error the parser recovered from.
#[derive(Clone, Debug, PartialEq)]
pub struct ParseError {
    pub code: &'static str,
    pub span: Span,
    pub message: String,
}

/// A replacement of `start..end` (byte offsets of the source) by `replacement`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub start: usize,
    pub end: usize,
    pub replacement: String,
}

/// An old spelling the reader recognised and the language no longer has (batch 2a): the checker turns each
/// into a compile error that names the replacement, and `tfmd basic convert` applies `edits` when there are any.
#[derive(Clone, Debug, PartialEq)]
pub struct Removed {
    pub code: &'static str,
    pub span: Span,
    pub message: String,
    /// The mechanical rewrite (empty when only a person can decide).
    pub edits: Vec<TextEdit>,
    /// Why there is no rewrite, when there is none.
    pub why_not: Option<String>,
    /// A warning instead of an error (a `//` that used to be a division).
    pub warning: bool,
}

/// The parts of the header of `for each VAR in SOURCE [where C] [by K [desc], ...] [delimiter D]` (names stage 3).
pub struct EachParts<'a> {
    pub var: &'a Expr,
    pub src: &'a Expr,
    pub filter: Option<&'a Expr>,
    pub keys: Vec<(&'a Expr, bool)>,
    /// For each key (the same order as `keys`): `natural` was written, so its digit runs compare by value.
    pub natural: Vec<bool>,
    pub delim: Option<&'a Expr>,
}

/// The header of a one-variable `for each` (None for `for each key, value in ...` and anything unreadable).
pub fn each_parts(items: &[Item]) -> Option<EachParts<'_>> {
    #[derive(PartialEq, Clone, Copy)]
    enum S {
        Var,
        Src,
        Where,
        By,
        Delim,
    }
    let mut s = S::Var;
    let mut vars: Vec<&Expr> = Vec::new();
    let (mut src, mut filter, mut delim): (Option<&Expr>, Option<&Expr>, Option<&Expr>) = (None, None, None);
    let mut keys: Vec<(&Expr, bool)> = Vec::new();
    let mut natural: Vec<bool> = Vec::new();
    for it in items.iter().skip(1) {
        match it {
            Item::Kw(k) => match k.as_str() {
                "in" => s = S::Src,
                "where" => s = S::Where,
                "by" => s = S::By,
                "delimiter" => s = S::Delim,
                "desc" => {
                    if let Some(l) = keys.last_mut() {
                        l.1 = true;
                    }
                }
                "natural" => {
                    if let Some(l) = natural.last_mut() {
                        *l = true;
                    }
                }
                "asc" => {}
                _ => return None,
            },
            Item::Expr(e) => match s {
                S::Var => vars.push(e),
                S::Src => src = Some(e),
                S::Where => filter = Some(e),
                S::By => {
                    keys.push((e, false));
                    natural.push(false);
                }
                S::Delim => delim = Some(e),
            },
            Item::Comma => {}
            _ => return None,
        }
    }
    if vars.len() != 1 {
        return None;
    }
    Some(EachParts { var: vars[0], src: src?, filter, keys, natural, delim })
}

pub struct Parsed {
    /// Read with `legacy_dots`: every dotted word is one name (an old program).
    pub legacy_dots: bool,
    pub program: Program,
    pub errors: Vec<ParseError>,
    /// Old spellings found while reading (operators, comment forms); the rest are found in the tree by the checker.
    pub removed: Vec<Removed>,
    /// The program uses a closer or a form of the new language (`end if`, `end function`, `shared`, `catch ... as err`).
    pub new_forms: bool,
    /// Refusals the checker reports like reading errors but that never stop a program being read and formatted (a bare `end` of a `read ... else`).
    pub late_errors: Vec<ParseError>,
}
