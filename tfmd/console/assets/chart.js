// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The charts of the studio (W1), drawn by ECharts in the browser: the vendored library (`/vendor/echarts.js`, tree-shaken to the types
// WebMV offers) is loaded when a chart is first shown.  What a chart says is decided in chartlib.js; this file draws it - an SVG with
// the tooltip written inside the picture (`richText`: the page's content security policy allows no markup built at run time), a
// left-to-right box in every language, the colours of the console's own variables in light and dark - and builds what goes around
// it: the data table behind every chart (C7, one button or one key away), the chart panel of "Chart this result" (C9) and the saving
// of a tile as a candidate (C12).  A chart is for the eyes: its data table and its one-line summary are for everyone else.

import { call } from './api.js';
import { announce, button, enc, errorBox, h, mount, problemText } from './dom.js';
import { t } from './i18n.js';
import { FALLBACK_THEME, MAX_POINTS, TYPES, bundleWith, defOf, kindOf, nameFrom, prepare, suggest, tileOf, toOption, usesOption, validName, withTile } from './chartlib.js';

/** ECharts, loaded when a chart is first drawn (it is large: only a chart needs it). */
let libPromise = null;
export function loadEcharts() {
  if (!libPromise) libPromise = import('/vendor/echarts.js');
  return libPromise;
}

/** The colours of the console as the chart draws them: its CSS variables now (light or dark), a fixed palette when one is missing. */
export function themeOf() {
  const cs = getComputedStyle(document.documentElement);
  const v = (name, fallback) => cs.getPropertyValue(name).trim() || fallback;
  return {
    text: v('--fg', FALLBACK_THEME.text),
    muted: v('--muted', FALLBACK_THEME.muted),
    line: v('--line', FALLBACK_THEME.line),
    card: v('--card', FALLBACK_THEME.card),
    series: FALLBACK_THEME.series.map((fb, i) => v(`--chart-${i + 1}`, fb)),
  };
}

/** Draws a prepared chart into a box; `dispose()` lets go of it.  The box is left to right whatever the page's direction. */
export async function drawChart(box, prep) {
  const lib = await loadEcharts();
  box.setAttribute('dir', 'ltr');
  const chart = lib.init(box, null, { renderer: 'svg' });
  const apply = () => chart.setOption(toOption(prep, themeOf()), true);
  apply();
  const watch = typeof ResizeObserver === 'function' ? new ResizeObserver(() => chart.resize()) : null;
  if (watch) watch.observe(box);
  const dark = matchMedia('(prefers-color-scheme: dark)');
  dark.addEventListener('change', apply);
  return {
    dispose() {
      if (watch) watch.disconnect();
      dark.removeEventListener('change', apply);
      chart.dispose();
    },
  };
}

/** The data behind a chart, as a table of text nodes (the same rows the chart was drawn from). */
export function dataTable(headings, rows, caption, id) {
  return h('div', { class: 'scroll' }, h('table', { class: 'chart-data', id: id || null },
    h('caption', {}, caption),
    h('thead', {}, h('tr', {}, headings.map((x) => h('th', { scope: 'col' }, x)))),
    h('tbody', {}, rows.map((r) => h('tr', {}, r.map((c) => h('td', {}, c)))))));
}

let cards = 0;

/**
 * A chart with its data: the picture (a box that is an image for a screen reader, named by `title` and described by the summary),
 * and a button that shows the data table behind it.  `prep` is `prepare(...)`'s answer (ok).  Returns { el, draw, dispose, toggleData }.
 */
