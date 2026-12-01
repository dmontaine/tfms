// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `format(value [, format] [, decimals =, mask =])` and `parse(text, kind [, format])`: the named
//! conversions that replace the code strings of OCONV and ICONV (batch 2b).
//!
//! The conventions of a language live in a [`Locale`], which is **data**: the names of the separators and
//! months, the pattern of each named date and time format, the shape of each named number format.  English
//! is the only locale built; a second is one more `static` and one line in [`locale`] (the language of a
//! session, E11, chooses it).  Dates and times are stored as digits (`YYYYMMDD`, `HHMMSSCC`,
//! `YYYYMMDDHHMMSSCC`): `format` and `parse` work on the value's KIND, not on a stored layout, so
//! the stored form is known only to [`date_parts`], [`time_parts`] and the two places that build
//! the stored text.

use crate::conv;
use crate::value::*;
use text::Decimal;

/// How a named number format is written: text before and after, grouping, the places it keeps.
pub struct NumFmt {
    pub prefix: &'static str,
    pub suffix: &'static str,
    pub group: bool,
    /// The places the format always shows (`None`: the field's own places, or as many as the value has).
    pub places: Option<u8>,
    /// The value is a fraction shown as hundredths (`0.25` is `25%`).
    pub percent: bool,
}

/// The conventions of one language.
pub struct Locale {
    pub name: &'static str,
    pub thousands: &'static str,
    pub decimal: &'static str,
    pub months: [&'static str; 12],
    /// The days of the week, Sunday first.
    pub days: [&'static str; 7],
    /// The symbol of the currency (`currency = true`, and what `money` writes).
    pub currency: &'static str,
    pub am: &'static str,
    pub pm: &'static str,
    /// Named date, time and datetime formats: name and pattern (YYYY YY MMMM MMM MM M DD D HH H hh h mm ss AM).
    pub patterns: &'static [(&'static str, &'static str)],
    pub numbers: &'static [(&'static str, NumFmt)],
    pub yes: &'static [&'static str],
    pub no: &'static [&'static str],
}

pub static EN: Locale = Locale {
    name: "en",
    thousands: ",",
    decimal: ".",
    months: ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"],
    days: ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"],
    currency: "$",
    am: "AM",
    pm: "PM",
    patterns: &[
        ("date.short", "MM/DD/YYYY"),
        ("date.long", "MMMM D, YYYY"),
        ("date.iso", "YYYY-MM-DD"),
        ("time.short", "h:mm AM"),
        ("time.iso", "HH:mm:ss"),
        ("datetime.short", "MM/DD/YYYY h:mm AM"),
        ("datetime.iso", "YYYY-MM-DDTHH:mm:ss"),
    ],
    numbers: &[
        ("money", NumFmt { prefix: "$", suffix: "", group: true, places: Some(2), percent: false }),
        ("number", NumFmt { prefix: "", suffix: "", group: true, places: None, percent: false }),
        ("percent", NumFmt { prefix: "", suffix: "%", group: true, places: None, percent: true }),
    ],
    yes: &["yes", "y", "true", "1", "on"],
    no: &["no", "n", "false", "0", "off"],
};

/// The locale called `name` (`en` for now).
pub fn locale(name: &str) -> Option<&'static Locale> {
    match name {
        "en" | "" => Some(&EN),
        _ => None,
    }
}

/// The words of a message by code, so a translation replaces the table, not the code that uses it (E11).
pub fn message(code: &str) -> &'static str {
    match code {
        "basic.invalid" => "<invalid: {text}>",
        _ => "{code}",
    }
}

/// How an Invalid value shows: `<invalid: 11/12/26>`.
pub fn invalid_display(original: &str) -> String {
    message("basic.invalid").replace("{text}", original)
}

// ------------------------------------------------------------------ the pattern language

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tk {
    Lit(char),
    Y4,
    Y2,
    MonthName,
    MonthAbbr,
    DayName,
    DayAbbr,
    M2,
    M1,
    D2,
    D1,
    H24x2,
    H24x1,
    H12x2,
    H12x1,
    Min,
    Sec,
    AmPm,
}

