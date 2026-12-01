// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// Message catalogs (E11a, `cleanroom/shared/i18n-design.md` 1): every text the studio shows is a key in
// `console/i18n/<lang>.json`, worded with ICU-style placeholders and plural forms.  A language is ADDED BY
// DATA ONLY: a catalog file carries its own plural rules (CLDR rule syntax) and its text direction.
//
// A catalog:   { "meta": { "lang": "en", "name": "English", "dir": "ltr", "plurals": { "one": "i = 1 and v = 0" } },
//                "messages": { "people.lock.confirm.title": "Lock {name}?", ... } }
//
// A message:   text with   {name}   the value as text
//                          {n, number}   the value in the person's number format
//                          {n, plural, =0 {none} one {# item} other {# items}}   by the language's plural rules (# is n)
//                          {kind, select, a {...} b {...} other {...}}
//              `\{` `\}` `\\` are the literal characters.  No apostrophe is special.
//
// A missing key falls back to English and is reported to the console log on a development host (a test
// fails on it); a key name is never shown as text.  No DOM here beyond `applyDocument`, so Deno can test it.

const state = {
  lang: 'en',
  meta: { lang: 'en', name: 'English', dir: 'ltr', plurals: { one: 'i = 1 and v = 0' } },
  messages: {},
  english: {},
  rules: null,
  locale: null,
  reported: new Set(),
  missing: [],
};

// ---- plural rules (CLDR syntax) ------------------------------------------------------------------------

/** The CLDR operands of a number: n (absolute value), i (integer digits), v and w (fraction digits with and without trailing zeros), f and t (the same as numbers). */
export function operands(x) {
  const text = typeof x === 'string' ? x.trim() : String(Math.abs(Number(x)));
  const plain = text.replace(/^-/, '');
  const [ip, fp = ''] = plain.split('.');
  const fz = fp.replace(/0+$/, '');
  return { n: Math.abs(Number(plain)), i: Number(ip), v: fp.length, w: fz.length, f: fp === '' ? 0 : Number(fp), t: fz === '' ? 0 : Number(fz) };
}

/** Compiles one CLDR rule ("i = 1 and v = 0", "n % 10 = 2..4 and n % 100 != 12..14") to a function of the operands. */
export function compileRule(src) {
  const text = String(src).split('@')[0].trim();
  if (text === '') return () => false;
  const or = text.split(/\s+or\s+/).map((part) => part.split(/\s+and\s+/).map(compileRelation));
  return (o) => or.some((ands) => ands.every((rel) => rel(o)));
}

function compileRelation(rel) {
  const m = /^([nivwft])\s*(?:%\s*(\d+))?\s*(!=|=)\s*(.+)$/.exec(rel.trim());
  if (!m) throw new Error(`a plural rule cannot be read: ${rel}`);
  const [, operand, mod, op, rangeText] = m;
  const ranges = rangeText.split(',').map((r) => {
    const [a, b] = r.trim().split('..').map(Number);
    return b === undefined ? [a, a] : [a, b];
  });
  return (o) => {
    let v = o[operand];
    if (mod) v %= Number(mod);
    // A range holds integers only (CLDR): 1.5 is not in 1..2.
    const hit = ranges.some(([a, b]) => v >= a && v <= b && (Number.isInteger(v) || (a === b && v === a)));
    return op === '=' ? hit : !hit;
  };
}

/** Compiles a catalog's plural table ({ one: "...", few: "..." }) to a function from a number to its category; `other` is the rest. */
export function compilePlurals(table) {
  const order = ['zero', 'one', 'two', 'few', 'many'];
  const rules = order.filter((c) => table && table[c] !== undefined).map((c) => [c, compileRule(table[c])]);
  return (x) => {
    const o = operands(x);
    for (const [c, f] of rules) if (f(o)) return c;
    return 'other';
  };
}

/** The plural category of a number in the current language ('one', 'other', ...). */
export function pluralCategory(x) {
  if (!state.rules) state.rules = compilePlurals(state.meta.plurals);
  return state.rules(x);
}

// ---- messages ---------------------------------------------------------------------------------------------------

