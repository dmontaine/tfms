// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The pure half of the form designer (W2b): ids, the moves of the working copy, the history, the palette, the keys, where a drop lands,
// the diff, diagnostics at their controls, fragments and the bundle a Save sends.

import { assert, assertEquals } from './assert.js';
import {
  canonicalText, controlsFromSections, designerAddress, isSensitive, sameFile,
  History, PALETTE_KINDS, allIds, allowedActions, bundleOf, canContain, changedPaths, diffCounts, dropAt, duplicateControl, formFromFile, formText, fragmentIds,
  hunks, idFrom, idProblem, insertAt, isPlaced, isUnchanged, keyAction, keyMove, lineDiff, locate, makeFragment, moveTo, newControl, normalizeAnchor, outline,
  paletteFor, placeDiagnostics, prettyLines, previewClasses, removeControl, runBetween, sampleValues, uniqueId, updateControl, usedBinds, walkTo,
} from '../../assets/formdesignlib.js';

const TREE = () => [
  { id: 'main', kind: 'section', label: 'Order', controls: [
    { id: 'status', kind: 'field', bind: { field: 'status' } },
    { id: 'qty', kind: 'field', bind: { field: 'qty' } },
  ] },
  { id: 'tabs1', kind: 'tabs', controls: [
    { id: 'tab_a', kind: 'tab', label: 'A', controls: [{ id: 'lines', kind: 'table', bind: { group: 'LINES' } }] },
    { id: 'tab_b', kind: 'tab', label: 'B', controls: [] },
  ] },
  { id: 'save', kind: 'button', label: 'Save', action: 'save' },
];
const ids = (controls) => outline(controls).map((r) => r.control.id);

Deno.test('ids are made from words, unique, and checked as typed', () => {
  assertEquals(idFrom('Ship to'), 'ship_to');
  assertEquals(idFrom('customer.name'), 'customer_name');
  assertEquals(idFrom('9lives'), 'c_9lives');
  assertEquals(idFrom(''), 'control');
  assertEquals(idFrom('x'.repeat(100)).length, 60);
  assertEquals(uniqueId('amount', new Set()), 'amount');
  assertEquals(uniqueId('amount', new Set(['amount'])), 'amount_2');
  assertEquals(uniqueId('amount', new Set(['amount', 'amount_2'])), 'amount_3');
  assertEquals(uniqueId('x'.repeat(60), new Set(['x'.repeat(60)])).length, 60);
  const t = TREE();
  assertEquals(idProblem('status', t, 'status'), null, 'the control may keep its own id');
  assertEquals(idProblem('qty', t, 'status'), 'fd.id.taken');
  assertEquals(idProblem('Bad Id', t, 'status'), 'fd.id.bad');
  assertEquals(idProblem('1st', t, 'status'), 'fd.id.bad');
  assertEquals(idProblem('a'.repeat(61), t, 'status'), 'fd.id.long');
  assertEquals([...allIds(t)].sort(), ['lines', 'main', 'qty', 'save', 'status', 'tab_a', 'tab_b', 'tabs1']);
});

Deno.test('what may sit inside what', () => {
  assert(canContain(null, 'field') && canContain(null, 'section') && !canContain(null, 'tab'));
  assert(canContain('tabs', 'tab') && !canContain('tabs', 'field'));
  assert(canContain('section', 'field') && canContain('columns', 'section') && canContain('tab', 'table') && !canContain('section', 'tab'));
  assert(!canContain('field', 'field') && !canContain('button', 'text'));
  assertEquals(PALETTE_KINDS, ['field', 'section', 'tabs', 'tab', 'columns', 'table', 'lookup', 'list_lookup', 'button', 'text', 'computed']);
});