fn tokens(p: &str) -> Vec<Tk> {
    let c: Vec<char> = p.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let at = |i: usize, s: &str| s.chars().enumerate().all(|(k, ch)| c.get(i + k) == Some(&ch));
    while i < c.len() {
        let table: [(&str, Tk); 15] = [
            ("YYYY", Tk::Y4),
            ("YY", Tk::Y2),
            ("MMMM", Tk::MonthName),
            ("MMM", Tk::MonthAbbr),
            ("MM", Tk::M2),
            ("M", Tk::M1),
            ("DD", Tk::D2),
            ("D", Tk::D1),
            ("HH", Tk::H24x2),
            ("H", Tk::H24x1),
            ("hh", Tk::H12x2),
            ("h", Tk::H12x1),
            ("mm", Tk::Min),
            ("ss", Tk::Sec),
            ("AM", Tk::AmPm),
        ];
        match table.iter().find(|(s, _)| at(i, s)) {
            Some((s, t)) => {
                out.push(*t);
                i += s.len();
            }
            None => {
                out.push(Tk::Lit(c[i]));
                i += 1;
            }
        }
    }
    out
}

#[derive(Clone, Copy, Default, Debug)]
struct Parts {
    y: Option<i64>,
    m: Option<i64>,
    d: Option<i64>,
    h: Option<i64>,
    mi: Option<i64>,
    s: Option<i64>,
    pm: Option<bool>,
}

/// A readable pattern as a person writes it (`yyyy-mm-dd`, `dd/mm/yyyy hh:mi`, `dddd, mmmm d`) as tokens.  `mm` is the
/// month, except straight after an hour (`hh:mm`), where it is the minutes; `mi` is always the minutes.
pub fn user_tokens(p: &str) -> Vec<Tk> {
    let orig: Vec<char> = p.chars().collect();
    let low: Vec<char> = p.to_ascii_lowercase().chars().collect();
    let table: [(&str, Tk); 14] = [
        ("yyyy", Tk::Y4),
        ("yy", Tk::Y2),
        ("mmmm", Tk::MonthName),
        ("mmm", Tk::MonthAbbr),
        ("mm", Tk::M2),
        ("m", Tk::M1),
        ("dddd", Tk::DayName),
        ("ddd", Tk::DayAbbr),
        ("dd", Tk::D2),
        ("d", Tk::D1),
        ("hh", Tk::H24x2),
        ("h", Tk::H24x1),
        ("mi", Tk::Min),
        ("ss", Tk::Sec),
    ];
    let mut out = Vec::new();
    let mut after_hour = false;
    let mut i = 0;
    while i < low.len() {
        let hit = table.iter().filter(|(s, _)| s.chars().enumerate().all(|(k, ch)| low.get(i + k) == Some(&ch))).max_by_key(|(s, _)| s.len());
        match hit {
            Some((s, t)) => {
                let t = if *t == Tk::M2 && after_hour { Tk::Min } else { *t };
                after_hour = matches!(t, Tk::H24x2 | Tk::H24x1);
                out.push(t);
                i += s.len();
            }
            None => {
                if orig[i] != ':' {
                    after_hour = false;
                }
                out.push(Tk::Lit(orig[i]));
                i += 1;
            }
        }
    }
    out
}

fn render(toks: &[Tk], f: &Parts, loc: &Locale) -> String {
    let mut o = String::new();
    let h24 = f.h.unwrap_or(0);
    let h12 = if h24 % 12 == 0 { 12 } else { h24 % 12 };
    let wd = match (f.y, f.m, f.d) {
        (Some(y), Some(m), Some(d)) => (conv::days_from_civil(y, m, d) + 4).rem_euclid(7) as usize,
        _ => 0,
    };
    for t in toks.iter().copied() {
        match t {
            Tk::DayName => o.push_str(loc.days[wd]),
            Tk::DayAbbr => o.push_str(&loc.days[wd].chars().take(3).collect::<String>()),
            Tk::Lit(c) => o.push(c),
            Tk::Y4 => o.push_str(&format!("{:04}", f.y.unwrap_or(0))),
            Tk::Y2 => o.push_str(&format!("{:02}", f.y.unwrap_or(0).rem_euclid(100))),
            Tk::MonthName => o.push_str(loc.months[(f.m.unwrap_or(1) - 1).clamp(0, 11) as usize]),
            Tk::MonthAbbr => o.push_str(&loc.months[(f.m.unwrap_or(1) - 1).clamp(0, 11) as usize].chars().take(3).collect::<String>()),
            Tk::M2 => o.push_str(&format!("{:02}", f.m.unwrap_or(0))),
            Tk::M1 => o.push_str(&f.m.unwrap_or(0).to_string()),
            Tk::D2 => o.push_str(&format!("{:02}", f.d.unwrap_or(0))),
            Tk::D1 => o.push_str(&f.d.unwrap_or(0).to_string()),
            Tk::H24x2 => o.push_str(&format!("{:02}", h24)),
            Tk::H24x1 => o.push_str(&h24.to_string()),
            Tk::H12x2 => o.push_str(&format!("{:02}", h12)),
            Tk::H12x1 => o.push_str(&h12.to_string()),
            Tk::Min => o.push_str(&format!("{:02}", f.mi.unwrap_or(0))),
            Tk::Sec => o.push_str(&format!("{:02}", f.s.unwrap_or(0))),
            Tk::AmPm => o.push_str(if h24 >= 12 { loc.pm } else { loc.am }),
        }
    }
    o
}

