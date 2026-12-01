// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The pure half of the generated forms, over a resolved form of the shape GET /db/{db}/apps/{app} gives.

import { assert, assertEquals } from './assert.js';
import * as rules from '../../src/rules.js';
import {
  blankValues, cellText, changedFields, conflictRows, controlKind, groupLines, isEditable, layout, listColumns, listFilters, listQuery, lookupOptions,
  missingRequired, nextSort, ruleStates, savedIso, savedLine, setGroupLines, valuesOf,
} from '../../assets/formlib.js';

const f = (id, key, extra = {}) => ({ id: String(id), key, name: key.toUpperCase(), label: key, type: 'text', shape: 'single', hidden: false, readonly: false, writable: true, required: false, allowed: [], path: [], masked: false, ...extra });

const FORM = {
  name: 'orders', title: 'Orders', capabilities: { read: true, create: true, update: true, delete: false },
  fields: [
    f(1, 'customer', { type: 'ref' }), f(2, 'status'), f(3, 'qty', { type: 'integer' }), f(4, 'paid', { type: 'boolean' }),
    f(5, 'owner', { hidden: true }), f(6, 'note'), f(7, 'secret', { masked: true }), f(8, 'item', { shape: 'multi', group: 'lines' }),
    f(9, 'lqty', { type: 'integer', shape: 'multi', group: 'lines' }), f(10, 'tags', { shape: 'multi' }), f('1.1', 'customer.name', { key: 'customer.name', path: ['customer'], readonly: true, writable: false }),
  ],
  sections: [{ title: 'Order', fields: ['1', '2', '3', '4', '5', '6', '7', '8', '9', '10', '1.1'] }],
  groups: [{ name: 'lines', members: ['8', '9'] }],
  defaults: { status: 'open' },
  // each rule carries the tree the server froze from its `when` (paid = TRUE, status = 'rush', status = 'closed')
  rules: [
    { when: 'paid = TRUE', tree: { t: 'cmp', op: 'eq', l: { k: 'field', v: 'paid' }, r: { k: 'bool', v: true } }, then: 'readonly', fields: ['qty'] },
    { when: "status = 'rush'", tree: { t: 'cmp', op: 'eq', l: { k: 'field', v: 'status' }, r: { k: 'str', v: 'rush' } }, then: 'require', fields: ['note'] },
    { when: "status = 'closed'", tree: { t: 'cmp', op: 'eq', l: { k: 'field', v: 'status' }, r: { k: 'str', v: 'closed' } }, then: 'hide', fields: ['note'] },
  ],
  list: { columns: ['status', 'qty', 'nosuch'], filters: ['status', 'secret'] },
};

Deno.test('the layout puts a group once, where its first member is, and leaves hidden fields out', () => {
  const [b] = layout(FORM);
  assertEquals(b.title, 'Order');
  const kinds = b.items.map((i) => (i.kind === 'group' ? 'group:' + i.name : i.field.key));
  assertEquals(kinds, ['customer', 'status', 'qty', 'paid', 'note', 'secret', 'group:lines', 'tags', 'customer.name']);
  assertEquals(b.items.find((i) => i.kind === 'group').fields.map((m) => m.key), ['item', 'lqty']);
});

Deno.test('sections and groups name fields by id: a field left out of the answer shifts nothing', () => {
  // the person may not read the field reached through a ref: it is absent, and the others keep their place
  const fields = FORM.fields.filter((x) => x.id !== '1.1' && x.id !== '2');
  const form = { ...FORM, fields, sections: [{ title: 'A', fields: ['3', '1'] }, { title: 'B', fields: ['2', '1.1', '10'] }] };
  const blocks = layout(form);
  assertEquals(blocks.map((b) => [b.title, b.items.map((i) => i.field.key)]), [['A', ['qty', 'customer']], ['B', ['tags']]]);
  // a group's members are found by id, in the group's own order
  const swapped = { ...FORM, groups: [{ name: 'lines', members: ['9', '8'] }] };
  assertEquals(layout(swapped)[0].items.find((i) => i.kind === 'group').fields.map((m) => m.key), ['lqty', 'item']);
});

