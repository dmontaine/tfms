<!--
tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
-->

# Translating the studio

Every text the studio shows is a *message* in a *catalog*: one JSON file per language. English ships inside the server
(`console/i18n/en.json`); another language is a file, added without rebuilding anything.

## Add a language

1. Copy `console/i18n/en.json` to `<tag>.json` (`fr.json`, `pt-BR.json`: a lower-case language, then optional parts).
2. In `meta`, set `lang` (the same tag as the file name), `name` (the language's own name, as its speakers write it: `Français`),
   `dir` (`ltr` or `rtl`) and `plurals` (below).
3. Translate every value in `messages`. Keep every key; change nothing before the colon.
4. Put the file in the directory the server is started with (`tfmd serve --i18n-dir DIR`, config key `i18n_dir`). The language
   then appears in *My access*, in *Language and formats*, and a person whose browser asks for it gets it by default.

A missing key is not an error for a person: the studio shows the English text. It is an error for the catalog test (below), which
wants every key.

## The message language

```
"people.lock.confirm.title": "Lock {name}?"
"apv.waiting_said": "{n, plural, one {An approval is waiting for you} other {# approvals are waiting for you}}"
"admin.plan.session.line1": "{user} ({kind, select, token {an API token} other {a browser}}) is signed out."
```

- `{name}` is a value put in as text. **Keep every placeholder, spelled exactly as in English** - the order in the sentence is yours.
- `{n, number}` writes a number in the person's number format.
- `{n, plural, one {# file} other {# files}}` chooses a form by the plural rules of *your* language; `#` is the number. `=0 {none}`
  matches exactly zero. Every plural needs an `other` form. Use exactly the forms your language has (below).
- `{kind, select, a {...} b {...} other {...}}` chooses by a word the server or the page supplies (`other` is required).
- A literal brace is `\{` and `\}`; a literal backslash is `\\`. There is no other escape, and an apostrophe is only an apostrophe.
- Some messages end or begin with a space (`"Admin mode is on. "`): the page puts the next piece right after it. Keep the space.
- Lower case, plain words, as in English; the studio's voice is short sentences that say what will happen and what it will not do.
- Do not translate `tfmd`, a file or field name, `ID`, `JSON`, `CSV`, or a key such as `Ctrl+S`.

## Plural rules are data

`meta.plurals` holds your language's CLDR plural rules, one condition per category (`zero`, `one`, `two`, `few`, `many`; `other` is
everything else and is never written). The syntax is CLDR's: operands `n i v w f t`, `%`, `=`, `!=`, ranges `2..4`, lists `0,1`,
`and`, `or`. Copy your language's rules from the CLDR *Language Plural Rules* chart (leave out the `@integer` samples). Examples:

```
English   "plurals": { "one": "i = 1 and v = 0" }
French    "plurals": { "one": "i = 0,1" }
Russian   "plurals": { "one": "v = 0 and i % 10 = 1 and i % 100 != 11",
                       "few": "v = 0 and i % 10 = 2..4 and i % 100 != 12..14",
                       "many": "v = 0 and i % 10 = 0 or v = 0 and i % 10 = 5..9 or v = 0 and i % 100 = 11..14" }
Japanese  "plurals": { }
```

A plural message may then use exactly the forms you declared (plus `other`); the test refuses a form the language does not have.

## Right to left

Set `"dir": "rtl"`. The studio's stylesheet uses logical properties only (`margin-inline-start`, `text-align: start`,
`inset-inline-start`), so the layout turns round by itself; the page's `lang` and `dir` are taken from your catalog. Numbers and
times stay as the browser's `Intl` writes them for the person's locale.

## Check a catalog

The Deno tests of the console (`cargo test -p console`) include the catalog test: **every key of English is present, no key is
extra, every message parses, every placeholder of the English message is in yours, and every plural form is one your language
declared.** Put your file in `console/i18n/` and run it; it names each fault.

Two more tests keep the studio honest about hard-coded text:

- a scan of every page module and HTML file fails on any user-visible string literal that is not taken from the catalog (CSS classes,
  routes, header names and key names are listed with their reasons);
- the browser test makes a language `xx` out of English by wrapping every value in `[[...]]`, loads it, visits every page and fails on
  any text a person reads that is not wrapped. Use the same trick to find an English word you can still see: in a translation of
  your own, a text that shows up in English is a missing key.

## What is not in the catalog

- **Data**: names, files, records, the titles and labels a developer wrote into an application. They are the database's words.
- **The server's refusals**: a problem document carries a stable `code`; the studio has words for the codes whose message never
  varies (`problem.<code>`), and shows the server's own English `detail` for the rest.
- **The sentence of the report builder** is still the server's English.
- **Audit entries written before this feature** are free English text and are shown as stored.

The server sends codes with values - `approval.put_record`, `audit.credential.changed`, `note.token_shown_once`; the list with every
parameter is `cleanroom/shared/i18n-codes.md` - and an English rendering beside them (`description`, `detail`, `note`) for logs and for
programs that are not the studio. A translation of `audit.credential.changed` is a message like any other:

```
"audit.credential.changed": "{kind, select, password {mot de passe changé} other {{kind} changé}}"
```
