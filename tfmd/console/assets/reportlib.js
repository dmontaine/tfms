// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The pure half of the report builder: the person's choices (a file, columns, typed conditions, a
// sort, totals) become the JSON query tree that runs (docs/query-tree.md) and, in the same breath,
// the English sentence shown beside the form.  The sentence is for the person to read and to learn
// from; the tree is what is sent, so nothing a person types is ever spliced into query text.

import { t } from './i18n.js';

/** The comparisons offered for a type family, as [id, name, number of values]; the words are the catalog's `rb.op.<family>.<name>`. */
export const OPS = {
  text: [['=', 'eq', 1], ['<>', 'ne', 1], ['contains', 'contains', 1], ['starts', 'starts', 1], ['in', 'in', 1], ['is_empty', 'is_empty', 0], ['not_empty', 'not_empty', 0]],
  number: [['=', 'eq', 1], ['<>', 'ne', 1], ['<', 'lt', 1], ['<=', 'le', 1], ['>', 'gt', 1], ['>=', 'ge', 1], ['between', 'between', 2], ['is_empty', 'is_empty', 0], ['not_empty', 'not_empty', 0]],
  date: [['=', 'eq', 1], ['<', 'lt', 1], ['>', 'gt', 1], ['between', 'between', 2], ['is_empty', 'is_empty', 0], ['not_empty', 'not_empty', 0]],
  boolean: [['=', 'eq', 1]],
};

/** The family of a catalog type name (number(2) is a number; datetime and time are dates). */
export function family(type) {
  const t = String(type || 'text').toLowerCase().split('(')[0];
  if (t === 'number' || t === 'integer') return 'number';
  if (t === 'boolean') return 'boolean';
  if (t === 'date' || t === 'datetime' || t === 'time') return 'date';
  return 'text';
}

/** The operators for a type, as objects. */
export function opsFor(type) {
  const fam = family(type);
  return OPS[fam].map(([id, name, needs]) => ({ id, label: t(`rb.op.${fam}.${name}`), needs }));
}

/**
 * Walks the catalog's file: the fields and, through refs, the paths a column or condition may use, to
 * `depth` hops (a path is a list of names: ['CUSTOMER','NAME']).  Returns [{path, type, label, many}].
 */
export function pathChoices(catalog, file, depth = 2) {
  const files = new Map((catalog.files || []).map((f) => [f.name, f]));
  const out = [{ path: ['ID'], type: 'text', label: 'ID', many: false }];
  const walk = (fname, prefix, d, many) => {
    const f = files.get(fname);
    if (!f || !f.fields) return;
    for (const fld of f.fields) {
      const m = many || fld.shape !== 'single';
      // a group's column is written with its group: lines.qty
      const own = fld.group ? [...prefix, fld.group, fld.name] : [...prefix, fld.name];
      if (fld.ref && d < depth) walk(fld.ref.file, own, d + 1, m);
      if (!fld.ref || d === 0) out.push({ path: own, type: fld.type, label: own.join('.'), many: m });
    }
  };
  walk(file, [], 0, false);
  return out;
}

/** Checks a typed value; returns a message in plain words, or null when it is fine. */
export function checkValue(type, v) {
  const fam = family(type);
  const text = String(v ?? '').trim();
  if (text === '') return t('rb.check.value');
  if (fam === 'number' && !/^-?\d+(\.\d+)?$/.test(text)) return t('rb.check.number', { v: text });
  if (fam === 'date' && !/^\d{4}-\d{2}-\d{2}([T ][0-9:.]+Z?)?$/.test(text)) return t('rb.check.date', { v: text });
  if (fam === 'boolean' && !['true', 'false'].includes(text.toLowerCase())) return t('rb.check.boolean');
  return null;
}

