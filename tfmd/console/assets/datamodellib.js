// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The pure half of the Data model page (W6a): the catalog and its data health become a model of record cards (rows, groups drawn as
// tables inside the card, refs from a field or a group column, formulas and the fields they read), the geometry of each card, the
// edges, the layout (dagre) with the person's own places on top, the big-catalog moves (grow by refs, the path between two files, the
// most cards on screen), the keyboard walk, the sample record (masked), the text view of the same model and its Markdown, and the
// layout file.  datamodel.js draws it; nothing here touches the page.  Every word is a catalog message (`dm.*`).

import { t } from './i18n.js';

/** The most cards on screen at once: more are asked to be narrowed first. */
export const MAX_CARDS = 60;

/** The measures of a card, in picture units. */
export const GEOM = { cardW: 224, head: 32, row: 22, groupHead: 24, colHead: 20, groupFoot: 20, pad: 8, colW: 88, sampleRows: 2 };

const LEVELS = ['ok', 'notice', 'warning', 'serious'];

// ---- the model ---------------------------------------------------------------------------------------------------

/** The flags a field shows. */
function flagsOf(fd) {
  return {
    indexed: Boolean(fd.index),
    checked: Boolean(fd.checked),
    sensitive: Boolean(fd.sensitive),
    encrypted: Boolean(fd.encrypted),
    unique: Boolean(fd.unique),
    required: Boolean(fd.required),
  };
}

function fieldModel(fd, names, invalid) {
  const c = fd.computed || null;
  return {
    name: fd.name,
    id: fd.id,
    pos: fd.position || 0,
    type: fd.type,
    shape: fd.shape || 'single',
    description: fd.description || '',
    flags: flagsOf(fd),
    group: fd.group || null,
    computed: c ? { expr: c.expr || '', stored: fd.stored === true || c.mode === 'stored', heavy: Boolean(fd.heavy), error: c.error || null, needsReview: Boolean(c.needs_review), inputs: (c.refs || []).map((id) => names.get(id)).filter(Boolean) } : null,
    ref: fd.ref ? { file: fd.ref.file, reverse: fd.ref.reverse, by: (fd.ref.key || []).join(', ') } : null,
    invalid: invalid.get(fd.name) || 0,
  };
}

/**
 * The model of the catalog (`GET /dbs/{db}/catalog`) with its data health (`GET /dbs/{db}/catalog/health`, or none): a map of files by name,
 * each `{ name, description, sensitive, defined, records, idName, idType, singles, groups, usedBy, refs, health }`.
 */
export function buildModel(catalog, health) {
  const healthOf = new Map(((health && health.files) || []).map((f) => [f.name, f]));
  const files = new Map();
  for (const f of (catalog && catalog.files) || []) {
    const h = healthOf.get(f.name) || null;
    const fields = f.fields || [];
    const names = new Map(fields.map((x) => [x.id, x.name]));
    const invalid = new Map(((h && h.fields) || []).map((x) => [x.name, x.invalid]));
    const all = fields.map((x) => fieldModel(x, names, invalid));
    const groupHealth = new Map(((h && h.groups) || []).map((g) => [g.name, g]));
    const groups = (f.groups || []).map((g) => ({
      name: g.name,
      columns: all.filter((x) => x.group === g.name),
      health: groupHealth.get(g.name) || null,
    })).filter((g) => g.columns.length > 0);
    const inGroup = new Set(groups.map((g) => g.name));
    const singles = all.filter((x) => !x.group || !inGroup.has(x.group));
    files.set(f.name, {
      name: f.name,
      description: f.description || '',
      sensitive: Boolean(f.sensitive),
      defined: Boolean(f.defined),
      records: h ? h.records : null,
      sampled: h && h.sampled !== undefined ? { read: h.sampled, of: h.of } : null,
      idName: (f.id && f.id.name) || 'ID',
      idType: (f.id && f.id.type) || 'text',
      singles,
      groups,
      usedBy: (f.reverse_relationships || []).map((r) => ({ file: r.from, field: r.field, reverse: r.name })),
      refs: all.filter((x) => x.ref),
      health: h,
    });
  }
  return { files };
}