/** Parses a message into nodes: strings, {arg}, {number}, {plural}, {select}.  Throws on a malformed message (the catalog test shows which). */
export function parseMessage(src) {
  let pos = 0;
  const fail = (why) => { throw new Error(`${why} at ${pos} in: ${src}`); };

  function nodes(untilBrace) {
    const out = [];
    let text = '';
    const flush = () => { if (text) { out.push(text); text = ''; } };
    while (pos < src.length) {
      const c = src[pos];
      if (c === '\\' && pos + 1 < src.length) { text += src[pos + 1]; pos += 2; continue; }
      if (c === '}') {
        if (!untilBrace) fail('an unmatched }');
        flush();
        return out;
      }
      if (c === '{') { flush(); pos += 1; out.push(argument()); continue; }
      text += c;
      pos += 1;
    }
    if (untilBrace) fail('a missing }');
    flush();
    return out;
  }

  function word() {
    const m = /^[A-Za-z0-9_.=]+/.exec(src.slice(pos));
    if (!m) fail('a name was expected');
    pos += m[0].length;
    return m[0];
  }
  const space = () => { while (pos < src.length && /\s/.test(src[pos])) pos += 1; };

  function argument() {
    space();
    const name = word();
    space();
    if (src[pos] === '}') { pos += 1; return { arg: name }; }
    if (src[pos] !== ',') fail('a , or } was expected');
    pos += 1;
    space();
    const kind = word();
    space();
    if (kind === 'number') {
      if (src[pos] !== '}') fail('a } was expected');
      pos += 1;
      return { arg: name, number: true };
    }
    if (kind !== 'plural' && kind !== 'select') fail(`the kind ${kind} is not known`);
    if (src[pos] !== ',') fail('a , was expected');
    pos += 1;
    const branches = {};
    for (;;) {
      space();
      if (src[pos] === '}') { pos += 1; break; }
      const sel = word();
      space();
      if (src[pos] !== '{') fail('a { was expected');
      pos += 1;
      branches[sel] = nodes(true);
      pos += 1; // the closing brace
    }
    if (!branches.other) fail('a branch "other" is required');
    return { arg: name, [kind]: branches };
  }

  return nodes(false);
}

const cache = new Map();

function parsed(src) {
  let p = cache.get(src);
  if (!p) { p = parseMessage(src); cache.set(src, p); }
  return p;
}

function render(nodes, params, hash) {
  let out = '';
  for (const n of nodes) {
    // `#` inside a plural branch is the number, in the literal text only (never inside a value).
    if (typeof n === 'string') { out += hash === undefined ? n : n.replaceAll('#', hash); continue; }
    const v = params ? params[n.arg] : undefined;
    if (n.plural) {
      const exact = n.plural[`=${v}`];
      const branch = exact || n.plural[pluralCategory(v)] || n.plural.other;
      out += render(branch, params, fmtNumber(Number(v)));
    } else if (n.select) {
      out += render(n.select[String(v)] || n.select.other, params, hash);
    } else if (n.number) {
      out += fmtNumber(Number(v));
    } else {
      out += v === undefined || v === null ? '' : String(v);
    }
  }
  return out;
}

/** Formats a message text with the parameters (no catalog involved). */
export function format(src, params) {
  return render(parsed(src), params, undefined);
}

function report(key) {
  state.missing.push(key);
  if (state.reported.has(key)) return;
  state.reported.add(key);
  let dev = false;
  try { dev = /^(localhost|127\.0\.0\.1|\[::1\])$/.test(location.hostname); } catch (e) { dev = false; }
  if (dev) console.warn(`i18n: the key ${key} is missing from the ${state.lang} catalog`);
}

/** True when the key is in the current catalog or the English one. */
export function has(key) {
  return key in state.messages || key in state.english;
}

/** The text for a key, with the parameters; English when the current language lacks it; '' (and a report) when nobody has it. */
export function t(key, params) {
  let src = state.messages[key];
  if (src === undefined) {
    src = state.english[key];
    report(key);
  }
  if (src === undefined) return '';
  return format(src, params);
}

