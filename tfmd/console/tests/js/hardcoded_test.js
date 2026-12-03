// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// No page shows a word of its own: this reads every JavaScript and HTML file of the console and fails on a
// string literal that is a person's text and not a catalog message.  A literal is a person's text when it
// holds two or more words, or is one capitalised word, or is exactly the text of a catalog message; what is
// not text for a person (a selector, a class, an id, a route, a header, a key name, a format) is listed
// below WITH THE REASON.  A new text goes in the catalog, never in this list.  (The browser test loads a
// test language and proves the same thing on the real pages.)

import { assert, assertEquals, EN } from './assert.js';
import { assetNames, assetText, literals } from './scan.js';

/** Literals that are not a person's words: the exact text, and why. */
const NOT_TEXT = new Map([
  ['WebMV', 'the product name'],
  ['English', 'the name of a language in that language (a catalog\'s own meta.name), shown before any catalog is loaded'],
  ['card access-section', 'a class list (a class used by script and tests, not styled)'],
  ['small help-toggle', 'a class list (a class used by script and tests, not styled)'],
  ['tag warn client', 'a class list (a class used by script and tests, not styled)'],
  ['tag left', 'a class list (a class used by script and tests, not styled)'],
  ['small group-add', 'a class list (a class used by script and tests, not styled)'],
  ['card db-settings', 'a class list (a class used by script and tests, not styled)'],
  ['JSON', 'a format name'],
  ['ID', 'the record id keyword of the query language'],
  ['CSV', 'a format name'],
  ['File', 'menu id (the words are menu.File)'],
  ['Edit', 'menu id (the words are menu.Edit)'],
  ['View', 'menu id (the words are menu.View)'],
  ['Go', 'menu id (the words are menu.Go)'],
  ['Help', 'menu id (the words are menu.Help)'],
  ['Content-Type', 'an HTTP header'],
  ['Accept', 'an HTTP header'],
  ['If-Match', 'an HTTP header'],
  ['If-None-Match', 'an HTTP header'],
  ['X-CSRF-Token', 'an HTTP header'],
  ['Escape', 'a key name the keyboard sends'],
  ['Delete', 'a key name the keyboard sends'],
  ['Backspace', 'a key name the keyboard sends'],
  ['Enter', 'a key name the keyboard sends'],
  ['ArrowDown', 'a key name the keyboard sends'],
  ['ArrowUp', 'a key name the keyboard sends'],
  ['Home', 'a key name the keyboard sends'],
  ['End', 'a key name the keyboard sends'],
  ['GET', 'an HTTP method'],
  ['POST', 'an HTTP method'],
  ['PUT', 'an HTTP method'],
  ['PATCH', 'an HTTP method'],
  ['DELETE', 'an HTTP method'],
  ['input, select, textarea', 'a CSS selector'],
  ['input, select, textarea, button', 'a CSS selector'],
  ['.menu, .ctxmenu', 'a CSS selector'],
  ['#menubar .menu ul', 'a CSS selector'],
  ['#menubar .menu > button', 'a CSS selector'],
  ['main button, main a, #bar button, #bar a', 'a CSS selector'],
  ['yyyy-mm-ddThh:mm:ssZ', 'a time format token, the same in every language'],
  ['e.g. 3, 5', 'replaced by files.enc_example'],
  ['invoices: read\nnotes: read, write', 'an example of the typed grant syntax (file names and rights)'],
  ['fr-CA', 'an example language tag'],
  ['patients: 3, 4', 'an example of the typed grant syntax (file names and field numbers)'],
  ['2026-11-23T00:00:00Z', 'an ISO time example'],
  ['2026-11-24T00:00:00Z', 'an ISO time example'],
]);

