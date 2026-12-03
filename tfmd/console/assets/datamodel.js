// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The "Data model" page (W6a): the catalog drawn as record cards - the file's single fields as rows, each group a small table inside the
// card, a line from the field (or the group's column) to the card it refers to, formulas and what they read, the MV positions, one real
// record, and the health of each group - on d3-zoom (pan and zoom), d3-drag (a card moved by hand) and dagre (the first layout), all
// vendored at `/vendor/diagram.js`.  Nothing here is an inline style or markup built from text: the picture is made of SVG elements with
// attributes and classes, the colours are the console's own variables in light and dark.  What is decided (the model, the geometry, the
// layout, the path between two files, the text view) is in datamodellib.js.  The page changes nothing in the catalog; the one thing it
// writes is the places of the cards, when the person presses "Save layout": a project file, `files/layout.diagram.json`, deployed as a
// candidate like any other.  Everything it shows comes from routes an agent can call too.

import { atLeast, call, loadRoles, session } from './api.js';
import { announce, button, enc, errorBox, h, mount, problemText } from './dom.js';
import { downloadText } from './forms.js';
import { t } from './i18n.js';
import * as lib from './datamodellib.js';

const NS = 'http://www.w3.org/2000/svg';

/** An SVG element: properties are attributes; text goes in as text nodes. */
function sv(tag, props, ...kids) {
  const el = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(props || {})) {
    if (v === false || v === null || v === undefined) continue;
    if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
    else el.setAttribute(k, v === true ? '' : String(v));
  }
  for (const kid of kids.flat(Infinity)) {
    if (kid === null || kid === undefined || kid === false) continue;
    el.append(kid instanceof Node ? kid : document.createTextNode(String(kid)));
  }
  return el;
}

/** The vendored diagram library (d3-zoom, d3-drag, d3-selection, dagre): loaded when the page is first shown. */
let libPromise = null;
export function loadDiagram() {
  if (!libPromise) libPromise = import('/vendor/diagram.js');
  return libPromise;
}

const dbPath = (db, rest) => `/dbs/${enc(db)}${rest}`;

/** The saved places and view of a project, from the newest deployed version that has the layout file (or none). */
async function savedLayout(db) {
  const list = await call('GET', dbPath(db, '/deployments?page_size=1'));
  if (!list.ok || !list.data || !list.data.latest) return null;
  const items = list.data.items || [];
  const newest = items.find((v) => v.version === list.data.latest) || items[0];
  if (!newest || !newest.files) return null;
  const v = await call('GET', dbPath(db, `/deployments/${newest.version}?source=true`));
  if (!v.ok) return null;
  const f = (v.data.files || []).find((x) => x.path === lib.layoutPath());
  return f ? lib.parseLayout(f.text) : null;
}

export async function dataModelPage(main, db) {
  if (!session.roles[db]) await loadRoles();
  if (!atLeast(db, 'developer')) return mount(main, errorBox(t('dm.need_developer')));
  mount(main, h('p', { id: 'dm-loading' }, t('dm.loading')));
  const [cat, health, saved, dg] = await Promise.all([call('GET', dbPath(db, '/catalog')), call('GET', dbPath(db, '/catalog/health')), savedLayout(db), loadDiagram()]);
  if (!cat.ok) return mount(main, errorBox(problemText(cat)));
  const model = lib.buildModel(cat.data, health.ok ? health.data : null);
  new DataModel(main, db, model, dg, saved, health.ok).start();
}

class DataModel {
  constructor(main, db, model, dg, saved, hasHealth) {
    this.main = main;
    this.db = db;
    this.model = model;
    this.dg = dg;
    this.saved = saved;
    this.hasHealth = hasHealth;
    this.names = lib.startingSet(model);
    this.pos = {};
    this.geoms = {};
    this.mv = false;
    this.sample = false;
    this.health = hasHealth;
    this.samples = new Map();
    this.selected = null;
    this.view = { x: 0, y: 0, k: 1 };
    this.cut = 0;
  }

  // ---- the page ---------------------------------------------------------------------------------------------------

