// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The action-table framework (studio design, principle 4): a page declares its actions ONCE, as
// data - name, key, menu place, help, and when it is unavailable and why - and everything the
// person sees is made from that table: the keys, the menu bar, the context menu, the help panel
// and the action finder.  This file is the pure half (no DOM, so Deno can test it); actionui.js
// draws it.
//
// An action:  { name, label, help, key | keys, menu, context, when, why }
//   name    a lower-case id, unique in the page and across the global table
//   key     'ctrl+s' (modifiers ctrl, alt, shift in that order, then the key); `keys` for several
//   menu    where it sits in the menu bar: File, Edit, View, Go, Help
//   context true: it is also in the context menu of the page's rows
//   when    the name of a flag the page sets; the action is available only while it is true
//   why     the plain words shown beside it while it is not available

import { t } from './i18n.js';

/** The places of the menu bar, in order. */
export const MENUS = ['File', 'Edit', 'View', 'Go', 'Help'];

/**
 * Keys the browser (or the system) owns.  A page binds none of them: the browser would act first or
 * the page would take away what the person expects.  Ctrl-S (save) and Ctrl-Shift-P (the finder)
 * are NOT here: the design takes them, on purpose, and the page calls preventDefault.
 */
export const RESERVED_KEYS = [
  'ctrl+w', 'ctrl+shift+w', 'ctrl+n', 'ctrl+shift+n', 'ctrl+t', 'ctrl+shift+t', 'ctrl+q', 'ctrl+shift+q',
  'ctrl+tab', 'ctrl+shift+tab', 'ctrl+pageup', 'ctrl+pagedown', 'ctrl+f4', 'alt+f4',
  'ctrl+1', 'ctrl+2', 'ctrl+3', 'ctrl+4', 'ctrl+5', 'ctrl+6', 'ctrl+7', 'ctrl+8', 'ctrl+9', 'ctrl+0',
  'ctrl+l', 'ctrl+k', 'ctrl+e', 'ctrl+r', 'ctrl+shift+r', 'ctrl+f5', 'shift+f5', 'f5', 'f6', 'f7', 'f3', 'f11', 'f12',
  'ctrl+u', 'ctrl+o', 'ctrl+p', 'ctrl+d', 'ctrl+shift+d', 'ctrl+h', 'ctrl+j', 'ctrl+f', 'ctrl+g', 'ctrl+shift+g',
  'ctrl+shift+i', 'ctrl+shift+j', 'ctrl+shift+c', 'ctrl+shift+b', 'ctrl+shift+delete', 'ctrl+shift+o',
  'ctrl+=', 'ctrl+-', 'ctrl++', 'ctrl+a',
  'alt+left', 'alt+right', 'alt+home', 'alt+d', 'alt+e', 'alt+f', 'alt+space', 'alt+tab',
];

/** The keys the studio takes on purpose (design principle 4). */
export const TAKEN_KEYS = ['ctrl+s', 'ctrl+shift+p', 'f1', '?', '/', 'escape'];

const MODS = ['ctrl', 'alt', 'shift'];

/** The canonical text of a key spec: modifiers in the order ctrl, alt, shift, then the key, all lower case. */
export function normalizeKey(spec) {
  const parts = String(spec).trim().toLowerCase().split('+');
  let key = parts.pop();
  if (key === '' && parts.length && parts[parts.length - 1] === '') { parts.pop(); key = '+'; }
  const mods = parts.filter((p) => p !== '');
  for (const m of mods) {
    if (!MODS.includes(m) && m !== 'meta' && m !== 'cmd') throw new Error(`unknown modifier ${m} in key ${spec}`);
  }
  if (!key) throw new Error(`empty key in ${spec}`);
  if (key === 'esc') key = 'escape';
  if (key === ' ') key = 'space';
  const set = new Set(mods.map((m) => (m === 'meta' || m === 'cmd' ? 'ctrl' : m)));
  return [...MODS.filter((m) => set.has(m)), key].join('+');
}

