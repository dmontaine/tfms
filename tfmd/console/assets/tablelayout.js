// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The layout of a table (no DOM): which columns, in which order, how wide, how many kept in view when the
// table scrolls sideways - the person's own choice, remembered per person per table by the server - and
// the saved views (a named sort + filters + search + columns).  The id column is always first and always there.

import { listColumns } from './formlib.js';

export const ID_WIDTH = 120;
export const DEFAULT_WIDTH = 168;
export const MIN_WIDTH = 48;
export const MAX_WIDTH = 1200;
export const MAX_FROZEN = 5;

const clamp = (n, lo, hi) => Math.min(hi, Math.max(lo, n));

/** The fields a person may choose among: every field of the form that is not hidden. */
export function chooseable(form) {
  return form.fields.filter((f) => !f.hidden);
}

/** The columns shown: the layout's, when it has any that the form still has, else the form's own list columns. */
export function columnsFor(form, layout) {
  const by = new Map(chooseable(form).map((f) => [f.key, f]));
  const mine = layout && Array.isArray(layout.columns) ? layout.columns.map((k) => by.get(k)).filter(Boolean) : [];
  return mine.length ? mine : listColumns(form);
}

/** The width of a column in pixels. */
export function widthOf(layout, key) {
  const w = layout && layout.widths ? layout.widths[key] : undefined;
  return Number.isFinite(w) ? clamp(Math.round(w), MIN_WIDTH, MAX_WIDTH) : DEFAULT_WIDTH;
}

/** The layout with this column's width set (clamped to what the server takes). */
export function withWidth(layout, key, w) {
  return { ...layout, widths: { ...(layout.widths || {}), [key]: clamp(Math.round(w), MIN_WIDTH, MAX_WIDTH) } };
}

/** The width a column gets from a drag or an arrow key: `delta` pixels, the right way round in a right-to-left page. */
export function widthAfter(layout, key, delta, rtl = false) {
  return withWidth(layout, key, widthOf(layout, key) + (rtl ? -delta : delta));
}

/** The layout with a column shown or hidden (the first column stays: a table with none is no table). */
export function withToggled(layout, form, key) {
  const now = columnsFor(form, layout).map((f) => f.key);
  const next = now.includes(key) ? now.filter((k) => k !== key) : [...now, key];
  return { ...layout, columns: next.length ? next : now };
}

/** The layout with a column moved one place (-1 earlier, +1 later). */
export function withMoved(layout, form, key, step) {
  const now = columnsFor(form, layout).map((f) => f.key);
  const i = now.indexOf(key);
  const j = i + step;
  if (i < 0 || j < 0 || j >= now.length) return { ...layout, columns: now };
  [now[i], now[j]] = [now[j], now[i]];
  return { ...layout, columns: now };
}

/** The layout with the number of leading columns kept in view (0 to 5; the id column is always kept). */
export function withFrozen(layout, n) {
  return { ...layout, frozen: clamp(Math.round(Number(n) || 0), 0, MAX_FROZEN) };
}

/** The start offsets of the kept columns (id first), in pixels, for sticky cells: [0, ID_WIDTH, ...]. */
export function frozenOffsets(cols, layout) {
  const n = layout && Number.isFinite(layout.frozen) ? layout.frozen : 0;
  const out = [0];
  let at = ID_WIDTH;
  for (let i = 0; i < Math.min(n, cols.length); i += 1) {
    out.push(at);
    at += widthOf(layout, cols[i].key);
  }
  return out;
}

/** The total width of the table in pixels. */
export function tableWidth(cols, layout) {
  return ID_WIDTH + cols.reduce((n, f) => n + widthOf(layout, f.key), 0);
}

/** What the server stores of a layout (only what it takes). */
export function layoutBody(layout, form) {
  const cols = columnsFor(form, layout).map((f) => f.key);
  const widths = {};
  for (const k of cols) if (layout.widths && Number.isFinite(layout.widths[k])) widths[k] = widthOf(layout, k);
  return { columns: cols, widths, frozen: layout && Number.isFinite(layout.frozen) ? clamp(layout.frozen, 0, MAX_FROZEN) : 0 };
}

// ---- saved views -------------------------------------------------------------------------------------------------

/** The table state of a saved view: sort keys ('qty', '-name'), filters, the search text. */
export function stateOfView(v) {
  return {
    sort: (v.sort || []).map((k) => `${k.desc ? '-' : ''}${k.field}${k.natural ? ':n' : ''}`),
    filters: (v.filters || []).map((f) => ({ field: f.field, op: f.op, value: f.value, from: f.from, to: f.to, values: f.values })),
    q: v.q || '',
  };
}

/** The body of a view to save: its title, the table state, and the columns shown. */
export function viewBody(title, state, form, layout, forApp) {
  return {
    title,
    scope: forApp ? 'app' : 'person',
    sort: state.sort.map((k) => {
      const o = { field: k.replace(/^-/, '').replace(/:n$/, ''), desc: k.startsWith('-') };
      if (k.endsWith(':n')) o.natural = true;
      return o;
    }),
    filters: state.filters.filter((f) => f.field).map((f) => {
      const o = { field: f.field, op: f.op };
      for (const m of ['value', 'from', 'to', 'values']) if (f[m] !== undefined && f[m] !== null && f[m] !== '') o[m] = f[m];
      return o;
    }),
    q: state.q || '',
    columns: columnsFor(form, layout).map((f) => f.key),
  };
}

/** A name the server accepts (a-z, 0-9, - and _) made from a title. */
export function viewName(title) {
  const n = String(title).toLowerCase().replace(/[^a-z0-9_-]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 40);
  return n || 'view';
}
