// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The pages every user sees: sign-in (with the first-sign-in password change and the second
// factor), databases, files, the record browser and the record editor.  Every text is a catalog
// message (`pg.*`).

import { applySession, atLeast, call, isAdmin, isElevated, listAll, loadRoles, session } from './api.js';
import { announce, button, enc, errorBox, field, h, input, mount, problemText, rich } from './dom.js';
import { roleName } from './adminlib.js';
import { t } from './i18n.js';
import { appCards, appsList } from './forms.js';
import { approvalNotice } from './approvals.js';
import { toSvg } from './qr.js';

// ---- sign-in -------------------------------------------------------------------------------

export function signinPage(main, done) {
  const again = () => signinPage(main, done);
  switch (session.state) {
    case 'active': return done();
    case 'password_change': return passwordForm(main, again);
    case 'mfa_required': return codeForm(main, again);
    case 'mfa_enrol': return enrolForm(main, again);
    case 'admin_password': return adminPasswordForm(main, again);
    default: return loginForm(main, again);
  }
}

/** The first sign-in of someone who holds the admin role has three steps; this shows which one this is. */
function steps(current) {
  if (!isAdmin()) return null;
  const all = ['password_change', 'mfa_enrol', 'admin_password'];
  return h('ol', { class: 'steps', 'aria-label': t('pg.steps.label') }, all.map((id) => h('li', { 'aria-current': id === current ? 'step' : null, class: id === current ? 'current' : null }, t(`pg.steps.${id}`))));
}

function submitForm(main, title, intro, controls, submitText, run, step) {
  const msg = h('div', { id: 'form-message' });
  const form = h('form', { class: 'card narrow', onsubmit: async (e) => {
    e.preventDefault();
    const r = await run();
    if (r && !r.ok) mount(msg, errorBox(problemText(r)));
  } }, h('h1', {}, title), step ? steps(step) : null, intro ? h('p', {}, intro) : null, controls, msg, h('button', { type: 'submit', class: 'primary' }, submitText));
  mount(main, form);
  const first = form.querySelector('input');
  if (first) first.focus(); else main.focus();
}

function adminPasswordForm(main, again) {
  const pw = input({ type: 'password', autocomplete: 'current-password' });
  const n1 = input({ type: 'password', autocomplete: 'off' });
  const n2 = input({ type: 'password', autocomplete: 'off' });
  submitForm(main, t('pg.adminpw.title'),
    t('pg.adminpw.intro'),
    [field('ap-password', t('pg.adminpw.signin_pw'), pw), field('ap-new', t('pg.adminpw.new'), n1), field('ap-new2', t('pg.adminpw.new2'), n2)], t('pg.adminpw.go'), async () => {
      if (n1.value !== n2.value) return { ok: false, status: 0, data: { code: 'mismatch', detail: t('pg.adminpw.differ') } };
      const r = await call('POST', '/system/session/admin-password', { password: pw.value, admin_password: n1.value });
      if (r.ok) { applySession(r.data); again(); }
      return r;
    }, 'admin_password');
}

function loginForm(main, again) {
  const name = input({ autocomplete: 'username' });
  const pw = input({ type: 'password', autocomplete: 'current-password' });
  submitForm(main, t('page.signin'), null, [field('signin-name', t('pg.signin.name'), name), field('signin-password', t('pg.signin.password'), pw)], t('page.signin'), async () => {
    const r = await call('POST', '/system/session', { name: name.value.trim(), password: pw.value });
    if (r.ok) { applySession(r.data); again(); }
    return r;
  });
}

function passwordForm(main, again) {
  const cur = input({ type: 'password', autocomplete: 'current-password' });
  const n1 = input({ type: 'password', autocomplete: 'new-password' });
  const n2 = input({ type: 'password', autocomplete: 'new-password' });
  submitForm(main, t('pg.pw.title'), t('pg.pw.intro'),
    [field('pw-current', t('pg.pw.current'), cur), field('pw-new', t('pg.pw.new'), n1), field('pw-new2', t('pg.pw.new2'), n2)], t('pg.pw.go'), async () => {
      if (n1.value !== n2.value) return { ok: false, status: 0, data: { code: 'mismatch', detail: t('pg.pw.differ') } };
      const r = await call('POST', '/system/session/password', { current: cur.value, new: n1.value });
      if (r.ok) { applySession(r.data); again(); }
      return r;
    }, 'password_change');
}

