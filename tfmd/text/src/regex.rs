// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Regular expressions with a linear-time engine (design section 7), written for tfmd.
//!
//! **Design.**  The pattern is parsed to a tree, compiled to a small program (literal, any,
//! class, split, jump, save, assertion, match) and run by a Pike VM: a list of threads is
//! advanced one input character at a time, each thread a program counter with its capture
//! slots; a program counter is added to a list at most once per input position.  There is no
//! backtracking, so matching costs O(pattern size x input length) whatever the pattern - safe
//! on input that arrives from the web.  Threads are kept in priority order, which gives the
//! leftmost-first result of Perl-style engines (greedy and lazy quantifiers behave as there).
//!
//! **Syntax.**  Literals, `.` (any character but newline; `(?s)` includes it), `[...]` and
//! `[^...]` with ranges, `\d \D \w \W \s \S` and `[:alpha:]`-style classes; groups `( )` and
//! `(?: )`; alternation `|`; `* + ? {n} {n,} {n,m}` with a lazy `?` suffix; anchors `^ $ \b \B`;
//! escapes `\n \t \r \f \v \0 \xHH \u{H..}` and escaped punctuation.  Flags `(?i)` case
//! insensitive, `(?s)` dot matches newline, `(?m)` anchors at lines, as `(?ims)` or scoped
//! `(?i:...)`.  Positions are character-based text; the result offsets are byte offsets into
//! the text.  Back-references and look-around are not supported (they need backtracking).

use crate::error::{Error, Result};

const MAX_DEPTH: usize = limits::REGEX_DEPTH;
const MAX_PROGRAM: usize = limits::REGEX_PROGRAM;
const NONE: usize = usize::MAX;

#[derive(Debug, Clone, Copy)]
enum Posix {
    Alpha,
    Digit,
    Alnum,
    Upper,
    Lower,
    Space,
    Punct,
    XDigit,
}

#[derive(Debug, Clone)]
enum Item {
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
    Posix(Posix),
}

#[derive(Debug, Clone)]
struct ClassSet {
    neg: bool,
    items: Vec<Item>,
    icase: bool,
}

#[derive(Debug, Clone)]
enum Node {
    Empty,
    Char(char, bool),
    Any(bool),
    Class(usize),
    Cat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat { node: Box<Node>, min: u32, max: Option<u32>, greedy: bool },
    Group(Box<Node>, usize),
    Bol(bool),
    Eol(bool),
    WordB(bool),
}

#[derive(Debug, Clone)]
enum Inst {
    Char(char),
    CharI(char),
    Any,
    AnyNoNl,
    Class(usize),
    Split(usize, usize),
    Jmp(usize),
    Save(usize),
    Bol(bool),
    Eol(bool),
    WordB(bool),
    Match,
}

