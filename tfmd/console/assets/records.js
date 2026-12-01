// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The developer's record browser and record editor.  A record is shown and written BY FIELD NAME
// (`fields: { NAME: value }`: a text, a list of texts, a group as a list of row objects), with the
// fields the person may not read in clear listed in `masked` and a stored value that does not fit its
// type listed in `invalid` (shown as `null`, with its original text).  A change to an existing record is
// a PATCH of only the fields that changed, with `If-Match`; a new one is a POST (the next id) or a PUT
// with `If-None-Match: *`.  A file with no described fields has no names: it is shown and written in
// its positional form (`?view=raw`, a developer's), and the editor says so.  Every text is a catalog
// message (`pg.*`).

import { atLeast, call, listAll, loadRoles, session } from './api.js';
import { announce, button, enc, errorBox, field, h, input, mount, problemText, rich } from './dom.js';
import { t } from './i18n.js';

const clone = (x) => JSON.parse(JSON.stringify(x));

/** True for a group's row: an object (not a list). */
const isRow = (x) => x !== null && typeof x === 'object' && !Array.isArray(x);

/** A value of a record as one line of text (a list joins, a row shows its members). */
export function cellText(v) {
  if (v === null || v === undefined) return '';
  if (Array.isArray(v)) return v.map(cellText).filter((s) => s !== '').join(t('sep.comma'));
  if (typeof v === 'object') return Object.values(v).map(cellText).filter((s) => s !== '').join(' / ');
  return String(v);
}

/** The first text of a record's fields (named, or positional in the raw view), shortened. */
export function preview(fields) {
  const first = Array.isArray(fields) ? (fields[0] && fields[0][0] && fields[0][0][0]) : Object.values(fields || {})[0];
  const text = cellText(first);
  return text.length > 60 ? text.slice(0, 57) + '...' : text;
}

const undescribed = (r) => !r.ok && r.data && r.data.code === 'file.undescribed';

// ---- the list ------------------------------------------------------------------------------------

export async function recordsPage(main, db, file, params) {
  if (!session.roles[db]) await loadRoles();
  const prefix = params.get('prefix') || '';
  const cursor = params.get('cursor') || '';
  const q = new URLSearchParams({ page_size: '25' });
  if (prefix) q.set('prefix', prefix);
  if (cursor) q.set('cursor', cursor);
  const url = `/dbs/${enc(db)}/files/${enc(file)}/records`;
  const [files, first] = await Promise.all([listAll(`/dbs/${enc(db)}/files`), call('GET', `${url}?${q}`)]);
  let r = first;
  let raw = false;
  if (undescribed(r)) {
    // no field of this file is described yet: the positional form is all there is
    raw = true;
    q.set('view', 'raw');
    r = await call('GET', `${url}?${q}`);
  }
  if (!r.ok) return mount(main, errorBox(problemText(r)));
  const info = files.ok ? files.data.items.find((f) => f.name === file) : null;
  const canCreate = info ? info.rights.includes('create') && (!raw || atLeast(db, 'developer')) : false;
  const here = `#/db/${enc(db)}/f/${enc(file)}`;
  const search = input({ value: prefix, placeholder: t('pg.rec.search_ph') });
  const goto = input({ placeholder: t('pg.rec.goto_ph') });
  const next = r.data.next;
  const nextQ = new URLSearchParams();
  if (prefix) nextQ.set('prefix', prefix);
  if (next) nextQ.set('cursor', next);
  const maskedText = (rec) => (rec.masked || []).map((m) => (typeof m === 'number' ? `F${m}` : m)).join(t('sep.comma'));
  mount(main,
    h('nav', { 'aria-label': t('crumbs.label'), class: 'crumbs' }, h('a', { href: '#/' }, t('nav.databases')), ' / ', h('a', { href: `#/db/${enc(db)}` }, db), ' / ', file),
    h('h1', {}, file),
    raw ? h('p', { class: 'tag', id: 'raw-note' }, t('pg.edit.raw_note')) : null,
    h('div', { class: 'toolbar' },
      h('form', { role: 'search', onsubmit: (e) => { e.preventDefault(); location.hash = search.value ? `${here}?prefix=${enc(search.value)}` : here; } },
        field('search-prefix', t('pg.rec.search'), search), h('button', { type: 'submit' }, t('action.formlist.search.label'))),
      h('form', { onsubmit: (e) => { e.preventDefault(); if (goto.value) location.hash = `${here}/r/${enc(goto.value)}`; } },
        field('goto-id', t('pg.rec.goto'), goto), h('button', { type: 'submit' }, t('pg.rec.open'))),
      canCreate ? h('a', { href: `${here}/new`, class: 'button primary', id: 'new-record' }, t('action.formlist.new.label')) : null),
    r.data.items.length === 0 ? h('p', {}, prefix ? t('pg.rec.none_prefix') : t('pg.rec.none')) : h('div', { class: 'scroll' }, h('table', {},
      h('thead', {}, h('tr', {}, h('th', {}, t('pg.rec.col.id')), h('th', {}, t('pg.rec.col.field1')), h('th', {}, t('pg.rec.col.masked')))),
      h('tbody', {}, r.data.items.map((rec) => h('tr', {},
        h('td', {}, h('a', { href: `${here}/r/${enc(rec.id)}` }, rec.id)), h('td', {}, preview(rec.fields)), h('td', {}, maskedText(rec))))))),
    h('p', { class: 'pager' },
      next ? h('a', { href: `${here}?${nextQ}`, id: 'next-page', class: 'button' }, t('action.formlist.next.label')) : null));
  main.focus();
}