/** The canonical key of a keyboard event (a browser KeyboardEvent or anything with the same members). */
export function keyOfEvent(e) {
  let key = String(e.key || '').toLowerCase();
  if (key === 'esc') key = 'escape';
  if (key === ' ') key = 'space';
  const mods = [];
  if (e.ctrlKey || e.metaKey) mods.push('ctrl');
  if (e.altKey) mods.push('alt');
  // Shift is part of a printable character already ('?' is shift-/); it only counts with another modifier or a named key.
  if (e.shiftKey && (key.length > 1 || mods.length)) mods.push('shift');
  return [...mods, key].join('+');
}

/** The key as the person reads it: ctrl+shift+p -> Ctrl+Shift+P. */
export function keyText(k) {
  return normalizeKey(k).split('+').map((p) => (p.length === 1 ? p.toUpperCase() : p[0].toUpperCase() + p.slice(1))).join('+');
}

/** All key specs of an action, normalised. */
export function keysOf(a) {
  const k = a.keys || (a.key ? [a.key] : []);
  return k.map(normalizeKey);
}

/**
 * The problems of a page's table (an empty list when it is sound): a missing name, label or help; a bad
 * name; a duplicate name or key (within the table or against `others`, the global table); a menu that
 * does not exist; a key the browser owns.
 */
export function validateTable(page, actions, others = [], checkText = true) {
  const bad = [];
  const names = new Set(others.map((a) => a.name));
  const keys = new Map();
  for (const o of others) for (const k of keysOf(o)) keys.set(k, o.name);
  for (const a of actions) {
    const at = `${page}: ${a.name || '(no name)'}`;
    if (!a.name || !/^[a-z][a-z0-9.]*$/.test(a.name)) bad.push(`${at}: the name must be lower case letters, digits and dots`);
    if (names.has(a.name)) bad.push(`${at}: the name is used twice`);
    names.add(a.name);
    if (checkText && !a.label) bad.push(`${at}: no label`);
    if (checkText && !a.help) bad.push(`${at}: no help text`);
    if (a.menu !== undefined && !MENUS.includes(a.menu)) bad.push(`${at}: there is no menu ${a.menu}`);
    if (checkText && a.when && !a.why) bad.push(`${at}: it can be unavailable (when ${a.when}) but says no why`);
    let ks = [];
    try { ks = keysOf(a); } catch (e) { bad.push(`${at}: ${e.message}`); }
    for (const k of ks) {
      if (RESERVED_KEYS.includes(k)) bad.push(`${at}: ${k} is a key the browser owns`);
      if (keys.has(k)) bad.push(`${at}: ${k} is also ${keys.get(k)}`);
      keys.set(k, a.name);
    }
  }
  return bad;
}

/** The catalog keys of an action's words: `action.<page>.<name>.label`, `.help` and (when it can be unavailable) `.why`. */
export function actionKeys(page, a) {
  const base = `action.${page}.${a.name}`;
  return a.when ? [`${base}.label`, `${base}.help`, `${base}.why`] : [`${base}.label`, `${base}.help`];
}

/**
 * Throws when the table has a problem; returns it (frozen) otherwise.  An action is declared WITHOUT its
 * words (`{ name, key, menu, when, why: true }`): label, help and why are read from the catalog when they
 * are asked for, so they follow the language in force (the catalog test checks every key exists).
 */
export function defineTable(page, actions, others = []) {
  const bad = validateTable(page, actions, others, false);
  for (const a of actions) if (a.when && !a.why) bad.push(`${page}: ${a.name}: it can be unavailable (when ${a.when}) but says no why`);
  if (bad.length) throw new Error('action table ' + page + ' is wrong: ' + bad.join('; '));
  return Object.freeze(actions.map((a) => {
    const o = { ...a };
    const base = `action.${page}.${a.name}`;
    const word = (member) => Object.defineProperty(o, member, { get: () => t(`${base}.${member}`), enumerable: true });
    word('label');
    word('help');
    if (a.when) word('why');
    return Object.freeze(o);
  }));
}

/** The menu's name in the language in force (the id stays File, Edit, View, Go, Help). */
export function menuText(menu) {
  return t(`menu.${menu}`);
}

