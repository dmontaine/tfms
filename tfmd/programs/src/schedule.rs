// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The schedule grammar of a job (scheduler design sections 1 and 3) and its next-run calculation in the
//! database's time zone.
//!
//! ```text
//! every N minutes | every N hours          (N minutes: 1-1440; N hours: 1-168)
//! hourly at :MM
//! daily HH:MM | weekdays HH:MM
//! weekly mon[,wed,...] HH:MM               (mon tue wed thu fri sat sun; or the full names)
//! monthly D HH:MM                          (D is 1-28, or `last`)
//! once YYYY-MM-DD HH:MM
//! <any repeating form> between HH:MM and HH:MM
//! ```
//!
//! Times are the database's local clock.  Summer-time rules: a local time that does not exist that day
//! (the clock jumped over it) runs at the first valid minute after the jump; a local time that happens twice
//! (the clock went back) runs once, at its first occurrence.  `every N minutes|hours` counts elapsed time, so a
//! clock change does not move it - unless it has a window, when the runs are laid out on the local clock from
//! the window's start.  A window is inclusive at both ends and may cross midnight (`between 22:00 and 06:00`).

use std::fmt::Write;

/// Offset of the zone, in seconds east of UTC, at an instant (seconds since the epoch).
pub type OffsetAt<'a> = &'a dyn Fn(i64) -> i32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonthDay {
    Day(u8),
    Last,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pattern {
    /// Elapsed minutes between runs.
    Every { minutes: u32 },
    /// Every hour at this minute.
    Hourly { minute: u32 },
    Daily { tod: u32 },
    Weekdays { tod: u32 },
    /// `days` is a mask: bit 0 = Monday ... bit 6 = Sunday.
    Weekly { days: u8, tod: u32 },
    Monthly { day: MonthDay, tod: u32 },
    /// One local date (days since 1970-01-01) and time.
    Once { day: i64, tod: u32 },
}

/// A parsed schedule.  `tod` and the window are minutes after local midnight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub pattern: Pattern,
    pub window: Option<(u32, u32)>,
}

const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
const FULL_DAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];

pub const FORMS: &str = "every N minutes|hours, hourly at :MM, daily HH:MM, weekdays HH:MM, weekly mon[,wed,...] HH:MM, monthly D|last HH:MM, once YYYY-MM-DD HH:MM, and between HH:MM and HH:MM on a repeating one";

pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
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

