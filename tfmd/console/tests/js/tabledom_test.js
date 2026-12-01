// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The table's renderer, header and chooser run for real over the small fake DOM: the grid roles and
// indexes, one tab stop, the keyboard, at most three viewports of rows however long the list, markup in a
// value shown as text, the states (loading, empty, error), a keyset source shown a page at a time, the
// filter dialog and the chips, the column chooser.

import { assert, assertEquals } from './assert.js';
import { El, everything, installFakeDom } from './fakedom.js';

installFakeDom();
globalThis.setTimeout = ((orig) => (f, ms) => orig(f, Math.min(ms || 0, 5)))(globalThis.setTimeout);
const { createGrid } = await import('../../assets/tablegrid.js');
const { createHeader } = await import('../../assets/tablehead.js');
const { createChooser } = await import('../../assets/tablecols.js');
const { createSource } = await import('../../assets/tablesource.js');
const { createSelection } = await import('../../assets/tableselect.js');
const { columnsFor } = await import('../../assets/tablelayout.js');

const EVIL = '<img src=x onerror=alert(1)>';
const field = (key, extra = {}) => ({ id: key, key, name: key.toUpperCase(), label: key[0].toUpperCase() + key.slice(1), type: 'text', shape: 'single', hidden: false, masked: false, path: [], ...extra });
const FORM = { name: 'items', title: EVIL, fields: [field('name'), field('qty', { type: 'integer' }), field('tags', { shape: 'multi' }), field('due', { type: 'date' })], list: null };

/** A server of `total` rows, quick: the answers come on the next turn of the loop. */
function server({ total, cap = 1_000_000, evil = false }) {
  const row = (i) => ({ id: `R${String(i).padStart(7, '0')}`, fields: { name: evil && i === 1 ? EVIL : `n${i}`, qty: String(i % 7), tags: ['a', 'b'], due: '2026-01-01' }, masked: [] });
  const bodies = [];
  const call = async (method, path, body) => {
    bodies.push(body);
    await Promise.resolve();
    if (method === 'DELETE') return { ok: true, status: 204, data: null };
    if (total === 0) return { ok: true, status: 200, data: { items: [], mode: 'snapshot', offset: 0, next: null, prev: null, held: { id: 'h' }, count: { kind: 'exact', value: 0, cap } } };
    if (total <= cap) {
      const off = body.offset || 0;
      return { ok: true, status: 200, data: { items: Array.from({ length: Math.max(0, Math.min(body.page_size, total - off)) }, (_, i) => row(off + i)), mode: 'snapshot', offset: off, next: null, prev: null, held: { id: 'h' }, count: { kind: 'exact', value: total, cap } } };
    }
    const at = body.cursor ? Number(body.cursor) : -1;
    const from = at + 1;
    return { ok: true, status: 200, data: { items: Array.from({ length: body.page_size }, (_, i) => row(from + i)), mode: 'keyset', offset: null, next: String(from + body.page_size - 1), prev: from > 0 ? String(from) : null, held: null, count: body.cursor ? undefined : { kind: 'capped', value: null, cap } } };
  };
  return { call, bodies };
}

async function build({ total = 100_000, cap, evil = false, rtl = false, phone = false } = {}) {
  const srv = server({ total, cap, evil });
  const events = [];
  let grid;
  const source = createSource({ call: srv.call, base: '/b', settleMs: 0, emit: (n) => { events.push(n); if (n === 'page' && grid) grid.render(); } });
  const selection = createSelection();
  let layout = { widths: {}, frozen: 1 };
  const st = { sort: [], filters: [] };
  const opened = [];
  const sorted = [];
  const el = new El('div');
  const header = createHeader({ form: FORM, state: () => st, source, rtl, root: el, onSort: (k, e) => sorted.push([k, e]), onFilters: (f) => { st.filters = f; }, onWidth: () => {}, focusGrid: () => {} });
  grid = createGrid({
    form: FORM, source, selection, here: '#/db/main/apps/shop/f/items', rtl,
    getLayout: () => layout, getColumns: () => columnsFor(FORM, layout), header: (cols) => header.build(cols),
    onOpen: (id) => opened.push(id), onHeader: () => {}, phone: () => phone, filtered: () => false, retry: () => {},
  });
  el.append(grid.el);
  const r = await source.open({ sort: [], filters: [], q: '' });
  grid.render();
  return { grid, source, selection, srv, events, opened, sorted, header, st, el, r, setLayout: (l) => { layout = l; } };
}

