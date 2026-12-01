// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Types of values: the stored form of each type, validation into value / empty / invalid,
//! and the ONE order-preserving key every comparison, sort and index uses (so a query gives the
//! same answer with or without an index; query design section 2).

/// What a stored string is, as its field's type sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Validity {
    Empty,
    Value,
    Invalid,
}

/// The type of a field; decides comparison, sorting, indexing and display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldType {
    Text,
    /// A canonical decimal; with a fixed scale a value may hold at most that many decimals.
    Number(Option<u8>),
    Integer,
    Date,
    Time,
    DateTime,
    Boolean,
    Binary,
    /// The value is the id (or key) of a record of another file; see `RefSpec`.
    Ref,
    /// A position with no definition: numbers compare as numbers, anything else as text.
    Auto,
}

impl FieldType {
    pub fn name(&self) -> String {
        match self {
            FieldType::Text => "text".into(),
            FieldType::Number(None) => "number".into(),
            FieldType::Number(Some(s)) => format!("number({})", s),
            FieldType::Integer => "integer".into(),
            FieldType::Date => "date".into(),
            FieldType::Time => "time".into(),
            FieldType::DateTime => "datetime".into(),
            FieldType::Boolean => "boolean".into(),
            FieldType::Binary => "binary".into(),
            FieldType::Ref => "ref".into(),
            FieldType::Auto => "auto".into(),
        }
    }

    /// Parses `text`, `number`, `number(2)`, `integer`, `date`, `time`, `datetime`, `boolean`,
    /// `binary`, `ref`. (A `ref` is completed by a `RefSpec`.)
    pub fn parse(s: &str) -> Option<FieldType> {
        let l = s.trim().to_ascii_lowercase();
        Some(match l.as_str() {
            "text" => FieldType::Text,
            "number" => FieldType::Number(None),
            "integer" => FieldType::Integer,
            "date" => FieldType::Date,
            "time" => FieldType::Time,
            "datetime" => FieldType::DateTime,
            "boolean" => FieldType::Boolean,
            "binary" => FieldType::Binary,
            "ref" => FieldType::Ref,
            "auto" => FieldType::Auto,
            _ => {
                let inner = l.strip_prefix("number(")?.strip_suffix(')')?;
                let n: u8 = inner.trim().parse().ok()?;
                if n > 28 {
                    return None;
                }
                FieldType::Number(Some(n))
            }
        })
    }

    pub fn is_numeric(&self) -> bool {
        matches!(self, FieldType::Number(_) | FieldType::Integer)
    }

    /// True when an ordered index and a sort make sense.
    pub fn is_ordered(&self) -> bool {
        !matches!(self, FieldType::Binary)
    }

    /// Classifies a stored string.
    pub fn validity(&self, s: &str) -> Validity {
        if s.is_empty() {
            return Validity::Empty;
        }
        if self.key(s, false).is_some() {
            Validity::Value
        } else {
            Validity::Invalid
        }
    }

    /// The order-preserving key of a valid value (None: the value is invalid for this type).
    /// `ci` folds text for comparison. Keys of one type compare as byte strings.
    pub fn key(&self, s: &str, ci: bool) -> Option<Vec<u8>> {
        self.key_n(s, ci, false)
    }

