// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The pages for administration: admin mode (elevation), the audit viewer, users and grants,
// settings, tokens. The administration pages work only while the session is in admin mode; out
// of it they show why, and the form to enter it.  Every text is a catalog message (`adm.*`).

import { applySession, call, hooks, isAdmin, isElevated, listAll, loadRoles, session } from './api.js';
import { auditWord, noteText, rightName, roleName } from './adminlib.js';

/** The scopes a token may be given besides `read`, which every token has. */
const TOKEN_SCOPES = ['create', 'update', 'delete', 'run', 'deploy'];
import { announce, button, enc, errorBox, field, h, input, mount, problemText, timeEl } from './dom.js';
import { has, t } from './i18n.js';
import { appsCard } from './oauth.js';

function select(options, value, label) {
  return h('select', {}, options.map((o) => h('option', { value: o, selected: o === value ? true : null }, label ? label(o) : o)));
}

// ---- admin mode ----------------------------------------------------------------------------

/** The form that enters admin mode: the admin password and a code from the authenticator app. */
export function elevateForm(done) {
  const pw = input({ type: 'password', autocomplete: 'off' });
  const code = input({ inputmode: 'numeric', autocomplete: 'one-time-code', maxlength: '6' });
  const msg = h('div', { id: 'elevate-message', role: 'status' });
  // Enter in either field submits the form, whatever the browser's own implicit submission does
  // (the keyboard alone enters admin mode).
  const enterSubmits = (e) => {
    if (e.key !== 'Enter') return;
    e.preventDefault();
    const f = e.target.form || e.target.closest('form');
    if (f && f.requestSubmit) f.requestSubmit();
  };
  pw.addEventListener('keydown', enterSubmits);
  code.addEventListener('keydown', enterSubmits);
  return h('form', { class: 'card narrow', id: 'elevate-form', onsubmit: async (e) => {
    e.preventDefault();
    const r = await call('POST', '/system/session/elevate', { admin_password: pw.value, code: code.value.trim() });
    if (r.ok) {
      applySession(r.data);
      await loadRoles();
      hooks.sessionChanged();
      announce(t('adm.elevate.on_said'));
      done();
    } else {
      pw.value = '';
      mount(msg, errorBox(problemText(r)));
    }
  } },
  h('h2', {}, t('adm.elevate.title')),
  h('p', {}, t('adm.elevate.intro')),
  field('elevate-password', t('adm.elevate.password'), pw), field('elevate-code', t('adm.elevate.code'), code), msg,
  h('button', { type: 'submit', class: 'primary', id: 'elevate-go' }, t('adm.elevate.go')));
}

/** The page for entering admin mode, reached from the bar. */
export function elevatePage(main, back) {
  if (!isAdmin()) {
    return mount(main, h('h1', {}, t('page.elevate')), h('p', { id: 'not-admin' }, t('adm.elevate.not_admin')));
  }
  if (isElevated()) return mount(main, h('h1', {}, t('page.elevate')), h('p', {}, t('adm.elevate.already')));
  mount(main, h('h1', {}, t('page.elevate')), elevateForm(() => { location.hash = back || '#/'; }));
  main.querySelector('input')?.focus();
}

/**
 * Runs `render` when the session is in admin mode; otherwise shows the plain reason this page is
 * out of reach (and, for an admin, the form to enter admin mode that then draws the page).
 */
export function requireAdmin(main, title, render) {
  if (isElevated()) return render();
  if (!isAdmin()) {
    return mount(main, h('h1', {}, title), h('p', { class: 'locked', id: 'admin-locked' }, t('adm.locked.not_admin')));
  }
  mount(main, h('h1', {}, title),
    h('p', { class: 'locked', id: 'admin-locked' }, t('adm.locked.own_rights')),
    elevateForm(() => render()));
  main.querySelector('input')?.focus();
}

// ---- audit ---------------------------------------------------------------------------------

/** The audit viewer of a database, or of the system database when `db` is null. */
export function auditPage(main, db) {
  return requireAdmin(main, db ? t('adm.audit.title_db', { db }) : t('adm.audit.title_system'), () => auditBody(main, db));
}