Deno.test('insert, move, nest and remove give new lists and never touch the old one', () => {
  const t = TREE();
  const before = JSON.stringify(t);
  const added = insertAt(t, 'main', 1, { id: 'note', kind: 'field', bind: { field: 'note' } });
  assertEquals(ids(added), ['main', 'status', 'note', 'qty', 'tabs1', 'tab_a', 'lines', 'tab_b', 'save']);
  assertEquals(insertAt(t, 'tabs1', 0, { id: 'x', kind: 'field' }), null, 'tabs holds tabs only');
  assertEquals(insertAt(t, null, 0, { id: 'x', kind: 'tab' }), null, 'a tab is not at the top');
  assertEquals(insertAt(t, 'status', 0, { id: 'x', kind: 'field' }), null, 'a field holds nothing');
  assertEquals(insertAt(t, 'nope', 0, { id: 'x', kind: 'field' }), null);
  // a move to another parent keeps the control, its place is counted without it
  const moved = moveTo(t, 'qty', 'tab_b', 0);
  assertEquals(ids(moved), ['main', 'status', 'tabs1', 'tab_a', 'lines', 'tab_b', 'qty', 'save']);
  assertEquals(locate(moved, 'qty').parent.id, 'tab_b');
  assertEquals(ids(moveTo(t, 'save', null, 0)), ['save', 'main', 'status', 'qty', 'tabs1', 'tab_a', 'lines', 'tab_b']);
  assertEquals(moveTo(t, 'main', 'status', 0), null);
  assertEquals(moveTo(t, 'main', 'main', 0), null, 'not into itself');
  assertEquals(moveTo(t, 'main', 'qty', 0), null);
  assertEquals(moveTo(t, 'tab_a', 'main', 0), null, 'a tab only goes in tabs');
  assertEquals(ids(moveTo(t, 'tab_b', 'tabs1', 0)), ['main', 'status', 'qty', 'tabs1', 'tab_b', 'tab_a', 'lines', 'save']);
  assertEquals(ids(removeControl(t, 'main')), ['tabs1', 'tab_a', 'lines', 'tab_b', 'save']);
  assertEquals(removeControl(t, 'nope'), null);
  assertEquals(JSON.stringify(t), before);
});

Deno.test('the keyboard moves a control up, down, in and out', () => {
  const t = TREE();
  assertEquals(ids(keyMove(t, 'qty', 'up')), ['main', 'qty', 'status', 'tabs1', 'tab_a', 'lines', 'tab_b', 'save']);
  assertEquals(keyMove(t, 'status', 'up'), null);
  assertEquals(ids(keyMove(t, 'status', 'down')), ['main', 'qty', 'status', 'tabs1', 'tab_a', 'lines', 'tab_b', 'save']);
  assertEquals(keyMove(t, 'qty', 'down'), null);
  // in: the last child of the container above it
  const inned = keyMove(t, 'tabs1', 'in');
  assertEquals(ids(inned), ['main', 'status', 'qty', 'tabs1', 'tab_a', 'lines', 'tab_b', 'save']);
  assertEquals(locate(inned, 'tabs1').parent.id, 'main');
  assertEquals(keyMove(t, 'main', 'in'), null, 'nothing above the first');
  assertEquals(keyMove(t, 'save', 'in'), null, 'tabs does not take a button');
  const out = keyMove(t, 'qty', 'out');
  assertEquals(ids(out), ['main', 'status', 'qty', 'tabs1', 'tab_a', 'lines', 'tab_b', 'save']);
  assertEquals(locate(out, 'qty').parent, null);
  assertEquals(ids(out).indexOf('qty') > ids(out).indexOf('main'), true);
  assertEquals(keyMove(t, 'main', 'out'), null, 'already at the top');
  assertEquals(keyMove(t, 'lines', 'out'), null, 'tabs holds tabs only, so a table cannot step out of its tab');
});

Deno.test('a copy gets new ids all the way down, after the original', () => {
  const t = TREE();
  const r = duplicateControl(t, 'main');
  assertEquals(r.id, 'main_2');
  assertEquals(ids(r.controls), ['main', 'status', 'qty', 'main_2', 'status_2', 'qty_2', 'tabs1', 'tab_a', 'lines', 'tab_b', 'save']);
  assertEquals(new Set(ids(r.controls)).size, ids(r.controls).length);
  assertEquals(duplicateControl(t, 'nope'), null);
});

