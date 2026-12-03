// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The pure half of the Data model page (datamodellib.js): the model made of the catalog and its health, the geometry of a card, the
// edges from a field's row or a group's column, the layout (with the real vendored dagre), the big-catalog moves, the keyboard walk, the
// sample record that never shows a sensitive value, the text view and its Markdown, the layout file and the exported SVG.

import { assert, assertEquals } from './assert.js';
import * as lib from '../../assets/datamodellib.js';
import * as diagram from '../../vendor/diagram.js';

const field = (name, id, position, extra) => ({ name, id, position, type: 'text', shape: 'single', description: '', checked: false, required: false, unique: false, sensitive: false, encrypted: false, ...extra });

const catalog = {
  time_zone: 'UTC',
  files: [
    {
      name: 'CUSTOMERS', sensitive: false, defined: true, description: 'Who buys.', id: { name: 'ID', type: 'text' },
      fields: [field('NAME', 1, 1, { index: 'ready' }), field('SSN', 2, 2, { sensitive: true })],
      groups: [],
      reverse_relationships: [{ name: 'ORDERS_PLACED', from: 'ORDERS', field: 'CUSTOMER', cardinality: 'one-to-many' }],
    },
    {
      name: 'ORDERS', sensitive: false, defined: true, description: '', id: { name: 'ID', type: 'text' },
      fields: [
        field('CUSTOMER', 1, 1, { type: 'ref', ref: { file: 'CUSTOMERS', key: [], via: [], reverse: 'ORDERS_PLACED' }, checked: true }),
        field('TAGS', 2, 2, { shape: 'multi' }),
        field('PRODUCT', 3, 3, { type: 'ref', shape: 'multi', group: 'LINES', ref: { file: 'PRODUCTS', key: [], via: [], reverse: 'LINES_OF' } }),
        field('QTY', 4, 4, { type: 'integer', shape: 'multi', group: 'LINES' }),
        field('COST', 5, 0, { type: 'number(2)', shape: 'multi', group: 'LINES', computed: { expr: 'qty * 2', mode: 'virtual', refs: [4] }, stored: false }),
        field('TOTAL', 6, 0, { type: 'number(2)', computed: { expr: 'bad', mode: 'virtual', error: 'no such field', refs: [] }, stored: false }),
      ],
      groups: [{ name: 'LINES', members: ['PRODUCT', 'QTY', 'COST'] }],
      reverse_relationships: [],
    },
    { name: 'PRODUCTS', sensitive: false, defined: true, description: '', id: { name: 'ID', type: 'text' }, fields: [field('TITLE', 1, 1)], groups: [], reverse_relationships: [{ name: 'LINES_OF', from: 'ORDERS', field: 'PRODUCT' }] },
    { name: 'ISLAND', sensitive: true, defined: false, id: { name: 'ID', type: 'text' }, fields: [], groups: [], reverse_relationships: [] },
  ],
};

const health = {
  files: [
    {
      name: 'ORDERS', records: 12,
      groups: [{ name: 'LINES', rows: { median: 3, p95: 9, max: 14, max_id: 'o7' }, bytes: { median: 100, p95: 400, max: 900 }, growth: { window_days: 30, rows_added: 40, rows_removed: 2, always_growing: false }, stale_writes: 2, level: 'warning', reason: 'record o7 holds 14 rows', fix: 'move_group_to_file' }],
      fields: [{ name: 'CUSTOMER', invalid: 0 }, { name: 'QTY', invalid: 3 }],
    },
    { name: 'CUSTOMERS', records: 50, sampled: 5, of: 50, groups: [], fields: [{ name: 'NAME', invalid: 0 }] },
  ],
};

const model = lib.buildModel(catalog, health);