fn read_digits(c: &[char], i: &mut usize, min: usize, max: usize) -> Option<i64> {
    let st = *i;
    while *i < c.len() && *i - st < max && c[*i].is_ascii_digit() {
        *i += 1;
    }
    if *i - st < min {
        return None;
    }
    c[st..*i].iter().collect::<String>().parse().ok()
}

/// Read `text` by `pattern`; `None` when it does not fit.  Numbers take one or two digits where the pattern
/// says two, a year takes four, white space matches any white space, names match in any case.
fn read_pattern(text: &str, toks: &[Tk], loc: &Locale) -> Option<Parts> {
    let c: Vec<char> = text.trim().chars().collect();
    let mut i = 0;
    let mut f = Parts::default();
    for t in toks.iter().copied() {
        match t {
            Tk::DayName | Tk::DayAbbr => return None,
            Tk::Lit(l) if l.is_whitespace() => {
                if i >= c.len() || !c[i].is_whitespace() {
                    return None;
                }
                while i < c.len() && c[i].is_whitespace() {
                    i += 1;
                }
            }
            Tk::Lit(l) => {
                if c.get(i) != Some(&l) {
                    return None;
                }
                i += 1;
            }
            Tk::Y4 => f.y = Some(read_digits(&c, &mut i, 4, 4)?),
            Tk::Y2 => {
                let y = read_digits(&c, &mut i, 2, 2)?;
                f.y = Some(if y < 50 { 2000 + y } else { 1900 + y });
            }
            Tk::MonthName | Tk::MonthAbbr => {
                let rest: String = c[i..].iter().collect::<String>().to_lowercase();
                let mut hit = None;
                for (k, m) in loc.months.iter().enumerate() {
                    let w = if t == Tk::MonthName { m.to_lowercase() } else { m.chars().take(3).collect::<String>().to_lowercase() };
                    if rest.starts_with(&w) && hit.is_none_or(|(_, l)| w.chars().count() > l) {
                        hit = Some((k as i64 + 1, w.chars().count()));
                    }
                }
                let (m, len) = hit?;
                f.m = Some(m);
                i += len;
            }
            Tk::M2 | Tk::M1 => f.m = Some(read_digits(&c, &mut i, 1, 2)?),
            Tk::D2 | Tk::D1 => f.d = Some(read_digits(&c, &mut i, 1, 2)?),
            Tk::H24x2 | Tk::H24x1 | Tk::H12x2 | Tk::H12x1 => f.h = Some(read_digits(&c, &mut i, 1, 2)?),
            Tk::Min => f.mi = Some(read_digits(&c, &mut i, 2, 2)?),
            Tk::Sec => f.s = Some(read_digits(&c, &mut i, 2, 2)?),
            Tk::AmPm => {
                let rest: String = c[i..].iter().take(2).collect::<String>().to_uppercase();
                if rest == loc.am {
                    f.pm = Some(false);
                } else if rest == loc.pm {
                    f.pm = Some(true);
                } else {
                    return None;
                }
                i += 2;
            }
        }
    }
    if i != c.len() {
        return None;
    }
    // a 12-hour clock: the hour is 1 to 12 and AM / PM move it
    if let (Some(h), Some(pm)) = (f.h, f.pm) {
        if !(1..=12).contains(&h) {
            return None;
        }
        f.h = Some(match (pm, h) {
            (true, 12) => 12,
            (true, h) => h + 12,
            (false, 12) => 0,
            (false, h) => h,
        });
    }
    Some(f)
}

