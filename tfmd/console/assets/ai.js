// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The AI helper (ai-helper design): the person's panel - ask the data, explain, draft BASIC - and the
// administration page (providers, standing texts, limits, each database's switch).  Both use only the
// public API (`/dbs/{db}/ai/...`, `/system/ai/...`).  Everything the model returned is shown as text: a query tree
// as its sentence, run only when the person presses Run (a separate request, as themself); a draft with
// the checker's findings and the diff, saved by nobody.  The standing text is never on the person's page:
// a preview says only that it is included in the size.  The admin page shows it, in admin mode only.
// A key is typed once and never shown again.  Every text is a catalog message (`ai.*`).

import { call, listAll } from './api.js';
import { button, enc, errorBox, field, h, input, mount, problemText } from './dom.js';
import { t } from './i18n.js';
import { useTable } from './actionui.js';
import { requireAdmin } from './admin.js';
import { elevationNote, helpBubble, runPlan, say, sayResult } from './adminui.js';
import { plan } from './adminlib.js';
import { AI, AIADMIN } from './tables.js';

const onAi = (prefix) => String(location.hash).startsWith(prefix);

// The database the person was last working in, so the helper opens on it from any page.
let remembered = null;
export function rememberDb(db) { remembered = db; }

const area = (id, rows) => h('textarea', { id, rows: String(rows), spellcheck: 'false' });

/** A table of a query answer, as text. */
function answerTable(a) {
  const cols = (a.columns || []).map((c) => c.heading || c.name);
  const cell = (v) => (Array.isArray(v) ? v.map(cell).join(t('sep.comma')) : v === null || v === undefined ? '' : String(v));
  return h('table', { class: 'grid', id: 'ai-answer' },
    h('thead', {}, h('tr', {}, cols.map((c) => h('th', {}, c)))),
    h('tbody', {}, (a.rows || []).slice(0, 200).map((r) => h('tr', {}, r.map((v) => h('td', {}, cell(v)))))));
}

// ---- the person's panel -----------------------------------------------------------------------------

