// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The strict patterns of backup names (backup design 1 [B 18]): a database name and a STAMP from a command line or
//! a request are matched against these BEFORE any path is built.  A folder is always `NAME/STAMP`; STAMP is the
//! creation time in UTC, `YYYYMMDD-HHMMSS`.

/// The name of the system database (a backup of it is `backups/system/STAMP`).
pub const SYSTEM: &str = "system";
/// What a folder that was checked and found wrong is called: `FAILED-STAMP`.
pub const FAILED_PREFIX: &str = "FAILED-";
/// The suffix of the folder a backup is made in, renamed when whole.
pub const PARTIAL_SUFFIX: &str = ".partial";

/// A database name a backup may be asked for: a database's name, or `system`.
pub fn valid_db_name(n: &str) -> bool {
    n == SYSTEM || settings::valid_name(n)
}

/// A name a NEW database may be given (`db create`, `backup restore --as`): a database name that is not `system`, does
/// not end in `.prepared` (a prepared copy's folder) or `.prepared.partial`, and does not hold `.before-restore-` (a
/// kept folder of old data): no folder tfmd makes beside a database can be taken for a database (backup stage 3, N27).
pub fn valid_new_db_name(n: &str) -> bool {
    settings::valid_name(n) && n != SYSTEM && !n.ends_with(".prepared") && !n.ends_with(".prepared.partial") && !n.contains(".before-restore-")
}

/// The clock now, in milliseconds since the epoch.
pub fn ms_now() -> u64 {
    journal::audit::now_ms()
}

/// Days since 1970-01-01 of a civil date (proleptic Gregorian), and back.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// The STAMP of an instant (milliseconds since the epoch): `YYYYMMDD-HHMMSS` in UTC.
pub fn stamp_of(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let r = secs.rem_euclid(86_400);
    format!("{:04}{:02}{:02}-{:02}{:02}{:02}", y, m, d, r / 3600, (r % 3600) / 60, r % 60)
}

/// The instant (seconds since the epoch) a STAMP names; None when it is not one.
pub fn secs_of_stamp(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 15 || b[8] != b'-' || !b.iter().enumerate().all(|(i, c)| i == 8 || c.is_ascii_digit()) {
        return None;
    }
    let n = |a: usize, z: usize| s[a..z].parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (n(0, 4)?, n(4, 6)?, n(6, 8)?, n(9, 11)?, n(11, 13)?, n(13, 15)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 59 {
        return None;
    }
    let days = days_from_civil(y, mo, d);
    // a date that does not exist (31 February) is not a stamp
    if civil_from_days(days) != (y, mo, d) {
        return None;
    }
    Some(days * 86_400 + h * 3600 + mi * 60 + se)
}

/// True for a STAMP.
pub fn valid_stamp(s: &str) -> bool {
    secs_of_stamp(s).is_some()
}

/// A folder name under `backups/NAME/`: `(failed, stamp)` for `STAMP` and `FAILED-STAMP`, None for anything else.
pub fn parse_folder(name: &str) -> Option<(bool, &str)> {
    if let Some(s) = name.strip_prefix(FAILED_PREFIX) {
        return valid_stamp(s).then_some((true, s));
    }
    valid_stamp(name).then_some((false, name))
}

/// An instant as an RFC 3339 text in UTC (`2026-11-25T03:30:00Z`).
pub fn iso(ms: u64) -> String {
    let st = stamp_of(ms);
    format!("{}-{}-{}T{}:{}:{}Z", &st[0..4], &st[4..6], &st[6..8], &st[9..11], &st[11..13], &st[13..15])
}

/// The instant (milliseconds) of an RFC 3339 text with an offset (`2026-11-25T03:30:00Z`, `...+01:00`); None otherwise.
pub fn ms_of_iso(t: &str) -> Option<u64> {
    let t = t.trim();
    if t.len() < 20 || !t.is_char_boundary(19) {
        return None;
    }
    let (date, rest) = t.split_once(['T', 't'])?;
    let (y, rest_d) = date.split_once('-')?;
    let (mo, d) = rest_d.split_once('-')?;
    let (y, mo, d): (i64, i64, i64) = (y.parse().ok()?, mo.parse().ok()?, d.parse().ok()?);
    let tz_at = rest.find(['Z', 'z', '+', '-'])?;
    let (clock, tz) = rest.split_at(tz_at);
    let clock = clock.split('.').next()?;
    let mut it = clock.split(':');
    let (h, mi, se): (i64, i64, i64) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    if it.next().is_some() || !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    let off: i64 = match tz {
        "Z" | "z" => 0,
        o => {
            let sign = if o.starts_with('-') { -1 } else { 1 };
            let (oh, om) = o[1..].split_once(':')?;
            sign * (oh.parse::<i64>().ok()? * 3600 + om.parse::<i64>().ok()? * 60)
        }
    };
    let secs = days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + se - off;
    u64::try_from(secs).ok().map(|s| s * 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stamp_is_the_utc_time_and_back() {
        assert_eq!(stamp_of(0), "19700101-000000");
        assert_eq!(stamp_of(1_764_041_400_000), "20251125-033000");
        assert_eq!(secs_of_stamp("20251125-033000"), Some(1_764_041_400));
        assert_eq!(iso(1_764_041_400_000), "2025-11-25T03:30:00Z");
        assert_eq!(ms_of_iso("2025-11-25T03:30:00Z"), Some(1_764_041_400_000));
        assert_eq!(ms_of_iso("2025-11-25T04:30:00+01:00"), Some(1_764_041_400_000));
    }

    #[test]
    fn strict_patterns_refuse_what_is_not_a_stamp_or_a_name() {
        for bad in ["", "2025", "20251125033000", "20251125-0330", "20251301-000000", "20250231-000000", "../etc", "20251125-033000x", "FAILED-", "2025112a-033000"] {
            assert!(!valid_stamp(bad), "{}", bad);
        }
        assert_eq!(parse_folder("FAILED-20251125-033000"), Some((true, "20251125-033000")));
        assert_eq!(parse_folder("20251125-033000.partial"), None);
        assert!(valid_db_name("system") && valid_db_name("main") && valid_db_name("a.b-c_d"));
        for bad in ["", "../x", "A", "a/b", ".a", "a b", &"x".repeat(65)] {
            assert!(!valid_db_name(bad), "{}", bad);
        }
    }
}