export function chartCard(prep, title) {
  cards += 1;
  const id = `chart-${cards}`;
  const name = title || prep.def.title || t('chart.untitled');
  const box = h('div', { class: 'chart-box', id, role: 'img', 'aria-label': t('chart.aria', { name, summary: prep.summary }) });
  const table = h('div', { class: 'chart-table', id: `${id}-data`, hidden: true }, dataTable(prep.table.headings, prep.table.rows, t('chart.data.caption', { name }), `${id}-table`));
  const toggle = button(t('chart.data.show'), () => toggleData(), { class: 'small chart-data-toggle', 'aria-expanded': 'false', 'aria-controls': `${id}-data` });
  const summary = h('p', { class: 'chart-summary' }, prep.summary);
  const el = h('figure', { class: 'chart', 'data-chart': prep.type }, box, summary, h('div', { class: 'toolbar' }, toggle), table);
  let handle = null;
  function toggleData(force) {
    const open = force === undefined ? table.hidden : force;
    table.hidden = !open;
    toggle.setAttribute('aria-expanded', open ? 'true' : 'false');
    toggle.textContent = open ? t('chart.data.hide') : t('chart.data.show');
  }
  return {
    el,
    toggleData,
    async draw() {
      try {
        handle = await drawChart(box, prep);
      } catch (e) {
        mount(box, errorBox(t('chart.draw_failed', { why: e.message })));
      }
    },
    dispose() {
      if (handle) handle.dispose();
      handle = null;
    },
  };
}

// ---- loading an answer -----------------------------------------------------------------------------

/**
 * A whole answer from the first page of a run: the following pages of a held answer are asked for with `more(resultId, cursor)` (a path)
 * until the rows are all there or `cap` is reached (the chart refuses an answer past the limit by its row count, so the rest is never
 * asked for).  `{ ok: true, data: { columns, rows, row_count } }`, or the failing call.
 */
export async function loadAll(first, more, cap) {
  if (!first.ok) return first;
  const d = first.data;
  let rows = d.rows || [];
  const total = d.row_count ?? rows.length;
  let cur = d;
  while (cur.next && rows.length < Math.min(total, cap)) {
    const r = await call('GET', more(d.result_id, cur.next));
    if (!r.ok) return r;
    cur = r.data;
    rows = rows.concat(cur.rows || []);
  }
  return { ok: true, data: { columns: d.columns, rows, row_count: total } };
}

// ---- saving a tile (C12) ---------------------------------------------------------------------------

/**
 * Writes a tile into a dashboard file as a CANDIDATE deployment: the live version's programs and files as they are, the dashboard
 * (new, or the existing one with the tile added or replaced) and - when the chart is of a query typed in the builder - that query as a
 * saved query.  Nothing goes live: the candidate is promoted like any change.  `{ ok: true, version }` or `{ ok: false, text }`.
 */
export async function saveTile(db, dashboard, tile, extra) {
  const dep = await call('GET', `/dbs/${enc(db)}/deployments`);
  if (!dep.ok) return { ok: false, text: problemText(dep) };
  let live = null;
  if (dep.data.live !== null && dep.data.live !== undefined) {
    const src = await call('GET', `/dbs/${enc(db)}/deployments/${enc(String(dep.data.live))}?source=true`);
    if (!src.ok) return { ok: false, text: problemText(src) };
    live = src.data;
  }
  const path = `dashboards/${dashboard}.dashboard.json`;
  const files = (live && live.files) || [];
  const old = files.find((f) => f.path === path);
  const added = withTile(old ? old.text : null, extra.dashboardTitle, tile);
  if (!added.ok) return { ok: false, text: t(`chart.save.${added.why}`, { max: 24 }) };
  const add = { [path]: added.text };
  if (extra.query) {
    const qpath = `queries/${extra.query.name}.query.json`;
    if (files.some((f) => f.path === qpath)) return { ok: false, text: t('chart.save.query_exists', { name: extra.query.name }) };
    add[qpath] = `${JSON.stringify({ webmv: 1, title: extra.query.title, tree: extra.query.tree }, null, 2)}\n`;
  }
  const bundle = bundleWith(live, add);
  if (!bundle.ok) return { ok: false, text: t('chart.save.formulas') };
  const r = await call('POST', `/dbs/${enc(db)}/deployments`, bundle.body);
  if (!r.ok) return { ok: false, text: problemText(r) };
  return { ok: true, version: r.data.version };
}