export async function aiPage(main, wanted) {
  const dr = await listAll('/dbs');
  if (!onAi('#/ai')) return;
  if (!dr.ok) return mount(main, errorBox(problemText(dr)));
  const dbs = dr.data.items.filter((d) => d.role).map((d) => d.name);
  const db = dbs.includes(wanted) ? wanted : dbs.includes(remembered) ? remembered : dbs[0];
  if (!db) return mount(main, h('h1', {}, t('page.ai')), h('p', {}, t('ai.no_database')));
  remembered = db;
  const sr = await call('GET', `/dbs/${enc(db)}/ai`);
  if (!onAi('#/ai')) return;
  if (!sr.ok) return mount(main, h('h1', {}, t('page.ai')), errorBox(problemText(sr)));
  const st = sr.data;
  const out = h('div', { id: 'ai-out', role: 'status' });
  const pick = h('select', { id: 'ai-db', 'aria-label': t('ai.database') }, dbs.map((d) => h('option', { value: d, selected: d === db }, d)));
  pick.addEventListener('change', () => { location.hash = `#/ai/${enc(pick.value)}`; });

  const header = [h('h1', {}, t('page.ai')), h('p', {}, t('ai.intro')), h('p', {}, h('label', { for: 'ai-db' }, t('ai.database')), ' ', pick)];
  if (!st.available) {
    return mount(main, header,
      h('section', { class: 'card', id: 'ai-unavailable' }, h('h2', {}, t('ai.unavailable')),
        h('ul', { class: 'plain' }, st.reasons.map((r) => h('li', { 'data-code': r.code }, r.text))), h('p', {}, t('ai.ask_admin'))),
      h('p', {}, h('a', { href: '#/aiadmin' }, t('ai.admin_link'))));
  }
  const p = st.provider;
  const terms = h('section', { class: 'card', id: 'ai-terms' }, h('h2', {}, t('ai.terms_title', { name: p.name, model: p.model })),
    h('p', {}, t('ai.processed', { text: p.processed })), h('p', {}, t('ai.training', { text: p.training })),
    h('p', {}, t('ai.usage', { used: st.usage.tokens_today, limit: st.usage.tokens_per_day })), h('p', { class: 'crumbs' }, t('ai.standing_note')));
  const features = [['ask', st.features.ask], ['explain', st.features.explain], ['basic', st.features.basic]].filter(([, on]) => on).map(([f]) => f);
  if (!features.length) return mount(main, header, terms, h('p', {}, t('ai.no_feature')));

  const feature = h('select', { id: 'ai-feature', 'aria-label': t('ai.feature') }, features.map((f) => h('option', { value: f }, t(`ai.feature.${f}`))));
  const text = area('ai-text', 4);
  const extra = area('ai-extra', 5);
  const extraLabel = h('label', { for: 'ai-extra' }, '');
  const textLabel = h('label', { for: 'ai-text' }, '');
  const sync = () => {
    textLabel.textContent = t(`ai.text.${feature.value}`);
    extraLabel.textContent = t(`ai.extra.${feature.value}`);
    extra.parentElement.hidden = feature.value === 'ask';
  };
  const wrap = h('div', { class: 'field' }, extraLabel, extra);

  const show = (feat, d, preview) => {
    const kids = [];
    if (preview) {
      kids.push(h('h2', {}, t('ai.preview_title')), h('p', {}, t('ai.preview_size', { bytes: d.bytes, limit: d.request_bytes_limit, tokens: d.estimated_tokens })),
        h('p', { id: 'ai-standing-included' }, t('ai.preview_standing')), h('p', {}, t('ai.preview_question')), h('pre', { id: 'ai-preview-question' }, d.question),
        h('details', {}, h('summary', {}, t('ai.preview_instruction')), h('pre', {}, d.instruction)));
      return mount(out, kids);
    }
    kids.push(h('p', { class: 'crumbs' }, t('ai.used', { tokens: d.usage.tokens, calls: d.usage.calls, today: d.usage.tokens_today, limit: d.usage.tokens_per_day })));
    if (feat === 'ask') {
      if (!d.valid) kids.push(h('p', { class: 'error', id: 'ai-invalid' }, t('ai.ask.invalid', { why: d.problem })));
      else {
        const result = h('div', { id: 'ai-run-result' });
        kids.push(h('h2', {}, t('ai.ask.sentence')), h('pre', { id: 'ai-sentence' }, d.sentence), h('p', {}, t('ai.ask.not_run')),
          button(t('ai.ask.run'), async () => {
            const r = await call('POST', `/dbs/${enc(db)}/query`, { tree: d.tree });
            if (!r.ok) return mount(result, errorBox(problemText(r)));
            mount(result, h('p', {}, t('ai.ask.rows', { n: r.data.row_count })), answerTable(r.data));
          }, { id: 'ai-run', class: 'primary' }), result);
      }
    } else if (feat === 'explain') {
      kids.push(h('h2', {}, t('ai.explain.title')), h('pre', { id: 'ai-explanation', class: 'wrap' }, d.answer));
    } else {
      kids.push(h('h2', {}, t('ai.basic.code')), h('pre', { id: 'ai-code' }, d.code),
        h('p', { class: d.clean ? 'ok' : 'error', id: 'ai-clean' }, d.clean ? t('ai.basic.clean', { n: d.rounds }) : t('ai.basic.not_clean', { n: d.rounds })),
        d.diagnostics.length ? h('ul', { class: 'plain', id: 'ai-diagnostics' }, d.diagnostics.map((x) => h('li', {}, t('ai.basic.finding', { line: x.line, code: x.code, text: x.message })))) : null,
        d.diff ? h('details', {}, h('summary', {}, t('ai.basic.diff')), h('pre', { id: 'ai-diff' }, d.diff)) : null,
        h('p', {}, t('ai.basic.not_saved')));
    }
    mount(out, kids);
  };

  const send = async (preview) => {
    const feat = feature.value;
    const body = feat === 'basic' ? { request: text.value } : { question: text.value };
    if (extra.value.trim()) body[feat === 'basic' ? 'source' : 'material'] = extra.value;
    if (preview) body.preview = true;
    mount(out, h('p', {}, t('ai.waiting')));
    const r = await call('POST', `/dbs/${enc(db)}/ai/${feat}`, body);
    if (!onAi('#/ai')) return;
    if (!r.ok) return mount(out, errorBox(problemText(r)));
    show(feat, r.data, preview);
  };
  feature.addEventListener('change', sync);

  mount(main, header, terms,
    h('section', { class: 'card' },
      h('div', { class: 'field' }, h('label', { for: 'ai-feature' }, t('ai.feature')), feature),
      h('div', { class: 'field' }, textLabel, text), wrap,
      h('div', { class: 'toolbar' }, button(t('ai.preview'), () => send(true), { id: 'ai-preview' }), button(t('ai.send'), () => send(false), { id: 'ai-send', class: 'primary' }))),
    out, h('p', {}, h('a', { href: '#/aiadmin' }, t('ai.admin_link'))));
  sync();
  useTable(AI, { refresh: () => aiPage(main, db) }, {});
  main.focus();
}

