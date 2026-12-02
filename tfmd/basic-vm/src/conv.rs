// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Dates, times, FMT, OCONV and ICONV.  Day numbers count from 31 Dec 1967 (day 0), as the
//! internal date of the language; stored dates are the digits `YYYYMMDD` (the ISO readers stay for
//! text a program writes in the ISO form).

use text::Decimal;

const MV_OFFSET: i64 = 732;
const MONTHS: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];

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

pub(crate) fn valid_date(y: i64, m: i64, d: i64) -> bool {
    (1..=12).contains(&m) && d >= 1 && civil_from_days(days_from_civil(y, m, d)) == (y, m, d)
}

pub fn mv_to_ymd(n: i64) -> (i64, i64, i64) {
    civil_from_days(n - MV_OFFSET)
}

pub fn mv_to_iso(n: i64) -> String {
    let (y, m, d) = mv_to_ymd(n);
    format!("{:04}-{:02}-{:02}", y, m, d)
}

pub fn iso_to_mv(s: &str) -> Option<i64> {
    let b: Vec<&str> = s.split('-').collect();
    if b.len() != 3 || b[0].len() != 4 {
        return None;
    }
    let (y, m, d) = (b[0].parse::<i64>().ok()?, b[1].parse::<i64>().ok()?, b[2].parse::<i64>().ok()?);
    if !valid_date(y, m, d) {
        return None;
    }
    Some(days_from_civil(y, m, d) + MV_OFFSET)
}

// ---- the stored forms (WinDev: digits only, fixed width) ----------------------------------------
//
// A date is `YYYYMMDD`, a time `HHMMSSCC` (CC hundredths), a datetime `YYYYMMDDHHMMSSCC` in UTC.  A
// program that hands over the ISO form (`2026-04-01`, `07:05:00`, `2026-04-01T05:05:00Z`) means the
// same value, so the readers below take either; what a program is given and what it writes is the
// stored form.

#[cfg(feature = "store")]
fn catalog_type(kind: crate::value::TagKind) -> Option<catalog::FieldType> {
    match kind {
        crate::value::TagKind::Date => Some(catalog::FieldType::Date),
        crate::value::TagKind::Time => Some(catalog::FieldType::Time),
        crate::value::TagKind::DateTime => Some(catalog::FieldType::DateTime),
        _ => None,
    }
}

/// The stored form of text given for a date, time or datetime value: the text when it is the stored
/// form, the converted text when it is ISO, None when it is neither (a time with more than two
/// fraction digits is not converted: it would be rounded).
#[cfg(feature = "store")]
pub fn temporal_stored(kind: crate::value::TagKind, s: &str) -> Option<String> {
    let t = catalog_type(kind)?;
    if t.validity(s) == catalog::Validity::Value {
        return Some(s.to_string());
    }
    catalog::value::from_iso(&t, s)
}

/// The ISO form of a stored date, time or datetime (None when `s` is not a valid stored value).
#[cfg(feature = "store")]
pub fn temporal_iso(kind: crate::value::TagKind, s: &str) -> Option<String> {
    catalog::value::to_iso(&catalog_type(kind)?, s)
}

/// `YYYYMMDD` of an MV day number.
pub fn mv_to_stored(n: i64) -> String {
    let (y, m, d) = mv_to_ymd(n);
    format!("{:04}{:02}{:02}", y, m, d)
}

/// The MV day number of a stored date `YYYYMMDD` (the ISO form is not read here: see `date_to_mv`).
pub fn stored_to_mv(s: &str) -> Option<i64> {
    if s.len() != 8 || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (y, m, d) = (s[0..4].parse::<i64>().ok()?, s[4..6].parse::<i64>().ok()?, s[6..8].parse::<i64>().ok()?);
    if !valid_date(y, m, d) {
        return None;
    }
    Some(days_from_civil(y, m, d) + MV_OFFSET)
}

/// The MV day number of a date given as `YYYYMMDD` or as ISO `YYYY-MM-DD`.
pub fn date_to_mv(s: &str) -> Option<i64> {
    stored_to_mv(s).or_else(|| iso_to_mv(s))
}

/// The stored form `HHMMSS00` of a number of seconds into the day.
pub fn secs_to_stored_time(n: i64) -> String {
    let n = n.rem_euclid(86400);
    format!("{:02}{:02}{:02}00", n / 3600, n % 3600 / 60, n % 60)
}