  start() {
    this.message = h('p', { id: 'dm-message', role: 'status', 'aria-live': 'polite' });
    this.details = h('div', { id: 'dm-details', class: 'dm-details', tabindex: '-1' });
    this.textBox = h('section', { id: 'dm-text', class: 'dm-text-view', 'aria-label': t('dm.text.label') });
    this.canvas = h('div', { id: 'dm-canvas', class: 'dm-canvas' });
    this.svg = sv('svg', { id: 'dm-svg', class: 'dm-svg', role: 'application', 'aria-label': t('dm.svg.label'), 'aria-describedby': 'dm-help', tabindex: '0' });
    this.world = sv('g', { class: 'dm-world' });
    this.edgeLayer = sv('g', { class: 'dm-edges' });
    this.cardLayer = sv('g', { class: 'dm-cards' });
    this.world.append(this.edgeLayer, this.cardLayer);
    this.svg.append(this.world);
    this.canvas.append(this.svg);
    mount(this.main,
      h('nav', { 'aria-label': t('crumbs.label'), class: 'crumbs' }, h('a', { href: '#/' }, t('nav.databases')), ' / ', h('a', { href: `#/db/${enc(this.db)}` }, this.db), ' / ', t('dm.title')),
      h('h1', {}, t('dm.title')),
      h('p', { id: 'dm-help' }, t('dm.help')),
      this.toolbar(),
      this.message,
      h('div', { class: 'dm-split' }, this.textBox, h('div', { class: 'dm-picture' }, this.canvas, this.details)));
    this.bindZoom();
    this.rebuild(true);
    this.main.focus();
  }

  toolbar() {
    const search = h('input', { type: 'search', id: 'dm-search', autocomplete: 'off', 'aria-label': t('dm.search.label'), placeholder: t('dm.search.hint') });
    const results = h('ul', { id: 'dm-results', class: 'dm-results', 'aria-label': t('dm.search.results') });
    search.addEventListener('input', () => {
      const found = lib.searchFiles(this.model, search.value).slice(0, 12);
      mount(results, found.map((n) => h('li', {}, button(t('dm.search.add', { name: n }), () => { this.add([n]); this.select(n); }, { class: 'small', 'data-add': n }))));
    });
    const names = [...this.model.files.keys()].sort();
    const options = h('datalist', { id: 'dm-files' }, names.map((n) => h('option', { value: n })));
    const from = h('input', { type: 'text', id: 'dm-path-from', list: 'dm-files', autocomplete: 'off', 'aria-label': t('dm.path.from') });
    const to = h('input', { type: 'text', id: 'dm-path-to', list: 'dm-files', autocomplete: 'off', 'aria-label': t('dm.path.to') });
    const switches = [
      this.check('dm-mv', t('dm.switch.mv'), false, (on) => { this.mv = on; this.rebuild(false); }),
      this.check('dm-sample', t('dm.switch.sample'), false, async (on) => { this.sample = on; if (on) await this.loadSamples(); this.rebuild(false); }),
      this.check('dm-health', t('dm.switch.health'), this.hasHealth, (on) => { this.health = on; this.rebuild(false); }, !this.hasHealth),
    ];
    return h('div', { class: 'dm-toolbar' },
      h('div', { class: 'toolbar' }, h('div', { class: 'field' }, h('label', { for: 'dm-search' }, t('dm.search.label')), search, results),
        h('form', { class: 'dm-path', onsubmit: (e) => { e.preventDefault(); this.findPath(from.value.trim(), to.value.trim()); } },
          h('div', { class: 'field' }, h('label', { for: 'dm-path-from' }, t('dm.path.from')), from), h('div', { class: 'field' }, h('label', { for: 'dm-path-to' }, t('dm.path.to')), to),
          h('button', { type: 'submit', id: 'dm-path-go' }, t('dm.path.go'))), options),
      h('div', { class: 'toolbar' }, switches,
        button(t('dm.grow.out'), () => this.growSelected('out'), { id: 'dm-grow-out', class: 'small' }),
        button(t('dm.grow.in'), () => this.growSelected('in'), { id: 'dm-grow-in', class: 'small' }),
        button(t('dm.hide'), () => this.hideSelected(), { id: 'dm-hide', class: 'small' }),
        button(t('dm.show_all'), () => this.add(lib.fileNames(this.model)), { id: 'dm-all', class: 'small' })),
      h('div', { class: 'toolbar' },
        button(t('dm.zoom.in'), () => this.zoomKey('+'), { id: 'dm-zoom-in', class: 'small', 'aria-label': t('dm.zoom.in_label') }),
        button(t('dm.zoom.out'), () => this.zoomKey('-'), { id: 'dm-zoom-out', class: 'small', 'aria-label': t('dm.zoom.out_label') }),
        button(t('dm.zoom.fit'), () => this.zoomKey('0'), { id: 'dm-zoom-fit', class: 'small', 'aria-label': t('dm.zoom.fit_label') }),
        button(t('dm.save'), () => this.saveLayout(), { id: 'dm-save', class: 'primary small' }),
        button(t('dm.export.svg'), () => this.exportSvg(), { id: 'dm-export-svg', class: 'small' }),
        button(t('dm.export.md'), () => this.exportMarkdown(), { id: 'dm-export-md', class: 'small' })));
  }

