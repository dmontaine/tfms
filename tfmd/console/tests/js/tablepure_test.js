// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The pure modules of the table: filters, the window model (and the row budget), selection, the keyboard
// map and the layout.  No DOM here.

import { assert, assertEquals } from './assert.js';
import { MAX_PX, byDistance, geometry, indexAt, padding, pagesOf, rowBudget, scrollTopFor, visibleRange } from '../../assets/tablewindow.js';
import { chipText, filterOf, isComplete, isNatural, listSort, naturalOk, nextSort, operatorsFor, sortRequest, sortState, sortable, splitList, toRequest, toggleNatural, withFilter, withoutFilter } from '../../assets/tablefilter.js';
import { createSelection } from '../../assets/tableselect.js';
import { actionOf, move } from '../../assets/tablekeys.js';
import { ID_WIDTH, columnsFor, frozenOffsets, layoutBody, stateOfView, tableWidth, viewBody, viewName, widthAfter, widthOf, withFrozen, withMoved, withToggled, withWidth } from '../../assets/tablelayout.js';

const FIELDS = [
  { key: 'name', name: 'NAME', label: 'Name', type: 'text', shape: 'single', hidden: false, masked: false },
  { key: 'qty', name: 'QTY', label: 'Qty', type: 'integer', shape: 'single', hidden: false, masked: false },
  { key: 'paid', name: 'PAID', label: 'Paid', type: 'boolean', shape: 'single', hidden: false, masked: false },
  { key: 'tags', name: 'TAGS', label: 'Tags', type: 'text', shape: 'multi', hidden: false, masked: false },
  { key: 'owner', name: 'OWNER', label: 'Owner', type: 'text', shape: 'single', hidden: true, masked: false },
  { key: 'secret', name: 'SECRET', label: 'Secret', type: 'text', shape: 'single', hidden: false, masked: true },
  { key: 'due', name: 'DUE', label: 'Due', type: 'date', shape: 'single', hidden: false, masked: false },
];
const FORM = { name: 'items', title: 'Items', fields: FIELDS, list: null };

// ---- filters -------------------------------------------------------------------------------------------------

Deno.test('a type has the operators that mean something for it', () => {
  const by = (k) => operatorsFor(FIELDS.find((f) => f.key === k));
  assertEquals(by('name'), ['equals', 'contains', 'starts_with', 'range', 'in', 'empty', 'not_empty']);
  assertEquals(by('qty'), ['equals', 'range', 'in', 'empty', 'not_empty']);
  assertEquals(by('paid'), ['equals', 'in', 'empty', 'not_empty']);
  assertEquals(by('due'), ['equals', 'range', 'in', 'empty', 'not_empty']);
});

Deno.test('only a visible, unmasked, single-valued column with an order sorts; a hidden or masked one never filters', () => {
  const sortOk = FIELDS.filter(sortable).map((f) => f.key);
  assertEquals(sortOk, ['name', 'qty', 'due']);
});

Deno.test('a filter is sent only when it says something, with only the members its operator uses', () => {
  assert(!isComplete({ field: 'name', op: 'equals', value: '' }));
  assert(!isComplete({ field: 'qty', op: 'range', from: '', to: '' }));
  assert(!isComplete({ field: 'name', op: 'in', values: [] }));
  assert(isComplete({ field: 'name', op: 'empty' }));
  assertEquals(toRequest([
    { field: 'name', op: 'equals', value: 'alpha', from: 'x', to: 'y' },
    { field: 'qty', op: 'range', from: '2', to: '' },
    { field: 'name', op: 'in', values: ['a', 'b'] },
    { field: 'name', op: 'contains', value: '' },
    { field: 'due', op: 'not_empty' },
  ]), [
    { field: 'name', op: 'equals', value: 'alpha' },
    { field: 'qty', op: 'range', from: '2' },
    { field: 'name', op: 'in', values: ['a', 'b'] },
    { field: 'due', op: 'not_empty' },
  ]);
});

