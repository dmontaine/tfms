// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The pure half of the form designer (W2b): the working copy of a form of `controls` and the moves that change it (insert, move, nest,
// remove, duplicate, rename), the ids it makes, the undo / redo history, the palette made from the catalog, what each key does, where a
// drop lands, the properties a control may have, the JSON diff a person reviews before Save, the diagnostics placed at their controls
// and the bundle a Save sends.  No DOM here, so Deno can test it; the page (formdesign.js) draws it and listens.
//
// A control is { id, kind, bind?, label?, help?, props?, anchor?, action?, count?, use?, controls? } as the form/1 format says.  Every
// function that changes a list of controls returns a NEW list (the old one is never touched), or null when the change is not allowed.

import { t } from './i18n.js';

/** Every kind the palette offers, in the order it shows them. */
export const PALETTE_KINDS = ['field', 'section', 'tabs', 'tab', 'columns', 'table', 'lookup', 'list_lookup', 'button', 'text', 'computed'];

/** The kinds that hold other controls. */
export const CONTAINER_KINDS = ['section', 'tabs', 'tab', 'columns'];

/** The kinds the palette shows greyed, with the round that builds them. */
export const GREYED_KINDS = { lookup: 'W2d', list_lookup: 'W2d' };

/** A control id: lower-case letters, digits and `_`, starting with a letter, at most 60 bytes. */
export const ID_PATTERN = /^[a-z][a-z0-9_]*$/;
export const MAX_ID = 60;

/** The built-in actions of a button. */
export const ACTIONS = ['save', 'cancel', 'new', 'delete', 'next', 'previous'];

/** The most steps the history keeps. */
export const HISTORY_LIMIT = 100;

/** The preview's widths and colour schemes. */
export const WIDTHS = ['phone', 'tablet', 'desktop'];
export const SCHEMES = ['light', 'dark'];

/** The designer needs this much room (in rem): narrower, the form opens read only with its preview. */
export const MIN_REM = 40;

export const clone = (x) => JSON.parse(JSON.stringify(x));

// ---- ids -----------------------------------------------------------------------------------------------------------

/** An id made from words: lower case, anything else becomes `_`, starting with a letter, at most 60 bytes ("Ship to" is `ship_to`). */
export function idFrom(text) {
  let s = String(text || '').toLowerCase().replace(/[^a-z0-9_]+/g, '_').replace(/_+/g, '_').replace(/^_+|_+$/g, '');
  if (!/^[a-z]/.test(s)) s = s ? `c_${s}` : 'control';
  return s.slice(0, MAX_ID).replace(/_+$/, '') || 'control';
}

/** An id not in `taken`: `amount`, then `amount_2`, `amount_3` (the base is cut to keep the whole within the limit). */
export function uniqueId(base, taken) {
  const root = idFrom(base);
  if (!taken.has(root)) return root;
  for (let n = 2; ; n += 1) {
    const tail = `_${n}`;
    const id = root.slice(0, MAX_ID - tail.length) + tail;
    if (!taken.has(id)) return id;
  }
}

/** Every id in a list of controls (and below). */
export function allIds(controls) {
  const out = new Set();
  walk(controls, (c) => out.add(c.id));
  return out;
}

/** Visits every control, depth first: fn(control, parentControl | null). */
export function walk(controls, fn, parent = null) {
  for (const c of controls || []) {
    fn(c, parent);
    if (Array.isArray(c.controls)) walk(c.controls, fn, c);
  }
}

/** Why an id typed for the control `self` is not good, as a catalog key, or null when it is. */
export function idProblem(id, controls, self) {
  if (!ID_PATTERN.test(id)) return 'fd.id.bad';
  if (new TextEncoder().encode(id).length > MAX_ID) return 'fd.id.long';
  let taken = false;
  walk(controls, (c) => { if (c.id === id && c.id !== self) taken = true; });
  return taken ? 'fd.id.taken' : null;
}

// ---- finding and changing ------------------------------------------------------------------------------------------

/** Where a control is: { node, parent (the container control or null), list (the array it is in), index }, or null. */
export function locate(controls, id, parent = null) {
  for (let i = 0; i < (controls || []).length; i += 1) {
    const c = controls[i];
    if (c.id === id) return { node: c, parent, list: controls, index: i };
    if (Array.isArray(c.controls)) {
      const r = locate(c.controls, id, c);
      if (r) return r;
    }
  }
  return null;
}

/** Whether a control of kind `child` may sit in a container of kind `parent` (null: the top of the form). */
export function canContain(parent, child) {
  if (parent === null) return child !== 'tab';
  if (parent === 'tabs') return child === 'tab';
  if (!CONTAINER_KINDS.includes(parent)) return false;
  return child !== 'tab';
}

