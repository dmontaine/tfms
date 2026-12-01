// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The V1 shapes the console reads and writes: the session (`role`, `expires_at`), lists (`items`, `next`,
// followed by `cursor`), a problem (a closed switch named, the request's `instance` as a reference), and
// the developer's record pages - fields BY NAME with `masked` and `invalid`, a PATCH of only what changed
// with `If-Match`, the positional form (`?view=raw`) only for a file with no described fields.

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

const api = await import('../../assets/api.js');
const { problemText } = await import('../../assets/dom.js');
const records = await import('../../assets/records.js');

const byId = (root, id) => root.all().find((e) => e.attrs.id === id);
const tick = async () => { for (let i = 0; i < 8; i++) await Promise.resolve(); };

// ---- the session and the lists ------------------------------------------------------------------------------

Deno.test('the session says its role and when admin mode ends, as an RFC 3339 time', () => {
  api.applySession({ state: 'active', user: 'root', role: 'admin', admin_password_set: true, elevated: true, expires_at: new Date(Date.now() + 90_000).toISOString(), csrf: 'c', language: null, locale: null });
  assertEquals([api.session.role, api.isAdmin(), api.isElevated()], ['admin', true, true]);
  assert(api.secondsLeft() > 80 && api.secondsLeft() <= 90, `${api.secondsLeft()}`);
  api.applySession({ state: 'active', user: 'ann', role: 'none', admin_password_set: false, elevated: false, expires_at: null, csrf: 'c' });
  assertEquals([api.session.role, api.isAdmin(), api.secondsLeft()], ['none', false, 0]);
});

Deno.test('a whole list follows `next` by `cursor` at the largest page size, and a failed page is the failure', async () => {
  const seen = [];
  globalThis.fetch = (url) => {
    seen.push(String(url));
    const u = new URL(String(url), 'http://x');
    const page = u.searchParams.get('cursor');
    const body = page === null ? { items: [{ name: 'a' }, { name: 'b' }], next: 'c1' } : page === 'c1' ? { items: [{ name: 'c' }], next: null } : null;
    return Promise.resolve(new Response(JSON.stringify(body), { status: 200 }));
  };
  const r = await api.listAll('/dbs?x=1');
  assertEquals(r.data.items.map((x) => x.name), ['a', 'b', 'c']);
  assertEquals(r.data.next, null);
  assertEquals(seen, ['/api/v1/dbs?x=1&page_size=1000', '/api/v1/dbs?x=1&page_size=1000&cursor=c1']);
  globalThis.fetch = () => Promise.resolve(new Response(JSON.stringify({ code: 'request.invalid', detail: 'No.' }), { status: 400 }));
  const bad = await api.listAll('/dbs');
  assertEquals([bad.ok, bad.status], [false, 400]);
});

Deno.test('a problem names the closed switch, and carries the request id for support', () => {
  const gate = problemText({ ok: false, status: 403, data: { code: 'permission.denied', reason: 'gate', gate: 'apps_enabled', detail: 'Apps are off.', instance: 'req_0123456789abcdef' } });
  assert(gate.includes('Applications in this database is switched off'), gate);
  assert(gate.includes('req_0123456789abcdef'), gate);
  const denied = problemText({ ok: false, status: 403, data: { code: 'permission.denied', reason: 'grant', detail: 'You may not update this file. Ask an administrator for the update right.' } });
  assert(denied.startsWith('You may not update this file.'), denied);
  assert(!denied.includes('reference'), 'no id, no reference');
});

// ---- the record pages ---------------------------------------------------------------------------------------

const calls = [];
function serve(routes) {
  calls.length = 0;
  globalThis.fetch = (url, opts = {}) => {
    const method = opts.method || 'GET';
    calls.push({ url: String(url), method, headers: opts.headers || {}, body: opts.body });
    const path = String(url).replace('/api/v1', '');
    for (const [k, v] of Object.entries(routes)) {
      const [m, p] = k.includes(' ') ? k.split(' ') : ['GET', k];
      if (m === method && (path === p || path.startsWith(p + '?'))) {
        const [status, data, headers] = typeof v === 'function' ? v(opts) : [200, v, {}];
        return Promise.resolve(new Response(JSON.stringify(data), { status, headers: headers || {} }));
      }
    }
    return Promise.resolve(new Response(JSON.stringify({ code: 'route.not_found', detail: `unexpected ${method} ${url}` }), { status: 404 }));
  };
}

