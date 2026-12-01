// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The nightly schedule (backup design 2): `backup_time` (03:30 as delivered: 02:30 falls in the gap or the
//! repeat on the days clocks change in the United States and Europe, 03:30 in neither) in the SERVER'S time zone -
//! one run covers every database - as a system job with the missed-run rule `run once`: a server that was off at
//! night backs up when it starts, once, never a burst.
//!
//! The run's own record is the backups: a database is due when the last scheduled instant is later than its newest
//! backup.  A database that never had a backup is due at its next scheduled instant (a new database has its first
//! backup when it is made, `tfmd db create`), not at a start.

use oslayer::tz::Zone;

/// `HH:MM` as hour and minute; None when it is not a time of day.
pub fn parse_time(s: &str) -> Option<(u32, u32)> {
    let (h, m) = s.trim().split_once(':')?;
    if h.len() != 2 || m.len() != 2 {
        return None;
    }
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

/// The instant (seconds since the epoch) of `h:m` local time on local day `day` (days since 1970-01-01).
pub fn at_on(zone: &Zone, day: i64, h: u32, m: u32) -> i64 {
    let local = day * 86_400 + (h * 3600 + m * 60) as i64;
    // the offset in force at that local time: the one of the instant it names, tried twice for a day with a clock change
    let guess = local - zone.offset_at(local) as i64;
    local - zone.offset_at(guess) as i64
}

/// The first scheduled instant after `now` (seconds).
pub fn next_at(zone: &Zone, now: i64, h: u32, m: u32) -> i64 {
    let day = zone.local_day(now);
    let today = at_on(zone, day, h, m);
    if today > now {
        today
    } else {
        at_on(zone, day + 1, h, m)
    }
}

/// The last scheduled instant at or before `now` (seconds).
pub fn last_at(zone: &Zone, now: i64, h: u32, m: u32) -> i64 {
    let day = zone.local_day(now);
    let today = at_on(zone, day, h, m);
    if today <= now {
        today
    } else {
        at_on(zone, day - 1, h, m)
    }
}

/// True when a database is due for its nightly backup: the last scheduled instant is later than its newest backup
/// (`newest_ms`, the creation time of its newest verified backup).  With no backup at all it is due only when that
/// instant came after this process started (`started_ms`).
pub fn due(now_ms: u64, zone: &Zone, h: u32, m: u32, newest_ms: Option<u64>, started_ms: u64) -> bool {
    let last = last_at(zone, (now_ms / 1000) as i64, h, m);
    let last_ms = if last < 0 { 0 } else { last as u64 * 1000 };
    match newest_ms {
        Some(n) => last_ms > n,
        None => last_ms > started_ms,
    }
}

/// The weekly restore drill (backup design 4; names table N12): fixed, no setting - Sunday 04:30 in the server's zone (04:30
/// falls in neither clock-change hour and after the 03:30 backup).
pub const DRILL_DAY: &str = "sunday";
pub const DRILL_TIME: &str = "04:30";
const DRILL_WEEKDAY: i64 = 0;
const DRILL_HOUR: u32 = 4;
const DRILL_MINUTE: u32 = 30;

/// The day of the week of local day `day` (days since 1970-01-01, a Thursday): 0 is Sunday.
pub fn weekday_of(day: i64) -> i64 {
    (day + 4).rem_euclid(7)
}

/// The first weekly drill instant after `now` (seconds).
pub fn next_drill(zone: &Zone, now: i64) -> i64 {
    let day = zone.local_day(now);
    let d = day + (DRILL_WEEKDAY - weekday_of(day)).rem_euclid(7);
    let t = at_on(zone, d, DRILL_HOUR, DRILL_MINUTE);
    if t > now {
        t
    } else {
        at_on(zone, d + 7, DRILL_HOUR, DRILL_MINUTE)
    }
}

/// The last weekly drill instant at or before `now` (seconds).
pub fn last_drill(zone: &Zone, now: i64) -> i64 {
    let day = zone.local_day(now);
    let d = day - (weekday_of(day) - DRILL_WEEKDAY).rem_euclid(7);
    let t = at_on(zone, d, DRILL_HOUR, DRILL_MINUTE);
    if t <= now {
        t
    } else {
        at_on(zone, d - 7, DRILL_HOUR, DRILL_MINUTE)
    }
}

/// True when a database is due for its weekly drill: the last drill instant is later than its newest drill (`newest_ms`,
/// when that drill ended).  With no drill at all it is due only when that instant came after this process started
/// (`started_ms`): a server that was off at that hour drills when it starts (the rule `run once`), a new one waits.
pub fn drill_due(now_ms: u64, zone: &Zone, newest_ms: Option<u64>, started_ms: u64) -> bool {
    let last = last_drill(zone, (now_ms / 1000) as i64);
    let last_ms = if last < 0 { 0 } else { last as u64 * 1000 };
    match newest_ms {
        Some(n) => last_ms > n,
        None => last_ms > started_ms,
    }
}

/// An RFC 3339 text of an instant (seconds) in `zone`, with its offset (`2026-11-26T03:30:00+01:00`).
pub fn rfc3339_in(zone: &Zone, secs: i64) -> String {
    let off = zone.offset_at(secs);
    let local = (secs + off as i64).max(0) as u64 * 1000;
    let t = super::names::iso(local);
    let t = t.trim_end_matches('Z');
    if off == 0 {
        format!("{}+00:00", t)
    } else {
        format!("{}{}{:02}:{:02}", t, if off < 0 { '-' } else { '+' }, off.abs() / 3600, (off.abs() % 3600) / 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_and_the_last_scheduled_instants_in_a_zone() {
        let z = Zone::parse("+01:00").unwrap();
        // 2025-11-25 12:00 UTC is 13:00 local: the last 03:30 local was 02:30 UTC the same day, the next the day after
        let now = 1_764_028_800 + 12 * 3600;
        assert_eq!(last_at(&z, now, 3, 30), 1_764_028_800 + 2 * 3600 + 1800);
        assert_eq!(next_at(&z, now, 3, 30), 1_764_028_800 + 86_400 + 2 * 3600 + 1800);
        assert_eq!(rfc3339_in(&z, next_at(&z, now, 3, 30)), "2025-11-26T03:30:00+01:00");
        assert_eq!(parse_time("03:30"), Some((3, 30)));
        assert_eq!(parse_time("3:30"), None);
        assert_eq!(parse_time("24:00"), None);
    }

    #[test]
    fn the_weekly_drill_is_sunday_at_half_past_four() {
        let z = Zone::UTC;
        // 2025-11-25 is a Tuesday (day 20_417): the last Sunday was the 23rd, the next is the 30th
        let tue = 20_417 * 86_400i64;
        assert_eq!(weekday_of(20_417), 2);
        assert_eq!(weekday_of(0), 4, "1970-01-01 was a Thursday");
        let sun23 = (20_417 - 2) * 86_400 + 4 * 3600 + 1800;
        assert_eq!(last_drill(&z, tue + 12 * 3600), sun23);
        assert_eq!(next_drill(&z, tue + 12 * 3600), sun23 + 7 * 86_400);
        // on the Sunday itself: before 04:30 the last one is a week back, at 04:30 it is that one
        assert_eq!(last_drill(&z, sun23 - 1), sun23 - 7 * 86_400);
        assert_eq!(last_drill(&z, sun23), sun23);
        assert_eq!(next_drill(&z, sun23), sun23 + 7 * 86_400);
        assert_eq!(next_drill(&z, sun23 - 1), sun23);
        assert_eq!(rfc3339_in(&z, sun23), "2025-11-23T04:30:00+00:00");
        // a zone east of Greenwich keeps the local moment
        let plus = Zone::parse("+01:00").unwrap();
        assert_eq!(rfc3339_in(&plus, next_drill(&plus, tue)), "2025-11-30T04:30:00+01:00");
    }

    #[test]
    fn a_missed_drill_is_due_once_and_a_new_database_waits_for_its_time() {
        let z = Zone::UTC;
        let tue_noon = (20_417 * 86_400 + 12 * 3600) as u64 * 1000;
        let sun = ((20_417 - 2) * 86_400 + 4 * 3600 + 1800) as u64 * 1000;
        assert!(drill_due(tue_noon, &z, Some(sun - 7 * 86_400_000 + 5000), tue_noon), "the drill of the week before is the newest: due");
        assert!(!drill_due(tue_noon, &z, Some(sun + 5000), tue_noon), "drilled this Sunday already");
        assert!(!drill_due(tue_noon, &z, None, tue_noon), "no drill at all, and the process started after this Sunday's time");
        assert!(drill_due(tue_noon, &z, None, sun - 1000), "no drill, the process started before the time");
    }

    #[test]
    fn a_missed_run_is_due_once_and_a_database_with_no_backup_waits_for_its_time() {
        let z = Zone::UTC;
        let day = 20_417 * 86_400i64; // 2025-11-25 00:00 UTC
        let night = (day + 3 * 3600 + 1800) as u64 * 1000;
        let noon = (day + 12 * 3600) as u64 * 1000;
        // last backup was the night before: due at noon
        assert!(due(noon, &z, 3, 30, Some(night - 86_400_000), noon));
        // backed up this night already: not due
        assert!(!due(noon, &z, 3, 30, Some(night + 5000), noon));
        // no backup at all and the process started after this night's time: wait for tomorrow's
        assert!(!due(noon, &z, 3, 30, None, noon));
        // no backup, the process started before the time: due
        assert!(due(noon, &z, 3, 30, None, night - 1000));
    }
}