/** The controls as a flat list of { control, depth, parentId, index } in depth-first order (the outline). */
export function outline(controls) {
  const out = [];
  const go = (list, depth, parentId) => list.forEach((c, index) => {
    out.push({ control: c, depth, parentId, index });
    if (Array.isArray(c.controls)) go(c.controls, depth + 1, c.id);
  });
  go(controls || [], 1, null);
  return out;
}

/** True when `id` is `ancestor` or sits inside it. */
function inside(controls, ancestor, id) {
  const a = locate(controls, ancestor);
  if (!a) return false;
  let found = false;
  walk([a.node], (c) => { if (c.id === id) found = true; });
  return found;
}

/** A new list with `node` put in the container `parentId` (null: the top) at `index` (past the end: the end); null when not allowed. */
export function insertAt(controls, parentId, index, node) {
  const next = clone(controls);
  let list = next;
  let parentKind = null;
  if (parentId !== null) {
    const p = locate(next, parentId);
    if (!p) return null;
    if (!Array.isArray(p.node.controls)) p.node.controls = [];
    list = p.node.controls;
    parentKind = p.node.kind;
  }
  if (!canContain(parentKind, node.kind)) return null;
  list.splice(Math.max(0, Math.min(list.length, index)), 0, clone(node));
  return next;
}

/** A new list with the control `id` moved to the container `parentId` at `index` (counted as the container is once the control is out of it). */
export function moveTo(controls, id, parentId, index) {
  if (id === parentId || (parentId !== null && inside(controls, id, parentId))) return null;
  const next = clone(controls);
  const at = locate(next, id);
  if (!at) return null;
  at.list.splice(at.index, 1);
  let list = next;
  let parentKind = null;
  if (parentId !== null) {
    const p = locate(next, parentId);
    if (!p) return null;
    if (!Array.isArray(p.node.controls)) p.node.controls = [];
    list = p.node.controls;
    parentKind = p.node.kind;
  }
  if (!canContain(parentKind, at.node.kind)) return null;
  list.splice(Math.max(0, Math.min(list.length, index)), 0, at.node);
  return next;
}

/**
 * The keyboard's moves (Alt + arrows): `up` and `down` change the place among the siblings, `in` makes the control the last one inside the
 * container above it, `out` takes it out after the container it is in.  Null when it cannot move that way.
 */
export function keyMove(controls, id, dir) {
  const at = locate(controls, id);
  if (!at) return null;
  const parentId = at.parent ? at.parent.id : null;
  switch (dir) {
    case 'up': return at.index > 0 ? moveTo(controls, id, parentId, at.index - 1) : null;
    case 'down': return at.index < at.list.length - 1 ? moveTo(controls, id, parentId, at.index + 1) : null;
    case 'in': {
      const before = at.index > 0 ? at.list[at.index - 1] : null;
      if (!before || !CONTAINER_KINDS.includes(before.kind) || !canContain(before.kind, at.node.kind)) return null;
      return moveTo(controls, id, before.id, (before.controls || []).length);
    }
    case 'out': {
      if (!at.parent) return null;
      const up = locate(controls, at.parent.id);
      const grand = up.parent ? up.parent.id : null;
      return moveTo(controls, id, grand, up.index + 1);
    }
    default: return null;
  }
}

/** A new list without the control (and what is inside it). */
export function removeControl(controls, id) {
  const next = clone(controls);
  const at = locate(next, id);
  if (!at) return null;
  at.list.splice(at.index, 1);
  return next;
}

/** A copy of the control (and what is inside it) with new ids, put after the original: { controls, id } or null. */
export function duplicateControl(controls, id) {
  const next = clone(controls);
  const at = locate(next, id);
  if (!at) return null;
  const taken = allIds(next);
  const copy = clone(at.node);
  walk([copy], (c) => {
    const fresh = uniqueId(c.id, taken);
    taken.add(fresh);
    c.id = fresh;
  });
  at.list.splice(at.index + 1, 0, copy);
  return { controls: next, id: copy.id };
}

/** A new list with the members of `patch` set on the control (a member whose value is undefined or '' is taken away); an `id` renames it. */
export function updateControl(controls, id, patch) {
  const next = clone(controls);
  const at = locate(next, id);
  if (!at) return null;
  for (const [k, v] of Object.entries(patch)) {
    if (v === undefined || v === '' || v === null) delete at.node[k];
    else at.node[k] = v;
  }
  return next;
}

