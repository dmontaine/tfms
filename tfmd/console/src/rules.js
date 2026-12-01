// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// What the rules of a form decide in the browser (studio API section 2).  A rule's `when` is a query
// condition; the SERVER reads it (the query language's own parser) and freezes it into the form as a
// small tree, `rule.tree`, which this file evaluates.  This file has no parser: there is one condition
// language, and it is read in one place.  It evaluates exactly as studio/src/rules.rs does;
// api/tests/rules_corpus.json is run through both.  No eval, no Function: a plain interpreter,
// safe under the console's Content-Security-Policy.
//
//   tree := { t: "or" | "and", items: [tree] } | { t: "not", x: tree }
//         | { t: "cmp", op: "eq"|"ne"|"lt"|"gt"|"le"|"ge", l: operand, r: operand }
//         | { t: "in", l: operand, items: [operand] } | { t: "isempty", l: operand, negated: bool }
//         | { t: "qcmp", op, l: operand, lq: "any"|"every"|"no", r: operand, rq: "any"|"every"|"no" }  (ANY / EVERY / NO written)
//         | { t: "bare", o: operand }
//   operand := { k: "field", v: key } | { k: "str" | "num", v: text } | { k: "bool", v: bool }
//
// Values are the stored forms (text); numbers compare as exact decimals, other text by code
// point; an empty value equals only an empty value.

// The kind of comparison a field's type gives: text (also ref and the ISO forms), num, bool.
export function familyOf(typeName) {
  const n = String(typeName || "text").trim().toLowerCase().split("(")[0];
  if (n === "number" || n === "integer") return "num";
  if (n === "boolean") return "bool";
  return "text";
}

function validDecimal(s) {
  return /^-?[0-9]+(\.[0-9]+)?$/.test(s);
}

// Compares two valid decimals exactly (no floating point).
function decCmp(a, b) {
  const split = (s) => {
    let neg = false;
    let body = s;
    if (body.startsWith("-")) {
      neg = true;
      body = body.slice(1);
    }
    const dot = body.indexOf(".");
    let ip = dot < 0 ? body : body.slice(0, dot);
    let fp = dot < 0 ? "" : body.slice(dot + 1);
    ip = ip.replace(/^0+/, "");
    fp = fp.replace(/0+$/, "");
    const zero = ip === "" && fp === "";
    return { neg: neg && !zero, ip, fp };
  };
  const x = split(a);
  const y = split(b);
  if (x.neg !== y.neg) return x.neg ? -1 : 1;
  let mag;
  if (x.ip.length !== y.ip.length) {
    mag = x.ip.length < y.ip.length ? -1 : 1;
  } else if (x.ip !== y.ip) {
    mag = x.ip < y.ip ? -1 : 1;
  } else {
    const w = Math.max(x.fp.length, y.fp.length);
    const pa = x.fp.padEnd(w, "0");
    const pb = y.fp.padEnd(w, "0");
    mag = pa === pb ? 0 : pa < pb ? -1 : 1;
  }
  return x.neg ? -mag : mag;
}

// Code point order (the byte order of UTF-8), not the UTF-16 order of JavaScript's `<`.
function cpCmp(a, b) {
  const x = Array.from(a);
  const y = Array.from(b);
  const n = Math.min(x.length, y.length);
  for (let i = 0; i < n; i += 1) {
    const p = x[i].codePointAt(0);
    const q = y[i].codePointAt(0);
    if (p !== q) return p < q ? -1 : 1;
  }
  return x.length === y.length ? 0 : x.length < y.length ? -1 : 1;
}

function opVal(o, env) {
  switch (o.k) {
    case "field":
      return { v: String(env.value(o.v) ?? ""), fam: familyOf(env.type(o.v)), isField: true };
    case "str":
      return { v: o.v, fam: null, isField: false, constFam: "text" };
    case "num":
      return { v: o.v, fam: null, isField: false, constFam: "num" };
    default:
      return { v: o.v ? "1" : "0", fam: null, isField: false, constFam: "bool" };
  }
}

function order(l, r) {
  const fam = (l.isField ? l.fam : null) ?? (r.isField ? r.fam : null) ?? l.constFam ?? r.constFam ?? "text";
  for (const s of [l, r]) {
    if (!s.isField && s.constFam !== fam) return null;
  }
  if (fam === "num") {
    return validDecimal(l.v) && validDecimal(r.v) ? decCmp(l.v, r.v) : null;
  }
  return cpCmp(l.v, r.v);
}