  check(id, label, on, change, disabled) {
    const box = h('input', { type: 'checkbox', id, checked: on, disabled: disabled || null });
    box.addEventListener('change', () => change(box.checked));
    return h('label', { class: 'dm-switch', for: id }, box, ' ', label);
  }

  say(text) {
    mount(this.message, text);
    announce(text);
  }

  // ---- what is shown ----------------------------------------------------------------------------------------------

  add(names) {
    const known = lib.onlyKnown(this.model, names);
    const limited = lib.limitCards([...this.names, ...known]);
    this.names = limited.names;
    this.cut = limited.cut;
    this.rebuild(false);
  }

  select(name) {
    this.selected = name;
    const g = this.cardLayer.querySelector(`[data-file="${CSS.escape(name)}"]`);
    if (g) g.focus();
  }

  growSelected(dir) {
    if (!this.selected) return this.say(t('dm.pick_first'));
    const r = lib.grow(this.model, this.names, this.selected, dir);
    this.names = r.names;
    this.cut = r.cut;
    this.rebuild(false);
  }

  hideSelected() {
    if (!this.selected) return this.say(t('dm.pick_first'));
    this.names = this.names.filter((n) => n !== this.selected);
    delete this.pos[this.selected];
    this.selected = null;
    this.cut = 0;
    this.rebuild(false);
  }

  findPath(a, b) {
    if (!this.model.files.has(a) || !this.model.files.has(b)) return this.say(t('dm.path.unknown'));
    const path = lib.findPath(this.model, a, b);
    if (!path) return this.say(t('dm.path.none', { from: a, to: b }));
    const r = lib.limitCards([...this.names, ...path]);
    this.names = r.names;
    this.cut = r.cut;
    this.rebuild(false);
    this.say(t('dm.path.found', { path: path.join(t('dm.path.sep')) }));
  }

  /** One real record of each shown file, when the sample switch is on (a file that cannot be read is simply left without). */
  async loadSamples() {
    for (const n of this.names) {
      if (this.samples.has(n)) continue;
      const r = await call('GET', dbPath(this.db, `/files/${enc(n)}/records?page_size=1`));
      this.samples.set(n, r.ok && r.data.items && r.data.items.length ? r.data.items[0] : null);
    }
  }

  // ---- drawing ----------------------------------------------------------------------------------------------------

  /** Measures every shown card, lays out the new ones, and draws the whole picture and its text view. */
  rebuild(fit) {
    const opts = { sample: this.sample };
    this.geoms = {};
    for (const n of this.names) this.geoms[n] = lib.geometry(this.model.files.get(n), opts);
    const kept = {};
    for (const n of this.names) if (this.pos[n]) kept[n] = this.pos[n];
    const place = { ...(this.saved ? this.saved.cards : {}), ...kept };
    this.pos = lib.layoutCards(this.dg.dagre, this.model, this.names, this.geoms, place);
    if (this.sample) this.loadSamples().then(() => this.drawCards());
    this.drawCards();
    this.drawText();
    if (this.cut > 0) this.say(t('dm.limit', { max: lib.MAX_CARDS, cut: this.cut }));
    else if (this.hiddenRefs > 0) this.say(t('dm.refs_hidden', { n: this.hiddenRefs }));
    if (fit) {
      if (this.saved && this.saved.view) this.setView(this.saved.view);
      else this.zoomKey('0');
    }
  }

