// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The pure half of the generated forms: what a resolved, frozen form (GET /db/{db}/apps/{app}, the
// `resolved` member of a menu entry) means for the page - its layout, the kind of control of each
// field, the values a blank record starts with, which rules hold, which fields changed and so what
// a save sends, how a list is queried, and how two versions of a record differ.  No DOM here, so
// Deno can test it.  The rule engine (rules.js) is passed in: the browser and Deno load it from
// different places.
//
// Values in a form's state, by key: a single field is a string; a multivalued field a list of
// strings; the members of a group are parallel lists (one entry per line of the group); a field with
// subvalues a list of lists (shown, never edited here).

import { t } from './i18n.js';
import { isoOf, localTime } from './timelib.js';

/** A field by its key, from the form. */
export function fieldMap(form) {
  const m = new Map();
  for (const f of form.fields) m.set(f.key, f);
  return m;
}

/** True for a field reached through refs (the server gives `path`: the names of the refs followed). */
export function hasPath(f) {
  return Array.isArray(f.path) ? f.path.length > 0 : Boolean(f.path);
}

/**
 * True for a field the page edits: it is the form's own (no path through refs) and the server says it
 * is writable (`writable`: the same conditions the server refuses a write on) and not masked.
 */
export function isEditable(f) {
  return !f.readonly && !f.hidden && !f.masked && !hasPath(f) && !String(f.key).includes('.') && f.writable !== false && f.shape !== 'multi2';
}

/** The type family of a field for the rule engine and the control. */
export function typeFamily(f) {
  const t = String(f.type || 'text').toLowerCase().split('(')[0];
  if (t === 'number' || t === 'integer') return 'number';
  if (t === 'boolean') return 'boolean';
  if (t === 'date' || t === 'time' || t === 'datetime') return t;
  if (t === 'ref') return 'ref';
  return 'text';
}

/**
 * The control a field gets: select (the catalog's allowed values, when the frozen form carries them),
 * checkbox, date, time, ref (a lookup), textarea, number, or text.  Never HTML: the page builds the control.
 */
export function controlKind(f) {
  if (Array.isArray(f.allowed) && f.allowed.length && (f.widget === 'select' || f.widget === 'text' || !f.widget)) return 'select';
  if (f.widget === 'textarea') return 'textarea';
  const fam = typeFamily(f);
  if (fam === 'boolean') return 'checkbox';
  if (fam === 'number') return 'number';
  return fam === 'text' ? 'text' : fam;
}

/**
 * The page's layout: blocks of items in the order the form gives. `sections` name fields by their stable
 * `id` (never by position: a field the person may not read is left out of the answer, and a position
 * would shift); a group appears once, where its first member does, as one nested grid. Hidden fields
 * are left out. With no sections every field is in one untitled block.
 */
export function layout(form) {
  const groups = new Map((form.groups || []).map((g) => [g.name, g]));
  const byId = new Map(form.fields.map((f) => [String(f.id), f]));
  const sections = Array.isArray(form.sections) && form.sections.length ? form.sections : [{ title: null, fields: form.fields.map((f) => String(f.id)) }];
  const seenGroups = new Set();
  const blocks = [];
  for (const s of sections) {
    const items = [];
    for (const id of s.fields || []) {
      const f = byId.get(String(id));
      if (!f || f.hidden) continue;
      if (f.group && groups.has(f.group) && !hasPath(f) && !String(f.key).includes('.')) {
        if (seenGroups.has(f.group)) continue;
        seenGroups.add(f.group);
        items.push({ kind: 'group', name: f.group, fields: groupMembers(form, f.group).filter((x) => !x.hidden) });
      } else {
        items.push({ kind: 'field', field: f });
      }
    }
    if (items.length) blocks.push({ title: s.title || null, items });
  }
  return blocks;
}

/** The members of a group, as fields of the form. */
export function groupMembers(form, name) {
  const own = form.fields.filter((x) => x.group === name && !hasPath(x) && !String(x.key).includes('.'));
  const g = (form.groups || []).find((x) => x.name === name);
  // A group lists its members by field id; the group's own order of members wins.
  if (g && Array.isArray(g.members) && own.length) {
    const ordered = g.members.map((id) => own.find((x) => String(x.id) === String(id))).filter(Boolean);
    if (ordered.length === own.length) return ordered;
  }
  return own;
}

