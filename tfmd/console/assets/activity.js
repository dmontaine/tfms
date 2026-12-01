// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// Activity (studio design section 5): who is signed in (and ending a session), the locks of a database
// (and releasing one by force), the audit viewer, and the check of an audit trail's chain.  For an admin
// in admin mode.  The audit shows what each entry changed in plain words (before -> after, encrypted
// values masked exactly as the server masked them), the time in the viewer's own zone.  Only the public
// API is used: /system/sessions, /dbs/{db}/locks, /dbs/{db}/audit, /system/audit, the two audit/verify routes.
// Every text is a catalog message (`act.*`).

import { call, listAll } from './api.js';
import { button, enc, errorBox, field, h, input, mount, problemText, rich, timeEl } from './dom.js';
import { t } from './i18n.js';
import { setFlags, useTable } from './actionui.js';
import { requireAdmin } from './admin.js';
import { elevationNote, onRoute, runPlan, say, sayResult } from './adminui.js';
import { auditLines, auditPath, auditWord, endSessionPlan, releaseLockPlan, sessionWords, verifyWords } from './adminlib.js';
import { localInputToIso } from './timelib.js';
import { ACTIVITY } from './tables.js';

export function activityPage(main) {
  return requireAdmin(main, t('page.activity'), () => activityBody(main));
}