  drawCards() {
    mount(this.cardLayer, this.names.map((n) => this.card(n)));
    this.drawEdges();
    const drag = this.dg.drag().container(this.cardLayer).on('drag', (e) => {
      const name = e.subject.name;
      this.pos[name] = { x: this.pos[name].x + e.dx, y: this.pos[name].y + e.dy };
      this.moveCard(name);
    });
    // d3-drag asks for the subject with its own event, whose `sourceEvent` is the press: the card it was on
    drag.subject((event) => {
      const target = event.sourceEvent && event.sourceEvent.target;
      const g = target && target.closest ? target.closest('[data-file]') : null;
      return g ? { name: g.getAttribute('data-file'), x: event.x, y: event.y } : null;
    });
    for (const g of this.cardLayer.querySelectorAll('.dm-head-hit')) this.dg.select(g).call(drag);
  }

  moveCard(name) {
    const g = this.cardLayer.querySelector(`[data-file="${CSS.escape(name)}"]`);
    if (g) g.setAttribute('transform', `translate(${this.pos[name].x} ${this.pos[name].y})`);
    this.drawEdges();
  }

  drawEdges() {
    const { edges, hidden } = lib.edgesOf(this.model, this.names);
    const items = [];
    for (const e of edges) {
      const p = lib.edgePath(e, this.pos, this.geoms);
      if (!p) continue;
      const mark = e.many
        ? sv('path', { class: 'dm-line', d: `M ${p.tx - 10 * p.dir} ${p.ty - 7} L ${p.tx} ${p.ty} L ${p.tx - 10 * p.dir} ${p.ty + 7} M ${p.tx - 10 * p.dir} ${p.ty} L ${p.tx} ${p.ty}` })
        : sv('circle', { class: 'dm-end', cx: p.tx - 4 * p.dir, cy: p.ty, r: 4 });
      items.push(sv('g', { class: 'dm-edge', 'data-edge': e.id }, sv('title', {}, t('dm.edge.title', { from: e.from, field: e.field, to: e.to, reverse: e.reverse })), sv('path', { class: 'dm-line', d: p.d }), mark));
    }
    mount(this.edgeLayer, items);
    this.hiddenRefs = hidden;
  }

  /** One card: a heading, the id and the single fields as rows, each group as a table, and what refers here. */
  card(name) {
    const fm = this.model.files.get(name);
    const g = this.geoms[name];
    const at = this.pos[name];
    const G = lib.GEOM;
    const sample = this.sample ? lib.sampleValues(fm, this.samples.get(name)) : null;
    const root = sv('g', { class: 'dm-card-g', 'data-file': name, transform: `translate(${at.x} ${at.y})`, tabindex: '0', role: 'group', 'aria-label': t('dm.card.label', { name, rows: lib.rowKeys(fm).length }) },
      sv('rect', { class: 'dm-card', width: g.w, height: g.h, rx: 6 }),
      sv('rect', { class: 'dm-head', width: g.w, height: G.head, rx: 6 }),
      sv('rect', { class: 'dm-head-hit', width: g.w, height: G.head, 'data-file': name, fill: 'transparent' }),
      sv('text', { class: 'dm-title', x: G.pad, y: G.head / 2 + 5 }, fm.sensitive ? `${lib.markText('sensitive')} ${name}` : name),
      sv('text', { class: 'dm-title-end', x: g.w - G.pad, y: G.head / 2 + 5, 'text-anchor': 'end' }, fm.records === null ? '' : fm.sampled ? t('dm.records.sampled', { n: fm.records, read: fm.sampled.read }) : t('dm.records', { n: fm.records })));
    if (fm.description) root.append(sv('title', {}, fm.description));
    root.append(this.row(fm, g, 'id', lib.markText('key'), fm.idName, fm.idType, null, sample));
    for (const f of fm.singles) root.append(this.row(fm, g, `f:${f.name}`, f.computed ? lib.markText('formula') : '', f.name, lib.typeText(f), f, sample));
    for (const grp of fm.groups) root.append(this.group(fm, g, grp, sample));
    fm.usedBy.forEach((u, i) => {
      root.append(sv('text', { class: 'dm-used', x: G.pad, y: g.usedTop + i * G.row + G.row / 2 + 4, 'data-used': `${u.file}.${u.field}` }, t('dm.used_by', { file: u.file, field: u.field })));
    });
    root.addEventListener('focusin', () => { this.selected = name; });
    root.addEventListener('click', () => { this.selected = name; });
    return root;
  }