pub fn days_in_month(y: i64, m: i64) -> i64 {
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

/// 0 = Monday ... 6 = Sunday.
fn weekday(day: i64) -> u8 {
    (day + 3).rem_euclid(7) as u8 // 1970-01-01 was a Thursday
}

fn hhmm(m: u32) -> String {
    format!("{:02}:{:02}", m / 60, m % 60)
}

fn parse_hhmm(t: &str) -> Result<u32, String> {
    let bad = || format!("{:?} is not a time: write HH:MM, 00:00 to 23:59", t);
    let (h, m) = t.split_once(':').ok_or_else(bad)?;
    if h.is_empty() || h.len() > 2 || m.len() != 2 || !h.bytes().all(|b| b.is_ascii_digit()) || !m.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let (h, m): (u32, u32) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
    if h > 23 || m > 59 {
        return Err(bad());
    }
    Ok(h * 60 + m)
}

impl Spec {
    /// Parses and validates the text of a schedule; the refusal names the problem.
    pub fn parse(text: &str) -> Result<Spec, String> {
        let lower = text.trim().to_ascii_lowercase();
        let mut toks: Vec<&str> = lower.split_whitespace().collect();
        if toks.is_empty() {
            return Err(format!("the schedule is empty: use one of {}", FORMS));
        }
        let mut window = None;
        if let Some(i) = toks.iter().position(|t| *t == "between") {
            let w = &toks[i..];
            if w.len() != 4 || w[2] != "and" {
                return Err("a window is `between HH:MM and HH:MM`, last in the schedule".into());
            }
            let (a, b) = (parse_hhmm(w[1])?, parse_hhmm(w[3])?);
            if a == b {
                return Err("a window must start and end at different times (it is inclusive at both ends)".into());
            }
            window = Some((a, b));
            toks.truncate(i);
        }
        let need = |n: usize, shape: &str| -> Result<(), String> {
            if toks.len() == n {
                Ok(())
            } else {
                Err(format!("`{}` is written `{}`", toks.first().unwrap_or(&""), shape))
            }
        };
        let pattern = match toks.first().copied().unwrap_or("") {
            "every" => {
                need(3, "every N minutes|hours")?;
                let n: u32 = toks[1].parse().map_err(|_| format!("{:?} is not a whole number of minutes or hours", toks[1]))?;
                match toks[2] {
                    "minute" | "minutes" => {
                        if !(1..=1440).contains(&n) {
                            return Err("every N minutes: N is 1 to 1440".into());
                        }
                        Pattern::Every { minutes: n }
                    }
                    "hour" | "hours" => {
                        if !(1..=168).contains(&n) {
                            return Err("every N hours: N is 1 to 168".into());
                        }
                        Pattern::Every { minutes: n * 60 }
                    }
                    u => return Err(format!("every {} {}: the unit is minutes or hours, not {:?}", n, u, u)),
                }
            }
            "hourly" => {
                if toks.len() != 3 || toks[1] != "at" || !toks[2].starts_with(':') {
                    return Err("`hourly` is written `hourly at :MM`".into());
                }
                let m = toks[2][1..].to_string();
                if m.len() != 2 || !m.bytes().all(|b| b.is_ascii_digit()) || m.parse::<u32>().unwrap_or(99) > 59 {
                    return Err(format!("{:?} is not a minute: write :00 to :59", toks[2]));
                }
                Pattern::Hourly { minute: m.parse().unwrap_or(0) }
            }
            "daily" => {
                need(2, "daily HH:MM")?;
                Pattern::Daily { tod: parse_hhmm(toks[1])? }
            }
            "weekdays" => {
                need(2, "weekdays HH:MM")?;
                Pattern::Weekdays { tod: parse_hhmm(toks[1])? }
            }
            "weekly" => {
                need(3, "weekly mon[,wed,...] HH:MM")?;
                let mut mask = 0u8;
                for d in toks[1].split(',') {
                    let i = DAYS.iter().position(|x| *x == d).or_else(|| FULL_DAYS.iter().position(|x| *x == d)).ok_or_else(|| format!("{:?} is not a day: use mon tue wed thu fri sat sun", d))?;
                    if mask & (1 << i) != 0 {
                        return Err(format!("the day {} is given twice", DAYS[i]));
                    }
                    mask |= 1 << i;
                }
                Pattern::Weekly { days: mask, tod: parse_hhmm(toks[2])? }
            }
            "monthly" => {
                need(3, "monthly D HH:MM")?;
                let day = if toks[1] == "last" {
                    MonthDay::Last
                } else {
                    match toks[1].parse::<u8>() {
                        Ok(d) if (1..=28).contains(&d) => MonthDay::Day(d),
                        _ => return Err(format!("{:?} is not a day of the month: monthly takes 1 to 28, or `last` (29 to 31 would skip months)", toks[1])),
                    }
                };
                Pattern::Monthly { day, tod: parse_hhmm(toks[2])? }
            }
            "once" => {
                need(3, "once YYYY-MM-DD HH:MM")?;
                let bad = || format!("{:?} is not a date: write YYYY-MM-DD", toks[1]);
                let p: Vec<&str> = toks[1].split('-').collect();
                if p.len() != 3 || p[0].len() != 4 || p[1].len() != 2 || p[2].len() != 2 {
                    return Err(bad());
                }
                let (y, m, d): (i64, i64, i64) = (p[0].parse().map_err(|_| bad())?, p[1].parse().map_err(|_| bad())?, p[2].parse().map_err(|_| bad())?);
                if !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
                    return Err(format!("{} is not a real date", toks[1]));
                }
                if window.is_some() {
                    return Err("`once` runs one time: it takes no window".into());
                }
                Pattern::Once { day: days_from_civil(y, m, d), tod: parse_hhmm(toks[2])? }
            }
            other => return Err(format!("{:?} is not a schedule: use one of {}", other, FORMS)),
        };
        let spec = Spec { pattern, window };
        if let Some(w) = spec.window {
            let tod = match spec.pattern {
                Pattern::Daily { tod } | Pattern::Weekdays { tod } | Pattern::Weekly { tod, .. } | Pattern::Monthly { tod, .. } => Some(tod),
                _ => None,
            };
            if let Some(t) = tod {
                if !in_window(w, t) {
                    return Err(format!("{} is outside the window {} to {}: it would never run", hhmm(t), hhmm(w.0), hhmm(w.1)));
                }
            }
        }
        Ok(spec)
    }

    /// The canonical text; `parse` reads it back to an equal value.
    pub fn text(&self) -> String {
        let mut s = match &self.pattern {
            Pattern::Every { minutes } if minutes % 60 == 0 => format!("every {} hour{}", minutes / 60, if minutes / 60 == 1 { "" } else { "s" }),
            Pattern::Every { minutes } => format!("every {} minute{}", minutes, if *minutes == 1 { "" } else { "s" }),
            Pattern::Hourly { minute } => format!("hourly at :{:02}", minute),
            Pattern::Daily { tod } => format!("daily {}", hhmm(*tod)),
            Pattern::Weekdays { tod } => format!("weekdays {}", hhmm(*tod)),
            Pattern::Weekly { days, tod } => {
                let names: Vec<&str> = (0..7).filter(|i| days & (1 << i) != 0).map(|i| DAYS[i]).collect();
                format!("weekly {} {}", names.join(","), hhmm(*tod))
            }
            Pattern::Monthly { day, tod } => match day {
                MonthDay::Day(d) => format!("monthly {} {}", d, hhmm(*tod)),
                MonthDay::Last => format!("monthly last {}", hhmm(*tod)),
            },
            Pattern::Once { day, tod } => {
                let (y, m, d) = civil_from_days(*day);
                format!("once {:04}-{:02}-{:02} {}", y, m, d, hhmm(*tod))
            }
        };
        if let Some((a, b)) = self.window {
            let _ = write!(s, " between {} and {}", hhmm(a), hhmm(b));
        }
        s
    }

    /// The first run time strictly after `now_ms`, in ms since the epoch; None when there is none (a `once`
    /// that has passed).
    pub fn next_after(&self, now_ms: u64, offset_at: OffsetAt) -> Option<u64> {
        let now = (now_ms / 1000) as i64;
        if let (Pattern::Every { minutes }, None) = (&self.pattern, self.window) {
            return Some((now + *minutes as i64 * 60) as u64 * 1000);
        }
        let today = (now + offset_at(now) as i64).div_euclid(86400);
        let mut found: Option<i64> = None;
        let mut extra = 0;
        for day in (today - 1)..(today + 400) {
            for local in self.local_times(day) {
                let utc = local_to_utc(local, offset_at);
                if utc > now && found.is_none_or(|f| utc < f) {
                    found = Some(utc);
                }
            }
            if found.is_some() {
                extra += 1;
                if extra > 1 {
                    break;
                }
            }
        }
        found.map(|f| f as u64 * 1000)
    }

    /// The next `count` run times after `from_ms`.
    pub fn next_times(&self, from_ms: u64, count: usize, offset_at: OffsetAt) -> Vec<u64> {
        let mut out = Vec::new();
        let mut t = from_ms;
        while out.len() < count {
            match self.next_after(t, offset_at) {
                Some(n) => {
                    out.push(n);
                    t = n;
                }
                None => break,
            }
        }
        out
    }

    /// The local clock times (seconds since the epoch, as if the local clock were UTC) this schedule lays out
    /// for the local day `day` (a window that crosses midnight lays out its run times past the day's end).
    fn local_times(&self, day: i64) -> Vec<i64> {
        let base = day * 86400;
        let at = |tod: u32| base + tod as i64 * 60;
        let (_, m, d) = civil_from_days(day);
        let wd = weekday(day);
        let w_ok = |t: u32| self.window.is_none_or(|w| in_window(w, t));
        match &self.pattern {
            Pattern::Every { minutes } => {
                let Some((a, b)) = self.window else { return Vec::new() };
                let end = if b > a { b } else { b + 1440 };
                let mut v = Vec::new();
                let mut t = a;
                while t <= end {
                    v.push(at(t));
                    t += minutes;
                }
                v
            }
            Pattern::Hourly { minute } => (0..24).map(|h| h * 60 + minute).filter(|t| w_ok(*t)).map(at).collect(),
            Pattern::Daily { tod } if w_ok(*tod) => vec![at(*tod)],
            Pattern::Weekdays { tod } if wd < 5 && w_ok(*tod) => vec![at(*tod)],
            Pattern::Weekly { days, tod } if days & (1 << wd) != 0 && w_ok(*tod) => vec![at(*tod)],
            Pattern::Monthly { day: md, tod } if w_ok(*tod) => {
                let (y, _, _) = civil_from_days(day);
                let hit = match md {
                    MonthDay::Day(x) => d == *x as i64,
                    MonthDay::Last => d == days_in_month(y, m),
                };
                if hit {
                    vec![at(*tod)]
                } else {
                    Vec::new()
                }
            }
            Pattern::Once { day: od, tod } if *od == day => vec![at(*tod)],
            _ => Vec::new(),
        }
    }
}

