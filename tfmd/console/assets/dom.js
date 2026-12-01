// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// Small helpers for building the page. Text only ever goes in as text nodes (never as markup),
// so nothing a record or a user name holds can run as script.

import { has, t } from './i18n.js';
import { isoOf, localTime } from './timelib.js';

export function h(tag, props, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props || {})) {
    if (v === false || v === null || v === undefined) continue;
    if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
    else if (k === 'class') el.className = v;
    else if (k === 'value') el.value = v;
    else if (k === 'checked') el.checked = Boolean(v);
    else el.setAttribute(k, v === true ? '' : String(v));
  }
  append(el, kids);
  return el;
}

function append(el, kids) {
  for (const k of kids.flat(Infinity)) {
    if (k === null || k === undefined || k === false) continue;
    el.append(k instanceof Node ? k : document.createTextNode(String(k)));
  }
}

/**
 * A catalog message with an element in it ("Admin mode, {time} left"): the text is formatted with a marker
 * where each element goes, then split there, so a translation may put the element anywhere in its sentence.
 * Returns the pieces (text and nodes) for `h()` or `mount()`.
 */
export function rich(key, params = {}) {
  const nodes = [];
  const plain = {};
  for (const [k, v] of Object.entries(params)) {
    if (typeof Node !== 'undefined' && v instanceof Node) { plain[k] = `\u0001${nodes.length}\u0002`; nodes.push(v); } else plain[k] = v;
  }
  return t(key, plain).split(/\u0001(\d+)\u0002/).map((p, i) => (i % 2 ? nodes[Number(p)] : p));
}

/**
 * A page that is drawn by an older navigation than the one now showing must not draw: its data arrived late.  The router hands
 * each page a view of the main element that knows whether its navigation is still the current one (`root[STALE]()`), and
 * `mount` then draws nothing.
 */
export const STALE = Symbol('stale');

export function mount(root, ...kids) {
  if (typeof root[STALE] === 'function' && root[STALE]()) return;
  root.replaceChildren();
  append(root, kids);
}

export function announce(message) {
  const live = document.getElementById('live');
  if (!live) return;
  live.textContent = '';
  setTimeout(() => { live.textContent = message; }, 20);
}

/** A time (ms or ISO text) in the viewer's own time with the zone's name; '-' for none. */
export function when(t) {
  return localTime(t);
}

/** The same as an element: a <time> whose tooltip (and datetime) is the ISO form, for the viewer who wants UTC. */
export function timeEl(t) {
  const iso = isoOf(t);
  return h('time', { datetime: iso || null, title: iso || null }, localTime(t));
}

/** A labelled form control: the label is tied to the control, so it is read out and clickable. */
export function field(id, label, control, hint) {
  control.id = id;
  return h('div', { class: 'field' }, h('label', { for: id }, label), control, hint ? h('small', {}, hint) : null);
}

export function input(props) {
  return h('input', { type: 'text', autocomplete: 'off', spellcheck: 'false', ...props });
}

export function button(text, onclick, props) {
  return h('button', { type: 'button', onclick, ...props }, text);
}

/**
 * A problem document as a sentence. A closed switch (403 `permission.denied`, reason `gate`) names the
 * switch; the request's `instance` id is added as a reference, so a person can quote it to support.
 */
export function problemText(r) {
  const d = r.data || {};
  let word;
  if (d.code === 'permission.denied' && d.reason === 'gate' && d.gate) {
    word = t('error.gate', { switch: has(`gate.${d.gate}`) ? t(`gate.${d.gate}`) : d.gate });
  } else if (d.code === 'permission.denied' && d.detail) {
    word = d.detail;
  } else {
    word = d.code && has(`problem.${d.code}`) ? t(`problem.${d.code}`) : d.detail || d.title || t('error.request_failed');
  }
  const text = t('error.with_code', { text: word, code: d.code || r.status });
  return d.instance ? t('error.with_ref', { text, id: d.instance }) : text;
}

export function errorBox(text) {
  return h('p', { class: 'error', role: 'alert' }, text);
}

export function enc(s) {
  return encodeURIComponent(s);
}