  /** The text of a row's end: its type, then its flags, its MV position and its sample value as they are switched on. */
  rowEnd(f, type) {
    const bits = [type];
    if (f) {
      for (const m of lib.flagMarks(f)) bits.push(lib.markText(m));
      if (this.mv) bits.push(lib.mvText(f));
      const inv = lib.invalidText(f);
      if (inv && this.health) bits.push(inv);
    }
    return bits.join('  ');
  }

  row(fm, g, key, lead, name, type, f, sample) {
    const G = lib.GEOM;
    const y = g.rowY[key];
    const cls = ['dm-row'];
    if (f && f.computed) cls.push('dm-formula');
    if (f && f.computed && f.computed.error) cls.push('dm-broken');
    if (f && f.invalid > 0 && this.health) cls.push('dm-invalid');
    const shown = sample && Object.prototype.hasOwnProperty.call(sample, key) ? sample[key] : undefined;
    const row = sv('g', { class: cls.join(' '), 'data-row': key, tabindex: '-1', role: 'listitem', 'aria-label': this.rowLabel(fm, key, name, type, f) },
      sv('rect', { class: 'dm-rowbg', x: 0, y: y - G.row / 2, width: g.w, height: G.row }),
      sv('text', { class: 'dm-mark', x: G.pad, y: y + 4 }, lead),
      sv('text', { class: 'dm-text', x: G.pad + 16, y: y + 4 }, name),
      sv('text', { class: 'dm-muted', x: g.w - G.pad, y: y + 4, 'text-anchor': 'end' }, this.rowEnd(f, type)));
    if (shown !== undefined) row.append(sv('text', { class: 'dm-sample', x: g.w / 2 - 20, y: y + 4 }, shown === null ? t('dm.masked') : shown));
    if (f && f.description) row.append(sv('title', {}, f.description));
    if (f && f.computed) {
      row.addEventListener('mouseenter', () => this.showFormula(fm.name, f));
      row.addEventListener('mouseleave', () => this.clearFormula());
      row.addEventListener('focus', () => this.showFormula(fm.name, f));
      row.addEventListener('blur', () => this.clearFormula());
    }
    return row;
  }

  rowLabel(fm, key, name, type, f) {
    const bits = [name, type];
    if (f) {
      for (const m of lib.flagMarks(f)) bits.push(lib.markText(m));
      if (f.computed) bits.push(f.computed.stored ? t('dm.formula.stored') : t('dm.formula.virtual'));
      if (f.ref) bits.push(t('dm.text.refers', { name: f.name, file: f.ref.file, reverse: f.ref.reverse, many: f.shape === 'single' ? t('dm.text.one') : t('dm.text.many') }));
      if (this.mv) bits.push(lib.mvText(f));
    }
    return bits.join(', ');
  }

