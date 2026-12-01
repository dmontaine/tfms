// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The page's half of the language mechanism (the pure half is i18n.js): which catalogs the server offers,
// which language and locale the person's preference and browser ask for, and loading them.  The language
// is the person's preference (stored with their account, set on "my access"); until they chose one it
// follows the browser's languages; English is the last resort.  `lang` and `dir` of the page come from
// the catalog's own metadata.

import { session } from './api.js';
import { applyDocument, chooseLanguage, currentMeta, loadCatalogs, setLocale } from './i18n.js';

let offered = [{ lang: 'en', name: 'English' }];
let applied = null;

async function getJson(path) {
  try {
    const r = await fetch(path, { credentials: 'same-origin', headers: { Accept: 'application/json' } });
    return r.ok ? await r.json() : null;
  } catch (e) {
    return null;
  }
}

/** The languages the server offers: [{ lang, name }], English first. */
export function offeredLanguages() {
  return offered;
}

/** The language the page is in: { lang, name, dir, plurals }. */
export function pageLanguage() {
  return currentMeta();
}

/**
 * Puts the person's language and locale in force (reloading the catalogs only when they changed since
 * the last call).  Returns true when something changed, so the caller draws the page again.
 */
export async function ensureLanguage(force) {
  const key = `${session.language || ''}|${session.locale || ''}`;
  if (!force && applied === key) return false;
  const index = await getJson('/console/i18n/index.json');
  if (index && Array.isArray(index.languages) && index.languages.length) offered = index.languages;
  const lang = chooseLanguage(session.language, navigator.languages ? [...navigator.languages] : [], offered.map((l) => l.lang));
  await loadCatalogs(lang, getJson);
  setLocale(session.locale);
  applyDocument(document);
  applied = key;
  return true;
}
