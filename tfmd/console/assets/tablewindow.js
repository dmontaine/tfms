// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The window model of the table (no DOM): which rows to put in the page for a scroll position, and how
// much empty space to leave above and below them so the scroll bar is true.  Fixed row height.  At most
// three viewports of rows are ever in the page (the viewport, and half a viewport of margin each side);
// when the whole list would be taller than a browser's tallest element the height is scaled down and the
// scroll position maps proportionally to a row.

/** The tallest scroll height the table asks the browser for (browsers stop at 17 to 33 million pixels). */
export const MAX_PX = 8_000_000;

/** Rows in the page, at most, in units of viewports. */
export const BUDGET_VIEWPORTS = 3;

/**
 * The geometry of a list: `total` rows of `rowH` pixels seen through `viewH` pixels.
 * `height` is what the scroller is made (scaled when it would pass `maxPx`).
 */
export function geometry(total, rowH, viewH, maxPx = MAX_PX) {
  const rowsInView = Math.max(1, Math.ceil(viewH / rowH));
  const natural = total * rowH;
  const scaled = natural > maxPx;
  const height = scaled ? maxPx : natural;
  return { total, rowH, viewH, rowsInView, height, scaled, maxScroll: Math.max(0, height - viewH), overscan: Math.ceil(rowsInView / 2) };
}

/** The row at the top of the viewport for a scroll position. */
export function indexAt(scrollTop, g) {
  if (g.total === 0) return 0;
  const top = Math.min(Math.max(0, scrollTop), g.maxScroll);
  if (!g.scaled) return Math.min(g.total - 1, Math.floor(top / g.rowH));
  const span = Math.max(1, g.total - g.rowsInView);
  return Math.min(g.total - 1, Math.round((top / Math.max(1, g.maxScroll)) * span));
}

/** The scroll position that puts row `i` at the top of the viewport. */
export function scrollTopFor(i, g) {
  if (!g.scaled) return Math.min(g.maxScroll, Math.max(0, i * g.rowH));
  const span = Math.max(1, g.total - g.rowsInView);
  return Math.round((Math.min(i, span) / span) * g.maxScroll);
}

/** The rows to put in the page: [first, last) - the viewport and the margin each side. */
export function visibleRange(scrollTop, g) {
  const top = indexAt(scrollTop, g);
  return { top, first: Math.max(0, top - g.overscan), last: Math.min(g.total, top + g.rowsInView + g.overscan) };
}

/** The empty space above and below the rows of a range, so that the scroller keeps its full height. */
export function padding(scrollTop, range, g) {
  const rowsH = (range.last - range.first) * g.rowH;
  if (!g.scaled) return { before: range.first * g.rowH, after: Math.max(0, (g.total - range.last) * g.rowH) };
  const before = Math.min(Math.max(0, scrollTop - (range.top - range.first) * g.rowH), Math.max(0, g.height - rowsH));
  return { before, after: Math.max(0, g.height - before - rowsH) };
}

/** The number of rows a window of this height may hold, at most (the budget the tests hold the renderer to). */
export function rowBudget(viewH, rowH) {
  return Math.ceil(viewH / rowH) * BUDGET_VIEWPORTS;
}

/** The page indexes (of `pageSize` rows) a range of rows touches. */
export function pagesOf(range, pageSize) {
  if (range.last <= range.first) return [];
  const out = [];
  for (let p = Math.floor(range.first / pageSize); p <= Math.floor((range.last - 1) / pageSize); p += 1) out.push(p);
  return out;
}

/** The pages to fetch first: those nearest the top of the viewport. */
export function byDistance(pages, topPage) {
  return [...pages].sort((a, b) => Math.abs(a - topPage) - Math.abs(b - topPage) || a - b);
}