fn simple_fold(c: char) -> char {
    let mut u = c.to_uppercase();
    let up = match (u.next(), u.next()) {
        (Some(x), None) => x,
        _ => c,
    };
    let mut l = up.to_lowercase();
    match (l.next(), l.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn item_matches(it: &Item, c: char) -> bool {
    match it {
        Item::Range(a, b) => *a <= c && c <= *b,
        Item::Digit(n) => c.is_ascii_digit() != *n,
        Item::Word(n) => is_word(c) != *n,
        Item::Space(n) => c.is_whitespace() != *n,
        Item::Posix(p) => match p {
            Posix::Alpha => c.is_alphabetic(),
            Posix::Digit => c.is_ascii_digit(),
            Posix::Alnum => c.is_alphanumeric(),
            Posix::Upper => c.is_uppercase(),
            Posix::Lower => c.is_lowercase(),
            Posix::Space => c.is_whitespace(),
            Posix::Punct => c.is_ascii_punctuation(),
            Posix::XDigit => c.is_ascii_hexdigit(),
        },
    }
}

fn class_matches(cs: &ClassSet, c: char) -> bool {
    let any = |x: char| cs.items.iter().any(|it| item_matches(it, x));
    let mut r = any(c);
    if !r && cs.icase {
        r = c.to_lowercase().any(|x| any(x)) || c.to_uppercase().any(|x| any(x));
    }
    r != cs.neg
}

struct Parser {
    c: Vec<char>,
    i: usize,
    ngroups: usize,
    classes: Vec<ClassSet>,
    icase: bool,
    dotall: bool,
    multi: bool,
    depth: usize,
}

fn err<T>(m: &str) -> Result<T> {
    Err(Error::Regex(m.to_string()))
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn parse_alt(&mut self) -> Result<Node> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return err("nesting too deep");
        }
        let mut alts = vec![self.parse_cat()?];
        while self.peek() == Some('|') {
            self.i += 1;
            alts.push(self.parse_cat()?);
        }
        self.depth -= 1;
        Ok(if alts.len() == 1 { alts.pop().unwrap_or(Node::Empty) } else { Node::Alt(alts) })
    }

    fn parse_cat(&mut self) -> Result<Node> {
        let mut v = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == '|' || ch == ')' {
                break;
            }
            v.push(self.parse_repeat()?);
        }
        Ok(match v.len() {
            0 => Node::Empty,
            1 => v.pop().unwrap_or(Node::Empty),
            _ => Node::Cat(v),
        })
    }

    fn parse_number(&mut self) -> Option<u32> {
        let st = self.i;
        let mut n: u32 = 0;
        while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) {
            n = n.saturating_mul(10).saturating_add(d);
            self.i += 1;
        }
        if self.i == st {
            None
        } else {
            Some(n)
        }
    }

    /// Try to read `{n}`, `{n,}` or `{n,m}` at the current `{`; leave the position alone if it is not one.
    fn parse_braces(&mut self) -> Result<Option<(u32, Option<u32>)>> {
        let save = self.i;
        self.i += 1;
        let Some(min) = self.parse_number() else {
            self.i = save;
            return Ok(None);
        };
        let max = if self.peek() == Some(',') {
            self.i += 1;
            self.parse_number()
        } else {
            Some(min)
        };
        if self.peek() != Some('}') {
            self.i = save;
            return Ok(None);
        }
        self.i += 1;
        if let Some(m) = max {
            if m < min {
                return err("repeat range is backwards");
            }
        }
        if min > 10_000 || max.is_some_and(|m| m > 10_000) {
            return err("repeat count too large");
        }
        Ok(Some((min, max)))
    }

    fn parse_repeat(&mut self) -> Result<Node> {
        let first = self.peek();
        if matches!(first, Some('*') | Some('+') | Some('?')) {
            return err("nothing to repeat");
        }
        let atom = self.parse_atom()?;
        let q = match self.peek() {
            Some('*') => {
                self.i += 1;
                Some((0, None))
            }
            Some('+') => {
                self.i += 1;
                Some((1, None))
            }
            Some('?') => {
                self.i += 1;
                Some((0, Some(1)))
            }
            Some('{') => self.parse_braces()?,
            _ => None,
        };
        let Some((min, max)) = q else { return Ok(atom) };
        let mut greedy = true;
        if self.peek() == Some('?') {
            self.i += 1;
            greedy = false;
        }
        if matches!(self.peek(), Some('*') | Some('+') | Some('?')) {
            return err("repeat of a repeat");
        }
        Ok(Node::Repeat { node: Box::new(atom), min, max, greedy })
    }

    fn add_class(&mut self, neg: bool, items: Vec<Item>) -> Node {
        self.classes.push(ClassSet { neg, items, icase: self.icase });
        Node::Class(self.classes.len() - 1)
    }

    fn parse_atom(&mut self) -> Result<Node> {
        let Some(ch) = self.peek() else { return err("unexpected end") };
        self.i += 1;
        match ch {
            '(' => self.parse_group(),
            '[' => self.parse_class(),
            '.' => Ok(Node::Any(self.dotall)),
            '^' => Ok(Node::Bol(self.multi)),
            '$' => Ok(Node::Eol(self.multi)),
            '\\' => self.parse_escape(),
            c => Ok(Node::Char(c, self.icase)),
        }
    }

    fn parse_group(&mut self) -> Result<Node> {
        if self.peek() == Some('?') {
            self.i += 1;
            let saved = (self.icase, self.dotall, self.multi);
            let mut on = true;
            loop {
                let Some(f) = self.peek() else { return err("unterminated group flags") };
                self.i += 1;
                match f {
                    'i' => self.icase = on,
                    's' => self.dotall = on,
                    'm' => self.multi = on,
                    '-' => on = false,
                    ')' => return Ok(Node::Empty),
                    ':' => {
                        let inner = self.parse_alt()?;
                        if self.peek() != Some(')') {
                            return err("missing )");
                        }
                        self.i += 1;
                        (self.icase, self.dotall, self.multi) = saved;
                        return Ok(inner);
                    }
                    _ => return err("unsupported group syntax (no look-around or back-references)"),
                }
            }
        }
        self.ngroups += 1;
        let idx = self.ngroups;
        let inner = self.parse_alt()?;
        if self.peek() != Some(')') {
            return err("missing )");
        }
        self.i += 1;
        Ok(Node::Group(Box::new(inner), idx))
    }

    fn hex(&mut self, n: usize) -> Result<char> {
        let mut v: u32 = 0;
        for _ in 0..n {
            let Some(d) = self.peek().and_then(|c| c.to_digit(16)) else { return err("bad hex escape") };
            v = v * 16 + d;
            self.i += 1;
        }
        char::from_u32(v).ok_or_else(|| Error::Regex("bad code point".into()))
    }

    /// An escape that stands for one character (after the backslash and its letter were read).
    fn simple_escape(&mut self, e: char) -> Result<Option<char>> {
        Ok(Some(match e {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'f' => '\x0c',
            'v' => '\x0b',
            '0' => '\0',
            'x' => self.hex(2)?,
            'u' => {
                if self.peek() != Some('{') {
                    return err("\\u needs {hex}");
                }
                self.i += 1;
                let st = self.i;
                while self.peek().is_some_and(|c| c != '}') {
                    self.i += 1;
                }
                if self.peek() != Some('}') {
                    return err("missing } in \\u{...}");
                }
                let s: String = self.c[st..self.i].iter().collect();
                self.i += 1;
                u32::from_str_radix(&s, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or_else(|| Error::Regex("bad \\u{...}".into()))?
            }
            c if !c.is_ascii_alphanumeric() => c,
            _ => return Ok(None),
        }))
    }

    fn parse_escape(&mut self) -> Result<Node> {
        let Some(e) = self.peek() else { return err("pattern ends with a backslash") };
        self.i += 1;
        match e {
            'd' => Ok(self.add_class(false, vec![Item::Digit(false)])),
            'D' => Ok(self.add_class(false, vec![Item::Digit(true)])),
            'w' => Ok(self.add_class(false, vec![Item::Word(false)])),
            'W' => Ok(self.add_class(false, vec![Item::Word(true)])),
            's' => Ok(self.add_class(false, vec![Item::Space(false)])),
            'S' => Ok(self.add_class(false, vec![Item::Space(true)])),
            'b' => Ok(Node::WordB(false)),
            'B' => Ok(Node::WordB(true)),
            _ => match self.simple_escape(e)? {
                Some(c) => Ok(Node::Char(c, self.icase)),
                None => err("unknown escape"),
            },
        }
    }

    fn parse_class(&mut self) -> Result<Node> {
        let mut neg = false;
        if self.peek() == Some('^') {
            neg = true;
            self.i += 1;
        }
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let Some(c) = self.peek() else { return err("missing ]") };
            if c == ']' && !first {
                self.i += 1;
                break;
            }
            first = false;
            if c == '[' && self.c.get(self.i + 1) == Some(&':') {
                let rest: String = self.c[self.i + 2..].iter().collect();
                if let Some(end) = rest.find(":]") {
                    let name = &rest[..end];
                    let p = match name {
                        "alpha" => Posix::Alpha,
                        "digit" => Posix::Digit,
                        "alnum" => Posix::Alnum,
                        "upper" => Posix::Upper,
                        "lower" => Posix::Lower,
                        "space" => Posix::Space,
                        "punct" => Posix::Punct,
                        "xdigit" => Posix::XDigit,
                        _ => return err("unknown [:class:]"),
                    };
                    items.push(Item::Posix(p));
                    self.i += 2 + name.chars().count() + 2;
                    continue;
                }
            }
            self.i += 1;
            let lo = if c == '\\' {
                let Some(e) = self.peek() else { return err("missing ]") };
                self.i += 1;
                match e {
                    'd' => {
                        items.push(Item::Digit(false));
                        continue;
                    }
                    'D' => {
                        items.push(Item::Digit(true));
                        continue;
                    }
                    'w' => {
                        items.push(Item::Word(false));
                        continue;
                    }
                    'W' => {
                        items.push(Item::Word(true));
                        continue;
                    }
                    's' => {
                        items.push(Item::Space(false));
                        continue;
                    }
                    'S' => {
                        items.push(Item::Space(true));
                        continue;
                    }
                    'b' => '\x08',
                    _ => match self.simple_escape(e)? {
                        Some(x) => x,
                        None => return err("unknown escape in class"),
                    },
                }
            } else {
                c
            };
            if self.peek() == Some('-') && self.c.get(self.i + 1).is_some_and(|&n| n != ']') {
                self.i += 1;
                let h = self.peek().unwrap_or(']');
                self.i += 1;
                let hi = if h == '\\' {
                    let Some(e) = self.peek() else { return err("missing ]") };
                    self.i += 1;
                    match self.simple_escape(e)? {
                        Some(x) => x,
                        None => return err("bad range end"),
                    }
                } else {
                    h
                };
                if hi < lo {
                    return err("class range is backwards");
                }
                items.push(Item::Range(lo, hi));
            } else {
                items.push(Item::Range(lo, lo));
            }
        }
        Ok(self.add_class(neg, items))
    }
}

