// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The approvals page (agents design principle 4): what AI agents asked to do - write a record, delete
// one, deploy a candidate, call a subroutine - waiting for the person who holds the agent's token.
// Each approval shows the description tfmd built from the real request, as TEXT ONLY (it can hold
// words an agent planted: it is never markup), the client marked unverified, and the time left.  The
// person approves or rejects one at a time, or ticks several and decides them together (the button
// names the count; each is still listed and checked on its own by the server).  Only the existing
// routes are used, one database at a time: GET /dbs/{db}/approvals, POST /dbs/{db}/approvals/{id}/approve | reject,
// POST /dbs/{db}/approvals/batch.
//
// Live: every database the person develops in tells them of an approval made or changed through the
// `approval` server-sent event, which keeps the count in the top bar, the notice on the home page and
// this page up to date.

import { confirmBox, setFlags, useTable } from './actionui.js';
import { call, listAll, session } from './api.js';
import { announce, button, enc, errorBox, h, mount, problemText, rich, timeEl } from './dom.js';
import { t } from './i18n.js';
import { APPROVALS } from './tables.js';
import { batchLabel, batchSentence, clientText, confirmLines, describeText, firstLine, ms, needsConfirmation, nextSelection, resultText, secondsLeft, splitApprovals, stateWords, summariseBatch, techText, timeLeftText } from './approvalslib.js';

// ---- the watch: a count, kept live ---------------------------------------------------------------------

const watch = { count: 0, sources: [], listeners: new Set(), eventListeners: new Set(), poll: null };

/** How many approvals wait for the person (0 until the first answer). */
export function approvalCount() {
  return watch.count;
}

/** Calls `fn` whenever the NUMBER waiting changed (the top bar, the notice); returns a function that stops it. */
export function onApprovalChange(fn) {
  watch.listeners.add(fn);
  return () => watch.listeners.delete(fn);
}

/** Calls `fn` whenever the server said an approval was made or changed (or the slow read ran): a list on screen reads again. */
export function onApprovalEvent(fn) {
  watch.eventListeners.add(fn);
  return () => watch.eventListeners.delete(fn);
}

function tell(set) {
  for (const fn of [...set]) {
    try { fn(); } catch (e) { /* one listener's trouble is not another's */ }
  }
}

/** Sets the number waiting (a page that has just read the list knows it); listeners hear of a change only. */
export function setCount(n) {
  if (n === watch.count) return;
  const grew = n > watch.count;
  watch.count = n;
  if (grew) announce(t('apv.waiting_said', { n }));
  tell(watch.listeners);
}

/** The databases the person develops in (agents act as developers only, and approvals belong to a database). */
function developedDbs() {
  return Object.entries(session.roles).filter(([, r]) => r === 'developer').map(([d]) => d);
}

/**
 * Every approval the person has in the databases they develop in (`state` narrows them), read database by
 * database: `{ ok, items, now }` (`now` is the server's clock in milliseconds), or the first failure.
 */
async function readApprovals(state) {
  let items = [];
  let now = 0;
  for (const db of developedDbs()) {
    const r = await listAll(`/dbs/${enc(db)}/approvals${state ? `?state=${state}` : ''}`);
    if (!r.ok) return r;
    items = items.concat(r.data.items);
    now = ms(r.data.now_at) || now;
  }
  return { ok: true, items, now: now || Date.now() };
}

/** Reads the count of waiting approvals again. */
export async function refreshCount() {
  const r = await readApprovals('pending');
  if (!r.ok) return;
  setCount(r.items.filter((a) => ms(a.expires_at) > r.now).length);
}

/** An approval event (or the slow read): the count is read again and a list on screen is told to read too. */
function eventHappened() {
  refreshCount();
  tell(watch.eventListeners);
}

/** True for a person who can have approvals: a developer in some database (agents act as developers only). */
export function canHaveApprovals() {
  return Object.values(session.roles).some((r) => r === 'developer');
}