/** The anchor as the format wants it: only what is not the default (a phone shows `full`, a column count of 4), or undefined when empty. */
export function normalizeAnchor(a) {
  const out = {};
  const x = a || {};
  if (x.phone === 'hide') out.phone = 'hide';
  for (const k of ['tablet', 'desktop']) {
    const n = Number(x[k]);
    if (Number.isInteger(n) && n >= 1 && n <= 4) out[k] = n;
  }
  if (x.grow === true) out.grow = true;
  return Object.keys(out).length ? out : undefined;
}

/** The actions a button may have on a form that allows `allow` (read, create, update, delete). */
export function allowedActions(allow) {
  const can = (w) => (allow || []).includes(w);
  return ACTIONS.filter((a) => (a === 'save' ? can('create') || can('update') : a === 'new' ? can('create') : a === 'delete' ? can('delete') : true));
}

// ---- new controls and the palette ------------------------------------------------------------------------------------

/** The id a new control gets: from what it is bound to, else from its kind. */
export function idForNew(item, taken) {
  const b = item.bind;
  const word = b ? (b.field || b.ref || b.group || b.children || b.param || b.same_key || '') : '';
  return uniqueId(word || item.use || item.kind, taken);
}

/**
 * A new control for the palette item `item` ({ kind, bind?, props?, label?, action?, use? }), with an id not in `taken`.  A tabs control
 * starts with one tab; a button takes the first action the form allows.  `allow` is the form's.
 */
export function newControl(item, taken, allow) {
  const id = idForNew(item, taken);
  taken.add(id);
  const c = { id, kind: item.kind };
  if (item.bind) c.bind = clone(item.bind);
  if (item.props) c.props = clone(item.props);
  switch (item.kind) {
    case 'section': c.label = t('fd.new.section'); c.controls = []; break;
    case 'tabs': {
      const tabId = uniqueId('tab', taken);
      taken.add(tabId);
      c.controls = [{ id: tabId, kind: 'tab', label: t('fd.new.tab'), controls: [] }];
      break;
    }
    case 'tab': c.label = t('fd.new.tab'); c.controls = []; break;
    case 'columns': c.count = 2; c.controls = []; break;
    case 'button': c.label = item.label || t('fd.new.button'); c.action = item.action || allowedActions(allow)[0] || 'cancel'; break;
    case 'text': c.label = item.label || t('fd.new.text'); break;
    case 'computed': c.label = item.label || t('fd.new.computed'); break;
    case 'fragment': c.use = item.use; break;
    default: break;
  }
  return c;
}

/**
 * The palette made from the catalog's file `file` (one entry of `GET /dbs/{db}/catalog`'s `files`, with `catalog` its whole list, to follow
 * refs): the fields first, each as the control that suits its type and shape (a plain or list field is a `field`; a group is one `table`;
 * a ref is a `field` bound `{ref}` and read only for now, and the fields of its target come as read-only paths), the containers and the
 * other kinds after.  Returns { fields: [item], groups: [item], refs: [item] } of `{ kind, bind, props?, label, name }`.
 */
export function paletteFor(file, catalog) {
  const out = { fields: [], groups: [], refs: [] };
  if (!file) return out;
  const seenGroups = new Set();
  const groups = new Set((file.groups || []).map((g) => g.name));
  for (const f of file.fields || []) {
    if (f.type === 'binary') continue;
    if (f.group && groups.has(f.group)) {
      if (!seenGroups.has(f.group)) {
        seenGroups.add(f.group);
        out.groups.push({ kind: 'table', bind: { group: f.group }, label: f.group, name: f.group });
      }
      continue;
    }
    if (f.type === 'ref') {
      out.refs.push({ kind: 'field', bind: { ref: f.name }, props: { readonly: true }, label: f.name, name: f.name });
      const target = ((catalog && catalog.files) || []).find((x) => x.name === (f.ref && f.ref.file));
      for (const tf of (target && target.fields) || []) {
        if (tf.type === 'ref' || tf.type === 'binary' || tf.group) continue;
        out.refs.push({ kind: 'field', bind: { ref: `${f.name}.${tf.name}` }, props: { readonly: true }, label: `${f.name}.${tf.name}`, name: `${f.name}.${tf.name}` });
      }
      continue;
    }
    out.fields.push({ kind: 'field', bind: { field: f.name }, label: f.name, name: f.name, multi: f.shape === 'multi' });
  }
  return out;
}