// ------------------------------------------------------------------ the kinds of value (the stored forms)

/// The year, month and day of a date, a datetime or text that reads as one in the stored form.
/// (The one place that knows today's stored form of a date: the storage step changes it here.)
pub fn date_parts(v: &Value) -> Option<(i64, i64, i64)> {
    let s = match v {
        Value::Tag(TagKind::Date, s) | Value::Tag(TagKind::DateTime, s) | Value::Str(s) => s.as_str(),
        _ => return None,
    };
    // the stored forms: YYYYMMDD, or a datetime YYYYMMDDHHMMSSCC whose first eight characters are its date
    if s.is_ascii() && (s.len() == 8 || (s.len() == 16 && conv::stored_time_to_secs(&s[8..]).is_some())) {
        if let Some(day) = conv::stored_to_mv(&s[..8]) {
            return Some(conv::mv_to_ymd(day));
        }
    }
    // text a program wrote in the ISO form means the same date
    let d = s.get(..10)?;
    let day = conv::iso_to_mv(d)?;
    if s.len() > 10 && !s[10..].starts_with('T') {
        return None;
    }
    Some(conv::mv_to_ymd(day))
}

/// The hour, minute and second of a time, a datetime or text that reads as one.
pub fn time_parts(v: &Value) -> Option<(i64, i64, i64)> {
    let s = match v {
        Value::Tag(TagKind::Time, s) | Value::Tag(TagKind::DateTime, s) | Value::Str(s) => s.as_str(),
        _ => return None,
    };
    // the stored forms: HHMMSSCC, or the last eight characters of a datetime
    let n = if s.len() == 16 && s.is_ascii() && conv::stored_to_mv(&s[..8]).is_some() {
        conv::stored_time_to_secs(&s[8..])
    } else if s.len() == 8 {
        conv::stored_time_to_secs(s)
    } else {
        // ISO text: a time, or a datetime's time after its T
        let t = if matches!(v, Value::Tag(TagKind::DateTime, _)) { s.split_once('T')?.1 } else { s };
        conv::iso_time_to_secs(t.trim_end_matches('Z').split('.').next().unwrap_or(t))
    }?;
    Some((n / 3600, n % 3600 / 60, n % 60))
}

fn stored_date(y: i64, m: i64, d: i64) -> Option<String> {
    if conv::valid_date(y, m, d) {
        Some(format!("{:04}{:02}{:02}", y, m, d))
    } else {
        None
    }
}

fn stored_time(h: i64, mi: i64, s: i64) -> Option<String> {
    if (0..=23).contains(&h) && (0..=59).contains(&mi) && (0..=59).contains(&s) {
        Some(format!("{:02}{:02}{:02}00", h, mi, s))
    } else {
        None
    }
}

// ------------------------------------------------------------------ format

/// What `format` makes: text to show, or an Invalid value (the data did not fit the format's kind).
pub enum Shown {
    Text(String),
    Invalid(String),
}

fn kind_of_format(loc: &Locale, name: &str) -> Option<&'static str> {
    if loc.patterns.iter().any(|(n, _)| *n == name) {
        return Some(if name.starts_with("datetime") {
            "datetime"
        } else if name.starts_with("time") {
            "time"
        } else {
            "date"
        });
    }
    if loc.numbers.iter().any(|(n, _)| *n == name) {
        return Some("number");
    }
    None
}

/// The names `format` knows, for a message.
pub fn format_names(loc: &Locale) -> String {
    loc.patterns.iter().map(|(n, _)| *n).chain(loc.numbers.iter().map(|(n, _)| *n)).collect::<Vec<_>>().join(", ")
}

fn group_digits(int: &str, sep: &str) -> String {
    let mut out = String::new();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push_str(sep);
        }
        out.push(ch);
    }
    out
}

fn natural_places(d: &Decimal) -> usize {
    d.to_string_precision(28).split_once('.').map(|(_, f)| f.len()).unwrap_or(0)
}