// ---- the chart panel: "Chart this result" (C9) -----------------------------------------------------

let panels = 0;

/**
 * The panel of "Chart this result": the choices (type, x, y, series, ...) over the rows of an answer, the chart drawn at once and
 * redrawn on every choice, the data table behind it, and - for a developer - "Save as a dashboard tile".
 *   load()    asks the page for the whole answer (`{ ok: true, data }` or the failing call)
 *   saver     null, or { db, query, tree, params } - `query` names the saved query the answer is of, else `tree` is saved with the tile
 * Returns { el, dispose, toggleData }.
 */
export function chartPanel({ load, saver }) {
  panels += 1;
  const pid = `cp${panels}`;
  const root = h('section', { class: 'card chart-panel', id: 'chart-panel', 'aria-labelledby': `${pid}-h` });
  const area = h('div', { class: 'chart-area', id: 'chart-area' });
  const status = h('div', { role: 'status', id: 'chart-status' });
  const controls = h('div', { class: 'chart-controls', id: 'chart-controls' });
  const savebox = h('div', { class: 'chart-save', id: 'chart-save' });
  let result = null;
  let st = null;
  let shown = null;
  let showData = false;

  async function redraw() {
    if (shown) shown.dispose();
    shown = null;
    if (!result) return;
    const prep = prepare(defOf(st), result);
    if (!prep.ok) {
      mount(area, h('p', { class: 'error', role: 'alert', id: 'chart-refused', 'data-code': prep.code }, prep.text));
      return;
    }
    const card = chartCard(prep, st.title);
    mount(area, card.el);
    shown = card;
    card.toggleData(showData);
    await card.draw();
    announce(prep.summary);
  }

  function control(label, el) {
    const id = `${pid}-${label.id}`;
    el.id = id;
    return h('div', { class: 'field', 'data-control': label.id }, h('label', { for: id }, label.text), el);
  }
  const select = (options, value, onchange) => {
    const s = h('select', { onchange: (e) => onchange(e.target.value) }, options.map(([v, text]) => h('option', { value: v }, text)));
    s.value = value;
    return s;
  };

  function drawControls() {
    const cols = result.columns;
    const numbers = cols.filter((c) => kindOf(c.type) === 'number' && !c.many);
    const all = cols.filter((c) => !c.many).map((c) => [c.name, c.heading || c.name]);
    const yBoxes = numbers.map((c) => {
      const box = h('input', { type: 'checkbox', checked: st.y.includes(c.name), 'data-y': c.name, onchange: (e) => {
        st.y = e.target.checked ? [...st.y, c.name] : st.y.filter((x) => x !== c.name);
        redraw();
      } });
      return h('label', { class: 'check' }, box, ` ${c.heading || c.name}`);
    });
    const flag = (id, key, text) => h('label', { class: 'check', 'data-control': id }, h('input', { type: 'checkbox', id: `${pid}-${id}`, checked: Boolean(st[key]), onchange: (e) => { st[key] = e.target.checked; redraw(); } }), ` ${text}`);
    const text = (id, key, label) => control({ id, text: label }, h('input', { type: 'text', autocomplete: 'off', value: st[key], oninput: (e) => { st[key] = e.target.value; redraw(); } }));
    mount(controls,
      control({ id: 'type', text: t('chart.panel.type') }, select(TYPES.map((x) => [x, t(`chart.type.${x}`)]), st.chart, (v) => { st.chart = v; drawControls(); redraw(); })),
      control({ id: 'x', text: t('chart.panel.x') }, select(all, st.x, (v) => { st.x = v; redraw(); })),
      h('fieldset', { class: 'field', 'data-control': 'y' }, h('legend', {}, t('chart.panel.y')), yBoxes.length ? yBoxes : h('p', {}, t('chart.panel.no_numbers'))),
      usesOption(st.chart, 'series_by') ? control({ id: 'series', text: t('chart.panel.series') }, select([['', t('chart.panel.no_series')], ...all], st.series_by, (v) => { st.series_by = v; redraw(); })) : null,
      usesOption(st.chart, 'stacked') ? flag('stacked', 'stacked', t('chart.panel.stacked')) : null,
      usesOption(st.chart, 'horizontal') ? flag('horizontal', 'horizontal', t('chart.panel.horizontal')) : null,
      usesOption(st.chart, 'labels') ? flag('labels', 'show_values', t('chart.panel.labels')) : null,
      text('title', 'title', t('chart.panel.title')));
  }

  function drawSave() {
    if (!saver) return mount(savebox);
    const name = h('input', { type: 'text', id: `${pid}-dash`, autocomplete: 'off', spellcheck: 'false' });
    const tileTitle = h('input', { type: 'text', id: `${pid}-tile`, autocomplete: 'off' });
    const queryName = saver.query ? null : h('input', { type: 'text', id: `${pid}-query`, autocomplete: 'off', spellcheck: 'false' });
    const width = h('select', { id: `${pid}-width` }, [1, 2, 3, 4].map((n) => h('option', { value: String(n) }, t('chart.save.width_n', { n }))));
    width.value = '2';
    const out = h('div', { role: 'status', id: 'chart-save-status' });
    const go = async () => {
      const dash = name.value.trim();
      const title = tileTitle.value.trim() || st.title || t('chart.untitled');
      const q = saver.query || (queryName ? queryName.value.trim() || nameFrom(title) : '');
      if (!validName(dash)) return mount(out, errorBox(t('chart.save.bad_name', { what: t('chart.save.dashboard_name') })));
      if (!validName(q)) return mount(out, errorBox(t('chart.save.bad_name', { what: t('chart.save.query_name') })));
      const def = defOf(st);
      if (!prepare(def, result).ok) return mount(out, errorBox(t('chart.save.not_drawn')));
      const tile = tileOf(title, q, saver.params, def, Number(width.value));
      const r = await saveTile(saver.db, dash, tile, { dashboardTitle: dash.replace(/_/g, ' '), query: saver.query ? null : { name: q, title, tree: saver.tree } });
      if (!r.ok) return mount(out, errorBox(r.text));
      mount(out, h('p', { class: 'ok', id: 'chart-saved', 'data-version': String(r.version) }, t('chart.save.done', { version: r.version, dashboard: dash })));
      announce(t('chart.save.done', { version: r.version, dashboard: dash }));
    };
    mount(savebox,
      h('h3', {}, t('chart.save.title')),
      h('p', { class: 'hint' }, t('chart.save.help')),
      h('div', { class: 'chart-controls' },
        control({ id: 'dash', text: t('chart.save.dashboard_name') }, name),
        control({ id: 'tile', text: t('chart.save.tile_title') }, tileTitle),
        queryName ? control({ id: 'query', text: t('chart.save.query_name') }, queryName) : null,
        control({ id: 'width', text: t('chart.save.width') }, width)),
      button(t('chart.save.go'), go, { id: 'chart-save-go', class: 'primary' }),
      out);
  }

  mount(root, h('h2', { id: `${pid}-h` }, t('chart.panel.title_h')), status, controls, area, savebox);
  (async () => {
    mount(status, h('p', {}, t('chart.panel.loading')));
    const r = await load();
    if (!r.ok) return mount(status, errorBox(r.text || problemText(r)));
    mount(status);
    result = r.data;
    if (!result.columns || !result.columns.length) return mount(status, h('p', {}, t('chart.panel.nothing')));
    st = suggest(result);
    drawControls();
    drawSave();
    await redraw();
  })();
  return {
    el: root,
    toggleData(force) {
      showData = force === undefined ? !showData : force;
      if (shown) shown.toggleData(showData);
    },
    dispose() { if (shown) shown.dispose(); shown = null; },
  };
}

export { MAX_POINTS };
