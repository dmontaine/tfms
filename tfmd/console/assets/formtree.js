// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// A form written with `controls` (form/1, W2a): the resolved form the server gives lists its controls in depth-first order, each with
// its kind, id, label, anchor and the place it nests in (`parent`); a bound control names the stable ids of the answer's `fields`.
// This module is the page's half of it: the pure part (the tree of the flat list, the classes an anchor becomes, the field or group a
// control shows) that Deno tests, and the part that draws a tree of sections, tabs, columns, fields, groups, texts, buttons and
// computed values.  The fields and groups themselves are drawn by the form page (forms.js) and handed in, so a field is the same
// control here as in every other form.  Text only ever goes in as text nodes.  Keyboard order is the order of the list: nothing is
// reordered by the layout, and a hidden-on-a-phone control is not in the phone's tab order at all.

import { button, h } from './dom.js';
import { t } from './i18n.js';
import { groupMembers, hasPath } from './formlib.js';

/** The kinds that hold other controls. */
export const CONTAINERS = ['section', 'tabs', 'tab', 'columns'];

/** The caption a button gets when the form gives it none: one catalog message for each built-in action. */
export const ACTION_LABELS = {
  save: 'frm.btn.save',
  cancel: 'frm.btn.cancel',
  new: 'frm.btn.new',
  delete: 'frm.btn.delete',
  next: 'frm.btn.next',
  previous: 'frm.btn.previous',
};

/**
 * The controls as a tree: [{ control, kids: [...] }] in the list's order.  The server gives a flat list in depth-first order with the
 * container's id in `parent`; a control whose container is not in the list (it was left out) is dropped with it.
 */
export function controlTree(controls) {
  const nodes = new Map();
  const roots = [];
  for (const c of controls || []) {
    const node = { control: c, kids: [] };
    nodes.set(c.id, node);
    if (c.parent === null || c.parent === undefined) roots.push(node);
    else if (nodes.has(c.parent)) nodes.get(c.parent).kids.push(node);
  }
  return roots;
}

/**
 * The classes that carry an anchor (F4).  The grid has four columns: `anc-t-N` is how many of them the control takes on a tablet
 * (default 4), `anc-d-N` on a desktop (default: what the tablet has), `anc-grow` takes the rest of its row, `anc-p-hide` takes the
 * control off a phone.  A control with no anchor is full width everywhere, like the fields of any other form.
 */
export function anchorClasses(anchor) {
  const a = anchor || {};
  const span = (v, d) => (Number.isInteger(v) && v >= 1 && v <= 4 ? v : d);
  const tablet = span(a.tablet, 4);
  const desktop = span(a.desktop, tablet);
  const out = ['ctl', 'anc-t-' + tablet, 'anc-d-' + desktop];
  if (a.grow === true) out.push('anc-grow');
  if (a.phone === 'hide') out.push('anc-p-hide');
  return out.join(' ');
}

/**
 * What a bound control shows: { kind: 'field', field } for a field or a ref, { kind: 'group', name, fields } for a group (a field that
 * is a column of a group is the whole group, as everywhere), or null when the control is unbound, or its fields are not in the answer
 * (the person may not read them) or are hidden.
 */
export function controlItem(form, c) {
  const bind = c.bind;
  if (!bind) return null;
  const byId = new Map(form.fields.map((f) => [String(f.id), f]));
  if (bind.group !== undefined) {
    const members = groupMembers(form, bind.group).filter((f) => !f.hidden);
    return members.length ? { kind: 'group', name: bind.group, fields: members } : null;
  }
  const f = byId.get(String(bind.field !== undefined ? bind.field : bind.ref));
  if (!f || f.hidden) return null;
  const groups = new Set((form.groups || []).map((g) => g.name));
  if (f.group && groups.has(f.group) && !hasPath(f) && !String(f.key).includes('.')) {
    return { kind: 'group', name: f.group, fields: groupMembers(form, f.group).filter((x) => !x.hidden) };
  }
  return { kind: 'field', field: f };
}

/** The caption of a button: the form's own words, else the catalog's for its action. */
export function buttonCaption(c) {
  if (c.label) return c.label;
  const key = ACTION_LABELS[c.action];
  return key ? t(key) : '';
}

/** The columns of a columns control: 2 to 4 (2 when the form does not say). */
export function columnCount(c) {
  const n = Number(c.count);
  return Number.isInteger(n) && n >= 2 && n <= 4 ? n : 2;
}

let uid = 0;

/** A class list from its parts. */
const cls = (...parts) => parts.filter(Boolean).join(' ');

