// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The source adapter against a small stand-in for the server that speaks the table contract: snapshot and
// keyset answers, a held result that can expire, cancelled requests.  What is held to: never more than two
// requests in flight (a fling asks for many pages), a bounded number of pages kept, rows exactly in the
// order the server gave (the adapter never sorts, filters or counts), and an expired held result landing on
// the row the person was on.

import { assert, assertEquals } from './assert.js';
import { createSource } from '../../assets/tablesource.js';

/** A server of `total` rows named R0000000..; `cap` is the count cap.  `stats.max` is the most calls out at once. */
function fakeServer({ total, cap = 1000, delay = 2 }) {
  const rows = Array.from({ length: total }, (_, i) => ({ id: `R${String(i).padStart(7, '0')}`, fields: { name: `n${String(i).padStart(7, '0')}` }, masked: [] }));
  const stats = { calls: 0, out: 0, max: 0, bodies: [], aborted: 0 };
  const held = new Set();
  let nextHeld = 0;
  const wait = (ms, signal) => new Promise((resolve) => {
    const timer = setTimeout(() => resolve(false), ms);
    if (signal) signal.addEventListener('abort', () => { clearTimeout(timer); resolve(true); });
  });
  async function call(method, path, body, _headers, signal) {
    stats.calls += 1;
    stats.out += 1;
    stats.max = Math.max(stats.max, stats.out);
    stats.bodies.push({ method, path, body });
    // a cancelled request is out of the server's count the moment it is cancelled
    let done = false;
    const finish = () => { if (!done) { done = true; stats.out -= 1; } };
    if (signal) signal.addEventListener('abort', finish);
    try {
      if (await wait(delay, signal)) { stats.aborted += 1; return { ok: false, status: 0, data: { code: 'aborted' }, aborted: true }; }
      if (method === 'DELETE') { held.delete(path.split('/').pop()); return { ok: true, status: 204, data: null }; }
      if (path.endsWith('/distinct')) return { ok: true, status: 200, data: { items: [{ value: 'a', count: 2 }], capped: false, too_many: false } };
      if (body.ids) return { ok: true, status: 200, data: { items: rows.filter((r) => body.ids.includes(r.id)), missing: [] } };
      const limit = body.page_size || 50;
      if (total <= cap) {
        let reanchored = null;
        let offset = body.offset || 0;
        if (body.held && !held.has(body.held)) {
          if (!body.anchor) return { ok: false, status: 404, data: { code: 'table.held_gone' } };
          const at = rows.findIndex((r) => r.id === body.anchor);
          if (at >= 0) { reanchored = { id: body.anchor, offset: at }; offset = at; }
        }
        if (body.seek) offset = rows.findIndex((r) => r.fields.name >= body.seek.value);
        let id = body.held;
        if (!id || !held.has(id)) { nextHeld += 1; id = `h${nextHeld}`; held.add(id); }
        return { ok: true, status: 200, data: { items: rows.slice(offset, offset + limit), mode: 'snapshot', offset, next: null, prev: null, held: { id }, reanchored, changed: false, count: { kind: 'exact', value: total, cap } } };
      }
      // keyset: a cursor is the index of the last row of the page before
      const at = body.cursor ? Number(body.cursor) : body.seek ? rows.findIndex((r) => r.fields.name >= body.seek.value) - 1 : -1;
      let from; let to;
      if (body.direction === 'prev') { to = at; from = Math.max(0, to - limit); } else { from = at + 1; to = Math.min(total, from + limit); }
      const page = rows.slice(from, to);
      return { ok: true, status: 200, data: { items: page, mode: 'keyset', offset: null, next: to < total ? String(to - 1) : null, prev: from > 0 ? String(from) : null, held: null, reanchored: body.seek ? { id: page[0] && page[0].id, offset: null } : null, changed: false, count: body.cursor ? undefined : { kind: 'capped', value: null, cap } } };
    } finally {
      finish();
    }
  }
  return { call, stats, rows, held };
}

const flush = (ms = 30) => new Promise((r) => setTimeout(r, ms));
const state = { sort: ['name'], filters: [], q: '' };

