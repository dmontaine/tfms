// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// Times in the studio: shown in the viewer's own time with the zone's name ("2026-11-23 11:15:30
// GMT+1"), the ISO (UTC) form in a tooltip.  Pure (no DOM), so Deno can test it; `zone` is for tests,
// and is the viewer's zone when left out.

import { chosenLocale, fmtNumber } from './i18n.js';

/** The short name of a zone at a moment, in the locale ("GMT+1", "JST"). */
function zoneName(d, tz, loc) {
  return new Intl.DateTimeFormat(loc, { timeZone: tz, timeZoneName: 'short' }).formatToParts(d).find((p) => p.type === 'timeZoneName')?.value || tz;
}

/** A whole number in the person's number format. */
export function number(n) {
  return fmtNumber(n);
}

/** A date alone, in the person's locale when they chose one, else as `2026-11-23`, in the viewer's zone. */
export function localDate(t, zone) {
  const ms = toMs(t);
  if (Number.isNaN(ms)) return t === null || t === undefined || t === '' ? '-' : String(t);
  const tz = zone || viewerZone();
  const loc = chosenLocale();
  try {
    if (loc) return new Intl.DateTimeFormat(loc, { timeZone: tz, dateStyle: 'medium' }).format(new Date(ms));
    return new Intl.DateTimeFormat('en-CA', { timeZone: tz, year: 'numeric', month: '2-digit', day: '2-digit' }).format(new Date(ms));
  } catch (e) { return new Date(ms).toISOString().slice(0, 10); }
}

/** The viewer's time zone (an IANA name), 'UTC' when the browser does not say. */
export function viewerZone() {
  try { return Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC'; } catch (e) { return 'UTC'; }
}

/** A time as milliseconds: a number (ms since 1970) or an ISO 8601 text; NaN when it is neither. */
export function toMs(t) {
  if (typeof t === 'number') return t;
  if (typeof t === 'string' && t !== '') return Date.parse(t);
  return NaN;
}

/** The ISO 8601 (UTC) form of a time, '' when it is not a time. */
export function isoOf(t) {
  const ms = toMs(t);
  return Number.isNaN(ms) ? '' : new Date(ms).toISOString();
}

/**
 * The time in the viewer's zone with the zone's name: `2026-11-23 11:15:30 GMT+1`.  A text that is not
 * a time is returned as it is (the server's word, shown as text); nothing at all is '-'.
 */
export function localTime(t, zone) {
  if (t === null || t === undefined || t === '' || t === 0) return '-';
  const ms = toMs(t);
  if (Number.isNaN(ms)) return String(t);
  const tz = zone || viewerZone();
  const d = new Date(ms);
  // A locale the person chose: the date and time in that locale's own form (Intl).
  const loc = chosenLocale();
  if (loc) {
    try {
      return new Intl.DateTimeFormat(loc, { timeZone: tz, dateStyle: 'medium', timeStyle: 'medium' }).format(d) + ' ' + zoneName(d, tz, loc);
    } catch (e) { /* an unknown locale or zone: the unambiguous form below */ }
  }
  let parts;
  let name = tz;
  try {
    parts = Object.fromEntries(new Intl.DateTimeFormat('en-US', { timeZone: tz, year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' }).formatToParts(d).map((p) => [p.type, p.value]));
    name = new Intl.DateTimeFormat(undefined, { timeZone: tz, timeZoneName: 'short' }).formatToParts(d).find((p) => p.type === 'timeZoneName')?.value || tz;
  } catch (e) {
    return `${d.toISOString().replace('T', ' ').slice(0, 19)} UTC`;
  }
  const hour = parts.hour === '24' ? '00' : parts.hour;
  return `${parts.year}-${parts.month}-${parts.day} ${hour}:${parts.minute}:${parts.second} ${name}`;
}

/** What a `datetime-local` box holds (the viewer's own time, no zone) as the ISO text the API takes; '' when empty or not a time. */
export function localInputToIso(value) {
  if (!value) return '';
  const ms = Date.parse(value);
  return Number.isNaN(ms) ? '' : new Date(ms).toISOString();
}