fn show_number(loc: &Locale, d: &Decimal, nf: &NumFmt, places: usize, group: bool, prefix: &str, parens: bool) -> String {
    let d = if nf.percent { d.mul(&Decimal::from_i64(100)).unwrap_or(*d) } else { *d };
    let s = conv::pad_dec(&d, places);
    let (neg, body) = match s.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, s.as_str()),
    };
    let (ip, fp) = match body.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (body, None),
    };
    let ip = if group { group_digits(ip, loc.thousands) } else { ip.to_string() };
    let core = format!("{}{}{}{}", prefix, ip, fp.map(|f| format!("{}{}", loc.decimal, f)).unwrap_or_default(), nf.suffix);
    match (neg, parens) {
        (true, true) => format!("({})", core),
        (true, false) => format!("-{}", core),
        _ => core,
    }
}

/// The keyword options of `format`.
#[derive(Default, Debug, Clone)]
pub struct Opts {
    pub decimals: Option<i64>,
    pub width: Option<i64>,
    pub align: Option<String>,
    pub fill: Option<String>,
    pub thousands: Option<bool>,
    pub negative: Option<String>,
    pub currency: Option<bool>,
}

/// Pad or cut `s` to `width` display columns: numbers right-aligned and everything else left unless `align` says.
fn fit_width(s: String, o: &Opts, numeric: bool) -> Result<String, String> {
    let Some(w) = o.width else {
        if o.align.is_some() || o.fill.is_some() {
            return Err("align and fill need a width".to_string());
        }
        return Ok(s);
    };
    let w = w.clamp(0, 10_000) as usize;
    let align = match o.align.as_deref() {
        Some(a @ ("left" | "right" | "center")) => a,
        Some(other) => return Err(format!("align is 'left', 'right' or 'center', not {:?}", other)),
        None if numeric => "right",
        None => "left",
    };
    let fill = match o.fill.as_deref() {
        None => ' ',
        Some(f) if f.chars().count() == 1 => f.chars().next().unwrap_or(' '),
        Some(f) => return Err(format!("fill is one character, not {:?}", f)),
    };
    let mut v = s;
    let mut len = text::width::display_width(&v);
    if len > w {
        // a fixed-width column cuts what does not fit (never in the middle of a character with its accents)
        let gs: Vec<&str> = text::grapheme::graphemes(&v).collect();
        let mut kept: Vec<&str> = Vec::new();
        let mut cols = 0;
        let order: Box<dyn Iterator<Item = &&str>> = if align == "right" { Box::new(gs.iter().rev()) } else { Box::new(gs.iter()) };
        for g in order {
            let gw = text::width::cluster_width(g);
            if cols + gw > w {
                break;
            }
            cols += gw;
            kept.push(g);
        }
        if align == "right" {
            kept.reverse();
        }
        v = kept.concat();
        len = cols;
    }
    let pad = w - len;
    let f = |n: usize| std::iter::repeat_n(fill, n).collect::<String>();
    Ok(match align {
        "right" => {
            // zeros go between the sign and the digits
            if fill == '0' && numeric && v.starts_with('-') {
                format!("-{}{}", f(pad), &v[1..])
            } else {
                format!("{}{}", f(pad), v)
            }
        }
        "center" => format!("{}{}{}", f(pad / 2), v, f(pad - pad / 2)),
        _ => format!("{}{}", v, f(pad)),
    })
}