struct Compiler {
    prog: Vec<Inst>,
}

impl Compiler {
    fn push(&mut self, i: Inst) -> Result<usize> {
        if self.prog.len() >= MAX_PROGRAM {
            return err("pattern too large");
        }
        self.prog.push(i);
        Ok(self.prog.len() - 1)
    }

    fn emit(&mut self, n: &Node) -> Result<()> {
        match n {
            Node::Empty => {}
            Node::Char(c, false) => {
                self.push(Inst::Char(*c))?;
            }
            Node::Char(c, true) => {
                self.push(Inst::CharI(simple_fold(*c)))?;
            }
            Node::Any(dotall) => {
                self.push(if *dotall { Inst::Any } else { Inst::AnyNoNl })?;
            }
            Node::Class(i) => {
                self.push(Inst::Class(*i))?;
            }
            Node::Cat(v) => {
                for x in v {
                    self.emit(x)?;
                }
            }
            Node::Alt(v) => {
                let mut jumps = Vec::new();
                for (k, x) in v.iter().enumerate() {
                    if k + 1 < v.len() {
                        let s = self.push(Inst::Split(0, 0))?;
                        self.emit(x)?;
                        jumps.push(self.push(Inst::Jmp(0))?);
                        let next = self.prog.len();
                        self.prog[s] = Inst::Split(s + 1, next);
                    } else {
                        self.emit(x)?;
                    }
                }
                let end = self.prog.len();
                for j in jumps {
                    self.prog[j] = Inst::Jmp(end);
                }
            }
            Node::Group(x, idx) => {
                self.push(Inst::Save(2 * idx))?;
                self.emit(x)?;
                self.push(Inst::Save(2 * idx + 1))?;
            }
            Node::Bol(m) => {
                self.push(Inst::Bol(*m))?;
            }
            Node::Eol(m) => {
                self.push(Inst::Eol(*m))?;
            }
            Node::WordB(neg) => {
                self.push(Inst::WordB(*neg))?;
            }
            Node::Repeat { node, min, max, greedy } => {
                for _ in 0..*min {
                    self.emit(node)?;
                }
                match max {
                    None => {
                        let l1 = self.push(Inst::Split(0, 0))?;
                        self.emit(node)?;
                        self.push(Inst::Jmp(l1))?;
                        let l3 = self.prog.len();
                        self.prog[l1] = if *greedy { Inst::Split(l1 + 1, l3) } else { Inst::Split(l3, l1 + 1) };
                    }
                    Some(m) if *m > *min => {
                        let mut splits = Vec::new();
                        for _ in *min..*m {
                            splits.push(self.push(Inst::Split(0, 0))?);
                            self.emit(node)?;
                        }
                        let end = self.prog.len();
                        for s in splits {
                            self.prog[s] = if *greedy { Inst::Split(s + 1, end) } else { Inst::Split(end, s + 1) };
                        }
                    }
                    Some(_) => {}
                }
            }
        }
        Ok(())
    }
}