Deno.test('what the server calls writable, required and allowed is what the page uses', () => {
  const ro = f(20, 'locked', { writable: false });
  const req = f(21, 'must', { required: true });
  const sel = f(22, 'kind', { allowed: ['a', 'b'] });
  const form = { ...FORM, fields: [ro, req, sel], sections: [], groups: [], rules: [] };
  assertEquals(isEditable(ro), false);
  assertEquals(isEditable(req), true);
  assertEquals(isEditable(f('1.1', 'x.y', { path: ['x'], writable: true })), false, 'a field reached through a ref is never edited');
  assertEquals(controlKind(sel), 'select');
  const st = ruleStates(rules, form, { locked: '', must: '', kind: '' });
  assertEquals([st.locked.required, st.must.required, st.kind.required], [false, true, false]);
  assertEquals(missingRequired(form, { locked: '', must: '', kind: '' }, st).map((x) => x.key), ['must']);
  assertEquals(missingRequired(form, { locked: '', must: 'v', kind: '' }, ruleStates(rules, form, { must: 'v' })).length, 0);
  assertEquals(Object.keys(changedFields(form, { locked: 'a', must: 'm', kind: 'a' }, { locked: 'z', must: 'n', kind: 'b' }, null)), ['must', 'kind']);
});

Deno.test('the record says when and by whom it was last saved, in plain words, and nothing when the server does not know', () => {
  // the time is the viewer's own (a zone is given here so the test does not depend on the machine's)
  assertEquals(savedLine({ saved_at: '2026-11-23T10:15:30Z', saved_by: 'dev1' }, 'UTC'), 'Last saved 2026-11-23 10:15:30 UTC by dev1');
  assertEquals(savedLine({ saved_at: '2026-11-23T10:15:30Z', saved_by: null }, 'UTC'), 'Last saved 2026-11-23 10:15:30 UTC');
  assert(savedLine({ saved_at: '2026-11-23T10:15:30Z', saved_by: 'dev1' }, 'Asia/Tokyo').startsWith('Last saved 2026-11-23 19:15:30 '), savedLine({ saved_at: '2026-11-23T10:15:30Z' }, 'Asia/Tokyo'));
  assertEquals(savedLine({ saved_at: null, saved_by: null }), '');
  assertEquals(savedLine({}), '');
  assertEquals(savedLine(null), '');
  // a name is text, whatever it holds
  assertEquals(savedLine({ saved_at: '2026-11-23T10:15:30Z', saved_by: '<b>x</b>' }, 'UTC'), 'Last saved 2026-11-23 10:15:30 UTC by <b>x</b>');
  assertEquals(savedIso({ saved_at: '2026-11-23T10:15:30Z' }), '2026-11-23T10:15:30.000Z');
});

Deno.test('a form with no sections is one untitled block of every field', () => {
  const blocks = layout({ ...FORM, sections: [] });
  assertEquals(blocks.length, 1);
  assertEquals(blocks[0].title, null);
});

Deno.test('controls follow the type, the widget and the allowed values', () => {
  assertEquals(controlKind(f(1, 'a')), 'text');
  assertEquals(controlKind(f(1, 'a', { type: 'integer' })), 'number');
  assertEquals(controlKind(f(1, 'a', { type: 'number(2)' })), 'number');
  assertEquals(controlKind(f(1, 'a', { type: 'boolean' })), 'checkbox');
  assertEquals(controlKind(f(1, 'a', { type: 'date' })), 'date');
  assertEquals(controlKind(f(1, 'a', { type: 'ref' })), 'ref');
  assertEquals(controlKind(f(1, 'a', { widget: 'textarea' })), 'textarea');
  assertEquals(controlKind(f(1, 'a', { allowed: ['x', 'y'] })), 'select');
});

Deno.test('a blank record starts from the defaults; a record is read key by key', () => {
  const b = blankValues(FORM);
  assertEquals([b.status, b.qty, b.item, b.owner], ['open', '', [], '']);
  const v = valuesOf(FORM, { id: 'O1', fields: { status: 'rush', item: ['a', 'b'], lqty: ['1', '2'] } });
  assertEquals([v.status, v.item, v.tags], ['rush', ['a', 'b'], []]);
});

Deno.test('the rules say what is shown, required and read only, with require beating hide', () => {
  const v = (o) => ({ ...blankValues(FORM), ...o });
  assertEquals(ruleStates(rules, FORM, v({ paid: '1' })).qty.readonly, true, 'the stored form of a true boolean is 1');
  assertEquals(ruleStates(rules, FORM, v({ paid: '0' })).qty.readonly, false);
  assertEquals(ruleStates(rules, FORM, v({ status: 'rush' })).note.required, true);
  assertEquals(ruleStates(rules, FORM, v({ status: 'closed' })).note.shown, false);
  assertEquals(ruleStates(rules, FORM, v({ status: 'open' })).note.shown, true);
  assertEquals(ruleStates(rules, FORM, v({})).owner.shown, false, 'a hidden field stays hidden');
  assertEquals(ruleStates(rules, FORM, v({})).qty.readonly, false);
  assertEquals(ruleStates(rules, FORM, v({})).secret.shown, true);
  assertEquals(ruleStates(rules, FORM, v({})).qty.required, false);
});