Deno.test('a property changes, a cleared one goes, and the id may be renamed', () => {
  const t = TREE();
  const a = updateControl(t, 'status', { label: 'State', help: 'Where it is' });
  assertEquals(locate(a, 'status').node.label, 'State');
  const b = updateControl(a, 'status', { label: '', help: undefined });
  assertEquals(locate(b, 'status').node.label, undefined);
  assertEquals(locate(b, 'status').node.help, undefined);
  assertEquals(ids(updateControl(t, 'qty', { id: 'quantity' })).includes('quantity'), true);
  assertEquals(normalizeAnchor({ phone: 'full', tablet: 2, desktop: '3', grow: false }), { tablet: 2, desktop: 3 });
  assertEquals(normalizeAnchor({ phone: 'hide', grow: true }), { phone: 'hide', grow: true });
  assertEquals(normalizeAnchor({ tablet: 9 }), undefined);
  assertEquals(allowedActions(['read']), ['cancel', 'next', 'previous']);
  assertEquals(allowedActions(['read', 'update']), ['save', 'cancel', 'next', 'previous']);
  assertEquals(allowedActions(['read', 'create', 'delete']), ['save', 'cancel', 'new', 'delete', 'next', 'previous']);
});

Deno.test('the history keeps the last hundred steps, undoes, redoes and forgets what was undone when something new happens', () => {
  const h = new History('0');
  assert(!h.canUndo && !h.canRedo);
  h.push('1', 'one');
  h.push('2', 'two');
  assertEquals(h.push('2', 'same'), false);
  assertEquals(h.undo(), '1');
  assertEquals(h.redoLabel, 'two');
  assertEquals(h.undoLabel, 'one');
  assertEquals(h.redo(), '2');
  h.undo();
  h.push('x', 'new');
  assert(!h.canRedo);
  assertEquals(h.list(), { labels: ['one', 'new'], at: 2 });
  const big = new History('s0');
  for (let i = 1; i <= 130; i += 1) big.push(`s${i}`, `n${i}`);
  assertEquals(big.list().labels.length, 100);
  let back = 0;
  while (big.canUndo) { big.undo(); back += 1; }
  assertEquals(back, 100);
  assertEquals(big.current, 's30', 'the first 30 steps are gone');
});

Deno.test('what each key does, and nothing while a text box has the focus except nothing', () => {
  const k = (key, more = {}) => keyAction({ key, ...more });
  assertEquals(k('ArrowUp', { altKey: true }), { act: 'move', dir: 'up' });
  assertEquals(k('ArrowDown', { altKey: true }), { act: 'move', dir: 'down' });
  assertEquals(k('ArrowRight', { altKey: true }), { act: 'move', dir: 'in' });
  assertEquals(k('ArrowLeft', { altKey: true }), { act: 'move', dir: 'out' });
  assertEquals(k('Enter'), { act: 'properties' });
  assertEquals(k('Delete'), { act: 'remove' });
  assertEquals(k('z', { ctrlKey: true }), { act: 'undo' });
  assertEquals(k('y', { ctrlKey: true }), { act: 'redo' });
  assertEquals(k('Z', { ctrlKey: true, shiftKey: true }), { act: 'redo' });
  assertEquals(k('d', { ctrlKey: true }), { act: 'duplicate' });
  assertEquals(k('ArrowDown'), { act: 'walk', dir: 'next' });
  assertEquals(k('ArrowDown', { shiftKey: true }), { act: 'extend', dir: 1 });
  assertEquals(k('a'), null);
  assertEquals(keyAction({ key: 'Delete' }, true), null);
  assertEquals(keyAction({ key: 'z', ctrlKey: true }, true), null, 'the text box keeps its own undo');
});

Deno.test('walking the outline', () => {
  const t = TREE();
  assertEquals(walkTo(t, 'main', 'next'), 'status');
  assertEquals(walkTo(t, 'status', 'previous'), 'main');
  assertEquals(walkTo(t, 'status', 'parent'), 'main');
  assertEquals(walkTo(t, 'main', 'child'), 'status');
  assertEquals(walkTo(t, 'save', 'next'), 'save');
  assertEquals(walkTo(t, 'save', 'first'), 'main');
  assertEquals(walkTo(t, 'nope', 'next'), 'main');
  assertEquals(walkTo([], 'x', 'next'), null);
  assertEquals(runBetween(t, 'status', 'qty'), ['status', 'qty']);
  assertEquals(runBetween(t, 'qty', 'status'), ['status', 'qty']);
  assertEquals(runBetween(t, 'status', 'save'), ['save'], 'not siblings: just the one');
});

