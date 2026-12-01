// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The pure half of the sheet view of a file: records become grid rows in one of the three views of
// multivalues (studio design 4a), a change to the grid becomes record edits, and a paste across many
// records becomes groups of bulk plans.  No DOM, no Univer: Deno tests it.
//
//   nested   one row per record; a group is a cell "3 lines" (opened beneath the sheet); an
//            ungrouped multivalued field is a cell holding its list
//   exploded one row per line of ONE group, the record's single fields repeated (read only, so an
//            edit cannot fork a record), the group's own cells editable
//   listed   one row per record; every multivalued field, groups included, is a cell holding a list
//
// A record is {id, etag, fields: {NAME: value}, masked: [names]}: a single field a text, a list field a
// list of texts, a group a list of row objects (its members as keys).

import { t } from './i18n.js';

export const VIEWS = ['nested', 'exploded', 'listed'];
export const LIST_SEP = '; ';

/** The count of lines of a group, as the cell shows it ("1 line", "3 lines"). */
export function linesText(n) {
  return t('sheet.lines', { n });
}

/** The sheet's columns for a catalog file entry (GET /dbs/{db}/catalog -> files[i]) in a view. */
export function columnsFor(file, view, explodeGroup) {
  const cols = [{ key: 'ID', name: 'ID', pos: 0, kind: 'id', ro: true }];
  const fields = (file.fields || []).filter((f) => f.position > 0 && !f.computed).sort((a, b) => a.position - b.position);
  const seen = new Set();
  for (const f of fields) {
    const base = { key: f.name, name: f.name, pos: f.position, type: f.type, group: f.group || null, encrypted: Boolean(f.encrypted) };
    if (f.shape === 'single') {
      cols.push({ ...base, kind: 'single', ro: view === 'exploded' });
    } else if (f.group && view === 'nested') {
      if (!seen.has(f.group)) { seen.add(f.group); cols.push({ key: f.group, name: t('sheet.group_col', { group: f.group }), pos: 0, kind: 'groupcount', group: f.group, ro: true }); }
    } else if (f.group && view === 'exploded' && f.group === explodeGroup) {
      cols.push({ ...base, kind: 'line', ro: f.shape === 'multi2' });
    } else if (f.group && view === 'exploded') {
      if (!seen.has(f.group)) { seen.add(f.group); cols.push({ key: f.group, name: t('sheet.group_col', { group: f.group }), pos: 0, kind: 'groupcount', group: f.group, ro: true }); }
    } else {
      cols.push({ ...base, kind: 'list', ro: true });
    }
  }
  return cols;
}

/** The names of the groups of a catalog file. */
export function groupNames(file) {
  return (file.groups || []).map((g) => g.name);
}

/** A value of a record as the text a cell shows (a list joins; nothing is ''). */
const asText = (v) => (v === null || v === undefined ? '' : Array.isArray(v) ? v.map(asText).join(LIST_SEP) : String(v));

/** The row objects of a group in a record ([] when it has none). */
const groupRows = (rec, group) => {
  const g = rec.fields ? rec.fields[group] : null;
  return Array.isArray(g) ? g.filter((r) => r !== null && typeof r === 'object' && !Array.isArray(r)) : [];
};

/** The values of a field (`{name, group}`) of a record as texts: a list's elements, a group member's cells, a single's one text. */
const valuesAt = (rec, f) => {
  if (f.group) return groupRows(rec, f.group).map((r) => asText(r[f.name]));
  const v = rec.fields ? rec.fields[f.name] : undefined;
  return Array.isArray(v) ? v.map(asText) : [asText(v)];
};

/** The text of a single field of a record ('' when there is none). */
export function single(rec, name) {
  return asText(rec.fields ? rec.fields[name] : undefined);
}

/** The lines of a group in a record: its rows (none when no row holds anything). */
export function lineCount(rec, file, group) {
  const rows = groupRows(rec, group);
  return rows.some((r) => Object.values(r).some((v) => asText(v) !== '')) ? rows.length : 0;
}

/**
 * The grid rows: [{id, line, cells: [text], ro: [bool], recIndex}], one per record (or per line in the
 * exploded view; a record with no lines still has one row).
 */
export function gridRows(file, records, view, explodeGroup) {
  const cols = columnsFor(file, view, explodeGroup);
  const rows = [];
  records.forEach((rec, recIndex) => {
    const n = view === 'exploded' ? Math.max(1, lineCount(rec, file, explodeGroup)) : 1;
    const masked = new Set(rec.masked || []);
    for (let line = 0; line < n; line++) {
      const cells = cols.map((c) => {
        if (c.kind === 'id') return rec.id;
        if (c.kind === 'single') return single(rec, c.name);
        if (c.kind === 'line') return valuesAt(rec, c)[line] ?? '';
        if (c.kind === 'groupcount') { const k = lineCount(rec, file, c.group); return linesText(k); }
        return valuesAt(rec, c).filter((v, i, a) => !(a.length === 1 && v === '')).join(LIST_SEP);
      });
      // a field this person may not decrypt shows its mask and is not edited
      rows.push({ id: rec.id, line: view === 'exploded' ? line : null, recIndex, cells, ro: cols.map((c) => c.ro || masked.has(c.name) || (c.group ? masked.has(c.group) : false)), masked: cols.map((c) => masked.has(c.name)) });
    }
  });
  return { cols, rows };
}