function codeForm(main, again) {
  const code = input({ inputmode: 'numeric', autocomplete: 'one-time-code', maxlength: '6' });
  submitForm(main, t('pg.code.title'), t('pg.code.intro'), [field('totp-code', t('adm.elevate.code'), code)], t('pg.code.go'), async () => {
    const r = await call('POST', '/system/session/totp', { code: code.value.trim() });
    if (r.ok) { applySession(r.data); again(); }
    return r;
  });
}

function enrolForm(main, again) {
  const holder = h('div', { id: 'enrol' });
  const start = async () => {
    const r = await call('POST', '/system/session/totp', {});
    if (!r.ok) return mount(holder, errorBox(problemText(r)));
    const code = input({ inputmode: 'numeric', autocomplete: 'one-time-code', maxlength: '6' });
    let qr;
    try { qr = toSvg(r.data.uri); } catch (e) { qr = h('p', {}, t('pg.enrol.no_qr')); }
    const msg = h('div', { id: 'form-message' });
    mount(holder,
      h('p', {}, t('pg.enrol.scan')),
      qr,
      h('p', {}, rich('pg.enrol.secret', { secret: h('code', { id: 'enrol-secret' }, r.data.secret) })),
      h('p', {}, rich('pg.enrol.address', { uri: h('code', { id: 'enrol-uri', class: 'wrap' }, r.data.uri) })),
      h('form', { onsubmit: async (e) => {
        e.preventDefault();
        const v = await call('POST', '/system/session/totp', { code: code.value.trim() });
        if (v.ok) { applySession(v.data); again(); } else mount(msg, errorBox(problemText(v)));
      } }, field('enrol-code', t('pg.enrol.code'), code), msg, h('button', { type: 'submit', class: 'primary' }, t('confirm.confirm'))));
    code.focus();
  };
  mount(main, h('section', { class: 'card narrow' }, h('h1', {}, t('pg.enrol.title')), steps('mfa_enrol'),
    h('p', {}, t('pg.enrol.intro')), holder, button(t('pg.enrol.show'), start, { id: 'enrol-start', class: 'primary' })));
}

// ---- databases and files -------------------------------------------------------------------

export async function databasesPage(main) {
  const r = await loadRoles();
  if (!r.ok) return mount(main, errorBox(problemText(r)));
  const list = r.data.items;
  // AI agents' requests waiting for the person: a notice here, live, for a developer (only they can have any)
  const notice = list.some((d) => d.role === 'developer') ? approvalNotice() : null;
  mount(main, h('h1', {}, t('page.databases')), notice, list.length === 0
    ? h('p', {}, t('pg.db.none'))
    : h('ul', { class: 'cards' }, list.map((d) => h('li', {}, h('a', { href: `#/db/${enc(d.name)}`, class: 'card-link' }, h('strong', {}, d.name), h('span', { class: 'tag' }, d.role ? roleName(d.role) : t('pg.db.no_role_own')))))));
  main.focus();
}

/** What a user (not a developer) sees of a database: their own access, and where their applications will be. */
function accessPage(main, db) {
  const raw = session.rawRead[db];
  mount(main,
    h('nav', { 'aria-label': t('crumbs.label'), class: 'crumbs' }, h('a', { href: '#/' }, t('nav.databases')), ' / ', db),
    h('h1', {}, db),
    h('p', {}, rich('pg.access.you_are', { role: h('strong', {}, session.roles[db] ? roleName(session.roles[db]) : t('pg.access.no_role')) })),
    session.roles[db] === 'user'
      ? h('p', { id: 'user-access' }, t('pg.access.user_intro'), ' ', raw ? t('pg.access.raw_on') : t('pg.access.raw_off'))
      : h('p', { id: 'no-role' }, t('pg.access.none')),
    h('div', { class: 'toolbar' }, isAdmin() ? h('a', { href: `#/db/${enc(db)}/audit`, class: isElevated() ? 'button' : 'button disabled', title: isElevated() ? null : t('admin.reason.enter') }, t('pg.audit_link')) : null),
    h('div', { id: 'db-apps' }));
  appsList().then((all) => {
    const mine = all.filter((a) => a.db === db);
    const holder = document.getElementById('db-apps');
    if (holder && mine.length) mount(holder, h('h2', {}, t('pg.access.your_apps')), appCards(mine));
  });
  main.focus();
}