Deno.test('a drop lands before, after or inside, as the kinds allow', () => {
  const t = TREE();
  const items = [
    { id: 'main', kind: 'section', parentId: null, rect: { x: 0, y: 0, w: 100, h: 100 } },
    { id: 'status', kind: 'field', parentId: 'main', rect: { x: 5, y: 20, w: 90, h: 30 } },
    { id: 'qty', kind: 'field', parentId: 'main', rect: { x: 5, y: 55, w: 90, h: 30 } },
    { id: 'tabs1', kind: 'tabs', parentId: null, rect: { x: 0, y: 110, w: 100, h: 60 } },
    { id: 'tab_a', kind: 'tab', parentId: 'tabs1', rect: { x: 5, y: 130, w: 90, h: 30 } },
    { id: 'save', kind: 'button', parentId: null, rect: { x: 0, y: 180, w: 100, h: 30 } },
  ];
  // the top half of a field: before it; the bottom half: after it
  assertEquals(dropAt(t, items, 50, 25, 'field'), { parentId: 'main', index: 0, target: 'status', where: 'before' });
  assertEquals(dropAt(t, items, 50, 45, 'field'), { parentId: 'main', index: 1, target: 'status', where: 'after' });
  // the middle of a container: inside, before the first child lower than the point
  assertEquals(dropAt(t, items, 50, 52, 'field').parentId, 'main');
  // the quarter at the top of a container: before the container
  assertEquals(dropAt(t, items, 50, 5, 'field'), { parentId: null, index: 0, target: 'main', where: 'before' });
  // below everything: the end of the form
  assertEquals(dropAt(t, items, 50, 400, 'field'), { parentId: null, index: 3, target: null, where: 'end' });
  // a field cannot go into tabs: it goes beside it
  const over = dropAt(t, items, 50, 140, 'field');
  assert(over && over.parentId !== 'tabs1', JSON.stringify(over));
  // a tab can: into tabs
  assertEquals(dropAt(t, items, 50, 118, 'tab').parentId, 'tabs1');
  // a tab has no place at the top, so below everything is no place
  assertEquals(dropAt(t, items, 50, 400, 'tab'), null);
  // moving a control down inside its own list counts it out of the list
  assertEquals(dropAt(t, items, 50, 80, 'field', 'status'), { parentId: 'main', index: 1, target: 'qty', where: 'after' });
  // a container never lands inside itself
  const self = dropAt(t, items, 50, 40, 'section', 'main');
  assert(self === null || self.parentId !== 'main', JSON.stringify(self));
});