    /// `key`, in natural numeric order when `natural` (a text field's option: digit runs by value;
    /// it changes nothing for any other type).
    pub fn key_n(&self, s: &str, ci: bool, natural: bool) -> Option<Vec<u8>> {
        match self {
            FieldType::Text if natural => Some(text::natural::natural_key(s, ci)),
            FieldType::Text | FieldType::Ref => Some(text_sortkey(s, ci)),
            FieldType::Binary => Some(s.as_bytes().to_vec()),
            FieldType::Number(scale) => {
                let n = Num::parse(s)?;
                if let Some(sc) = scale {
                    if n.frac.len() > *sc as usize {
                        return None;
                    }
                }
                Some(n.key())
            }
            FieldType::Integer => {
                let n = Num::parse(s)?;
                if s.contains('.') {
                    return None;
                }
                Some(n.key())
            }
            FieldType::Date => parse_date(s).map(|_| s.as_bytes().to_vec()),
            FieldType::Time => parse_time(s).map(|t| t.into_bytes()),
            FieldType::DateTime => parse_datetime(s).map(|t| t.into_bytes()),
            FieldType::Boolean => match s {
                "1" | "0" => Some(s.as_bytes().to_vec()),
                _ => None,
            },
            FieldType::Auto => Some(match Num::parse(s) {
                Some(n) => {
                    let mut k = vec![1];
                    k.extend(n.key());
                    k
                }
                None => {
                    let mut k = vec![2];
                    k.extend(text_sortkey(s, ci));
                    k
                }
            }),
        }
    }
}

impl FieldType {
    /// True for the three types stored as digits in the WinDev form (`date`, `time`, `datetime`).
    pub fn is_temporal(&self) -> bool {
        matches!(self, FieldType::Date | FieldType::Time | FieldType::DateTime)
    }

    /// The key of text a person or a program GAVE: an ISO date, time or datetime of a temporal type
    /// is read as the value it names, so a literal in ISO form means the same before and after the
    /// stored forms became digits (a query, an `allowed` list, a job argument).
    pub fn key_input(&self, s: &str, ci: bool) -> Option<Vec<u8>> {
        self.key_input_n(s, ci, false)
    }

    /// `key_input` in the order of `key_n`.
    pub fn key_input_n(&self, s: &str, ci: bool, natural: bool) -> Option<Vec<u8>> {
        match input_form(self, s) {
            Some(c) => self.key_n(&c, ci, natural),
            None => self.key_n(s, ci, natural),
        }
    }
}

/// The text order (design section 5): the Unicode collation key (SORTKEY), of the case-folded
/// text when `ci`.  Used by BY, WITH, text indexes and uniqueness, so they all agree.  Strings
/// that collate equal (two spellings of one text; characters with no weight) share a key.
/// Changing this changes index order: bump `INDEX_FORMAT` in `state.rs` with it.
pub fn text_sortkey(s: &str, ci: bool) -> Vec<u8> {
    if ci {
        text::collate::sortkey(&text::compare::fold_full(s))
    } else {
        text::collate::sortkey(s)
    }
}

/// A decimal number cut into sign, integer digits and fraction digits, without leading zeros
/// in the integer part and without trailing zeros in the fraction.
pub struct Num {
    pub neg: bool,
    pub int: String,
    pub frac: String,
    /// Fraction digits as written (trailing zeros kept).
    pub frac_len_raw: usize,
}