async function activityBody(main) {
  const dr = await listAll('/dbs');
  if (!onRoute('activity')) return; // the person went elsewhere while this was being read
  const dbs = dr.ok ? dr.data.items.map((d) => d.name) : [];
  const status = h('div', { id: 'activity-status', role: 'status' });
  const sessBox = h('div', { id: 'sessions-box' });
  const lockBox = h('div', { id: 'locks-box' });
  const auditOut = h('div', { id: 'audit-out' });
  const auditBody = h('tbody', {});
  const auditMore = h('div', { id: 'audit-more-box' });
  const verifyOut = h('div', { id: 'verify-result', role: 'status' });

  // ---- sessions
  async function loadSessions() {
    const r = await listAll('/system/sessions');
    if (!r.ok) return mount(sessBox, errorBox(problemText(r)));
    const rows = r.data.items.map((s) => h('tr', { 'data-session': s.id, 'data-user': s.user },
      h('td', {}, s.user), h('td', {}, s.kind === 'token' ? t('act.sessions.kind_token') : t('act.sessions.kind_browser')), h('td', {}, s.client || ''),
      h('td', {}, timeEl(s.created_at)), h('td', {}, timeEl(s.last_seen_at)),
      h('td', {}, s.admin_mode ? t('word.yes') : t('word.no')), h('td', {}, String(s.locks)),
      h('td', {}, button(t('act.sessions.end'), async () => {
        const rr = await runPlan(endSessionPlan(s));
        sayResult(status, rr, t('act.sessions.ended', { user: s.user }));
        if (rr && rr.ok) loadSessions();
      }, { 'data-action': 'end-session', 'aria-label': t('act.sessions.end_aria', { who: sessionWords(s) }) }))));
    mount(sessBox, rows.length ? h('div', { class: 'scroll' }, h('table', { id: 'sessions-table' },
      h('thead', {}, h('tr', {}, ['person', 'kind', 'client', 'created', 'active', 'admin', 'locks', ''].map((c) => h('th', {}, c ? t(`act.sessions.col.${c}`) : '')))),
      h('tbody', {}, rows))) : h('p', {}, t('act.sessions.none')));
  }

  // ---- locks
  const locksDb = h('select', { id: 'locks-db', 'aria-label': t('act.locks.db_aria') }, dbs.map((d) => h('option', { value: d }, d)));
  async function loadLocks() {
    if (!locksDb.value) return mount(lockBox, h('p', {}, t('act.locks.no_db')));
    const db = locksDb.value;
    const r = await listAll(`/dbs/${enc(db)}/locks?all=true`);
    if (!r.ok) return mount(lockBox, errorBox(problemText(r)));
    // a lock taken by a write has no number (it ends with its commit): it is shown, but cannot be released by number
    const rows = r.data.items.map((l) => h('tr', { 'data-file': l.file },
      h('td', {}, l.file), h('td', {}, l.id === undefined || l.id === null ? t('act.locks.whole_file') : l.id), h('td', {}, l.mode), h('td', {}, l.waiting ? t('act.locks.waiting') : t('act.locks.held')),
      h('td', {}, l.holder || '-'),
      h('td', {}, l.waiting || l.lock === null || l.lock === undefined ? '' : button(t('act.locks.force'), async () => {
        const rr = await runPlan(releaseLockPlan(db, l));
        sayResult(status, rr, t('act.locks.released'));
        if (rr && rr.ok) loadLocks();
      }, { 'data-action': 'release-lock', 'aria-label': t('act.locks.force_aria', { target: `${l.file}${l.id === undefined || l.id === null ? '' : ' ' + l.id}` }) }))));
    mount(lockBox, rows.length ? h('div', { class: 'scroll' }, h('table', { id: 'locks-table' },
      h('thead', {}, h('tr', {}, ['file', 'record', 'kind', 'state', 'by', ''].map((c) => h('th', {}, c ? t(`act.locks.col.${c}`) : '')))),
      h('tbody', {}, rows))) : h('p', {}, t('act.locks.none', { db })));
  }
  locksDb.value = dbs[0] || '';
  locksDb.addEventListener('change', loadLocks);

  // ---- the audit viewer
  const dbSel = h('select', { id: 'audit-db', 'aria-label': t('act.audit.whose') },
    h('option', { value: '' }, t('act.audit.system')), dbs.map((d) => h('option', { value: d }, t('act.audit.database', { db: d }))));
  const fileSel = h('select', { id: 'audit-file', 'aria-label': t('adm.audit.f.file') }, h('option', { value: '' }, t('act.audit.any_file')));
  const idIn = input({ id: 'audit-id' });
  const userIn = input({ id: 'audit-user' });
  const fromIn = h('input', { type: 'datetime-local', id: 'audit-from' });
  const toIn = h('input', { type: 'datetime-local', id: 'audit-to' });
  let nextCursor = null;
  const flags = () => ({ hasRecord: Boolean(dbSel.value && fileSel.value && idIn.value.trim()), hasDb: Boolean(dbSel.value) });
  const refreshFlags = () => setFlags(flags());

  async function loadFiles() {
    mount(fileSel, h('option', { value: '' }, t('act.audit.any_file')));
    if (dbSel.value) {
      const tg = await listAll(`/dbs/${enc(dbSel.value)}/grant-targets`);
      if (tg.ok) for (const f of tg.data.items) fileSel.append(h('option', { value: f.name }, f.name));
    }
    fileSel.disabled = !dbSel.value;
    idIn.disabled = !dbSel.value;
    refreshFlags();
  }

  function auditRow(e) {
    const lines = auditLines(e);
    return h('tr', { 'data-seq': String(e.seq) },
      h('td', {}, timeEl(e.at)), h('td', {}, e.actor), h('td', {}, auditWord('action', e.action)), h('td', {}, auditWord('outcome', e.outcome)),
      h('td', {}, e.file || ''), h('td', { class: 'wrap' }, e.code === 'elevate.used' ? t('adm.audit.subject.request') : e.id),
      h('td', {}, lines.length ? h('ul', { class: 'plain audit-lines' }, lines.map((l) => h('li', {}, l))) : ((e.fields || []).length ? t('act.audit.fields', { list: e.fields.join(t('sep.comma')) }) : '')));
  }

  async function showAudit(cursor) {
    const p = auditPath({ db: dbSel.value, file: fileSel.value, id: idIn.value.trim(), user: userIn.value.trim(), from: localInputToIso(fromIn.value), to: localInputToIso(toIn.value), cursor });
    const r = await call('GET', p);
    if (!r.ok) return mount(auditOut, errorBox(problemText(r)));
    mount(auditOut);
    if (!cursor) auditBody.replaceChildren();
    for (const e of r.data.items) auditBody.append(auditRow(e));
    nextCursor = r.data.next || null;
    mount(auditMore, nextCursor ? button(t('adm.audit.more'), () => showAudit(nextCursor), { id: 'audit-more' }) : h('p', {}, auditBody.children.length ? t('adm.audit.end') : t('adm.audit.none')));
    say(status, t('act.audit.shown', { n: r.data.items.length }));
  }

  // ---- the check of the chain
  async function verify(scope) {
    const r = await call('GET', scope ? `/dbs/${enc(scope)}/audit/verify` : '/system/audit/verify');
    const v = verifyWords(scope || t('act.verify.system_scope'), r);
    mount(verifyOut, h('p', { class: v.ok ? 'ok' : 'error', role: v.ok ? null : 'alert' }, v.text), v.head ? h('p', {}, rich('act.verify.head', { head: h('code', { id: 'verify-head', class: 'wrap' }, v.head) })) : null);
  }

  const filters = h('form', { class: 'toolbar filters', id: 'audit-form', onsubmit: (e) => { e.preventDefault(); showAudit(null); } },
    field('audit-db', t('act.audit.whose'), dbSel), field('audit-file', t('adm.audit.f.file'), fileSel), field('audit-id', t('adm.audit.f.id'), idIn, t('act.audit.id_hint')),
    field('audit-user', t('act.audit.person'), userIn), field('audit-from', t('act.audit.from'), fromIn), field('audit-to', t('act.audit.to'), toIn),
    h('button', { type: 'submit', class: 'primary', id: 'audit-search' }, t('adm.audit.show')),
    button(t('action.activity.audit.record.label'), () => { if (flags().hasRecord) showAudit(null); else say(status, t('act.audit.need_record'), true); }, { id: 'audit-record' }));
  dbSel.addEventListener('change', loadFiles);
  for (const el of [fileSel, idIn]) { el.addEventListener('input', refreshFlags); el.addEventListener('change', refreshFlags); }

  mount(main,
    h('h1', {}, t('page.activity')),
    elevationNote(),
    status,
    h('section', { class: 'card', id: 'sessions-section' }, h('h2', {}, t('act.sessions.title')), h('p', {}, t('act.sessions.intro')), sessBox),
    h('section', { class: 'card', id: 'locks-section' }, h('h2', {}, t('act.locks.title')),
      h('p', {}, t('act.locks.intro')),
      h('div', { class: 'toolbar' }, field('locks-db', t('adm.users.f.db'), locksDb), button(t('act.locks.show'), loadLocks, { id: 'locks-show' })), lockBox),
    h('section', { class: 'card', id: 'audit-section' }, h('h2', {}, t('act.audit.title')),
      h('p', {}, t('act.audit.intro')),
      filters, auditOut,
      h('div', { class: 'scroll' }, h('table', { id: 'audit-table' }, h('thead', {}, h('tr', {}, ['time', 'who', 'what', 'result', 'file', 'subject', 'changed'].map((c) => h('th', {}, t(`act.audit.col.${c}`))))), auditBody)), auditMore),
    h('section', { class: 'card', id: 'verify-section' }, h('h2', {}, t('act.verify.title')),
      h('p', {}, t('act.verify.intro')),
      h('div', { class: 'toolbar' }, button(t('act.verify.db'), () => verify(dbSel.value), { id: 'verify-db', disabled: !dbSel.value ? true : null }), button(t('act.verify.system'), () => verify(''), { id: 'verify-system' })), verifyOut));
  const syncVerify = () => { const b = document.getElementById('verify-db'); if (b) b.disabled = !dbSel.value; };
  dbSel.addEventListener('change', syncVerify);
  await Promise.all([loadSessions(), loadLocks(), loadFiles()]);
  syncVerify();
  useTable(ACTIVITY, {
    refresh: async () => { await Promise.all([loadSessions(), loadLocks()]); },
    'audit.show': () => showAudit(null),
    'audit.record': () => showAudit(null),
    'verify.db': () => verify(dbSel.value),
    'verify.system': () => verify(''),
  }, flags());
  main.focus();
}