/// A compiled regular expression.
#[derive(Debug, Clone)]
pub struct Regex {
    prog: Vec<Inst>,
    classes: Vec<ClassSet>,
    ngroups: usize,
}

enum Job {
    Pc(usize),
    Restore(usize, usize),
}

struct Threads {
    dense: Vec<(usize, Vec<usize>)>,
    seen: Vec<u32>,
    gen: u32,
}

impl Threads {
    fn new(n: usize) -> Threads {
        Threads { dense: Vec::new(), seen: vec![0; n], gen: 1 }
    }
    fn clear(&mut self) {
        self.dense.clear();
        self.gen += 1;
    }
}

fn prev_char(t: &str, pos: usize) -> Option<char> {
    t[..pos].chars().next_back()
}
fn next_char(t: &str, pos: usize) -> Option<char> {
    t[pos..].chars().next()
}

impl Regex {
    pub fn new(pattern: &str) -> Result<Regex> {
        let mut p = Parser {
            c: pattern.chars().collect(),
            i: 0,
            ngroups: 0,
            classes: Vec::new(),
            icase: false,
            dotall: false,
            multi: false,
            depth: 0,
        };
        let tree = p.parse_alt()?;
        if p.i < p.c.len() {
            return err("unmatched )");
        }
        let mut c = Compiler { prog: Vec::new() };
        c.push(Inst::Save(0))?;
        c.emit(&tree)?;
        c.push(Inst::Save(1))?;
        c.push(Inst::Match)?;
        Ok(Regex { prog: c.prog, classes: p.classes, ngroups: p.ngroups })
    }

