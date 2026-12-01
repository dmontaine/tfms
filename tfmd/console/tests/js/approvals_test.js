// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The approvals page, run for real (approvals.js, approvalslib.js, dom.js, actionui.js, api.js) over a
// small fake DOM.  A description is text an AI agent may have planted: whatever it holds - a script
// element, an image with an event handler - must come out as TEXT NODES and nothing else, and the
// batch button must name how many it will decide.

import { assert, assertEquals } from './assert.js';

// ---- a fake DOM: just what the page touches -----------------------------------------------------------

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
  get textContent() { return this.texts().join(''); }
  set textContent(v) { this.children = [new TextNode(v)]; }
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
// the page counts the time left down each second: no timer is left running by a test
globalThis.setInterval = () => 0;
globalThis.clearInterval = () => {};

const { approvalsPage, approvalNotice, onApprovalChange, refreshCount, approvalCount, stopApprovalWatch } = await import('../../assets/approvals.js');
const lib = await import('../../assets/approvalslib.js');
const api = await import('../../assets/api.js');
// the person develops in `main`: approvals are read database by database
api.session.roles = { main: 'developer' };

const EVIL = '<script>alert(1)</script>';
const IMG = '<img src=x onerror=alert(2)>';

const NOW = 1_000_000;
const iso = (ms) => new Date(ms).toISOString();
const ap = (id, extra = {}) => ({
  id, state: 'pending', tool: 'put_record', db: 'main', person: 'dev1', token: 'tok1', client: 'agent 1.0', client_verified: false,
  request: { method: 'PUT', path: '/api/v1/dbs/main/files/ORDERS/records/O1', body_digest: 'ab' },
  description: 'Change record O1 of ORDERS in main.\nregion: north -> southwest', created_at: iso(NOW - 5000), expires_at: iso(NOW + 600_000), decided_by: null, decided_at: null, result: null, ...extra,
});

const calls = [];
function install(list, answers = {}) {
  calls.length = 0;
  globalThis.fetch = (url, opts = {}) => {
    calls.push({ url, method: opts.method || 'GET', body: opts.body, headers: opts.headers });
    const send = (status, o) => Promise.resolve(new Response(JSON.stringify(o), { status }));
    if ((opts.method || 'GET') === 'GET' && String(url).includes('/approvals')) return send(200, { items: list, next: null, now_at: iso(NOW) });
    for (const [k, v] of Object.entries(answers)) if (String(url).endsWith(k)) return send(200, v);
    return send(404, { code: 'x', detail: 'unexpected ' + url });
  };
}

// ---- the pure half -------------------------------------------------------------------------------------------

Deno.test('waiting approvals come newest first, and an approval out of time is history, not waiting', () => {
  const list = [
    ap('a', { created_at: iso(100), expires_at: iso(NOW + 1) }), ap('b', { created_at: iso(300), expires_at: iso(NOW + 1) }), ap('c', { created_at: iso(200), expires_at: iso(NOW - 1) }),
    ap('d', { state: 'done', created_at: iso(50), decided_at: iso(900) }), ap('e', { state: 'rejected', created_at: iso(60), decided_at: iso(950) }),
  ];
  const s = lib.splitApprovals(list, NOW);
  assertEquals(s.waiting.map((x) => x.id), ['b', 'a']);
  // newest decision first; the one that ran out of time counts from the moment it did
  assertEquals(s.history.map((x) => x.id), ['c', 'e', 'd']);
});