/** All problems of a condition: [message]. */
export function conditionProblems(c) {
  const op = opsFor(c.type).find((o) => o.id === c.op);
  if (!op) return [t('rb.check.comparison')];
  const bad = [];
  if (op.needs >= 1) {
    const vals = c.op === 'in' ? String(c.value ?? '').split(',') : [c.value];
    for (const v of vals) { const m = c.op === 'in' && family(c.type) === 'text' ? (String(v).trim() === '' ? t('rb.check.value') : null) : checkValue(c.type, v); if (m) bad.push(m); }
  }
  if (op.needs === 2) { const m = checkValue(c.type, c.value2); if (m) bad.push(m); }
  return bad;
}

const value = (type, v) => {
  const fam = family(type);
  const t = String(v).trim();
  if (fam === 'number') return { number: t };
  if (fam === 'boolean') return { bool: t.toLowerCase() === 'true' };
  return { string: String(v) };
};

const expr = (path) => (path.length === 1 && path[0] === 'ID' ? { id: true } : { path });

/** One condition as a tree node. */
export function conditionTree(c) {
  const q = c.many ? { quant: c.quant || 'any' } : { quant: 'any' };
  const test = (op, extra) => ({ test: { ...q, expr: expr(c.path), op, ...extra } });
  switch (c.op) {
    case 'contains': return test('like', { value: { string: '%' + likeEscape(c.value) + '%' } });
    case 'starts': return test('like', { value: { string: likeEscape(c.value) + '%' } });
    case 'in': return test('in', { values: String(c.value).split(',').map((x) => value(c.type, x.trim())) });
    case 'between': return test('between', { values: [value(c.type, c.value), value(c.type, c.value2)] });
    case 'is_empty': return test('is_empty', {});
    case 'not_empty': return test('not_empty', {});
    default: return test(c.op, { value: value(c.type, c.value) });
  }
}

function likeEscape(s) {
  return String(s).replace(/[\\%_]/g, (m) => '\\' + m);
}

/**
 * The query tree of the report state:
 * { file, columns: [{path, as, accum}], conditions: [...], join: 'and'|'or', sort: [{path, desc}], limit }.
 * `opts.good`: leave out the conditions that have a problem.
 */
export function buildTree(st, opts) {
  const cols = st.columns.map((c) => {
    const o = { expr: expr(c.path) };
    if (c.as) o.as = c.as;
    if (c.accum) o.accum = [c.accum];
    return o;
  });
  const conds = st.conditions.filter((c) => !(opts && opts.good) || conditionProblems(c).length === 0).map(conditionTree);
  let where = null;
  if (conds.length === 1) where = conds[0];
  else if (conds.length > 1) where = { [st.join === 'or' ? 'or' : 'and']: conds };
  return {
    verb: 'list', file: st.file, ids: null, using: null, to: null,
    columns: cols, where, values_where: [],
    sort: st.sort.map((s) => ({ expr: expr(s.path), desc: Boolean(s.desc), explode: false })),
    per: [], break_on: [], no_detail: false, no_id: false,
    limit: st.limit ? Number(st.limit) : null, heading: null, footing: null,
  };
}

/**
 * The tree to ask the server for the sentence of (POST /db/{db}/query/sentence): the report as it is
 * now, with the conditions that have a problem left out (they are not part of what would run), or
 * null while there is no file.  The sentence itself is the server's: the page builds none of its own.
 */
export function sentenceTree(st) {
  return st.file ? buildTree(st, { good: true }) : null;
}

/** True when the state can be run: a file and no condition with a problem. */
export function runnable(st) {
  return Boolean(st.file) && st.conditions.every((c) => conditionProblems(c).length === 0);
}

/** A cell of an answer as text (a list joined with "; ", empty for null). */
export function cellString(c) {
  if (c === null || c === undefined) return '';
  if (Array.isArray(c)) return c.map(cellString).join('; ');
  return String(c);
}

/** The answer as CSV (RFC 4180), for the rows the page holds. */
export function toCsv(columns, rows) {
  const esc = (s) => (/[",\r\n]/.test(s) ? '"' + s.replace(/"/g, '""') + '"' : s);
  const lines = [columns.map((c) => esc(c.heading || c.name)).join(',')];
  for (const r of rows) lines.push(r.map((c) => esc(cellString(c))).join(','));
  return lines.join('\r\n') + '\r\n';
}