/** The keys that were asked for and found in no catalog or only in English (for the tests). */
export function missingKeys() {
  return [...new Set(state.missing)];
}

/** Forgets what was reported missing. */
export function clearMissing() {
  state.missing = [];
  state.reported = new Set();
}

// ---- catalogs ------------------------------------------------------------------------------------------------------------

/** Makes `primary` (a parsed catalog file) the language in force, with `english` as the fallback.  A catalog is checked for the members it must have. */
export function setCatalogs(primary, english) {
  const en = english || primary;
  state.english = (en && en.messages) || {};
  state.meta = { lang: 'en', name: 'English', dir: 'ltr', plurals: { one: 'i = 1 and v = 0' }, ...((primary && primary.meta) || {}) };
  state.lang = state.meta.lang;
  state.messages = (primary && primary.messages) || {};
  state.rules = null;
  cache.clear();
}

/** The language in force: { lang, name, dir, plurals }. */
export function currentMeta() {
  return { ...state.meta };
}

/**
 * Picks the language to show: the person's preference when a catalog of that language exists, else the
 * first of the browser's languages that has one (exact, then the base language: `fr-CA` -> `fr`), else English.
 * `available` is the list of language codes the server offers.
 */
export function chooseLanguage(preferred, browserLanguages, available) {
  const have = new Set(available && available.length ? available : ['en']);
  const base = (l) => String(l || '').toLowerCase().split('-')[0];
  const find = (l) => {
    if (!l) return null;
    const lower = String(l).toLowerCase();
    for (const a of have) if (a.toLowerCase() === lower) return a;
    for (const a of have) if (a.toLowerCase() === base(l)) return a;
    return null;
  };
  const p = find(preferred);
  if (p) return p;
  for (const l of browserLanguages || []) {
    const f = find(l);
    if (f) return f;
  }
  return 'en';
}

/** A language code the server will serve a file for: letters, digits and hyphens, so a code cannot name another path. */
export function validLang(l) {
  return typeof l === 'string' && /^[a-z]{2,3}(-[A-Za-z0-9]{2,8})*$/.test(l);
}

/**
 * Loads the catalogs for `lang` (and English) from the server and puts them in force.  `get` is an async
 * function from a path to the parsed JSON (null when there is none); the page passes its own.
 */
export async function loadCatalogs(lang, get) {
  const english = await get('/console/i18n/en.json');
  let primary = english;
  if (lang && lang !== 'en' && validLang(lang)) primary = (await get(`/console/i18n/${lang}.json`)) || english;
  setCatalogs(primary, english);
  return currentMeta();
}

/** Sets `lang` and `dir` of the page from the catalog's metadata. */
export function applyDocument(doc) {
  const el = doc.documentElement;
  el.setAttribute('lang', state.meta.lang);
  el.setAttribute('dir', state.meta.dir === 'rtl' ? 'rtl' : 'ltr');
}

// ---- locale formats (Intl) ---------------------------------------------------------------------------------------------

/** Sets the person's locale preference ('' or null: not chosen). */
export function setLocale(loc) {
  state.locale = loc || null;
}

/** The locale the person chose, or null when they did not (dates then keep the unambiguous ISO-like form). */
export function chosenLocale() {
  return state.locale;
}

/** The locale for numbers and names: the chosen one, else the catalog's language. */
export function effectiveLocale() {
  const l = state.locale || state.meta.lang || 'en';
  try { return Intl.NumberFormat.supportedLocalesOf([l]).length ? l : 'en'; } catch (e) { return 'en'; }
}

/** A number in the person's locale. */
export function fmtNumber(n, opts) {
  if (typeof n !== 'number' || Number.isNaN(n)) return String(n);
  try { return new Intl.NumberFormat(effectiveLocale(), opts).format(n); } catch (e) { return String(n); }
}

/** A list in the person's locale ("a, b and c"). */
export function fmtList(items) {
  try { return new Intl.ListFormat(effectiveLocale(), { style: 'long', type: 'conjunction' }).format(items.map(String)); } catch (e) { return items.join(', '); }
}