async function auditBody(main, db) {
  let files = [];
  if (db) {
    const f = await listAll(`/dbs/${enc(db)}/files`);
    if (f.ok) files = f.data.items.map((x) => x.name);
  }
  const fileSel = select([''].concat(files), '');
  const idIn = input();
  const userIn = input();
  const fromIn = input({ placeholder: '2026-11-23T00:00:00Z' });
  const toIn = input({ placeholder: '2026-11-24T00:00:00Z' });
  const out = h('div', { id: 'audit-out' });
  const tbody = h('tbody', {});
  const more = h('div', {});
  let query = '';

  async function load(cursor) {
    const q = new URLSearchParams(query);
    q.set('page_size', '50');
    if (cursor) q.set('cursor', cursor);
    const path = db ? `/dbs/${enc(db)}/audit?${q}` : `/system/audit?${q}`;
    const r = await call('GET', path);
    if (!r.ok) return mount(out, errorBox(problemText(r)));
    mount(out);
    for (const e of r.data.items) {
      tbody.append(h('tr', {}, h('td', {}, String(e.seq)), h('td', {}, timeEl(e.at)), h('td', {}, e.actor), h('td', {}, auditWord('action', e.action)), h('td', {}, auditWord('outcome', e.outcome)), h('td', {}, e.file || ''), h('td', {}, e.code === 'elevate.used' ? t('adm.audit.subject.request') : e.id), h('td', {}, (e.fields || []).join(t('sep.comma'))), h('td', {}, noteText(e))));
    }
    mount(more, r.data.next ? button(t('adm.audit.more'), () => load(r.data.next), { id: 'audit-more' }) : h('p', {}, tbody.children.length ? t('adm.audit.end') : t('adm.audit.none')));
    announce(t('adm.audit.loaded', { n: r.data.items.length }));
  }

  const form = h('form', { class: 'toolbar filters', onsubmit: (e) => {
    e.preventDefault();
    const q = new URLSearchParams();
    if (fileSel.value) q.set('file', fileSel.value);
    if (idIn.value) q.set('id', idIn.value);
    if (userIn.value) q.set('user', userIn.value);
    if (fromIn.value) q.set('from', fromIn.value);
    if (toIn.value) q.set('to', toIn.value);
    query = q.toString();
    tbody.replaceChildren();
    load(0);
  } },
  db ? field('audit-file', t('adm.audit.f.file'), fileSel) : null, db ? field('audit-id', t('adm.audit.f.id'), idIn) : null, field('audit-user', t('adm.audit.f.user'), userIn),
  field('audit-from', t('adm.audit.f.from'), fromIn), field('audit-to', t('adm.audit.f.to'), toIn), h('button', { type: 'submit', class: 'primary', id: 'audit-search' }, t('adm.audit.show')));

  mount(main,
    h('nav', { 'aria-label': t('crumbs.label'), class: 'crumbs' }, h('a', { href: '#/' }, t('nav.databases')), ' / ', db ? h('a', { href: `#/db/${enc(db)}` }, db) : t('adm.audit.crumb_system'), ' / ', t('adm.audit.crumb')),
    h('h1', {}, db ? t('adm.audit.title_db', { db }) : t('adm.audit.heading_system')),
    form, out,
    h('div', { class: 'scroll' }, h('table', { id: 'audit-table' }, h('thead', {}, h('tr', {}, ['no', 'time', 'who', 'action', 'outcome', 'file', 'subject', 'fields', 'detail'].map((c) => h('th', {}, t(`adm.audit.col.${c}`))))), tbody)), more);
  await load(0);
  main.focus();
}

// ---- users and grants ----------------------------------------------------------------------

function parseLines(text, toValue) {
  const o = {};
  for (const line of text.split('\n').map((l) => l.trim()).filter(Boolean)) {
    const i = line.lastIndexOf(':');
    if (i < 1) throw new Error(t('adm.users.line_bad', { line }));
    o[line.slice(0, i).trim()] = line.slice(i + 1).split(',').map((s) => s.trim()).filter(Boolean).map(toValue);
  }
  return o;
}

export function usersPage(main) {
  return requireAdmin(main, t('adm.users.title'), () => usersBody(main));
}