  group(fm, g, grp, sample) {
    const G = lib.GEOM;
    const top = g.groupTop[grp.name];
    const out = sv('g', { class: 'dm-group', 'data-group': grp.name },
      sv('rect', { class: 'dm-grouphead', x: G.pad / 2, y: top, width: g.w - G.pad, height: G.groupHead }));
    const gy = g.rowY[`g:${grp.name}`];
    const head = sv('g', { class: 'dm-row', 'data-row': `g:${grp.name}`, tabindex: '-1', role: 'listitem', 'aria-label': t('dm.group.label', { name: grp.name, summary: lib.groupSummary(grp), health: this.health ? lib.healthText(grp) : '' }) },
      sv('text', { class: 'dm-text', x: G.pad + 4, y: gy + 4 }, t('dm.group.title', { name: grp.name })));
    const level = this.health ? lib.levelOf(grp) : 'ok';
    if (level !== 'ok') {
      const b = sv('g', { class: ['dm-badge', `dm-level-${level}`].join(' '), tabindex: '0', role: 'img', 'aria-label': `${lib.badgeText(grp)}. ${lib.healthText(grp)}`, 'data-level': level },
        sv('rect', { class: 'dm-badgebg', x: g.w - G.pad - 78, y: gy - 9, width: 74, height: 18, rx: 9 }),
        sv('text', { class: 'dm-badgetext', x: g.w - G.pad - 41, y: gy + 4, 'text-anchor': 'middle' }, lib.badgeText(grp)),
        sv('title', {}, lib.healthText(grp)));
      head.append(b);
    }
    out.append(head);
    grp.columns.forEach((c, i) => {
      const key = `c:${grp.name}.${c.name}`;
      const cx = G.pad + i * G.colW;
      const cy = g.rowY[key];
      const cls = ['dm-row', 'dm-col'];
      if (c.computed) cls.push('dm-formula');
      if (c.computed && c.computed.error) cls.push('dm-broken');
      if (c.invalid > 0 && this.health) cls.push('dm-invalid');
      const colTitle = `${c.computed ? `${lib.markText('formula')} ` : ''}${c.name}`;
      const cell = sv('g', { class: cls.join(' '), 'data-row': key, tabindex: '-1', role: 'listitem', 'aria-label': this.rowLabel(fm, key, c.name, lib.typeText(c), c) },
        sv('rect', { class: 'dm-cell', x: cx, y: cy - G.colHead / 2, width: G.colW, height: G.colHead }),
        sv('text', { class: 'dm-text', x: cx + 4, y: cy + 4 }, colTitle),
        sv('text', { class: 'dm-muted', x: cx + G.colW - 4, y: cy + 4, 'text-anchor': 'end' }, this.mv ? lib.mvText(c) : c.ref ? lib.markText('ref') : lib.shapeMark(c.shape) || c.type));
      if (c.description) cell.append(sv('title', {}, c.description));
      if (c.computed) {
        cell.addEventListener('mouseenter', () => this.showFormula(fm.name, c));
        cell.addEventListener('mouseleave', () => this.clearFormula());
        cell.addEventListener('focus', () => this.showFormula(fm.name, c));
        cell.addEventListener('blur', () => this.clearFormula());
      }
      out.append(cell);
      if (sample) {
        const vals = sample[key];
        for (let r = 0; r < G.sampleRows; r += 1) {
          const text = vals === null ? t('dm.masked') : vals && vals[r] !== undefined ? vals[r] : '';
          out.append(sv('text', { class: 'dm-sample', x: cx + 4, y: cy + G.colHead / 2 + (r + 1) * G.row - 6, 'data-sample': `${key}.${r}` }, text));
        }
      }
    });
    const footY = top + G.groupHead + G.colHead + (this.sample ? G.sampleRows * G.row : 0) + G.groupFoot / 2 + 4;
    out.append(sv('text', { class: 'dm-muted dm-summary', x: G.pad + 4, y: footY }, lib.groupSummary(grp)));
    return out;
  }

  // ---- formulas ---------------------------------------------------------------------------------------------------

  /** Lines from a formula to the fields it reads, down the card's side; its inputs are marked while it is hovered or focused. */
  showFormula(file, f) {
    this.clearFormula();
    const fm = this.model.files.get(file);
    const g = this.geoms[file];
    const at = this.pos[file];
    if (!fm || !g || !at) return;
    const from = f.group ? `c:${f.group}.${f.name}` : `f:${f.name}`;
    const layer = sv('g', { class: 'dm-formula-lines' });
    for (const name of f.computed.inputs) {
      const other = [...fm.singles, ...fm.groups.flatMap((x) => x.columns)].find((x) => x.name === name);
      if (!other) continue;
      const key = other.group ? `c:${other.group}.${other.name}` : `f:${other.name}`;
      if (g.rowY[key] === undefined || g.rowY[from] === undefined) continue;
      const y1 = g.rowY[from];
      const y2 = g.rowY[key];
      layer.append(sv('path', { class: 'dm-line dm-flow', d: `M 0 ${y1} C -22 ${y1}, -22 ${y2}, 0 ${y2}` }));
      const row = this.cardLayer.querySelector(`[data-file="${CSS.escape(file)}"] [data-row="${CSS.escape(key)}"]`);
      if (row) row.classList.add('dm-input');
    }
    const root = this.cardLayer.querySelector(`[data-file="${CSS.escape(file)}"]`);
    if (root) root.append(layer);
    if (f.computed.error) this.say(t('dm.formula.broken', { error: f.computed.error }));
  }

