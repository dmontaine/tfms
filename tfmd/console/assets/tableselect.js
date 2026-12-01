// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The selection of a table (no DOM): single and multiple, among the rows that are LOADED, kept by record
// id (never by position, so a refresh or a re-sort cannot move it onto other records).  "All matching" is
// round 2b; nothing here can name a row that was not read.

/** A selection: a set of record ids and the id a range extends from. */
export function createSelection() {
  const ids = new Set();
  let anchor = null;
  return {
    has: (id) => ids.has(id),
    get size() { return ids.size; },
    ids: () => [...ids],
    /** Selects only this row (a plain choice). */
    only(id) { ids.clear(); ids.add(id); anchor = id; },
    /** Adds or removes one row (Space, Ctrl-click). */
    toggle(id) { if (ids.has(id)) ids.delete(id); else ids.add(id); anchor = id; },
    /** Selects the rows from the anchor to this one in the order given (Shift-arrow, Shift-click); `order` is the loaded ids. */
    extend(id, order) {
      const to = order.indexOf(id);
      const from = anchor === null ? to : order.indexOf(anchor);
      if (to < 0) return;
      if (from < 0) { this.only(id); return; }
      for (let i = Math.min(from, to); i <= Math.max(from, to); i += 1) ids.add(order[i]);
    },
    /** Selects every id given (the loaded rows). */
    all(order) { for (const id of order) ids.add(id); anchor = order.length ? order[0] : null; },
    clear() { ids.clear(); anchor = null; },
    /** Forgets the ids that are not among the loaded ones any more (never keeps a record the person cannot see). */
    keepOnly(order) { const keep = new Set(order); for (const id of [...ids]) if (!keep.has(id)) ids.delete(id); },
  };
}