// ---- the record editor ---------------------------------------------------------------------------

/** True when `f` is the raw (positional) shape: non-empty arrays of non-empty arrays of non-empty arrays of strings. */
export function validFields(f) {
  return Array.isArray(f) && f.length > 0 && f.every((fl) => Array.isArray(fl) && fl.length > 0 && fl.every((v) => Array.isArray(v) && v.length > 0 && v.every((s) => typeof s === 'string' && !/[\u001d\u001e\u001f]/.test(s))));
}

/** True when `f` is the named shape: an object of field names. */
export function validNamed(f) {
  return f !== null && typeof f === 'object' && !Array.isArray(f);
}

/** The names of the fields whose values differ between two records' fields. */
export function differing(a, b) {
  const keys = [...new Set([...Object.keys(a || {}), ...Object.keys(b || {})])];
  return keys.filter((k) => JSON.stringify((a || {})[k]) !== JSON.stringify((b || {})[k]));
}

/** The members of `fields` that changed from `before` (what a PATCH sends), without the fields that are masked. */
export function patchOf(before, now, masked) {
  const out = {};
  for (const k of differing(before, now)) if (!(masked || []).includes(k)) out[k] = now[k] === undefined ? '' : now[k];
  return out;
}

/** A blank record for a catalog file entry: '' for a single field, [] for a list field and for a group. */
export function blankFields(catalogFile) {
  const out = {};
  for (const f of (catalogFile && catalogFile.fields) || []) {
    if (f.computed || f.group || !(f.position > 0)) continue;
    out[f.name] = f.shape === 'single' ? '' : [];
  }
  for (const g of (catalogFile && catalogFile.groups) || []) out[g.name] = [];
  return out;
}