    /// Number of capture groups (not counting the whole match).
    pub fn group_count(&self) -> usize {
        self.ngroups
    }

    fn add_thread(&self, list: &mut Threads, pc0: usize, pos: usize, text: &str, caps: &mut Vec<usize>) {
        let mut stack = vec![Job::Pc(pc0)];
        while let Some(job) = stack.pop() {
            match job {
                Job::Restore(slot, old) => caps[slot] = old,
                Job::Pc(pc) => {
                    if list.seen[pc] == list.gen {
                        continue;
                    }
                    list.seen[pc] = list.gen;
                    match &self.prog[pc] {
                        Inst::Jmp(x) => stack.push(Job::Pc(*x)),
                        Inst::Split(x, y) => {
                            stack.push(Job::Pc(*y));
                            stack.push(Job::Pc(*x));
                        }
                        Inst::Save(n) => {
                            if *n < caps.len() {
                                stack.push(Job::Restore(*n, caps[*n]));
                                caps[*n] = pos;
                            }
                            // the continuation is popped first; the restore runs after its whole subtree
                            stack.push(Job::Pc(pc + 1));
                        }
                        Inst::Bol(m) => {
                            let ok = pos == 0 || (*m && prev_char(text, pos) == Some('\n'));
                            if ok {
                                stack.push(Job::Pc(pc + 1));
                            }
                        }
                        Inst::Eol(m) => {
                            let ok = pos == text.len() || (*m && next_char(text, pos) == Some('\n'));
                            if ok {
                                stack.push(Job::Pc(pc + 1));
                            }
                        }
                        Inst::WordB(neg) => {
                            let a = prev_char(text, pos).is_some_and(is_word);
                            let b = next_char(text, pos).is_some_and(is_word);
                            if (a != b) != *neg {
                                stack.push(Job::Pc(pc + 1));
                            }
                        }
                        _ => list.dense.push((pc, caps.clone())),
                    }
                }
            }
        }
    }

