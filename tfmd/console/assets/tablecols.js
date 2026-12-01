// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The column chooser (DOM): show or hide a column, move it earlier or later, set its width in pixels,
// and keep the first columns in view while the table scrolls sideways.  Every control is a button or a
// field a keyboard reaches: the drag of a column's edge has this as its keyboard alternative.  The
// layout (the pure functions of tablelayout.js) is handed back to the page, which keeps it for the person.

import { button, h } from './dom.js';
import { t } from './i18n.js';
import { MAX_FROZEN, MAX_WIDTH, MIN_WIDTH, chooseable, columnsFor, widthOf, withFrozen, withMoved, withToggled, withWidth } from './tablelayout.js';

/** opts: form, getLayout(), onLayout(layout, save), onReset(), root, focusGrid(). */
export function createChooser(opts) {
  const { form, root } = opts;
  let pop = null;

  function close() {
    if (pop && pop.remove) pop.remove();
    pop = null;
    if (opts.focusGrid) opts.focusGrid();
  }

  function paint() {
    const layout = opts.getLayout();
    const shown = columnsFor(form, layout).map((f) => f.key);
    const order = [...shown, ...chooseable(form).map((f) => f.key).filter((k) => !shown.includes(k))];
    const rows = order.map((key) => {
      const f = form.fields.find((x) => x.key === key);
      const name = f.label || f.name;
      const on = shown.includes(key);
      const box = h('input', { type: 'checkbox', checked: on, id: `tblc-${key}`, 'aria-label': t('tbl.columns.show', { field: name }) });
      box.addEventListener('change', () => opts.onLayout(withToggled(opts.getLayout(), form, key), true, true));
      const width = h('input', { type: 'number', min: String(MIN_WIDTH), max: String(MAX_WIDTH), step: '8', value: String(widthOf(layout, key)), disabled: !on, 'aria-label': t('tbl.columns.width', { field: name }), class: 'tbl-width' });
      width.addEventListener('change', () => opts.onLayout(withWidth(opts.getLayout(), key, Number(width.value) || widthOf(opts.getLayout(), key)), true, false));
      return h('li', { class: 'tbl-colrow', 'data-key': key },
        h('label', { class: 'check', for: box.id }, box, name),
        button('↑', () => opts.onLayout(withMoved(opts.getLayout(), form, key, -1), true, true), { class: 'small', id: `tblc-up-${key}`, disabled: !on || shown.indexOf(key) === 0, 'aria-label': t('tbl.columns.up', { field: name }) }),
        button('↓', () => opts.onLayout(withMoved(opts.getLayout(), form, key, 1), true, true), { class: 'small', id: `tblc-down-${key}`, disabled: !on || shown.indexOf(key) === shown.length - 1, 'aria-label': t('tbl.columns.down', { field: name }) }),
        width);
    });
    const frozen = h('select', { id: 'tblc-frozen', 'aria-label': t('tbl.columns.frozen') },
      Array.from({ length: MAX_FROZEN + 1 }, (_, n) => h('option', { value: String(n) }, t('tbl.columns.frozen_n', { n }))));
    frozen.value = String(layout.frozen || 0);
    frozen.addEventListener('change', () => opts.onLayout(withFrozen(opts.getLayout(), frozen.value), true, false));
    const keep = pop.querySelector ? pop.querySelector('.tbl-colbody') : null;
    const content = [h('ul', { class: 'plain' }, rows), h('div', { class: 'field' }, h('label', { for: frozen.id }, t('tbl.columns.frozen')), frozen)];
    const was = typeof document !== 'undefined' && document.activeElement ? document.activeElement.id : '';
    if (keep) keep.replaceChildren(...content);
    // the list was rebuilt: the person's place in it comes back
    const again = was && typeof document.getElementById === 'function' ? document.getElementById(was) : null;
    if (again && !again.disabled) again.focus();
    return content;
  }

  function open(anchor) {
    if (pop) { close(); return; }
    const body = h('div', { class: 'tbl-colbody' });
    pop = h('div', { class: 'tbl-pop tbl-cols', role: 'dialog', 'aria-label': t('tbl.columns.title') },
      h('h2', {}, t('tbl.columns.title')),
      body,
      h('div', { class: 'actions' },
        button(t('tbl.columns.reset'), () => { opts.onReset(); }, { id: 'tbl-cols-reset' }),
        button(t('tbl.close'), close, { id: 'tbl-cols-close' })));
    pop.addEventListener('keydown', (e) => { if (e.key === 'Escape') { e.stopPropagation(); close(); } });
    root.append(pop);
    paint();
    if (anchor && anchor.getBoundingClientRect && root.getBoundingClientRect) {
      const a = anchor.getBoundingClientRect();
      const r = root.getBoundingClientRect();
      pop.style.insetInlineStart = `${Math.max(0, a.left - r.left)}px`;
      pop.style.top = `${a.bottom - r.top + 4}px`;
    }
    const first = pop.querySelector ? pop.querySelector('input') : null;
    if (first) first.focus();
  }

  return { open, close, repaint: () => { if (pop) paint(); }, isOpen: () => pop !== null };
}
