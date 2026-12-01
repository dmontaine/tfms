// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Time zones: `UTC`, a fixed offset (`+02:00`), or a name from the system's zone database
//! (`Europe/Paris`, read from `/usr/share/zoneinfo` as a TZif file, versions 1 to 4, with the
//! POSIX footer rule for dates past the last transition).

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// month 1-12, week 1-5 (5 = last), weekday 0 = Sunday, seconds after local midnight
    month: i64,
    week: i64,
    day: i64,
    time: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posix {
    std_off: i32,
    dst: Option<(i32, Rule, Rule)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Zone {
    Fixed(i32),
    Table { name: String, trans: Vec<i64>, idx: Vec<u8>, offs: Vec<i32>, footer: Option<Posix> },
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

fn year_of(secs: i64) -> i64 {
    let z = secs.div_euclid(86400) + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    if mp < 10 {
        y
    } else {
        y + 1
    }
}

fn dim(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
    }
}

impl Rule {
    /// Seconds since the epoch (as if the local clock were UTC) of the rule in year `y`.
    fn local_secs(&self, y: i64) -> i64 {
        let first = days_from_civil(y, self.month, 1);
        let wd_first = (first + 4).rem_euclid(7); // 1970-01-01 was a Thursday
        let mut d = 1 + (self.day - wd_first).rem_euclid(7) + (self.week - 1) * 7;
        while d > dim(y, self.month) {
            d -= 7;
        }
        (first + d - 1) * 86400 + self.time
    }
}

impl Posix {
    fn offset_at(&self, utc: i64) -> i32 {
        let Some((dst_off, start, end)) = &self.dst else { return self.std_off };
        let y = year_of(utc + self.std_off as i64);
        let s = start.local_secs(y) - self.std_off as i64;
        let e = end.local_secs(y) - *dst_off as i64;
        let in_dst = if s < e { utc >= s && utc < e } else { utc >= s || utc < e };
        if in_dst {
            *dst_off
        } else {
            self.std_off
        }
    }
}

fn parse_hms(s: &str) -> Option<i64> {
    let (neg, s) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let mut it = s.split(':');
    let h: i64 = it.next()?.parse().ok()?;
    let m: i64 = it.next().map_or(Some(0), |x| x.parse().ok())?;
    let sec: i64 = it.next().map_or(Some(0), |x| x.parse().ok())?;
    let v = h * 3600 + m * 60 + sec;
    Some(if neg { -v } else { v })
}

fn take_name(s: &str) -> Option<(&str, &str)> {
    if let Some(r) = s.strip_prefix('<') {
        let e = r.find('>')?;
        return Some((&r[..e], &r[e + 1..]));
    }
    let e = s.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(s.len());
    if e < 3 {
        return None;
    }
    Some((&s[..e], &s[e..]))
}

fn take_off(s: &str) -> (&str, &str) {
    let e = s.find(|c: char| !(c.is_ascii_digit() || c == ':' || c == '+' || c == '-')).unwrap_or(s.len());
    (&s[..e], &s[e..])
}

fn parse_rule(s: &str) -> Option<Rule> {
    let (d, t) = match s.split_once('/') {
        Some((d, t)) => (d, parse_hms(t)?),
        None => (s, 7200),
    };
    let r = d.strip_prefix('M')?;
    let mut it = r.split('.');
    Some(Rule { month: it.next()?.parse().ok()?, week: it.next()?.parse().ok()?, day: it.next()?.parse().ok()?, time: t })
}

fn parse_posix(s: &str) -> Option<Posix> {
    let (_, rest) = take_name(s)?;
    let (off, rest) = take_off(rest);
    let std_off = -(parse_hms(off)? as i32);
    if rest.is_empty() {
        return Some(Posix { std_off, dst: None });
    }
    let (_, rest) = take_name(rest)?;
    let (doff, rest) = take_off(rest);
    let dst_off = if doff.is_empty() { std_off + 3600 } else { -(parse_hms(doff)? as i32) };
    let rules = rest.strip_prefix(',')?;
    let (a, b) = rules.split_once(',')?;
    Some(Posix { std_off, dst: Some((dst_off, parse_rule(a)?, parse_rule(b)?)) })
}

fn be32(b: &[u8], at: usize) -> Option<i64> {
    Some(i32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?) as i64)
}