fn in_window((a, b): (u32, u32), t: u32) -> bool {
    if a < b {
        t >= a && t <= b
    } else {
        t >= a || t <= b
    }
}

/// The instant (seconds since the epoch) of a local clock reading, by the zone's offsets: a reading that
/// happens twice gives the first; one that does not exist gives the first valid minute after the jump.
pub fn local_to_utc(local: i64, offset_at: OffsetAt) -> i64 {
    let o_before = offset_at(local - 86400) as i64;
    let o_after = offset_at(local + 86400) as i64;
    let mut best: Option<i64> = None;
    for o in [o_before, o_after] {
        let utc = local - o;
        if offset_at(utc) as i64 == o && best.is_none_or(|b| utc < b) {
            best = Some(utc);
        }
    }
    if let Some(b) = best {
        return b;
    }
    // In the gap: the first minute whose offset differs from the one before the jump.
    let mut hi = local - o_before;
    let mut lo = hi - 86400;
    while hi - lo > 60 {
        let mid = lo + ((hi - lo) / 120) * 60;
        if offset_at(mid) as i64 == o_before {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hi
}

/// `YYYY-MM-DD HH:MM +02:00`: the instant in the zone.
pub fn format_local(utc: i64, offset_at: OffsetAt) -> String {
    let o = offset_at(utc) as i64;
    let l = utc + o;
    let (y, m, d) = civil_from_days(l.div_euclid(86400));
    let t = l.rem_euclid(86400);
    format!("{:04}-{:02}-{:02} {:02}:{:02} {}{:02}:{:02}", y, m, d, t / 3600, t / 60 % 60, if o < 0 { '-' } else { '+' }, o.abs() / 3600, o.abs() % 3600 / 60)
}

/// `YYYY-MM-DD HH:MM`: the instant on the zone's clock, with no offset (the `local` of a job's next run).
pub fn format_local_minute(utc: i64, offset_at: OffsetAt) -> String {
    let l = utc + offset_at(utc) as i64;
    let (y, m, d) = civil_from_days(l.div_euclid(86400));
    let t = l.rem_euclid(86400);
    format!("{:04}-{:02}-{:02} {:02}:{:02}", y, m, d, t / 3600, t / 60 % 60)
}

/// An instant as an RFC 3339 UTC string with milliseconds: `2026-11-23T10:15:30.123Z`.
pub fn iso_ms(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", y, m, d, t / 3600, t / 60 % 60, t % 60, ms % 1000)
}

/// An RFC 3339 instant (`2026-11-23T10:15:30Z`, with `.fff` and/or a `+HH:MM` offset) in ms since the epoch.
pub fn parse_instant(s: &str) -> Result<u64, String> {
    let bad = || format!("{:?} is not an RFC 3339 instant: write for example 2026-11-23T10:15:30Z", s);
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' || b[16] != b':' {
        return Err(bad());
    }
    let n = |r: std::ops::Range<usize>| -> Result<i64, String> { s.get(r).filter(|t| t.bytes().all(|c| c.is_ascii_digit())).and_then(|t| t.parse::<i64>().ok()).ok_or_else(bad) };
    let (y, mo, d, h, mi, se) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    if !(1..=12).contains(&mo) || d < 1 || d > days_in_month(y, mo) || h > 23 || mi > 59 || se > 60 {
        return Err(bad());
    }
    let mut rest = &s[19..];
    let mut frac = 0i64;
    if let Some(f) = rest.strip_prefix('.') {
        let digits: String = f.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            return Err(bad());
        }
        let mut three: String = digits.chars().take(3).collect();
        while three.len() < 3 {
            three.push('0');
        }
        frac = three.parse().map_err(|_| bad())?;
        rest = &f[digits.len()..];
    }
    let offset = match rest {
        "Z" | "z" => 0,
        r if r.len() == 6 && (r.starts_with('+') || r.starts_with('-')) && r.as_bytes()[3] == b':' => {
            let (oh, om): (i64, i64) = (r[1..3].parse().map_err(|_| bad())?, r[4..6].parse().map_err(|_| bad())?);
            if oh > 23 || om > 59 {
                return Err(bad());
            }
            (oh * 3600 + om * 60) * if r.starts_with('-') { -1 } else { 1 }
        }
        _ => return Err(bad()),
    };
    let secs = days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + se - offset;
    u64::try_from(secs * 1000 + frac).map_err(|_| bad())
}

/// `YYYY-MM-DD HH:MM` as a local clock reading (seconds, as if the local clock were UTC).
pub fn parse_local_moment(s: &str) -> Result<i64, String> {
    let bad = || format!("{:?} is not a moment: write \"YYYY-MM-DD HH:MM\"", s);
    let (d, t) = s.trim().split_once(' ').ok_or_else(bad)?;
    let p: Vec<&str> = d.split('-').collect();
    if p.len() != 3 || p[0].len() != 4 || p[1].len() != 2 || p[2].len() != 2 {
        return Err(bad());
    }
    let (y, m, dd): (i64, i64, i64) = (p[0].parse().map_err(|_| bad())?, p[1].parse().map_err(|_| bad())?, p[2].parse().map_err(|_| bad())?);
    if !(1..=12).contains(&m) || dd < 1 || dd > days_in_month(y, m) {
        return Err(format!("{} is not a real date", d));
    }
    let tod = parse_hhmm(t.trim())?;
    Ok(days_from_civil(y, m, dd) * 86400 + tod as i64 * 60)
}
