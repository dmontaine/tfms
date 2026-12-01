// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// Runs api/tests/rules_corpus.json through console/src/rules.js, with Deno:
//   deno run --no-remote --no-prompt --allow-read=CORPUS rules_runner.js CORPUS
// and prints one JSON line: the failures (each with its case's name), the counts, and the operator table.

// The browser has no parser: each case carries `tree`, what the server freezes from the condition (made by the Rust test).
import { evaluate, fieldState } from "../../console/src/rules.js";

const corpus = JSON.parse(Deno.readTextFileSync(Deno.args[0]));
const failures = [];
const counts = { eval: 0, state: 0, syntax_errors: 0 };

function envOf(c) {
  return {
    value: (f) => (c.values && c.values[f] !== undefined ? c.values[f] : ""),
    type: (f) => (c.types && c.types[f] !== undefined ? c.types[f] : "text"),
    // a list field: `lists` gives its values; `multi` names the list fields
    values: (f) => (c.lists && c.lists[f] !== undefined ? c.lists[f] : c.values && c.values[f] ? [c.values[f]] : []),
    multi: (f) => Array.isArray(c.multi) && c.multi.includes(f),
  };
}

for (const c of corpus.eval) {
  counts.eval += 1;
  try {
    const got = evaluate(c.tree, envOf(c));
    if (got !== c.expect) failures.push({ name: c.name, why: `expected ${c.expect}, got ${got}` });
  } catch (e) {
    failures.push({ name: c.name, why: `threw ${e.code ?? ""} ${e.message}` });
  }
}

for (const c of corpus.state) {
  counts.state += 1;
  try {
    const got = fieldState(c.rules.map((r) => ({ ...r, when: r.tree })), envOf(c), c.field, c.base);
    for (const k of ["shown", "required", "readonly"]) {
      if (got[k] !== c.expect[k]) failures.push({ name: c.name, why: `${k}: expected ${c.expect[k]}, got ${got[k]}` });
    }
  } catch (e) {
    failures.push({ name: c.name, why: `threw ${e.code ?? ""} ${e.message}` });
  }
}

// the syntax errors are the server's (the query language refuses them); the browser never reads a text
counts.syntax_errors = corpus.syntax_errors.length;

console.log(JSON.stringify({ failures, counts }));