/** The state of a blank record: the form's defaults for a single field, empty lists otherwise. */
export function blankValues(form) {
  const v = {};
  for (const f of form.fields) {
    if (f.shape === 'single') v[f.key] = f.type === 'boolean' ? '' : '';
    else v[f.key] = [];
  }
  for (const [k, val] of Object.entries(form.defaults || {})) {
    const f = form.fields.find((x) => x.key === k.toLowerCase() || x.name.toLowerCase() === k.toLowerCase());
    if (f && f.shape === 'single') v[f.key] = String(val);
  }
  return v;
}

/** The state from a record as the server shows it ({id, fields: {key: value}}): a missing key is empty. */
export function valuesOf(form, record) {
  const v = blankValues(form);
  for (const f of form.fields) {
    const got = record.fields ? record.fields[f.key] : undefined;
    if (got === undefined || got === null) continue;
    v[f.key] = clone(got);
  }
  return v;
}

export function clone(x) {
  return JSON.parse(JSON.stringify(x));
}

/** The rule engine's view of the single-valued fields. */
export function ruleEnv(form, values) {
  const types = new Map(form.fields.map((f) => [f.key, f.type]));
  const shapes = new Map(form.fields.map((f) => [f.key, f.shape]));
  return {
    value: (name) => {
      const v = values[String(name).toLowerCase()];
      return Array.isArray(v) ? String(v[0] ?? '') : String(v ?? '');
    },
    // a list field's values (a rule that says ANY, EVERY or NO reads them all)
    values: (name) => {
      const v = values[String(name).toLowerCase()];
      return (Array.isArray(v) ? v : [v]).map((x) => String(x ?? '')).filter((x) => x !== '');
    },
    multi: (name) => shapes.get(String(name).toLowerCase()) === 'multi',
    type: (name) => types.get(String(name).toLowerCase()) || 'text',
  };
}

/**
 * What the rules make of every field right now: {key: {shown, required, readonly}}.  The same rules
 * the server enforces (it does not trust this); `rules` is the engine module.
 */
export function ruleStates(rules, form, values) {
  const env = ruleEnv(form, values);
  // the server read each rule's condition (the query language's parser) and froze it as a tree
  const parsed = (form.rules || []).filter((r) => r.tree).map((r) => ({ when: r.tree, then: r.then, fields: r.fields }));
  const out = {};
  for (const f of form.fields) {
    // `required` is the catalog's own (the server's description gives it); a field the page cannot edit is never demanded
    const base = { required: Boolean(f.required) && isEditable(f), readonly: Boolean(f.readonly) || hasPath(f), shown: !f.hidden };
    try {
      out[f.key] = rules.fieldState(parsed, env, f.key, base);
    } catch (e) {
      out[f.key] = base;
    }
  }
  return out;
}

/** The lines of a group: one object per line, keyed by member key, from the parallel lists. */
export function groupLines(form, name, values) {
  const members = groupMembers(form, name);
  const n = Math.max(0, ...members.map((m) => (values[m.key] || []).length));
  const lines = [];
  for (let i = 0; i < n; i++) {
    const line = {};
    for (const m of members) line[m.key] = (values[m.key] || [])[i] ?? '';
    lines.push(line);
  }
  return lines;
}

/** Puts the lines of a group back as parallel lists (every member the same length). */
export function setGroupLines(form, name, values, lines) {
  for (const m of groupMembers(form, name)) values[m.key] = lines.map((l) => l[m.key] ?? '');
}

/**
 * What a save sends: only the fields that changed, among those the page may write and the rules show;
 * a group that changed goes whole (every member). Never a field that was not touched: the server refuses
 * a field that is hidden or read only, even with the value it has, and keeps what is not sent.
 */
export function changedFields(form, before, now, states) {
  const out = {};
  const groupsDone = new Set();
  for (const f of form.fields) {
    if (!isEditable(f)) continue;
    const st = states ? states[f.key] : null;
    if (st && (!st.shown || st.readonly)) continue;
    if (f.group) {
      if (groupsDone.has(f.group)) continue;
      const members = groupMembers(form, f.group).filter((m) => isEditable(m));
      if (members.some((m) => JSON.stringify(before[m.key]) !== JSON.stringify(now[m.key]))) {
        groupsDone.add(f.group);
        for (const m of members) out[m.key] = now[m.key];
      }
      continue;
    }
    if (JSON.stringify(before[f.key]) !== JSON.stringify(now[f.key])) out[f.key] = now[f.key];
  }
  return out;
}

/** The fields a rule requires that are shown and empty: the page says so before the server does. */
export function missingRequired(form, values, states) {
  const out = [];
  for (const f of form.fields) {
    const st = states[f.key];
    if (!st || !st.required || !st.shown || f.shape !== 'single' || hasPath(f)) continue;
    if (String(values[f.key] ?? '') === '') out.push(f);
  }
  return out;
}