/** The names of the files in order. */
export function fileNames(model) {
  return [...model.files.keys()];
}

/** Every file that the shown ones are drawn with: only what exists. */
export function onlyKnown(model, names) {
  return names.filter((n) => model.files.has(n));
}

// ---- marks and words ---------------------------------------------------------------------------------------------

/** The mark of a field's shape beside its type: a list, a list of lists, or none. */
export function shapeMark(shape) {
  return shape === 'multi' ? t('dm.mark.multi') : shape === 'multi2' ? t('dm.mark.multi2') : '';
}

/** The type as the card shows it: `text`, `text ⋮`, `ref ORDERS`. */
export function typeText(f) {
  const base = f.ref ? t('dm.type.ref', { file: f.ref.file }) : f.type;
  const mark = shapeMark(f.shape);
  return mark ? `${base} ${mark}` : base;
}

/** The MV view of a field: its attribute position as an MV programmer writes it. */
export function mvText(f) {
  if (!f.pos) return t('dm.mv.virtual');
  if (f.shape === 'multi') return `<${f.pos},1>`;
  if (f.shape === 'multi2') return `<${f.pos},1,1>`;
  return `<${f.pos}>`;
}

/** The flags of a field as marks, in a fixed order. */
export function flagMarks(f) {
  const out = [];
  if (f.flags.indexed) out.push('indexed');
  if (f.flags.checked) out.push('checked');
  if (f.flags.sensitive || f.flags.encrypted) out.push('sensitive');
  return out;
}

/** The word of a mark (a short catalog message). */
export function markText(name) {
  return t(`dm.mark.${name}`);
}

/** The level of a group: `ok` when there is no health. */
export function levelOf(group) {
  const l = group && group.health && group.health.level;
  return LEVELS.includes(l) ? l : 'ok';
}

/** The words a badge shows: nothing for ok. */
export function badgeText(group) {
  const l = levelOf(group);
  return l === 'ok' ? '' : t(`dm.level.${l}`);
}

/** The longer words of a group's health (the badge's hover and focus text): the reason in plain words and the numbers. */
export function healthText(group) {
  const h = group && group.health;
  if (!h) return t('dm.health.none');
  const parts = [];
  if (h.reason) parts.push(h.reason);
  parts.push(t('dm.health.numbers', { median: h.rows.median, p95: h.rows.p95, max: h.rows.max, bytes: h.bytes.max }));
  parts.push(t('dm.health.growth', { added: h.growth.rows_added, removed: h.growth.rows_removed, days: h.growth.window_days }));
  if (h.stale_writes > 0) parts.push(t('dm.health.stale', { n: h.stale_writes }));
  if (h.fix) parts.push(t('dm.health.fix'));
  return parts.join(' ');
}

/** The line under a group's table: "typically 3 rows, at most 14", or that no record has any. */
export function groupSummary(group) {
  const h = group && group.health;
  if (!h || h.rows.max === 0) return t('dm.group.none');
  return t('dm.group.summary', { median: h.rows.median, max: h.rows.max });
}

/** What invalid values of a field say (the badge beside it): empty for none. */
export function invalidText(f) {
  return f.invalid > 0 ? t('dm.invalid', { n: f.invalid }) : '';
}

// ---- geometry ----------------------------------------------------------------------------------------------------

/** The keys of the rows of a card, top to bottom: `id`, `f:NAME`, then for each group `g:GROUP` and `c:GROUP.COLUMN`. */
export function rowKeys(fm) {
  const keys = ['id'];
  for (const f of fm.singles) keys.push(`f:${f.name}`);
  for (const g of fm.groups) {
    keys.push(`g:${g.name}`);
    for (const c of g.columns) keys.push(`c:${g.name}.${c.name}`);
  }
  return keys;
}

