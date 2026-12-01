// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The action-table framework: a table makes keys, menus, the context menu, help and the finder; a key
// the browser owns is refused; no page's table binds one.

import { assert, assertEquals, assertThrows } from './assert.js';
import {
  RESERVED_KEYS, availability, contextModel, defineTable, findActions, helpRows, keyIndex, keyOfEvent, keyText, keysOf, menuModel,
  needsConfirmation, normalizeKey, resolveKey, typedMatches, validateTable,
} from '../../assets/actions.js';
import { ALL_TABLES, FORM_EDIT, GLOBAL } from '../../assets/tables.js';

const ev = (key, mods = {}) => ({ key, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...mods });
const ok = (extra) => ({ name: 'a', label: 'A', help: 'does a', ...extra });

Deno.test('every page table is sound, binds no browser key, and has help for every action', () => {
  for (const [page, t] of Object.entries(ALL_TABLES)) {
    assertEquals(validateTable(page, t, page === 'global' ? [] : GLOBAL), [], page);
    for (const a of t) {
      for (const k of keysOf(a)) assert(!RESERVED_KEYS.includes(k), `${page}.${a.name} binds ${k}`);
      assert(a.help && a.help.length > 10, `${page}.${a.name} has little help`);
    }
  }
});

Deno.test('the reserved list names the keys the design forbids', () => {
  for (const k of ['ctrl+w', 'ctrl+n', 'ctrl+t', 'f5', 'f12', 'ctrl+shift+t', 'ctrl+l']) assert(RESERVED_KEYS.includes(k), k);
  assert(!RESERVED_KEYS.includes('ctrl+s') && !RESERVED_KEYS.includes('ctrl+shift+p'), 'the studio takes these two on purpose');
});

Deno.test('a table that binds a browser-reserved key is refused', () => {
  for (const k of ['ctrl+w', 'ctrl+n', 'ctrl+t', 'F5', 'F12', 'Ctrl+Shift+T', 'alt+left']) {
    const bad = validateTable('p', [ok({ key: k })]);
    assert(bad.some((m) => m.includes('browser owns')), `${k}: ${bad}`);
    assertThrows(() => defineTable('p', [ok({ key: k })]));
  }
  assertEquals(validateTable('p', [ok({ key: 'ctrl+s' })]), []);
});

Deno.test('names and keys must be unique and every action needs a label, help and a why when it can be unavailable', () => {
  assert(validateTable('p', [ok({ key: 'alt+x' }), ok({ name: 'b', key: 'alt+x' })]).some((m) => m.includes('also a')));
  assert(validateTable('p', [ok(), ok()]).some((m) => m.includes('used twice')));
  assert(validateTable('p', [{ name: 'a', label: 'A' }]).some((m) => m.includes('no help')));
  assert(validateTable('p', [{ name: 'a', help: 'h' }]).some((m) => m.includes('no label')));
  assert(validateTable('p', [ok({ when: 'canX' })]).some((m) => m.includes('no why')));
  assert(validateTable('p', [ok({ menu: 'Nope' })]).some((m) => m.includes('no menu')));
  assert(validateTable('p', [ok({ key: 'ctrl+shift+p' })], GLOBAL).some((m) => m.includes('also finder')));
  assert(validateTable('p', [ok({ name: 'Bad Name' })]).length > 0);
});

Deno.test('keys are normalised and read from events', () => {
  assertEquals(normalizeKey('Shift+Ctrl+P'), 'ctrl+shift+p');
  assertEquals(normalizeKey('Esc'), 'escape');
  assertEquals(normalizeKey('cmd+s'), 'ctrl+s');
  assertEquals(keyText('ctrl+shift+p'), 'Ctrl+Shift+P');
  assertEquals(keyOfEvent(ev('s', { ctrlKey: true })), 'ctrl+s');
  assertEquals(keyOfEvent(ev('s', { metaKey: true })), 'ctrl+s');
  assertEquals(keyOfEvent(ev('P', { ctrlKey: true, shiftKey: true })), 'ctrl+shift+p');
  assertEquals(keyOfEvent(ev('?', { shiftKey: true })), '?');
  assertEquals(keyOfEvent(ev('/')), '/');
  assertEquals(keyOfEvent(ev('F1')), 'f1');
  assertEquals(keyOfEvent(ev('Escape')), 'escape');
  assertThrows(() => normalizeKey('hyper+x'));
});

