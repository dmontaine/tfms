// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// A form of controls (form/1, W2a): the tree the page makes of the flat, depth-first list the server resolves; the classes an anchor
// becomes; which field or group a control shows; and the drawing (sections, tabs with the arrow keys, columns, texts, buttons that
// are off when the form cannot do what they say, computed values) over the small fake DOM, markup in a label shown as text.

import { assert, assertEquals } from './assert.js';
import { El, everything, installFakeDom } from './fakedom.js';

installFakeDom();
const lib = await import('../../assets/formtree.js');

const f = (id, key, extra = {}) => ({ id: String(id), key, name: key.toUpperCase(), label: key, type: 'text', shape: 'single', hidden: false, readonly: false, writable: true, required: false, allowed: [], path: [], masked: false, ...extra });
const EVIL = '<img src=x onerror=alert(1)>';

const FORM = {
  name: 'orders', capabilities: { read: true, create: true, update: true, delete: false },
  fields: [f(2, 'status'), f(3, 'qty', { type: 'integer' }), f(5, 'note'), f(6, 'item', { shape: 'multi', group: 'LINES' }), f(7, 'lqty', { shape: 'multi', group: 'LINES' }), f(9, 'secret', { hidden: true }), f('1.1', 'customer.name', { path: ['CUSTOMER'] })],
  groups: [{ name: 'LINES', members: ['6', '7'] }],
  controls: [
    { id: 'main', kind: 'section', depth: 0, parent: null, label: EVIL },
    { id: 'status', kind: 'field', depth: 1, parent: 'main', bind: { field: '2' }, anchor: { tablet: 2, desktop: 2 } },
    { id: 'qty', kind: 'field', depth: 1, parent: 'main', bind: { field: '3' }, anchor: { desktop: 2, grow: true } },
    { id: 'hid', kind: 'field', depth: 1, parent: 'main', bind: { field: '9' } },
    { id: 'gone', kind: 'field', depth: 1, parent: 'main', bind: { field: '99' } },
    { id: 'cname', kind: 'field', depth: 1, parent: 'main', bind: { ref: '1.1' } },
    { id: 'intro', kind: 'text', depth: 1, parent: 'main', label: 'Fill in the order', anchor: { phone: 'hide' } },
    { id: 'tabs1', kind: 'tabs', depth: 0, parent: null },
    { id: 't_lines', kind: 'tab', depth: 1, parent: 'tabs1', label: 'Lines' },
    { id: 'lines', kind: 'table', depth: 2, parent: 't_lines', bind: { group: 'LINES', fields: ['6', '7'] } },
    { id: 'again', kind: 'field', depth: 2, parent: 't_lines', bind: { field: '7' } },
    { id: 't_more', kind: 'tab', depth: 1, parent: 'tabs1', label: 'More' },
    { id: 'cols', kind: 'columns', depth: 2, parent: 't_more', count: 3 },
    { id: 'note', kind: 'field', depth: 3, parent: 'cols', bind: { field: '5' } },
    { id: 'save', kind: 'button', depth: 0, parent: null, action: 'save' },
    { id: 'del', kind: 'button', depth: 0, parent: null, action: 'delete', label: 'Remove it' },
    { id: 'total', kind: 'computed', depth: 0, parent: null, label: 'Total' },
  ],
};

Deno.test('the flat depth-first list becomes a tree, in the list\'s order', () => {
  const roots = lib.controlTree(FORM.controls);
  assertEquals(roots.map((n) => n.control.id), ['main', 'tabs1', 'save', 'del', 'total']);
  assertEquals(roots[0].kids.map((n) => n.control.id), ['status', 'qty', 'hid', 'gone', 'cname', 'intro']);
  const tabs = roots[1];
  assertEquals(tabs.kids.map((n) => n.control.id), ['t_lines', 't_more']);
  assertEquals(tabs.kids[1].kids[0].kids.map((n) => n.control.id), ['note']);
  // a control whose container is not in the list is dropped with it
  assertEquals(lib.controlTree([{ id: 'x', kind: 'field', parent: 'nowhere' }]), []);
  assertEquals(lib.controlTree(undefined), []);
});