Deno.test('the model: single fields apart from the groups, refs, usage, formulas and their inputs, health and invalid counts', () => {
  const orders = model.files.get('ORDERS');
  assertEquals(orders.singles.map((f) => f.name), ['CUSTOMER', 'TAGS', 'TOTAL']);
  assertEquals(orders.groups.map((g) => [g.name, g.columns.map((c) => c.name)]), [['LINES', ['PRODUCT', 'QTY', 'COST']]]);
  assertEquals(orders.refs.map((f) => f.name), ['CUSTOMER', 'PRODUCT']);
  assertEquals(orders.groups[0].columns[2].computed.inputs, ['QTY']);
  assertEquals(orders.groups[0].columns[1].invalid, 3);
  assertEquals(orders.records, 12);
  assertEquals(model.files.get('CUSTOMERS').usedBy, [{ file: 'ORDERS', field: 'CUSTOMER', reverse: 'ORDERS_PLACED' }]);
  assertEquals(model.files.get('CUSTOMERS').sampled, { read: 5, of: 50 });
  assertEquals(model.files.get('CUSTOMERS').singles[0].flags.indexed, true);
  assertEquals(model.files.get('ISLAND').defined, false);
  assertEquals(lib.fileNames(model), ['CUSTOMERS', 'ORDERS', 'PRODUCTS', 'ISLAND']);
  // no health at all is a model without numbers, not an error
  assertEquals(lib.buildModel(catalog, null).files.get('ORDERS').records, null);
});

Deno.test('marks and words: the list marks, the MV positions, the flags, the badge and its plain words', () => {
  const orders = model.files.get('ORDERS');
  const [customer, tags] = orders.singles;
  assertEquals(lib.shapeMark('multi'), '⋮');
  assertEquals(lib.shapeMark('multi2'), '⋮⋮');
  assertEquals(lib.typeText(tags), 'text ⋮');
  assertEquals(lib.typeText(customer), 'ref CUSTOMERS');
  assertEquals([lib.mvText(customer), lib.mvText(tags), lib.mvText(orders.singles[2])], ['<1>', '<2,1>', '<->']);
  assertEquals(lib.flagMarks(customer), ['checked']);
  assertEquals(lib.flagMarks(model.files.get('CUSTOMERS').singles[1]), ['sensitive']);
  const lines = orders.groups[0];
  assertEquals([lib.levelOf(lines), lib.badgeText(lines)], ['warning', 'warning']);
  assertEquals([lib.levelOf({ health: null }), lib.badgeText({ health: null })], ['ok', '']);
  const words = lib.healthText(lines);
  assert(words.includes('record o7 holds 14 rows') && words.includes('at most 14') && words.includes('40 rows were added') && words.includes('2 writes were refused as stale') && words.includes('move this group'), words);
  assertEquals(lib.groupSummary(lines), 'typically 3 rows, at most 14');
  assertEquals(lib.groupSummary({ health: null }), 'no record has rows yet');
  assertEquals(lib.invalidText(lines.columns[1]), '3 invalid');
});

Deno.test('geometry: a card is as tall as its rows, a group is a table inside it, the sample record makes room', () => {
  const g = lib.geometry(model.files.get('ORDERS'));
  const G = lib.GEOM;
  assertEquals(lib.rowKeys(model.files.get('ORDERS')), ['id', 'f:CUSTOMER', 'f:TAGS', 'f:TOTAL', 'g:LINES', 'c:LINES.PRODUCT', 'c:LINES.QTY', 'c:LINES.COST']);
  assert(g.w >= 3 * G.colW + 2 * G.pad, `the card is as wide as the group's columns: ${g.w}`);
  assert(g.rowY['f:CUSTOMER'] > g.rowY.id && g.rowY['g:LINES'] > g.rowY['f:TOTAL'] && g.rowY['c:LINES.QTY'] > g.rowY['g:LINES']);
  assertEquals(g.colX['LINES.QTY'] - g.colX['LINES.PRODUCT'], G.colW);
  const withSample = lib.geometry(model.files.get('ORDERS'), { sample: true });
  assertEquals(withSample.h - g.h, G.sampleRows * G.row);
  // the file that is used by a ref lists it at its foot
  const customers = lib.geometry(model.files.get('CUSTOMERS'));
  assertEquals(customers.h, G.head + 3 * G.row + G.pad + 1 * G.row);
});

