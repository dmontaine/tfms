// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//
// cspstyle.js - EXPERIMENT (the CSP spike). Under `style-src 'self'` a <style> element made by script is blocked. A constructed
// stylesheet adopted through `adoptedStyleSheets` is not (measured with CodeMirror in a shadow root). This shim makes every
// <style> element a script creates behave the same way: the element is never inserted; its text goes into a CSSStyleSheet that
// is adopted by the root the element would have been inserted into. Import this module FIRST, before the library that injects.
// It covers the insertion paths and element members the measured libraries use (xterm.js, Univer, sonner); anything else
// that inserts a style some other way is not covered.
const SHEETS = new WeakMap();   // style element -> { sheet, root }
const nativeCreate = Document.prototype.createElement;

function adoptInto(el, root) {
    const rec = SHEETS.get(el);
    if (rec.root === root) return;
    release(el);
    rec.root = root;
    if (!root.adoptedStyleSheets.includes(rec.sheet)) root.adoptedStyleSheets = [...root.adoptedStyleSheets, rec.sheet];
}

function release(el) {
    const rec = SHEETS.get(el);
    if (rec && rec.root) {
        rec.root.adoptedStyleSheets = rec.root.adoptedStyleSheets.filter((s) => s !== rec.sheet);
        rec.root = null;
    }
}

function wrap(el) {
    const sheet = new CSSStyleSheet();
    let text = "";
    SHEETS.set(el, { sheet, root: null });
    const setText = (v) => { text = String(v); sheet.replaceSync(text); };
    Object.defineProperty(el, "textContent", { configurable: true, get: () => text, set: setText });
    Object.defineProperty(el, "innerHTML", { configurable: true, get: () => text, set: setText });
    Object.defineProperty(el, "innerText", { configurable: true, get: () => text, set: setText });
    Object.defineProperty(el, "sheet", { configurable: true, get: () => sheet });
    const nativeAppend = el.appendChild;
    el.appendChild = function (child) {              // a text node child (style.appendChild(document.createTextNode(css)))
        if (child && child.nodeType === 3) { setText(text + child.data); return child; }
        return nativeAppend.call(this, child);
    };
    el.remove = function () { release(el); };
}

Document.prototype.createElement = function (tag, options) {
    const el = nativeCreate.call(this, tag, options);
    if (String(tag).toLowerCase() === "style") wrap(el);
    return el;
};

function rootOf(parent) {
    const r = parent.getRootNode ? parent.getRootNode() : document;
    return r instanceof ShadowRoot || r instanceof Document ? r : document;
}

for (const name of ["appendChild", "insertBefore"]) {
    const native = Node.prototype[name];
    Node.prototype[name] = function (node, ...rest) {
        if (node && SHEETS.has(node)) { adoptInto(node, rootOf(this)); return node; }
        return native.call(this, node, ...rest);
    };
}
for (const name of ["append", "prepend"]) {
    const native = Element.prototype[name];
    Element.prototype[name] = function (...nodes) {
        const rest = [];
        for (const n of nodes) { if (n && SHEETS.has(n)) adoptInto(n, rootOf(this)); else rest.push(n); }
        return rest.length ? native.apply(this, rest) : undefined;
    };
}
const nativeRemoveChild = Node.prototype.removeChild;
Node.prototype.removeChild = function (node) {
    if (node && SHEETS.has(node)) { release(node); return node; }
    return nativeRemoveChild.call(this, node);
};
