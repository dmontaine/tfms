// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The table's header (DOM): a sort button and a filter button in each column heading, the filter's
// small dialog (the type's operators, "pick from values"), the removable chips that show what is
// filtered, and the width handle of a column (mouse; the keyboard's way is in the grid).  The server
// refuses a column that may not be sorted or filtered; this only offers what it takes.

import { button, h } from './dom.js';
import { t } from './i18n.js';
import { MAX_IN, chipText, filterOf, filterable, isComplete, isNatural, naturalOk, operatorsFor, pickable, sortState, sortable, splitList, withFilter, withoutFilter } from './tablefilter.js';

/**
 * opts: form, state() -> { sort, filters }, source, rtl, root (the element dialogs live in),
 * onSort(key, extend), onFilters(filters), onWidth(key, delta, done).
 */
export function createHeader(opts) {
  const { form, source, rtl = false, root } = opts;
  let pop = null;

  const fieldOf = (key) => form.fields.find((f) => f.key === key);
  const nameOf = (f) => f.label || f.name;

  function closePop(refocus = true) {
    if (pop && pop.remove) pop.remove();
    if (pop && root.contains && !root.contains(pop)) pop = null;
    pop = null;
    if (refocus && opts.focusGrid) opts.focusGrid();
  }

  // ---- the heading cells -----------------------------------------------------------------------------------

  function cell(f) {
    const st = opts.state();
    const active = filterOf(st.filters, f.key);
    const label = nameOf(f);
    const kids = [];
    if (sortable(f)) {
      kids.push(button(label, (e) => opts.onSort(f.key, Boolean(e && e.shiftKey)), { class: 'small sort', 'data-sort': f.key, tabindex: '-1' }));
    } else {
      kids.push(h('span', { class: 'tbl-title' }, label));
    }
    if (naturalOk(f) && opts.onNatural) {
      const on = isNatural(st.sort, f.key);
      kids.push(button('#', () => opts.onNatural(f.key), {
        class: on ? 'small tbl-natural-btn tbl-natural' : 'small tbl-natural-btn', 'data-natural': f.key, tabindex: '-1',
        title: t('tbl.sort.natural'), 'aria-label': `${label}: ${t('tbl.sort.natural')}`, 'aria-pressed': on ? 'true' : 'false',
      }));
    }
    if (filterable(f)) {
      kids.push(button('▾', (e) => openFilter(f.key, e && e.currentTarget), {
        class: active ? 'small tbl-filter-btn tbl-filtered' : 'small tbl-filter-btn', 'data-filter': f.key, tabindex: '-1',
        'aria-label': t('tbl.filter.open', { field: label }), 'aria-haspopup': 'dialog', 'aria-pressed': active ? 'true' : 'false',
      }));
    }
    const handle = h('span', { class: 'tbl-resize', role: 'separator', 'aria-orientation': 'vertical', 'aria-label': t('tbl.resize', { field: label }), title: t('tbl.resize.hint') });
    let x0 = 0;
    handle.addEventListener('pointerdown', (e) => {
      x0 = e.clientX;
      if (handle.setPointerCapture) handle.setPointerCapture(e.pointerId);
      const move = (ev) => opts.onWidth(f.key, (rtl ? -1 : 1) * (ev.clientX - x0), false);
      const up = (ev) => {
        handle.removeEventListener('pointermove', move);
        handle.removeEventListener('pointerup', up);
        opts.onWidth(f.key, (rtl ? -1 : 1) * (ev.clientX - x0), true);
      };
      handle.addEventListener('pointermove', move);
      handle.addEventListener('pointerup', up);
    });
    kids.push(handle);
    return h('th', { role: 'columnheader', 'data-key': f.key, 'aria-sort': sortState(st.sort, f.key) }, kids);
  }

  /** The heading cells for these columns: the id first. */
  function build(cols) {
    return [h('th', { role: 'columnheader', class: 'tbl-id' }, h('span', { class: 'tbl-title' }, t('pg.rec.col.id'))), ...cols.map(cell)];
  }

  // ---- the filter dialog ---------------------------------------------------------------------------------------

  function openFilter(key, anchor) {
    closePop(false);
    const f = fieldOf(key);
    if (!f) return;
    const st = opts.state();
    const cur = filterOf(st.filters, key);
    const ops = operatorsFor(f);
    const fid = `tblf-${key}`;
    let picked = new Set();
    const op = h('select', { id: `${fid}-op` }, ops.map((o) => h('option', { value: o, selected: (cur ? cur.op : 'equals') === o ? true : null }, t(`tbl.op.${o}`))));
    op.value = cur ? cur.op : 'equals';
    const value = h('input', { type: 'text', id: `${fid}-value`, autocomplete: 'off', value: cur && cur.value !== undefined ? cur.value : '', 'aria-label': t('tbl.filter.value') });
    const from = h('input', { type: 'text', id: `${fid}-from`, autocomplete: 'off', value: cur && cur.from !== undefined ? cur.from : '', 'aria-label': t('tbl.filter.from') });
    const to = h('input', { type: 'text', id: `${fid}-to`, autocomplete: 'off', value: cur && cur.to !== undefined ? cur.to : '', 'aria-label': t('tbl.filter.to') });
    const list = h('textarea', { id: `${fid}-list`, rows: '3', 'aria-label': t('tbl.filter.list') }, cur && cur.values ? cur.values.join('\n') : '');
    const inputs = h('div', { class: 'tbl-inputs' });
    const values = h('div', { class: 'tbl-values', 'aria-live': 'polite' });
    const body = () => {
      const o = op.value;
      inputs.replaceChildren(
        ...(o === 'equals' || o === 'contains' || o === 'starts_with' ? [value] : o === 'range' ? [h('label', { for: from.id }, t('tbl.filter.from')), from, h('label', { for: to.id }, t('tbl.filter.to')), to] : o === 'in' ? [list, h('small', {}, t('tbl.filter.list_hint', { n: MAX_IN }))] : []),
      );
    };
    op.addEventListener('change', body);
    body();

    const apply = () => {
      let next;
      if (picked.size > 0) next = picked.size === 1 ? { field: key, op: 'equals', value: [...picked][0] } : { field: key, op: 'in', values: [...picked] };
      else if (op.value === 'in') next = { field: key, op: 'in', values: splitList(list.value) };
      else next = { field: key, op: op.value, value: value.value, from: from.value, to: to.value };
      if (!isComplete(next)) { opts.onFilters(withoutFilter(st.filters, key)); closePop(); return; }
      opts.onFilters(withFilter(st.filters, next));
      closePop();
    };
    const pick = async () => {
      values.replaceChildren(h('p', {}, t('tbl.loading')));
      const r = await source.distinct(key, withoutFilter(opts.state().filters, key));
      if (!r.ok) { values.replaceChildren(h('p', { class: 'error', role: 'alert' }, t('tbl.pick.failed'))); return; }
      if (r.tooMany) { values.replaceChildren(h('p', {}, t('tbl.pick.too_many'))); return; }
      const items = r.values.filter((v) => v.value !== null).map((v) => {
        const b = button(`${v.value} (${v.count})`, () => {
          if (picked.has(v.value)) picked.delete(v.value); else picked.add(v.value);
          b.setAttribute('aria-pressed', picked.has(v.value) ? 'true' : 'false');
        }, { class: 'small', 'aria-pressed': 'false', 'data-value': v.value });
        return h('li', {}, b);
      });
      values.replaceChildren(items.length ? h('ul', { class: 'plain tbl-pick' }, items) : h('p', {}, t('tbl.pick.none')), r.capped ? h('p', { class: 'row-note' }, t('tbl.pick.capped', { n: r.values.length })) : null);
    };
    pop = h('div', { class: 'tbl-pop', role: 'dialog', 'aria-label': t('tbl.filter.open', { field: nameOf(f) }) },
      h('div', { class: 'field' }, h('label', { for: op.id }, t('tbl.filter.op')), op),
      inputs,
      pickable(f) ? h('div', {}, button(t('tbl.filter.pick'), pick, { class: 'small', id: 'tbl-pick' }), values) : null,
      h('div', { class: 'actions' },
        button(t('tbl.filter.apply'), apply, { class: 'primary', id: 'tbl-apply' }),
        button(t('tbl.filter.clear'), () => { opts.onFilters(withoutFilter(st.filters, key)); closePop(); }, { id: 'tbl-clear' }),
        button(t('tbl.close'), () => closePop(), { id: 'tbl-close' })));
    pop.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') { e.stopPropagation(); closePop(); }
      if (e.key === 'Enter' && e.target && e.target.tagName === 'INPUT') { e.preventDefault(); apply(); }
    });
    for (const i of [value, from, to]) i.addEventListener('input', () => { picked = new Set(); });
    root.append(pop);
    if (anchor && anchor.getBoundingClientRect && root.getBoundingClientRect) {
      const a = anchor.getBoundingClientRect();
      const r = root.getBoundingClientRect();
      pop.style.insetInlineStart = `${Math.max(0, rtl ? r.right - a.right : a.left - r.left)}px`;
      pop.style.top = `${a.bottom - r.top + 4}px`;
    }
    const firstInput = inputs.querySelector ? (inputs.querySelector('input') || inputs.querySelector('textarea')) : null;
    (firstInput || op).focus();
  }

  // ---- the chips -----------------------------------------------------------------------------------------------------

  /** The chips of the active filters: each one removable, and one button to remove all. */
  function chips() {
    const st = opts.state();
    const filters = st.filters.filter(isComplete);
    if (!filters.length) return h('ul', { class: 'tbl-chips', 'aria-label': t('tbl.chips.label'), hidden: true });
    return h('ul', { class: 'tbl-chips', 'aria-label': t('tbl.chips.label') },
      filters.map((fl) => h('li', { class: 'tbl-chip', 'data-chip': fl.field },
        h('span', {}, chipText(fl, fieldOf(fl.field))),
        button('×', () => opts.onFilters(withoutFilter(opts.state().filters, fl.field)), { class: 'small', 'aria-label': t('tbl.chip.remove', { field: nameOf(fieldOf(fl.field) || { name: fl.field }) }) }))),
      filters.length > 1 ? h('li', {}, button(t('tbl.chips.clear'), () => opts.onFilters([]), { class: 'small', id: 'tbl-clear-all' })) : null);
  }

  return { build, chips, openFilter, closePop, isOpen: () => pop !== null };
}