Deno.test('a column has one filter: a new one replaces the old', () => {
  let fl = withFilter([], { field: 'name', op: 'equals', value: 'a' });
  fl = withFilter(fl, { field: 'qty', op: 'empty' });
  fl = withFilter(fl, { field: 'name', op: 'contains', value: 'b' });
  assertEquals(fl.map((x) => `${x.field}:${x.op}`), ['qty:empty', 'name:contains']);
  assertEquals(filterOf(fl, 'name').value, 'b');
  assertEquals(withoutFilter(fl, 'qty').length, 1);
});

Deno.test('a list typed in one box splits at lines and commas, trimmed, without repeats or empties', () => {
  assertEquals(splitList('a, b\n c ,,a\n'), ['a', 'b', 'c']);
  assertEquals(splitList(''), []);
  assertEquals(splitList(Array.from({ length: 500 }, (_, i) => `v${i}`).join('\n')).length, 200);
});

Deno.test('the words of a chip come from the catalog', () => {
  assertEquals(chipText({ field: 'name', op: 'equals', value: 'open' }, FIELDS[0]), 'Name is open');
  assertEquals(chipText({ field: 'qty', op: 'range', from: '2', to: '5' }, FIELDS[1]), 'Qty from 2 to 5');
  assertEquals(chipText({ field: 'qty', op: 'range', from: '2' }, FIELDS[1]), 'Qty from 2');
  assertEquals(chipText({ field: 'qty', op: 'range', to: '5' }, FIELDS[1]), 'Qty up to 5');
  assertEquals(chipText({ field: 'name', op: 'in', values: ['a', 'b'] }, FIELDS[0]), 'Name is one of a, b');
  assertEquals(chipText({ field: 'due', op: 'empty' }, FIELDS[6]), 'Due is empty');
  assertEquals(chipText({ field: 'zz', op: 'not_empty' }, null), 'zz is not empty');
});

Deno.test('sorting: a heading cycles ascending, descending, none; shift adds a further key (at most four)', () => {
  assertEquals(nextSort([], 'qty'), ['qty']);
  assertEquals(nextSort(['qty'], 'qty'), ['-qty']);
  assertEquals(nextSort(['-qty'], 'qty'), []);
  assertEquals(nextSort(['qty'], 'name'), ['name']);
  assertEquals(nextSort(['qty'], 'name', true), ['qty', 'name']);
  assertEquals(nextSort(['qty', 'name'], 'name', true), ['qty', '-name']);
  assertEquals(nextSort(['qty', '-name'], 'name', true), ['qty']);
  assertEquals(nextSort(['a', 'b', 'c', 'd'], 'e', true).length, 4);
  assertEquals(sortRequest(['qty', '-name']), [{ field: 'qty', desc: false }, { field: 'name', desc: true }]);
  assertEquals([sortState(['qty', '-name'], 'qty'), sortState(['qty', '-name'], 'name'), sortState(['qty'], 'due')], ['ascending', 'descending', null]);
});

Deno.test('a form\'s list.sort opens the list sorted: desc and natural carried, a field that cannot sort left out', () => {
  const fields = [
    { key: 'part', name: 'PART', type: 'text', shape: 'single' },
    { key: 'qty', name: 'QTY', type: 'integer', shape: 'single' },
    { key: 'tags', name: 'TAGS', type: 'text', shape: 'multi' },
  ];
  const form = (sort) => ({ fields, list: { sort } });
  assertEquals(listSort(form([{ field: 'part', natural: true }, { field: 'QTY', desc: true }])), ['part:n', '-qty']);
  assertEquals(listSort(form([{ field: 'qty', natural: true }, { field: 'tags' }, { field: 'nosuch' }, { field: 'qty' }])), ['qty']);
  assertEquals(listSort(form([{ field: 'part', desc: true, natural: true }])), ['-part:n']);
  assertEquals(listSort({ fields }), []);
});