Deno.test('the finder is on Ctrl-Shift-P and /, help on F1 and ?, save on Ctrl-S, cancel on Escape', () => {
  const idx = keyIndex([...GLOBAL, ...FORM_EDIT]);
  assertEquals(idx.get('ctrl+shift+p').name, 'finder');
  assertEquals(idx.get('/').name, 'finder');
  assertEquals(idx.get('f1').name, 'help');
  assertEquals(idx.get('?').name, 'help');
  assertEquals(idx.get('ctrl+s').name, 'save');
  assertEquals(idx.get('escape').name, 'cancel');
});

Deno.test('typing in a field is typing: only Ctrl, Alt, function keys and Escape reach the table there', () => {
  const idx = keyIndex([...GLOBAL, ...FORM_EDIT]);
  assertEquals(resolveKey(idx, ev('/'), true), null);
  assertEquals(resolveKey(idx, ev('?', { shiftKey: true }), true), null);
  assertEquals(resolveKey(idx, ev('/'), false).name, 'finder');
  assertEquals(resolveKey(idx, ev('s', { ctrlKey: true }), true).name, 'save');
  assertEquals(resolveKey(idx, ev('F1'), true).name, 'help');
  assertEquals(resolveKey(idx, ev('Escape'), true).name, 'cancel');
  assertEquals(resolveKey(idx, ev('q'), false), null);
});

Deno.test('the menu bar comes from the table: menus in order, keys shown, a disabled action says why', () => {
  const t = [...GLOBAL, ...FORM_EDIT];
  const m = menuModel(t, { canSave: false, canDelete: true });
  assertEquals(m.map((x) => x.menu), ['File', 'Edit', 'View', 'Go', 'Help']);
  const file = m.find((x) => x.menu === 'File');
  const save = file.items.find((i) => i.name === 'save');
  assertEquals([save.enabled, save.key], [false, 'Ctrl+S']);
  assert(save.why.includes('may not change'));
  assert(file.items.find((i) => i.name === 'delete').enabled);
  assertEquals(m.find((x) => x.menu === 'Help').items.map((i) => i.name), ['help']);
  assertEquals(availability(t.find((a) => a.name === 'cancel'), {}).enabled, true);
});

Deno.test('the context menu holds only the actions marked for it', () => {
  const c = contextModel([...GLOBAL, ...FORM_EDIT], { canDelete: false });
  assertEquals(c.map((x) => x.name), ['delete']);
  assertEquals(c[0].enabled, false);
});

Deno.test('help lists every action with its keys and menu', () => {
  const t = [...GLOBAL, ...FORM_EDIT];
  const rows = helpRows(t, { canSave: true });
  assertEquals(rows.length, t.length);
  assertEquals(rows.find((r) => r.name === 'finder').keys, ['Ctrl+Shift+P', '/']);
  assertEquals(rows.find((r) => r.name === 'save').menu, 'File');
});

Deno.test('the finder matches words in any order, then loose letters, and lists unavailable actions with their reason', () => {
  const t = [...GLOBAL, ...FORM_EDIT];
  assertEquals(findActions(t, { canSave: true }, 'save')[0].action.name, 'save');
  assertEquals(findActions(t, {}, 'keys help')[0].action.name, 'help');
  assertEquals(findActions(t, {}, 'dlt')[0].action.name, 'delete');
  const del = findActions(t, { canDelete: false }, 'delete')[0];
  assertEquals([del.enabled, del.why.includes('does not let you delete')], [false, true]);
  assertEquals(findActions(t, {}, '').length, t.length);
  assertEquals(findActions(t, {}, 'zzzzqq').length, 0);
});

Deno.test('only what cannot be undone, is wide or changes privilege is confirmed; a destructive one asks for the name', () => {
  for (const k of ['irreversible', 'wide', 'privilege']) assert(needsConfirmation(k));
  for (const k of ['save', 'ordinary', undefined]) assert(!needsConfirmation(k));
  assert(typedMatches(' main ', 'main'));
  assert(!typedMatches('Main', 'main'));
  assert(!typedMatches('', 'main'));
});