const key = (grid, k, extra = {}) => grid.grid.fire('keydown', { key: k, ...extra });
const flush = () => new Promise((r) => setTimeout(r, 5));

Deno.test('the grid has its roles, its counts and ONE tab stop', async () => {
  const { grid } = await build();
  const g = grid.grid;
  assertEquals([g.getAttribute('role'), g.getAttribute('aria-rowcount'), g.getAttribute('aria-colcount'), g.getAttribute('tabindex')], ['grid', '100001', '4', '0']);
  assert(g.getAttribute('aria-label').includes(EVIL), 'its name is the form title');
  const all = everything(grid.el);
  assertEquals(all.filter((e) => e.getAttribute('tabindex') === '0').length, 1, 'one tab stop');
  assert(all.filter((e) => e.tagName === 'BUTTON' || e.tagName === 'A').every((e) => e.getAttribute('tabindex') === '-1'), 'buttons and links inside the grid are reached by the grid\'s own keys');
  const rows = g.querySelectorAll('tr');
  assert(rows.length > 2);
  assertEquals(rows[0].getAttribute('aria-rowindex'), '1', 'the header is the first row');
  assertEquals(rows[1].getAttribute('aria-rowindex'), '2');
  assert(rows.every((r) => r.getAttribute('role') === 'row'));
  const heads = g.querySelectorAll('th');
  assertEquals(heads.map((h) => h.getAttribute('role')), Array(heads.length).fill('columnheader'));
  assertEquals(heads.map((h) => h.getAttribute('aria-colindex')), ['1', '2', '3', '4']);
  assert(g.querySelectorAll('td').every((c) => c.getAttribute('role') === 'gridcell' && c.getAttribute('aria-colindex')));
});

Deno.test('however long the list, at most three viewports of rows are in the page', async () => {
  const { grid, source } = await build({ total: 100_000 });
  const scroller = grid.el.querySelector('.tbl-scroll');
  let worst = 0;
  for (const top of [0, 36 * 40, 36 * 1234, 36 * 50_000, 36 * 99_900, 1e12]) {
    scroller.scrollTop = top;
    scroller.fire('scroll');
    await flush();
    grid.render();
    const s = grid.stats();
    worst = Math.max(worst, s.rendered / s.viewRows);
    assert(s.rendered <= 3 * s.viewRows, `${s.rendered} rows for a viewport of ${s.viewRows} at ${top}`);
  }
  assert(worst <= 3);
  assert(source.loadedPages() <= 16, 'and the fetched pages are bounded too');
  assertEquals(grid.el.querySelector('#records-table').getAttribute('role'), 'presentation');
});

Deno.test('padding above and below keeps the scroll height of 100,000 rows, set through the CSSOM', async () => {
  const { grid } = await build({ total: 100_000 });
  const scroller = grid.el.querySelector('.tbl-scroll');
  scroller.scrollTop = 36 * 5000;
  grid.render();
  const table = grid.el.querySelector('#records-table');
  const before = parseFloat(table.style['--tbl-before']);
  const after = parseFloat(table.style['--tbl-after']);
  const n = table.querySelectorAll('tbody tr').filter((r) => r.className !== 'tbl-pin').length; // the pinned focused row takes no room
  assert(Math.abs(before + n * 36 + after - 100_000 * 36) < 1, `${before} + ${n} rows + ${after}`);
  assert(everything(grid.el).every((e) => !('style' in e.attrs)), 'no style attribute: the CSP has none');
});

Deno.test('a value, a title or a label that holds markup is shown as text, never as an element', async () => {
  const { grid, el } = await build({ total: 20, evil: true });
  const tags = everything(el).map((e) => e.tagName);
  for (const bad of ['IMG', 'SCRIPT', 'IFRAME', 'SVG', 'STYLE', 'OBJECT']) assert(!tags.includes(bad), `a ${bad} was made`);
  for (const e of everything(el)) for (const k of Object.keys(e.attrs)) assert(!k.startsWith('on'), `${e.tagName} has ${k}`);
  assert(grid.el.texts().includes(EVIL), 'the value is a text node');
});

