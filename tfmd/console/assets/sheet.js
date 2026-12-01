// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The sheet view of a file (a developer's page, on its own page: Univer needs the style shim, and the
// shim is loaded here and nowhere else).  Rows are records, columns are catalog fields, and the three
// views of multivalues are the design's (sheetlib.js).  An edit of one record is a record write with
// its ETag; a paste across many records is planned as a dry run first and run only on a yes.
// Under the strict CSP: cspstyle.js is imported FIRST (imports run in order).

import '/vendor/cspstyle.js';
import { createStudioUniver } from '/vendor/univer.js';
import { confirmBox, setFlags, useTable } from './actionui.js';
import { applySession, atLeast, call, loadRoles, session } from './api.js';
import { announce, button, enc, errorBox, h, mount, problemText, rich } from './dom.js';
import { t } from './i18n.js';
import { ensureLanguage } from './i18nui.js';
import { SHEET } from './tables.js';
import { bulkRows, changePatch, columnsFor, diffCells, gridRows, groupNames, idsOf, linesText, listPatch, rowsSummary, runSummary, single, sortChanges, stored, VIEWS, LIST_SEP, lineCount } from './sheetlib.js';

const main = document.getElementById('main');
const parts = location.hash.replace(/^#/, '').split('/').filter(Boolean).map(decodeURIComponent);
const db = parts[1];
const file = parts[3];
const PAGE = 500;

const M = { catalog: null, records: [], more: null, view: 'nested', group: null, cols: [], rows: [], grid: [], workbook: null, wbSeq: 0 };
let api = null;
let plan = null; // { items, revert }
let timer = null;
let busy = false;
let again = false;

const status = h('div', { id: 'sheet-status', role: 'status' });
const conflictEl = h('div', { id: 'sheet-conflict' });
const planEl = h('div', { id: 'bulk-panel' });
const detailEl = h('div', { id: 'detail' });
const host = h('div', { id: 'univer', class: 'univer-host' });
const say = (text, bad) => { mount(status, bad ? errorBox(text) : h('p', { class: 'ok' }, text)); announce(text); };

const recPath = (id) => `/dbs/${enc(db)}/files/${enc(file)}/records/${enc(id)}`;

// ---- the grid ---------------------------------------------------------------------------------------------

function workbookData() {
  const { cols, rows } = gridRows(M.catalog, M.records, M.view, M.group);
  M.cols = cols;
  M.rows = rows;
  M.grid = rows.map((r) => r.cells.map(String));
  const cell = (v, s) => ({ v: String(v), t: 1, s });
  const cellData = { 0: Object.fromEntries(cols.map((c, i) => [i, cell(c.name, 'hd')])) };
  rows.forEach((r, i) => { cellData[i + 1] = Object.fromEntries(r.cells.map((v, j) => [j, cell(v, 'txt')])); });
  M.wbSeq += 1;
  const id = `wb${M.wbSeq}`;
  return { id, name: file, appVersion: '0.0.1', locale: 'enUS', styles: { txt: { n: { pattern: '@' } }, hd: { bl: 1, n: { pattern: '@' } } }, sheetOrder: ['s1'],
    sheets: { s1: { id: 's1', name: file.slice(0, 30), rowCount: Math.max(rows.length + 1, 2), columnCount: Math.max(cols.length, 1), freeze: { xSplit: 1, ySplit: 1, startRow: 1, startColumn: 1 }, cellData } } };
}

function drawWorkbook() {
  if (M.workbook) { try { api.univerAPI.disposeUnit(M.workbook); } catch (e) { /* the old one is gone */ } }
  const data = workbookData();
  api.univerAPI.createWorkbook(data);
  M.workbook = data.id;
}

const sheetObj = () => api.univerAPI.getActiveWorkbook().getActiveSheet();

function readGrid() {
  if (!M.rows.length) return [];
  const v = sheetObj().getRange(1, 0, M.rows.length, M.cols.length).getValues();
  return v.map((r) => r.map((x) => (x === null || x === undefined ? '' : String(x))));
}

/** Puts values into cells (rows and columns of the data, no header) without treating them as an edit. */
function setCells(list) {
  const s = sheetObj();
  for (const c of list) {
    s.getRange(c.r + 1, c.c, 1, 1).setValue(String(c.v));
    M.grid[c.r][c.c] = String(c.v);
  }
}

// ---- edits -------------------------------------------------------------------------------------------------

function onValueChanged() {
  clearTimeout(timer);
  timer = setTimeout(process, 150);
}

async function process() {
  if (busy) { again = true; return; }
  busy = true;
  try {
    const changes = diffCells(M.grid, readGrid());
    if (!changes.length) return;
    const { ok, refused } = sortChanges(M.rows, M.cols, changes);
    if (refused.length) {
      setCells(refused.map((x) => ({ r: x.r, c: x.c, v: x.old })));
      say(refused[0].why + (refused.length > 1 ? t('sheet.cells_put_back', { n: refused.length }) : ''), true);
    }
    if (!ok.length) return;
    if (plan) {
      setCells(ok.map((x) => ({ r: x.r, c: x.c, v: x.old })));
      return say(t('sheet.run_or_drop'), true);
    }
    M.grid = readGrid();
    if (idsOf(ok).length === 1) await writeRecord(ok[0].id, ok, false);
    else await planBulk(ok);
  } finally {
    busy = false;
    if (again) { again = false; onValueChanged(); }
  }
}

/** One record, with the ETag it was read with: refuses (with both versions) when it changed under the person. */
async function writeRecord(id, ok, force) {
  const g = await call('GET', recPath(id));
  if (!g.ok) { setCells(ok.map((x) => ({ r: x.r, c: x.c, v: x.old }))); return say(problemText(g), true); }
  const stale = force ? [] : ok.filter((c) => stored(c, g.data.fields) !== c.old);
  if (stale.length) {
    const theirs = JSON.parse(JSON.stringify(g.data.fields));
    M.records[M.rows.find((r) => r.id === id).recIndex] = { id, fields: theirs, etag: g.etag, masked: g.data.masked || [] };
    setCells(ok.map((x) => ({ r: x.r, c: x.c, v: stored(x, theirs) })));
    return showConflict(id, ok, stale.map((c) => ({ name: c.col.name, mine: c.now, theirs: stored(c, theirs) })));
  }
  // only what the person changed is sent (PATCH): the rest of the record, masked and invalid values included, is left as it is
  let patch = {};
  let seen = g.data.fields;
  for (const c of ok) { const one = changePatch(seen, c); patch = { ...patch, ...one }; seen = { ...seen, ...one }; }
  const p = await call('PATCH', recPath(id), { fields: patch }, { 'If-Match': g.etag });
  if (p.ok) {
    M.records[M.rows.find((r) => r.id === id).recIndex] = { id, fields: p.data.fields, etag: p.etag, masked: p.data.masked || [] };
    mount(conflictEl);
    return say(t('sheet.saved_record', { id }));
  }
  if (p.status === 412) {
    const cur = await call('GET', recPath(id));
    if (cur.ok) {
      setCells(ok.map((x) => ({ r: x.r, c: x.c, v: stored(x, cur.data.fields) })));
      return showConflict(id, ok, ok.map((c) => ({ name: c.col.name, mine: c.now, theirs: stored(c, cur.data.fields) })));
    }
  }
  setCells(ok.map((x) => ({ r: x.r, c: x.c, v: x.old })));
  say(problemText(p), true);
}

function showConflict(id, ok, rows) {
  say(t('sheet.conflict.said', { id }), true);
  mount(conflictEl, h('section', { class: 'card conflict', 'aria-labelledby': 'sheet-conflict-title' },
    h('h2', { id: 'sheet-conflict-title' }, t('sheet.conflict.title', { id })),
    h('p', {}, t('sheet.conflict.intro')),
    h('div', { class: 'scroll' }, h('table', { id: 'sheet-conflict-table' }, h('thead', {}, h('tr', {}, h('th', {}, t('frm.conflict.field')), h('th', {}, t('frm.conflict.yours')), h('th', {}, t('frm.conflict.theirs')))),
      h('tbody', {}, rows.map((x) => h('tr', {}, h('td', {}, x.name), h('td', { class: 'mine' }, x.mine), h('td', { class: 'theirs' }, x.theirs)))))),
    h('div', { class: 'toolbar' },
      button(t('sheet.conflict.keep_theirs'), () => { mount(conflictEl); say(t('sheet.conflict.kept')); }, { id: 'sheet-keep-theirs', class: 'primary' }),
      button(t('sheet.conflict.overwrite'), async () => {
        mount(conflictEl);
        setCells(ok.map((x) => ({ r: x.r, c: x.c, v: x.now })));
        await writeRecord(id, ok.map((x) => ({ ...x, old: stored(x, M.records[M.rows.find((r) => r.id === id).recIndex].fields) })), true);
      }, { id: 'sheet-overwrite' }))));
}

// ---- a paste across many records: plan, show, run ----------------------------------------------------------

// One plan for the whole paste: each pasted record is a row of POST .../bulk/plan, however many
// different values were pasted.
async function planBulk(ok) {
  const revertAll = () => setCells(ok.map((x) => ({ r: x.r, c: x.c, v: x.old })));
  const etags = new Map(M.records.map((r) => [r.id, r.etag]));
  const { rows, error } = bulkRows(ok, etags);
  if (error) { revertAll(); return say(error, true); }
  const r = await call('POST', `/dbs/${enc(db)}/bulk/plan`, { file, rows });
  if (!r.ok) { revertAll(); return say(problemText(r), true); }
  plan = { rows, summary: rowsSummary(rows), plan: r.data, revert: ok.map((x) => ({ r: x.r, c: x.c, v: x.old })) };
  showPlan();
}

function showPlan() {
  const total = plan.plan.selected;
  const skipped = plan.plan.conflicts || [];
  setFlags({ hasPlan: true });
  mount(planEl, h('section', { class: 'card', 'aria-labelledby': 'bulk-title' },
    h('h2', { id: 'bulk-title' }, t('sheet.plan.title')),
    h('div', { class: 'scroll' }, h('table', { id: 'bulk-table' }, h('thead', {}, h('tr', {}, ['field', 'value', 'records'].map((c) => h('th', {}, t(`sheet.plan.col.${c}`))))),
      h('tbody', {}, plan.summary.map((s) => h('tr', {}, h('td', {}, s.field), h('td', {}, s.value), h('td', {}, String(s.count))))))),
    h('p', { id: 'bulk-sample' }, t('sheet.plan.sample', { list: (plan.plan.sample || []).map((s) => `${s.id}: ${Object.values(s.before).join(',')} -> ${Object.values(s.after).join(',')}`).join('; ') })),
    skipped.length ? h('p', { id: 'bulk-skipped', class: 'error' }, t('sheet.plan.skipped', { n: skipped.length, list: skipped.map((x) => x.id).join(t('sep.comma')) })) : null,
    h('p', { id: 'bulk-total' }, t('sheet.plan.total', { n: total })),
    h('div', { class: 'toolbar' },
      button(t('action.sheet.bulk.run.label'), runPlan, { id: 'bulk-run', class: 'primary' }),
      button(t('sheet.plan.drop'), dropPlan, { id: 'bulk-drop' }))));
  say(t('sheet.plan.said', { n: total }));
}

function dropPlan() {
  if (!plan) return;
  setCells(plan.revert);
  plan = null;
  mount(planEl);
  setFlags({ hasPlan: false });
  say(t('sheet.plan.dropped'));
}

async function runPlan() {
  if (!plan) return;
  const total = plan.plan.selected;
  const ok = await confirmBox({
    title: t('sheet.run.title', { n: total }),
    lines: plan.summary.map((s) => t('sheet.run.line', { field: s.field, value: s.value, n: s.count })),
    expert: JSON.stringify({ plan: plan.plan.plan.slice(0, 12) + '...', file, rows: plan.rows.length, sample: plan.rows.slice(0, 3) }, null, 1),
    confirmLabel: t('sheet.run.confirm'),
    typed: file,
  });
  if (!ok) return say(t('sheet.run.nothing'));
  const r = await call('POST', `/dbs/${enc(db)}/bulk/${enc(plan.plan.plan)}/run`, {});
  plan = null;
  mount(planEl);
  setFlags({ hasPlan: false });
  // the sheet is read again either way, so it shows what is stored
  await reload(r.ok ? t('sheet.run.ran', { summary: runSummary(r.data) }) : t('sheet.run.failed', { why: problemText(r) }));
}

// ---- lists and the table beneath the sheet ----------------------------------------------------------------------

function activeCell() {
  try {
    const r = sheetObj().getSelection().getActiveRange();
    return { row: r.getRow() - 1, col: r.getColumn() };
  } catch (e) {
    return null;
  }
}

async function fresh(id) {
  const g = await call('GET', recPath(id));
  if (!g.ok) say(problemText(g), true);
  return g.ok ? g : null;
}

function editList() {
  const a = activeCell();
  const col = a && M.cols[a.col];
  const row = a && M.rows[a.row];
  if (!col || !row || col.kind !== 'list') return say(t('action.sheet.list.edit.why'), true);
  const rec = M.records[row.recIndex];
  const cur = col.group ? (Array.isArray(rec.fields[col.group]) ? rec.fields[col.group].map((r) => (r ? r[col.name] : '')) : []) : rec.fields[col.name];
  const vals = (Array.isArray(cur) ? cur : [cur]).map((v) => (v === null || v === undefined ? '' : String(v))).filter((v, i, x) => !(x.length === 1 && v === ''));
  openListDialog(t('sheet.list.title', { name: col.name, id: row.id }), vals, async (list) => {
    const g = await fresh(row.id);
    if (!g) return;
    const p = await call('PATCH', recPath(row.id), { fields: listPatch(g.data.fields, col, list) }, { 'If-Match': g.etag });
    if (!p.ok) return say(problemText(p), true);
    M.records[row.recIndex] = { id: row.id, fields: p.data.fields, etag: p.etag, masked: p.data.masked || [] };
    setCells([{ r: a.row, c: a.col, v: list.join(LIST_SEP) }]);
    say(t('sheet.list.saved', { id: row.id }));
  });
}

function openListDialog(title, vals, onsave) {
  document.getElementById('list-dialog')?.remove();
  const list = [...vals];
  const body = h('div', { id: 'list-body' });
  const draw = () => mount(body, list.map((v, i) => h('div', { class: 'sub' },
    h('input', { type: 'text', value: v, autocomplete: 'off', 'aria-label': t('sheet.list.value', { n: i + 1 }), oninput: (e) => { list[i] = e.target.value; } }),
    button(t('pg.edit.sub_remove'), () => { list.splice(i, 1); draw(); }, { class: 'small', 'aria-label': t('sheet.list.remove', { n: i + 1 }) }))),
  button(t('pg.edit.add_value'), () => { list.push(''); draw(); }, { class: 'small', id: 'list-add' }));
  const d = h('dialog', { id: 'list-dialog', class: 'box', 'aria-label': title }, h('h2', {}, title), body,
    h('div', { class: 'toolbar' },
      button(t('sheet.list.save'), async () => { d.close(); await onsave(list.filter((v) => v !== '')); }, { id: 'list-save', class: 'primary' }),
      button(t('confirm.cancel'), () => d.close(), { id: 'list-cancel' })));
  d.addEventListener('close', () => d.remove());
  document.body.append(d);
  draw();
  d.showModal();
}

/** The table beneath the sheet: the lines of one group of one record, editable, written whole. */
function drawDetail() {
  const groups = groupNames(M.catalog);
  if (M.view !== 'nested' || !groups.length || !M.records.length) return mount(detailEl);
  const sel = h('select', { id: 'detail-record', 'aria-label': t('sheet.detail.record_aria') }, M.records.map((r) => h('option', { value: r.id }, r.id)));
  const gsel = h('select', { id: 'detail-group', 'aria-label': t('sheet.detail.group') }, groups.map((g) => h('option', { value: g }, g)));
  const holder = h('div', { id: 'detail-table' });
  const members = () => M.catalog.fields.filter((f) => f.group === gsel.value && f.position > 0).sort((a, b) => a.position - b.position);
  let lines = [];
  const load = () => {
    const rec = M.records.find((r) => r.id === sel.value);
    const ms = members();
    const n = rec ? lineCount(rec, M.catalog, gsel.value) : 0;
    lines = [];
    const rows = rec && Array.isArray(rec.fields[gsel.value]) ? rec.fields[gsel.value] : [];
    for (let i = 0; i < n; i++) lines.push(Object.fromEntries(ms.map((m) => [m.name, single({ fields: rows[i] || {} }, m.name)])));
    draw();
  };
  const draw = () => {
    const ms = members();
    mount(holder, h('div', { class: 'scroll' }, h('table', {}, h('thead', {}, h('tr', {}, ms.map((m) => h('th', {}, m.name)), h('th', {}, h('span', { class: 'sr' }, t('frm.group.remove'))))),
      h('tbody', {}, lines.map((l, i) => h('tr', { 'data-line': String(i) }, ms.map((m) => h('td', {}, h('input', { type: 'text', value: l[m.name], autocomplete: 'off', 'aria-label': t('frm.group.line_aria', { field: m.name, n: i + 1 }), oninput: (e) => { l[m.name] = e.target.value; } }))),
        h('td', {}, button(t('pg.edit.sub_remove'), () => { lines.splice(i, 1); draw(); }, { class: 'small', 'aria-label': t('sheet.detail.remove_line', { n: i + 1 }) }))))))),
    button(t('frm.group.add'), () => { lines.push(Object.fromEntries(ms.map((m) => [m.name, '']))); draw(); }, { class: 'small', id: 'detail-add' }),
    button(t('sheet.detail.save'), saveLines, { id: 'detail-save', class: 'primary' }));
  };
  async function saveLines() {
    const g = await fresh(sel.value);
    if (!g) return;
    const p = await call('PATCH', recPath(sel.value), { fields: { [gsel.value]: lines.map((l) => ({ ...l })) } }, { 'If-Match': g.etag });
    if (!p.ok) return say(problemText(p), true);
    const rec = M.records.find((r) => r.id === sel.value);
    rec.fields = p.data.fields;
    rec.masked = p.data.masked || [];
    rec.etag = p.etag;
    const ri = M.rows.findIndex((r) => r.id === sel.value);
    const ci = M.cols.findIndex((c) => c.kind === 'groupcount' && c.group === gsel.value);
    if (ri >= 0 && ci >= 0) setCells([{ r: ri, c: ci, v: linesText(lines.length) }]);
    say(t('sheet.detail.saved', { n: lines.length, group: gsel.value, id: sel.value }));
  }
  sel.addEventListener('change', load);
  gsel.addEventListener('change', load);
  mount(detailEl, h('section', { class: 'card', 'aria-labelledby': 'detail-title' }, h('h2', { id: 'detail-title' }, t('sheet.detail.title')),
    h('div', { class: 'toolbar' }, h('div', { class: 'field' }, h('label', { for: 'detail-record' }, t('sheet.detail.record')), sel), h('div', { class: 'field' }, h('label', { for: 'detail-group' }, t('sheet.detail.group')), gsel)), holder));
  load();
}

// ---- loading ----------------------------------------------------------------------------------------------------

async function loadRecords(cursor) {
  const q = new URLSearchParams({ page_size: String(PAGE) });
  if (cursor) q.set('cursor', cursor);
  const r = await call('GET', `/dbs/${enc(db)}/files/${enc(file)}/records?${q}`);
  if (!r.ok) { say(problemText(r), true); return false; }
  M.records = cursor ? [...M.records, ...r.data.items] : r.data.items;
  M.more = r.data.next;
  return true;
}

async function reload(message) {
  plan = null;
  mount(planEl);
  mount(conflictEl);
  if (!(await loadRecords(null))) return;
  redraw();
  setFlags({ hasPlan: false, hasMore: Boolean(M.more) });
  if (message) say(message);
}

function redraw() {
  clearTimeout(timer);
  drawWorkbook();
  drawDetail();
  setFlags({ hasMore: Boolean(M.more), onList: M.cols.some((c) => c.kind === 'list') });
  document.title = t('title.format', { page: `${file} (${t(`sheet.view_name.${M.view}`)})` });
  for (const v of VIEWS) document.getElementById('view-' + v)?.setAttribute('aria-pressed', String(v === M.view));
}

async function setView(v) {
  M.view = v;
  if (v === 'exploded') {
    const g = groupNames(M.catalog);
    if (!g.length) { M.view = 'nested'; return say(t('sheet.no_group'), true); }
    M.group = g.includes(M.group) ? M.group : g[0];
  }
  plan = null;
  mount(planEl);
  redraw();
  say(t('sheet.view_said', { view: t(`sheet.view_name.${M.view}`) }));
}

async function more() {
  if (!M.more) return;
  const cursor = M.more;
  if (await loadRecords(cursor)) { redraw(); say(t('sheet.loaded', { n: M.records.length })); }
}

// ---- start ------------------------------------------------------------------------------------------------------

async function boot() {
  const s = await call('GET', '/system/session');
  if (s.ok) applySession(s.data);
  await ensureLanguage();
  document.getElementById('skip').textContent = t('skip');
  document.title = t('title.format', { page: t('page.sheet') });
  host.setAttribute('aria-label', t('sheet.host'));
  if (!s.ok || s.data.state !== 'active') return mount(main, h('h1', {}, t('page.sheet')), h('p', { id: 'sheet-signin' }, t('sheet.signin_first'), h('a', { href: '/' }, t('sheet.go_console'))));
  await loadRoles();
  if (!db || !file) return mount(main, h('h1', {}, t('page.sheet')), h('p', {}, t('sheet.open_from_file')), h('a', { href: '/' }, t('sheet.go_console')));
  if (!atLeast(db, 'developer')) return mount(main, h('h1', {}, t('page.sheet')), errorBox(t('sheet.developers_only')));
  const cat = await call('GET', `/dbs/${enc(db)}/catalog`);
  if (!cat.ok) return mount(main, errorBox(problemText(cat)));
  M.catalog = (cat.data.files || []).find((f) => f.name === file);
  if (!M.catalog || !M.catalog.fields || !M.catalog.fields.length) return mount(main, h('h1', {}, t('page.sheet')), errorBox(t('sheet.no_fields', { file })));
  const nav = h('div', { class: 'toolbar', role: 'group', 'aria-label': t('sheet.views_aria') }, VIEWS.map((v) => button(t(`sheet.view.${v}`), () => setView(v), { id: 'view-' + v, 'aria-pressed': String(v === M.view) })),
    session.user ? h('span', { class: 'who' }, session.user) : null);
  mount(main,
    h('nav', { 'aria-label': t('crumbs.label'), class: 'crumbs' }, h('a', { href: '/' }, t('nav.databases')), ' / ', h('a', { href: `/#/db/${enc(db)}` }, db), ' / ', file, ' / ', t('sheet.crumb')),
    h('h1', {}, t('sheet.heading', { file })), nav, status, conflictEl, planEl, host, detailEl);
  useTable(SHEET, {
    reload: () => reload(t('sheet.reloaded')),
    'view.nested': () => setView('nested'),
    'view.exploded': () => setView('exploded'),
    'view.listed': () => setView('listed'),
    'list.edit': editList,
    more,
    'bulk.run': runPlan,
    'bulk.cancel': dropPlan,
    back: () => { location.href = `/#/db/${enc(db)}`; },
    home: () => { location.href = '/'; },
  }, { hasPlan: false, hasMore: false, onList: false }, { bareKeys: false });
  api = createStudioUniver(host);
  if (!(await loadRecords(null))) return;
  redraw();
  try { api.univerAPI.addEvent(api.univerAPI.Event.SheetValueChanged, onValueChanged); } catch (e) { say(t('sheet.no_edit_events', { why: e.message }), true); }
  // A test may hand the page a function to receive its state; nothing is exposed otherwise.
  const hook = window['__tfmd_test_hook'];
  if (typeof hook === 'function') hook({ M, process, readGrid, api });
  document.documentElement.dataset.ready = 'true';
}

boot();