const FILES = { items: [{ name: 'ORDERS', sensitive: false, encrypted: ['TAXID'], rights: ['read', 'create', 'update', 'delete'] }], next: null };
const REC = { id: 'O1', etag: '"e1"', fields: { CUSTOMER: 'C1', ODATE: null, STATUS: 'OPEN', TAXID: '***', TAGS: ['red', 'urgent'], LINES: [{ PRODUCT: 'pen', QTY: '2' }] }, masked: ['TAXID'], invalid: { ODATE: '11/12/26' } };
const asDeveloper = () => { api.session.roles = { main: 'developer' }; };

Deno.test('a record is shown by name: a masked field is locked, an invalid stored text is shown, a change is a PATCH of only what changed', async () => {
  asDeveloper();
  serve({
    '/dbs/main/files': FILES,
    '/dbs/main/files/ORDERS/records/O1': () => [200, REC, { ETag: '"e1"' }],
    'PATCH /dbs/main/files/ORDERS/records/O1': () => [200, { ...REC, etag: '"e2"', fields: { ...REC.fields, STATUS: 'SHIPPED' } }, { ETag: '"e2"' }],
  });
  const main = new El('main');
  await records.recordPage(main, 'main', 'ORDERS', 'O1');
  const fieldset = (name) => main.querySelectorAll('fieldset').find((f) => f.attrs['data-field'] === name);
  assertEquals(main.querySelectorAll('fieldset').map((f) => f.attrs['data-field']), ['CUSTOMER', 'ODATE', 'STATUS', 'TAXID', 'TAGS', 'LINES']);
  assert(fieldset('TAXID').querySelector('textarea').attrs.disabled !== undefined, 'a masked field is locked');
  assert(fieldset('STATUS').querySelector('textarea').attrs.disabled === undefined, 'an ordinary field is not');
  assert(fieldset('TAXID').texts().join('').includes('masked'));
  assert(fieldset('ODATE').texts().join('').includes('11/12/26'), 'the stored text that does not fit is shown');
  assertEquals(fieldset('ODATE').querySelector('textarea').value, '11/12/26');
  assertEquals(fieldset('TAGS').querySelectorAll('textarea').map((x) => x.value), ['red', 'urgent']);
  assertEquals(fieldset('LINES').querySelectorAll('input').map((x) => x.value), ['pen', '2']);
  // nothing changed: nothing is sent
  byId(main, 'save').fire('click');
  await tick();
  assertEquals(calls.filter((c) => c.method !== 'GET').length, 0);
  // one field changed: a PATCH of that field with the ETag that was read
  fieldset('STATUS').querySelector('textarea').fire('input', { target: { value: 'SHIPPED' } });
  byId(main, 'save').fire('click');
  await tick();
  const sent = calls.filter((c) => c.method !== 'GET');
  assertEquals(sent.length, 1);
  assertEquals(sent[0].method, 'PATCH');
  assertEquals(sent[0].headers['If-Match'], '"e1"');
  assertEquals(JSON.parse(sent[0].body), { fields: { STATUS: 'SHIPPED' } });
});

Deno.test('a new record of a described file starts from the catalog\'s names and is created whole', async () => {
  asDeveloper();
  serve({
    '/dbs/main/files': FILES,
    '/dbs/main/files/ORDERS/records': { items: [], next: null },
    '/dbs/main/catalog': { files: [{ name: 'ORDERS', fields: [
      { name: 'CUSTOMER', shape: 'single', position: 1 }, { name: 'TAGS', shape: 'multi', position: 2 },
      { name: 'PRODUCT', shape: 'multi', position: 3, group: 'LINES' }, { name: 'TOTAL', shape: 'single', position: 4, computed: true },
    ], groups: [{ name: 'LINES', members: ['PRODUCT'] }] }] },
    'POST /dbs/main/files/ORDERS/records': () => [201, { id: 'O9', etag: '"n"', fields: {}, masked: [], invalid: {} }, { ETag: '"n"' }],
  });
  const main = new El('main');
  await records.recordPage(main, 'main', 'ORDERS', null);
  assertEquals(main.querySelectorAll('fieldset').map((f) => f.attrs['data-field']), ['CUSTOMER', 'TAGS', 'LINES']);
  main.querySelectorAll('fieldset')[0].querySelector('textarea').fire('input', { target: { value: 'C7' } });
  byId(main, 'save').fire('click');
  await tick();
  const post = calls.find((c) => c.method === 'POST');
  assert(post && post.url.endsWith('/dbs/main/files/ORDERS/records'), JSON.stringify(calls));
  assertEquals(JSON.parse(post.body), { fields: { CUSTOMER: 'C7', TAGS: [], LINES: [] } });
  assertEquals(location.hash, '#/db/main/f/ORDERS/r/O9');
});

