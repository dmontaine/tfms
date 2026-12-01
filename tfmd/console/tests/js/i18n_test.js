// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The message mechanism (i18n.js): placeholders, plural forms by CLDR rules held as DATA (a language is
// added by a catalog file alone), the fallback to English that is reported, language choice, locale formats.

import { assert, assertEquals, assertThrows, EN } from './assert.js';
import {
  chooseLanguage, clearMissing, compilePlurals, compileRule, currentMeta, fmtNumber, format, has, missingKeys, operands, parseMessage,
  pluralCategory, setCatalogs, setLocale, t, validLang,
} from '../../assets/i18n.js';

const english = { meta: { lang: 'en', plurals: { one: 'i = 1 and v = 0' } }, messages: { 'a.hello': 'Hello {name}', 'a.only_en': 'only English' } };

Deno.test('placeholders, numbers, selects and escapes', () => {
  assertEquals(format('Hello {name}', { name: 'Ann' }), 'Hello Ann');
  assertEquals(format('{a} and {b}', { a: 1, b: 'x' }), '1 and x');
  assertEquals(format('none: {missing}.', {}), 'none: .');
  assertEquals(format('{kind, select, a {Apple} b {Banana} other {Other {kind}}}', { kind: 'b' }), 'Banana');
  assertEquals(format('{kind, select, a {Apple} other {Other {kind}}}', { kind: 'z' }), 'Other z');
  assertEquals(format('{ok, select, true {yes} other {no}}', { ok: false }), 'no');
  assertEquals(format('braces \\{ and \\}', {}), 'braces { and }');
  assertEquals(format('a name with # is not a plural: {n}', { n: '#1' }), 'a name with # is not a plural: #1');
  assertEquals(format('{n, number}', { n: 1234.5 }), fmtNumber(1234.5));
});

Deno.test('a malformed message is refused, so the catalog test can name it', () => {
  for (const bad of ['{', 'x}', '{a', '{a, plural, one {x}}', '{a, other}', '{a, bogus, x {y}}', '{a, select,}']) assertThrows(() => parseMessage(bad));
});

Deno.test('English plurals: one for 1, other for everything else (and for 1.0)', () => {
  const m = '{n, plural, =0 {nothing} one {# file} other {# files}}';
  assertEquals([0, 1, 2, 5].map((n) => format(m, { n })), ['nothing', '1 file', '2 files', '5 files']);
  assertEquals(pluralCategory('1.0'), 'other', 'v = 1: a visible fraction is not "one"');
  assertEquals(pluralCategory(1), 'one');
});

Deno.test('CLDR plural rules are data: Russian, Polish, Arabic, French and Japanese work from their rule text alone', () => {
  const ru = compilePlurals({ one: 'v = 0 and i % 10 = 1 and i % 100 != 11', few: 'v = 0 and i % 10 = 2..4 and i % 100 != 12..14', many: 'v = 0 and i % 10 = 0 or v = 0 and i % 10 = 5..9 or v = 0 and i % 100 = 11..14' });
  assertEquals([1, 2, 5, 11, 21, 22, 25, 101, 111, 112].map(ru), ['one', 'few', 'many', 'many', 'one', 'few', 'many', 'one', 'many', 'many']);
  assertEquals(ru('1.5'), 'other');
  const pl = compilePlurals({ one: 'i = 1 and v = 0', few: 'v = 0 and i % 10 = 2..4 and i % 100 != 12..14', many: 'v = 0 and i != 1 and i % 10 = 0..1 or v = 0 and i % 10 = 5..9 or v = 0 and i % 100 = 12..14' });
  assertEquals([1, 2, 5, 12, 22, 0].map(pl), ['one', 'few', 'many', 'many', 'few', 'many']);
  const ar = compilePlurals({ zero: 'n = 0', one: 'n = 1', two: 'n = 2', few: 'n % 100 = 3..10', many: 'n % 100 = 11..99' });
  assertEquals([0, 1, 2, 3, 10, 11, 99, 100, 101].map(ar), ['zero', 'one', 'two', 'few', 'few', 'many', 'many', 'other', 'other']);
  const fr = compilePlurals({ one: 'i = 0,1' });
  assertEquals([0, 1, 2].map(fr), ['one', 'one', 'other']);
  assertEquals(compilePlurals({})(7), 'other', 'a language with no plural forms: everything is other');
  assertEquals(compileRule('n = 1 @integer 1 @decimal 1.0')(operands(1)), true, 'the samples after @ are ignored');
  assertThrows(() => compileRule('n ~ 1'));
});

Deno.test('a plural message in a language with its own rules reads the rules from its catalog', () => {
  const ru = { meta: { lang: 'ru', dir: 'ltr', plurals: { one: 'v = 0 and i % 10 = 1 and i % 100 != 11', few: 'v = 0 and i % 10 = 2..4 and i % 100 != 12..14', many: 'v = 0 and i % 10 = 0 or v = 0 and i % 10 = 5..9 or v = 0 and i % 100 = 11..14' } },
    messages: { 'f.n': '{n, plural, one {# файл} few {# файла} many {# файлов} other {# файла}}' } };
  setCatalogs(ru, english);
  try {
    assertEquals([1, 2, 5, 21].map((n) => t('f.n', { n })), ['1 файл', '2 файла', '5 файлов', '21 файл']);
    assertEquals(currentMeta().lang, 'ru');
  } finally { setCatalogs(EN, EN); }
});

Deno.test('a missing key falls back to English and is reported; a key nobody has is empty text, never the key name', () => {
  const de = { meta: { lang: 'de', dir: 'ltr', plurals: { one: 'i = 1 and v = 0' } }, messages: { 'a.hello': 'Hallo {name}' } };
  setCatalogs(de, english);
  try {
    clearMissing();
    assertEquals(t('a.hello', { name: 'Ann' }), 'Hallo Ann');
    assertEquals(missingKeys(), []);
    assertEquals(t('a.only_en'), 'only English');
    assertEquals(t('a.nowhere'), '');
    assertEquals(missingKeys().sort(), ['a.nowhere', 'a.only_en']);
    assert(has('a.only_en') && !has('a.nowhere'));
  } finally { setCatalogs(EN, EN); clearMissing(); }
});

Deno.test('the language: the person\'s choice, else the first browser language that has a catalog (exact, then base), else English', () => {
  const have = ['en', 'fr', 'de-CH'];
  assertEquals(chooseLanguage('fr', ['de'], have), 'fr');
  assertEquals(chooseLanguage(null, ['it', 'fr-CA', 'en'], have), 'fr');
  assertEquals(chooseLanguage(null, ['de-CH'], have), 'de-CH');
  assertEquals(chooseLanguage('xx', ['it'], have), 'en');
  assertEquals(chooseLanguage('FR', [], have), 'fr');
  assertEquals(chooseLanguage(null, undefined, undefined), 'en');
  assert(validLang('en') && validLang('fr-CA') && validLang('zh-Hant') && !validLang('../x') && !validLang('EN') && !validLang('e') && !validLang(''));
});

Deno.test('numbers follow the person\'s locale', () => {
  setLocale('de-DE');
  try { assertEquals(fmtNumber(1234567.5), '1.234.567,5'); } finally { setLocale(null); }
  setLocale('en-US');
  try { assertEquals(fmtNumber(1234567.5), '1,234,567.5'); } finally { setLocale(null); }
});