impl Num {
    /// The numeric rule: optional sign, digits, at most one point, at least one digit; at most
    /// 38 significant digits and 28 decimals.
    pub fn parse(s: &str) -> Option<Num> {
        let b = s.as_bytes();
        let mut i = 0;
        let mut neg = false;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            neg = b[i] == b'-';
            i += 1;
        }
        let rest = &s[i..];
        let (ip, fp) = match rest.split_once('.') {
            Some((a, f)) => (a, f),
            None => (rest, ""),
        };
        if ip.is_empty() && fp.is_empty() {
            return None;
        }
        if !ip.bytes().all(|c| c.is_ascii_digit()) || !fp.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let int = ip.trim_start_matches('0').to_string();
        let frac = fp.trim_end_matches('0').to_string();
        if frac.len() > limits::NUMBER_PLACES || int.len() + frac.trim_start_matches('0').len() > limits::NUMBER_DIGITS {
            return None;
        }
        let zero = int.is_empty() && frac.is_empty();
        Some(Num { neg: neg && !zero, int, frac, frac_len_raw: fp.len() })
    }

    pub fn is_zero(&self) -> bool {
        self.int.is_empty() && self.frac.is_empty()
    }

    /// The canonical text: no plus sign, no leading or trailing zeros.
    pub fn canonical(&self) -> String {
        if self.is_zero() {
            return "0".into();
        }
        let mut o = String::new();
        if self.neg {
            o.push('-');
        }
        if self.int.is_empty() {
            o.push('0');
        } else {
            o.push_str(&self.int);
        }
        if !self.frac.is_empty() {
            o.push('.');
            o.push_str(&self.frac);
        }
        o
    }

    /// Order-preserving key: class byte (negative 1, zero 2, positive 3), then the exponent
    /// and the significant digits; for negatives every byte after the class is inverted.
    pub fn key(&self) -> Vec<u8> {
        if self.is_zero() {
            return vec![2];
        }
        let (exp, digits): (i32, String) = if !self.int.is_empty() {
            (self.int.len() as i32, format!("{}{}", self.int, self.frac))
        } else {
            let lead = self.frac.len() - self.frac.trim_start_matches('0').len();
            (-(lead as i32), self.frac.trim_start_matches('0').to_string())
        };
        let mut payload = Vec::with_capacity(5 + digits.len());
        payload.extend_from_slice(&((exp as i64 + 0x8000_0000) as u32).to_be_bytes());
        payload.extend(digits.bytes().map(|d| d - b'0' + 1));
        payload.push(0);
        if self.neg {
            let mut k = vec![1];
            k.extend(payload.iter().map(|b| !b));
            k
        } else {
            let mut k = vec![3];
            k.extend(payload);
            k
        }
    }
}

// ---- dates and times ---------------------------------------------------------------------

pub fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

pub fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if is_leap(y) {
                29
            } else {
                28
            }
        }
    }
}

fn digits(s: &str, n: usize) -> Option<i64> {
    if s.len() != n || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// The stored form of a date, `YYYYMMDD`, of a real calendar day (the WinDev form: digits only,
/// fixed width, so it sorts the same as text and as a number).
pub fn parse_date(s: &str) -> Option<(i64, i64, i64)> {
    if s.len() != 8 || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (y, m, d) = (digits(&s[0..4], 4)?, digits(&s[4..6], 2)?, digits(&s[6..8], 2)?);
    if !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
        return None;
    }
    Some((y, m, d))
}

/// The stored form of a time, `HHMMSSCC` (CC hundredths of a second); the text itself when it is one.
pub fn parse_time(s: &str) -> Option<String> {
    if s.len() != 8 || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (h, mi, se) = (digits(&s[0..2], 2)?, digits(&s[2..4], 2)?, digits(&s[4..6], 2)?);
    if h > 23 || mi > 59 || se > 59 {
        return None;
    }
    Some(s.to_string())
}

/// The stored form of a datetime, `YYYYMMDDHHMMSSCC`, in UTC; the text itself when it is one.
pub fn parse_datetime(s: &str) -> Option<String> {
    if s.len() != 16 || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    parse_date(&s[..8])?;
    parse_time(&s[8..])?;
    Some(s.to_string())
}

/// `YYYY-MM-DD` of a real calendar day: the ISO form of a date, which people and the JSON API
/// use and which the stored form replaced (the move reads it; input in it is converted).
pub fn parse_date_iso(s: &str) -> Option<(i64, i64, i64)> {
    let b = s.as_bytes();
    if !s.is_ascii() || b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let (y, m, d) = (digits(&s[0..4], 4)?, digits(&s[5..7], 2)?, digits(&s[8..10], 2)?);
    if !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
        return None;
    }
    Some((y, m, d))
}