Deno.test('the keyboard: arrows, Home / End, Page keys, Enter opens, Space selects - and left and right swap in a right-to-left page', async () => {
  const { grid, opened, selection } = await build({ total: 1000 });
  const g = grid.grid;
  g.focus();
  const active = () => g.getAttribute('aria-activedescendant');
  const first = active();
  assert(first && first.endsWith('r2c0'), first);
  key(grid, 'ArrowDown');
  key(grid, 'ArrowDown');
  assert(active().endsWith('r4c0'), active());
  key(grid, 'ArrowRight');
  assert(active().endsWith('r4c1'));
  key(grid, 'End');
  assert(active().endsWith('r4c3'), active());
  key(grid, 'Home');
  assert(active().endsWith('r4c0'));
  key(grid, 'ArrowUp');
  key(grid, 'ArrowUp');
  key(grid, 'ArrowUp');
  assert(active().endsWith('c0') && active().includes('r0'), 'the header is a row of the grid: ' + active());
  key(grid, 'ArrowDown');
  key(grid, 'Enter');
  assertEquals(opened, ['R0000000']);
  key(grid, ' ');
  assert(selection.has('R0000000'));
  assertEquals(grid.el.querySelector('tr[data-id="R0000000"]').getAttribute('aria-selected'), 'true');
  key(grid, ' ');
  assert(!selection.has('R0000000'));
  key(grid, 'End', { ctrlKey: true });
  assert(active().endsWith('r1001c3'), active());
  key(grid, 'Home', { ctrlKey: true });
  assert(active().endsWith('r0c0'), 'Ctrl-Home is the first cell of the grid, the header\'s: ' + active());
  key(grid, 'ArrowDown');
  assert(active().endsWith('r2c0'), active());
  key(grid, 'PageDown');
  assert(!active().endsWith('r2c0'));
  assertEquals(grid.el.querySelector('#no-records'), null);
  const e = key(grid, 'q');
  assert(!e.defaultPrevented, 'a key that is not the grid\'s is left alone');
  key(grid, 'ArrowDown', { shiftKey: true });
  key(grid, 'ArrowDown', { shiftKey: true });
  assert(selection.size >= 2, 'shift with an arrow extends the selection');
  key(grid, 'Escape');
  assertEquals(selection.size, 0);
  // a key typed in a field inside the grid's page is not the grid's
  const inner = new El('input');
  const ev = g.fire('keydown', { key: 'ArrowDown', target: inner });
  assert(!ev.defaultPrevented);
});

Deno.test('in a right-to-left page the arrows swap', async () => {
  const { grid } = await build({ total: 100, rtl: true });
  const g = grid.grid;
  g.focus();
  key(grid, 'ArrowLeft');
  assert(g.getAttribute('aria-activedescendant').endsWith('r2c1'), 'left goes to the next column');
  key(grid, 'ArrowRight');
  assert(g.getAttribute('aria-activedescendant').endsWith('r2c0'));
});

Deno.test('a keyset source has no proportional bar: aria-rowcount is -1 and the rows are a page at a time', async () => {
  const { grid, source } = await build({ total: 10_000_000, cap: 1000 });
  assertEquals(source.mode, 'keyset');
  assertEquals(grid.grid.getAttribute('aria-rowcount'), '-1');
  assertEquals(grid.mode(), 'paged');
  const rows = grid.grid.querySelectorAll('#records-table tr');
  assertEquals(rows.length, source.pageSize);
  assert(grid.el.texts().some((t) => t.includes('More than 1,000 records') || t.includes('More than 1000 records')), 'the header says what is not known');
  assert(grid.el.querySelector('#next-page') && grid.el.querySelector('#prev-page').disabled, 'next, and no way back from the first page');
  grid.el.querySelector('#next-page').fire('click');
  await flush();
  await flush();
  assertEquals(grid.grid.querySelectorAll('#records-table tr')[0].getAttribute('data-id'), 'R0000050');
  assert(!grid.el.querySelector('#prev-page').disabled);
});

Deno.test('paged mode is always there: page numbers where the count is known', async () => {
  const { grid } = await build({ total: 120 });
  grid.setMode('paged');
  assertEquals(grid.mode(), 'paged');
  assert(grid.el.texts().includes('Page 1 of 3'), grid.el.texts().join('|'));
  assertEquals(grid.grid.querySelectorAll('#records-table tr').length, 50);
  grid.el.querySelector('#next-page').fire('click');
  await flush();
  await flush();
  assert(grid.el.texts().includes('Page 2 of 3'));
  assertEquals(grid.grid.querySelectorAll('#records-table tr')[0].getAttribute('data-id'), 'R0000050');
  grid.setMode('scroll');
  assertEquals(grid.mode(), 'scroll');
});