Deno.test('time left, the batch button naming its count, and the answer of a batch', () => {
  assertEquals(lib.timeLeftText(0), 'out of time');
  assertEquals(lib.timeLeftText(42), '42 s left');
  assertEquals(lib.timeLeftText(843), '14 min 3 s left');
  assertEquals(lib.secondsLeft(ap('a'), NOW), 600);
  assertEquals(lib.batchLabel('approve', 0), 'Approve the selected');
  assertEquals(lib.batchLabel('approve', 2), 'Approve 2 selected');
  assertEquals(lib.batchLabel('reject', 3), 'Reject 3 selected');
  const sum = lib.summariseBatch({ results: [
    { id: 'aaaaaaaa11', ok: true, approval: { state: 'done', tool: 'put_record', result: { status: 200 } } },
    { id: 'bbbbbbbb22', ok: true, approval: { state: 'failed', tool: 'put_record', result: { status: 412, body: { code: 'record.conflict', detail: 'the record changed since you read it' } } } },
    { id: 'cccccccc33', ok: false, status: 409, code: 'approval.not_pending', detail: 'it was decided already' },
  ] });
  assertEquals([sum.total, sum.made, sum.failed.length], [3, 1, 2]);
  assert(lib.batchSentence('approve', sum).startsWith('1 of 3 approvals approved.'));
  assert(lib.batchSentence('approve', sum).includes('Not changed: the record had changed since the agent asked.'));
  // what came of a decided approval is said in plain words, not as a status number
  assertEquals(lib.resultText({ state: 'done', tool: 'put_record', result: { status: 200 } }), 'Changed.');
  assertEquals(lib.resultText({ state: 'done', tool: 'put_record', result: { status: 201 } }), 'Created.');
  assertEquals(lib.resultText({ state: 'done', tool: 'delete_record', result: { status: 204 } }), 'Deleted.');
  assertEquals(lib.resultText({ state: 'failed', tool: 'put_record', result: { status: 412, body: { code: 'record.conflict' } } }), 'Not changed: the record had changed since the agent asked.');
  assertEquals(lib.resultText({ state: 'failed', tool: 'delete_record', result: { status: 412, body: {} } }), 'Not deleted: the record had changed since the agent asked.');
  assertEquals(lib.resultText({ state: 'failed', tool: 'deploy_candidate', result: { status: 409, body: { code: 'deploy.live_changed', detail: 'the live version moved on' } } }), 'Not stored: the live version moved on');
  assert(!/answered \d+|status \d+/.test(lib.resultText({ state: 'failed', tool: 'put_record', result: { status: 500, body: {} } })), 'no status number in the words');
  assert(lib.techText({ id: 'x1', request: { method: 'PUT', path: '/api/v1/dbs/main/files/ORDERS/records/O1', body_digest: 'ab' }, token: 't', person: 'p' }).includes('PUT /api/v1/dbs/main/files/ORDERS/records/O1'));
  assertEquals(lib.firstLine('\n  \nfirst\nsecond'), 'first');
  assertEquals(lib.firstLine('x'.repeat(200), 10), 'xxxxxxxxx...');
  // only an ordinary record write is decided with one click
  assertEquals(['put_record', 'delete_record', 'deploy_candidate', 'call_subroutine'].map(lib.needsConfirmation), [false, true, true, true]);
});

Deno.test('a selection keeps only what still waits', () => {
  const waiting = [ap('a'), ap('b')];
  let sel = lib.nextSelection(new Set(), waiting, 'a', true);
  sel = lib.nextSelection(sel, waiting, 'b', true);
  assertEquals([...sel].sort(), ['a', 'b']);
  assertEquals([...lib.nextSelection(sel, [ap('b')], 'x', false)], ['b']);
  assertEquals([...lib.nextSelection(sel, waiting, 'a', false)], ['b']);
  assertEquals([...lib.nextSelection(new Set(), waiting, 'gone', true)], []);
});

// ---- the page --------------------------------------------------------------------------------------------------