/**
 * The size of a card and where each of its rows is: `{ w, h, rowY, colX, groupTop }`.  `rowY` is the vertical middle of a row (a
 * column's is its heading's), `colX` the horizontal middle of a column of a group.  With the sample record on, a group has room for
 * the sample rows.
 */
export function geometry(fm, opts = {}) {
  const G = GEOM;
  const cols = Math.max(0, ...fm.groups.map((g) => g.columns.length));
  const w = Math.max(G.cardW, cols * G.colW + 2 * G.pad);
  const rowY = {};
  const colX = {};
  const groupTop = {};
  let y = G.head;
  rowY.id = y + G.row / 2;
  y += G.row;
  for (const f of fm.singles) {
    rowY[`f:${f.name}`] = y + G.row / 2;
    y += G.row;
  }
  for (const g of fm.groups) {
    groupTop[g.name] = y;
    rowY[`g:${g.name}`] = y + G.groupHead / 2;
    y += G.groupHead;
    g.columns.forEach((c, i) => {
      rowY[`c:${g.name}.${c.name}`] = y + G.colHead / 2;
      colX[`${g.name}.${c.name}`] = G.pad + i * G.colW + G.colW / 2;
    });
    y += G.colHead;
    if (opts.sample) y += G.sampleRows * G.row;
    y += G.groupFoot;
  }
  // "used by ORDERS.customer": one line for each ref that points at this file
  const usedTop = y;
  y += fm.usedBy.length * G.row;
  return { w, h: y + G.pad, rowY, colX, groupTop, usedTop };
}

// ---- edges -------------------------------------------------------------------------------------------------------

/**
 * The refs between the shown files: one edge per ref field, leaving the field's row (or the group column's cell).  A ref to a file that is
 * not shown has no edge; `hidden` counts them, so the page can say there are more.
 */
export function edgesOf(model, names) {
  const shown = new Set(names);
  const edges = [];
  let hidden = 0;
  for (const n of names) {
    const fm = model.files.get(n);
    if (!fm) continue;
    for (const f of fm.refs) {
      if (!model.files.has(f.ref.file) || !shown.has(f.ref.file)) { hidden += 1; continue; }
      edges.push({
        from: n,
        field: f.name,
        group: f.group,
        key: f.group ? `c:${f.group}.${f.name}` : `f:${f.name}`,
        to: f.ref.file,
        many: f.shape !== 'single',
        reverse: f.ref.reverse,
        id: `${n}.${f.name}`,
      });
    }
  }
  return { edges, hidden };
}

/** The line of an edge: leaves the right side of the card at the row's height, ends at the left side of the target (a ref to itself loops). */
export function edgePath(edge, pos, geoms) {
  const a = pos[edge.from];
  const ga = geoms[edge.from];
  const b = pos[edge.to];
  const gb = geoms[edge.to];
  if (!a || !b || !ga || !gb) return null;
  const sy = a.y + (ga.rowY[edge.key] === undefined ? GEOM.head / 2 : ga.rowY[edge.key]);
  const sx = a.x + ga.w;
  if (edge.from === edge.to) {
    const ty = a.y + GEOM.head / 2;
    const out = 48;
    return { d: `M ${sx} ${sy} C ${sx + out} ${sy}, ${sx + out} ${ty}, ${sx} ${ty}`, tx: sx, ty, dir: -1 };
  }
  const tx = b.x;
  const ty = b.y + GEOM.head / 2;
  const reach = Math.max(48, Math.abs(tx - sx) / 2);
  const d = `M ${sx} ${sy} C ${sx + reach} ${sy}, ${tx - reach} ${ty}, ${tx} ${ty}`;
  return { d, tx, ty, dir: 1 };
}