export async function filesPage(main, db) {
  if (!session.roles[db]) await loadRoles();
  if (!atLeast(db, 'developer')) return accessPage(main, db);
  const r = await listAll(`/dbs/${enc(db)}/files`);
  if (!r.ok) return mount(main, errorBox(problemText(r)));
  const msg = h('div', { id: 'form-message' });
  const rows = r.data.items.map((f) => h('tr', {},
    h('td', {}, h('a', { href: `#/db/${enc(db)}/f/${enc(f.name)}` }, f.name)),
    h('td', {}, f.sensitive ? h('span', { class: 'tag warn' }, t('pg.files.sensitive')) : '', ' ', f.encrypted.length ? h('span', { class: 'tag' }, t('pg.files.encrypted', { list: f.encrypted.join(t('sep.comma')) })) : ''),
    h('td', {}, f.rights.join(t('sep.comma'))),
    h('td', {}, h('a', { href: `#/db/${enc(db)}/report/${enc(f.name)}`, class: 'report-link', 'aria-label': t('pg.files.report_aria', { file: f.name }) }, t('pg.files.report')), ' ', h('a', { href: `/console/sheet.html#/db/${enc(db)}/f/${enc(f.name)}`, class: 'sheet-link', 'aria-label': t('pg.files.sheet_aria', { file: f.name }) }, t('page.sheet'))),
    isElevated() ? h('td', {}, button(f.sensitive ? t('pg.files.audit_stop') : t('pg.files.audit_start'), async () => {
      const p = await call('PATCH', `/dbs/${enc(db)}/files/${enc(f.name)}`, { sensitive: !f.sensitive });
      if (p.ok) filesPage(main, db); else mount(msg, errorBox(problemText(p)));
    }, { 'data-action': 'toggle-sensitive' })) : null));
  const name = input();
  const create = atLeast(db, 'developer')
    ? h('form', { class: 'card', onsubmit: async (e) => {
      e.preventDefault();
      const p = await call('POST', `/dbs/${enc(db)}/files`, { name: name.value });
      if (p.ok) filesPage(main, db); else mount(msg, errorBox(problemText(p)));
    } }, h('h2', {}, t('pg.files.new')), field('new-file-name', t('adm.tokens.f.name'), name), h('button', { type: 'submit', class: 'primary' }, t('pg.files.create')))
    : null;
  mount(main,
    h('nav', { 'aria-label': t('crumbs.label'), class: 'crumbs' }, h('a', { href: '#/' }, t('nav.databases')), ' / ', db),
    h('h1', {}, t('pg.files.title', { db })),
    h('div', { class: 'toolbar' }, h('a', { href: `#/db/${enc(db)}/project`, class: 'button primary', id: 'project-link' }, t('prj.link')), ' ', h('a', { href: `#/db/${enc(db)}/model`, class: 'button', id: 'model-link' }, t('dm.link')), ' ', h('a', { href: `#/db/${enc(db)}/reports`, class: 'button', id: 'reports-link' }, t('rv.list.title')), ' ', h('a', { href: `#/db/${enc(db)}/dashboards`, class: 'button', id: 'dashboards-link' }, t('dash.list.title')), ' ', isAdmin() ? h('a', { href: `#/db/${enc(db)}/audit`, class: isElevated() ? 'button' : 'button disabled', title: isElevated() ? null : t('admin.reason.enter') }, t('pg.audit_link')) : null),
    r.data.items.length === 0 ? h('p', {}, t('pg.files.none')) : h('div', { class: 'scroll' }, h('table', {}, h('thead', {}, h('tr', {}, h('th', {}, t('adm.audit.f.file')), h('th', {}, t('pg.files.col.flags')), h('th', {}, t('pg.files.col.rights')), h('th', {}, t('pg.files.col.open')), isElevated() ? h('th', {}, t('pg.files.col.audit')) : null)), h('tbody', {}, rows))),
    msg, create);
  main.focus();
}

// ---- records (their own module) --------------------------------------------------------------

export { recordPage, recordsPage } from './records.js';