Deno.test('an anchor becomes the classes the stylesheet knows: a four-column grid, a phone that stacks or hides', () => {
  assertEquals(lib.anchorClasses(undefined), 'ctl anc-t-4 anc-d-4');
  assertEquals(lib.anchorClasses({}), 'ctl anc-t-4 anc-d-4');
  assertEquals(lib.anchorClasses({ tablet: 2 }), 'ctl anc-t-2 anc-d-2', 'a desktop with no word of its own takes the tablet\'s');
  assertEquals(lib.anchorClasses({ tablet: 2, desktop: 1, grow: true, phone: 'hide' }), 'ctl anc-t-2 anc-d-1 anc-grow anc-p-hide');
  assertEquals(lib.anchorClasses({ phone: 'full', desktop: 3 }), 'ctl anc-t-4 anc-d-3');
  assertEquals(lib.anchorClasses({ tablet: 9, desktop: 'x' }), 'ctl anc-t-4 anc-d-4', 'what is not 1 to 4 is ignored');
  assertEquals([lib.columnCount({ count: 3 }), lib.columnCount({}), lib.columnCount({ count: 9 })], [3, 2, 2]);
});

Deno.test('a control shows a field, a ref or a group; what is hidden or not in the answer shows nothing', () => {
  const c = (id) => FORM.controls.find((x) => x.id === id);
  assertEquals(lib.controlItem(FORM, c('status')).field.key, 'status');
  assertEquals(lib.controlItem(FORM, c('cname')).field.key, 'customer.name');
  assertEquals(lib.controlItem(FORM, c('hid')), null, 'a hidden field');
  assertEquals(lib.controlItem(FORM, c('gone')), null, 'a field the person may not read is not in the answer');
  assertEquals(lib.controlItem(FORM, c('intro')), null, 'a text is bound to nothing');
  const g = lib.controlItem(FORM, c('lines'));
  assertEquals([g.kind, g.name, g.fields.map((x) => x.key)], ['group', 'LINES', ['item', 'lqty']]);
  // a column of a group is the whole group, as in every form
  const col = lib.controlItem(FORM, c('again'));
  assertEquals([col.kind, col.name], ['group', 'LINES']);
});

Deno.test('a button says what it does in the form\'s words, or in the catalog\'s', () => {
  assertEquals(lib.buttonCaption({ action: 'save' }), 'Save');
  assertEquals(lib.buttonCaption({ action: 'next' }), 'Next record');
  assertEquals(lib.buttonCaption({ action: 'save', label: EVIL }), EVIL);
  assertEquals(lib.buttonCaption({ action: 'nonsense' }), '');
});

function drawn() {
  const seen = [];
  const host = {
    field: (fld) => { seen.push(`field ${fld.key}`); return new El('div'); },
    group: (item) => { seen.push(`group ${item.name}`); return new El('fieldset'); },
    action: (name) => (name === 'delete' ? null : () => seen.push(`ran ${name}`)),
  };
  const root = new El('div');
  root.append(...lib.renderControls(FORM, host));
  return { root, seen };
}