/** The little lines of a formula: from its row to each field it reads, down the card's left side. */
export function formulaPaths(fm, geom, at) {
  const out = [];
  for (const f of fm.singles.concat(...fm.groups.map((g) => g.columns))) {
    if (!f.computed) continue;
    const from = f.group ? `c:${f.group}.${f.name}` : `f:${f.name}`;
    const inputs = [];
    for (const name of f.computed.inputs) {
      const other = [...fm.singles, ...fm.groups.flatMap((g) => g.columns)].find((x) => x.name === name);
      if (!other) continue;
      const key = other.group ? `c:${other.group}.${other.name}` : `f:${other.name}`;
      if (geom.rowY[key] === undefined || geom.rowY[from] === undefined) continue;
      inputs.push({ name, key, y1: at.y + geom.rowY[from], y2: at.y + geom.rowY[key] });
    }
    out.push({ formula: f.name, from, inputs, x: at.x });
  }
  return out;
}

// ---- layout ------------------------------------------------------------------------------------------------------

/**
 * The places of the cards: dagre lays them out left to right (a file that refers to others to the left of them); a place the person
 * saved is kept.  `dagre` is the vendored library; `saved` is `{ NAME: { x, y } }`.  Returns `{ NAME: { x, y } }` (top left corners).
 */
export function layoutCards(dagre, model, names, geoms, saved) {
  const g = new dagre.graphlib.Graph();
  g.setGraph({ rankdir: 'LR', nodesep: 36, ranksep: 120, marginx: 24, marginy: 24 });
  g.setDefaultEdgeLabel(() => ({}));
  for (const n of names) g.setNode(n, { width: geoms[n].w, height: geoms[n].h });
  const { edges } = edgesOf(model, names);
  for (const e of edges) if (e.from !== e.to) g.setEdge(e.from, e.to);
  dagre.layout(g);
  const out = {};
  for (const n of names) {
    const nd = g.node(n);
    const s = saved && saved[n];
    out[n] = s && Number.isFinite(s.x) && Number.isFinite(s.y) ? { x: s.x, y: s.y } : { x: Math.round(nd.x - geoms[n].w / 2), y: Math.round(nd.y - geoms[n].h / 2) };
  }
  return out;
}

/** The box that holds every card: `{ x, y, w, h }`, a margin around. */
export function bounds(pos, geoms, margin = 24) {
  const names = Object.keys(pos);
  if (!names.length) return { x: 0, y: 0, w: 1, h: 1 };
  let x1 = Infinity;
  let y1 = Infinity;
  let x2 = -Infinity;
  let y2 = -Infinity;
  for (const n of names) {
    x1 = Math.min(x1, pos[n].x);
    y1 = Math.min(y1, pos[n].y);
    x2 = Math.max(x2, pos[n].x + geoms[n].w);
    y2 = Math.max(y2, pos[n].y + geoms[n].h);
  }
  return { x: x1 - margin, y: y1 - margin, w: x2 - x1 + 2 * margin, h: y2 - y1 + 2 * margin };
}

/** The view (`{ x, y, k }` of a d3 zoom) that fits a box into a window of the given size. */
export function fitView(box, width, height) {
  const k = Math.max(0.05, Math.min(2, Math.min(width / box.w, height / box.h)));
  return { k, x: (width - box.w * k) / 2 - box.x * k, y: (height - box.h * k) / 2 - box.y * k };
}

/** The next zoom of a key (`+`, `-`, `0`: fit): the zoom factor is held between 5 and 800 percent. */
export function zoomStep(k, key) {
  if (key === '+' || key === '=') return Math.min(8, k * 1.25);
  if (key === '-' || key === '_') return Math.max(0.05, k / 1.25);
  return k;
}

// ---- the big catalog ---------------------------------------------------------------------------------------------

/** The names the picture will draw: at most `MAX_CARDS`; `cut` is how many were left out. */
export function limitCards(names) {
  const seen = [...new Set(names)];
  return { names: seen.slice(0, MAX_CARDS), cut: Math.max(0, seen.length - MAX_CARDS) };
}