/** Where a literal is a developer's diagnostic, not a person's text. */
const DIAGNOSTIC_LINE = /new Error\(|bad\.push\(|console\.|throw /;

/** The class and id names of the stylesheet: a literal made only of these is a class list, not words. */
const CSS_NAMES = new Set([...assetText('console.css').matchAll(/[.#]([A-Za-z][\w-]*)/g)].map((m) => m[1]));

const catalogValues = new Set(Object.values(EN.messages).filter((v) => /[A-Za-z]/.test(v) && !v.includes('{')));

/** Why a literal looks like a person's text, or null when it does not. */
export function looksLikeText(raw) {
  const s = raw.replace(/\u0000/g, ' ').trim();
  if (!/[A-Za-z]/.test(s) || NOT_TEXT.has(raw) || NOT_TEXT.has(s)) return null;
  if (s.split(/\s+/).every((w) => CSS_NAMES.has(w))) return null; // class="card narrow"
  if (/^(GET|POST|PUT|PATCH|DELETE) /.test(s)) return null; // the exact request shown to an expert
  if (/^[A-Z][a-z]{2,}$/.test(s)) return 'a capitalised word';
  const words = s.split(/\s+/).filter((w) => /^[A-Za-z][A-Za-z'-]*[.,:;?!)]*$/.test(w) && /[A-Za-z]{2,}/.test(w));
  if (words.length >= 2 && !/^[#.\w[\]>~+*="'-]+(,\s*[#.\w[\]>~+*="'-]+)*$/.test(s)) return 'two or more words';
  if (catalogValues.has(s) && s.length > 1 && /^[A-Za-z+ ]+$/.test(s) && !/^[a-z]+$/.test(s)) return 'the text of a catalog message';
  return null;
}

export function hardcoded() {
  const found = [];
  for (const file of assetNames().filter((f) => f.endsWith('.js') && f !== 'i18n.js')) {
    const src = assetText(file);
    const lines = src.split('\n');
    for (const l of literals(src)) {
      if (DIAGNOSTIC_LINE.test(lines[l.line - 1] || '')) continue;
      const why = looksLikeText(l.text);
      if (why) found.push(`${file}:${l.line} ${JSON.stringify(l.text)} (${why})`);
    }
  }
  return found;
}

/** The visible text of an HTML file: text nodes and the attributes a person reads, with the exceptions that cannot be catalog text. */
export function htmlTexts(html) {
  const body = html.replace(/<!--[\s\S]*?-->/g, '').replace(/<script[\s\S]*?<\/script>/g, '');
  const out = [];
  for (const m of body.matchAll(/>([^<]+)</g)) { const s = m[1].trim(); if (s && /[A-Za-z]/.test(s)) out.push(s); }
  for (const m of body.matchAll(/\b(?:title|alt|aria-label|placeholder)="([^"]*)"/g)) if (m[1].trim()) out.push(m[1].trim());
  return out;
}

Deno.test('no page module holds a text of its own: every word a person reads is a catalog message', () => {
  assertEquals(hardcoded(), []);
});

Deno.test('the scan itself works: it finds a planted text and skips what is no text', () => {
  const src = 'const a = h("p", {}, "Sign out now");\nconst b = "primary";\n// "A comment with words"\nconst c = /a b/.test(x) ? \'ok\' : `${n} files left`;\nconst d = \'Cancel\';';
  const found = literals(src).map((l) => [l.line, looksLikeText(l.text)]).filter((x) => x[1]);
  assertEquals(found, [[1, 'two or more words'], [4, 'two or more words'], [5, 'a capitalised word']]);
  assert(looksLikeText('Save the lines'));
  assertEquals(looksLikeText('data-action'), null);
  assertEquals(looksLikeText('#/people'), null);
  assertEquals(looksLikeText('text/csv'), null);
  assertEquals(looksLikeText('input, select, textarea'), null);
  assert(looksLikeText('Their version'), 'a catalog message planted in code is found');
});

Deno.test('the HTML files hold no text for a person but the product name and the no-script notice', () => {
  const NOSCRIPT = new Set(['The console needs JavaScript.', 'The sheet needs JavaScript.']);
  const found = [];
  for (const f of assetNames().filter((n) => n.endsWith('.html'))) {
    for (const s of htmlTexts(assetText(f))) if (s !== 'WebMV' && !NOSCRIPT.has(s)) found.push(`${f}: ${s}`);
  }
  assertEquals(found, []);
});