/**
 * Starts the watch: the count now, an `approval` event stream per database the person develops in
 * (at most four: a browser holds few connections to one server), and a slow read besides, which
 * also notices an approval whose time ran out.  Safe to call again.
 */
export function startApprovalWatch() {
  stopApprovalWatch();
  if (!canHaveApprovals()) return;
  refreshCount();
  const dbs = Object.entries(session.roles).filter(([, r]) => r === 'developer').map(([d]) => d).slice(0, 4);
  if (typeof EventSource === 'function') {
    for (const db of dbs) {
      const es = new EventSource(`/api/v1/dbs/${enc(db)}/events`);
      es.addEventListener('approval', eventHappened);
      watch.sources.push(es);
    }
  }
  watch.poll = setInterval(eventHappened, 30000);
}

/** Stops the watch (signing out, or the session is gone). */
export function stopApprovalWatch() {
  for (const es of watch.sources) es.close();
  watch.sources = [];
  if (watch.poll) clearInterval(watch.poll);
  watch.poll = null;
  watch.count = 0;
}

/**
 * The notice for the home page: "N approvals wait for you" with a link, kept live while it is on the
 * page.  Empty (and hidden) when none waits.
 */
export function approvalNotice() {
  const box = h('p', { id: 'approvals-notice', class: 'notice', role: 'status', hidden: true });
  const draw = () => {
    const n = watch.count;
    box.hidden = n === 0;
    mount(box, n === 0 ? '' : [t('apv.notice', { n }), h('a', { href: '#/approvals', id: 'notice-link' }, t('apv.notice_link'))]);
  };
  draw();
  const stop = onApprovalChange(() => {
    if (box.isConnected === false) return stop();
    draw();
  });
  return box;
}

// ---- the page -----------------------------------------------------------------------------------------

/** One waiting approval, as a card: the description as text, the client unverified, the time left, the buttons. */
export function waitingCard(a, ctx) {
  const box = h('input', { type: 'checkbox', class: 'pick', 'data-id': a.id, checked: ctx.selected.has(a.id), 'aria-label': t('apv.select_aria', { tool: a.tool, db: a.db }), onchange: (e) => ctx.pick(a.id, e.target.checked) });
  return h('li', { class: 'card approval', 'data-id': a.id, 'data-state': a.state },
    h('div', { class: 'approval-head' },
      box,
      h('strong', { class: 'tool' }, a.tool),
      h('span', { class: 'tag' }, a.db),
      h('span', { class: 'tag warn client' }, t('apv.client_unverified', { client: clientText(a) })),
      h('span', { class: 'tag left', 'data-expires': String(ms(a.expires_at)) }, timeLeftText(secondsLeft(a, ctx.now())))),
    h('pre', { class: 'desc wrap', 'aria-label': t('apv.what_will_do', { tool: a.tool }) }, describeText(a)),
    h('p', { class: 'crumbs' }, rich('apv.asked', { time: timeEl(a.created_at) })),
    h('details', { class: 'tech' }, h('summary', {}, t('apv.details')), h('pre', { class: 'wrap' }, techText(a))),
    h('div', { class: 'toolbar' },
      button(t('apv.approve'), () => ctx.decide(a.id, 'approve'), { class: 'approve', 'aria-label': t('apv.approve_aria', { tool: a.tool, db: a.db }) }),
      button(t('apv.reject'), () => ctx.decide(a.id, 'reject'), { class: 'reject', 'aria-label': t('apv.reject_aria', { tool: a.tool, db: a.db }) })));
}