/**
 * Draws the controls of a form.
 *
 * `host` is what the form page gives:
 *   field(f)          the element of one field (label, control, help)
 *   group(item)       the element of one group, drawn once however many of its columns are bound
 *   action(name)      the function a button of that action runs, or null when it cannot be done now (the button is then disabled)
 * Returns the elements, in the list's order.
 */
export function renderControls(form, host) {
  const seenGroups = new Set();
  const draw = (node) => {
    const c = node.control;
    const common = { class: anchorClasses(c.anchor), 'data-control': c.id, 'data-kind': c.kind };
    switch (c.kind) {
      case 'section':
        return h('section', { ...common, class: cls(common.class, 'card', 'ctl-section'), 'aria-label': c.label ? null : t('frm.section.aria') },
          c.label ? h('h2', {}, c.label) : null,
          c.help ? h('p', { class: 'ctl-help' }, c.help) : null,
          h('div', { class: 'ctl-grid' }, node.kids.map(draw)));
      case 'tabs':
        return drawTabs(node, common, draw);
      case 'tab':
        // a tab outside tabs (the server refuses it): its content, plainly
        return h('div', common, node.kids.map(draw));
      case 'columns':
        return h('div', { ...common, class: cls(common.class, 'ctl-cols', 'ctl-cols-' + columnCount(c)) }, node.kids.map(draw));
      case 'text':
        return h('p', { ...common, class: cls(common.class, 'ctl-text') }, c.label || '');
      case 'button': {
        const run = host.action(c.action);
        return h('div', common, button(buttonCaption(c), run || (() => {}), { 'data-action': c.action, disabled: run ? null : true, class: c.action === 'save' ? 'primary' : c.action === 'delete' ? 'danger' : null }));
      }
      case 'computed':
        // an unbound display: its value comes from an event or a formula, which a later round builds; it is empty until then
        return h('div', { ...common, class: cls(common.class, 'field', 'ctl-computed') }, h('span', { class: 'ctl-computed-label' }, c.label || ''), h('output', { 'aria-label': c.label || null }));
      case 'field':
      case 'table':
      case 'lookup':
      case 'list_lookup': {
        const item = controlItem(form, c);
        if (!item) return null;
        if (item.kind === 'group') {
          if (seenGroups.has(item.name)) return null;
          seenGroups.add(item.name);
          return h('div', common, host.group(item));
        }
        return h('div', common, host.field(item.field));
      }
      default:
        return null;
    }
  };
  return controlTree(form.controls).map(draw).filter(Boolean);
}

/** A tabs control: a tab list that arrows, Home and End move along, and the panel of the chosen tab. */
function drawTabs(node, common, draw) {
  const id = `tabs-${++uid}`;
  const tabs = node.kids.filter((k) => k.control.kind === 'tab');
  let chosen = 0;
  const buttons = [];
  const panels = [];
  const choose = (i, focus) => {
    chosen = Math.max(0, Math.min(tabs.length - 1, i));
    buttons.forEach((b, k) => {
      b.setAttribute('aria-selected', k === chosen ? 'true' : 'false');
      b.setAttribute('tabindex', k === chosen ? '0' : '-1');
    });
    panels.forEach((p, k) => { p.hidden = k !== chosen; });
    if (focus) buttons[chosen].focus();
  };
  tabs.forEach((tab, i) => {
    const c = tab.control;
    buttons.push(h('button', {
      type: 'button', role: 'tab', id: `${id}-t${i}`, 'aria-controls': `${id}-p${i}`, 'data-tab': c.id,
      onclick: () => choose(i, false),
      onkeydown: (e) => {
        const move = { ArrowRight: i + 1, ArrowDown: i + 1, ArrowLeft: i - 1, ArrowUp: i - 1, Home: 0, End: tabs.length - 1 }[e.key];
        if (move === undefined) return;
        e.preventDefault();
        choose(move, true);
      },
    }, c.label || c.id));
    panels.push(h('div', { role: 'tabpanel', id: `${id}-p${i}`, 'aria-labelledby': `${id}-t${i}`, class: 'ctl-panel', 'data-control': c.id, 'data-kind': 'tab' }, h('div', { class: 'ctl-grid' }, tab.kids.map(draw))));
  });
  const root = h('div', { ...common, class: cls(common.class, 'ctl-tabs') },
    h('div', { role: 'tablist', class: 'ctl-tablist', 'aria-label': node.control.label || t('frm.tabs.aria') }, buttons),
    panels);
  if (tabs.length) choose(0, false);
  return root;
}
