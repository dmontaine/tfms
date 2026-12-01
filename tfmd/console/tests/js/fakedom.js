// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// A small fake DOM, for the tests of the table's renderer: just what the pages touch - elements with
// attributes, children and listeners, text nodes, a style object with setProperty, simple selectors
// (tag, .class, #id, [attr="value"], a comma list) - and a scroll position and height the tests set.

export class TextNode {
  constructor(t) { this.nodeType = 3; this.data = String(t); this.parent = null; }
  get textContent() { return this.data; }
}

export class El {
  constructor(tag) {
    this.nodeType = 1;
    this.tagName = tag.toUpperCase();
    this.attrs = {};
    this.children = [];
    this.listeners = {};
    this.className = '';
    this.hidden = false;
    this.disabled = false;
    this.value = '';
    this.checked = false;
    this.parent = null;
    this.scrollTop = 0;
    this.scrollLeft = 0;
    this.clientHeight = 0;
    this.style = { setProperty(k, v) { this[k] = v; } };
  }
  setAttribute(k, v) { this.attrs[k] = String(v); if (k === 'hidden') this.hidden = true; if (k === 'disabled') this.disabled = true; if (k === 'class') this.className = String(v); }
  getAttribute(k) { return this.attrs[k] ?? null; }
  removeAttribute(k) { delete this.attrs[k]; }
  get id() { return this.attrs.id || ''; }
  set id(v) { this.attrs.id = v; }
  adopt(x) { const node = typeof x === 'string' ? new TextNode(x) : x; node.parent = this; return node; }
  append(...n) { for (const x of n) this.children.push(this.adopt(x)); }
  replaceChildren(...n) { this.children = []; this.append(...n); }
  remove() { if (this.parent) this.parent.children = this.parent.children.filter((c) => c !== this); this.parent = null; }
  contains(x) { for (let n = x; n; n = n.parent) if (n === this) return true; return false; }
  addEventListener(t, f) { (this.listeners[t] ||= []).push(f); }
  removeEventListener(t, f) { this.listeners[t] = (this.listeners[t] || []).filter((x) => x !== f); }
  fire(t, ev = {}) { const e = { target: this, currentTarget: this, preventDefault() { this.defaultPrevented = true; }, stopPropagation() {}, ...ev }; for (const f of this.listeners[t] || []) f(e); return e; }
  focus() { globalThis.document.activeElement = this; (this.listeners.focus || []).forEach((f) => f({ target: this })); }
  get children_() { return this.children.filter((c) => c.nodeType === 1); }
  all() { const out = []; const walk = (e) => { for (const c of e.children) { if (c.nodeType === 1) { out.push(c); walk(c); } } }; walk(this); return out; }
  texts() { const out = []; const walk = (e) => { for (const c of e.children) { if (c.nodeType === 3) out.push(c.data); else walk(c); } }; walk(this); return out; }
  text() { return this.texts().join(''); }
  is(e, sel) {
    const m = sel.match(/^([a-z0-9]*)((?:[.#][\w-]+|\[[\w-]+(?:="[^"]*")?\])*)$/i);
    if (!m) return false;
    if (m[1] && e.tagName.toLowerCase() !== m[1].toLowerCase()) return false;
    for (const part of m[2].match(/[.#][\w-]+|\[[^\]]+\]/g) || []) {
      if (part[0] === '.') { if (!e.className.split(/\s+/).includes(part.slice(1))) return false; } else if (part[0] === '#') { if (e.id !== part.slice(1)) return false; } else {
        const [, k, v] = part.match(/^\[([\w-]+)(?:="([^"]*)")?\]$/);
        if (v === undefined ? e.getAttribute(k) === null : e.getAttribute(k) !== v) return false;
      }
    }
    return true;
  }
  /** `a b c`: an element that is `c` inside a `b` inside an `a` (the descendant combinator only). */
  matchesChain(e, parts) {
    if (!this.is(e, parts[parts.length - 1])) return false;
    let at = parts.length - 2;
    for (let n = e.parent; n && at >= 0; n = n.parent) if (n.nodeType === 1 && this.is(n, parts[at])) at -= 1;
    return at < 0;
  }
  querySelectorAll(sel) { const s = sel.split(',').map((x) => x.trim().split(/\s+/)); return this.all().filter((e) => s.some((parts) => this.matchesChain(e, parts))); }
  querySelector(sel) { return this.querySelectorAll(sel)[0] ?? null; }
  matches(sel) { return sel.split(',').some((x) => this.is(this, x.trim())); }
  closest(sel) { for (let n = this; n && n.nodeType === 1; n = n.parent) if (n.matches(sel)) return n; return null; }
  click() { this.fire('click'); }
  getBoundingClientRect() { return { left: 0, right: 100, top: 0, bottom: 20, width: 100, height: 20 }; }
  get isContentEditable() { return false; }
}

/** Puts the fake into the global scope (what the pages' modules reach for) and returns the document. */
export function installFakeDom() {
  globalThis.Node = class Node {};
  Object.setPrototypeOf(El.prototype, globalThis.Node.prototype);
  Object.setPrototypeOf(TextNode.prototype, globalThis.Node.prototype);
  const body = new El('body');
  globalThis.document = {
    createElement: (t) => new El(t),
    createTextNode: (t) => new TextNode(t),
    getElementById: (id) => body.all().find((e) => e.id === id) || null,
    querySelector: () => null,
    addEventListener() {},
    activeElement: null,
    body,
  };
  globalThis.location = { hash: '' };
  globalThis.window = { innerHeight: 900 };
  return globalThis.document;
}

/** Every element of the tree (the root too). */
export function everything(root) {
  return [root, ...root.all()];
}
