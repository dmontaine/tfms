// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The message catalogs (console/i18n/*.json): English is the template.  Every key the pages use exists in
// it; every message parses; no key is written twice; and every other catalog - the files in console/i18n,
// and a test language `xx` made here by wrapping every English value in [[...]] - has every key with the
// same placeholders.  (The browser test loads that `xx` and proves no page shows a word of its own.)

import { assert, assertEquals, EN } from './assert.js';
import { compilePlurals, format, parseMessage, setCatalogs, t } from '../../assets/i18n.js';
import { assetNames, assetText, keyUses, placeholders } from './scan.js';
import { ALL_TABLES } from '../../assets/tables.js';
import { actionKeys } from '../../assets/actions.js';
import { describeText } from '../../assets/approvalslib.js';

const I18N = new URL('../../i18n/', import.meta.url);
const CATEGORIES = ['zero', 'one', 'two', 'few', 'many', 'other'];

/** The problems of a catalog against the English one: [] when it is sound. */
export function checkCatalog(cat, en, name) {
  const bad = [];
  if (!cat.meta || typeof cat.meta.lang !== 'string') bad.push(`${name}: meta.lang is missing`);
  if (cat.meta && !['ltr', 'rtl'].includes(cat.meta.dir)) bad.push(`${name}: meta.dir must be ltr or rtl`);
  let allowed = ['other'];
  try { compilePlurals(cat.meta.plurals); allowed = [...Object.keys(cat.meta.plurals || {}), 'other']; } catch (e) { bad.push(`${name}: the plural rules cannot be read: ${e.message}`); }
  for (const [key, src] of Object.entries(en.messages)) {
    if (!(key in cat.messages)) { bad.push(`${name}: lacks ${key}`); continue; }
    let mine;
    try { mine = parseMessage(cat.messages[key]); } catch (e) { bad.push(`${name}: ${key} is malformed: ${e.message}`); continue; }
    const want = [...placeholders(parseMessage(src))].sort().join(',');
    const have = [...placeholders(mine)].sort().join(',');
    if (want !== have) bad.push(`${name}: ${key} has placeholders {${have}}, English has {${want}}`);
    const check = (nodes) => { for (const nd of nodes) if (typeof nd !== 'string') { if (nd.plural) for (const [b, sub] of Object.entries(nd.plural)) { if (!b.startsWith('=') && !allowed.includes(b)) bad.push(`${name}: ${key} has a plural form ${b} the language does not have`); check(sub); } if (nd.select) for (const sub of Object.values(nd.select)) check(sub); } };
    check(mine);
  }
  for (const key of Object.keys(cat.messages)) if (!(key in en.messages)) bad.push(`${name}: ${key} is not an English key`);
  return bad;
}

/** A test language: every value wrapped in [[ ]], placeholders and plural syntax untouched. */
export function wrapped(en) {
  return { meta: { ...en.meta, lang: 'xx', name: 'Test language', plurals: { ...en.meta.plurals } }, messages: Object.fromEntries(Object.entries(en.messages).map(([k, v]) => [k, `[[${v}]]`])) };
}

Deno.test('the English catalog: no key twice, no marker left, every message parses', () => {
  const raw = Deno.readTextFileSync(new URL('en.json', I18N));
  const seen = new Set();
  const twice = [];
  for (const m of raw.matchAll(/^"((?:[^"\\]|\\.)+)":/gm)) { if (seen.has(m[1])) twice.push(m[1]); seen.add(m[1]); }
  assertEquals(twice, [], 'keys written twice');
  assertEquals(Object.keys(EN.messages).filter((k) => k.startsWith('zz.')), [], 'working markers left in the catalog');
  assertEquals(EN.meta.lang, 'en');
  assertEquals(EN.meta.dir, 'ltr');
  const bad = [];
  for (const [k, v] of Object.entries(EN.messages)) {
    if (typeof v !== 'string') { bad.push(`${k} is not text`); continue; }
    try { parseMessage(v); } catch (e) { bad.push(`${k}: ${e.message}`); }
  }
  assertEquals(bad, []);
  compilePlurals(EN.meta.plurals);
});

Deno.test('every key the pages use exists in the English catalog', () => {
  const keys = Object.keys(EN.messages);
  const exists = (k) => keys.includes(k) || keys.some((x) => x.startsWith(`${k}.`));
  const namespaces = new Set(keys.map((k) => k.split('.')[0]));
  const actionNames = new Set(Object.values(ALL_TABLES).flatMap((tbl) => tbl.map((a) => a.name)));
  const missing = [];
  let used = 0;
  for (const file of assetNames().filter((f) => f.endsWith('.js') && f !== 'i18n.js')) {
    for (const u of keyUses(assetText(file), namespaces)) {
      if (actionNames.has(u.key)) continue; // a handler's name (audit.show), not a key
      if (u.key === 'ai.on' || u.key === 'ai.off') continue; // the names of a person's ai-flag changes (adminlib USER_PLANS), not keys; the helper's own messages are `ai.*` too
      used += 1;
      const pattern = u.key.replace(/\u0000/g, '\u0001');
      const ok = u.pattern
        ? keys.some((x) => new RegExp(`^${pattern.replace(/[.*+?^${}()|[\]\\]/g, '\\$&').replace(/\u0001/g, '[^.]+')}`).test(x))
        : exists(u.key);
      if (!ok) missing.push(`${file}:${u.line} ${u.key.replace(/\u0000/g, '${..}')}`);
    }
  }
  assert(used > 400, `the scan found only ${used} key uses: the reader is confused`);
  assertEquals(missing, [], 'keys used by the pages but absent from en.json');
});

