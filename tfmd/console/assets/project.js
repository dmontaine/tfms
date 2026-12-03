// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The Project page (W2a, D5): everything the live version of a database holds as one tree - files with their fields, refs and indexes,
// forms with their controls, reports with their bands and elements, queries, dashboards, programs, apps, jobs, diagrams and
// fragments - and, for a field, where it is used.  It uses two routes: GET /dbs/{db}/project/tree and GET /dbs/{db}/project/uses.
// The keyboard does everything the pointer does: Up and Down move, Right opens a branch and Left closes it, Enter opens the editor,
// U asks where a field is used.  Text nodes only.

import { atLeast, call, loadRoles, session } from './api.js';
import { announce, enc, errorBox, h, mount, problemText } from './dom.js';
import { t } from './i18n.js';
import { buildRows, fieldSpec, keyStep, pageOf, wayTo } from './projectlib.js';
import { designerAddress, goodName } from './formdesignlib.js';

/** The words a row shows for its kind: a group has a title of its own, any other node its kind's name. */
function kindWord(row) {
  return row.level === 1 ? t(`prj.group.${row.node.kind}`) : t(`prj.kind.${row.node.kind}`);
}

export async function projectPage(main, db, params) {
  if (!session.roles[db]) await loadRoles();
  if (!atLeast(db, 'developer')) return mount(main, errorBox(t('prj.no_dev')));
  const r = await call('GET', `/dbs/${enc(db)}/project/tree`);
  if (!r.ok) return mount(main, errorBox(problemText(r)));
  const nodes = r.data.nodes;
  const open = new Set(nodes.map((_, i) => String(i)));
  let current = null; // the key of the row that has the focus
  const wanted = params && params.get ? wayTo(nodes, params.get('node')) : null;
  if (wanted) {
    for (const k of wanted.open) open.add(k);
    current = wanted.key;
  }
  const tree = h('ul', { role: 'tree', id: 'project-tree', class: 'prj-tree', 'aria-label': t('prj.tree_aria') });
  const detail = h('div', { id: 'project-detail', class: 'card prj-detail', 'aria-live': 'polite' });
  const used = h('div', { id: 'project-used' });
  let rows = [];

  const indexOf = (key) => rows.findIndex((x) => x.key === key);

  /** The rows that show, drawn as nested lists (a closed branch draws none of its children). */
  function draw(focus) {
    rows = buildRows(nodes, open);
    if (current === null || indexOf(current) < 0) current = rows.length ? rows[0].key : null;
    const item = (row) => {
      const isCurrent = row.key === current;
      const kids = rows.filter((x) => x.parent === row.key);
      return h('li', {
        role: 'treeitem', 'aria-level': row.level, 'aria-selected': isCurrent ? 'true' : 'false', 'aria-expanded': row.hasKids ? (open.has(row.key) ? 'true' : 'false') : null,
        tabindex: isCurrent ? '0' : '-1', 'data-key': row.key, 'data-kind': row.node.kind, 'data-name': row.node.name,
      },
      h('div', { class: isCurrent ? 'prj-row current' : 'prj-row', onclick: () => { pick(row.key); if (row.hasKids) toggle(row.key, open.has(row.key) ? 'close' : 'open'); }, ondblclick: () => activate(row.key) },
        h('span', { class: 'prj-twisty', 'aria-hidden': 'true' }, row.hasKids ? (open.has(row.key) ? '▾' : '▸') : ''),
        h('span', { class: 'prj-kind' }, kindWord(row)),
        row.level === 1 ? null : h('span', { class: 'prj-name' }, row.node.name),
        row.level === 1 && row.hasKids ? h('span', { class: 'tag' }, t('prj.count', { n: row.node.children.length })) : null),
      kids.length ? h('ul', { role: 'group' }, kids.map(item)) : null);
    };
    mount(tree, rows.filter((x) => x.parent === null).map(item));
    showDetail();
    if (focus) tree.querySelector('[tabindex="0"]')?.focus();
  }

  function pick(key) {
    if (key !== current) mount(used);
    current = key;
    draw(true);
  }

  function toggle(key, how) {
    if (how === 'open') open.add(key); else open.delete(key);
    draw(true);
  }

  /** Opens the editor of a row: its own page, or - for what has no page yet - the detail beside the tree. */
  function activate(key) {
    const row = rows[indexOf(key)];
    if (!row) return;
    const page = pageOf(row.node, db);
    if (page) location.hash = page;
    else { current = key; draw(true); }
  }

  function showDetail() {
    const row = rows[indexOf(current)];
    if (!row) return mount(detail, h('p', {}, t('prj.detail.none')));
    const page = pageOf(row.node, db);
    const spec = fieldSpec(row);
    mount(detail,
      h('h2', {}, t('prj.detail.of', { kind: kindWord(row), name: row.level === 1 ? '' : row.node.name })),
      row.node.children && row.node.children.length === 0 ? h('p', {}, t('prj.empty')) : null,
      h('p', {}, page ? h('a', { href: page, id: 'project-open', class: 'button' }, t('prj.open')) : null,
        row.level > 1 && row.node.kind === 'form' ? h('a', { href: designerAddress(db, row.node.name), id: 'project-design', class: 'button' }, t('fd.open')) : null,
        spec ? h('button', { type: 'button', id: 'project-where-used', onclick: () => whereUsed(spec) }, t('prj.where_used')) : null),
      row.level === 1 && row.node.kind === 'forms' ? newFormBox(row) : null,
      used);
  }

  /** "New form": a name and a file; the designer opens on a form of controls with one control for each field of the file. */
  function newFormBox(row) {
    const files = (nodes.find((n) => n.kind === 'files') || { children: [] }).children.map((f) => f.name);
    if (!files.length) return h('p', { id: 'project-new-none' }, t('fd.new.no_files'));
    const taken = new Set(row.node.children.map((f) => f.name));
    const name = h('input', { type: 'text', id: 'project-new-name', autocomplete: 'off', spellcheck: 'false', 'aria-describedby': 'project-new-error' });
    const file = h('select', { id: 'project-new-file' }, files.map((f) => h('option', { value: f }, f)));
    const err = h('p', { class: 'error', id: 'project-new-error', role: 'alert' });
    const go = () => {
      const n = name.value.trim();
      if (!goodName(n)) return mount(err, t('fd.new.bad_name'));
      if (taken.has(n)) return mount(err, t('fd.new.exists'));
      location.hash = designerAddress(db, n, file.value);
      return undefined;
    };
    name.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); go(); } });
    return h('div', { class: 'card', id: 'project-new-form' }, h('h3', {}, t('fd.new.title')),
      h('div', { class: 'field' }, h('label', { for: 'project-new-name' }, t('fd.new.name')), name),
      h('div', { class: 'field' }, h('label', { for: 'project-new-file' }, t('fd.new.file')), file), err,
      h('button', { type: 'button', id: 'project-new-go', class: 'primary', onclick: go }, t('fd.new.create')));
  }

  async function whereUsed(spec) {
    const u = await call('GET', `/dbs/${enc(db)}/project/uses?field=${enc(spec)}&page_size=1000`);
    if (!u.ok) {
      mount(used, errorBox(t('prj.used.failed', { field: spec, why: problemText(u) })));
      return;
    }
    const items = u.data.items;
    if (!items.length) {
      mount(used, h('p', { id: 'project-used-none' }, t('prj.used.none', { field: spec })));
      announce(t('prj.used.none', { field: spec }));
      return;
    }
    mount(used,
      h('h3', {}, t('prj.used.title', { field: spec })),
      h('ul', { class: 'prj-used', id: 'project-used-list' }, items.map((x) => h('li', { 'data-kind': x.kind, 'data-name': x.name },
        h('a', { href: x.open }, x.via ? t('prj.used.via', { kind: t(`prj.kind.${x.kind}`), name: x.name, via: x.via }) : t('prj.used.plain', { kind: t(`prj.kind.${x.kind}`), name: x.name })),
      ))));
    announce(t('prj.used.title', { field: spec }));
  }

  tree.addEventListener('keydown', (e) => {
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    const at = indexOf(current);
    const step = keyStep(rows, at, e.key, open);
    if (!step) return;
    e.preventDefault();
    if (step.toggle) return toggle(current, step.toggle);
    if (step.activate) return activate(current);
    if (step.used) {
      const spec = fieldSpec(rows[at]);
      if (spec) whereUsed(spec);
      return;
    }
    if (step.index !== at) pick(rows[step.index].key);
  });

  mount(main,
    h('nav', { 'aria-label': t('crumbs.label'), class: 'crumbs' }, h('a', { href: '#/' }, t('nav.databases')), ' / ', h('a', { href: `#/db/${enc(db)}` }, db), ' / ', t('prj.link')),
    h('h1', {}, t('prj.title', { db })),
    h('p', {}, t('prj.intro')),
    h('p', { class: 'crumbs' }, t('prj.keys')),
    h('div', { class: 'prj-split' }, h('div', { class: 'card' }, tree), detail));
  draw(false);
  main.focus();
}
