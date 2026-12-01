// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The form renderer, run for real (forms.js, dom.js, actionui.js, api.js) over a small fake DOM: a
// field label, help text, value or option that holds markup must come out as TEXT NODES, never as an
// element or an attribute that could run.  forms.js imports ./rules.js; the runner maps that to
// src/rules.js with an import map.

import { assert, assertEquals } from './assert.js';

// ---- a fake DOM: just what the pages touch ---------------------------------------------------------------

globalThis.Node = class Node {};
class TextNode extends Node {
  constructor(t) { super(); this.nodeType = 3; this.data = String(t); }
  get textContent() { return this.data; }
}
class El extends Node {
  constructor(tag) {
    super();
    this.nodeType = 1;
    this.tagName = tag.toUpperCase();
    this.attrs = {};
    this.children = [];
    this.listeners = {};
    this.className = '';
    this.hidden = false;
    this.disabled = false;
    this.value = '';
    this.checked = false;
  }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  getAttribute(k) { return this.attrs[k] ?? null; }
  get id() { return this.attrs.id || ''; }
  set id(v) { this.attrs.id = v; }
  append(...n) { for (const x of n) { const node = typeof x === 'string' ? new TextNode(x) : x; this.children.push(node); } }
  replaceChildren(...n) { this.children = []; this.append(...n); }
  addEventListener(t, f) { (this.listeners[t] ||= []).push(f); }
  fire(t, ev = {}) { for (const f of this.listeners[t] || []) f({ target: this, currentTarget: this, preventDefault() {}, ...ev }); }
  all() { const out = []; const walk = (e) => { for (const c of e.children) { if (c.nodeType === 1) { out.push(c); walk(c); } } }; walk(this); return out; }
  texts() { const out = []; const walk = (e) => { for (const c of e.children) { if (c.nodeType === 3) out.push(c.data); else walk(c); } }; walk(this); return out; }
  querySelectorAll(sel) { const s = sel.split(',').map((x) => x.trim()); return this.all().filter((e) => s.some((x) => this.is(e, x))); }
  querySelector(sel) { return this.querySelectorAll(sel)[0] ?? null; }
  is(e, x) { return x.startsWith('.') ? e.className.split(' ').includes(x.slice(1)) : e.tagName.toLowerCase() === x; }
  matches(sel) { return sel.split(',').some((x) => this.is(this, x.trim())); }
  focus() {}
  remove() {}
  get isContentEditable() { return false; }
}
globalThis.document = {
  createElement: (t) => new El(t),
  createTextNode: (t) => new TextNode(t),
  getElementById: () => null,
  querySelector: () => null,
  addEventListener() {},
  body: new El('body'),
};
globalThis.location = { hash: '' };
globalThis.setTimeout = (f) => { f(); return 0; };

const { formEditPage } = await import('../../assets/forms.js');

const EVIL = '<script>alert(1)</script>';
const IMG = '<img src=x onerror=alert(2)>';

const field = (id, key, extra = {}) => ({ id: String(id), key, path: [], required: false, allowed: [], name: key.toUpperCase(), label: key, type: 'text', shape: 'single', hidden: false, readonly: false, writable: true, masked: false, ...extra });
const FORM = {
  name: 'orders', title: IMG, capabilities: { read: true, create: true, update: true, delete: true },
  fields: [field(1, 'status', { label: EVIL, help: IMG }), field(2, 'note', { label: 'Note' }), field(3, 'item', { shape: 'multi', group: 'lines', label: IMG }), field(4, 'lqty', { shape: 'multi', group: 'lines' }), field(5, 'tag', { shape: 'multi' }), field(6, 'pick', { allowed: [EVIL, 'b'] })],
  sections: [{ title: IMG, fields: ['1', '2', '3', '4', '5', '6'] }],
  groups: [{ name: 'lines', members: ['3', '4'] }],
  defaults: {}, rules: [], handlers: { load: false, save: false },
};

const calls = [];
function install(putAnswer) {
  globalThis.fetch = (url, opts = {}) => {
    calls.push({ url, method: opts.method, headers: opts.headers, body: opts.body });
    const json = (status, o, headers = {}) => Promise.resolve(new Response(JSON.stringify(o), { status, headers }));
    if (url.endsWith('/apps/sales')) return json(200, { name: 'sales', title: 'Sales', menu: [{ label: 'Orders', form: 'orders', resolved: FORM }] });
    if (opts.method === 'GET') return json(200, { id: 'O1', fields: { status: EVIL, note: IMG, item: [EVIL, 'b'], lqty: ['1', '2'], tag: [IMG], pick: EVIL }, masked: [], etag: '"e1"' }, { ETag: '"e1"' });
    return putAnswer();
  };
}