// ---- administration -----------------------------------------------------------------------------------

export function aiAdminPage(main) {
  return requireAdmin(main, t('page.aiadmin'), () => adminBody(main));
}

const LIMITS = ['tokens_per_day', 'request_bytes', 'reply_bytes', 'timeout_seconds', 'max_answer_tokens', 'check_rounds'];

async function adminBody(main) {
  const [pr, dr] = await Promise.all([call('GET', '/system/ai/providers'), listAll('/dbs')]);
  if (!onAi('#/aiadmin')) return;
  if (!pr.ok) return mount(main, errorBox(problemText(pr)));
  const sr = await call('GET', '/system/ai/standing');
  const providers = pr.data.items;
  const limits = pr.data.limits;
  const dbs = dr.ok ? dr.data.items.map((d) => d.name) : [];
  const status = h('div', { id: 'ai-status', role: 'status' });
  const reload = () => adminBody(main);
  const finish = async (r, okText) => { if (r && r.ok) { await reload(); say(document.getElementById('ai-status') || status, okText); } else sayResult(status, r, ''); };

  // ---- providers
  const f = {
    name: input({ id: 'prov-name', maxlength: '64' }), kind: h('select', { id: 'prov-kind' }, ['openai', 'anthropic', 'ollama'].map((k) => h('option', { value: k }, t(`ai.kind.${k}`)))),
    address: input({ id: 'prov-address' }), model: input({ id: 'prov-model' }), key: h('input', { id: 'prov-key', type: 'password', autocomplete: 'off', spellcheck: 'false' }),
    processed: area('prov-processed', 2), training: area('prov-training', 2),
  };
  const fill = (p) => { f.name.value = p.name; f.kind.value = p.kind; f.address.value = p.address; f.model.value = p.model; f.key.value = ''; f.processed.value = p.processed; f.training.value = p.training; };
  const saveProvider = async (e) => {
    e.preventDefault();
    const body = { kind: f.kind.value, model: f.model.value.trim() };
    if (f.address.value.trim()) body.address = f.address.value.trim();
    if (f.key.value) body.key = f.key.value;
    if (f.processed.value.trim()) body.processed = f.processed.value.trim();
    if (f.training.value.trim()) body.training = f.training.value.trim();
    const name = f.name.value.trim();
    const lines = [t('ai.plan.provider.line1', { name, kind: f.kind.value, model: body.model }), body.key ? t('ai.plan.provider.key_new') : t('ai.plan.provider.key_keep'), t('ai.plan.provider.line3')];
    const pl = plan(t('ai.plan.provider.title', { name }), lines, 'PUT', `/system/ai/providers/${enc(name)}`, body, t('ai.plan.provider.confirm'));
    if (body.key) pl.expert = `PUT /api/v1/system/ai/providers/${enc(name)}\n${JSON.stringify({ ...body, key: t('ai.key_hidden') }, null, 1)}`;
    f.key.value = '';
    await finish(await runPlan(pl), t('ai.provider_saved', { name }));
  };
  const providerCard = (p) => h('li', { class: 'ai-provider', 'data-name': p.name },
    h('strong', {}, p.name), ' ', t('ai.provider.line', { kind: t(`ai.kind.${p.kind}`), model: p.model, address: p.address }),
    h('div', {}, t('ai.processed', { text: p.processed })), h('div', {}, t('ai.training', { text: p.training })),
    h('div', {}, p.key.set ? t('ai.key.set', { last4: p.key.last4 }) : t('ai.key.none')),
    p.egress ? h('details', {}, h('summary', {}, t('ai.egress.title', { base: p.egress.base })), h('p', {}, t('ai.egress.help')), h('pre', {}, p.egress.caddy_route)) : null,
    h('div', { class: 'toolbar' }, button(t('ai.edit'), () => { fill(p); f.name.focus(); }, { class: 'small' }),
      button(t('ai.remove'), async () => finish(await runPlan(plan(t('ai.plan.remove.title', { name: p.name }), [t('ai.plan.remove.line1', { name: p.name })], 'DELETE', `/system/ai/providers/${enc(p.name)}`, null, t('ai.plan.remove.confirm'), p.name)), t('ai.provider_removed', { name: p.name })), { class: 'small' })));
  const providerSection = h('section', { class: 'card', id: 'ai-providers' }, h('h2', {}, t('ai.providers')), h('p', {}, t('ai.providers_intro')),
    providers.length ? h('ul', { class: 'plain' }, providers.map(providerCard)) : h('p', { id: 'ai-no-providers' }, t('ai.no_providers')),
    h('form', { id: 'prov-form', onsubmit: saveProvider },
      field('prov-name', t('ai.f.name'), f.name), field('prov-kind', t('ai.f.kind'), f.kind), field('prov-address', t('ai.f.address'), f.address, t('ai.f.address_hint')),
      field('prov-model', t('ai.f.model'), f.model), field('prov-key', t('ai.f.key'), f.key, t('ai.f.key_hint')),
      field('prov-processed', t('ai.f.processed'), f.processed, t('ai.f.terms_hint')), field('prov-training', t('ai.f.training'), f.training),
      h('button', { type: 'submit', class: 'primary', id: 'prov-save' }, t('ai.f.save'))));

  // ---- limits
  const boxes = {};
  const rows = LIMITS.map((k) => {
    boxes[k] = input({ id: `lim-${k}`, inputmode: 'numeric', value: String(limits[k].value) });
    return h('div', { class: 'setting' }, h('label', { for: `lim-${k}` }, t(`ai.limit.${k}`)), boxes[k], h('small', {}, t('ai.limit.range', { delivered: limits[k].default, min: limits[k].min, max: limits[k].max })));
  });
  boxes.egress_base = input({ id: 'lim-egress_base', value: limits.egress_base.value });
  const saveLimits = async () => {
    const body = {};
    const lines = [];
    for (const k of LIMITS) { const v = Number(boxes[k].value); if (v !== limits[k].value) { body[k] = v; lines.push(t('ai.plan.limits.change', { name: t(`ai.limit.${k}`), old: limits[k].value, now: v })); } }
    if (boxes.egress_base.value !== limits.egress_base.value) { body.egress_base = boxes.egress_base.value.trim(); lines.push(t('ai.plan.limits.egress', { now: body.egress_base })); }
    if (!lines.length) return say(status, t('ai.limits_same'));
    await finish(await runPlan(plan(t('ai.plan.limits.title'), lines, 'PATCH', '/system/ai/limits', body, t('ai.plan.limits.confirm'))), t('ai.limits_saved'));
  };
  const limitSection = h('section', { class: 'card', id: 'ai-limits' }, h('h2', {}, t('ai.limits')), h('p', {}, t('ai.limits_intro')), rows,
    h('div', { class: 'setting' }, h('label', { for: 'lim-egress_base' }, t('ai.limit.egress_base')), boxes.egress_base, h('small', {}, t('ai.limit.egress_hint', { delivered: limits.egress_base.default }))),
    h('div', { class: 'toolbar' }, button(t('ai.f.save'), saveLimits, { id: 'lim-save', class: 'primary' })));

  // ---- the standing texts: the system's, and one database's
  const standingCard = (title, intro, current, path, id) => {
    const box = area(id, 8);
    box.value = current.text;
    const count = h('small', { id: `${id}-count` }, t('ai.standing.count', { n: [...box.value].length, max: current.max_chars }));
    box.addEventListener('input', () => { count.textContent = t('ai.standing.count', { n: [...box.value].length, max: current.max_chars }); });
    const save = async () => finish(await runPlan(plan(t('ai.plan.standing.title', { scope: title }), [t('ai.plan.standing.line1'), t('ai.plan.standing.line2', { n: [...box.value].length })], 'PUT', path, { text: box.value }, t('ai.plan.standing.confirm'))), t('ai.standing.saved'));
    const reset = async () => finish(await runPlan(plan(t('ai.plan.standing_reset.title', { scope: title }), [t('ai.plan.standing_reset.line1')], 'DELETE', path, null, t('ai.plan.standing_reset.confirm'))), t('ai.standing.reset_done'));
    return h('div', { class: 'card', id: `${id}-card` }, h('h3', {}, title), h('p', {}, intro), h('p', { id: `${id}-source` }, current.custom ? t('ai.standing.custom') : t('ai.standing.default')), box, count,
      h('div', { class: 'toolbar' }, button(t('ai.f.save'), save, { id: `${id}-save`, class: 'primary' }), button(t('ai.standing.back_to_default'), reset, { id: `${id}-reset` })));
  };
  const dbPick = h('select', { id: 'standing-db', 'aria-label': t('ai.database') }, dbs.map((d) => h('option', { value: d }, d)));
  const dbHolder = h('div', { id: 'standing-db-holder' });
  const showDb = async () => {
    if (!dbPick.value) return mount(dbHolder);
    const r = await call('GET', `/dbs/${enc(dbPick.value)}/ai/standing`);
    mount(dbHolder, r.ok ? standingCard(t('ai.standing.db_title', { db: dbPick.value }), t('ai.standing.db_intro'), r.data, `/dbs/${enc(dbPick.value)}/ai/standing`, 'standing-dbtext') : errorBox(problemText(r)));
  };
  dbPick.addEventListener('change', showDb);
  const standingSection = h('section', { class: 'card', id: 'ai-standing' }, h('h2', {}, t('ai.standing.title')), h('p', {}, t('ai.standing.intro')),
    sr.ok ? standingCard(t('ai.standing.system_title'), t('ai.standing.system_intro'), sr.data, '/system/ai/standing', 'standing-system') : errorBox(problemText(sr)),
    h('p', {}, h('label', { for: 'standing-db' }, t('ai.database')), ' ', dbPick), dbHolder);

  // ---- each database: on or off (off as delivered), its provider, the loosening for sensitive data
  const dbCards = await Promise.all(dbs.map(async (d) => {
    const r = await call('GET', `/dbs/${enc(d)}/ai/settings`);
    if (!r.ok) return h('section', { class: 'card' }, h('h3', {}, d), errorBox(problemText(r)));
    const s = r.data;
    const sel = h('select', { id: `aidb-${d}-provider`, 'aria-label': t('ai.db.provider') }, [h('option', { value: '' }, t('ai.db.none'))].concat(providers.map((p) => h('option', { value: p.name, selected: p.name === s.provider }, p.name))));
    const on = h('input', { type: 'checkbox', id: `aidb-${d}-enabled`, checked: s.enabled });
    const allow = h('input', { type: 'checkbox', id: `aidb-${d}-allow`, checked: s.allow_outside });
    const send = async (body, lines, ok) => finish(await runPlan(plan(t('ai.plan.db.title', { db: d }), lines, 'PATCH', `/dbs/${enc(d)}/ai/settings`, body, t('ai.plan.db.confirm'))), ok);
    on.addEventListener('change', () => { const to = on.checked; on.checked = !to; send({ enabled: to }, [to ? t('ai.plan.db.on', { db: d }) : t('ai.plan.db.off', { db: d })], t('ai.db.saved', { db: d })); });
    sel.addEventListener('change', () => { const v = sel.value || null; sel.value = s.provider || ''; send({ provider: v }, [v ? t('ai.plan.db.provider', { db: d, name: v }) : t('ai.plan.db.no_provider', { db: d })], t('ai.db.saved', { db: d })); });
    allow.addEventListener('change', () => { const to = allow.checked; allow.checked = !to; send({ allow_outside: to }, [to ? t('ai.plan.db.allow', { db: d }) : t('ai.plan.db.disallow', { db: d })], t('ai.db.saved', { db: d })); });
    const bubble = helpBubble(t('ai.db.allow'), t('ai.db.allow_help'), t('ai.db.allow_means'));
    return h('section', { class: 'card', 'data-db': d }, h('h3', {}, d),
      h('div', { class: 'setting' }, on, h('label', { for: `aidb-${d}-enabled` }, t('ai.db.enabled'))),
      h('div', { class: 'setting' }, h('label', { for: `aidb-${d}-provider` }, t('ai.db.provider')), ' ', sel),
      s.sensitive ? h('p', {}, t('ai.db.sensitive')) : null,
      s.sensitive ? h('div', { class: 'setting' }, allow, h('label', { for: `aidb-${d}-allow` }, t('ai.db.allow')), bubble.btn, bubble.body) : null,
      s.refused_for_sensitive ? h('p', { class: 'error' }, t('ai.db.refused')) : null);
  }));
  const dbSection = h('section', { class: 'card', id: 'ai-dbs' }, h('h2', {}, t('ai.dbs')), h('p', {}, t('ai.dbs_intro')), dbCards);

  mount(main, h('h1', {}, t('page.aiadmin')), elevationNote(), h('p', {}, t('ai.admin_intro')), status, providerSection, limitSection, standingSection, dbSection);
  useTable(AIADMIN, { refresh: reload }, {});
  await showDb();
  main.focus();
}