/** The files `name` refers to (`out`), the files that refer to it (`in`), or both. */
export function neighbours(model, name, dir) {
  const fm = model.files.get(name);
  if (!fm) return [];
  const out = new Set();
  if (dir !== 'in') for (const f of fm.refs) if (model.files.has(f.ref.file)) out.add(f.ref.file);
  if (dir !== 'out') for (const u of fm.usedBy) if (model.files.has(u.file)) out.add(u.file);
  out.delete(name);
  return [...out];
}

/** The shown set grown by what `name` refers to or is referred by. */
export function grow(model, shown, name, dir) {
  return limitCards([...shown, ...neighbours(model, name, dir)]);
}

/** The shortest chain of refs from `a` to `b`, either way along a ref (an array of file names), or null when none joins them. */
export function findPath(model, a, b) {
  if (!model.files.has(a) || !model.files.has(b)) return null;
  if (a === b) return [a];
  const prev = new Map([[a, null]]);
  const queue = [a];
  while (queue.length) {
    const cur = queue.shift();
    for (const n of neighbours(model, cur, 'both')) {
      if (prev.has(n)) continue;
      prev.set(n, cur);
      if (n === b) {
        const path = [b];
        for (let x = prev.get(b); x !== null; x = prev.get(x)) path.unshift(x);
        return path;
      }
      queue.push(n);
    }
  }
  return null;
}

/** The files whose name, description or field names hold the text (case does not matter), the best first. */
export function searchFiles(model, text) {
  const q = text.trim().toLowerCase();
  if (!q) return [];
  const score = (fm) => {
    const name = fm.name.toLowerCase();
    if (name === q) return 4;
    if (name.startsWith(q)) return 3;
    if (name.includes(q)) return 2;
    if (fm.description.toLowerCase().includes(q) || [...fm.singles, ...fm.groups.flatMap((g) => g.columns)].some((f) => f.name.toLowerCase().includes(q))) return 1;
    return 0;
  };
  return [...model.files.values()].map((fm) => [fm, score(fm)]).filter(([, s]) => s > 0).sort((x, y) => y[1] - x[1] || x[0].name.localeCompare(y[0].name)).map(([fm]) => fm.name);
}

/** The first files to show: those the catalog's refs join most, up to a dozen (a small catalog shows them all). */
export function startingSet(model) {
  const names = fileNames(model);
  if (names.length <= 12) return names;
  const weight = (n) => neighbours(model, n, 'both').length;
  return [...names].sort((a, b) => weight(b) - weight(a) || a.localeCompare(b)).slice(0, 12);
}

// ---- keyboard ----------------------------------------------------------------------------------------------------

/** The row a key moves to inside a card (arrows, Home, End): the index into `rowKeys`, held in range. */
export function moveRow(count, index, key) {
  if (count <= 0) return 0;
  if (key === 'ArrowDown') return Math.min(count - 1, index + 1);
  if (key === 'ArrowUp') return Math.max(0, index - 1);
  if (key === 'Home') return 0;
  if (key === 'End') return count - 1;
  return index;
}

/** How far Shift and an arrow moves a card, in picture units, and in which direction (null for another key). */
export function nudge(key) {
  const step = 12;
  if (key === 'ArrowLeft') return { dx: -step, dy: 0 };
  if (key === 'ArrowRight') return { dx: step, dy: 0 };
  if (key === 'ArrowUp') return { dx: 0, dy: -step };
  if (key === 'ArrowDown') return { dx: 0, dy: step };
  return null;
}

// ---- the sample record -------------------------------------------------------------------------------------------

const SHOWN = 22;

function clip(text) {
  const s = String(text);
  return s.length > SHOWN ? `${s.slice(0, SHOWN - 1)}…` : s;
}

/**
 * What one real record puts on the card: `{ f:NAME: text, c:GROUP.COLUMN: [text, ...] }`.  A value that is hidden - the file or the field is
 * sensitive or encrypted, or the record's own `masked` list names it - is never put here: `null` stands for "hidden" and the card says so.
 */