/** The cells that differ between two grids of the same shape: [{r, c, old, now}] (row and column in the data, no header). */
export function diffCells(prev, cur) {
  const out = [];
  for (let r = 0; r < Math.max(prev.length, cur.length); r++) {
    const a = prev[r] || [];
    const b = cur[r] || [];
    for (let c = 0; c < Math.max(a.length, b.length); c++) {
      const x = String(a[c] ?? '');
      const y = String(b[c] ?? '');
      if (x !== y) out.push({ r, c, old: x, now: y });
    }
  }
  return out;
}

/** Splits the changes into those the grid may take and those it refuses (a read only cell). */
export function sortChanges(rows, cols, changes) {
  const ok = [];
  const refused = [];
  for (const ch of changes) {
    const row = rows[ch.r];
    if (!row) { refused.push({ ...ch, why: t('sheet.refuse.no_row') }); continue; }
    if (row.ro[ch.c]) {
      const col = cols[ch.c];
      const why = col.kind === 'id' ? t('sheet.refuse.id')
        : row.masked && row.masked[ch.c] ? t('sheet.refuse.masked', { name: col.name })
        : col.kind === 'groupcount' ? t('sheet.refuse.table', { group: col.group })
        : col.kind === 'list' ? t('sheet.refuse.list', { name: col.name })
        : t('sheet.refuse.repeat');
      refused.push({ ...ch, why });
    } else ok.push({ ...ch, id: row.id, col: cols[ch.c], line: row.line });
  }
  return { ok, refused };
}

/** The ids touched by a list of changes, in order, once each. */
export function idsOf(changes) {
  return [...new Set(changes.map((c) => c.id))];
}

/** A group's rows with one more line's member changed (the row is added when the group is shorter). */
function withLine(rows, member, line, value) {
  const out = rows.map((r) => ({ ...r }));
  const keys = [...new Set(out.flatMap((r) => Object.keys(r)).concat([member]))];
  while (out.length <= line) out.push(Object.fromEntries(keys.map((k) => [k, ''])));
  out[line][member] = value;
  return out;
}

/**
 * What one change writes: the members of `fields` that change, to send as a PATCH (a single field: its
 * text; a line of a group: the group's whole list of rows with that cell changed).
 */
export function changePatch(fields, ch) {
  if (ch.col.kind === 'single') return { [ch.col.name]: ch.now };
  if (ch.col.kind === 'line') {
    const rows = groupRows({ fields }, ch.col.group);
    return { [ch.col.group]: withLine(rows, ch.col.name, ch.line, ch.now) };
  }
  return {};
}

/** A copy of a record's fields with one change applied. */
export function applyChange(fields, ch) {
  return { ...JSON.parse(JSON.stringify(fields)), ...changePatch(fields, ch) };
}

/** What replacing a list field (`{name, group}`) by a list of texts writes: the field itself, or the group's rows with that member set. */
export function listPatch(fields, field, list) {
  if (!field.group) return { [field.name]: list };
  const rows = groupRows({ fields }, field.group).map((r) => ({ ...r }));
  const keys = [...new Set(rows.flatMap((r) => Object.keys(r)).concat([field.name]))];
  while (rows.length < list.length) rows.push(Object.fromEntries(keys.map((k) => [k, ''])));
  rows.forEach((r, i) => { r[field.name] = list[i] ?? ''; });
  return { [field.group]: rows };
}

/** The value of a field as the text the grid shows, for the stale check before a write. */
export function stored(change, fields) {
  const rec = { fields };
  if (change.col.kind === 'single') return single(rec, change.col.name);
  return valuesAt(rec, change.col)[change.line] ?? '';
}

// ---- paste across many records -> bulk plans ------------------------------------------------------------

/** At most this many records in one paste (the server's limit on a `rows` plan). */
export const ROWS_MAX = 1000;

/**
 * The pasted changes as the rows of ONE plan: [{id, fields: {name: value}}], one row per record in
 * the order they first appear (a record with two pasted cells has one row with two fields).  Only
 * single fields can be bulk changed.  `etags` (id -> the version the sheet loaded) becomes each row's
 * `if_match`: a record changed since comes back as a conflict, never overwritten.
 */
export function bulkRows(changes, etags) {
  const byId = new Map();
  for (const ch of changes) {
    if (ch.col.kind !== 'single') return { error: t('sheet.bulk.not_single', { name: ch.col.name }) };
    if (!byId.has(ch.id)) {
      const row = { id: ch.id, fields: {} };
      if (etags) {
        const tag = etags.get(ch.id);
        if (!tag) return { error: t('sheet.bulk.no_version', { id: ch.id }) };
        row.if_match = tag;
      }
      byId.set(ch.id, row);
    }
    byId.get(ch.id).fields[ch.col.name] = ch.now;
  }
  const rows = [...byId.values()];
  if (rows.length > ROWS_MAX) return { error: t('sheet.bulk.too_many', { n: rows.length, max: ROWS_MAX }) };
  return { rows };
}

/** For the person: what the rows set, as [{field, value, count}] for each distinct (field, value). */
export function rowsSummary(rows) {
  const m = new Map();
  for (const r of rows) {
    for (const [field, value] of Object.entries(r.fields)) {
      const key = field + '\u0000' + value;
      if (!m.has(key)) m.set(key, { field, value, count: 0 });
      m.get(key).count += 1;
    }
  }
  return [...m.values()];
}

/** The numbers of an answer to a bulk run, as one sentence (the shape of the answer is the server's). */
export function runSummary(answer) {
  const bits = [];
  for (const [k, v] of Object.entries(answer || {})) {
    if (typeof v === 'number') bits.push(`${k}: ${v}`);
    else if (Array.isArray(v)) bits.push(`${k}: ${v.length}`);
  }
  return bits.join(', ');
}