async function usersBody(main) {
  await loadRoles();
  const r = await call('GET', '/system/users');
  if (!r.ok) return mount(main, errorBox(problemText(r)));
  const result = h('div', { id: 'user-result', role: 'status' });
  const refresh = () => usersPage(main);
  const show = (rr, okText) => {
    const target = document.getElementById('user-result') || result; // the page may have been redrawn
    if (!rr.ok) return mount(target, errorBox(problemText(rr)));
    mount(target, h('p', { class: 'ok' }, okText), rr.data && rr.data.one_time_password ? h('p', {}, t('adm.users.otp'), h('code', { id: 'one-time' }, rr.data.one_time_password)) : null);
    announce(okText);
  };
  const dbs = Object.keys(session.roles);
  const pending = h('div', {});

  const rows = r.data.items.map((u) => {
    const grants = Object.entries(u.grants || {}).map(([d, g]) => `${d}: ${roleName(g.role)}`).join('; ');
    const live = u.state !== 'removed';
    return h('tr', { 'data-user': u.name },
      h('td', {}, u.name, u.role === 'admin' ? h('span', { class: 'tag' }, t('rolename.admin')) : null),
      h('td', {}, u.display), h('td', {}, has(`user.state.${u.state}`) ? t(`user.state.${u.state}`) : u.state), h('td', {}, u.totp_enrolled ? t('word.yes') : t('word.no')), h('td', {}, u.role === 'admin' ? (u.admin_password_set ? t('adm.users.pw_set') : t('adm.users.pw_not_yet')) : '-'), h('td', {}, grants),
      h('td', { class: 'actions' },
        h('button', { type: 'button', class: 'small', 'data-action': 'edit-grant', onclick: () => fillGrant(u.name) }, t('adm.users.edit_grant')),
        live ? [
          button(u.state === 'locked' ? t('adm.users.unlock') : t('adm.users.lock'), async () => { show(await call('PATCH', `/system/users/${enc(u.name)}`, { locked: u.state !== 'locked' }), t('adm.users.updated', { name: u.name })); }, { 'data-action': 'lock' }),
          button(t('adm.users.reset_password'), async () => { show(await call('PATCH', `/system/users/${enc(u.name)}`, { reset_password: true }), t('adm.users.new_otp', { name: u.name })); }, { 'data-action': 'reset' }),
          button(u.role === 'admin' ? t('adm.users.take_admin') : t('adm.users.give_admin'), async () => {
            const rr = await call('PATCH', `/system/users/${enc(u.name)}`, { role: u.role === 'admin' ? 'none' : 'admin' });
            if (rr.ok) refresh(); else show(rr, '');
          }, { 'data-action': 'role' }),
          u.role === 'admin' ? button(t('adm.users.forget_admin'), async () => { show(await call('PATCH', `/system/users/${enc(u.name)}`, { reset_admin_password: true }), t('adm.users.new_admin_pw', { name: u.name })); }, { 'data-action': 'reset-admin-password' }) : null,
          button(t('adm.users.remove'), () => {
            mount(pending, h('p', {}, t('adm.users.remove_ask', { name: u.name })),
              button(t('adm.users.remove_yes'), async () => { const rr = await call('DELETE', `/system/users/${enc(u.name)}`); if (rr.ok) refresh(); else show(rr, ''); }, { id: 'confirm-remove', class: 'danger' }),
              button(t('confirm.cancel'), () => mount(pending)));
          }, { 'data-action': 'remove' })] : null));
  });

  // The grant form.
  const names = r.data.items.filter((u) => u.state !== 'removed').map((u) => u.name);
  const userSel = select(names, names[0]);
  const dbSel = select(dbs, dbs[0]);
  const roleSel = select(['user', 'developer'], 'user', roleName);
  const filesTa = h('textarea', { rows: '3', placeholder: t('adm.users.f.files_ph') });
  const decTa = h('textarea', { rows: '2', placeholder: t('adm.users.f.decrypt_ph') });
  function fillGrant(name) {
    userSel.value = name;
    const u = r.data.items.find((x) => x.name === name);
    const g = u && u.grants && dbSel.value ? u.grants[dbSel.value] : null;
    if (g) {
      roleSel.value = g.role;
      filesTa.value = Object.entries(g.files || {}).map(([f, v]) => `${f}: ${v.join(', ')}`).join('\n');
      decTa.value = Object.entries(g.decrypt || {}).map(([f, v]) => `${f}: ${v.join(', ')}`).join('\n');
    }
    userSel.focus();
  }
  const grantForm = dbs.length && names.length ? h('form', { class: 'card', id: 'grant-form', onsubmit: async (e) => {
    e.preventDefault();
    let body;
    try { body = { role: roleSel.value, files: parseLines(filesTa.value, String), decrypt: parseLines(decTa.value, String) }; } catch (err) { return mount(result, errorBox(err.message)); }
    const rr = await call('PUT', `/system/users/${enc(userSel.value)}/grants/${enc(dbSel.value)}`, body);
    if (rr.ok) { show(rr, t('adm.users.grant_saved', { user: userSel.value, db: dbSel.value })); } else show(rr, '');
  } }, h('h2', {}, t('adm.users.grant')),
  field('grant-user', t('adm.users.f.user'), userSel), field('grant-db', t('adm.users.f.db'), dbSel),
  field('grant-role', t('adm.users.f.role'), roleSel, t('adm.users.f.role_hint')),
  field('grant-files', t('adm.users.f.files'), filesTa),
  field('grant-decrypt', t('adm.users.f.decrypt'), decTa),
  h('div', { class: 'toolbar' }, h('button', { type: 'submit', class: 'primary', id: 'grant-save' }, t('adm.users.grant_save')),
    button(t('adm.users.grant_remove'), async () => { const rr = await call('DELETE', `/system/users/${enc(userSel.value)}/grants/${enc(dbSel.value)}`); if (rr.ok) refresh(); else show(rr, ''); }, { id: 'grant-remove' }))) : null;

  // The new-user form.
  const nn = input();
  const nd = input();
  const np = input({ type: 'password', autocomplete: 'new-password' });
  const na = h('input', { type: 'checkbox' });
  const createForm = h('form', { class: 'card', id: 'user-form', onsubmit: async (e) => {
    e.preventDefault();
    const body = { name: nn.value.trim() };
    if (nd.value) body.display = nd.value;
    if (np.value) body.password = np.value;
    if (na.checked) body.role = 'admin';
    const rr = await call('POST', '/system/users', body);
    if (rr.ok) { await refresh(); show(rr, t('adm.users.created', { name: body.name })); } else show(rr, '');
  } }, h('h2', {}, t('adm.users.new')), field('new-user-name', t('adm.users.f.name'), nn), field('new-user-display', t('adm.users.f.display'), nd),
  field('new-user-password', t('adm.users.f.password'), np),
  field('new-user-admin', t('adm.users.f.admin'), na),
  h('button', { type: 'submit', class: 'primary', id: 'create-user' }, t('adm.users.create')));

  mount(main, h('h1', {}, t('adm.users.title')),
    h('div', { class: 'scroll' }, h('table', { id: 'users-table' }, h('thead', {}, h('tr', {}, ['name', 'display', 'state', 'factor', 'adminpw', 'grants', ''].map((c) => h('th', {}, c ? t(`adm.users.col.${c}`) : '')))), h('tbody', {}, rows))),
    pending, result, grantForm, createForm);
  main.focus();
}