// ---- lists --------------------------------------------------------------------------------------

/** The columns of the list view: the form's `list.columns` (keys or names), else the first single-valued visible fields. */
export function listColumns(form) {
  const wanted = form.list && Array.isArray(form.list.columns) ? form.list.columns : null;
  const pick = (c) => {
    const k = typeof c === 'string' ? c : c && (c.field || c.key);
    const lo = String(k || '').toLowerCase();
    return form.fields.find((f) => f.key === lo || f.name.toLowerCase() === lo);
  };
  let cols = wanted ? wanted.map(pick).filter((f) => f && !f.hidden) : [];
  if (!cols.length) cols = form.fields.filter((f) => !f.hidden && f.shape === 'single').slice(0, 5);
  return cols;
}

/** True for a field a list may be searched, sorted or filtered by: visible, not masked. */
export function isListable(f) {
  return !f.hidden && !f.masked && f.shape === 'single';
}

/** The filters the list offers: the form's `list.filters` that are listable fields. */
export function listFilters(form) {
  const wanted = form.list && Array.isArray(form.list.filters) ? form.list.filters : [];
  const out = [];
  for (const c of wanted) {
    const k = typeof c === 'string' ? c : c && (c.field || c.key);
    const lo = String(k || '').toLowerCase();
    const f = form.fields.find((x) => x.key === lo || x.name.toLowerCase() === lo);
    if (f && isListable(f)) out.push(f);
  }
  return out;
}

/** The query string of a list request: q, sort (a leading - is descending), filters, paging. */
export function listQuery(form, st) {
  const p = new URLSearchParams();
  p.set('limit', String(st.limit || 25));
  if (st.q) p.set('q', st.q);
  if (st.sort) {
    const key = st.sort.replace(/^-/, '');
    const f = form.fields.find((x) => x.key === key);
    if (f && isListable(f)) p.set('sort', st.sort);
  }
  for (const [k, v] of Object.entries(st.filters || {})) {
    const f = form.fields.find((x) => x.key === k);
    if (f && isListable(f) && v !== '') p.set('filter.' + k, v);
  }
  if (st.next) for (const [k, v] of new URLSearchParams(st.next)) if (k !== 'limit') p.set(k, v);
  return p.toString();
}

/** The next sort when a column heading is chosen: ascending, then descending, then none. */
export function nextSort(current, key) {
  if (current === key) return '-' + key;
  if (current === '-' + key) return '';
  return key;
}

/** A value as text for a table cell: a list joined, a masked field's mask, nothing for null. */
export function cellText(v, masked) {
  if (masked) return '***';
  if (v === null || v === undefined) return '';
  if (Array.isArray(v)) return v.map((x) => (Array.isArray(x) ? x.join(' / ') : String(x))).join('; ');
  return String(v);
}

// ---- conflicts ----------------------------------------------------------------------------------

/**
 * The fields where the person's version and the stored one differ: [{key, label, mine, theirs}], for the
 * conflict view that shows both.
 */
export function conflictRows(form, mine, theirs) {
  const rows = [];
  for (const f of form.fields) {
    if (f.hidden) continue;
    const a = mine[f.key];
    const b = theirs[f.key];
    if (JSON.stringify(a ?? null) !== JSON.stringify(b ?? null)) rows.push({ key: f.key, label: f.label || f.name, mine: cellText(a, false), theirs: cellText(b, f.masked) });
  }
  return rows;
}

/**
 * "Last saved 2026-11-23 11:15:30 GMT+1 by dev1": the record's `saved_at` and `saved_by` in plain words,
 * the time in the viewer's own zone (the server takes them from the audit trail as the person may see
 * them), or '' when it does not say.  `zone` is for tests.
 */
export function savedLine(rec, zone) {
  if (!rec || typeof rec.saved_at !== 'string' || rec.saved_at === '') return '';
  const at = localTime(rec.saved_at, zone);
  return typeof rec.saved_by === 'string' && rec.saved_by !== '' ? t('frm.saved_by', { at, by: rec.saved_by }) : t('frm.saved_at', { at });
}

/** The ISO (UTC) form of the same time, for a tooltip; '' when there is none. */
export function savedIso(rec) {
  return rec && typeof rec.saved_at === 'string' ? isoOf(rec.saved_at) : '';
}

/** A lookup's answer as {id, title} options; the title is the target's, never anything else. */
export function lookupOptions(answer) {
  const m = answer && Array.isArray(answer.items) ? answer.items : [];
  return m.map((x) => ({ id: String(x.id), title: x.title === null || x.title === undefined ? '' : String(x.title) }));
}
