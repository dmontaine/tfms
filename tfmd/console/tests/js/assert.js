// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The few assertions the tests need, so that Deno never has to fetch a library (it runs with --no-remote).
// Every test file imports this one, so it also puts the English catalog in force (the pages' words are
// catalog messages): the tests see exactly the words a person sees.

import { setCatalogs } from '../../assets/i18n.js';

export const EN = JSON.parse(Deno.readTextFileSync(new URL('../../i18n/en.json', import.meta.url)));
setCatalogs(EN, EN);

export function assert(cond, msg) {
  if (!cond) throw new Error(msg || 'assertion failed');
}

export function assertEquals(a, b, msg) {
  const x = JSON.stringify(a);
  const y = JSON.stringify(b);
  if (x !== y) throw new Error(`${msg ? msg + ': ' : ''}expected ${y}, got ${x}`);
}

export function assertThrows(fn) {
  try { fn(); } catch (e) { return e; }
  throw new Error('expected an error');
}