Deno.test('sorting naturally: a text column offers it; the key carries :n; the request says natural; the heading cycle keeps it', () => {
  assertEquals(naturalOk({ type: 'text', shape: 'single' }), true);
  assertEquals(naturalOk({ type: 'number', shape: 'single' }), false);
  assertEquals(naturalOk({ type: 'text', shape: 'multi' }), false);
  assertEquals(toggleNatural([], 'part'), ['part:n']);
  assertEquals(toggleNatural(['part:n'], 'part'), ['part']);
  assertEquals(toggleNatural(['-part'], 'part'), ['-part:n']);
  assertEquals(toggleNatural(['qty', 'part'], 'part'), ['qty', 'part:n']);
  assertEquals(sortRequest(['qty', '-part:n']), [{ field: 'qty', desc: false }, { field: 'part', desc: true, natural: true }]);
  assertEquals(nextSort(['part:n'], 'part'), ['-part:n']);
  assertEquals(nextSort(['-part:n'], 'part'), []);
  assertEquals([sortState(['part:n'], 'part'), sortState(['-part:n'], 'part')], ['ascending', 'descending']);
  assertEquals([isNatural(['part:n'], 'part'), isNatural(['part'], 'part'), isNatural([], 'part')], [true, false, false]);
});

// ---- the window model and its budget ----------------------------------------------------------------------------------

Deno.test('the rows in the page never pass three viewports, whatever the size of the list or the screen', () => {
  const rowH = 36;
  let worst = 0;
  for (const viewH of [108, 300, 540, 720, 1080, 2160]) {
    for (const total of [0, 1, 7, 100, 10_000, 1_000_000, 50_000_000]) {
      const g = geometry(total, rowH, viewH);
      const budget = rowBudget(viewH, rowH);
      for (let k = 0; k <= 40; k += 1) {
        const top = Math.round((g.maxScroll * k) / 40);
        const r = visibleRange(top, g);
        const n = r.last - r.first;
        worst = Math.max(worst, n / g.rowsInView);
        assert(n <= budget, `${total} rows, ${viewH}px, scroll ${top}: ${n} rows in the page, budget ${budget}`);
        assert(r.first >= 0 && r.last <= total && r.first <= r.last, 'a range inside the list');
      }
    }
  }
  assert(worst <= 3, `at most 3 viewports of rows, saw ${worst}`);
});

Deno.test('the padding keeps the scroll height true, scaled or not', () => {
  for (const total of [10, 5000, 1_000_000, 30_000_000]) {
    const g = geometry(total, 36, 540);
    for (const k of [0, 1, 17, 40]) {
      const top = Math.round((g.maxScroll * k) / 40);
      const r = visibleRange(top, g);
      const p = padding(top, r, g);
      const sum = p.before + (r.last - r.first) * g.rowH + p.after;
      assert(Math.abs(sum - g.height) < 1, `${total} rows: the parts add up to ${sum}, the height is ${g.height}`);
      assert(p.before >= 0 && p.after >= 0);
    }
  }
});

Deno.test('a list taller than the browser allows is scaled: the scroll bar still reaches every row, in order', () => {
  const g = geometry(50_000_000, 36, 540);
  assert(g.scaled && g.height === MAX_PX, 'scaled to the largest height');
  assertEquals(indexAt(0, g), 0);
  assert(indexAt(g.maxScroll, g) >= 50_000_000 - g.rowsInView - 1, 'the end of the bar is the end of the list');
  let prev = -1;
  for (let top = 0; top <= g.maxScroll; top += Math.floor(g.maxScroll / 997)) {
    const i = indexAt(top, g);
    assert(i >= prev, 'never goes back');
    prev = i;
  }
  for (const row of [0, 1234, 25_000_000, 49_000_000]) {
    const back = indexAt(scrollTopFor(row, g), g);
    assert(Math.abs(back - row) <= 50_000_000 / g.maxScroll + 1, `row ${row} comes back as ${back}`);
  }
  const small = geometry(1000, 36, 540);
  assert(!small.scaled);
  assertEquals(indexAt(scrollTopFor(500, small), small), 500);
});