Deno.test('a save sends only what changed: no untouched field, no hidden or read only one, no masked one', () => {
  const before = valuesOf(FORM, { id: 'O1', fields: { status: 'open', qty: '5', note: 'n', secret: '***', item: ['a'], lqty: ['1'], tags: ['t'] } });
  const now = JSON.parse(JSON.stringify(before));
  assertEquals(changedFields(FORM, before, now, ruleStates(rules, FORM, now)), {});
  now.status = 'rush';
  now.secret = 'new';
  now['customer.name'] = 'x';
  assertEquals(changedFields(FORM, before, now, ruleStates(rules, FORM, now)), { status: 'rush' });
  now.status = 'closed';
  now.note = 'changed while hidden';
  assertEquals(Object.keys(changedFields(FORM, before, now, ruleStates(rules, FORM, now))), ['status']);
});

Deno.test('a group that changed goes whole, with every column', () => {
  const before = valuesOf(FORM, { id: 'O1', fields: { item: ['a', 'b'], lqty: ['1', '2'] } });
  const now = JSON.parse(JSON.stringify(before));
  now.lqty[1] = '9';
  assertEquals(changedFields(FORM, before, now, null), { item: ['a', 'b'], lqty: ['1', '9'] });
  const lines = groupLines(FORM, 'lines', now);
  assertEquals(lines, [{ item: 'a', lqty: '1' }, { item: 'b', lqty: '9' }]);
  lines.push({ item: 'c' });
  setGroupLines(FORM, 'lines', now, lines);
  assertEquals([now.item, now.lqty], [['a', 'b', 'c'], ['1', '9', '']]);
});

Deno.test('the page reports a field a rule requires before the server does', () => {
  const v = { ...blankValues(FORM), status: 'rush' };
  assertEquals(missingRequired(FORM, v, ruleStates(rules, FORM, v)).map((x) => x.key), ['note']);
  v.note = 'x';
  assertEquals(missingRequired(FORM, v, ruleStates(rules, FORM, v)), []);
});

Deno.test('a list is queried only by visible, unmasked fields', () => {
  assertEquals(listColumns(FORM).map((c) => c.key), ['status', 'qty']);
  assertEquals(listFilters(FORM).map((c) => c.key), ['status']);
  const q = new URLSearchParams(listQuery(FORM, { q: 'bo b', sort: '-qty', filters: { status: 'open', secret: 'x', owner: 'y', nosuch: 'z' }, limit: 10 }));
  assertEquals([q.get('q'), q.get('sort'), q.get('filter.status'), q.get('limit')], ['bo b', '-qty', 'open', '10']);
  for (const k of ['filter.secret', 'filter.owner', 'filter.nosuch']) assert(!q.has(k), k);
  assert(!new URLSearchParams(listQuery(FORM, { sort: 'secret' })).has('sort'));
  assert(!new URLSearchParams(listQuery(FORM, { sort: 'owner' })).has('sort'));
  assertEquals(new URLSearchParams(listQuery(FORM, { next: 'after=O3&limit=25' })).get('after'), 'O3');
  assertEquals([nextSort('', 'qty'), nextSort('qty', 'qty'), nextSort('-qty', 'qty')], ['qty', '-qty', '']);
});

Deno.test('a conflict shows both versions field by field; a masked field stays masked', () => {
  const mine = valuesOf(FORM, { id: 'O1', fields: { status: 'mine', qty: '5', secret: '***' } });
  const theirs = valuesOf(FORM, { id: 'O1', fields: { status: 'theirs', qty: '5', secret: '***' } });
  assertEquals(conflictRows(FORM, mine, theirs).map((r) => [r.key, r.mine, r.theirs]), [['status', 'mine', 'theirs']]);
  theirs.secret = 'plain';
  assertEquals(conflictRows(FORM, mine, theirs).find((r) => r.key === 'secret').theirs, '***');
  assertEquals(cellText(['a', 'b'], false), 'a; b');
  assertEquals(cellText([['a', 'b'], ['c']], false), 'a / b; c');
  assertEquals(cellText(null, false), '');
});

Deno.test('a lookup gives ids with the target title only', () => {
  assertEquals(lookupOptions({ items: [{ id: 'C1', title: 'Acme' }, { id: 'C2', title: null }], next: null }), [{ id: 'C1', title: 'Acme' }, { id: 'C2', title: '' }]);
  assertEquals(lookupOptions(null), []);
});