/// `HH:MM:SS` with an optional fraction (the ISO form); returns the normalised text (fraction
/// without trailing zeros) so equal times have equal keys.
pub fn parse_time_iso(s: &str) -> Option<String> {
    let (main, frac) = match s.split_once('.') {
        Some((a, f)) => (a, Some(f)),
        None => (s, None),
    };
    let b = main.as_bytes();
    if !main.is_ascii() || b.len() != 8 || b[2] != b':' || b[5] != b':' {
        return None;
    }
    let (h, mi, se) = (digits(&main[0..2], 2)?, digits(&main[3..5], 2)?, digits(&main[6..8], 2)?);
    if h > 23 || mi > 59 || se > 59 {
        return None;
    }
    let mut out = main.to_string();
    if let Some(f) = frac {
        if f.is_empty() || f.len() > 9 || !f.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let t = f.trim_end_matches('0');
        if !t.is_empty() {
            out.push('.');
            out.push_str(t);
        }
    }
    Some(out)
}

/// `YYYY-MM-DDTHH:MM:SS[.f]Z` (UTC, the ISO form), normalised as `parse_time_iso` does.
pub fn parse_datetime_iso(s: &str) -> Option<String> {
    let body = s.strip_suffix('Z')?;
    let (d, t) = body.split_once('T')?;
    parse_date_iso(d)?;
    let t = parse_time_iso(t)?;
    Some(format!("{}T{}Z", d, t))
}

/// The stored form of an ISO date (`2026-04-01` is `20260401`).
pub fn date_from_iso(s: &str) -> Option<String> {
    parse_date_iso(s).map(|(y, m, d)| format!("{:04}{:02}{:02}", y, m, d))
}

/// The stored form of an ISO time (`07:05:00.5` is `07050050`); None when it is not a time or has
/// more than two fraction digits (they are never rounded).
pub fn time_from_iso(s: &str) -> Option<String> {
    let n = parse_time_iso(s)?;
    let (main, frac) = n.split_once('.').unwrap_or((n.as_str(), ""));
    if frac.len() > 2 {
        return None;
    }
    Some(format!("{}{}{}{:0<2}", &main[0..2], &main[3..5], &main[6..8], frac))
}

/// The stored form of an ISO UTC datetime (`2026-04-01T05:05:00Z` is `2026040105050000`); the `Z`
/// may be left off (it is UTC either way), another offset is not read.
pub fn datetime_from_iso(s: &str) -> Option<String> {
    let body = s.strip_suffix('Z').unwrap_or(s);
    let (d, t) = body.split_once('T')?;
    Some(format!("{}{}", date_from_iso(d)?, time_from_iso(t)?))
}

/// The ISO form of a stored date.
pub fn date_to_iso(s: &str) -> Option<String> {
    parse_date(s).map(|(y, m, d)| format!("{:04}-{:02}-{:02}", y, m, d))
}

/// The ISO form of a stored time; the fraction is shown when it is not zero, without trailing zeros.
pub fn time_to_iso(s: &str) -> Option<String> {
    parse_time(s)?;
    let cc = s[6..8].trim_end_matches('0');
    Some(if cc.is_empty() { format!("{}:{}:{}", &s[0..2], &s[2..4], &s[4..6]) } else { format!("{}:{}:{}.{}", &s[0..2], &s[2..4], &s[4..6], cc) })
}

/// The ISO UTC form of a stored datetime.
pub fn datetime_to_iso(s: &str) -> Option<String> {
    parse_datetime(s)?;
    Some(format!("{}T{}Z", date_to_iso(&s[..8])?, time_to_iso(&s[8..])?))
}

/// The stored form of `s` when `s` is the ISO form of a value of the temporal type `ty`; None when
/// it is not (already stored, invalid, or another type).
pub fn from_iso(ty: &FieldType, s: &str) -> Option<String> {
    match ty {
        FieldType::Date => date_from_iso(s),
        FieldType::Time => time_from_iso(s),
        FieldType::DateTime => datetime_from_iso(s),
        _ => None,
    }
}

/// Text given for a value of `ty` (a query literal, an API or a program's write), read as the
/// stored form: the converted text when it is an ISO value of a temporal type, else None.
pub fn input_form(ty: &FieldType, s: &str) -> Option<String> {
    from_iso(ty, s)
}