export function sampleValues(fm, record) {
  const out = {};
  if (!record || !record.fields) return out;
  const hidden = new Set(record.masked || []);
  const hide = (f) => fm.sensitive || f.flags.sensitive || f.flags.encrypted || hidden.has(f.name);
  const show = (v) => (Array.isArray(v) ? v.map(clip).join(', ') : v === null || v === undefined ? '' : clip(v));
  for (const f of fm.singles) {
    out[`f:${f.name}`] = hide(f) ? null : show(record.fields[f.name]);
  }
  for (const g of fm.groups) {
    const rows = Array.isArray(record.fields[g.name]) ? record.fields[g.name] : [];
    for (const c of g.columns) {
      out[`c:${g.name}.${c.name}`] = hide(c) ? null : rows.slice(0, GEOM.sampleRows).map((r) => show(r && typeof r === 'object' ? r[c.name] : ''));
    }
  }
  return out;
}

// ---- the text view -----------------------------------------------------------------------------------------------

/** One field as a line of the text view. */
function fieldLine(f, mv) {
  const bits = [typeText(f)];
  for (const m of flagMarks(f)) bits.push(markText(m));
  if (f.computed) bits.push(f.computed.stored ? t('dm.formula.stored') : t('dm.formula.virtual'));
  if (f.computed && f.computed.heavy) bits.push(t('dm.formula.heavy'));
  if (f.computed && f.computed.error) bits.push(t('dm.formula.broken', { error: f.computed.error }));
  if (f.invalid > 0) bits.push(invalidText(f));
  if (mv) bits.push(mvText(f));
  return t('dm.text.field', { name: f.name, details: bits.join(', ') });
}

/**
 * The model as a nested list for the screen reader and the phone: `[{ name, title, lines: [text], groups: [{ name, title, lines }] }]`
 * for the shown files, in order.  The same words as the picture.
 */
export function textView(model, names, opts = {}) {
  const out = [];
  for (const n of names) {
    const fm = model.files.get(n);
    if (!fm) continue;
    const lines = [];
    lines.push(t('dm.text.id', { name: fm.idName, type: fm.idType }));
    for (const f of fm.singles) {
      lines.push(fieldLine(f, opts.mv));
      if (f.ref) lines.push(t('dm.text.refers', { name: f.name, file: f.ref.file, reverse: f.ref.reverse, many: f.shape === 'single' ? t('dm.text.one') : t('dm.text.many') }));
    }
    const groups = fm.groups.map((g) => {
      const gl = g.columns.map((c) => {
        const base = fieldLine(c, opts.mv);
        return c.ref ? `${base} ${t('dm.text.refers', { name: c.name, file: c.ref.file, reverse: c.ref.reverse, many: c.shape === 'single' ? t('dm.text.one') : t('dm.text.many') })}` : base;
      });
      gl.push(groupSummary(g));
      const b = badgeText(g);
      return { name: g.name, title: b ? t('dm.text.group_level', { name: g.name, level: b }) : t('dm.text.group', { name: g.name }), lines: gl, health: g.health ? healthText(g) : '' };
    });
    for (const u of fm.usedBy) lines.push(t('dm.text.used_by', { file: u.file, field: u.field }));
    const records = fm.records === null ? '' : fm.sampled ? t('dm.records.sampled', { n: fm.records, read: fm.sampled.read }) : t('dm.records', { n: fm.records });
    out.push({ name: n, title: fm.sensitive ? t('dm.text.file_sensitive', { name: n }) : n, description: fm.description, records, lines, groups });
  }
  return out;
}

/** The text view as Markdown (what the picture's export gives to the person who wants words). */
export function textMarkdown(model, names, opts = {}) {
  const lines = [];
  for (const f of textView(model, names, opts)) {
    lines.push(`## ${f.title}`, '');
    if (f.description) lines.push(f.description, '');
    if (f.records) lines.push(f.records, '');
    for (const l of f.lines) lines.push(`- ${l}`);
    for (const g of f.groups) {
      lines.push(`- ${g.title}`);
      for (const l of g.lines) lines.push(`  - ${l}`);
      if (g.health) lines.push(`  - ${g.health}`);
    }
    lines.push('');
  }
  return `${lines.join('\n')}\n`;
}