/// `format(value [, name or pattern] [, options])`.  An Err is a mistake of the program (an unknown format, an option
/// that does not fit the value's kind); data that does not fit is [`Shown::Invalid`].
pub fn format_value(loc: &Locale, v: &Value, name: Option<&str>, o: &Opts) -> Result<Shown, String> {
    let text = match v {
        Value::Str(s) | Value::Tag(_, s) | Value::Rec(s, _) | Value::Record(_, s) => s.clone(),
        Value::Ref(_, id) => id.clone(),
        _ => String::new(),
    };
    let numeric_opts = o.decimals.is_some() || o.thousands.is_some() || o.currency.is_some() || o.negative.is_some();
    // a user pattern (yyyy-mm-dd): the date or time it asks for, from the stored value
    if let Some(p) = name.filter(|n| kind_of_format(loc, n).is_none() && basic_syntax::tables::is_format_pattern(n)) {
        if numeric_opts {
            return Err("decimals, thousands, currency and negative are for numbers, and a pattern writes a date or a time".to_string());
        }
        if text.is_empty() {
            return Ok(Shown::Text(fit_width(String::new(), o, false)?));
        }
        let toks = user_tokens(p);
        let want_date = toks.iter().any(|t| matches!(t, Tk::Y4 | Tk::Y2 | Tk::MonthName | Tk::MonthAbbr | Tk::M2 | Tk::M1 | Tk::D2 | Tk::D1 | Tk::DayName | Tk::DayAbbr));
        let want_time = toks.iter().any(|t| matches!(t, Tk::H24x2 | Tk::H24x1 | Tk::Min | Tk::Sec));
        let mut f = Parts::default();
        if want_date {
            match date_parts(v) {
                Some((y, m, d)) => (f.y, f.m, f.d) = (Some(y), Some(m), Some(d)),
                None => return Ok(Shown::Invalid(text)),
            }
        }
        if want_time {
            match time_parts(v) {
                Some((h, mi, s)) => (f.h, f.mi, f.s) = (Some(h), Some(mi), Some(s)),
                None => return Ok(Shown::Invalid(text)),
            }
        }
        return Ok(Shown::Text(fit_width(render(&toks, &f, loc), o, false)?));
    }
    // the format a typed value shows in when none is named
    let given_name = name;
    let name: Option<String> = match (name, v) {
        (Some(n), _) => Some(n.to_string()),
        (None, Value::Tag(TagKind::Date, _)) => Some("date.short".into()),
        (None, Value::Tag(TagKind::Time, _)) => Some("time.short".into()),
        (None, Value::Tag(TagKind::DateTime, _)) => Some("datetime.short".into()),
        (None, Value::Tag(TagKind::Dec(_), _)) => Some("number".into()),
        (None, _) if numeric_opts => Some("number".into()),
        (None, _) => None,
    };
    // a number shown without a named format is plain: no grouping and no symbol, unless an option asks
    let implicit_number = given_name.is_none();
    let numeric_value = matches!(v, Value::Tag(TagKind::Dec(_), _)) || (!text.is_empty() && Decimal::parse(&text).is_ok() && !matches!(v, Value::Tag(..)));
    let base = match &name {
        None => Shown::Text(text.clone()),
        Some(n) if text.is_empty() => {
            let _ = kind_of_format(loc, n).ok_or_else(|| unknown_format(loc, n))?;
            Shown::Text(String::new())
        }
        Some(n) => {
            let kind = kind_of_format(loc, n).ok_or_else(|| unknown_format(loc, n))?;
            if kind != "number" && numeric_opts {
                return Err(format!("decimals, thousands, currency and negative are for numbers, and {} writes a {}", n, kind));
            }
            // a typed value of another kind is a mistake of the program, not bad data
            if let Value::Tag(t, _) = v {
                let ok = match (kind, t) {
                    ("date", TagKind::Date | TagKind::DateTime) | ("time", TagKind::Time | TagKind::DateTime) | ("datetime", TagKind::DateTime) | ("number", TagKind::Dec(_)) => true,
                    _ => false,
                };
                if !ok {
                    return Err(format!("{} is a {} format and the value is a {}: convert it first (parse, date.add, ...)", n, kind, t.name()));
                }
            }
            match kind {
                "date" | "time" | "datetime" => {
                    let pat = tokens(loc.patterns.iter().find(|(x, _)| x == n).map(|(_, p)| *p).unwrap_or(""));
                    let mut f = Parts::default();
                    let mut good = true;
                    if matches!(kind, "date" | "datetime") {
                        match date_parts(v) {
                            Some((y, m, d)) => (f.y, f.m, f.d) = (Some(y), Some(m), Some(d)),
                            None => good = false,
                        }
                    }
                    if good && matches!(kind, "time" | "datetime") {
                        match time_parts(v) {
                            Some((h, mi, s)) => (f.h, f.mi, f.s) = (Some(h), Some(mi), Some(s)),
                            None => good = false,
                        }
                    }
                    if good {
                        Shown::Text(render(&pat, &f, loc))
                    } else {
                        Shown::Invalid(text.clone())
                    }
                }
                _ => match Decimal::parse(&text) {
                    Err(_) => Shown::Invalid(text.clone()),
                    Ok(d) => {
                        let nf = loc.numbers.iter().find(|(x, _)| x == n).map(|(_, f)| f).expect("a number format");
                        let places = match (o.decimals, nf.places, v) {
                            (Some(p), _, _) => p.clamp(0, 28) as usize,
                            (None, Some(p), _) => p as usize,
                            (None, None, Value::Tag(TagKind::Dec(s), _)) => *s as usize,
                            _ => {
                                let nat = natural_places(&d);
                                if nf.percent {
                                    nat.saturating_sub(2)
                                } else {
                                    nat
                                }
                            }
                        };
                        let group = o.thousands.unwrap_or(if implicit_number { false } else { nf.group });
                        let prefix = match o.currency {
                            Some(true) => loc.currency,
                            Some(false) => "",
                            None if implicit_number => "",
                            None => nf.prefix,
                        };
                        let parens = match o.negative.as_deref() {
                            None | Some("minus") => false,
                            Some("parentheses") => true,
                            Some(other) => return Err(format!("negative is 'minus' or 'parentheses', not {:?}", other)),
                        };
                        Shown::Text(show_number(loc, &d, nf, places, group, prefix, parens))
                    }
                },
            }
        }
    };
    match base {
        Shown::Text(t) => Ok(Shown::Text(fit_width(t, o, numeric_value || (name.as_deref().is_some_and(|n| kind_of_format(loc, n) == Some("number")) && !text.is_empty())).map_err(|e| e.to_string())?)),
        b => Ok(b),
    }
}