Deno.test('edges leave the field\'s row or the group column, end in a many mark for a list of ids, and a ref to a hidden file is counted, not drawn', () => {
  const all = lib.edgesOf(model, ['CUSTOMERS', 'ORDERS', 'PRODUCTS']);
  assertEquals(all.edges.map((e) => [e.id, e.key, e.to, e.many]), [['ORDERS.CUSTOMER', 'f:CUSTOMER', 'CUSTOMERS', false], ['ORDERS.PRODUCT', 'c:LINES.PRODUCT', 'PRODUCTS', true]]);
  assertEquals(all.hidden, 0);
  const some = lib.edgesOf(model, ['ORDERS', 'CUSTOMERS']);
  assertEquals([some.edges.length, some.hidden], [1, 1]);
  const geoms = Object.fromEntries(['CUSTOMERS', 'ORDERS'].map((n) => [n, lib.geometry(model.files.get(n))]));
  const pos = { ORDERS: { x: 0, y: 0 }, CUSTOMERS: { x: 400, y: 100 } };
  const p = lib.edgePath(some.edges[0], pos, geoms);
  assert(p.d.startsWith(`M ${geoms.ORDERS.w} ${geoms.ORDERS.rowY['f:CUSTOMER']} C`), p.d);
  assertEquals([p.tx, p.ty], [400, 100 + lib.GEOM.head / 2]);
  assertEquals(lib.edgePath(some.edges[0], {}, geoms), null);
});

Deno.test('the formula lines: from the formula\'s row to the rows it reads, and none for a field it does not find', () => {
  const orders = model.files.get('ORDERS');
  const g = lib.geometry(orders);
  const paths = lib.formulaPaths(orders, g, { x: 10, y: 20 });
  const cost = paths.find((p) => p.formula === 'COST');
  assertEquals(cost.inputs.map((i) => i.name), ['QTY']);
  assertEquals([cost.inputs[0].y1, cost.inputs[0].y2], [20 + g.rowY['c:LINES.COST'], 20 + g.rowY['c:LINES.QTY']]);
  assertEquals(paths.find((p) => p.formula === 'TOTAL').inputs, []);
  assertEquals(orders.singles[2].computed.error, 'no such field');
});

Deno.test('the layout: dagre puts what refers on the left, the person\'s saved place wins, and the view fits the box', () => {
  const names = ['CUSTOMERS', 'ORDERS', 'PRODUCTS'];
  const geoms = Object.fromEntries(names.map((n) => [n, lib.geometry(model.files.get(n))]));
  const pos = lib.layoutCards(diagram.dagre, model, names, geoms, null);
  assert(pos.ORDERS.x < pos.CUSTOMERS.x && pos.ORDERS.x < pos.PRODUCTS.x, JSON.stringify(pos));
  for (const n of names) assert(Number.isInteger(pos[n].x) && Number.isInteger(pos[n].y), n);
  const kept = lib.layoutCards(diagram.dagre, model, names, geoms, { ORDERS: { x: 5, y: 7 } });
  assertEquals(kept.ORDERS, { x: 5, y: 7 });
  const box = lib.bounds(pos, geoms);
  assert(box.w > 0 && box.h > 0);
  const v = lib.fitView(box, 800, 400);
  assert(v.k > 0 && v.k <= 2);
  assert(Math.abs((box.x + box.w / 2) * v.k + v.x - 400) < 1e-6, 'centred across');
  assertEquals(lib.zoomStep(1, '+') > 1 && lib.zoomStep(1, '-') < 1 && lib.zoomStep(1, 'x') === 1, true);
  assertEquals(lib.zoomStep(8, '+'), 8);
});