/// The ISO form of a stored value of a temporal type; None when `s` is not a valid stored value of
/// `ty` (an invalid value is shown as it is).
pub fn to_iso(ty: &FieldType, s: &str) -> Option<String> {
    match ty {
        FieldType::Date => date_to_iso(s),
        FieldType::Time => time_to_iso(s),
        FieldType::DateTime => datetime_to_iso(s),
        _ => None,
    }
}

/// Number of fraction digits of an ISO time or datetime (trailing zeros not counted) when it is a
/// valid one: the move refuses what has more than two.
pub fn iso_fraction_digits(ty: &FieldType, s: &str) -> Option<usize> {
    let n = match ty {
        FieldType::Time => parse_time_iso(s)?,
        FieldType::DateTime => parse_datetime_iso(s)?,
        _ => return None,
    };
    Some(n.split_once('.').map_or(0, |(_, f)| f.chars().take_while(char::is_ascii_digit).count()))
}

/// Days since 1970-01-01 of a civil date (proleptic Gregorian).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// The stored form of a day given as days since 1970-01-01: `YYYYMMDD`.
pub fn format_date(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{:04}{:02}{:02}", y, m, d)
}

/// The ISO form of a day: `YYYY-MM-DD`.
pub fn iso_date(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{:04}-{:02}-{:02}", y, m, d)
}

/// 0 = Monday ... 6 = Sunday.
pub fn weekday(days: i64) -> i64 {
    (days + 3).rem_euclid(7)
}

/// The local day of a stored UTC datetime in the zone.
pub fn local_days_of_datetime(dt: &str, zone: &oslayer::tz::Zone) -> Option<i64> {
    let t = parse_datetime(dt)?;
    let (y, m, dd) = parse_date(&t[..8])?;
    let secs = digits(&t[8..10], 2)? * 3600 + digits(&t[10..12], 2)? * 60 + digits(&t[12..14], 2)?;
    Some(zone.local_day(days_from_civil(y, m, dd) * 86400 + secs))
}

/// The current UTC time as epoch seconds.
pub fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// The stored form of a UTC time given as epoch seconds: `YYYYMMDDHHMMSS00`.
pub fn format_datetime_utc(secs: i64) -> String {
    let days = secs.div_euclid(86400);
    let r = secs.rem_euclid(86400);
    format!("{}{:02}{:02}{:02}00", format_date(days), r / 3600, (r % 3600) / 60, r % 60)
}

/// The ISO form of a UTC time given as epoch seconds: `2026-04-01T05:05:00Z`.
pub fn iso_datetime_utc(secs: i64) -> String {
    let days = secs.div_euclid(86400);
    let r = secs.rem_euclid(86400);
    format!("{}T{:02}:{:02}:{:02}Z", iso_date(days), r / 3600, (r % 3600) / 60, r % 60)
}

/// The key of the "invalid" section of an index: the raw text.
pub const SECTION_VALID: u8 = 1;
pub const SECTION_INVALID: u8 = 2;

pub fn valid_entry(key: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(key.len() + 1);
    v.push(SECTION_VALID);
    v.extend_from_slice(key);
    v
}