fn unknown_format(loc: &Locale, n: &str) -> String {
    format!("{:?} is not a named format (the formats are {})", n, format_names(loc))
}

// ------------------------------------------------------------------ parse

/// `parse(text, kind [, format])`: the value in its stored form, `Ok(None)` when the text does not convert (the
/// caller makes an Invalid value), or an Err for a mistake of the program (an unknown kind or format).
pub fn parse_value(loc: &Locale, text: &str, kind: &str, format: Option<&str>) -> Result<Option<Value>, String> {
    let (base, places) = match kind.split_once('(') {
        None => (kind, None),
        Some((b, r)) => (b, Some(r.strip_suffix(')').and_then(|n| n.trim().parse::<u8>().ok()).ok_or_else(|| format!("{:?} is not a kind: write number(2) with the places in the brackets", kind))?)),
    };
    if !basic_syntax::tables::PARSE_KINDS.contains(&base) {
        return Err(format!("{:?} is not a kind parse can make (the kinds are {})", kind, basic_syntax::tables::PARSE_KINDS.join(", ")));
    }
    if places.is_some() && base != "number" {
        return Err(format!("{} takes no number of places: only number(n) does", base));
    }
    // a named format, or a readable pattern (yyyy-mm-dd) for a date or a time
    let user_pat: Option<Vec<Tk>> = match format {
        Some(f) if kind_of_format(loc, f).is_none() && basic_syntax::tables::is_format_pattern(f) => Some(user_tokens(f)),
        _ => None,
    };
    let fk = match format {
        Some(_) if user_pat.is_some() => None,
        Some(f) => Some((f, kind_of_format(loc, f).ok_or_else(|| unknown_format(loc, f))?)),
        None => None,
    };
    if user_pat.is_some() && !matches!(base, "date" | "time" | "datetime") {
        return Err(format!("a pattern reads a date or a time, not a {}", base));
    }
    if let Some((f, k)) = fk {
        let want = if base == "integer" { "number" } else { base };
        if k != want {
            return Err(format!("{} is a {} format and cannot parse a {}", f, k, base));
        }
    }
    let t = text.trim();
    if t.is_empty() {
        return Ok(Some(Value::Str(String::new())));
    }
    let pats = |named: &[&str], iso: &[&str]| -> Vec<Vec<Tk>> {
        if let Some(p) = &user_pat {
            return vec![p.clone()];
        }
        match fk {
            Some((f, _)) => loc.patterns.iter().filter(|(n, _)| *n == f).map(|(_, p)| tokens(p)).collect(),
            None => iso.iter().map(|s| tokens(s)).chain(named.iter().filter_map(|n| loc.patterns.iter().find(|(x, _)| x == n).map(|(_, p)| tokens(p)))).collect(),
        }
    };
    Ok(match base {
        "text" => Some(Value::Str(text.to_string())),
        "date" => pats(&["date.short", "date.long"], &["YYYY-MM-DD", "D MMM YYYY"]).iter().find_map(|p| {
            let f = read_pattern(t, p, loc)?;
            stored_date(f.y?, f.m?, f.d?).map(|s| Value::Tag(TagKind::Date, s))
        }),
        "time" => pats(&["time.short"], &["HH:mm:ss", "HH:mm", "h:mm:ss AM"]).iter().find_map(|p| {
            let f = read_pattern(t, p, loc)?;
            stored_time(f.h?, f.mi?, f.s.unwrap_or(0)).map(|s| Value::Tag(TagKind::Time, s))
        }),
        "datetime" => pats(&["datetime.short"], &["YYYY-MM-DDTHH:mm:ss", "YYYY-MM-DD HH:mm:ss", "YYYY-MM-DD HH:mm"]).iter().find_map(|p| {
            let f = read_pattern(t, p, loc)?;
            let d = stored_date(f.y?, f.m?, f.d?)?;
            let tm = stored_time(f.h?, f.mi?, f.s.unwrap_or(0))?;
            Some(Value::Tag(TagKind::DateTime, format!("{}{}", d, tm)))
        }),
        "boolean" => {
            let l = t.to_lowercase();
            if loc.yes.contains(&l.as_str()) {
                Some(Value::bool(true))
            } else if loc.no.contains(&l.as_str()) {
                Some(Value::bool(false))
            } else {
                None
            }
        }
        "json" => text::json::parse(t).ok().map(|j| Value::Tag(TagKind::Json, j.to_text())),
        _ => {
            let nf = fk.and_then(|(f, _)| loc.numbers.iter().find(|(n, _)| *n == f).map(|(_, nf)| nf));
            let Some(d) = read_number(loc, t, nf) else { return Ok(None) };
            if base == "integer" {
                if d != d.trunc() {
                    return Ok(None);
                }
                return Ok(Some(Value::Str(d.to_string_precision(28))));
            }
            match places {
                Some(n) => {
                    // never rounds: more places than the kind keeps do not convert
                    if d.round(n) != d {
                        return Ok(None);
                    }
                    Some(Value::Tag(TagKind::Dec(n), conv::pad_dec(&d, n as usize)))
                }
                None => Some(Value::Str(d.to_string_precision(28))),
            }
        }
    })
}

