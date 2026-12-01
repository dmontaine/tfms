// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The keyboard of the table (no DOM): the WAI-ARIA grid pattern.  One tab stop (the grid), arrows move the
// cell, Home / End the first / last cell of the row, Ctrl-Home / Ctrl-End the first / last row, the Page
// keys a viewport, Enter opens the record, Space selects it.  In a right-to-left language the left and right
// arrows swap.  `actionOf` names what a key means; `move` says where the cell goes.

/** What a key event means to the grid, or null when it is not the grid's. */
export function actionOf(e, { rtl = false } = {}) {
  const mod = Boolean(e.ctrlKey || e.metaKey);
  if (e.altKey) return null;
  switch (e.key) {
    case 'ArrowDown': return e.shiftKey ? 'extend.down' : 'down';
    case 'ArrowUp': return e.shiftKey ? 'extend.up' : 'up';
    case 'ArrowLeft': return rtl ? 'right' : 'left';
    case 'ArrowRight': return rtl ? 'left' : 'right';
    case 'Home': return mod ? 'top' : 'first';
    case 'End': return mod ? 'bottom' : 'last';
    case 'PageDown': return 'pagedown';
    case 'PageUp': return 'pageup';
    case 'Enter': return 'open';
    case ' ': return mod ? 'toggle' : 'select';
    case 'a': return mod ? 'select.all' : null;
    case 'Escape': return 'clear';
    default: return null;
  }
}

/**
 * The cell after a movement.  `pos` is { row, col } (0-based, col 0 the id column); `dims` is
 * { rows, cols, page }: `rows` the number of rows that can be reached (the loaded ones, or the count),
 * `page` the rows of a viewport.  A movement off an edge stays put and says so (`edge`), which is where
 * a keyset table asks for the next page.
 */
export function move(pos, action, dims) {
  const lastRow = Math.max(0, dims.rows - 1);
  const lastCol = Math.max(0, dims.cols - 1);
  const to = (row, col = pos.col) => ({ row: Math.min(lastRow, Math.max(0, row)), col: Math.min(lastCol, Math.max(0, col)) });
  let next;
  switch (action) {
    case 'down': case 'extend.down': next = to(pos.row + 1); break;
    case 'up': case 'extend.up': next = to(pos.row - 1); break;
    case 'left': next = to(pos.row, pos.col - 1); break;
    case 'right': next = to(pos.row, pos.col + 1); break;
    case 'first': next = to(pos.row, 0); break;
    case 'last': next = to(pos.row, lastCol); break;
    case 'top': next = to(0, 0); break;
    case 'bottom': next = to(lastRow, lastCol); break;
    case 'pagedown': next = to(pos.row + Math.max(1, dims.page - 1)); break;
    case 'pageup': next = to(pos.row - Math.max(1, dims.page - 1)); break;
    default: return { ...pos, edge: null };
  }
  const edge = next.row === pos.row && next.col === pos.col
    ? (['down', 'pagedown', 'bottom', 'extend.down'].includes(action) ? 'end' : ['up', 'pageup', 'top', 'extend.up'].includes(action) ? 'start' : null)
    : null;
  return { ...next, edge };
}