Deno.test('a big catalog: at most 60 cards, grow by refs either way, the shortest path, search, a starting dozen', () => {
  assertEquals(lib.neighbours(model, 'ORDERS', 'out').sort(), ['CUSTOMERS', 'PRODUCTS']);
  assertEquals(lib.neighbours(model, 'CUSTOMERS', 'in'), ['ORDERS']);
  assertEquals(lib.neighbours(model, 'CUSTOMERS', 'out'), []);
  const grown = lib.grow(model, ['CUSTOMERS'], 'CUSTOMERS', 'in');
  assertEquals(grown, { names: ['CUSTOMERS', 'ORDERS'], cut: 0 });
  assertEquals(lib.findPath(model, 'CUSTOMERS', 'PRODUCTS'), ['CUSTOMERS', 'ORDERS', 'PRODUCTS']);
  assertEquals(lib.findPath(model, 'ORDERS', 'ORDERS'), ['ORDERS']);
  assertEquals(lib.findPath(model, 'CUSTOMERS', 'ISLAND'), null);
  assertEquals(lib.findPath(model, 'CUSTOMERS', 'NOPE'), null);
  const many = Array.from({ length: 75 }, (_, i) => `F${i}`);
  const cut = lib.limitCards(many.concat(['F1']));
  assertEquals([cut.names.length, cut.cut, lib.MAX_CARDS], [60, 15, 60]);
  assertEquals(lib.searchFiles(model, 'order'), ['ORDERS']);
  assertEquals(lib.searchFiles(model, 'title'), ['PRODUCTS']);
  assertEquals(lib.searchFiles(model, 'customers')[0], 'CUSTOMERS');
  assertEquals(lib.searchFiles(model, ''), []);
  assertEquals(lib.startingSet(model), lib.fileNames(model));
  const wide = { files: new Map(Array.from({ length: 30 }, (_, i) => [`A${i}`, { name: `A${i}`, refs: [], usedBy: [] }])) };
  assertEquals(lib.startingSet(wide).length, 12);
});

Deno.test('the keyboard: arrows walk the rows and stop at the ends, Shift with an arrow moves the card', () => {
  assertEquals([lib.moveRow(5, 0, 'ArrowDown'), lib.moveRow(5, 4, 'ArrowDown'), lib.moveRow(5, 0, 'ArrowUp'), lib.moveRow(5, 2, 'Home'), lib.moveRow(5, 2, 'End'), lib.moveRow(5, 2, 'x')], [1, 4, 0, 0, 4, 2]);
  assertEquals(lib.nudge('ArrowLeft'), { dx: -12, dy: 0 });
  assertEquals(lib.nudge('ArrowDown'), { dx: 0, dy: 12 });
  assertEquals(lib.nudge('a'), null);
});

Deno.test('the sample record never holds a sensitive value: a sensitive file, field, an encrypted one or a masked one show nothing', () => {
  const rec = { id: 'o1', fields: { CUSTOMER: 'c1', TAGS: ['a', 'b'], TOTAL: '9', LINES: [{ PRODUCT: ['p1'], QTY: '2', COST: '4' }, { PRODUCT: ['p2'], QTY: '1', COST: '2' }, { PRODUCT: ['p3'], QTY: '9', COST: '9' }] }, masked: [] };
  const s = lib.sampleValues(model.files.get('ORDERS'), rec);
  assertEquals([s['f:CUSTOMER'], s['f:TAGS']], ['c1', 'a, b']);
  assertEquals(s['c:LINES.QTY'], ['2', '1'], 'two sample rows');
  const hidden = lib.sampleValues(model.files.get('ORDERS'), { ...rec, masked: ['TAGS', 'QTY'] });
  assertEquals([hidden['f:TAGS'], hidden['c:LINES.QTY']], [null, null]);
  const cust = lib.sampleValues(model.files.get('CUSTOMERS'), { id: 'c1', fields: { NAME: 'Ann', SSN: '123-45-6789' }, masked: [] });
  assertEquals([cust['f:NAME'], cust['f:SSN']], ['Ann', null]);
  const island = { ...model.files.get('ISLAND'), singles: [{ name: 'X', flags: { sensitive: false, encrypted: false } }], groups: [] };
  assertEquals(lib.sampleValues(island, { fields: { X: 'secret value' } }), { 'f:X': null });
  assert(!JSON.stringify(cust).includes('123-45'), 'the value is not in the answer at all');
  assertEquals(lib.sampleValues(model.files.get('ORDERS'), null), {});
  assertEquals(lib.sampleValues(model.files.get('ORDERS'), { fields: { CUSTOMER: 'x'.repeat(60) } })['f:CUSTOMER'].length, 22);
});