Deno.test('a snapshot source opens with the count and the first page, and serves any page by offset', async () => {
  const srv = fakeServer({ total: 500 });
  const events = [];
  const s = createSource({ call: srv.call, base: '/db/main/apps/shop/forms/items', settleMs: 0, emit: (n, d) => events.push([n, d]) });
  const r = await s.open(state);
  assert(r.ok);
  assertEquals([s.mode, s.exact, s.total], ['snapshot', true, 500]);
  assertEquals(s.row(0).id, 'R0000000');
  assertEquals(s.row(60), null, 'a page not asked for is not there');
  s.ensure([1, 9]);
  await flush();
  assertEquals([s.row(60).id, s.row(499).id], ['R0000060', 'R0000499']);
  assertEquals(s.pageCount(), 10);
  assert(events.some(([n, d]) => n === 'page' && d.page === 9));
  // the request carries the sort, filters, search, the held id and the offset, and nothing the page computed
  const last = srv.stats.bodies.at(-1).body;
  assertEquals([last.offset, last.page_size, last.sort, last.q, typeof last.held], [450, 50, [{ field: 'name', desc: false }], '', 'string']);
});

Deno.test('rows come exactly in the order the server gave: the adapter never sorts or filters', async () => {
  const srv = fakeServer({ total: 120 });
  srv.rows.reverse();
  const s = createSource({ call: srv.call, base: '/b', settleMs: 0 });
  await s.open(state);
  s.ensure([1, 2]);
  await flush();
  assertEquals([s.row(0).id, s.row(1).id, s.row(119).id], ['R0000119', 'R0000118', 'R0000000']);
  assertEquals(s.ids().length, 120);
});

Deno.test('a fling never has more than two requests in flight, and costs a few requests, not one per frame', async () => {
  const srv = fakeServer({ total: 100_000, cap: 200_000, delay: 8 });
  const s = createSource({ call: srv.call, base: '/b' });
  await s.open(state);
  const before = srv.stats.calls;
  // 400 scroll events across the list, a frame apart: each wants the pages of its window
  for (let k = 0; k < 400; k += 1) {
    const top = Math.floor((k / 400) * 2000);
    s.ensure([top, top + 1, top + 2]);
    assert(s.inFlight() <= 2, `${s.inFlight()} in flight`);
    if (k % 8 === 0) await flush(1);
  }
  await flush(120);
  assert(srv.stats.max <= 2, `the server saw ${srv.stats.max} requests at once`);
  assert(srv.stats.calls - before <= 6, `${srv.stats.calls - before} requests for 400 scroll events`);
  // the window the fling ended on is what is loaded
  assert(s.row(1995 * 50) !== null, 'the last window arrived');
  assertEquals(s.inFlight(), 0);
});

Deno.test('a page nobody wants any more is cancelled while it is on its way', async () => {
  const srv = fakeServer({ total: 100_000, cap: 200_000, delay: 80 });
  const s = createSource({ call: srv.call, base: '/b', settleMs: 20 });
  await s.open(state);
  s.ensure([5, 6]); // after a quiet moment: started at once
  assertEquals(s.inFlight(), 2);
  s.ensure([900, 901]); // the window moved far away
  await flush(40);
  assertEquals(srv.stats.aborted, 2, 'the two on their way were cancelled');
  await flush(120);
  assert(srv.stats.max <= 2, `the server saw ${srv.stats.max} at once`);
  assert(s.row(900 * 50) !== null && s.row(5 * 50) === null);
});

Deno.test('the pages kept in memory are bounded', async () => {
  const srv = fakeServer({ total: 5000, cap: 10_000 });
  const s = createSource({ call: srv.call, base: '/b', maxPages: 6, settleMs: 0 });
  await s.open(state);
  for (let p = 1; p < 40; p += 1) { s.ensure([p]); await flush(6); }
  assert(s.loadedPages() <= 6, `${s.loadedPages()} pages are kept`);
  assertEquals(s.row(39 * 50).id, 'R0001950');
  assertEquals(s.row(0), null, 'the oldest pages were let go');
});

