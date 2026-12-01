// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The source adapter of the table (no DOM): the client side of the source contract (table design 1).
// It asks the server for pages and never sorts, filters or counts anything itself.  Two shapes, by what
// the server says of the count:
//   snapshot  the count is exact and the list is held: any page by offset (a true scroll bar);
//   keyset    above the cap, or not countable: a run of pages followed by cursor, a seek by value.
// At most `maxInFlight` requests are out at once; a request for a page nobody wants any more (a fling
// went past it) is cancelled; fetched pages are kept in a bounded set; an expired held result is run
// again and lands on the row that had the focus.

import { sortRequest, toRequest } from './tablefilter.js';

export const PAGE = 50;
export const MAX_IN_FLIGHT = 2;
export const MAX_PAGES = 16;

/**
 * `call(method, path, body, headers, signal)` is the console's API call; `base` is the form's app route
 * (`/dbs/main/apps/shop/forms/items`); `emit(name, detail)` hears 'page', 'reset', 'reanchored', 'changed',
 * 'error'; `anchorId()` says the record the person is on (to land on it when a held result expired).
 */
export function createSource({ call, base, pageSize = PAGE, maxPages = MAX_PAGES, maxInFlight = MAX_IN_FLIGHT, settleMs = 40, emit = () => {}, anchorId = () => null }) {
  const url = `${base}/table`;
  let wanted = [];
  let lastAsk = 0;
  let settle = 0;
  let st = { sort: [], filters: [], q: '' };
  let epoch = 0;
  let meta = { mode: null, count: null, held: null };
  let pages = new Map(); // snapshot: page index -> rows
  let run = []; // keyset: [{ rows, prev, next }], contiguous
  let inflight = new Map(); // key -> { abort() }
  let queue = [];
  let changed = false;

  const body = (extra) => ({ sort: sortRequest(st.sort), filters: toRequest(st.filters), q: st.q, page_size: pageSize, ...extra });

  function abortAll() {
    clearTimeout(settle);
    settle = 0;
    for (const f of inflight.values()) f.abort();
    inflight = new Map();
    queue = [];
  }

  function remember(index, rows) {
    pages.delete(index);
    pages.set(index, rows);
    while (pages.size > maxPages) pages.delete(pages.keys().next().value);
  }

  function noteChanged(data) {
    if (data && data.changed && !changed) {
      changed = true;
      emit('changed', {});
    }
  }

  function apply(data) {
    meta = { mode: data.mode, count: data.count || meta.count, held: data.held ? data.held.id : meta.held };
    noteChanged(data);
  }

  /** Starts (or restarts) the source with a state: the first page, the count and the mode. */
  async function open(next, { anchor = null, held = null, seek: to = null } = {}) {
    if (next) st = { sort: [...next.sort], filters: [...next.filters], q: next.q };
    epoch += 1;
    const mine = epoch;
    abortAll();
    pages = new Map();
    run = [];
    changed = false;
    meta = { mode: null, count: null, held: null };
    emit('reset', {});
    const r = await call('POST', url, body(anchor ? { anchor, held } : to !== null ? { seek: { value: String(to) } } : {}));
    if (mine !== epoch) return { ok: false, stale: true };
    if (!r.ok) return { ok: false, error: r };
    const d = r.data;
    apply(d);
    if (d.mode === 'snapshot') {
      if (to !== null || (d.reanchored && d.reanchored.offset !== null && d.reanchored.offset !== undefined)) {
        // the page that came starts on the anchor or the seek: not on a page boundary, so it is not kept;
        // the grid scrolls to the offset and the aligned pages are fetched like any other
        emit('reanchored', { offset: d.offset || 0, id: d.reanchored ? d.reanchored.id : null });
      } else {
        remember(Math.floor((d.offset || 0) / pageSize), d.items);
      }
    } else {
      run = [{ rows: d.items, prev: d.prev, next: d.next }];
      if (d.reanchored || to !== null) emit('reanchored', { offset: null, id: d.reanchored ? d.reanchored.id : null });
    }
    return { ok: true, data: d, mode: d.mode };
  }

  /**
   * The pages the window wants.  The first ask after a quiet moment starts at once; while the window keeps
   * moving (a fling) the asks are held until it has been still for `settleMs`, and then what is wanted is
   * started and what is not is cancelled - so a fling costs a few requests, not one for every frame.
   */
  function ensure(wantedPages) {
    if (meta.mode !== 'snapshot') return;
    wanted = wantedPages;
    const now = Date.now();
    const quiet = now - lastAsk >= settleMs;
    lastAsk = now;
    clearTimeout(settle);
    if (quiet) startWanted(); else settle = setTimeout(startWanted, settleMs);
  }

  function startWanted() {
    settle = 0;
    const want = new Set(wanted);
    for (const [k, f] of [...inflight]) if (!want.has(k)) { f.abort(); inflight.delete(k); }
    queue = wanted.filter((p) => !pages.has(p) && !inflight.has(p));
    pump();
  }

  function pump() {
    while (inflight.size < maxInFlight && queue.length) {
      const key = queue.shift();
      if (inflight.has(key) || pages.has(key)) continue;
      fetchPage(key);
    }
  }

  async function fetchPage(key) {
    const mine = epoch;
    const ctl = typeof AbortController === 'function' ? new AbortController() : { signal: undefined, abort() {} };
    let cancelled = false;
    inflight.set(key, { abort: () => { cancelled = true; ctl.abort(); } });
    const r = await call('POST', url, body({ offset: key * pageSize, held: meta.held }), undefined, ctl.signal);
    if (inflight.get(key) && !cancelled) inflight.delete(key);
    if (cancelled || mine !== epoch || r.aborted) { pump(); return; }
    if (r.ok) {
      noteChanged(r.data);
      remember(key, r.data.items);
      emit('page', { page: key });
    } else if (r.status === 404 && r.data && r.data.code === 'table.held_gone') {
      // the held result expired: run it again, landing on the row the person is on
      const at = anchorId();
      const o = await open(null, { anchor: at, held: meta.held });
      if (o.ok) emit('page', { page: -1 });
      else if (!o.stale) emit('error', o.error);
    } else {
      emit('error', r);
    }
    pump();
  }

  /** Reads the next page of a keyset run (null when there is none). */
  async function loadNext() {
    const last = run[run.length - 1];
    if (!last || !last.next) return null;
    const mine = epoch;
    const r = await call('POST', url, body({ cursor: last.next }));
    if (mine !== epoch) return null;
    if (!r.ok) { emit('error', r); return null; }
    noteChanged(r.data);
    run.push({ rows: r.data.items, prev: r.data.prev, next: r.data.next });
    let dropped = 0;
    while (run.length > maxPages) { dropped += run.shift().rows.length; }
    return { added: r.data.items.length, dropped };
  }

  /** Reads the page before a keyset run (null when there is none); the rows come in at the front. */
  async function loadPrev() {
    const first = run[0];
    if (!first || !first.prev) return null;
    const mine = epoch;
    const r = await call('POST', url, body({ cursor: first.prev, direction: 'prev' }));
    if (mine !== epoch) return null;
    if (!r.ok) { emit('error', r); return null; }
    noteChanged(r.data);
    run.unshift({ rows: r.data.items, prev: r.data.prev, next: r.data.next });
    while (run.length > maxPages) run.pop();
    return { added: r.data.items.length };
  }

  /** Goes to the first row at or after a value of the first sort key (a new run, or a new offset). */
  function seek(value) {
    return open(null, { seek: value });
  }

  return {
    state: () => ({ sort: [...st.sort], filters: [...st.filters], q: st.q }),
    info: () => ({ ...meta }),
    get mode() { return meta.mode; },
    /** The number of rows that can be reached: the exact count, or what has been read. */
    get total() { return meta.mode === 'snapshot' && meta.count ? meta.count.value : this.loaded; },
    get loaded() { return meta.mode === 'snapshot' ? (meta.count ? meta.count.value : 0) : run.reduce((n, p) => n + p.rows.length, 0); },
    get exact() { return Boolean(meta.count && meta.count.kind === 'exact'); },
    get changed() { return changed; },
    pageSize,
    open,
    ensure,
    loadNext,
    loadPrev,
    seek,
    row(i) {
      if (meta.mode === 'snapshot') {
        const rows = pages.get(Math.floor(i / pageSize));
        return rows ? rows[i % pageSize] || null : null;
      }
      const p = run[Math.floor(i / pageSize)];
      return p ? p.rows[i % pageSize] || null : null;
    },
    /** The rows of page `i` (snapshot: the absolute page; keyset: the i-th page of the run), or null. */
    pageRows(i) {
      return meta.mode === 'snapshot' ? pages.get(i) || null : (run[i] ? run[i].rows : null);
    },
    pageCount() {
      if (meta.mode === 'snapshot') return Math.ceil((meta.count ? meta.count.value : 0) / pageSize);
      return run.length;
    },
    hasAfter: () => (meta.mode === 'snapshot' ? false : Boolean(run.length && run[run.length - 1].next)),
    hasBefore: () => (meta.mode === 'snapshot' ? false : Boolean(run.length && run[0].prev)),
    ids() {
      const out = [];
      if (meta.mode === 'snapshot') { for (const rows of pages.values()) for (const r of rows) out.push(r.id); } else for (const p of run) for (const r of p.rows) out.push(r.id);
      return out;
    },
    inFlight: () => inflight.size,
    loadedPages: () => (meta.mode === 'snapshot' ? pages.size : run.length),
    /** The records of these ids again (rows changed by others), and the ids that are gone or out of scope. */
    async byIds(ids) {
      const r = await call('POST', url, { ids });
      return r.ok ? { ok: true, records: r.data.items, missing: r.data.missing } : { ok: false, error: r };
    },
    /** The distinct values of a column under the other filters (not the column's own). */
    async distinct(field, filters, limit = 100) {
      const r = await call('POST', `${url}/distinct`, { field, filters: toRequest(filters), q: st.q, page_size: limit });
      return r.ok ? { ok: true, values: r.data.items, capped: r.data.capped, tooMany: r.data.too_many } : { ok: false, error: r };
    },
    /** Lets the server forget the held result. */
    release() {
      const h = meta.held;
      abortAll();
      meta = { ...meta, held: null };
      if (h) call('DELETE', `${url}/held/${encodeURIComponent(h)}`);
    },
  };
}