export async function recordPage(main, db, file, id) {
  if (!session.roles[db]) await loadRoles();
  const isNew = id === null;
  const base = `/dbs/${enc(db)}/files/${enc(file)}/records`;
  const here = `#/db/${enc(db)}/f/${enc(file)}`;
  const files = await listAll(`/dbs/${enc(db)}/files`);
  const info = files.ok ? files.data.items.find((f) => f.name === file) : null;
  const rights = info ? info.rights : [];
  let raw = false;
  let model = { id: id || '', fields: {} };
  let etag = null;
  let masked = [];
  let invalid = {};
  if (!isNew) {
    let r = await call('GET', `${base}/${enc(id)}`);
    if (undescribed(r)) { raw = true; r = await call('GET', `${base}/${enc(id)}?view=raw`); }
    if (!r.ok) return mount(main, errorBox(problemText(r)), h('p', {}, h('a', { href: here }, t('pg.edit.back_file'))));
    model = { id: r.data.id, fields: r.data.fields };
    masked = r.data.masked || [];
    invalid = r.data.invalid || {};
    etag = r.etag;
  } else {
    const probe = await call('GET', `${base}?page_size=1`);
    if (undescribed(probe)) { raw = true; model.fields = [[['']]]; } else {
      const cat = await call('GET', `/dbs/${enc(db)}/catalog`);
      const entry = cat.ok ? (cat.data.files || []).find((f) => f.name === file) : null;
      model.fields = blankFields(entry);
    }
  }
  let original = clone(model.fields);
  // the raw (positional) form is a developer's, and only for a file with no described fields
  const canWrite = (isNew ? rights.includes('create') : rights.includes('update')) && (!raw || atLeast(db, 'developer'));
  const canDelete = rights.includes('delete');
  let mode = 'form';
  const status = h('div', { id: 'status', role: 'status' });
  const conflict = h('div', { id: 'conflict' });
  const body = h('div', { id: 'editor-body' });
  const idInput = input({ value: model.id, 'aria-label': t('pg.edit.id_aria'), disabled: !isNew ? true : null, placeholder: t('pg.edit.id_ph') });
  const say = (text, bad) => { mount(status, bad ? errorBox(text) : h('p', { class: 'ok' }, text)); announce(text); };

  // ---- the named form: a text, a list of texts, a group's rows
  function textControl(name, value, lock) {
    const stored = value === null || value === undefined ? (typeof invalid[name] === 'string' ? invalid[name] : '') : String(value);
    return h('textarea', { rows: '1', 'aria-label': name, disabled: lock ? true : null, value: stored, oninput: (e) => { model.fields[name] = e.target.value; } });
  }

  function listControl(name, value, lock) {
    const list = value;
    const box = h('div', { class: 'val' });
    const draw = () => mount(box,
      list.map((s, i) => h('div', { class: 'sub' },
        h('textarea', { rows: '1', 'aria-label': t('pg.edit.list_aria', { field: name, n: i + 1 }), disabled: lock ? true : null, value: s === null || s === undefined ? '' : String(s), oninput: (e) => { list[i] = e.target.value; } }),
        lock ? null : button(t('pg.edit.sub_remove'), () => { list.splice(i, 1); draw(); }, { class: 'small', 'aria-label': t('pg.edit.list_remove_aria', { field: name, n: i + 1 }) }))),
      lock ? null : button(t('pg.edit.add_value'), () => { list.push(''); draw(); }, { class: 'small', 'aria-label': t('pg.edit.list_add_aria', { field: name }) }));
    draw();
    return box;
  }

  function rowsControl(name, rows, lock) {
    const keys = [...new Set(rows.flatMap((r) => Object.keys(r)))];
    const holder = h('div', { class: 'scroll group' });
    const draw = () => mount(holder,
      h('table', {}, h('thead', {}, h('tr', {}, keys.map((k) => h('th', {}, k)), lock ? null : h('th', {}, h('span', { class: 'sr' }, t('frm.group.remove'))))),
        h('tbody', {}, rows.map((row, i) => h('tr', {},
          keys.map((k) => {
            const v = row[k];
            const plain = v === null || v === undefined || typeof v === 'string';
            return h('td', {}, h('input', { type: 'text', value: plain ? (v ?? '') : cellText(v), disabled: lock || !plain ? true : null, 'aria-label': t('frm.group.line_aria', { field: k, n: i + 1 }), oninput: (e) => { row[k] = e.target.value; } }));
          }),
          lock ? null : h('td', {}, button(t('pg.edit.sub_remove'), () => { rows.splice(i, 1); draw(); }, { class: 'small', 'aria-label': t('frm.group.remove_aria', { n: i + 1, group: name }) })))))),
      lock ? null : button(t('frm.group.add'), () => { rows.push(Object.fromEntries(keys.map((k) => [k, '']))); draw(); }, { class: 'small group-add', 'aria-label': t('frm.group.add_aria', { group: name }) }));
    draw();
    return holder;
  }

  function renderNamed() {
    const names = Object.keys(model.fields);
    return h('div', {}, names.map((name) => {
      const value = model.fields[name];
      const isMasked = masked.includes(name);
      const lock = !canWrite || isMasked;
      const bad = invalid[name] !== undefined && invalid[name] !== null;
      let control;
      if (Array.isArray(value) && value.length > 0 && value.every(isRow)) control = rowsControl(name, value, lock);
      else if (Array.isArray(value)) control = listControl(name, value, lock);
      else control = textControl(name, value, lock);
      return h('fieldset', { class: 'fld', 'data-field': name },
        h('legend', {}, name, isMasked ? h('span', { class: 'tag warn' }, t('pg.edit.masked')) : null, bad ? h('span', { class: 'tag warn' }, t('pg.edit.invalid_text', { text: typeof invalid[name] === 'string' ? invalid[name] : JSON.stringify(invalid[name]) })) : null),
        control);
    }));
  }

  // ---- the raw (positional) form, for a file with no described fields
  function renderRaw() {
    const fieldsEl = model.fields.map((values, fi) => {
      const isMasked = masked.includes(fi + 1);
      return h('fieldset', { class: 'fld' },
        h('legend', {}, t('pg.edit.field', { n: fi + 1 }), isMasked ? h('span', { class: 'tag warn' }, t('pg.edit.masked')) : null),
        values.map((subs, vi) => h('div', { class: 'val' },
          h('span', { class: 'vlabel' }, t('pg.edit.value', { n: vi + 1 })),
          subs.map((s, si) => h('div', { class: 'sub' },
            h('textarea', { rows: '1', 'aria-label': t('pg.edit.sub_aria', { f: fi + 1, v: vi + 1, s: si + 1 }), disabled: isMasked || !canWrite ? true : null, oninput: (e) => { model.fields[fi][vi][si] = e.target.value; }, value: s }),
            canWrite && !isMasked ? button(t('pg.edit.sub_remove'), () => { subs.splice(si, 1); if (!subs.length) values.splice(vi, 1); if (!values.length) model.fields.splice(fi, 1); if (!model.fields.length) model.fields.push([['']]); renderBody(); }, { 'aria-label': t('pg.edit.sub_remove_aria', { s: si + 1, v: vi + 1, f: fi + 1 }), class: 'small' }) : null)),
          canWrite && !isMasked ? button(t('pg.edit.add_sub'), () => { subs.push(''); renderBody(); }, { class: 'small' }) : null)),
        canWrite && !isMasked ? button(t('pg.edit.add_value'), () => { values.push(['']); renderBody(); }, { class: 'small' }) : null);
    });
    return h('div', {}, fieldsEl, canWrite ? button(t('pg.edit.add_field'), () => { model.fields.push([['']]); renderBody(); }, { id: 'add-field' }) : null);
  }

  const valid = (f) => (raw ? validFields(f) : validNamed(f));

  function renderJson() {
    const ta = h('textarea', { id: 'json-text', rows: '12', class: 'mono', 'aria-label': t('pg.edit.json_aria'), spellcheck: 'false' });
    ta.value = JSON.stringify(model.fields, null, 1);
    return h('div', {}, ta, h('p', {}, button(t('pg.edit.json_apply'), () => {
      let parsed;
      try { parsed = JSON.parse(ta.value); } catch (e) { return say(t('pg.edit.json_bad', { why: e.message }), true); }
      if (!valid(parsed)) return say(raw ? t('pg.edit.json_shape') : t('pg.edit.json_shape_named'), true);
      model.fields = parsed;
      say(t('pg.edit.json_applied'));
      renderBody();
    }, { id: 'apply-json' })));
  }

  function renderBody() {
    mount(body,
      h('div', { class: 'tabs', role: 'group', 'aria-label': t('pg.edit.view') },
        button(t('pg.edit.mode_form'), () => { mode = 'form'; renderBody(); }, { 'aria-pressed': String(mode === 'form'), id: 'mode-form' }),
        button('JSON', () => { mode = 'json'; renderBody(); }, { 'aria-pressed': String(mode === 'json'), id: 'mode-json' })),
      mode === 'form' ? (raw ? renderRaw() : renderNamed()) : renderJson());
  }

  /** Takes what a record answer holds as the person's state: its fields, its mask, its stored-but-invalid texts and its ETag. */
  function take(answer, tag) {
    model = { id: answer.id, fields: answer.fields };
    masked = answer.masked || [];
    invalid = answer.invalid || {};
    original = clone(model.fields);
    etag = tag;
  }

  async function save(overrideEtag) {
    if (mode === 'json') {
      const ta = document.getElementById('json-text');
      if (ta) {
        try { const p = JSON.parse(ta.value); if (!valid(p)) throw new Error('not the shape'); model.fields = p; } catch (e) { return say(t('pg.edit.json_invalid'), true); }
      }
    }
    mount(conflict);
    const view = raw ? '?view=raw' : '';
    let r;
    if (isNew && !idInput.value) {
      r = await call('POST', `${base}${view}`, { fields: model.fields });
    } else if (isNew) {
      r = await call('PUT', `${base}/${enc(idInput.value)}${view}`, { fields: model.fields }, { 'If-None-Match': '*' });
    } else if (raw) {
      r = await call('PUT', `${base}/${enc(model.id)}${view}`, { fields: model.fields }, { 'If-Match': overrideEtag || etag });
    } else {
      // only the fields that changed are sent; the rest of the record (masked fields, stored texts that do not fit) is left as it is
      const patch = patchOf(original, model.fields, masked);
      if (!Object.keys(patch).length) return say(t('frm.nothing_changed'));
      r = await call('PATCH', `${base}/${enc(model.id)}`, { fields: patch }, { 'If-Match': overrideEtag || etag });
    }
    if (r.ok) {
      take(r.data, r.etag);
      say(r.status === 201 ? t('pg.edit.saved_created') : t('frm.saved'));
      if (isNew) location.hash = `${here}/r/${enc(r.data.id)}`;
      else renderBody();
      return;
    }
    if (r.status === 412 && r.data.current) return showConflict(r.data.current, r.data.etag);
    say(problemText(r), true);
  }

  function showConflict(theirs, theirEtag) {
    const list = raw
      ? Array.from({ length: Math.max(theirs.fields.length, model.fields.length) }, (_, i) => i).filter((i) => JSON.stringify(theirs.fields[i]) !== JSON.stringify(model.fields[i])).map((i) => i + 1)
      : differing(theirs.fields, model.fields);
    say(t('pg.edit.changed_elsewhere'), true);
    mount(conflict, h('section', { class: 'card conflict', 'aria-labelledby': 'conflict-title' },
      h('h2', { id: 'conflict-title' }, t('pg.edit.conflict')),
      h('p', {}, list.length ? t('pg.edit.differ', { list: list.join(t('sep.comma')) }) : t('pg.edit.same_now')),
      h('p', {}, t('pg.edit.theirs')),
      h('pre', { id: 'their-version' }, JSON.stringify(theirs.fields, null, 1)),
      h('div', { class: 'toolbar' },
        button(t('pg.edit.use_theirs'), () => { take(theirs, theirEtag); mount(conflict); say(t('pg.edit.loaded_theirs')); renderBody(); }, { id: 'take-theirs' }),
        button(t('pg.edit.keep_mine'), () => {
          // my changes go over their version: what changed is worked out against theirs now
          original = clone(theirs.fields);
          masked = theirs.masked || masked;
          return save(theirEtag);
        }, { id: 'keep-mine', class: 'primary' }),
        button(t('confirm.cancel'), () => mount(conflict), { id: 'cancel-conflict' }))));
    document.getElementById('conflict-title')?.focus();
  }

  function askDelete() {
    mount(conflict, h('section', { class: 'card conflict' }, h('p', {}, t('pg.edit.delete_ask', { id: model.id })),
      h('div', { class: 'toolbar' },
        button(t('pg.edit.delete_yes'), async () => {
          const r = await call('DELETE', `${base}/${enc(model.id)}`, undefined, { 'If-Match': etag });
          if (r.ok) { location.hash = here; return; }
          if (r.status === 412 && r.data.current) return showConflict(r.data.current, r.data.etag);
          mount(conflict); say(problemText(r), true);
        }, { id: 'confirm-delete', class: 'danger' }),
        button(t('confirm.cancel'), () => mount(conflict)))));
  }

  mount(main,
    h('nav', { 'aria-label': t('crumbs.label'), class: 'crumbs' }, h('a', { href: '#/' }, t('nav.databases')), ' / ', h('a', { href: `#/db/${enc(db)}` }, db), ' / ', h('a', { href: here }, file), ' / ', isNew ? t('pg.edit.crumb_new') : model.id),
    h('h1', {}, isNew ? t('action.formlist.new.label') : t('pg.edit.title', { id: model.id })),
    isNew ? field('record-id', t('pg.rec.col.id'), idInput) : null,
    !isNew && etag ? h('p', {}, rich('pg.edit.version', { etag: h('code', { id: 'etag' }, etag) })) : null,
    raw ? h('p', { class: 'tag', id: 'raw-note' }, t('pg.edit.raw_note')) : null,
    canWrite ? null : h('p', { class: 'tag' }, t('pg.edit.read_only')),
    body, status, conflict,
    h('div', { class: 'toolbar' },
      canWrite ? button(t('action.formedit.save.label'), () => save(), { id: 'save', class: 'primary' }) : null,
      !isNew && canDelete ? button(t('action.formedit.delete.label'), askDelete, { id: 'delete', class: 'danger' }) : null,
      h('a', { href: here, class: 'button' }, t('pg.edit.back_file'))));
  renderBody();
  main.focus();
}