Deno.test('the pages a range touches, nearest the top first', () => {
  assertEquals(pagesOf({ first: 45, last: 120 }, 50), [0, 1, 2]);
  assertEquals(pagesOf({ first: 50, last: 100 }, 50), [1]);
  assertEquals(pagesOf({ first: 10, last: 10 }, 50), []);
  assertEquals(byDistance([0, 1, 2, 3, 4], 3), [3, 2, 4, 1, 0]);
});

// ---- selection --------------------------------------------------------------------------------------------------------------

Deno.test('a selection is by record id and only among the loaded rows', () => {
  const s = createSelection();
  const order = ['a', 'b', 'c', 'd', 'e'];
  s.only('b');
  s.extend('d', order);
  assertEquals(s.ids().sort(), ['b', 'c', 'd']);
  s.toggle('c');
  assert(!s.has('c') && s.has('b') && s.size === 2);
  s.all(order);
  assertEquals(s.size, 5);
  s.keepOnly(['a', 'b']);
  assertEquals(s.ids().sort(), ['a', 'b']);
  s.extend('zz', order);
  assertEquals(s.size, 2, 'an id that is not loaded is not selected');
  s.clear();
  assertEquals(s.size, 0);
});

// ---- the keyboard map ----------------------------------------------------------------------------------------------------------

Deno.test('the keys of the grid pattern mean what the pattern says', () => {
  const k = (key, extra = {}) => actionOf({ key, ...extra });
  assertEquals([k('ArrowDown'), k('ArrowUp'), k('ArrowLeft'), k('ArrowRight')], ['down', 'up', 'left', 'right']);
  assertEquals([k('Home'), k('End'), k('Home', { ctrlKey: true }), k('End', { ctrlKey: true })], ['first', 'last', 'top', 'bottom']);
  assertEquals([k('PageDown'), k('PageUp'), k('Enter'), k(' '), k('Escape')], ['pagedown', 'pageup', 'open', 'select', 'clear']);
  assertEquals([k('ArrowDown', { shiftKey: true }), k('a', { ctrlKey: true }), k('a'), k('x')], ['extend.down', 'select.all', null, null]);
  assertEquals(k('ArrowDown', { altKey: true }), null, 'Alt belongs to the page');
  assertEquals([actionOf({ key: 'ArrowLeft' }, { rtl: true }), actionOf({ key: 'ArrowRight' }, { rtl: true })], ['right', 'left']);
});

Deno.test('movement stays inside the grid and says when it met an edge', () => {
  const dims = { rows: 100, cols: 5, page: 10 };
  assertEquals(move({ row: 3, col: 2 }, 'down', dims), { row: 4, col: 2, edge: null });
  assertEquals(move({ row: 3, col: 2 }, 'first', dims), { row: 3, col: 0, edge: null });
  assertEquals(move({ row: 3, col: 2 }, 'last', dims), { row: 3, col: 4, edge: null });
  assertEquals(move({ row: 3, col: 2 }, 'top', dims), { row: 0, col: 0, edge: null });
  assertEquals(move({ row: 3, col: 2 }, 'bottom', dims), { row: 99, col: 4, edge: null });
  assertEquals(move({ row: 3, col: 2 }, 'pagedown', dims), { row: 12, col: 2, edge: null });
  assertEquals(move({ row: 3, col: 2 }, 'pageup', dims), { row: 0, col: 2, edge: null });
  assertEquals(move({ row: 99, col: 2 }, 'down', dims).edge, 'end');
  assertEquals(move({ row: 0, col: 2 }, 'up', dims).edge, 'start');
  assertEquals(move({ row: 0, col: 0 }, 'left', dims), { row: 0, col: 0, edge: null });
  assertEquals(move({ row: 5, col: 1 }, 'nothing', dims), { row: 5, col: 1, edge: null });
});