Deno.test('the palette follows the catalog: fields first, a group once as a table, a ref as a read-only path, the target\'s fields beside it', () => {
  const catalog = { files: [
    { name: 'CUSTOMERS', fields: [{ name: 'NAME', type: 'text' }, { name: 'PHOTO', type: 'binary' }] },
    { name: 'ORDERS', groups: [{ name: 'LINES' }], fields: [
      { name: 'STATUS', type: 'text' }, { name: 'TAGS', type: 'text', shape: 'multi' },
      { name: 'CUSTOMER', type: 'ref', ref: { file: 'CUSTOMERS' } },
      { name: 'ITEM', type: 'text', shape: 'multi', group: 'LINES' }, { name: 'LQTY', type: 'integer', shape: 'multi', group: 'LINES' },
      { name: 'SCAN', type: 'binary' },
    ] },
  ] };
  const p = paletteFor(catalog.files[1], catalog);
  assertEquals(p.fields.map((x) => x.name), ['STATUS', 'TAGS']);
  assertEquals(p.fields[1].multi, true);
  assertEquals(p.groups, [{ kind: 'table', bind: { group: 'LINES' }, label: 'LINES', name: 'LINES' }]);
  assertEquals(p.refs.map((x) => x.name), ['CUSTOMER', 'CUSTOMER.NAME']);
  assertEquals(p.refs[0].bind, { ref: 'CUSTOMER' });
  assertEquals(p.refs[0].props, { readonly: true });
  assertEquals(paletteFor(null, catalog), { fields: [], groups: [], refs: [] });
  // a control made from an item: its id from the bind, then _2
  const taken = new Set();
  const a = newControl(p.fields[0], taken, ['read']);
  const b = newControl(p.fields[0], taken, ['read']);
  assertEquals([a.id, b.id], ['status', 'status_2']);
  assertEquals(newControl(p.refs[1], taken, []).id, 'customer_name');
  const tabs = newControl({ kind: 'tabs' }, taken, []);
  assertEquals(tabs.controls.length, 1);
  assertEquals(tabs.controls[0].kind, 'tab');
  assertEquals(newControl({ kind: 'columns' }, taken, []).count, 2);
  assertEquals(newControl({ kind: 'button' }, taken, ['read', 'update']).action, 'save');
  assertEquals(newControl({ kind: 'button' }, taken, ['read']).action, 'cancel');
  assertEquals(newControl({ kind: 'fragment', use: 'bar' }, taken, []).use, 'bar');
  // what is placed is marked
  const used = usedBinds([{ id: 's', kind: 'field', bind: { field: 'Status' } }, { id: 'l', kind: 'table', bind: { group: 'lines' } }]);
  assert(isPlaced(p.fields[0], used) && isPlaced(p.groups[0], used) && !isPlaced(p.fields[1], used));
  // New form: one control per field, a group once
  const form = formFromFile(catalog.files[1], catalog, 'Orders');
  assertEquals(form.file, 'ORDERS');
  assertEquals(form.title, 'Orders');
  assertEquals(form.controls.map((c) => `${c.kind}:${c.id}`), ['field:status', 'field:tags', 'table:lines']);
  assertEquals(form.allow, undefined, 'delivered closed: no more than read');
  assert(formText(form).endsWith('}\n'));
});

Deno.test('a form written with sections becomes controls: a titled section a section, a group once as a table, a path through a ref a ref bind', () => {
  const file = { name: 'ORDERS', fields: [{ name: 'STATUS' }, { name: 'ITEM', group: 'LINES' }, { name: 'LQTY', group: 'LINES' }] };
  const form = { webmv: 1, file: 'ORDERS', sections: [
    { title: 'Order', fields: ['status', { field: 'status', label: 'State' }, 'customer.name'] },
    { fields: ['item', 'lqty', { ref: 'customer.name', readonly: true }] },
  ] };
  const c = controlsFromSections(form, file);
  assertEquals(c.map((x) => `${x.kind}:${x.id}`), ['section:section', 'table:lines', 'field:customer_name_2']);
  assertEquals(c[0].label, 'Order');
  assertEquals(c[0].controls.map((x) => JSON.stringify(x.bind)), ['{"field":"status"}', '{"field":"status"}', '{"ref":"customer.name"}']);
  assertEquals(new Set(c[0].controls.map((x) => x.id)).size, 3, 'ids are unique');
  assertEquals(c[0].controls[1].label, 'State');
  assertEquals(c[2].props, { readonly: true });
});

Deno.test('the same file said another way is not a change; the bundle keeps the live text for it', () => {
  assertEquals(canonicalText('{"b":1,"a":{"d":2,"c":3}}'), canonicalText('{ "a": {"c":3, "d":2}, "b": 1 }'));
  assert(sameFile('{"a":1}', '{ "a" : 1 }') && !sameFile('{"a":1}', '{"a":2}') && !sameFile(undefined, '{}'));
  const live = { programs: [], files: [{ path: 'forms/a.form.json', text: '{"a":1,"b":2}' }] };
  const work = new Map([['forms/a.form.json', '{\n  "b": 2,\n  "a": 1\n}\n']]);
  assertEquals(changedPaths(live, work), []);
  assertEquals(bundleOf(live, work).files['forms/a.form.json'], '{"a":1,"b":2}');
  assertEquals(designerAddress('my db', 'a b', 'ORDERS'), '#/db/my%20db/project?node=form/a%20b&file=ORDERS');
  assertEquals(designerAddress('main', 'orders'), '#/db/main/project?node=form/orders');
});