Deno.test('a keyset source goes by cursor, keeps a bounded run and offers no random access', async () => {
  const srv = fakeServer({ total: 10_000, cap: 100 });
  const s = createSource({ call: srv.call, base: '/b', maxPages: 3 });
  await s.open(state);
  assertEquals([s.mode, s.exact, s.info().count.kind, s.hasAfter(), s.hasBefore()], ['keyset', false, 'capped', true, false]);
  assertEquals(s.loaded, 50);
  for (let i = 0; i < 4; i += 1) assert(await s.loadNext());
  assertEquals(s.loadedPages(), 3, 'the run is bounded');
  assertEquals(s.pageRows(2)[49].id, 'R0000249');
  assert(s.hasBefore(), 'the pages that fell off the front can be read again');
  const back = await s.loadPrev();
  assert(back && back.added === 50);
  assertEquals(s.pageRows(0)[0].id, 'R0000050', 'a page before the run came in at the front');
  s.ensure([0, 1, 2]); // a snapshot call on a keyset source does nothing
  assertEquals(srv.stats.bodies.at(-1).body.offset, undefined);
});

Deno.test('seek by value restarts the run at the value, and says so', async () => {
  const srv = fakeServer({ total: 10_000, cap: 100 });
  const events = [];
  const s = createSource({ call: srv.call, base: '/b', emit: (n, d) => events.push([n, d]) });
  await s.open({ sort: ['name'], filters: [], q: '' });
  const r = await s.seek('n0005000');
  assert(r.ok);
  assertEquals(s.row(0).fields.name, 'n0005000');
  assert(s.hasBefore(), 'and the way back is open');
  assert(events.some(([n]) => n === 'reanchored'));
});

Deno.test('an expired held result is read again and lands on the row the person was on', async () => {
  const srv = fakeServer({ total: 400, delay: 1 });
  const events = [];
  let on = 'R0000230';
  const s = createSource({ call: srv.call, base: '/b', settleMs: 0, emit: (n, d) => events.push([n, d]), anchorId: () => on });
  await s.open(state);
  srv.held.clear(); // the server let it go
  s.ensure([3]);
  await flush(40);
  const re = events.find(([n]) => n === 'reanchored');
  assert(re, 'the adapter told the page where to go');
  assertEquals(re[1].offset, 230);
  const sent = srv.stats.bodies.filter((b) => b.body && b.body.anchor);
  assertEquals(sent.length, 1);
  assertEquals(sent[0].body.anchor, 'R0000230');
  // and it keeps going: the aligned pages are fetched like any other
  s.ensure([4]);
  await flush(30);
  assertEquals(s.row(200).id, 'R0000200');
  on = null;
});

Deno.test('a change someone else made is a notice, never a silent renumbering', async () => {
  const srv = fakeServer({ total: 100 });
  const events = [];
  const call = async (...a) => { const r = await srv.call(...a); if (r.ok && r.data && r.data.items && a[2].offset === 50) r.data.changed = true; return r; };
  const s = createSource({ call, base: '/b', settleMs: 0, emit: (n) => events.push(n) });
  await s.open(state);
  assert(!s.changed);
  s.ensure([1]);
  await flush();
  assert(s.changed && events.includes('changed'));
  await s.open(state);
  assert(!s.changed, 'a refresh clears it');
});

Deno.test('a refused request comes back as an error for the page to say, and nothing is shown that was not read', async () => {
  const call = async () => ({ ok: false, status: 422, data: { code: 'table.field_encrypted', detail: 'no' } });
  const s = createSource({ call, base: '/b' });
  const r = await s.open(state);
  assert(!r.ok && r.error.data.code === 'table.field_encrypted');
  assertEquals([s.mode, s.total], [null, 0]);
});

Deno.test('distinct values and rows by id go through the same door, and the held result is let go on release', async () => {
  const srv = fakeServer({ total: 50 });
  const s = createSource({ call: srv.call, base: '/b' });
  await s.open({ sort: [], filters: [{ field: 'name', op: 'equals', value: 'x' }, { field: 'qty', op: 'equals', value: '' }], q: 'zz' });
  assertEquals(srv.stats.bodies[0].body.filters, [{ field: 'name', op: 'equals', value: 'x' }], 'an incomplete filter is not sent');
  const d = await s.distinct('name', []);
  assert(d.ok && d.values[0].value === 'a');
  const b = await s.byIds(['R0000001']);
  assertEquals(b.records.length, 1);
  const h = s.info().held;
  assert(srv.held.has(h));
  s.release();
  await flush();
  assert(!srv.held.has(h));
});
