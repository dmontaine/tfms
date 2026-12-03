// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The pure half of the Project page (W2a, D5): what `GET /dbs/{db}/project/tree` means for a tree on the page - the rows that are
// showing, what a key does to the row that has the focus, the field whose "where used" a row asks for, and the way to a node a
// link names (`?node=form/orders`).  No DOM here, so Deno can test it.

/**
 * The rows of the tree that are showing: every node of the first level, and the children of each node that is open.  A row is
 * { key, node, level, parent, hasKids, file }: `key` is the node's place (its index in each list, joined with dots: "1.0.3"), `parent`
 * the key of the node above (null at the top), `file` the name of the file it is inside (for a field or a ref).
 */
export function buildRows(nodes, open) {
  const out = [];
  const walk = (list, level, parent, file) => {
    list.forEach((node, i) => {
      const key = parent === null ? String(i) : `${parent}.${i}`;
      const kids = Array.isArray(node.children) ? node.children : [];
      const inside = node.kind === 'file' ? node.name : file;
      out.push({ key, node, level, parent, hasKids: kids.length > 0, file: inside });
      if (kids.length && open.has(key)) walk(kids, level + 1, key, inside);
    });
  };
  walk(Array.isArray(nodes) ? nodes : [], 1, null, null);
  return out;
}

/**
 * What a key does when the row at `index` has the focus: { index, toggle, activate, used }.  Up and Down move, Home and End go to the
 * first and last row, Right opens a closed branch and then goes into it, Left closes an open branch and then goes up to its parent,
 * Enter (or Space) opens the editor, `u` asks where a field is used.  A key that means nothing here gives null.
 */
export function keyStep(rows, index, key, open) {
  const row = rows[index];
  if (!row) return null;
  const same = { index, toggle: null, activate: false, used: false };
  const to = (i) => ({ ...same, index: Math.max(0, Math.min(rows.length - 1, i)) });
  switch (key) {
    case 'ArrowDown': return to(index + 1);
    case 'ArrowUp': return to(index - 1);
    case 'Home': return to(0);
    case 'End': return to(rows.length - 1);
    case 'ArrowRight':
      if (!row.hasKids) return same;
      return open.has(row.key) ? to(index + 1) : { ...same, toggle: 'open' };
    case 'ArrowLeft':
      if (row.hasKids && open.has(row.key)) return { ...same, toggle: 'close' };
      return row.parent === null ? same : to(rows.findIndex((r) => r.key === row.parent));
    case 'Enter':
    case ' ':
      return { ...same, activate: true };
    case 'u':
    case 'U':
      return { ...same, used: true };
    default:
      return null;
  }
}

/** The field a row asks "where is it used" of, written FILE.FIELD; null for a row that is no field or ref of a file. */
export function fieldSpec(row) {
  if (!row || !row.file || !['field', 'ref'].includes(row.node.kind)) return null;
  return `${row.file}.${row.node.name}`;
}

/**
 * The keys that must be open to show the node `kind/name` (the first one found, depth first), and its own key: { open: [...], key },
 * or null when the tree has no such node.  A group is found by its kind alone (`forms`).
 */
export function wayTo(nodes, want) {
  const [kind, ...rest] = String(want || '').split('/');
  const name = rest.join('/');
  const walk = (list, parent, trail) => {
    for (let i = 0; i < list.length; i += 1) {
      const node = list[i];
      const key = parent === null ? String(i) : `${parent}.${i}`;
      if (node.kind === kind && (name === '' || node.name === name)) return { open: trail, key };
      if (Array.isArray(node.children)) {
        const found = walk(node.children, key, [...trail, key]);
        if (found) return found;
      }
    }
    return null;
  };
  return kind ? walk(Array.isArray(nodes) ? nodes : [], null, []) : null;
}

/** Where a node opens, when that is a page other than the Project page itself (a hash address); null when the page only shows it. */
export function pageOf(node, db) {
  const open = String(node.open || '');
  if (!open.startsWith('#/')) return null;
  return open.startsWith(`#/db/${encodeURIComponent(db)}/project`) ? null : open;
}
