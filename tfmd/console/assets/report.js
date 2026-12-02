// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The report builder (a developer's page): pick a file, columns (fields and paths through refs, from
// the catalog), typed conditions, a sort and totals; the sentence is shown live beside the form; run
// with paging, export CSV, print (the browser's "Save as PDF").  The page sends the JSON query tree
// (POST /db/{db}/query), so nothing typed is ever spliced into query text.

import { setFlags, useTable, whenLeaving } from './actionui.js';
import { BASE, call, listAll, session } from './api.js';
import { chartPanel, loadAll } from './chart.js';
import { announce, button, enc, errorBox, h, mount, problemText, rich } from './dom.js';
import { t } from './i18n.js';
import { downloadText } from './forms.js';
import { buildTree, conditionProblems, opsFor, pathChoices, runnable, sentenceTree, toCsv, cellString } from './reportlib.js';
import { REPORT } from './tables.js';

const CHART_ROWS = 5000;

const PAGE = 25;

export async function reportPage(main, db, file) {
  const [files, cat] = await Promise.all([listAll(`/dbs/${enc(db)}/files`), call('GET', `/dbs/${enc(db)}/catalog`)]);
  if (!files.ok) return mount(main, errorBox(problemText(files)));
  if (!cat.ok) return mount(main, errorBox(problemText(cat)));
  const st = { file: file || '', columns: [], conditions: [], join: 'and', sort: [], limit: '' };
  let choices = [];
  let answer = null; // { columns, rows, next, totals }
  const status = h('div', { id: 'rb-status', role: 'status' });
  const sentenceEl = h('pre', { id: 'rb-sentence', class: 'wrap sentence', 'aria-live': 'polite' });
  const form = h('div', { id: 'rb-form' });
  const result = h('div', { id: 'rb-result' });
  const chartHost = h('div', { id: 'rb-chart' });
  let panel = null; // the chart panel of "Chart this result", while it is open
  whenLeaving(() => { if (panel) panel.dispose(); });
  const labelOf = (p) => p.join('.');
  const choice = (path) => choices.find((c) => labelOf(c.path) === labelOf(path));

  function pathSelect(label, cur, onpick) {
    const s = h('select', { 'aria-label': label, onchange: (e) => onpick(choices.find((c) => c.label === e.target.value)) }, choices.map((c) => h('option', { value: c.label }, c.label + (c.many ? t('rb.several') : ''))));
    s.value = labelOf(cur);
    return s;
  }

  // The sentence is the server's (POST .../query/sentence): the page builds none of its own.  Each
  // change asks again; an answer that is not the newest question's is dropped.
  let asked = 0;
  async function showSentence() {
    const tree = sentenceTree(st);
    if (!tree) return mount(sentenceEl, t('rb.pick_to_begin'));
    const mine = ++asked;
    const r = await call('POST', `/dbs/${enc(db)}/query/sentence`, { tree });
    if (mine !== asked) return;
    mount(sentenceEl, r.ok ? r.data.sentence : t('rb.sentence_failed', { why: problemText(r) }));
  }

  function changed() {
    showSentence();
    setFlags({ ready: runnable(st), hasAnswer: Boolean(answer), hasNext: Boolean(answer && answer.next) });
    for (const [i, c] of st.conditions.entries()) {
      const p = conditionProblems(c);
      const el = document.getElementById('cond-msg-' + i);
      if (el) mount(el, p.length && (c.value || c.value2 || ['is_empty', 'not_empty'].includes(c.op) === false) ? h('span', { class: 'error' }, p[0]) : '');
    }
  }

  function draw() {
    const fileSel = h('select', { id: 'rb-file', 'aria-label': t('adm.audit.f.file'), onchange: (e) => { st.file = e.target.value; st.columns = []; st.conditions = []; st.sort = []; answer = null; closeChart(); setup(); } },
      h('option', { value: '' }, t('rb.pick_file')), files.data.items.map((f) => h('option', { value: f.name }, f.name)));
    fileSel.value = st.file;
    const cols = st.columns.map((c, i) => h('div', { class: 'rb-row', 'data-col': String(i) },
      pathSelect(t('rb.column', { n: i + 1 }), c.path, (p) => { c.path = p.path; changed(); }),
      h('input', { type: 'text', value: c.as || '', 'aria-label': t('rb.heading_aria', { n: i + 1 }), placeholder: t('rb.heading_ph'), oninput: (e) => { c.as = e.target.value; changed(); } }),
      (() => {
        const s = h('select', { 'aria-label': t('rb.total_aria', { n: i + 1 }), onchange: (e) => { c.accum = e.target.value; changed(); } },
          ['', 'sum', 'average', 'min', 'max'].map((v) => h('option', { value: v }, t(`rb.total.${v || 'none'}`))));
        s.value = c.accum || '';
        return s;
      })(),
      button(t('pg.edit.sub_remove'), () => { st.columns.splice(i, 1); draw(); changed(); }, { class: 'small', 'aria-label': t('rb.remove_column', { n: i + 1 }) })));
    const conds = st.conditions.map((c, i) => {
      const ops = opsFor(c.type);
      const op = h('select', { 'aria-label': t('rb.comparison', { n: i + 1 }), onchange: (e) => { c.op = e.target.value; draw(); changed(); } }, ops.map((o) => h('option', { value: o.id }, o.label)));
      op.value = c.op;
      const need = ops.find((o) => o.id === c.op)?.needs ?? 0;
      return h('div', { class: 'rb-row', 'data-cond': String(i) },
        pathSelect(t('rb.condition_field', { n: i + 1 }), c.path, (p) => { c.path = p.path; c.type = p.type; c.many = p.many; c.op = opsFor(p.type)[0].id; draw(); changed(); }),
        op,
        need >= 1 ? h('input', { type: 'text', value: c.value || '', 'aria-label': t('rb.condition_value', { n: i + 1 }), autocomplete: 'off', oninput: (e) => { c.value = e.target.value; changed(); } }) : null,
        need >= 2 ? h('input', { type: 'text', value: c.value2 || '', 'aria-label': t('rb.condition_value2', { n: i + 1 }), autocomplete: 'off', oninput: (e) => { c.value2 = e.target.value; changed(); } }) : null,
        button(t('pg.edit.sub_remove'), () => { st.conditions.splice(i, 1); draw(); changed(); }, { class: 'small', 'aria-label': t('rb.remove_condition', { n: i + 1 }) }),
        h('span', { id: 'cond-msg-' + i, role: 'status' }));
    });
    const sorts = st.sort.map((s, i) => h('div', { class: 'rb-row', 'data-sort': String(i) },
      pathSelect(t('rb.sort', { n: i + 1 }), s.path, (p) => { s.path = p.path; changed(); }),
      h('label', {}, h('input', { type: 'checkbox', checked: s.desc, onchange: (e) => { s.desc = e.target.checked; changed(); } }), ` ${t('rb.largest_first')}`),
      button(t('pg.edit.sub_remove'), () => { st.sort.splice(i, 1); draw(); changed(); }, { class: 'small', 'aria-label': t('rb.remove_sort', { n: i + 1 }) })));
    mount(form,
      h('div', { class: 'field' }, h('label', { for: 'rb-file' }, t('adm.audit.f.file')), fileSel),
      st.file ? h('div', {},
        h('h2', {}, t('rb.columns')), cols, button(t('action.report.add.column.label'), addColumn, { id: 'add-column' }),
        h('h2', {}, t('rb.conditions')),
        st.conditions.length > 1 ? h('p', {}, rich('rb.join', { choice: (() => { const s = h('select', { id: 'rb-join', 'aria-label': t('rb.join_aria'), onchange: (e) => { st.join = e.target.value; changed(); } }, h('option', { value: 'and' }, t('rb.join_all')), h('option', { value: 'or' }, t('rb.join_any'))); s.value = st.join; return s; })() })) : null,
        conds, button(t('action.report.add.condition.label'), addCondition, { id: 'add-condition' }),
        h('h2', {}, t('rb.order')), sorts, button(t('rb.add_sort'), () => { st.sort.push({ path: choices[0].path, desc: false }); draw(); changed(); }, { id: 'add-sort' }),
        h('div', { class: 'field' }, h('label', { for: 'rb-limit' }, t('rb.limit')),
          h('input', { type: 'text', id: 'rb-limit', inputmode: 'numeric', value: st.limit, oninput: (e) => { st.limit = e.target.value.replace(/\D/g, ''); changed(); } }))) : h('p', {}, t('rb.pick_for_columns')));
  }

  function addColumn() {
    if (!st.file) return;
    st.columns.push({ path: choices.find((c) => c.path.length > 0 && c.path[0] !== 'ID')?.path || ['ID'], as: '', accum: '' });
    draw();
    changed();
  }
  function addCondition() {
    if (!st.file) return;
    const c0 = choices.find((c) => c.path[0] !== 'ID') || choices[0];
    st.conditions.push({ path: c0.path, type: c0.type, many: c0.many, op: opsFor(c0.type)[0].id, value: '', value2: '' });
    draw();
    changed();
  }

  function setup() {
    choices = st.file ? pathChoices(cat.data, st.file) : [];
    if (st.file && !st.columns.length) st.columns = choices.filter((c) => c.path.length === 1).slice(0, 4).map((c) => ({ path: c.path, as: '', accum: '' }));
    mount(result);
    draw();
    changed();
  }

  async function run(cursor) {
    if (!runnable(st)) return mount(status, errorBox(t('rb.fix_first')));
    let r;
    if (cursor && answer && answer.resultId) {
      // the next page of the held answer: its cursor, on the results route
      r = await call('GET', `/dbs/${enc(db)}/results/${enc(answer.resultId)}?cursor=${enc(cursor)}&page_size=${PAGE}`);
    } else {
      r = await call('POST', `/dbs/${enc(db)}/query`, { tree: buildTree(st), page_size: PAGE });
    }
    if (!r.ok) { mount(status, errorBox(problemText(r))); return; }
    const more = Boolean(cursor && answer);
    const rows = more ? [...answer.rows, ...r.data.rows] : r.data.rows;
    answer = { columns: r.data.columns, rows, next: r.data.next || null, resultId: r.data.result_id || (more ? answer.resultId : null), totals: r.data.totals || [], count: r.data.row_count };
    mount(status);
    if (!cursor) closeChart();
    showAnswer();
    announce(t('rb.rows_shown', { n: answer.rows.length }));
    changed();
  }

  function showAnswer() {
    mount(result,
      h('h2', {}, t('rb.answer')),
      h('div', { class: 'scroll' }, h('table', { id: 'rb-table' },
        h('thead', {}, h('tr', {}, answer.columns.map((c) => h('th', {}, c.heading || c.name)))),
        h('tbody', {}, answer.rows.map((r) => h('tr', {}, r.map((c) => h('td', {}, cellString(c)))))))),
      answer.totals.length ? h('p', { id: 'rb-totals' }, answer.totals.map((tot) => t('rb.total_line', { fn: tot.function, column: tot.column, value: tot.value })).join('')) : null,
      h('p', { id: 'rb-count' }, t('rb.count', { count: answer.count, shown: answer.rows.length })),
      answer.next ? button(t('action.report.next.label'), () => run(answer.next), { id: 'rb-next' }) : null,
      h('div', { class: 'toolbar' }, button(t('action.report.chart.label'), openChart, { id: 'rb-chart-open' })));
  }

  /** "Chart this result": the whole answer of the query on screen (every page of a held answer, up to the chart limit), drawn. */
  function closeChart() {
    if (panel) panel.dispose();
    panel = null;
    mount(chartHost);
  }
  function openChart() {
    if (!answer || !runnable(st)) return;
    closeChart();
    const tree = buildTree(st);
    panel = chartPanel({
      load: async () => loadAll(await call('POST', `/dbs/${enc(db)}/query`, { tree, page_size: 1000 }), (id, cursor) => `/dbs/${enc(db)}/results/${enc(id)}?cursor=${enc(cursor)}&page_size=1000`, CHART_ROWS),
      saver: { db, query: null, tree, params: {} },
    });
    mount(chartHost, panel.el);
    panel.el.scrollIntoView({ block: 'nearest' });
  }

  async function csv() {
    if (!runnable(st)) return;
    const res = await fetch(BASE + `/dbs/${enc(db)}/query`, { method: 'POST', credentials: 'same-origin', headers: { 'Content-Type': 'application/json', 'X-CSRF-Token': session.csrf }, body: JSON.stringify({ tree: buildTree(st), format: 'csv' }) });
    if (!res.ok) { mount(status, errorBox(t('rb.export_failed', { status: res.status }))); return; }
    downloadText(`${st.file.toLowerCase()}.csv`, await res.text(), 'text/csv');
    mount(status, h('p', { class: 'ok', id: 'rb-exported' }, t('rb.exported')));
  }

  mount(main,
    h('nav', { 'aria-label': t('crumbs.label'), class: 'crumbs' }, h('a', { href: '#/' }, t('nav.databases')), ' / ', h('a', { href: `#/db/${enc(db)}` }, db), ' / ', t('pg.files.report')),
    h('h1', {}, t('rb.title')),
    h('div', { class: 'rb' },
      h('div', { class: 'rb-left' }, form),
      h('aside', { class: 'rb-right card', 'aria-label': t('rb.sentence_aria') }, h('h2', {}, t('rb.sentence')), sentenceEl,
        h('div', { class: 'toolbar' },
          button(t('frm.query.run'), () => run(), { id: 'rb-run', class: 'primary' }),
          button(t('action.report.csv.label'), csv, { id: 'rb-csv' }),
          button(t('action.report.print.label'), () => window.print(), { id: 'rb-print' }))),
    ),
    status, result, chartHost);
  useTable(REPORT, {
    run: () => run(),
    csv,
    print: () => window.print(),
    'add.column': addColumn,
    'add.condition': addCondition,
    chart: openChart,
    next: () => answer && answer.next && run(answer.next),
    back: () => { location.hash = `#/db/${enc(db)}`; },
    home: () => { location.hash = '#/'; },
  }, { ready: false, hasAnswer: false, hasNext: false });
  setup();
  main.focus();
}

export { toCsv };
