// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The pure half of the report page: where a report runs and prints (a developer's door or an app's), the
// values a report asks for as the API wants them, the zoom steps and the file name of a download.  What is
// shown is the server's own PDF of the run: nothing here lays a report out.

/** The API path of a report's routes: the developer's `/dbs/D/reports/N`, or an app's `/dbs/D/apps/A/reports/N`. */
export function reportBase(db, name, app) {
  const d = encodeURIComponent(db);
  return app ? `/dbs/${d}/apps/${encodeURIComponent(app)}/reports/${encodeURIComponent(name)}` : `/dbs/${d}/reports/${encodeURIComponent(name)}`;
}

/** The kind of control a parameter of this type gets: a checkbox, a date box, or a text box (with what to show). */
export function controlOf(type) {
  switch (type) {
    case 'boolean': return { tag: 'checkbox' };
    case 'date': return { tag: 'date' };
    case 'number': return { tag: 'text', mode: 'decimal' };
    case 'integer': return { tag: 'text', mode: 'numeric' };
    default: return { tag: 'text', mode: 'text' };
  }
}

/** The text a control starts with: the declared default as text ('' for none). */
export function startValue(decl) {
  if (decl.default === null || decl.default === undefined) return decl.type === 'boolean' ? false : '';
  if (decl.type === 'boolean') return decl.default === true || decl.default === 'true';
  return String(decl.default);
}

/**
 * The `params` object of a run from what the person typed: an empty box sends nothing (the server uses the
 * declared default), a checkbox sends its boolean, the rest go as typed (the server types them by their declaration).
 * Returns { params, missing }: the names of required values left empty.
 */
export function paramsOf(decls, values) {
  const params = {};
  const missing = [];
  for (const d of decls) {
    const v = values[d.name];
    if (d.type === 'boolean') {
      params[d.name] = Boolean(v);
      continue;
    }
    const text = String(v ?? '').trim();
    if (text === '') {
      if (d.required && (d.default === null || d.default === undefined)) missing.push(d.name);
      continue;
    }
    params[d.name] = text;
  }
  return { params, missing };
}

/** The body of a run or a print. */
export function runBody(format, params) {
  return { format, params };
}

/** The body of a print on a server printer. */
export function printBody(printer, copies, duplex, params) {
  const n = Number.parseInt(copies, 10);
  return { printer, copies: Number.isFinite(n) && n >= 1 ? Math.min(n, 9999) : 1, duplex: Boolean(duplex), params };
}

export const ZOOMS = [0.5, 0.75, 1, 1.25, 1.5, 2, 3];

/** The next zoom step (`dir` 1 larger, -1 smaller); the same when there is none. */
export function stepZoom(zoom, dir) {
  const i = ZOOMS.indexOf(zoom);
  const at = i < 0 ? ZOOMS.findIndex((z) => z >= zoom) : i;
  const next = Math.max(0, Math.min(ZOOMS.length - 1, (at < 0 ? ZOOMS.length - 1 : at) + dir));
  return ZOOMS[next];
}

/** A download's file name: the report's name, lower case, safe characters only, `.pdf`. */
export function pdfName(name) {
  const base = String(name || 'report').toLowerCase().replace(/[^a-z0-9_.-]+/g, '-').replace(/^-+|-+$/g, '');
  return `${base || 'report'}.pdf`;
}