Deno.test('the diff of a form file is a list of lines with their context', () => {
  const a = prettyLines('{"a":1,"b":[1,2],"c":{"d":3}}');
  const b = prettyLines('{"a":1,"b":[1,2,5],"c":{"d":3}}');
  const ops = lineDiff(a, b);
  assert(ops.some((o) => o.op === 'add' && o.text.includes('5')));
  assert(!ops.some((o) => o.op === 'del' && o.text.includes('"a"')));
  const shown = hunks(ops, 1);
  assert(shown.length < ops.length || ops.length < 8);
  assertEquals(lineDiff(['x'], ['x']), [{ op: 'same', text: 'x' }]);
  assertEquals(lineDiff([], ['x']), [{ op: 'add', text: 'x' }]);
  assertEquals(hunks(lineDiff(['1', '2', '3', '4', '5', '6', '7'], ['1', '2', '3', 'X', '5', '6', '7']), 1).map((o) => o.op), ['gap', 'same', 'del', 'add', 'same', 'gap']);
  assertEquals(prettyLines('not json'), ['not json']);
  assertEquals(diffCounts({ added: ['a'], removed: [], changed: ['b', 'c'] }), { added: 1, removed: 0, changed: 2 });
  assert(isUnchanged({ added: [], removed: [], changed: [] }) && isUnchanged(undefined) && !isUnchanged({ added: ['a'] }));
});

Deno.test('a diagnostic is placed at its control, a prefixed one at its placement, the rest are listed apart', () => {
  const t = [{ id: 'status', kind: 'field' }, { id: 'ship', kind: 'fragment', use: 'address' }];
  const p = placeDiagnostics([
    { code: 'a', control: 'status' }, { code: 'b', control: 'ship__street' }, { code: 'c', control: 'ghost' }, { code: 'd' }, { code: 'e', control: 'status' },
  ], t);
  assertEquals(p.byControl.get('status').map((d) => d.code), ['a', 'e']);
  assertEquals(p.byControl.get('ship').map((d) => d.code), ['b']);
  assertEquals(p.others.map((d) => d.code), ['c', 'd']);
});

Deno.test('"Make a fragment": a run of siblings or a section becomes a fragment and a placement takes its place', () => {
  const t = TREE();
  const r = makeFragment(t, ['main'], 'order_head', 'Head');
  assertEquals(ids(r.controls), ['order_head', 'tabs1', 'tab_a', 'lines', 'tab_b', 'save']);
  assertEquals(locate(r.controls, 'order_head').node, { id: 'order_head', kind: 'fragment', use: 'order_head' });
  assertEquals(r.fragment.title, 'Head');
  assertEquals(r.fragment.controls[0].id, 'main');
  assertEquals(fragmentIds(r.fragment), ['main', 'status', 'qty']);
  // a run of siblings, in any order
  const run = makeFragment(t, ['qty', 'status'], 'pair');
  assertEquals(ids(run.controls).slice(0, 2), ['main', 'pair']);
  assertEquals(run.fragment.controls.map((c) => c.id), ['status', 'qty']);
  // not siblings, not a run, nothing, a bad name, a fragment in it
  assertEquals(makeFragment(t, ['status', 'save'], 'x').problem, 'fd.frag.run');
  assertEquals(makeFragment(t, ['main', 'save'], 'x').problem, 'fd.frag.run');
  assertEquals(makeFragment(t, [], 'x').problem, 'fd.frag.none');
  assertEquals(makeFragment(t, ['main'], 'Bad Name').problem, 'fd.frag.bad_name');
  const placed = [{ id: 'sec', kind: 'section', controls: [{ id: 'p', kind: 'fragment', use: 'q' }] }];
  assertEquals(makeFragment(placed, ['sec'], 'z').problem, 'fd.frag.nested');
  // the placement's id never clashes with a control
  const clash = makeFragment([{ id: 'x', kind: 'section', controls: [] }, { id: 'y', kind: 'text', label: 'y' }], ['x'], 'y');
  assertEquals(clash.placementId, 'y_2');
});