function everything(main) {
  return [main, ...main.all()];
}

Deno.test('markup in a label, a help text, a value or an option is text, never an element or an attribute', async () => {
  install(() => { throw new Error('no write expected'); });
  const main = new El('main');
  await formEditPage(main, 'main', 'sales', 'orders', 'O1');
  const tags = everything(main).map((e) => e.tagName);
  for (const bad of ['SCRIPT', 'IMG', 'IFRAME', 'SVG', 'OBJECT', 'STYLE', 'LINK']) assert(!tags.includes(bad), `a ${bad} element was made`);
  for (const e of everything(main)) {
    for (const k of Object.keys(e.attrs)) assert(!k.startsWith('on'), `${e.tagName} has the attribute ${k}`);
    for (const v of Object.values(e.attrs)) assert(!v.includes('<script') || e.tagName === 'OPTION', 'markup in an attribute: ' + v);
  }
  const texts = main.texts();
  assert(texts.includes(EVIL), 'the label shows as text');
  assert(texts.some((t) => t.includes(IMG)), 'the help text shows as text');
  assert(texts.includes(IMG), 'the section title shows as text');
  // The values are in the controls as strings (value properties), not parsed.
  const inputs = main.querySelectorAll('input');
  assert(inputs.some((i) => i.value === EVIL), 'a group cell holds the script text as a value');
  const options = main.querySelectorAll('option');
  assert(options.some((o) => o.texts().includes(EVIL)), 'an allowed value is an option whose text is the markup');
});

Deno.test('a save sends only the changed field (a PATCH), holding the markup as a plain string, with the keyed ETag', async () => {
  calls.length = 0;
  install(() => Promise.resolve(new Response(JSON.stringify({ id: 'O1', fields: { status: IMG } }), { status: 200, headers: { ETag: '"e2"' } })));
  const main = new El('main');
  await formEditPage(main, 'main', 'sales', 'orders', 'O1');
  const status = main.querySelectorAll('input').find((i) => i.attrs.id && main.querySelector('label') && i.value === EVIL && i.attrs.type === 'text' && i.attrs.id.startsWith('fld-'));
  status.fire('input', { target: { value: IMG } });
  main.querySelector('#save') ?? null;
  const save = main.all().find((e) => e.attrs.id === 'save');
  save.fire('click');
  await new Promise((r) => setTimeout(r, 0));
  await Promise.resolve();
  // a change of one field is a PATCH of that field with the ETag read, never a PUT that would empty the others
  assert(!calls.some((c) => c.method === 'PUT'), 'no PUT was made');
  const patch = calls.find((c) => c.method === 'PATCH');
  assert(patch, 'a PATCH was made');
  assert(patch.url.endsWith('/dbs/main/apps/sales/forms/orders/records/O1'), patch.url);
  assertEquals(patch.headers['If-Match'], '"e1"');
  assertEquals(JSON.parse(patch.body), { fields: { status: IMG } });
});

Deno.test('a conflict shows both versions as text', async () => {
  calls.length = 0;
  install(() => Promise.resolve(new Response(JSON.stringify({ code: 'record.conflict', detail: 'changed', current: { id: 'O1', fields: { status: 'theirs <b>x</b>', note: IMG, item: [EVIL, 'b'], lqty: ['1', '2'], tag: [IMG], pick: EVIL } }, etag: '"e9"' }), { status: 412 })));
  const main = new El('main');
  await formEditPage(main, 'main', 'sales', 'orders', 'O1');
  main.querySelectorAll('input').find((i) => i.value === EVIL && i.attrs.id?.startsWith('fld-')).fire('input', { target: { value: 'mine' } });
  main.all().find((e) => e.attrs.id === 'save').fire('click');
  for (let i = 0; i < 5; i++) await Promise.resolve();
  await new Promise((r) => setTimeout(r, 0));
  const table = main.all().find((e) => e.attrs.id === 'conflict-table');
  assert(table, 'the conflict table is shown');
  const cells = table.texts();
  assert(cells.includes('mine') && cells.includes('theirs <b>x</b>'), cells.join('|'));
  assert(!table.all().some((e) => e.tagName === 'B'), 'their markup did not become an element');
  assert(main.all().some((e) => e.attrs.id === 'keep-mine') && main.all().some((e) => e.attrs.id === 'take-theirs'));
});