pub fn invalid_entry(raw: &str) -> Vec<u8> {
    let mut v = Vec::with_capacity(raw.len() + 1);
    v.push(SECTION_INVALID);
    v.extend_from_slice(raw.as_bytes());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_keys_order_like_values() {
        let v = ["-100", "-12.5", "-12.25", "-1", "-0.5", "-0.05", "0", "0.001", "0.05", "0.5", "1", "1.5", "2", "10", "12.25", "12.5", "100", "1000000000000"];
        let keys: Vec<Vec<u8>> = v.iter().map(|s| Num::parse(s).unwrap().key()).collect();
        for w in keys.windows(2) {
            assert!(w[0] < w[1], "{:?} {:?}", w[0], w[1]);
        }
        assert_eq!(Num::parse("1.50").unwrap().key(), Num::parse("1.5").unwrap().key());
        assert_eq!(Num::parse("-0").unwrap().key(), Num::parse("0.00").unwrap().key());
    }

    #[test]
    fn dates() {
        assert!(parse_date("20260229").is_none());
        assert!(parse_date("20240229").is_some());
        assert!(parse_date("2026-02-28").is_none(), "the ISO form is not the stored form");
        assert!(parse_date_iso("2026-02-29").is_none());
        assert!(parse_date_iso("2024-02-29").is_some());
        assert_eq!(format_date(days_from_civil(2026, 11, 23)), "20261123");
        assert_eq!(iso_date(days_from_civil(2026, 11, 23)), "2026-11-23");
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(weekday(days_from_civil(2026, 11, 23)), 0);
    }

    #[test]
    fn stored_forms_and_their_iso_views_agree() {
        assert_eq!(date_from_iso("2026-04-01").as_deref(), Some("20260401"));
        assert_eq!(time_from_iso("07:05:00").as_deref(), Some("07050000"));
        assert_eq!(time_from_iso("07:05:00.5").as_deref(), Some("07050050"));
        assert_eq!(time_from_iso("07:05:00.25").as_deref(), Some("07050025"));
        assert_eq!(time_from_iso("07:05:00.250").as_deref(), Some("07050025"), "a trailing zero is not a digit");
        assert_eq!(time_from_iso("07:05:00.123"), None, "three digits are never rounded");
        assert_eq!(datetime_from_iso("2026-04-01T05:05:00Z").as_deref(), Some("2026040105050000"));
        assert_eq!(datetime_from_iso("2026-04-01T05:05:00").as_deref(), Some("2026040105050000"));
        assert_eq!(datetime_from_iso("2026-04-01T05:05:00+02:00"), None);
        assert_eq!(date_to_iso("20260401").as_deref(), Some("2026-04-01"));
        assert_eq!(time_to_iso("07050000").as_deref(), Some("07:05:00"));
        assert_eq!(time_to_iso("07050050").as_deref(), Some("07:05:00.5"));
        assert_eq!(time_to_iso("07050025").as_deref(), Some("07:05:00.25"));
        assert_eq!(datetime_to_iso("2026040105050000").as_deref(), Some("2026-04-01T05:05:00Z"));
        assert_eq!(date_to_iso("2026-04-01"), None);
        assert_eq!(time_to_iso("25:99"), None);
        assert_eq!(datetime_to_iso("20260401"), None);
        for (ty, iso) in [(FieldType::Date, "2026-04-01"), (FieldType::Time, "23:59:59.99"), (FieldType::DateTime, "2026-12-31T23:59:59.01Z")] {
            let stored = from_iso(&ty, iso).unwrap();
            assert_eq!(to_iso(&ty, &stored).as_deref(), Some(iso));
            assert_eq!(ty.validity(&stored), Validity::Value);
            assert_eq!(ty.validity(iso), Validity::Invalid, "the ISO form is no longer a valid stored value");
            assert_eq!(ty.key_input(iso, false), ty.key(&stored, false), "a literal in ISO means the same value");
        }
        assert!(parse_date("é2345678").is_none() && parse_time("é234567").is_none() && parse_date_iso("é026-04-01").is_none());
        // the stored forms sort as text and as numbers
        let (a, b) = (datetime_from_iso("2026-04-09T22:30:15Z").unwrap(), datetime_from_iso("2026-05-01T10:00:00Z").unwrap());
        assert!(a < b && a.parse::<u64>().unwrap() < b.parse::<u64>().unwrap());
        assert_eq!(&a[..8], date_from_iso("2026-04-09").unwrap().as_str(), "a datetime's first eight characters are its date");
    }
}