Deno.test('the controls are drawn in the list\'s order, each once, with the anchor classes on it', () => {
  const { root, seen } = drawn();
  const order = everything(root).filter((e) => e.getAttribute('data-control')).map((e) => e.getAttribute('data-control'));
  // depth-first: the DOM order is the keyboard order; the hidden, the unreadable and the repeated group show nothing
  assertEquals(order, ['main', 'status', 'qty', 'cname', 'intro', 'tabs1', 't_lines', 'lines', 't_more', 'cols', 'note', 'save', 'del', 'total']);
  assertEquals(seen, ['field status', 'field qty', 'field customer.name', 'group LINES', 'field note']);
  const byId = (id) => everything(root).find((e) => e.getAttribute('data-control') === id && e.getAttribute('data-kind') !== 'tab');
  assertEquals(byId('status').className, 'ctl anc-t-2 anc-d-2');
  assertEquals(byId('qty').className, 'ctl anc-t-4 anc-d-2 anc-grow');
  assertEquals(byId('intro').className.split(' ').includes('anc-p-hide'), true);
  assertEquals(byId('main').tagName, 'SECTION');
  assert(byId('cols').className.split(' ').includes('ctl-cols-3'), byId('cols').className);
});

Deno.test('a label that holds markup is text, never an element or an attribute', () => {
  const { root } = drawn();
  const tags = everything(root).map((e) => e.tagName);
  for (const bad of ['IMG', 'SCRIPT', 'IFRAME']) assert(!tags.includes(bad), `a ${bad} was made`);
  for (const e of everything(root)) for (const k of Object.keys(e.attrs)) assert(!k.startsWith('on'), `${e.tagName} has ${k}`);
  assert(root.texts().includes(EVIL), 'the section\'s heading shows as text');
});

Deno.test('tabs: a tab list with one chosen tab, the arrow keys, Home and End move along it, and only the chosen panel shows', () => {
  const { root } = drawn();
  const tablist = everything(root).find((e) => e.getAttribute('role') === 'tablist');
  assert(tablist, 'a tab list');
  const tabs = tablist.children;
  const panels = everything(root).filter((e) => e.getAttribute('role') === 'tabpanel');
  assertEquals(tabs.map((b) => b.texts().join('')), ['Lines', 'More']);
  assertEquals(tabs.map((b) => b.getAttribute('aria-selected')), ['true', 'false']);
  assertEquals(tabs.map((b) => b.getAttribute('tabindex')), ['0', '-1'], 'one tab stop');
  assertEquals(panels.map((p) => p.hidden), [false, true]);
  assertEquals(tabs[0].getAttribute('aria-controls'), panels[0].id);
  assertEquals(panels[1].getAttribute('aria-labelledby'), tabs[1].id);
  const key = (el, k) => { const e = el.fire('keydown', { key: k }); return e.defaultPrevented === true; };
  assert(key(tabs[0], 'ArrowRight'));
  assertEquals(tabs.map((b) => b.getAttribute('aria-selected')), ['false', 'true']);
  assertEquals(panels.map((p) => p.hidden), [true, false]);
  assert(key(tabs[1], 'ArrowRight'), 'the arrow stops at the end');
  assertEquals(tabs.map((b) => b.getAttribute('aria-selected')), ['false', 'true']);
  key(tabs[1], 'Home');
  assertEquals(tabs.map((b) => b.getAttribute('aria-selected')), ['true', 'false']);
  key(tabs[0], 'End');
  assertEquals(tabs.map((b) => b.getAttribute('aria-selected')), ['false', 'true']);
  assert(!key(tabs[1], 'a'), 'another key is left alone');
  tabs[0].fire('click');
  assertEquals(panels.map((p) => p.hidden), [false, true]);
});

Deno.test('a button runs its action, and is off where the form cannot do it', () => {
  const { root, seen } = drawn();
  const buttons = everything(root).filter((e) => e.tagName === 'BUTTON' && e.getAttribute('data-action'));
  assertEquals(buttons.map((b) => [b.getAttribute('data-action'), b.texts().join(''), b.disabled]), [['save', 'Save', false], ['delete', 'Remove it', true]]);
  buttons[0].fire('click');
  assertEquals(seen[seen.length - 1], 'ran save');
  // a computed value is a display with no value until an event or a formula gives it one
  const computed = everything(root).find((e) => e.getAttribute('data-control') === 'total');
  assertEquals(computed.texts().join(''), 'Total');
  assert(computed.className.split(' ').includes('ctl-computed'));
});
