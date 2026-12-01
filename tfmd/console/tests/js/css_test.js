// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// Direction-ready CSS: no physical left / right property remains in the stylesheet or in a style the
// pages set from JavaScript (logical ones - inset-inline-start, margin-inline-end, text-align: start -
// follow the language's direction), and the page's `lang` and `dir` come from the catalog.

import { assert, assertEquals } from './assert.js';
import { assetNames, assetText } from './scan.js';
import { applyDocument, currentMeta, setCatalogs } from '../../assets/i18n.js';

/** The physical properties of a stylesheet's text: [line, text]. */
export function physical(css) {
  const bad = [];
  const text = css.replace(/\/\*[\s\S]*?\*\//g, (m) => m.replace(/[^\n]/g, ' '));
  const props = /(?:^|[;{\s])((?:margin|padding|scroll-margin|scroll-padding)-(?:left|right)|border-(?:left|right)(?:-[a-z]+)?|border-(?:top|bottom)-(?:left|right)-radius|(?:left|right)|float|clear|text-align|text-align-last|resize|caption-side)\s*:\s*([^;}]*)/g;
  text.split('\n').forEach((line, i) => {
    for (const m of line.matchAll(props)) {
      const [, prop, value] = m;
      if (['text-align', 'text-align-last', 'float', 'clear'].includes(prop) && !/\b(left|right)\b/.test(value)) continue;
      if (prop === 'resize') continue;
      bad.push(`${i + 1}: ${prop}: ${value.trim()}`);
    }
  });
  return bad;
}

Deno.test('the stylesheet has no physical left or right property', () => {
  assertEquals(physical(assetText('console.css')), []);
});

Deno.test('the check itself works: it finds the physical forms and lets the logical ones pass', () => {
  assertEquals(physical('a { margin-left: 1px; }\nb { text-align: left; }\nc { left: 0; right: 0 }\nd { border-left: 1px solid; padding-right: 2px }').length, 6);
  assertEquals(physical('a { margin-inline-start: 1px; text-align: start; inset-inline: 0; border-inline-end: 1px; float: inline-start; }'), []);
  assertEquals(physical('/* margin-left: 1px; */ a { color: red }'), []);
  assertEquals(physical('a{border-top-left-radius:4px}').length, 1);
});

Deno.test('no page sets a physical style from JavaScript', () => {
  const found = [];
  for (const f of assetNames().filter((n) => n.endsWith('.js'))) {
    assetText(f).split('\n').forEach((line, i) => {
      if (/\.style\.(left|right|marginLeft|marginRight|paddingLeft|paddingRight|textAlign|float)\b|setProperty\(\s*['"](left|right|margin-left|margin-right|padding-left|padding-right)['"]/.test(line)) found.push(`${f}:${i + 1} ${line.trim()}`);
    });
  }
  assertEquals(found, []);
});

Deno.test('lang and dir of the page come from the catalog\'s own metadata', () => {
  const el = { attrs: {}, setAttribute(k, v) { this.attrs[k] = v; } };
  const doc = { documentElement: el };
  const en = { meta: { lang: 'en', dir: 'ltr', plurals: {} }, messages: {} };
  setCatalogs({ meta: { lang: 'ar', dir: 'rtl', plurals: { one: 'n = 1' } }, messages: {} }, en);
  try {
    applyDocument(doc);
    assertEquals(el.attrs, { lang: 'ar', dir: 'rtl' });
    assertEquals(currentMeta().dir, 'rtl');
    setCatalogs({ meta: { lang: 'fr', dir: 'sideways', plurals: {} }, messages: {} }, en);
    applyDocument(doc);
    assertEquals(el.attrs, { lang: 'fr', dir: 'ltr' }, 'only ltr and rtl are directions');
  } finally {
    setCatalogs(en, en);
  }
  assert(true);
});