Deno.test('a file with no described fields is shown and written by position, the raw view, and says so', async () => {
  asDeveloper();
  const undescribed = () => [409, { code: 'file.undescribed', detail: 'Describe the fields first, or ask for the raw view with ?view=raw.' }];
  serve({
    '/dbs/main/files': { items: [{ name: 'OLD', sensitive: false, encrypted: [], rights: ['read', 'create', 'update', 'delete'] }], next: null },
    '/dbs/main/files/OLD/records/R1': (o) => [200, { id: 'R1', etag: '"r1"', fields: [[['x']], [['y']]], masked: [] }, { ETag: '"r1"' }],
    'PUT /dbs/main/files/OLD/records/R1': () => [200, { id: 'R1', etag: '"r2"', fields: [[['x']], [['z']]], masked: [] }, { ETag: '"r2"' }],
  });
  // the default view is refused with file.undescribed; the page asks again with ?view=raw
  const route = globalThis.fetch;
  globalThis.fetch = (url, opts) => (String(url).endsWith('/records/R1') && (opts && opts.method || 'GET') === 'GET' ? Promise.resolve(new Response(JSON.stringify(undescribed()[1]), { status: 409 })) : route(String(url).replace('?view=raw', ''), opts));
  const main = new El('main');
  await records.recordPage(main, 'main', 'OLD', 'R1');
  assert(byId(main, 'raw-note'), 'the page says the fields are shown by position');
  assertEquals(main.querySelectorAll('fieldset').length, 2);
  main.querySelectorAll('textarea')[1].fire('input', { target: { value: 'z' } });
  byId(main, 'save').fire('click');
  await tick();
  const put = calls.find((c) => c.method === 'PUT');
  assert(put, 'a PUT was made');
  assertEquals(put.headers['If-Match'], '"r1"');
  assertEquals(JSON.parse(put.body), { fields: [[['x']], [['z']]] });
});

Deno.test('the record list pages by cursor and shows the first field by name', async () => {
  asDeveloper();
  serve({
    '/dbs/main/files': FILES,
    '/dbs/main/files/ORDERS/records': { items: [REC, { ...REC, id: 'O2', fields: { CUSTOMER: 'C2' }, masked: [], invalid: {} }], next: 'k:O2' },
  });
  const main = new El('main');
  await records.recordsPage(main, 'main', 'ORDERS', new URLSearchParams('prefix=O'));
  const list = calls.find((c) => c.url.includes('/records?'));
  assert(list.url.includes('page_size=25') && list.url.includes('prefix=O'), list.url);
  assert(!list.url.includes('limit=') && !list.url.includes('after='), list.url);
  const next = byId(main, 'next-page');
  assert(next && next.attrs.href.includes('cursor=k%3AO2') && next.attrs.href.includes('prefix=O'), next && next.attrs.href);
  assert(byId(main, 'new-record'), 'a person with the create right may start a record');
  assertEquals(main.querySelectorAll('tr').map((r) => r.texts().join('|')).slice(1), ['O1|C1|TAXID', 'O2|C2|']);
});

Deno.test('what a PATCH sends: the fields that differ, never a masked one; a blank record has [] for lists and groups', () => {
  assertEquals(records.patchOf({ A: '1', B: ['x'], C: 'k' }, { A: '2', B: ['x'], C: 'k' }, []), { A: '2' });
  assertEquals(records.patchOf({ A: '1', T: '***' }, { A: '1', T: 'changed' }, ['T']), {});
  assertEquals(records.patchOf({ L: [{ P: 'a' }] }, { L: [{ P: 'a' }, { P: 'b' }] }, []), { L: [{ P: 'a' }, { P: 'b' }] });
  assertEquals(records.differing({ A: 1, B: 2 }, { A: 1, C: 3 }), ['B', 'C']);
  assertEquals(records.blankFields(null), {});
  assertEquals(records.preview({ NAME: 'Ann', X: 'y' }), 'Ann');
  assertEquals(records.preview([[['raw']], [['y']]]), 'raw');
  assertEquals(records.preview({ L: [{ P: 'pen', Q: '2' }] }), 'pen / 2');
  assertEquals(records.preview({ A: 'x'.repeat(70) }).length, 60);
  assert(records.validNamed({ A: '' }) && !records.validNamed([]) && !records.validNamed(null));
  assert(records.validFields([[['a']]]) && !records.validFields({ A: 'x' }));
});
