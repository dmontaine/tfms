// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// A small reader of the console's own JavaScript, for the tests that look at its source: it walks the
// text once, skipping comments and regular expressions, and gives back every string literal (and the
// static parts of every template literal) with its line.  Not a parser: it knows exactly as much as the
// console's plain style needs, and the tests that use it say so when it is confused.

const ASSETS = new URL('../../assets/', import.meta.url);

/** Every file name in the console's assets directory. */
export function assetNames() {
  return [...Deno.readDirSync(ASSETS)].map((e) => e.name).sort();
}

/** The text of one asset. */
export function assetText(name) {
  return Deno.readTextFileSync(new URL(name, ASSETS));
}

const REGEX_AFTER = new Set(['(', ',', '=', ':', '[', '!', '&', '|', '?', '{', '}', ';', '>', '+', '-', '*', '%', '<', '~', '^']);
const REGEX_WORDS = new Set(['return', 'typeof', 'case', 'in', 'of', 'delete', 'void', 'throw', 'else', 'do']);

/**
 * The literals of a JavaScript source: [{ line, text, template }].  `text` is the string's value (escapes
 * of \n \t \' \" \\ resolved); for a template literal it is the static parts joined with U+0000 where an
 * expression was; the literals inside an expression are listed too.
 */
export function literals(src, firstLine = 1) {
  const out = [];
  let i = 0;
  let line = firstLine;
  let prev = ''; // the last significant character, or word
  const n = src.length;
  while (i < n) {
    const c = src[i];
    if (c === '\n') { line += 1; i += 1; continue; }
    if (/\s/.test(c)) { i += 1; continue; }
    if (c === '/' && src[i + 1] === '/') { while (i < n && src[i] !== '\n') i += 1; continue; }
    if (c === '/' && src[i + 1] === '*') {
      i += 2;
      while (i < n && !(src[i] === '*' && src[i + 1] === '/')) { if (src[i] === '\n') line += 1; i += 1; }
      i += 2;
      continue;
    }
    if (c === '/' && (prev === '' || REGEX_AFTER.has(prev) || REGEX_WORDS.has(prev))) {
      i += 1;
      let inClass = false;
      while (i < n && (src[i] !== '/' || inClass)) {
        if (src[i] === '\\') i += 1;
        else if (src[i] === '[') inClass = true;
        else if (src[i] === ']') inClass = false;
        i += 1;
      }
      i += 1;
      while (i < n && /[a-z]/.test(src[i])) i += 1;
      prev = 'regex';
      continue;
    }
    if (c === '\'' || c === '"') {
      const start = line;
      let s = '';
      i += 1;
      while (i < n && src[i] !== c) {
        if (src[i] === '\\') {
          const e = src[i + 1];
          s += e === 'n' ? '\n' : e === 't' ? '\t' : e === 'u' ? '\\u' : e;
          i += 2;
        } else { s += src[i]; i += 1; }
      }
      i += 1;
      out.push({ line: start, text: s, template: false });
      prev = 'str';
      continue;
    }
    if (c === '`') {
      const start = line;
      let s = '';
      i += 1;
      while (i < n && src[i] !== '`') {
        if (src[i] === '\\') { s += src[i + 1]; i += 2; continue; }
        if (src[i] === '$' && src[i + 1] === '{') {
          let depth = 1;
          const from = i + 2;
          i += 2;
          while (i < n && depth > 0) {
            if (src[i] === '{') depth += 1;
            else if (src[i] === '}') depth -= 1;
            else if (src[i] === '\'' || src[i] === '"' || src[i] === '`') {
              const q = src[i];
              i += 1;
              while (i < n && src[i] !== q) { if (src[i] === '\\') i += 1; i += 1; }
            }
            i += 1;
          }
          out.push(...literals(src.slice(from, i - 1), line));
          s += '\u0000';
          continue;
        }
        if (src[i] === '\n') line += 1;
        s += src[i];
        i += 1;
      }
      i += 1;
      out.push({ line: start, text: s, template: true });
      prev = 'str';
      continue;
    }
    if (/[A-Za-z_$]/.test(c)) {
      let w = '';
      while (i < n && /[A-Za-z0-9_$]/.test(src[i])) { w += src[i]; i += 1; }
      prev = w;
      continue;
    }
    if (/[0-9]/.test(c)) {
      while (i < n && /[0-9a-fA-FxX._n]/.test(src[i])) i += 1;
      prev = '0';
      continue;
    }
    prev = c;
    i += 1;
  }
  return out;
}

/** The catalog keys a source mentions: [{ key, pattern, line }] where `pattern` is true when the key has a computed part. */
export function keyUses(src, namespaces) {
  const uses = [];
  for (const l of literals(src)) {
    const text = l.text;
    if (!/^[a-z][a-z0-9_]*(\.[A-Za-z0-9_\u0000]+)*\.?$/.test(text.replace(/\u0000/g, 'X')) || !text.includes('.')) continue;
    if (!namespaces.has(text.split('.')[0])) continue;
    uses.push({ key: text, pattern: text.includes('\u0000') || text.endsWith('.'), line: l.line });
  }
  return uses;
}

/** The names of the placeholders of a parsed message (plural and select branches included). */
export function placeholders(nodes, into = new Set()) {
  for (const n of nodes) {
    if (typeof n === 'string') continue;
    into.add(n.arg);
    for (const kind of ['plural', 'select']) if (n[kind]) for (const branch of Object.values(n[kind])) placeholders(branch, into);
  }
  return into;
}