/** Whether an action is available under the page's flags, and if not why. */
export function availability(a, flags) {
  if (a.when && !flags[a.when]) return { enabled: false, why: a.why };
  return { enabled: true, why: null };
}

/** The menu bar: [{menu, items: [{name, label, key, enabled, why, help}]}], in the order of MENUS; an empty menu is left out. */
export function menuModel(actions, flags) {
  const out = [];
  for (const m of MENUS) {
    const items = actions.filter((a) => a.menu === m).map((a) => {
      const v = availability(a, flags);
      const ks = keysOf(a);
      return { name: a.name, label: a.label, help: a.help, key: ks.length ? keyText(ks[0]) : '', enabled: v.enabled, why: v.why };
    });
    if (items.length) out.push({ menu: m, label: menuText(m), items });
  }
  return out;
}

/** The context menu: the actions marked `context`, with their availability. */
export function contextModel(actions, flags) {
  return actions.filter((a) => a.context).map((a) => ({ name: a.name, label: a.label, ...availability(a, flags) }));
}

/** The help panel's rows: every action with its keys, its menu and its words. */
export function helpRows(actions, flags = {}) {
  return actions.map((a) => ({ name: a.name, label: a.label, keys: keysOf(a).map(keyText), menu: a.menu || '', menuLabel: a.menu ? menuText(a.menu) : '', help: a.help, ...availability(a, flags) }));
}

/** key -> action, for one table (global first, then the page's). */
export function keyIndex(actions) {
  const m = new Map();
  for (const a of actions) for (const k of keysOf(a)) m.set(k, a);
  return m;
}

/**
 * The action a keyboard event asks for, or null.  In a text field only keys with Ctrl or Alt, function
 * keys and Escape count: typing a letter, '/' or '?' there is typing.
 */
export function resolveKey(index, e, inField) {
  const k = keyOfEvent(e);
  const a = index.get(k);
  if (!a) return null;
  if (inField) {
    const named = k.length > 1 && !k.includes('+');
    const modified = k.includes('ctrl+') || k.includes('alt+');
    if (!(modified || (named && (/^f\d+$/.test(k) || k === 'escape')))) return null;
  }
  return a;
}

/**
 * The action finder: every action whose label, name or help matches the words typed (all words, in any
 * order; then a loose in-order match of the letters), best first.  Unavailable ones are listed too, with
 * their reason: a person looking for a thing should learn why it is not on offer.
 */
export function findActions(actions, flags, query) {
  const words = String(query || '').toLowerCase().split(/\s+/).filter(Boolean);
  const out = [];
  for (const a of actions) {
    const label = a.label.toLowerCase();
    const hay = `${label} ${a.name} ${(a.help || '').toLowerCase()} ${(a.menu || '').toLowerCase()}`;
    let score = 0;
    if (!words.length) score = 1;
    else if (words.every((w) => label.startsWith(w) || label.split(/\W+/).some((p) => p.startsWith(w)))) score = 100 - label.length / 10;
    else if (words.every((w) => hay.includes(w))) score = 50 - label.length / 10;
    else if (words.length === 1 && subsequence(words[0], label)) score = 10 - label.length / 10;
    if (score > 0) out.push({ action: a, score, ...availability(a, flags) });
  }
  out.sort((x, y) => y.score - x.score);
  return out;
}

function subsequence(w, s) {
  let i = 0;
  for (const c of s) if (c === w[i]) i += 1;
  return i === w.length;
}

/**
 * What to confirm before an action runs (design principle 2): only what cannot be undone, is wide, or
 * changes privilege.  `kind` is 'irreversible', 'wide' or 'privilege'; anything else (an ordinary save)
 * is not confirmed.  A destructive one asks for the name to be typed.
 */
export function needsConfirmation(kind) {
  return kind === 'irreversible' || kind === 'wide' || kind === 'privilege';
}

/** True when the typed text equals the name (exactly: no folding, no trimming of inner text). */
export function typedMatches(typed, name) {
  return typeof typed === 'string' && typed.trim() === name;
}