Deno.test('a save sends every live program and file with the working copy over them; only what differs is changed', () => {
  const live = { programs: [{ name: 'p', source: 'subroutine p()\n' }], files: [{ path: 'forms/a.form.json', text: 'A' }, { path: 'apps/x.app.json', text: 'X' }] };
  const work = new Map([['forms/a.form.json', 'A2'], ['fragments/f.fragment.json', 'F']]);
  assertEquals(bundleOf(live, work), { programs: { p: 'subroutine p()\n' }, files: { 'forms/a.form.json': 'A2', 'apps/x.app.json': 'X', 'fragments/f.fragment.json': 'F' } });
  assertEquals(changedPaths(live, work), ['forms/a.form.json', 'fragments/f.fragment.json']);
  assertEquals(changedPaths(live, new Map([['forms/a.form.json', 'A']])), []);
  assertEquals(bundleOf(null, new Map()), { programs: {}, files: {} });
});

Deno.test('the preview\'s frame and its sample values: masked fields never show a value', () => {
  assertEquals(previewClasses('phone', 'dark'), 'fd-preview fd-pv-phone fd-scheme-dark');
  assertEquals(previewClasses('nonsense', 'x'), 'fd-preview fd-pv-desktop fd-scheme-light');
  const form = { fields: [
    { key: 'status', name: 'STATUS', type: 'text', shape: 'single' },
    { key: 'qty', name: 'QTY', type: 'integer', shape: 'single' },
    { key: 'dx', name: 'DX', type: 'text', shape: 'single', masked: true },
    { key: 'note', name: 'NOTE', type: 'text', shape: 'single' },
    { key: 'tags', name: 'TAGS', type: 'text', shape: 'multi' },
    { key: 'born', name: 'BORN', type: 'date', shape: 'single' },
  ] };
  const v = sampleValues(form, { fields: { STATUS: 'open', DX: 'secret', NOTE: 'x', TAGS: ['t1', 't2'] }, masked: ['NOTE'] });
  assertEquals(v.status, 'open');
  assertEquals(v.dx, '***');
  assertEquals(v.note, '***', 'a field the record lists as masked');
  assertEquals(v.tags, ['t1', 't2']);
  assertEquals(v.qty, '12', 'a made-up value where the record has none');
  assertEquals(v.born, '2026-01-15');
  assert(!JSON.stringify(sampleValues(form, { fields: { DX: 'secret' } })).includes('secret'));
  assertEquals(sampleValues(form, null).tags.length, 2);
  // what the catalog marks sensitive or encrypted is hidden whatever the record said, through refs too
  const catalog = { files: [
    { name: 'PAT', fields: [{ name: 'NAME' }, { name: 'DX', encrypted: true }, { name: 'DOC', ref: { file: 'DOCS' }, type: 'ref' }] },
    { name: 'DOCS', fields: [{ name: 'TITLE' }, { name: 'BODY', sensitive: true }] },
    { name: 'SECRETS', sensitive: true, fields: [{ name: 'X' }] },
  ] };
  const pat = catalog.files[0];
  assert(isSensitive({ name: 'DX' }, pat, catalog) && !isSensitive({ name: 'NAME' }, pat, catalog));
  assert(!isSensitive({ name: 'TITLE', path: ['DOC'] }, pat, catalog) && isSensitive({ name: 'BODY', path: ['DOC'] }, pat, catalog));
  assert(isSensitive({ name: 'X' }, catalog.files[2], catalog) && isSensitive({ name: 'NOPE' }, pat, catalog) && isSensitive({ name: 'A', path: ['GONE'] }, pat, catalog));
  const shown = sampleValues({ fields: [{ key: 'dx', name: 'DX', type: 'text', shape: 'single' }, { key: 'name', name: 'NAME', type: 'text', shape: 'single' }] }, { fields: { DX: 'secret', NAME: 'Pat' } }, (f) => isSensitive(f, pat, catalog));
  assertEquals([shown.dx, shown.name], ['***', 'Pat']);
});