/// Whole seconds into the day of a stored time `HHMMSSCC` (hundredths are dropped).
pub fn stored_time_to_secs(s: &str) -> Option<i64> {
    if s.len() != 8 || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (h, m, sec) = (s[0..2].parse::<i64>().ok()?, s[2..4].parse::<i64>().ok()?, s[4..6].parse::<i64>().ok()?);
    if h > 23 || m > 59 || sec > 59 {
        return None;
    }
    Some(h * 3600 + m * 60 + sec)
}

/// The seconds into the day of a time given as `HHMMSSCC` or as ISO `HH:MM[:SS]`.
pub fn time_to_secs(s: &str) -> Option<i64> {
    stored_time_to_secs(s).or_else(|| iso_time_to_secs(s))
}

/// Day number and seconds of a datetime given as `YYYYMMDDHHMMSSCC` or as ISO `YYYY-MM-DDTHH:MM:SS`.
pub fn datetime_to_parts(s: &str) -> Option<(i64, i64)> {
    if s.len() == 16 && s.bytes().all(|c| c.is_ascii_digit()) {
        return Some((stored_to_mv(&s[..8])?, stored_time_to_secs(&s[8..])?));
    }
    let body = s.strip_suffix('Z').unwrap_or(s);
    let (d, t) = body.split_once('T')?;
    Some((iso_to_mv(d)?, iso_time_to_secs(t.split('.').next().unwrap_or(t))?))
}

/// The stored datetime of a day number and seconds into the day.
pub fn parts_to_stored_datetime(day: i64, secs: i64) -> String {
    format!("{}{}", mv_to_stored(day), secs_to_stored_time(secs))
}

pub fn secs_to_iso_time(n: i64) -> String {
    let n = n.rem_euclid(86400);
    format!("{:02}:{:02}:{:02}", n / 3600, n % 3600 / 60, n % 60)
}

pub fn iso_time_to_secs(s: &str) -> Option<i64> {
    let p: Vec<&str> = s.split(':').collect();
    if p.len() < 2 || p.len() > 3 {
        return None;
    }
    let h = p[0].parse::<i64>().ok()?;
    let m = p[1].parse::<i64>().ok()?;
    let sec = if p.len() == 3 { p[2].parse::<i64>().ok()? } else { 0 };
    if h > 23 || m > 59 || sec > 59 {
        return None;
    }
    Some(h * 3600 + m * 60 + sec)
}

pub(crate) fn pad_dec(d: &Decimal, places: usize) -> String {
    let r = d.round(places.min(28) as u8);
    let s = r.to_string_precision(28);
    let (neg, body) = match s.strip_prefix('-') {
        Some(b) => (true, b.to_string()),
        None => (false, s),
    };
    let (ip, fp) = match body.split_once('.') {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (body, String::new()),
    };
    let mut f = fp;
    while f.len() < places {
        f.push('0');
    }
    let zero = r.is_zero();
    format!("{}{}{}{}", if neg && !zero { "-" } else { "" }, ip, if places > 0 { "." } else { "" }, f)
}