// ---- settings ------------------------------------------------------------------------------

export function settingsPage(main) {
  return requireAdmin(main, t('adm.settings.title'), () => settingsBody(main));
}

async function settingsBody(main) {
  await loadRoles();
  const sys = await call('GET', '/system/settings');
  if (!sys.ok) return mount(main, errorBox(problemText(sys)));
  const result = h('div', { id: 'settings-result', role: 'status' });
  const secs = input({ value: String(sys.data.elevate_window_seconds), inputmode: 'numeric' });
  const windowForm = h('form', { class: 'card', id: 'window-form', onsubmit: async (e) => {
    e.preventDefault();
    const rr = await call('PATCH', '/system/settings', { elevate_window_seconds: Number(secs.value) });
    if (rr.ok) { mount(result, h('p', { class: 'ok' }, t('adm.settings.window_now', { secs: rr.data.elevate_window_seconds }))); announce(t('adm.settings.saved')); } else mount(result, errorBox(problemText(rr)));
  } }, h('h2', {}, t('page.elevate')), field('elevate-window', t('adm.settings.window'), secs, t('adm.settings.window_hint')),
  h('button', { type: 'submit', class: 'primary', id: 'save-window' }, t('adm.settings.save')));
  const dbForms = [];
  for (const db of Object.keys(session.roles)) {
    const s = await call('GET', `/dbs/${enc(db)}/settings`);
    if (!s.ok) { dbForms.push(errorBox(problemText(s))); continue; }
    const box = h('input', { type: 'checkbox', checked: s.data.users_read_raw ? true : null });
    dbForms.push(h('form', { class: 'card', 'data-db': db, onsubmit: async (e) => {
      e.preventDefault();
      const rr = await call('PATCH', `/dbs/${enc(db)}/settings`, { users_read_raw: box.checked });
      if (rr.ok) { mount(result, h('p', { class: 'ok' }, t(rr.data.users_read_raw ? 'adm.settings.raw_may' : 'adm.settings.raw_may_not', { db }))); announce(t('adm.settings.saved')); } else mount(result, errorBox(problemText(rr)));
    } }, h('h2', {}, db),
    field(`raw-${db}`, t('adm.settings.raw'), box, t('adm.settings.raw_hint')),
    h('button', { type: 'submit', class: 'primary', 'data-action': 'save-db-settings' }, t('adm.settings.save'))));
  }
  mount(main, h('h1', {}, t('adm.settings.title')), windowForm, h('h2', {}, t('nav.databases')), dbForms, result);
  main.focus();
}