/// A number as a person writes it: sign, the format's own prefix and suffix, grouped digits, a decimal point.
fn read_number(loc: &Locale, s: &str, nf: Option<&NumFmt>) -> Option<Decimal> {
    let mut t = s.trim();
    let mut neg = false;
    if let Some(r) = t.strip_prefix('-') {
        neg = true;
        t = r.trim_start();
    } else if let Some(r) = t.strip_prefix('+') {
        t = r.trim_start();
    }
    if let Some(nf) = nf {
        if !nf.prefix.is_empty() {
            t = t.strip_prefix(nf.prefix)?.trim_start();
        }
        if !nf.suffix.is_empty() {
            t = t.strip_suffix(nf.suffix)?.trim_end();
        }
    }
    let (ip, fp) = match t.split_once(loc.decimal) {
        Some((a, b)) => (a, Some(b)),
        None => (t, None),
    };
    let digits = |x: &str| x.chars().all(|c| c.is_ascii_digit());
    let ip_clean = if ip.contains(loc.thousands) {
        let groups: Vec<&str> = ip.split(loc.thousands).collect();
        if groups[0].is_empty() || groups[0].len() > 3 || !groups[1..].iter().all(|g| g.len() == 3) || !groups.iter().all(|g| digits(g)) {
            return None;
        }
        groups.concat()
    } else {
        if !digits(ip) {
            return None;
        }
        ip.to_string()
    };
    if let Some(f) = fp {
        if f.is_empty() || !digits(f) {
            return None;
        }
    }
    if ip_clean.is_empty() && fp.is_none() {
        return None;
    }
    let num = format!("{}{}.{}", if neg { "-" } else { "" }, if ip_clean.is_empty() { "0" } else { &ip_clean }, fp.unwrap_or("0"));
    let d = Decimal::parse(&num).ok()?;
    if nf.is_some_and(|n| n.percent) {
        return d.div(&Decimal::from_i64(100)).ok();
    }
    Some(d)
}

// ------------------------------------------------------------------ OCONV and ICONV codes, for the converter's table

/// The named conversion a common OCONV code stands for (`format(x, name)` or a function), used by the checker's
/// message and by the converter.  Defined next to the table of formats so the two stay together.
pub fn is_known_format(name: &str) -> bool {
    kind_of_format(&EN, name).is_some()
}