fn thousands(s: &str) -> String {
    let (neg, body) = match s.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, s),
    };
    let (ip, fp) = match body.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (body, None),
    };
    let mut out = String::new();
    for (i, c) in ip.chars().enumerate() {
        if i > 0 && (ip.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{}{}{}", if neg { "-" } else { "" }, out, fp.map(|f| format!(".{}", f)).unwrap_or_default())
}

fn pow10(n: usize) -> Decimal {
    let mut d = Decimal::from_i64(1);
    for _ in 0..n {
        d = d.mul(&Decimal::from_i64(10)).unwrap_or(d);
    }
    d
}

/// FMT: width, justification, optional precision and fill.  `10L`, `5R`, `R#5`, `R2#10`, `C#20`, `R*8`.
pub fn fmt(value: &str, spec: &str) -> Result<String, String> {
    let c: Vec<char> = spec.chars().collect();
    let mut i = 0;
    let digits = |i: &mut usize| -> Option<usize> {
        let st = *i;
        while *i < c.len() && c[*i].is_ascii_digit() {
            *i += 1;
        }
        if *i > st {
            c[st..*i].iter().collect::<String>().parse().ok()
        } else {
            None
        }
    };
    let d1 = digits(&mut i);
    let mut just = 'L';
    let mut have_j = false;
    if i < c.len() && matches!(c[i].to_ascii_uppercase(), 'L' | 'R' | 'C' | 'T') {
        just = c[i].to_ascii_uppercase();
        have_j = true;
        i += 1;
    }
    let d2 = digits(&mut i);
    let mut fill = ' ';
    let mut have_fill = false;
    if i < c.len() && matches!(c[i], '#' | '*' | '%' | '0' | '-' | '.') {
        fill = match c[i] {
            '#' => ' ',
            '%' => '0',
            o => o,
        };
        have_fill = true;
        i += 1;
    }
    let d3 = digits(&mut i);
    if i < c.len() || (!have_j && d1.is_none()) {
        return Err(format!("unknown format {:?}", spec));
    }
    let (width, prec) = match (d1, d2, d3) {
        (_, p, Some(w)) => (w, p),
        (Some(w), p, None) => (w, if have_fill { p } else { p }),
        // `R2` with no width and no fill: the 2 is the decimals (60 gives 60.00), whether or not a width follows
        (None, Some(p), None) if have_j && !have_fill => (0, Some(p)),
        (None, Some(w), None) if !have_fill => (w, None),
        (None, p, None) => (0, p),
    };
    let mut v = value.to_string();
    if let (Some(p), Ok(d)) = (prec, Decimal::parse(value)) {
        if !value.is_empty() {
            v = pad_dec(&d, p);
        }
    }
    // Widths are display columns (design section 8): a CJK character takes two, a combining mark
    // none, and a grapheme cluster is never split.
    let mut len = text::width::display_width(&v);
    if width == 0 || len == width {
        return Ok(v);
    }
    if just == 'T' {
        // text justification: break at spaces into text-mark separated lines
        return Ok(text::layout::fmt(&v, &format!("{}'{}'T", width, fill)));
    }
    if len > width {
        let gs: Vec<&str> = text::grapheme::graphemes(&v).collect();
        let mut kept: Vec<&str> = Vec::new();
        let mut cols = 0;
        let order: Box<dyn Iterator<Item = &&str>> = if just == 'R' { Box::new(gs.iter().rev()) } else { Box::new(gs.iter()) };
        for g in order {
            let gw = text::width::cluster_width(g);
            if cols + gw > width {
                break;
            }
            cols += gw;
            kept.push(g);
        }
        if just == 'R' {
            kept.reverse();
        }
        v = kept.concat();
        len = cols;
    }
    let pad = width - len;
    let f = |n: usize| std::iter::repeat_n(fill, n).collect::<String>();
    Ok(match just {
        'R' => format!("{}{}", f(pad), v),
        'C' => format!("{}{}{}", f(pad / 2), v, f(pad - pad / 2)),
        _ => format!("{}{}", v, f(pad)),
    })
}

fn mv_name_date(n: i64, sep: Option<char>, year_digits: usize, parts: &str) -> String {
    let (y, m, d) = mv_to_ymd(n);
    let ys = if year_digits == 2 { format!("{:02}", y.rem_euclid(100)) } else { format!("{:04}", y) };
    match parts {
        "Y" => return ys,
        "M" => return m.to_string(),
        "D" => return d.to_string(),
        "MA" => return MONTHS[(m - 1) as usize].to_string(),
        _ => {}
    }
    match sep {
        Some(s) => format!("{:02}{}{:02}{}{}", m, s, d, s, ys),
        None => format!("{:02} {} {}", d, MONTHS[(m - 1) as usize], ys),
    }
}

/// OCONV: dates (`D`, `D2`, `D/`, `D4-`, `DY`, `DM`, `DD`), money (`MD2`, `MD2,`, `MD2$`, `MR2`), time (`MT`, `MTS`), case.
pub fn oconv(value: &str, code: &str) -> Result<String, String> {
    if code.is_empty() {
        return Ok(value.to_string());
    }
    let up = code.to_ascii_uppercase();
    if up.starts_with('D') {
        if value.is_empty() {
            return Ok(String::new());
        }
        let Ok(d) = Decimal::parse(value) else { return Ok(value.to_string()) };
        let n = d.trunc().to_i64().ok_or("date out of range")?;
        let rest = &up[1..];
        for p in ["Y", "MA", "M", "D"] {
            if rest == p {
                return Ok(mv_name_date(n, None, 4, p));
            }
        }
        let mut yd = 4;
        let mut sep = None;
        for ch in rest.chars() {
            match ch {
                '2' => yd = 2,
                '4' => yd = 4,
                '/' | '-' | '.' | ' ' => sep = Some(ch),
                _ => return Err(format!("unknown date conversion {:?}", code)),
            }
        }
        return Ok(mv_name_date(n, sep, yd, ""));
    }
    if up.starts_with("MD") || up.starts_with("MR") {
        let rest = &up[2..];
        let nd: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        let n: usize = if nd.is_empty() { 0 } else { nd.parse().map_err(|_| "bad scale")? };
        let flags: Vec<char> = rest[nd.len()..].chars().collect();
        if value.is_empty() {
            return Ok(String::new());
        }
        let Ok(d) = Decimal::parse(value) else { return Ok(value.to_string()) };
        if flags.contains(&'Z') && d.is_zero() {
            return Ok(String::new());
        }
        let scaled = d.div(&pow10(n)).map_err(|e| e.to_string())?;
        let mut s = pad_dec(&scaled, n);
        if flags.contains(&',') {
            s = thousands(&s);
        }
        if flags.contains(&'$') {
            s = match s.strip_prefix('-') {
                Some(b) => format!("-${}", b),
                None => format!("${}", s),
            };
        }
        return Ok(s);
    }
    if up.starts_with("MT") {
        let Ok(d) = Decimal::parse(value) else { return Ok(value.to_string()) };
        let n = d.trunc().to_i64().ok_or("time out of range")?;
        let secs = up.contains('S');
        return Ok(if secs { secs_to_iso_time(n) } else { secs_to_iso_time(n)[..5].to_string() });
    }
    match up.as_str() {
        "MCU" => Ok(text::textfn::upcase(value)),
        "MCL" => Ok(text::textfn::downcase(value)),
        _ => Err(format!("unknown conversion {:?}", code)),
    }
}

/// ICONV: dates to day numbers, money to scaled integers, times to seconds.  `None` = invalid input.
pub fn iconv(value: &str, code: &str) -> Result<Option<String>, String> {
    if code.is_empty() {
        return Ok(Some(value.to_string()));
    }
    let up = code.to_ascii_uppercase();
    if up.starts_with('D') {
        if value.is_empty() {
            return Ok(Some(String::new()));
        }
        let v = value.trim();
        if let Some(n) = iso_to_mv(v) {
            return Ok(Some(n.to_string()));
        }
        // dd MMM yyyy
        let p: Vec<&str> = v.split_whitespace().collect();
        if p.len() == 3 {
            if let (Ok(d), Some(m), Ok(y)) = (p[0].parse::<i64>(), MONTHS.iter().position(|x| x.eq_ignore_ascii_case(p[1])), p[2].parse::<i64>()) {
                let y = if p[2].len() == 2 { if y < 50 { 2000 + y } else { 1900 + y } } else { y };
                if valid_date(y, m as i64 + 1, d) {
                    return Ok(Some((days_from_civil(y, m as i64 + 1, d) + MV_OFFSET).to_string()));
                }
            }
        }
        // mm/dd/yyyy and mm-dd-yyyy
        let q: Vec<&str> = v.split(['/', '-', '.']).collect();
        if q.len() == 3 {
            if let (Ok(m), Ok(d), Ok(y)) = (q[0].parse::<i64>(), q[1].parse::<i64>(), q[2].parse::<i64>()) {
                let y = if q[2].len() == 2 { if y < 50 { 2000 + y } else { 1900 + y } } else { y };
                if valid_date(y, m, d) {
                    return Ok(Some((days_from_civil(y, m, d) + MV_OFFSET).to_string()));
                }
            }
        }
        return Ok(None);
    }
    if up.starts_with("MD") || up.starts_with("MR") {
        let rest = &up[2..];
        let nd: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        let n: usize = if nd.is_empty() { 0 } else { nd.parse().map_err(|_| "bad scale")? };
        let cleaned: String = value.chars().filter(|c| !matches!(c, ',' | '$')).collect();
        let Ok(d) = Decimal::parse(&cleaned) else { return Ok(None) };
        let scaled = d.mul(&pow10(n)).map_err(|e| e.to_string())?.round(0);
        return Ok(Some(scaled.to_string_precision(0)));
    }
    if up.starts_with("MT") {
        return Ok(iso_time_to_secs(value.trim()).map(|n| n.to_string()));
    }
    Err(format!("unknown conversion {:?}", code))
}