// ---- the layout file ---------------------------------------------------------------------------------------------

/** The name a saved layout is given (the project file `files/NAME.diagram.json`). */
export const LAYOUT_NAME = 'layout';

/** The path of a layout file in a project. */
export function layoutPath(name = LAYOUT_NAME) {
  return `files/${name}.diagram.json`;
}

/** The text of a layout file: the places of the cards the person has and the view; keys sorted, so a diff shows only what moved. */
export function layoutText(pos, view) {
  const cards = {};
  for (const n of Object.keys(pos).sort()) cards[n] = { x: Math.round(pos[n].x), y: Math.round(pos[n].y) };
  const doc = { webmv: 1, cards };
  if (view) doc.view = { x: Math.round(view.x), y: Math.round(view.y), zoom: Math.max(5, Math.min(800, Math.round(view.k * 100))) };
  return `${JSON.stringify(doc, null, 2)}\n`;
}

/** The places and the view in a layout file's text; null when the text is not one. */
export function parseLayout(text) {
  let doc;
  try { doc = JSON.parse(text); } catch (e) { return null; }
  if (!doc || typeof doc !== 'object' || doc.webmv !== 1 || !doc.cards || typeof doc.cards !== 'object') return null;
  const cards = {};
  for (const [n, p] of Object.entries(doc.cards)) if (p && Number.isFinite(p.x) && Number.isFinite(p.y)) cards[n] = { x: p.x, y: p.y };
  const view = doc.view && Number.isFinite(doc.view.zoom) ? { x: doc.view.x, y: doc.view.y, k: doc.view.zoom / 100 } : null;
  return { cards, view };
}

/** The bundle a "Save layout" deploys: the newest version's programs and files with the layout file added (or replaced). */
export function bundleWithLayout(version, text, name = LAYOUT_NAME) {
  const programs = {};
  const files = {};
  for (const p of (version && version.programs) || []) if (p && p.name !== undefined && p.source !== undefined) programs[p.name] = p.source;
  for (const f of (version && version.files) || []) if (f && f.path !== undefined && f.text !== undefined) files[f.path] = f.text;
  files[layoutPath(name)] = text;
  return { programs, files };
}

// ---- the exported SVG --------------------------------------------------------------------------------------------

/** The style text an exported picture carries inside itself (it has no page to take a stylesheet from): the light colours. */
export const EXPORT_CSS = [
  '.dm-card{fill:#ffffff;stroke:#5a6572;stroke-width:1}',
  '.dm-head{fill:#0b5cad}',
  '.dm-title{fill:#ffffff;font:600 14px sans-serif}',
  '.dm-text{fill:#1b1f24;font:12px sans-serif}',
  '.dm-muted{fill:#5a6572;font:11px sans-serif}',
  '.dm-line{fill:none;stroke:#0b5cad;stroke-width:1.5}',
  '.dm-cell{fill:#f6f7f9;stroke:#d3d9e0}',
  '.dm-level-notice{fill:#8a5a00}',
  '.dm-level-warning{fill:#b3261e}',
  '.dm-level-serious{fill:#b3261e}',
].join('\n');

/** A whole SVG file from the picture's inner markup: its size, a title, and the style it needs; nothing else is referred to. */
export function svgDocument(inner, box, title) {
  const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  return `<?xml version="1.0" encoding="UTF-8"?>\n<svg xmlns="http://www.w3.org/2000/svg" viewBox="${box.x} ${box.y} ${box.w} ${box.h}" width="${box.w}" height="${box.h}">\n<title>${esc(title)}</title>\n<style>${EXPORT_CSS}</style>\n${inner}\n</svg>\n`;
}