/** The binds a list of controls uses, as lower-case words (`status`, `customer.name`, `group:lines`): what the palette marks as placed. */
export function usedBinds(controls) {
  const out = new Set();
  walk(controls, (c) => {
    const b = c.bind;
    if (!b) return;
    if (b.field) out.add(String(b.field).toLowerCase());
    if (b.ref) out.add(String(b.ref).toLowerCase());
    if (b.group) out.add(`group:${String(b.group).toLowerCase()}`);
  });
  return out;
}

/** Whether a palette item is in the form already (a field is shown once). */
export function isPlaced(item, used) {
  const b = item.bind || {};
  if (b.field) return used.has(String(b.field).toLowerCase());
  if (b.ref) return used.has(String(b.ref).toLowerCase());
  if (b.group) return used.has(`group:${String(b.group).toLowerCase()}`);
  return false;
}

/** A form of controls for a file, one control per field (a group once, as a table), for "New form". */
export function formFromFile(file, catalog, title) {
  const p = paletteFor(file, catalog);
  const taken = new Set();
  const controls = [...p.fields, ...p.groups].map((item) => newControl(item, taken, []));
  const form = { webmv: 1, file: file.name, controls };
  if (title) form.title = title;
  return form;
}

/**
 * The controls of a form written with `sections` (the old way): a titled section becomes a `section` control, an untitled one puts its
 * fields at the top; a field is a `field` bound by name (or by `ref` when it is a path through a ref), the members of a group are one `table`.
 * `file` is the catalog's entry of the form's file.  A member that is not a field bind (label, help, widget, readonly, hidden) is kept.
 */
export function controlsFromSections(form, file) {
  const taken = new Set();
  const groupOf = new Map();
  for (const f of (file && file.fields) || []) if (f.group) groupOf.set(String(f.name).toLowerCase(), f.group);
  const seenGroups = new Set();
  const make = (spec) => {
    const o = typeof spec === 'string' ? { path: spec } : spec;
    const path = o.path || o.field || o.ref || o.name || '';
    const viaRef = Boolean(o.ref) || (typeof spec === 'string' && path.includes('.'));
    const group = viaRef ? null : groupOf.get(String(path).toLowerCase());
    if (group) {
      if (seenGroups.has(group)) return null;
      seenGroups.add(group);
      return newControl({ kind: 'table', bind: { group } }, taken, []);
    }
    const c = newControl({ kind: 'field', bind: viaRef ? { ref: path } : { field: path } }, taken, []);
    if (o.label) c.label = o.label;
    if (o.help) c.help = o.help;
    const props = {};
    for (const k of ['widget', 'readonly', 'hidden']) if (o[k] !== undefined) props[k] = o[k];
    if (Object.keys(props).length) c.props = props;
    return c;
  };
  const out = [];
  for (const s of form.sections || []) {
    const kids = (s.fields || []).map(make).filter(Boolean);
    if (s.title) {
      const sec = newControl({ kind: 'section' }, taken, []);
      sec.label = s.title;
      sec.controls = kids;
      out.push(sec);
    } else out.push(...kids);
  }
  return out;
}

// ---- history ---------------------------------------------------------------------------------------------------------

/**
 * The undo / redo history: each step is the whole form as text, with the words of what changed.  `push` after a change drops what could
 * be redone; at most HISTORY_LIMIT steps are kept (the oldest go first).
 */
export class History {
  constructor(initial, limit = HISTORY_LIMIT) {
    this.limit = limit;
    this.steps = [{ state: initial, label: '' }];
    this.at = 0;
  }

  get current() { return this.steps[this.at].state; }
  get canUndo() { return this.at > 0; }
  get canRedo() { return this.at < this.steps.length - 1; }

  /** Records `state` (when it differs from the current one) as the result of the change named `label`. */
  push(state, label) {
    if (state === this.current) return false;
    this.steps.length = this.at + 1;
    this.steps.push({ state, label });
    // the first step is where the form was when it opened; `limit` changes are kept after it
    if (this.steps.length > this.limit + 1) this.steps.splice(0, this.steps.length - this.limit - 1);
    this.at = this.steps.length - 1;
    return true;
  }

  /** What undo would undo, in words (empty when nothing). */
  get undoLabel() { return this.canUndo ? this.steps[this.at].label : ''; }
  get redoLabel() { return this.canRedo ? this.steps[this.at + 1].label : ''; }

  undo() { if (this.canUndo) this.at -= 1; return this.current; }
  redo() { if (this.canRedo) this.at += 1; return this.current; }

  /** The words of the changes, oldest first, and which one the form is at. */
  list() { return { labels: this.steps.slice(1).map((s) => s.label), at: this.at }; }
}

// ---- the keyboard ------------------------------------------------------------------------------------------------------