function equal(lo, ro, env) {
  const l = opVal(lo, env);
  const r = opVal(ro, env);
  if (l.v === "" && r.v === "") return true;
  if (l.v === "" || r.v === "") return false;
  return order(l, r) === 0;
}

function compare(name, lo, ro, env) {
  if (name === "eq") return equal(lo, ro, env);
  if (name === "ne") return !equal(lo, ro, env);
  const l = opVal(lo, env);
  const r = opVal(ro, env);
  if (l.v === "" || r.v === "") return false;
  const o = order(l, r);
  if (o === null) return false;
  switch (name) {
    case "lt":
      return o < 0;
    case "gt":
      return o > 0;
    case "le":
      return o <= 0;
    default:
      return o >= 0;
  }
}

// The values an operand gives for a comparison that says ANY / EVERY / NO: a field's non-empty values (env.values, a list for a
// list field), a constant's one.
function valuesOf(o, env) {
  if (o.k === "field") {
    const vs = env.values ? env.values(o.v) : [env.value(o.v)];
    return vs.map((x) => String(x ?? "")).filter((x) => x !== "");
  }
  return [opVal(o, env).v];
}

function isMulti(o, env) {
  return o.k === "field" && Boolean(env.multi && env.multi(o.v));
}

// One pair of values compared: `name` is eq, ne, lt, gt, le or ge.
function pairHolds(name, lo, a, ro, b, env) {
  const l = { ...opVal(lo, env), v: a };
  const r = { ...opVal(ro, env), v: b };
  const o = order(l, r);
  switch (name) {
    case "eq":
      return o === 0;
    case "ne":
      return o !== 0;
    case "lt":
      return o !== null && o < 0;
    case "gt":
      return o !== null && o > 0;
    case "le":
      return o !== null && o <= 0;
    default:
      return o !== null && o >= 0;
  }
}

// A comparison with ANY / EVERY / NO: the left quantifier over the left values and, for each, the right one over the right values.
// EVERY over no values is false and NO over none is true.  Two single-valued fields under ANY / ANY compare as `compare` does.
function qcompare(e, env) {
  if (!isMulti(e.l, env) && !isMulti(e.r, env) && e.lq === "any" && e.rq === "any") return compare(e.op, e.l, e.r, env);
  const lv = valuesOf(e.l, env);
  const rv = valuesOf(e.r, env);
  const inner = (a) => {
    const f = (b) => pairHolds(e.op, e.l, a, e.r, b, env);
    if (e.rq === "every") return rv.length > 0 && rv.every(f);
    if (e.rq === "no") return !rv.some(f);
    return rv.some(f);
  };
  if (e.lq === "every") return lv.length > 0 && lv.every(inner);
  if (e.lq === "no") return !lv.some(inner);
  return lv.some(inner);
}

// Evaluates a rule's tree.  env = { value(field) -> stored text, type(field) -> type name,
// values(field) -> the list of a list field's values, multi(field) -> true for a list field }.
export function evaluate(e, env) {
  switch (e.t) {
    case "qcmp":
      return qcompare(e, env);
    case "or":
      return e.items.some((x) => evaluate(x, env));
    case "and":
      return e.items.every((x) => evaluate(x, env));
    case "not":
      return !evaluate(e.x, env);
    case "cmp":
      return compare(e.op, e.l, e.r, env);
    case "in":
      return e.items.some((i) => equal(e.l, i, env));
    case "isempty":
      return (opVal(e.l, env).v === "") !== e.negated;
    default:
      return opVal(e.o, env).v === "1";
  }
}

// What the rules that hold make of a field.  Precedence, the same everywhere: hide beats show;
// require beats hide (a required field is shown); readonly is a one-way switch, and it beats
// update (canWrite).
export function resolveState(base, matched) {
  const has = (t) => matched.includes(t);
  const required = base.required || has("require");
  const readonly = base.readonly || has("readonly");
  const shown = required || (!has("hide") && (base.shown || has("show")));
  return { shown, required, readonly };
}

export function canWrite(formAllows, state) {
  return formAllows && !state.readonly;
}

// rules: [{ when: <the tree>, then, fields: [names] }]
export function fieldState(rules, env, field, base) {
  const f = field.toLowerCase();
  const matched = [];
  for (const r of rules) {
    if (r.fields.some((x) => x.toLowerCase() === f) && evaluate(r.when, env)) matched.push(r.then);
  }
  return resolveState(base, matched);
}