// ---- tokens --------------------------------------------------------------------------------

export async function tokensPage(main) {
  await loadRoles();
  const all = isElevated() && new URLSearchParams(location.hash.split('?')[1] || '').get('all') === 'true';
  const r = await call('GET', `/system/tokens${all ? '?all=true' : ''}`);
  if (!r.ok) return mount(main, errorBox(problemText(r)));
  const result = h('div', { id: 'token-result', role: 'status' });
  const dbs = Object.entries(session.roles).filter(([, role]) => role).map(([d]) => d);
  const dbSel = select(dbs, dbs[0]);
  const roleSel = select(['user', 'developer'], 'user', roleName);
  const nameIn = input();
  const days = input({ value: '90', inputmode: 'numeric' });
  const userIn = input({ placeholder: t('adm.tokens.yourself') });
  const scopeBoxes = TOKEN_SCOPES.map((s) => h('input', { type: 'checkbox', value: s, id: `token-scope-${s}`, 'aria-label': rightName(s) }));
  const rows = r.data.items.map((tok) => h('tr', {}, h('td', {}, tok.id), h('td', {}, tok.name), h('td', {}, tok.user), h('td', {}, tok.db), h('td', {}, roleName(tok.role)), h('td', {}, (tok.scopes || []).map(rightName).join(t('sep.comma'))), h('td', {}, timeEl(tok.expires_at)),
    h('td', {}, tok.revoked ? t('access.token.revoked') : button(t('adm.tokens.revoke'), async () => {
      const rr = await call('DELETE', `/system/tokens/${enc(tok.id)}`);
      if (rr.ok) tokensPage(main); else mount(result, errorBox(problemText(rr)));
    }, { 'data-action': 'revoke' }))));
  const form = dbs.length ? h('form', { class: 'card', id: 'token-form', onsubmit: async (e) => {
    e.preventDefault();
    const body = { db: dbSel.value, role: roleSel.value, name: nameIn.value, days: Number(days.value), scopes: ['read', ...scopeBoxes.filter((b) => b.checked).map((b) => b.value)] };
    if (userIn.value) body.user = userIn.value.trim();
    const rr = await call('POST', '/system/tokens', body);
    if (!rr.ok) return mount(result, errorBox(problemText(rr)));
    await tokensPage(main);
    mount(document.getElementById('token-result'), h('p', { class: 'ok' }, t('adm.tokens.created')), h('p', {}, h('code', { id: 'new-token', class: 'wrap' }, rr.data.token)));
    announce(t('adm.tokens.created_said'));
  } }, h('h2', {}, t('adm.tokens.new')), field('token-db', t('adm.users.f.db'), dbSel), field('token-role', t('adm.tokens.f.role'), roleSel), field('token-name', t('adm.tokens.f.name'), nameIn),
  h('fieldset', { class: 'field', id: 'token-scopes' }, h('legend', {}, t('adm.tokens.f.scopes')), scopeBoxes.map((b) => h('label', { class: 'inline' }, b, ' ', rightName(b.value)))),
  field('token-days', t('adm.tokens.f.days'), days), isElevated() ? field('token-user', t('adm.tokens.f.user'), userIn) : null,
  h('button', { type: 'submit', class: 'primary', id: 'create-token' }, t('adm.tokens.create'))) : null;
  mount(main, h('h1', {}, all ? t('adm.tokens.title_all') : t('adm.tokens.title_mine')),
    isElevated() ? h('p', {}, h('a', { href: all ? '#/tokens' : '#/tokens?all=true' }, all ? t('adm.tokens.show_mine') : t('adm.tokens.show_all'))) : null,
    r.data.items.length ? h('div', { class: 'scroll' }, h('table', { id: 'tokens-table' }, h('thead', {}, h('tr', {}, ['id', 'name', 'user', 'db', 'role', 'scopes', 'expires', ''].map((c) => h('th', {}, c ? t(`adm.tokens.col.${c}`) : '')))), h('tbody', {}, rows))) : h('p', {}, t('adm.tokens.none')),
    result, form, await appsCard(() => tokensPage(main)));
  main.focus();
}