/**
 * What a key does in the designer: { act, ... } or null.  Alt + arrows move the selected control (up, down, in, out); Enter opens its
 * properties; Delete removes it; Ctrl+Z undoes, Ctrl+Y (and Ctrl+Shift+Z) redoes, Ctrl+D duplicates; plain arrows walk the outline, Shift
 * + Up / Down extend the selection over a run of siblings.  `editing` is true while a text box has the focus: only Ctrl+Z / Ctrl+Y stay out of it.
 */
export function keyAction(e, editing = false) {
  const key = e.key;
  const mod = e.ctrlKey || e.metaKey;
  if (mod && !e.altKey) {
    const k = String(key).toLowerCase();
    if (editing) return null;
    if (k === 'z') return e.shiftKey ? { act: 'redo' } : { act: 'undo' };
    if (k === 'y') return { act: 'redo' };
    if (k === 'd') return { act: 'duplicate' };
    return null;
  }
  if (editing) return null;
  if (e.altKey && !mod) {
    const dir = { ArrowUp: 'up', ArrowDown: 'down', ArrowRight: 'in', ArrowLeft: 'out' }[key];
    return dir ? { act: 'move', dir } : null;
  }
  if (e.shiftKey && (key === 'ArrowUp' || key === 'ArrowDown')) return { act: 'extend', dir: key === 'ArrowUp' ? -1 : 1 };
  switch (key) {
    case 'ArrowUp': return { act: 'walk', dir: 'previous' };
    case 'ArrowDown': return { act: 'walk', dir: 'next' };
    case 'ArrowLeft': return { act: 'walk', dir: 'parent' };
    case 'ArrowRight': return { act: 'walk', dir: 'child' };
    case 'Home': return { act: 'walk', dir: 'first' };
    case 'End': return { act: 'walk', dir: 'last' };
    case 'Enter': return { act: 'properties' };
    case 'Delete': return { act: 'remove' };
    case 'Backspace': return { act: 'remove' };
    default: return null;
  }
}

/** Where a walk key goes from the control `id`: the id to select, or null. */
export function walkTo(controls, id, dir) {
  const rows = outline(controls);
  if (!rows.length) return null;
  const at = rows.findIndex((r) => r.control.id === id);
  if (at < 0) return rows[0].control.id;
  const row = rows[at];
  switch (dir) {
    case 'next': return rows[Math.min(rows.length - 1, at + 1)].control.id;
    case 'previous': return rows[Math.max(0, at - 1)].control.id;
    case 'first': return rows[0].control.id;
    case 'last': return rows[rows.length - 1].control.id;
    case 'parent': return row.parentId || row.control.id;
    case 'child': return Array.isArray(row.control.controls) && row.control.controls.length ? row.control.controls[0].id : row.control.id;
    default: return null;
  }
}

/** The run of siblings from `anchor` to `id` (both in one container), as ids in order; just [id] when they are not siblings. */
export function runBetween(controls, anchor, id) {
  const a = locate(controls, anchor);
  const b = locate(controls, id);
  if (!a || !b || a.list !== b.list) return [id];
  const [from, to] = a.index <= b.index ? [a.index, b.index] : [b.index, a.index];
  return a.list.slice(from, to + 1).map((c) => c.id);
}

// ---- where a drop lands --------------------------------------------------------------------------------------------------

/**
 * Where a control dropped at the point (x, y) lands.  `items` are the controls as drawn, depth first: { id, kind, parentId, rect: { x, y, w, h } }.
 * `kind` is what is dragged (a palette item's kind, or the moved control's), `dragging` the id of a control being moved (it cannot land in itself).
 * Over a container's middle it goes inside (before the first child lower than the point); over the top or bottom quarter of a control, or the
 * top or bottom half of a plain one, before or after it; below everything it goes last.  A place the kinds do not allow is passed over for the
 * container above.  Returns { parentId, index, target, where } ('before', 'after', 'inside', 'end') or null.
 */