Deno.test('the text view says what the picture says, and its Markdown is the same words', () => {
  const view = lib.textView(model, ['ORDERS', 'CUSTOMERS'], { mv: true });
  assertEquals(view.map((f) => f.name), ['ORDERS', 'CUSTOMERS']);
  const orders = view[0];
  assertEquals(orders.records, '12 records');
  assert(orders.lines.includes('id: ID (text)'));
  assert(orders.lines.some((l) => l.startsWith('CUSTOMER: ref CUSTOMERS') && l.includes('<1>')), orders.lines.join('|'));
  assert(orders.lines.includes('CUSTOMER refers to CUSTOMERS (one; seen from CUSTOMERS: ORDERS_PLACED)'));
  assertEquals(orders.groups[0].title, 'group LINES, warning');
  assert(orders.groups[0].lines.includes('typically 3 rows, at most 14'));
  assert(orders.groups[0].lines.some((l) => l.startsWith('COST:') && l.includes('worked out when read')));
  assert(orders.lines.some((l) => l.includes('broken: no such field')));
  assert(view[1].lines.includes('used by ORDERS.CUSTOMER'));
  assertEquals(view[1].records, '50 records (health read 5)');
  const md = lib.textMarkdown(model, ['ORDERS', 'ISLAND'], {});
  assert(md.startsWith('## ORDERS\n\n') && md.includes('- id: ID (text)') && md.includes('## ISLAND (sensitive)'), md);
  assert(md.includes('- group LINES, warning\n  - '), md);
});

Deno.test('the layout file: sorted, rounded, versioned; a bad one is nothing; the bundle keeps what the newest version holds', () => {
  const text = lib.layoutText({ ORDERS: { x: 10.4, y: 20.6 }, CUSTOMERS: { x: -5, y: 0 } }, { x: 3.2, y: 4.8, k: 1.5 });
  assertEquals(text, '{\n  "webmv": 1,\n  "cards": {\n    "CUSTOMERS": {\n      "x": -5,\n      "y": 0\n    },\n    "ORDERS": {\n      "x": 10,\n      "y": 21\n    }\n  },\n  "view": {\n    "x": 3,\n    "y": 5,\n    "zoom": 150\n  }\n}\n');
  assertEquals(lib.parseLayout(text), { cards: { CUSTOMERS: { x: -5, y: 0 }, ORDERS: { x: 10, y: 21 } }, view: { x: 3, y: 5, k: 1.5 } });
  assertEquals(lib.parseLayout('nonsense'), null);
  assertEquals(lib.parseLayout('{"webmv":2,"cards":{}}'), null);
  assertEquals(lib.parseLayout('{"webmv":1,"cards":{"A":{"x":"a","y":1},"B":{"x":1,"y":2}}}').cards, { B: { x: 1, y: 2 } });
  assertEquals(lib.layoutPath(), 'files/layout.diagram.json');
  const b = lib.bundleWithLayout({ programs: [{ name: 'hello', source: 'return' }], files: [{ path: 'forms/a.form.json', text: '{}' }, { path: 'files/layout.diagram.json', text: 'old' }] }, 'new');
  assertEquals(b, { programs: { hello: 'return' }, files: { 'forms/a.form.json': '{}', 'files/layout.diagram.json': 'new' } });
  assertEquals(lib.bundleWithLayout(null, 'x'), { programs: {}, files: { 'files/layout.diagram.json': 'x' } });
});

Deno.test('the exported SVG is one file that refers to nothing outside itself and carries its own style', () => {
  const svg = lib.svgDocument('<g class="dm-card-g"><text class="dm-text">A &amp; B</text></g>', { x: 0, y: 0, w: 100, h: 50 }, 'Data model <x>');
  assert(svg.startsWith('<?xml') && svg.includes('viewBox="0 0 100 50"') && svg.includes('<style>') && svg.includes('Data model &lt;x&gt;'));
  assert(!/href=|src=|url\(|@import|<script|xlink/.test(svg), svg);
  assert(lib.EXPORT_CSS.includes('.dm-card') && !/url\(|@import/.test(lib.EXPORT_CSS));
});