Deno.test('every action of every page has its label, help and why in the catalog', () => {
  const missing = [];
  for (const [page, table] of Object.entries(ALL_TABLES)) {
    for (const a of table) {
      const ownTable = table === ALL_TABLES.global || !ALL_TABLES.global.includes(a);
      if (!ownTable) continue;
      for (const k of actionKeys(page, a)) if (!(k in EN.messages)) missing.push(k);
      if (!a.label || !a.help || (a.when && !a.why)) missing.push(`${page}.${a.name} reads as empty`);
    }
  }
  for (const m of ['File', 'Edit', 'View', 'Go', 'Help']) if (!(`menu.${m}` in EN.messages)) missing.push(`menu.${m}`);
  assertEquals(missing, []);
});

Deno.test('every other catalog in console/i18n has every key with the same placeholders', () => {
  let n = 0;
  for (const f of Deno.readDirSync(I18N)) {
    if (!f.name.endsWith('.json') || f.name === 'en.json') continue;
    const cat = JSON.parse(Deno.readTextFileSync(new URL(f.name, I18N)));
    assertEquals(cat.meta.lang + '.json', f.name);
    assertEquals(checkCatalog(cat, EN, f.name), []);
    n += 1;
  }
  assert(n >= 0);
});

Deno.test('a catalog is checked: a missing key, a changed placeholder, a forbidden plural form and a malformed message are all found', () => {
  const ok = wrapped(EN);
  assertEquals(checkCatalog(ok, EN, 'xx'), []);
  const firstPlaceholder = Object.entries(EN.messages).find(([, v]) => v.includes('{name}'))[0];
  const changed = { ...ok, messages: { ...ok.messages, [firstPlaceholder]: '[[no placeholder]]' } };
  const pluralKey = Object.entries(EN.messages).find(([, v]) => v.includes(', plural,'))[0];
  const forbidden = { ...ok, messages: { ...ok.messages, [pluralKey]: EN.messages[pluralKey].replace('one {', 'few {') } };
  const broken = { ...ok, messages: { ...ok.messages, [firstPlaceholder]: '{name' } };
  const extra = { ...ok, messages: { ...ok.messages, 'zz.extra': 'x' } };
  const text = (c) => checkCatalog(c, EN, 'xx').join('\n');
  assert(text(changed).includes(`${firstPlaceholder} has placeholders`));
  assert(text(forbidden).includes('a plural form few'));
  assert(text(broken).includes('is malformed'));
  assert(text(extra).includes('zz.extra is not an English key'));
  const missingKey = Object.keys(EN.messages)[0];
  const l2 = { ...ok, messages: { ...ok.messages } };
  delete l2.messages[missingKey];
  assert(text(l2).includes(`lacks ${missingKey}`));
});

Deno.test('the test language xx wraps every word: each message shows [[ ]] and keeps its placeholders', () => {
  const xx = wrapped(EN);
  setCatalogs(xx, EN);
  try {
    assertEquals(t('nav.databases'), '[[Databases]]');
    assertEquals(t('ppl.new.added', { name: 'ann' }), '[[ann was added.]]');
    assertEquals(t('apv.waiting_said', { n: 2 }), '[[2 approvals are waiting for you]]');
    assertEquals(t('apv.waiting_said', { n: 1 }), '[[An approval is waiting for you]]');
    for (const [k, v] of Object.entries(xx.messages)) assert(v.startsWith('[[') && v.endsWith(']]'), k);
    for (const [page, table] of Object.entries(ALL_TABLES)) for (const a of table) assert(a.label.startsWith('[['), `${page}.${a.name}`);
  } finally { setCatalogs(EN, EN); }
});

Deno.test('an approval described as data reads exactly as the server\'s own English text', () => {
  const put = {
    description: 'unused',
    description_code: 'approval.put_record',
    description_params: { db: 'main', file: 'ORDERS', id: 'O1', exists: true, changes: [{ field: 'STATUS', before: '"open"', after: '"closed"' }], more: 3, same: 5 },
  };
  assertEquals(describeText(put).split('\n'), [
    'Change record "O1" of file "ORDERS" in database "main".',
    'The record is read as it is now. If it changes before you approve, nothing is written.',
    'What changes, before -> after, as you may see it (encrypted values stay masked as ***):',
    '  STATUS: "open" -> "closed"',
    '  ... and 3 more changed fields',
    '5 other field(s) stay as they are. A record is replaced whole: fields past the last one sent are removed.',
  ]);
  const create = { ...put, description_params: { ...put.description_params, exists: false, more: 0, changes: [{ field: 'STATUS', before: null, after: '"new"' }] } };
  const lines = describeText(create).split('\n');
  assertEquals(lines[0], 'Create record "O1" of file "ORDERS" in database "main".');
  assertEquals(lines[3], '  STATUS: (nothing) -> "new"');
  assertEquals(lines.length, 5);
  const del = { description_code: 'approval.delete_record', description_params: { db: 'main', file: 'ORDERS', id: 'O1', fields: [], more: 0 } };
  assertEquals(describeText(del).split('\n')[3], '  (every field is empty)');
  const call = { description_code: 'approval.call_subroutine', description_params: { db: 'main', name: 'tally', args: [{ name: 'n', value: '3' }], returns: ['total'] } };
  const c = describeText(call).split('\n');
  assertEquals(c[0], 'call_subroutine: CALL the API subroutine "tally" in database "main".');
  assertEquals(c.slice(2, 5), ['Arguments:', '  n = 3', 'It returns: total.']);
  // an approval made before codes existed, or a code the catalog lacks, shows the English text as it was stored
  assertEquals(describeText({ description: 'old text' }), 'old text');
  assertEquals(describeText({ description: 'kept', description_code: 'approval.future', description_params: {} }), 'kept');
  assertEquals(format('{a}', { a: 1 }), '1');
});