export function dropAt(controls, items, x, y, kind, dragging = null) {
  const hit = items.filter((it) => it.id !== dragging && !(dragging && ancestorIs(items, it, dragging)) && x >= it.rect.x && x <= it.rect.x + it.rect.w && y >= it.rect.y && y <= it.rect.y + it.rect.h);
  // the deepest control under the point: the last of those that nest, in depth-first order
  const over = hit.length ? hit[hit.length - 1] : null;
  const end = () => (canContain(null, kind) ? { parentId: null, index: (controls || []).length, target: null, where: 'end' } : null);
  if (!over) return end();
  const container = CONTAINER_KINDS.includes(over.kind);
  const rel = (y - over.rect.y) / Math.max(1, over.rect.h);
  const sibling = (where) => {
    const place = locate(controls, over.id);
    if (!place) return null;
    const parentId = place.parent ? place.parent.id : null;
    const parentKind = place.parent ? place.parent.kind : null;
    if (!canContain(parentKind, kind)) return null;
    return { parentId, index: where === 'before' ? place.index : place.index + 1, target: over.id, where };
  };
  const into = () => {
    if (!canContain(over.kind, kind)) return null;
    const kids = items.filter((it) => it.parentId === over.id && it.id !== dragging);
    const place = locate(controls, over.id);
    const own = place && Array.isArray(place.node.controls) ? place.node.controls : [];
    let index = own.length;
    for (const k of kids) {
      if (y < k.rect.y + k.rect.h / 2) {
        const at = own.findIndex((c) => c.id === k.id);
        if (at >= 0) { index = at; break; }
      }
    }
    if (dragging) {
      // the index counts the container as it is once the dragged control is out of it
      const drag = own.findIndex((c) => c.id === dragging);
      if (drag >= 0 && drag < index) index -= 1;
    }
    return { parentId: over.id, index, target: over.id, where: 'inside' };
  };
  const tryOrder = container ? (rel < 0.25 ? ['before', 'into'] : rel > 0.75 ? ['after', 'into'] : ['into', rel < 0.5 ? 'before' : 'after']) : (rel < 0.5 ? ['before', 'after'] : ['after', 'before']);
  for (const w of tryOrder) {
    const r = w === 'into' ? into() : sibling(w);
    if (r) return adjust(controls, r, dragging);
  }
  // the container above may take it
  const parent = items.find((it) => it.id === over.parentId);
  if (parent) return dropAt(controls, items.filter((it) => it.id !== over.id), x, y, kind, dragging);
  return end();
}

function ancestorIs(items, item, id) {
  let p = item.parentId;
  while (p) {
    if (p === id) return true;
    p = (items.find((x) => x.id === p) || {}).parentId;
  }
  return false;
}

/** A drop 'before' or 'after' a sibling is counted with the dragged control still in its list: take it out of the count. */
function adjust(controls, r, dragging) {
  if (!dragging || r.where === 'inside' || r.where === 'end') return r;
  const d = locate(controls, dragging);
  const same = d && (d.parent ? d.parent.id : null) === r.parentId;
  return same && d.index < r.index ? { ...r, index: r.index - 1 } : r;
}

// ---- the diff ------------------------------------------------------------------------------------------------------------

/** The lines of a JSON text as a person reads it: two spaces, one member to a line. */
export function prettyLines(text) {
  try { return JSON.stringify(JSON.parse(text), null, 2).split('\n'); } catch (e) { return String(text || '').split('\n'); }
}

/** A line diff of two lists of lines: [{ op: 'same' | 'add' | 'del', text }], by the longest common subsequence. */
export function lineDiff(a, b) {
  const n = a.length;
  const m = b.length;
  // a table of n * m is fine for a form; a huge pair is shown as all removed then all added
  if (n * m > 4_000_000) return [...a.map((text) => ({ op: 'del', text })), ...b.map((text) => ({ op: 'add', text }))];
  const lcs = Array.from({ length: n + 1 }, () => new Uint16Array(m + 1));
  for (let i = n - 1; i >= 0; i -= 1) for (let j = m - 1; j >= 0; j -= 1) lcs[i][j] = a[i] === b[j] ? lcs[i + 1][j + 1] + 1 : Math.max(lcs[i + 1][j], lcs[i][j + 1]);
  const out = [];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (a[i] === b[j]) { out.push({ op: 'same', text: a[i] }); i += 1; j += 1; } else if (lcs[i + 1][j] >= lcs[i][j + 1]) { out.push({ op: 'del', text: a[i] }); i += 1; } else { out.push({ op: 'add', text: b[j] }); j += 1; }
  }
  for (; i < n; i += 1) out.push({ op: 'del', text: a[i] });
  for (; j < m; j += 1) out.push({ op: 'add', text: b[j] });
  return out;
}

/** The changed lines with `context` lines around them; a gap is { op: 'gap', skipped }. */
export function hunks(ops, context = 2) {
  const keep = new Array(ops.length).fill(false);
  ops.forEach((o, i) => {
    if (o.op === 'same') return;
    for (let k = Math.max(0, i - context); k <= Math.min(ops.length - 1, i + context); k += 1) keep[k] = true;
  });
  const out = [];
  let skipped = 0;
  ops.forEach((o, i) => {
    if (keep[i]) {
      if (skipped) out.push({ op: 'gap', skipped });
      skipped = 0;
      out.push(o);
    } else skipped += 1;
  });
  if (skipped && out.length) out.push({ op: 'gap', skipped });
  return out;
}