Deno.test('a phone gets paged cards with list roles, not a grid', async () => {
  const { grid } = await build({ total: 120, phone: true });
  const cards = grid.el.querySelector('.tbl-cards');
  assert(!cards.hidden && grid.grid.hidden);
  assertEquals(cards.getAttribute('role'), 'list');
  const items = cards.querySelectorAll('li');
  assertEquals(items.length, 50);
  assertEquals(items[0].getAttribute('role'), 'listitem');
  assert(items[0].querySelector('a.open-row'), 'a card opens the record');
  assert(items[0].texts().includes('R0000000'));
  // a long press selects
  items[0].fire('pointerdown');
  await new Promise((r) => setTimeout(r, 10));
  assertEquals(items[0].getAttribute('aria-selected'), 'true');
});

Deno.test('loading, empty and error are said in plain words', async () => {
  const empty = await build({ total: 0 });
  assert(empty.grid.el.querySelector('#no-records'), 'the empty list says so');
  const srv = { call: async () => ({ ok: false, status: 500, data: { code: 'server.internal' } }) };
  const source = createSource({ call: srv.call, base: '/b' });
  const sel = createSelection();
  const g = createGrid({ form: FORM, source, selection: sel, here: '#/x', getLayout: () => ({}), getColumns: () => [], header: () => [], onOpen() {}, onHeader() {}, retry() {} });
  g.render();
  assert(g.el.texts().includes('Loading the records...'), 'before the first answer: loading');
  g.setError('The records could not be read');
  assert(g.el.querySelector('p.error').getAttribute('role') === 'alert' && g.el.querySelector('#tbl-retry'), 'an error is an alert with a way to try again');
});

Deno.test('the header: a sort button and a filter button in a column that may have them, none in one that may not', async () => {
  const { grid, header, st, sorted, setLayout } = await build({ total: 10 });
  setLayout({ columns: ['name', 'qty', 'tags', 'due'], widths: {}, frozen: 0 });
  st.sort = ['-qty'];
  grid.redraw();
  const th = (k) => grid.grid.querySelector(`th[data-key="${k}"]`);
  assert(th('qty').querySelector('button[data-sort="qty"]'));
  assertEquals(th('qty').getAttribute('aria-sort'), 'descending');
  assertEquals(th('name').getAttribute('aria-sort'), null);
  assert(th('tags').querySelector('button[data-filter="tags"]') && !th('tags').querySelector('button[data-sort="tags"]'), 'a multivalued column filters but does not sort');
  th('name').querySelector('button[data-sort="name"]').fire('click', { shiftKey: true });
  assertEquals(sorted, [['name', true]]);
  assert(th('qty').querySelector('.tbl-resize').getAttribute('role') === 'separator');
  assertEquals(header.chips().hidden, true, 'no chip without a filter');
});

Deno.test('the filter dialog offers the type\'s operators, picks from values, and makes a chip', async () => {
  const { header, st, el } = await build({ total: 10 });
  header.openFilter('name', null);
  const pop = el.querySelector('.tbl-pop');
  assert(pop && pop.getAttribute('role') === 'dialog');
  const ops = pop.querySelector('select').children.map((o) => o.value);
  assertEquals(ops, ['equals', 'contains', 'starts_with', 'range', 'in', 'empty', 'not_empty']);
  header.closePop(false);
  header.openFilter('qty', null);
  assertEquals(el.querySelector('.tbl-pop select').children.map((o) => o.value),['equals', 'range', 'in', 'empty', 'not_empty']);
  header.closePop(false);
  // a value, applied
  header.openFilter('name', null);
  const p = el.querySelector('.tbl-pop');
  p.querySelector('input').value = 'alpha';
  p.querySelector('#tbl-apply').fire('click');
  assertEquals(st.filters, [{ field: 'name', op: 'equals', value: 'alpha', from: '', to: '' }]);
  assertEquals(el.querySelector('.tbl-pop'), null, 'the dialog closed');
  const chips = header.chips();
  assertEquals(chips.querySelectorAll('li')[0].texts()[0], 'Name is alpha');
  assert(chips.querySelector('button').getAttribute('aria-label') === 'Remove the filter on Name');
  chips.querySelector('button').fire('click');
  assertEquals(st.filters, []);
});