fn be64(b: &[u8], at: usize) -> Option<i64> {
    Some(i64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

fn parse_tzif(name: &str, b: &[u8]) -> Option<Zone> {
    if b.get(0..4)? != b"TZif" {
        return None;
    }
    let version = *b.get(4)?;
    let counts = |at: usize| -> Option<[usize; 6]> {
        let mut c = [0usize; 6];
        for (i, slot) in c.iter_mut().enumerate() {
            *slot = be32(b, at + 20 + 4 * i)? as usize;
        }
        Some(c)
    };
    // [isutcnt, isstdcnt, leapcnt, timecnt, typecnt, charcnt]
    let c1 = counts(0)?;
    let block1 = c1[3] * 4 + c1[3] + c1[4] * 6 + c1[5] + c1[2] * 8 + c1[1] + c1[0];
    let (start, tsz, c) = if version >= b'2' {
        let h2 = 44 + block1;
        if b.get(h2..h2 + 4)? != b"TZif" {
            return None;
        }
        (h2 + 44, 8usize, counts(h2)?)
    } else {
        (44, 4usize, c1)
    };
    let (timecnt, typecnt, charcnt, leapcnt, isstd, isut) = (c[3], c[4], c[5], c[2], c[1], c[0]);
    let mut at = start;
    let mut trans = Vec::with_capacity(timecnt);
    for i in 0..timecnt {
        trans.push(if tsz == 8 { be64(b, at + i * 8)? } else { be32(b, at + i * 4)? });
    }
    at += timecnt * tsz;
    let idx = b.get(at..at + timecnt)?.to_vec();
    at += timecnt;
    let mut offs = Vec::with_capacity(typecnt);
    for i in 0..typecnt {
        offs.push(be32(b, at + i * 6)? as i32);
    }
    at += typecnt * 6 + charcnt + leapcnt * (tsz + 4) + isstd + isut;
    let footer = if tsz == 8 {
        let rest = b.get(at..)?;
        let rest = rest.strip_prefix(b"\n")?;
        let e = rest.iter().position(|&x| x == b'\n')?;
        std::str::from_utf8(&rest[..e]).ok().and_then(parse_posix)
    } else {
        None
    };
    if offs.is_empty() {
        return None;
    }
    Some(Zone::Table { name: name.to_string(), trans, idx, offs, footer })
}

impl Default for Zone {
    fn default() -> Zone {
        Zone::UTC
    }
}

impl Zone {
    pub const UTC: Zone = Zone::Fixed(0);

    /// `UTC`, `+HH:MM` / `-HH:MM`, or a zone database name.
    pub fn parse(s: &str) -> Option<Zone> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("utc") || s == "Z" {
            return Some(Zone::UTC);
        }
        if let Some(sign) = match s.as_bytes().first()? {
            b'+' => Some(1),
            b'-' => Some(-1),
            _ => None,
        } {
            let (h, m) = s[1..].split_once(':')?;
            if h.len() != 2 || m.len() != 2 {
                return None;
            }
            let (h, m): (i32, i32) = (h.parse().ok()?, m.parse().ok()?);
            if h > 14 || m > 59 {
                return None;
            }
            return Some(Zone::Fixed(sign * (h * 3600 + m * 60)));
        }
        if s.is_empty() || s.len() > 64 || s.starts_with('/') || s.contains("..") || !s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'/' | b'_' | b'+' | b'-')) {
            return None;
        }
        for dir in ["/usr/share/zoneinfo", "/usr/lib/zoneinfo", "/usr/share/lib/zoneinfo"] {
            let p: PathBuf = [dir, s].iter().collect();
            if let Ok(bytes) = std::fs::read(&p) {
                return parse_tzif(s, &bytes);
            }
        }
        None
    }

    /// The server's own time zone: `TZ` when it names one, else the one `/etc/localtime` is (a link into the zone
    /// database, or the zone file itself), else UTC.  The nightly backup runs by this clock.
    pub fn server() -> Zone {
        if let Ok(t) = std::env::var("TZ") {
            if let Some(z) = Zone::parse(t.trim().trim_start_matches(':')) {
                return z;
            }
        }
        if let Ok(target) = std::fs::read_link("/etc/localtime") {
            let s = target.to_string_lossy().into_owned();
            if let Some(i) = s.find("zoneinfo/") {
                if let Some(z) = Zone::parse(&s[i + "zoneinfo/".len()..]) {
                    return z;
                }
            }
        }
        if let Ok(bytes) = std::fs::read("/etc/localtime") {
            if let Some(z) = parse_tzif("localtime", &bytes) {
                return z;
            }
        }
        Zone::UTC
    }

    /// The text that `parse` reads back.
    pub fn name(&self) -> String {
        match self {
            Zone::Fixed(0) => "UTC".into(),
            Zone::Fixed(o) => format!("{}{:02}:{:02}", if *o < 0 { '-' } else { '+' }, o.abs() / 3600, (o.abs() % 3600) / 60),
            Zone::Table { name, .. } => name.clone(),
        }
    }

    /// Seconds east of UTC at the instant `utc` (seconds since the epoch).
    pub fn offset_at(&self, utc: i64) -> i32 {
        match self {
            Zone::Fixed(o) => *o,
            Zone::Table { trans, idx, offs, footer, .. } => {
                if let (Some(last), Some(f)) = (trans.last(), footer) {
                    if utc >= *last {
                        return f.offset_at(utc);
                    }
                }
                match trans.partition_point(|t| *t <= utc) {
                    0 => offs[0],
                    n => offs[idx[n - 1] as usize % offs.len()],
                }
            }
        }
    }

    /// The local day (days since 1970-01-01) at the instant `utc`.
    pub fn local_day(&self, utc: i64) -> i64 {
        (utc + self.offset_at(utc) as i64).div_euclid(86400)
    }

    /// The instant of local midnight at the start of local day `day`.
    pub fn midnight_utc(&self, day: i64) -> i64 {
        let guess = day * 86400;
        let o1 = self.offset_at(guess - self.offset_at(guess) as i64);
        guess - o1 as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_and_names() {
        assert_eq!(Zone::parse("+05:30").unwrap().offset_at(0), 19800);
        assert_eq!(Zone::parse("utc").unwrap().name(), "UTC");
        assert!(Zone::parse("../etc/passwd").is_none());
        assert!(Zone::parse("Mars/Olympus").is_none());
        if let Some(z) = Zone::parse("Europe/Paris") {
            let jan = 1_767_225_600; // 2026-01-01
            let jul = 1_782_864_000; // 2026-07-01
            assert_eq!(z.offset_at(jan), 3600);
            assert_eq!(z.offset_at(jul), 7200);
            assert_eq!(z.offset_at(4_102_444_800 + 15_552_000), 7200, "2100 summer, by the footer rule");
        }
    }
}