/** What the server's diff of one file says, as counts. */
export function diffCounts(entry) {
  const e = entry || {};
  return { added: (e.added || []).length, removed: (e.removed || []).length, changed: (e.changed || []).length };
}

/** True when the diff of a file says nothing changed. */
export function isUnchanged(entry) {
  const c = diffCounts(entry);
  return c.added + c.removed + c.changed === 0;
}

// ---- diagnostics at their controls ------------------------------------------------------------------------------------------

/**
 * The diagnostics of a check or a refused deploy, placed: { byControl: Map(id -> [diagnostic]), others: [diagnostic] }.  A diagnostic names
 * its `control`; one inside a fragment placed again has the prefixed id (`ship__street`) and is placed at the placement (`ship`).  Those that
 * name no control the form shows go to `others`.
 */
export function placeDiagnostics(diags, controls) {
  const ids = allIds(controls);
  const byControl = new Map();
  const others = [];
  for (const d of diags || []) {
    let id = d.control || null;
    if (id && !ids.has(id) && id.includes('__')) {
      const placement = id.split('__')[0];
      id = ids.has(placement) ? placement : null;
    }
    if (id && ids.has(id)) {
      if (!byControl.has(id)) byControl.set(id, []);
      byControl.get(id).push(d);
    } else others.push(d);
  }
  return { byControl, others };
}

// ---- the working copy and the bundle ----------------------------------------------------------------------------------------

/**
 * The bundle a Save (and a check) sends: every program and project file of the live version, with the working copy's files over them.
 * `live` is the answer of `GET /dbs/{db}/deployments/{v}?source=true` (or null when nothing is deployed), `work` a Map of path to text.
 */
export function bundleOf(live, work) {
  const programs = {};
  const files = {};
  for (const p of (live && live.programs) || []) if (typeof p.source === 'string') programs[p.name] = p.source;
  for (const f of (live && live.files) || []) if (typeof f.text === 'string') files[f.path] = f.text;
  // a file the working copy says the same as the live one is sent as it is live (its digest does not change)
  for (const [path, text] of work) files[path] = sameFile(files[path], text) ? files[path] : text;
  return { programs, files };
}

/** A JSON text with every object's members in key order, on one line: two texts that say the same thing have the same canonical form. */
export function canonicalText(text) {
  const sort = (x) => {
    if (Array.isArray(x)) return x.map(sort);
    if (x && typeof x === 'object') return Object.fromEntries(Object.keys(x).sort().map((k) => [k, sort(x[k])]));
    return x;
  };
  try { return JSON.stringify(sort(JSON.parse(text))); } catch (e) { return String(text); }
}

/** True when two texts are the same file: the same text, or the same JSON written another way. */
export function sameFile(a, b) {
  return a === b || (a !== undefined && b !== undefined && canonicalText(a) === canonicalText(b));
}

/** The paths whose file differs from the live version's (a new file counts; a form written another way but saying the same does not). */
export function changedPaths(live, work) {
  const was = new Map(((live && live.files) || []).map((f) => [f.path, f.text]));
  return [...work.keys()].filter((p) => !sameFile(was.get(p), work.get(p)));
}

/** The text of a form or fragment file as the designer writes it: two spaces, one member to a line, a final newline. */
export function formText(form) {
  return `${JSON.stringify(form, null, 2)}\n`;
}

/** The address that opens the form `name` in the designer (with `file`: a new form over that file). */
export const designerAddress = (db, name, file) => `#/db/${encodeURIComponent(db)}/project?node=form/${encodeURIComponent(name)}${file ? `&file=${encodeURIComponent(file)}` : ''}`;

export const formPath = (name) => `forms/${name}.form.json`;
export const fragmentPath = (name) => `fragments/${name}.fragment.json`;

/** Whether a text is a good name of a form or a fragment (it is a file name). */
export function goodName(name) {
  return /^[a-z][a-z0-9_]{0,63}$/.test(String(name || ''));
}

// ---- a fragment from a selection ---------------------------------------------------------------------------------------------

/**
 * "Make a fragment": the controls `ids` (a run of siblings, or one control with what is inside it) become the fragment `name`, and a
 * placement `{ id, kind: 'fragment', use: name }` takes their place.  Returns { controls, fragment, placementId } or { problem: catalog key }.
 */