    /// Run from `start_at`: the capture slots of the leftmost-first match.
    fn exec(&self, text: &str, start_at: usize) -> Option<Vec<usize>> {
        let nslots = 2 * (self.ngroups + 1);
        let mut clist = Threads::new(self.prog.len());
        let mut nlist = Threads::new(self.prog.len());
        let mut matched: Option<Vec<usize>> = None;
        let mut pos = start_at;
        let mut caps = vec![NONE; nslots];
        loop {
            if matched.is_none() {
                caps.iter_mut().for_each(|c| *c = NONE);
                self.add_thread(&mut clist, 0, pos, text, &mut caps);
            }
            if clist.dense.is_empty() && matched.is_some() {
                break;
            }
            let ch = next_char(text, pos);
            let next_pos = pos + ch.map_or(0, |c| c.len_utf8());
            nlist.clear();
            for i in 0..clist.dense.len() {
                let pc = clist.dense[i].0;
                let hit = match &self.prog[pc] {
                    Inst::Match => {
                        matched = Some(clist.dense[i].1.clone());
                        break;
                    }
                    Inst::Char(c) => ch == Some(*c),
                    Inst::CharI(c) => ch.is_some_and(|x| simple_fold(x) == *c),
                    Inst::Any => ch.is_some(),
                    Inst::AnyNoNl => ch.is_some_and(|x| x != '\n'),
                    Inst::Class(k) => ch.is_some_and(|x| class_matches(&self.classes[*k], x)),
                    _ => false,
                };
                if hit {
                    let mut cc = clist.dense[i].1.clone();
                    self.add_thread(&mut nlist, pc + 1, next_pos, text, &mut cc);
                }
            }
            std::mem::swap(&mut clist, &mut nlist);
            if ch.is_none() {
                break;
            }
            pos = next_pos;
        }
        matched
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.exec(text, 0).is_some()
    }

    /// The leftmost match as byte offsets.
    pub fn find(&self, text: &str) -> Option<(usize, usize)> {
        let c = self.exec(text, 0)?;
        Some((c[0], c[1]))
    }

    /// The match and every group, as byte offsets (None for a group that did not take part).
    pub fn captures(&self, text: &str) -> Option<Vec<Option<(usize, usize)>>> {
        let c = self.exec(text, 0)?;
        Some(
            (0..=self.ngroups)
                .map(|g| if c[2 * g] == NONE || c[2 * g + 1] == NONE { None } else { Some((c[2 * g], c[2 * g + 1])) })
                .collect(),
        )
    }

    fn all(&self, text: &str) -> Vec<Vec<usize>> {
        let mut out = Vec::new();
        let mut start = 0;
        let mut prev_end = None;
        while start <= text.len() {
            let Some(c) = self.exec(text, start) else { break };
            let (s, e) = (c[0], c[1]);
            start = if e > s {
                e
            } else {
                match next_char(text, e) {
                    Some(ch) => e + ch.len_utf8(),
                    None => text.len() + 1,
                }
            };
            // an empty match right after the previous match is not reported
            if e == s && prev_end == Some(s) {
                continue;
            }
            prev_end = Some(e);
            out.push(c);
        }
        out
    }

    /// Every non-overlapping match, left to right.
    pub fn find_all(&self, text: &str) -> Vec<(usize, usize)> {
        self.all(text).into_iter().map(|c| (c[0], c[1])).collect()
    }

    /// Replace every match; `$0` to `$9` in `rep` are the match and groups, `$$` is a dollar.
    pub fn replace_all(&self, text: &str, rep: &str) -> String {
        let mut out = String::new();
        let mut last = 0;
        for c in self.all(text) {
            out.push_str(&text[last..c[0]]);
            let mut it = rep.chars().peekable();
            while let Some(ch) = it.next() {
                if ch == '$' {
                    match it.peek().copied() {
                        Some('$') => {
                            it.next();
                            out.push('$');
                        }
                        Some(d) if d.is_ascii_digit() => {
                            it.next();
                            let g = d as usize - '0' as usize;
                            if g <= self.ngroups && c[2 * g] != NONE && c[2 * g + 1] != NONE {
                                out.push_str(&text[c[2 * g]..c[2 * g + 1]]);
                            }
                        }
                        _ => out.push('$'),
                    }
                } else {
                    out.push(ch);
                }
            }
            last = c[1];
        }
        out.push_str(&text[last..]);
        out
    }

    /// Split the text at every match.
    pub fn split(&self, text: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut last = 0;
        for c in self.all(text) {
            if c[1] == c[0] && (c[0] == 0 || c[0] >= text.len()) {
                continue;
            }
            out.push(text[last..c[0]].to_string());
            last = c[1];
        }
        out.push(text[last..].to_string());
        out
    }
}