/** One decided approval, in the history: its state, what it asked, who decided, what came of it. */
export function historyRow(a) {
  const result = resultText(a);
  return h('tr', { 'data-id': a.id, 'data-state': a.state },
    h('td', {}, h('span', { class: a.state === 'done' ? 'tag ok' : a.state === 'failed' ? 'tag warn' : 'tag' }, stateWords(a.state))),
    h('td', {}, a.tool, ' ', h('span', { class: 'tag' }, a.db)),
    h('td', {}, h('details', {}, h('summary', {}, firstLine(describeText(a))), h('pre', { class: 'desc wrap' }, describeText(a)), h('p', {}, t('apv.client_line', { client: clientText(a) })), h('details', { class: 'tech' }, h('summary', {}, t('apv.details')), h('pre', { class: 'wrap' }, techText(a))))),
    h('td', {}, a.decided_by ? rich('apv.decided_by', { who: a.decided_by, time: timeEl(a.decided_at) }) : a.state === 'expired' ? rich('apv.decided_none', { time: timeEl(a.expires_at) }) : '-'),
    h('td', {}, result));
}

export async function approvalsPage(main) {
  let selected = new Set();
  let waiting = [];
  let history = [];
  let skew = 0; // the server's clock minus this page's
  let timer = null;
  let loading = null;
  const status = h('div', { id: 'approvals-status', role: 'status' });
  const list = h('ul', { id: 'approvals-waiting', class: 'approvals' });
  const histEl = h('div', { id: 'approvals-history' });
  const approveBtn = button(batchLabel('approve', 0), () => decideSelected('approve'), { id: 'approve-selected', class: 'primary' });
  const rejectBtn = button(batchLabel('reject', 0), () => decideSelected('reject'), { id: 'reject-selected' });
  const allBox = h('input', { type: 'checkbox', id: 'select-all', 'aria-label': t('apv.select_all_aria'), onchange: (e) => (e.target.checked ? selectAll() : selectNone()) });
  const say = (text, bad) => { mount(status, bad ? errorBox(text) : h('p', { class: 'ok' }, text)); announce(text); };
  const now = () => Date.now() + skew;
  const flags = () => ({ hasWaiting: waiting.length > 0, hasSelection: selected.size > 0 });

  const ctx = {
    selected,
    now,
    pick: (id, on) => { selected = nextSelection(selected, waiting, id, on); ctx.selected = selected; paintBatch(); },
    decide: (id, action) => decideOne(id, action),
  };

  function paintBatch() {
    const n = selected.size;
    approveBtn.textContent = batchLabel('approve', n);
    rejectBtn.textContent = batchLabel('reject', n);
    approveBtn.disabled = n === 0;
    rejectBtn.disabled = n === 0;
    allBox.checked = waiting.length > 0 && n === waiting.length;
    setFlags(flags());
  }

  function selectAll() { selected = new Set(waiting.map((a) => a.id)); ctx.selected = selected; draw(); }
  function selectNone() { selected = new Set(); ctx.selected = selected; draw(); }

  function draw() {
    mount(list, waiting.map((a) => waitingCard(a, ctx)));
    mount(histEl, history.length === 0 ? h('p', { id: 'no-history' }, t('apv.no_history'))
      : h('div', { class: 'scroll' }, h('table', { id: 'approvals-history-table' },
        h('thead', {}, h('tr', {}, ['state', 'asked', 'what', 'by', 'result'].map((c) => h('th', {}, t(`apv.col.${c}`))))),
        h('tbody', {}, history.map(historyRow)))));
    paintBatch();
  }

  async function load() {
    const r = await readApprovals('');
    if (!r.ok) { say(problemText(r), true); return; }
    skew = r.now - Date.now();
    ({ waiting, history } = splitApprovals(r.items, r.now));
    selected = nextSelection(selected, waiting, '', false);
    ctx.selected = selected;
    draw();
    // the top bar's count and the notice follow this page's own read (no event: that would read again)
    setCount(waiting.length);
  }

  /** Reads again, once at a time: a burst of events makes one read after the one under way. */
  function reload() {
    if (loading) { loading.again = true; return loading.p; }
    const state = { again: false };
    state.p = load().finally(() => { loading = null; if (state.again) reload(); });
    loading = state;
    return state.p;
  }

  async function decideOne(id, action) {
    const a = waiting.find((x) => x.id === id);
    if (action === 'approve' && a && needsConfirmation(a.tool)) {
      // cannot be undone, or wide: the request is shown again and Cancel is the default
      const ok = await confirmBox({ title: t('apv.confirm_title', { tool: a.tool, db: a.db }), lines: confirmLines(a), expert: describeText(a), confirmLabel: t('apv.approve') });
      if (!ok) return say(t('apv.nothing_approved'));
    }
    const r = await call('POST', `/dbs/${enc(a ? a.db : '')}/approvals/${enc(id)}/${action}`, {});
    if (r.ok) {
      const done = r.data;
      const who = a ? a.tool : t('apv.the_request');
      say(action === 'approve' ? (done.state === 'done' ? t('apv.approved_made', { who }) : t('apv.approved_not_made', { who, result: resultText(done) })) : t('apv.rejected_said'), action === 'approve' && done.state !== 'done');
    } else {
      say(problemText(r), true);
    }
    selected.delete(id);
    await reload();
  }

  async function decideSelected(action) {
    const ids = waiting.filter((a) => selected.has(a.id)).map((a) => a.id);
    if (!ids.length) return say(t('action.approvals.approve.selected.why'), true);
    if (action === 'approve') {
      // wide: every one is listed again, and Cancel is the default
      const ok = await confirmBox({
        title: t('apv.confirm_batch_title', { n: ids.length }),
        lines: waiting.filter((a) => selected.has(a.id)).flatMap((a) => confirmLines(a)),
        expert: JSON.stringify({ action, ids }, null, 1),
        confirmLabel: batchLabel('approve', ids.length),
      });
      if (!ok) return say(t('apv.nothing_approved'));
    }
    // approvals belong to a database: one batch per database, the answers put together
    const byDb = new Map();
    for (const a of waiting.filter((x) => selected.has(x.id))) byDb.set(a.db, [...(byDb.get(a.db) || []), a.id]);
    const results = [];
    let bad = null;
    for (const [db, some] of byDb) {
      const r = await call('POST', `/dbs/${enc(db)}/approvals/batch`, { action, ids: some });
      if (r.ok) results.push(...r.data.results); else bad = bad || r;
    }
    if (bad) say(problemText(bad), true);
    else {
      const sum = summariseBatch({ action, results });
      say(batchSentence(action, sum), sum.failed.length > 0);
    }
    selected = new Set();
    ctx.selected = selected;
    await reload();
  }

  mount(main,
    h('nav', { 'aria-label': t('crumbs.label'), class: 'crumbs' }, h('a', { href: '#/' }, t('action.global.home.label')), ' / ', t('page.approvals')),
    h('h1', {}, t('page.approvals')),
    h('p', {}, t('apv.intro')),
    status,
    h('h2', { id: 'waiting-title' }, t('apv.waiting_title')),
    h('div', { class: 'toolbar' },
      h('label', { for: 'select-all' }, allBox, ` ${t('apv.select_all')}`),
      approveBtn, rejectBtn,
      button(t('action.approvals.refresh.label'), () => reload(), { id: 'approvals-refresh' })),
    list,
    h('h2', { id: 'history-title' }, t('apv.history')),
    histEl);
  useTable(APPROVALS, {
    refresh: () => reload(),
    'select.all': selectAll,
    'select.none': selectNone,
    'approve.selected': () => decideSelected('approve'),
    'reject.selected': () => decideSelected('reject'),
    home: () => { location.hash = '#/'; },
  }, { hasWaiting: false, hasSelection: false });
  await load();
  // a request made or decided anywhere reaches the page at once; the time left counts down each second
  const stop = onApprovalEvent(() => {
    if (list.isConnected === false) { stop(); clearInterval(timer); return; }
    reload();
  });
  timer = setInterval(() => {
    if (list.isConnected === false) { stop(); clearInterval(timer); return; }
    let out = false;
    for (const el of list.querySelectorAll('.left')) {
      const left = Math.max(0, Math.ceil((Number(el.getAttribute('data-expires')) - now()) / 1000));
      el.textContent = timeLeftText(left);
      if (left === 0) out = true;
    }
    if (out) reload();
  }, 1000);
  main.focus();
}