export function makeFragment(controls, ids, name, title) {
  if (!goodName(name)) return { problem: 'fd.frag.bad_name' };
  if (!ids.length) return { problem: 'fd.frag.none' };
  const places = ids.map((id) => locate(controls, id));
  if (places.some((p) => !p) || places.some((p) => p.list !== places[0].list)) return { problem: 'fd.frag.run' };
  const picked = [...places].sort((a, b) => a.index - b.index);
  for (let i = 1; i < picked.length; i += 1) if (picked[i].index !== picked[i - 1].index + 1) return { problem: 'fd.frag.run' };
  let hasFragment = false;
  walk(picked.map((p) => p.node), (c) => { if (c.kind === 'fragment') hasFragment = true; });
  if (hasFragment) return { problem: 'fd.frag.nested' };
  const next = clone(controls);
  const first = locate(next, picked[0].node.id);
  const moved = first.list.splice(first.index, picked.length);
  const taken = allIds(next);
  const placementId = uniqueId(name, taken);
  first.list.splice(first.index, 0, { id: placementId, kind: 'fragment', use: name });
  const fragment = { webmv: 1, controls: moved };
  if (title) fragment.title = title;
  return { controls: next, fragment, placementId };
}

/** The ids a fragment file holds (depth first), for the canvas to say what a placement brings. */
export function fragmentIds(fragment) {
  const out = [];
  walk((fragment && fragment.controls) || [], (c) => out.push(c.id));
  return out;
}

// ---- the preview ---------------------------------------------------------------------------------------------------------------

/** The classes of the preview's frame for a width and a colour scheme. */
export function previewClasses(width, scheme) {
  const w = WIDTHS.includes(width) ? width : 'desktop';
  const s = SCHEMES.includes(scheme) ? scheme : 'light';
  return ['fd-preview', `fd-pv-${w}`, `fd-scheme-${s}`].join(' ');
}

/**
 * Sample values for the preview of the resolved form `form`: a record's values (`record.fields` by field name or key), a made-up value for
 * a field the record does not have, and `***` for every masked or sensitive field - never a real value of a field that is masked.
 */
export function sampleValues(form, record, sensitive) {
  const v = {};
  const rec = (record && record.fields) || {};
  const masked = new Set(((record && record.masked) || []).map((x) => String(x).toLowerCase()));
  for (const f of form.fields || []) {
    // `sensitive(f)`: the catalog says the field is sensitive or encrypted (or its file is): never shown, whatever the record answered
    const hide = f.masked || masked.has(String(f.name).toLowerCase()) || Boolean(sensitive && sensitive(f));
    const got = rec[f.name] !== undefined ? rec[f.name] : rec[f.key];
    if (f.shape === 'multi') {
      const list = Array.isArray(got) ? got : [];
      v[f.key] = hide ? list.map(() => '***') : (list.length ? list.map(String) : [sampleOf(f), sampleOf(f)]);
    } else if (f.shape === 'multi2') {
      v[f.key] = [];
    } else {
      const one = Array.isArray(got) ? got[0] : got;
      v[f.key] = hide ? '***' : (one === undefined || one === null || one === '' ? sampleOf(f) : String(one));
    }
  }
  return v;
}

/**
 * Whether the catalog marks a field of a resolved form as sensitive or encrypted (its file counts too): `file` is the form's file as the
 * catalog has it, `catalog` all of them; a field reached through refs is looked up in the file the last ref leads to.
 */
export function isSensitive(f, file, catalog) {
  const files = (catalog && catalog.files) || [];
  let at = file;
  for (const hop of f.path || []) {
    const ref = ((at && at.fields) || []).find((x) => String(x.name).toLowerCase() === String(hop).toLowerCase());
    at = files.find((x) => ref && ref.ref && x.name === ref.ref.file) || null;
    if (!at) return true;
  }
  if (!at) return true;
  if (at.sensitive) return true;
  const fd = (at.fields || []).find((x) => String(x.name).toLowerCase() === String(f.name).toLowerCase());
  return !fd || Boolean(fd.sensitive || fd.encrypted);
}

/** A made-up value for a field of that type (clearly a sample). */
export function sampleOf(f) {
  switch (String(f.type || 'text').toLowerCase().split('(')[0]) {
    case 'integer': return '12';
    case 'number': return '12.50';
    case 'boolean': return '1';
    case 'date': return '2026-01-15';
    case 'time': return '09:30:00';
    case 'datetime': return '2026-01-15T09:30:00Z';
    case 'ref': return 'C1';
    default: return Array.isArray(f.allowed) && f.allowed.length ? f.allowed[0] : t('fd.sample.text');
  }
}