  clearFormula() {
    for (const el of this.cardLayer.querySelectorAll('.dm-formula-lines')) el.remove();
    for (const el of this.cardLayer.querySelectorAll('.dm-input')) el.classList.remove('dm-input');
  }

  // ---- the text view ----------------------------------------------------------------------------------------------

  drawText() {
    const items = lib.textView(this.model, this.names, { mv: this.mv });
    mount(this.textBox,
      h('h2', {}, t('dm.text.title')),
      h('ul', { class: 'dm-tree' }, items.map((f) => h('li', { 'data-text-file': f.name },
        h('strong', {}, f.title), f.records ? ` (${f.records})` : '', f.description ? h('p', { class: 'dm-desc' }, f.description) : null,
        h('ul', {}, f.lines.map((l) => h('li', {}, l)), f.groups.map((g) => h('li', {}, g.title, g.health && this.health ? h('p', { class: 'dm-desc' }, g.health) : null, h('ul', {}, g.lines.map((l) => h('li', {}, l))))))))));
  }

  // ---- zoom, keyboard, details ------------------------------------------------------------------------------------

  bindZoom() {
    this.zoomer = this.dg.zoom().scaleExtent([0.05, 8]).filter((e) => (!e.ctrlKey || e.type === 'wheel') && !e.button).on('zoom', (e) => {
      this.view = { x: e.transform.x, y: e.transform.y, k: e.transform.k };
      this.world.setAttribute('transform', `translate(${e.transform.x} ${e.transform.y}) scale(${e.transform.k})`);
    });
    this.dg.select(this.svg).call(this.zoomer).on('dblclick.zoom', null);
    this.svg.addEventListener('keydown', (e) => this.key(e));
  }

  setView(v) {
    this.dg.select(this.svg).call(this.zoomer.transform, this.dg.zoomIdentity.translate(v.x, v.y).scale(v.k));
  }

  size() {
    const r = this.svg.getBoundingClientRect();
    return { w: r.width || 800, h: r.height || 480 };
  }

  zoomKey(key) {
    if (key === '0') {
      const s = this.size();
      return this.setView(lib.fitView(lib.bounds(this.pos, this.geoms), s.w, s.h));
    }
    const k = lib.zoomStep(this.view.k, key);
    const s = this.size();
    const cx = (s.w / 2 - this.view.x) / this.view.k;
    const cy = (s.h / 2 - this.view.y) / this.view.k;
    return this.setView({ k, x: s.w / 2 - cx * k, y: s.h / 2 - cy * k });
  }