// ---- the layout --------------------------------------------------------------------------------------------------------------------

Deno.test('a layout chooses columns, order and widths; the id column stays', () => {
  const form = { ...FORM, fields: FIELDS };
  assertEquals(columnsFor(form, {}).map((f) => f.key), ['name', 'qty', 'paid', 'secret', 'due']);
  let l = { widths: {}, frozen: 0, columns: ['qty', 'name'] };
  assertEquals(columnsFor(form, l).map((f) => f.key), ['qty', 'name']);
  assertEquals(columnsFor(form, { columns: ['owner', 'nonesuch'] }).length, 5, 'a hidden or unknown column is not shown: the form\'s own list instead');
  l = withMoved(l, form, 'name', -1);
  assertEquals(l.columns, ['name', 'qty']);
  l = withMoved(l, form, 'name', -1);
  assertEquals(l.columns, ['name', 'qty'], 'no further than the first');
  l = withToggled(l, form, 'due');
  assertEquals(l.columns, ['name', 'qty', 'due']);
  l = withToggled(l, form, 'name');
  assertEquals(l.columns, ['qty', 'due']);
  l = withToggled(withToggled(l, form, 'qty'), form, 'due');
  assertEquals(l.columns.length, 1, 'the last column stays: a table with none is no table');
});

Deno.test('widths are clamped to what the server takes; a drag the other way in a right-to-left page', () => {
  let l = { widths: {} };
  assertEquals(widthOf(l, 'name'), 168);
  l = withWidth(l, 'name', 5);
  assertEquals(widthOf(l, 'name'), 48);
  l = withWidth(l, 'name', 99_999);
  assertEquals(widthOf(l, 'name'), 1200);
  l = withWidth({ widths: {} }, 'name', 200);
  assertEquals(widthOf(widthAfter(l, 'name', 16), 'name'), 216);
  assertEquals(widthOf(widthAfter(l, 'name', 16, true), 'name'), 184);
  assertEquals(withFrozen({}, 9).frozen, 5);
  assertEquals(withFrozen({}, -3).frozen, 0);
});

Deno.test('kept columns get sticky offsets from the id column on, and the table has its width', () => {
  const cols = [{ key: 'a' }, { key: 'b' }, { key: 'c' }];
  const l = { widths: { a: 100, b: 200 }, frozen: 2 };
  assertEquals(frozenOffsets(cols, l), [0, ID_WIDTH, ID_WIDTH + 100]);
  assertEquals(frozenOffsets(cols, { frozen: 0 }), [0]);
  assertEquals(tableWidth(cols, l), ID_WIDTH + 100 + 200 + 168);
});

Deno.test('what the server stores of a layout is only what it takes; a view round-trips through the table state', () => {
  const form = { ...FORM, fields: FIELDS };
  assertEquals(layoutBody({ widths: { name: 300, zz: 9 }, frozen: 2, columns: ['name', 'qty'] }, form), { columns: ['name', 'qty'], widths: { name: 300 }, frozen: 2 });
  const state = { sort: ['-qty', 'name'], filters: [{ field: 'qty', op: 'range', from: '3', to: '', value: '' }, { field: '', op: 'equals' }], q: 'x' };
  const body = viewBody('Big ones', state, form, { columns: ['name', 'qty'] }, false);
  assertEquals(body, { title: 'Big ones', scope: 'person', sort: [{ field: 'qty', desc: true }, { field: 'name', desc: false }], filters: [{ field: 'qty', op: 'range', from: '3' }], q: 'x', columns: ['name', 'qty'] });
  assertEquals(viewBody('T', state, form, {}, true).scope, 'app');
  assertEquals(stateOfView(body).sort, ['-qty', 'name']);
  assertEquals(stateOfView(body).filters[0].from, '3');
  assertEquals([viewName('Big ones!'), viewName('  --  '), viewName('A'.repeat(80)).length], ['big-ones', 'view', 40]);
});