Deno.test('a description holding a script or an image with a handler is shown as text, the client as unverified', async () => {
  install([
    ap('p1', { description: `Change record O1.\n${EVIL}\n${IMG}`, client: IMG, tool: 'put_record' }),
    ap('h1', { state: 'done', description: IMG, decided_by: 'dev1', decided_at: iso(NOW - 100), result: { status: 200, body: {} } }),
    ap('h2', { state: 'failed', description: EVIL, decided_by: 'dev1', decided_at: iso(NOW - 50), result: { status: 500, body: { code: 'server.internal', detail: IMG } } }),
  ]);
  const main = new El('main');
  await approvalsPage(main);
  const els = main.all();
  assertEquals(els.filter((e) => ['SCRIPT', 'IMG', 'IFRAME', 'OBJECT', 'STYLE'].includes(e.tagName)).length, 0, 'no element was made from a description');
  for (const e of els) for (const [k, v] of Object.entries(e.attrs)) assert(!/onerror|alert\(/.test(k + '=' + v), `an attribute carries the agent's text: ${k}=${v}`);
  const desc = main.querySelectorAll('.desc').map((e) => e.texts().join(''));
  assert(desc.includes(`Change record O1.\n${EVIL}\n${IMG}`), 'the waiting description is whole, as text');
  assert(desc.includes(IMG) && desc.includes(EVIL), 'the history keeps them as text too');
  const card = main.querySelector('.approval');
  assert(card.texts().join('').includes('(unverified)'), 'the client is marked unverified');
  assert(card.texts().join('').includes(IMG), 'the client\'s own words are shown, as text');
  assert(/\d+ min \d+ s left/.test(card.texts().join('')), 'the time left is shown');
  assertEquals(main.querySelectorAll('.approval').length, 1, 'only the waiting one is a card');
  assertEquals(main.all().find((e) => e.attrs.id === 'approvals-history-table').querySelectorAll('tr').length, 3, 'the history has its two rows and a head');
  assert(main.texts().join('').includes(`Not changed: ${IMG}`), 'a refused result says why, in the server\'s words, as text');
  assert(main.texts().join('').includes('Changed.'), 'a made one says so in plain words');
  assert(!/answered \d+/.test(main.texts().join('')), 'no status number in the history');
  assertEquals(main.querySelectorAll('time').length >= 3, true, 'times are elements with the ISO form in their tooltip');
  assert(main.querySelectorAll('details').some((d) => d.texts().join('').includes('PUT /api/v1/dbs/main/files/ORDERS/records/O1')), 'the technical detail is behind a toggle');
});

Deno.test('approve and reject go to the existing routes, one at a time', async () => {
  install([ap('p1'), ap('p2')], { '/approve': { id: 'p1', state: 'done', result: { status: 200, body: {} } }, '/reject': { id: 'p2', state: 'rejected' } });
  const main = new El('main');
  await approvalsPage(main);
  assertEquals(main.querySelectorAll('.approval').length, 2);
  const byAria = (label) => main.all().find((e) => e.attrs['aria-label'] === label);
  byAria('Approve put_record in main').fire('click');
  await new Promise((r) => setTimeout(r, 0));
  await Promise.resolve();
  const post = calls.find((c) => c.method === 'POST');
  assert(post && post.url.endsWith('/dbs/main/approvals/p1/approve'), JSON.stringify(calls));
});

Deno.test('a batch: the button names the count, and a reject is one request for all ticked', async () => {
  install([ap('p1', { created_at: iso(3) }), ap('p2', { created_at: iso(2) }), ap('p3', { created_at: iso(1) })], { '/batch': { action: 'reject', results: [{ id: 'p1', ok: true, approval: { state: 'rejected' } }, { id: 'p3', ok: true, approval: { state: 'rejected' } }] } });
  const main = new El('main');
  await approvalsPage(main);
  const boxes = main.querySelectorAll('.pick');
  assertEquals(boxes.length, 3);
  const approve = main.all().find((e) => e.attrs.id === 'approve-selected');
  const reject = main.all().find((e) => e.attrs.id === 'reject-selected');
  assertEquals(approve.texts().join(''), 'Approve the selected');
  assert(approve.disabled, 'nothing is selected, so the button does nothing');
  boxes[0].fire('change', { target: { checked: true, ...{} } });
  boxes[2].fire('change', { target: { checked: true } });
  assertEquals(approve.texts().join(''), 'Approve 2 selected');
  assertEquals(reject.texts().join(''), 'Reject 2 selected');
  assert(!approve.disabled);
  reject.fire('click');
  await Promise.resolve();
  await Promise.resolve();
  const post = calls.find((c) => c.method === 'POST');
  assert(post && post.url.endsWith('/dbs/main/approvals/batch'), JSON.stringify(calls));
  assertEquals(JSON.parse(post.body), { action: 'reject', ids: ['p1', 'p3'] });
});

Deno.test('the notice and the count follow what the server says, and say nothing when none waits', async () => {
  stopApprovalWatch(); // the count of the tests before is forgotten
  install([ap('p1'), ap('p2')]);
  let heard = 0;
  const stop = onApprovalChange(() => { heard += 1; });
  const notice = approvalNotice();
  assertEquals(notice.hidden, true);
  await refreshCount();
  assertEquals(approvalCount(), 2);
  assertEquals(notice.hidden, false);
  assert(notice.texts().join('').includes('2 requests'));
  assert(heard >= 1);
  install([]);
  await refreshCount();
  assertEquals([approvalCount(), notice.hidden], [0, true]);
  stop();
});