Deno.test('"pick from values" lists the column\'s distinct values from the server and applies the pick', async () => {
  const { header, st, el, srv } = await build({ total: 10 });
  const call = srv.call;
  void call;
  header.openFilter('name', null);
  // the stand-in server answers distinct with the generic page; stand in a distinct answer by hand
  const source = { distinct: async () => ({ ok: true, values: [{ value: 'alpha', count: 3 }, { value: null, count: 1 }, { value: 'bravo', count: 2 }], capped: true, tooMany: false }) };
  header.closePop(false);
  const h2 = createHeader({ form: FORM, state: () => st, source, root: el, onSort() {}, onFilters: (f) => { st.filters = f; }, onWidth() {}, focusGrid() {} });
  h2.openFilter('name', null);
  el.querySelector('#tbl-pick').fire('click');
  await flush();
  const picks = el.querySelectorAll('button[data-value]');
  assertEquals(picks.map((b) => b.texts().join('')), ['alpha (3)', 'bravo (2)'], 'the empty value is not a pick: the "is empty" operator is');
  assert(el.texts().some((t) => t.includes('Only the first 3 values are shown')), 'a capped list says so');
  picks[0].fire('click');
  picks[1].fire('click');
  el.querySelector('#tbl-apply').fire('click');
  assertEquals(st.filters, [{ field: 'name', op: 'in', values: ['alpha', 'bravo'] }]);
});

Deno.test('the column chooser shows, hides, moves and widens columns, and hands the layout back', async () => {
  const el = new El('div');
  let layout = { widths: {}, frozen: 0 };
  const seen = [];
  const chooser = createChooser({ form: FORM, root: el, getLayout: () => layout, onLayout: (l, save, again) => { layout = l; seen.push([save, again]); chooser.repaint(); }, onReset() {}, focusGrid() {} });
  chooser.open(null);
  const pop = el.querySelector('.tbl-cols');
  assert(pop && pop.getAttribute('role') === 'dialog');
  const rows = () => pop.querySelectorAll('li');
  assertEquals(rows().map((r) => r.getAttribute('data-key')), ['name', 'qty', 'due', 'tags'], 'shown first, then the others');
  const toggle = (k) => { const box = pop.querySelector(`#tblc-${k}`); box.checked = !box.checked; box.fire('change'); };
  toggle('due');
  assert(layout.columns.includes('name') && !layout.columns.includes('due'), String(layout.columns));
  toggle('due');
  assert(layout.columns.includes('due'));
  toggle('tags');
  assert(layout.columns.includes('tags'), 'a column that was not shown is added');
  pop.querySelector('#tblc-down-name').fire('click');
  assertEquals(layout.columns.slice(0, 2), ['qty', 'name']);
  const w = pop.querySelector('input[type="number"]');
  w.value = '300';
  w.fire('change');
  assertEquals(layout.widths[columnsFor(FORM, layout)[0].key], 300);
  const frozen = pop.querySelector('#tblc-frozen');
  frozen.value = '2';
  frozen.fire('change');
  assertEquals(layout.frozen, 2);
  assert(seen.every(([save]) => save === true), 'every change is kept');
  chooser.close();
  assertEquals(el.querySelector('.tbl-cols'), null);
});

Deno.test('the natural button: only a text column has it; clicking it turns the :n sort key on and shows it pressed', async () => {
  const { source } = await build({ total: 10 });
  const st = { sort: [], filters: [] };
  const el = new El('div');
  const header = createHeader({ form: FORM, state: () => st, source, root: el, onSort() {}, onNatural: (k) => { st.sort = st.sort.length ? [`${st.sort[0]}:n`] : [`${k}:n`]; }, onFilters() {}, onWidth() {}, focusGrid() {} });
  const draw = () => { el.replaceChildren(...header.build(columnsFor(FORM, { columns: ['name', 'qty', 'tags'], widths: {}, frozen: 0 }))); };
  draw();
  assert(el.querySelector('button[data-natural="name"]'), 'a text column offers it');
  assertEquals(el.querySelector('button[data-natural="qty"]'), null, 'a number column does not');
  assertEquals(el.querySelector('button[data-natural="tags"]'), null, 'a multivalued column does not');
  assertEquals(el.querySelector('button[data-natural="name"]').getAttribute('aria-pressed'), 'false');
  assertEquals(el.querySelector('button[data-natural="name"]').getAttribute('title'), 'Sort naturally (2 before 10)');
  el.querySelector('button[data-natural="name"]').fire('click');
  assertEquals(st.sort, ['name:n']);
  draw();
  assertEquals(el.querySelector('button[data-natural="name"]').getAttribute('aria-pressed'), 'true');
  assertEquals(el.querySelector('th[data-key="name"]').getAttribute('aria-sort'), 'ascending');
});
