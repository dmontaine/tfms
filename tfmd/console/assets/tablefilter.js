// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The table's filters, as pure data (no DOM): which operators a field's type has, when a filter is
// complete, what the server is sent, and the words of a filter chip.  The server decides what is
// allowed (a hidden, masked or encrypted field is refused there); this is only what the header offers.

import { t } from './i18n.js';

/** Every operator, in the order the header offers them. */
export const OPS = ['equals', 'contains', 'starts_with', 'range', 'in', 'empty', 'not_empty'];

/** The most values an "is one of" filter takes (the server's limit). */
export const MAX_IN = 200;

/** A column the table may sort by: visible, not masked, one value per record, a type with an order. */
export function sortable(f) {
  return Boolean(f) && !f.hidden && !f.masked && f.shape === 'single' && f.type !== 'boolean';
}

/** A column the table may filter by: visible and not masked (a multivalued column too). */
export function filterable(f) {
  return Boolean(f) && !f.hidden && !f.masked;
}

/** A column whose distinct values can be listed ("pick from values"). */
export function pickable(f) {
  return filterable(f) && f.shape === 'single';
}

/** The operators a field's type has: text has contains and starts with; everything but yes / no has a range. */
export function operatorsFor(f) {
  const ops = ['equals'];
  if (f.type === 'text' || f.type === 'ref') ops.push('contains', 'starts_with');
  if (f.type !== 'boolean') ops.push('range');
  ops.push('in', 'empty', 'not_empty');
  return ops;
}

/** The text of a list typed in one box: split at line ends and commas, trimmed, no empty ones, no repeats. */
export function splitList(text) {
  const out = [];
  for (const part of String(text || '').split(/[\n,]/)) {
    const v = part.trim();
    if (v !== '' && !out.includes(v)) out.push(v);
  }
  return out.slice(0, MAX_IN);
}

/** Whether a filter says enough to be sent. */
export function isComplete(fl) {
  switch (fl.op) {
    case 'equals': case 'contains': case 'starts_with': return String(fl.value ?? '') !== '';
    case 'range': return String(fl.from ?? '') !== '' || String(fl.to ?? '') !== '';
    case 'in': return Array.isArray(fl.values) && fl.values.length > 0;
    case 'empty': case 'not_empty': return true;
    default: return false;
  }
}

/** The filters as the server takes them: only complete ones, only the members the operator uses. */
export function toRequest(filters) {
  const out = [];
  for (const fl of filters) {
    if (!isComplete(fl)) continue;
    const o = { field: fl.field, op: fl.op };
    if (fl.op === 'equals' || fl.op === 'contains' || fl.op === 'starts_with') o.value = String(fl.value);
    if (fl.op === 'range') {
      if (String(fl.from ?? '') !== '') o.from = String(fl.from);
      if (String(fl.to ?? '') !== '') o.to = String(fl.to);
    }
    if (fl.op === 'in') o.values = fl.values.map(String);
    out.push(o);
  }
  return out;
}

/** The filters, with this one in place of any other on the same column (a column has one filter). */
export function withFilter(filters, fl) {
  return [...filters.filter((x) => x.field !== fl.field), fl];
}

/** The filters without the one on this column. */
export function withoutFilter(filters, key) {
  return filters.filter((x) => x.field !== key);
}

/** The filter on a column, or null. */
export function filterOf(filters, key) {
  return filters.find((x) => x.field === key) || null;
}

/** The words of a chip: "Status is open". */
export function chipText(fl, field) {
  const name = (field && (field.label || field.name)) || fl.field;
  switch (fl.op) {
    case 'range':
      if (String(fl.from ?? '') !== '' && String(fl.to ?? '') !== '') return t('tbl.chip.range', { field: name, from: fl.from, to: fl.to });
      return String(fl.from ?? '') !== '' ? t('tbl.chip.range_from', { field: name, from: fl.from }) : t('tbl.chip.range_to', { field: name, to: fl.to });
    case 'in': return t('tbl.chip.in', { field: name, values: fl.values.join(', ') });
    case 'empty': case 'not_empty': return t(`tbl.chip.${fl.op}`, { field: name });
    default: return t(`tbl.chip.${fl.op}`, { field: name, value: fl.value });
  }
}

// A sort key the table holds is the field, '-' in front for descending and ':n' after it for natural order
// (digit runs by value: 2 before 10): 'qty', '-name', 'part:n', '-part:n'.
const NAT = ':n';
const sortField = (k) => k.replace(/^-/, '').replace(/:n$/, '');

/** The sort of the request: [{ field, desc }] (and `natural: true` where asked) from the keys the table holds ('qty', '-name', 'part:n'). */
export function sortRequest(sort) {
  return sort.map((k) => {
    const o = { field: sortField(k), desc: k.startsWith('-') };
    if (k.endsWith(NAT)) o.natural = true;
    return o;
  });
}

/** A column the table may sort naturally: a text column it may sort at all. */
export function naturalOk(f) {
  return sortable(f) && f.type === 'text';
}

/** The sort a form declares (`list.sort`: [{ field, desc, natural }]) as the table's keys, for a list opened with no sort of its own;
 * a field the table may not sort is left out, and `natural` counts only on a text column. */
export function listSort(form) {
  const decl = form && form.list && Array.isArray(form.list.sort) ? form.list.sort : [];
  const out = [];
  for (const d of decl) {
    const lo = String((d && d.field) || '').toLowerCase();
    const f = (form.fields || []).find((x) => x.key === lo || String(x.name).toLowerCase() === lo);
    if (!sortable(f) || out.some((k) => sortField(k) === f.key)) continue;
    out.push(`${d.desc ? '-' : ''}${f.key}${d.natural && naturalOk(f) ? NAT : ''}`);
  }
  return out.slice(0, 5);
}

/** Whether the column is sorted naturally now. */
export function isNatural(sort, key) {
  return sort.some((k) => sortField(k) === key && k.endsWith(NAT));
}

/** The sort after "Sort naturally" is chosen on a column: it is sorted naturally (ascending) when it was not sorted, and the natural
 * order is switched on or off when it was (the direction stays). */
export function toggleNatural(sort, key) {
  const at = sort.findIndex((k) => sortField(k) === key);
  if (at < 0) return [`${key}${NAT}`];
  const cur = sort[at];
  const out = [...sort];
  out[at] = `${cur.startsWith('-') ? '-' : ''}${key}${cur.endsWith(NAT) ? '' : NAT}`;
  return out;
}

/** The next sort of a column when its heading is chosen; `extend` (shift) adds it as a further key. */
export function nextSort(sort, key, extend = false) {
  const at = sort.findIndex((k) => sortField(k) === key);
  const cur = at < 0 ? '' : sort[at];
  const nat = cur.endsWith(NAT) ? NAT : '';
  const next = cur === '' ? key : cur === `${key}${nat}` ? `-${key}${nat}` : '';
  if (!extend) return next === '' ? [] : [next];
  if (at < 0) return [...sort, next].slice(0, 4);
  const out = [...sort];
  if (next === '') out.splice(at, 1);
  else out[at] = next;
  return out;
}

/** 'ascending', 'descending' or null: what the header says (aria-sort) of a column. */
export function sortState(sort, key) {
  const k = sort.find((x) => sortField(x) === key);
  if (!k) return null;
  return k.startsWith('-') ? 'descending' : 'ascending';
}