  key(e) {
    const card = e.target.closest ? e.target.closest('[data-file]') : null;
    if (e.key === '+' || e.key === '-' || e.key === '0' || e.key === '=' || e.key === '_') {
      e.preventDefault();
      return this.zoomKey(e.key);
    }
    if (!card) return undefined;
    const name = card.getAttribute('data-file');
    if (e.shiftKey && lib.nudge(e.key)) {
      e.preventDefault();
      const d = lib.nudge(e.key);
      this.pos[name] = { x: this.pos[name].x + d.dx, y: this.pos[name].y + d.dy };
      this.moveCard(name);
      return undefined;
    }
    const keys = lib.rowKeys(this.model.files.get(name));
    const rowEl = e.target.closest ? e.target.closest('[data-row]') : null;
    const index = rowEl ? keys.indexOf(rowEl.getAttribute('data-row')) : -1;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp' || e.key === 'Home' || e.key === 'End') {
      e.preventDefault();
      const next = rowEl || e.key === 'ArrowDown' || e.key === 'Home' ? lib.moveRow(keys.length, index < 0 ? -1 : index, e.key) : index;
      const target = card.querySelector(`[data-row="${CSS.escape(keys[Math.max(0, next)])}"]`);
      if (target) target.focus();
      return undefined;
    }
    if (e.key === 'Enter') {
      e.preventDefault();
      this.openDetails(name, rowEl ? rowEl.getAttribute('data-row') : null);
      return undefined;
    }
    if (e.key === 'Escape' && rowEl) {
      card.focus();
    }
    return undefined;
  }

  /** The details of a row (a field, a group, the id) or of the card itself, in words, below the picture. */
  openDetails(name, key) {
    const fm = this.model.files.get(name);
    const rows = [];
    const add = (label, value) => { if (value !== '' && value !== null && value !== undefined) rows.push([label, value]); };
    let title = name;
    if (!key) {
      add(t('dm.d.description'), fm.description);
      add(t('dm.d.records'), fm.records === null ? '' : String(fm.records));
      add(t('dm.d.sensitive'), fm.sensitive ? t('dm.yes') : '');
    } else if (key === 'id') {
      title = fm.idName;
      add(t('dm.d.type'), fm.idType);
      add(t('dm.d.key'), t('dm.yes'));
    } else if (key.startsWith('g:')) {
      const grp = fm.groups.find((x) => x.name === key.slice(2));
      title = grp ? grp.name : key;
      add(t('dm.d.summary'), grp ? lib.groupSummary(grp) : '');
      add(t('dm.d.health'), grp && this.health ? lib.healthText(grp) : '');
      add(t('dm.d.columns'), grp ? grp.columns.map((c) => c.name).join(t('sep.comma')) : '');
    } else {
      const all = [...fm.singles, ...fm.groups.flatMap((x) => x.columns)];
      const f = all.find((x) => (x.group ? `c:${x.group}.${x.name}` : `f:${x.name}`) === key);
      if (f) {
        title = f.name;
        add(t('dm.d.type'), lib.typeText(f));
        add(t('dm.d.description'), f.description);
        add(t('dm.d.flags'), lib.flagMarks(f).map((m) => lib.markText(m)).join(t('sep.comma')));
        add(t('dm.d.mv'), lib.mvText(f));
        add(t('dm.d.invalid'), f.invalid > 0 ? String(f.invalid) : '');
        if (f.ref) add(t('dm.d.refers'), t('dm.text.refers', { name: f.name, file: f.ref.file, reverse: f.ref.reverse, many: f.shape === 'single' ? t('dm.text.one') : t('dm.text.many') }));
        if (f.computed) {
          add(t('dm.d.formula'), f.computed.expr);
          add(t('dm.d.reads'), f.computed.inputs.join(t('sep.comma')));
          add(t('dm.d.mode'), f.computed.stored ? t('dm.formula.stored') : t('dm.formula.virtual'));
          add(t('dm.d.error'), f.computed.error || '');
        }
      }
    }
    mount(this.details, h('h2', {}, t('dm.d.title', { name: title, file: name })), h('dl', {}, rows.map(([k, v]) => [h('dt', {}, k), h('dd', {}, v)])));
    this.details.focus();
  }

  // ---- saving and exporting ---------------------------------------------------------------------------------------

  /** The places of the cards and the view as a project file, deployed as the next candidate with the rest of the newest version. */
  async saveLayout() {
    const list = await call('GET', dbPath(this.db, '/deployments?page_size=1'));
    if (!list.ok) return this.say(problemText(list));
    let version = { programs: [], files: [] };
    if (list.data.latest) {
      const v = await call('GET', dbPath(this.db, `/deployments/${list.data.latest}?source=true`));
      if (!v.ok) return this.say(problemText(v));
      version = v.data;
    }
    const bundle = lib.bundleWithLayout(version, lib.layoutText(this.pos, this.view));
    const r = await call('POST', dbPath(this.db, '/deployments'), bundle);
    if (!r.ok) return this.say(problemText(r));
    this.say(t('dm.saved', { version: r.data.version, path: lib.layoutPath() }));
    return undefined;
  }

  exportSvg() {
    if (!this.names.length) return;
    const box = lib.bounds(this.pos, this.geoms);
    const inner = new XMLSerializer().serializeToString(this.worldClone());
    downloadText(t('dm.export.file_svg'), lib.svgDocument(inner, box, t('dm.title')), 'image/svg+xml');
  }

  /** A copy of the picture without the zoom and without what is only for the page (focus, listeners are not copied). */
  worldClone() {
    const copy = this.world.cloneNode(true);
    copy.removeAttribute('transform');
    for (const el of copy.querySelectorAll('[tabindex]')) el.removeAttribute('tabindex');
    for (const el of copy.querySelectorAll('.dm-head-hit, .dm-formula-lines')) el.remove();
    return copy;
  }

  exportMarkdown() {
    downloadText(t('dm.export.file_md'), lib.textMarkdown(this.model, this.names, { mv: this.mv }), 'text/markdown');
  }
}
