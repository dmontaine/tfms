// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The form designer (W2b): `#/db/DB/project?node=form/NAME` opens a form of controls on a canvas.  The page edits a WORKING COPY of the
// project's files (the live version's source, held here); nothing is written until Save, which sends the whole bundle as the next
// CANDIDATE.  The palette comes from the catalog; controls are dragged with the browser's own pointer events, and every drag has its
// keyboard form (Alt and the arrows move the selected control up, down, in and out, Enter opens its properties, Delete removes it,
// Control Z and Control Y undo and redo).  The properties panel changes the selected control, the preview draws the form with the app's
// own renderer (formtree.js) on a masked sample record at phone, tablet and desktop widths in light and dark, and the changes since the live
// version are shown as the server's diff (`POST /project/diff`) and the JSON lines.  The logic is in formdesignlib.js (Deno tests it).
// Text only ever goes in as text nodes.

import { setLeaveGuard, whenLeaving } from './actionui.js';
import { atLeast, call, loadRoles, session } from './api.js';
import { announce, button, enc, errorBox, h, mount, problemText } from './dom.js';
import { t } from './i18n.js';
import { renderControls } from './formtree.js';
import { groupLines } from './formlib.js';
import {
  ACTIONS, CONTAINER_KINDS, GREYED_KINDS, History, WIDTHS, SCHEMES, MIN_REM, allIds, allowedActions, bundleOf, changedPaths, clone, controlsFromSections, diffCounts, dropAt,
  duplicateControl, formFromFile, formPath, formText, fragmentIds, fragmentPath, hunks, idProblem, insertAt, isPlaced, isSensitive, isUnchanged, keyAction, keyMove, lineDiff,
  locate, makeFragment, moveTo, newControl, normalizeAnchor, outline, paletteFor, placeDiagnostics, prettyLines, previewClasses, removeControl, runBetween,
  sampleValues, updateControl, usedBinds, walkTo,
} from './formdesignlib.js';

const dbPath = (db, rest) => `/dbs/${enc(db)}${rest}`;
const kindWord = (kind) => t(`fd.kind.${kind}`);

/** True while the window is too narrow to edit in (a phone): the form opens read only with its preview. */
function tooNarrow() {
  const rem = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
  return window.innerWidth < MIN_REM * rem;
}

export async function designerPage(main, db, params) {
  if (!session.roles[db]) await loadRoles();
  if (!atLeast(db, 'developer')) return mount(main, errorBox(t('fd.err.no_dev')));
  const wanted = String(params.get('node') || '').split('/').slice(1).join('/');
  const startFile = params.get('file');
  // what the page works from: the catalog, and the live version's source
  const [cat, deps] = await Promise.all([call('GET', dbPath(db, '/catalog')), call('GET', dbPath(db, '/deployments?page_size=1'))]);
  if (!cat.ok) return mount(main, errorBox(problemText(cat)));
  if (!deps.ok) return mount(main, errorBox(problemText(deps)));
  let live = null;
  if (deps.data.live) {
    const src = await call('GET', dbPath(db, `/deployments/${enc(String(deps.data.live))}?source=true`));
    if (!src.ok) return mount(main, errorBox(problemText(src)));
    live = src.data;
  }
  const catalog = cat.data;
  const liveText = (path) => ((live && live.files) || []).find((f) => f.path === path)?.text;
  const formName = wanted;
  const wasText = liveText(formPath(formName));

  // the form and the files of the working copy
  const work = new Map();
  let form;
  let converted = null;
  if (wasText !== undefined) {
    try { form = JSON.parse(wasText); } catch (e) { return mount(main, errorBox(t('fd.err.not_json', { name: formName }))); }
  } else {
    const file = (catalog.files || []).find((f) => f.name === startFile);
    if (!file) return mount(main, errorBox(startFile ? t('fd.err.no_file', { file: startFile }) : t('fd.err.no_form', { name: formName })));
    form = formFromFile(file, catalog, null);
    converted = 'new';
  }
  const fileOf = () => (catalog.files || []).find((f) => f.name === form.file) || null;
  if (!Array.isArray(form.controls)) {
    // a form written with sections (or generated): the designer works on controls, so it is written that way, as a change the person sees
    const file = fileOf();
    if (!file) return mount(main, errorBox(t('fd.err.no_file', { file: String(form.file) })));
    if (Array.isArray(form.sections)) {
      form = { ...form, controls: controlsFromSections(form, file) };
      delete form.sections;
    } else form = { ...form, controls: formFromFile(file, catalog, null).controls };
    converted = converted || 'sections';
  }
  for (const f of (live && live.files) || []) if (f.path.startsWith('fragments/')) work.set(f.path, f.text);

  // ---- the state of the page ---------------------------------------------------------------------------------------------
  const history = new History(JSON.stringify(form));
  let sel = [];
  let primary = null;
  let width = 'desktop';
  let scheme = 'light';
  let readOnly = tooNarrow();
  let diags = [];
  let resolved = null;
  let sample = null;
  let serverDiff = null;
  let saving = false;
  let checkTimer = null;
  let checkSeq = 0;
  // what the form was when it opened or was last saved: leaving with anything else asks first
  let savedState = history.current;
  setLeaveGuard(() => history.current !== savedState);
  whenLeaving(() => setLeaveGuard(null));
  const palette = () => paletteFor(fileOf(), catalog);
  const frame = (v) => { form = v; };
  const fragmentNames = () => [...work.keys()].filter((p) => p.startsWith('fragments/')).map((p) => p.slice('fragments/'.length).replace(/\.fragment\.json$/, ''));
  const fragmentOf = (name) => { try { return JSON.parse(work.get(fragmentPath(name))); } catch (e) { return null; } };

  const status = h('div', { id: 'fd-status', role: 'status', class: 'fd-status' });
  const say = (s, bad) => { mount(status, bad ? errorBox(s) : h('p', { class: 'ok' }, s)); announce(s); };
  const tree = h('ul', { role: 'tree', id: 'fd-tree', class: 'fd-tree', 'aria-label': t('fd.canvas_aria') });
  const paletteBox = h('div', { id: 'fd-palette', class: 'card fd-palette' });
  const propsBox = h('div', { id: 'fd-props', class: 'card fd-props', 'aria-live': 'polite' });
  const diffBox = h('div', { id: 'fd-diff', class: 'card' });
  const diagBox = h('div', { id: 'fd-diags', class: 'card' });
  const previewBox = h('div', { id: 'fd-preview-box' });
  const toolbar = h('div', { class: 'toolbar fd-toolbar', role: 'toolbar', 'aria-label': t('fd.toolbar_aria') });

  // ---- changing the form -------------------------------------------------------------------------------------------------
  /** Takes a new list of controls as the form (with the words of what changed for the history) and draws everything again. */
  function commit(controls, label, keep) {
    if (!controls) { say(t('fd.status.cannot'), true); return false; }
    frame({ ...form, controls });
    history.push(JSON.stringify(form), label);
    if (keep !== undefined) { sel = keep; primary = keep[keep.length - 1] || null; }
    afterChange();
    return true;
  }

  function afterChange() {
    drawAll();
    scheduleCheck();
  }

  function setForm(json) {
    frame(JSON.parse(json));
    const ids = allIds(form.controls);
    sel = sel.filter((id) => ids.has(id));
    primary = sel[sel.length - 1] || null;
    afterChange();
  }

  function undo() {
    if (!history.canUndo) return;
    const what = history.undoLabel;
    setForm(history.undo());
    say(t('fd.status.undone', { what }));
    focusSelected();
  }

  function redo() {
    if (!history.canRedo) return;
    setForm(history.redo());
    say(t('fd.status.redone', { what: history.undoLabel }));
    focusSelected();
  }

  /** The place a palette item lands when it is added from the keyboard or a click: inside the selected container, else after the selected control, else at the end. */
  function addFromPalette(item) {
    const taken = allIds(form.controls);
    const node = newControl(item, taken, form.allow);
    const at = primary ? locate(form.controls, primary) : null;
    let next = null;
    if (at && CONTAINER_KINDS.includes(at.node.kind)) next = insertAt(form.controls, at.node.id, (at.node.controls || []).length, node);
    if (!next && at) next = insertAt(form.controls, at.parent ? at.parent.id : null, at.index + 1, node);
    if (!next && at && at.parent) next = insertAt(form.controls, null, form.controls.length, node);
    if (!next) next = insertAt(form.controls, null, form.controls.length, node);
    if (commit(next, t('fd.did.add', { what: `${kindWord(item.kind)} ${node.id}` }), [node.id])) say(t('fd.status.added', { id: node.id }));
    focusSelected();
  }

  function removeSelected() {
    if (!sel.length) return;
    let next = form.controls;
    for (const id of sel) next = next && removeControl(next, id);
    const at = locate(form.controls, sel[0]);
    const nearby = at ? (at.list[at.index + 1] || at.list[at.index - 1] || at.parent || null) : null;
    commit(next, t('fd.did.remove', { id: sel.join(t('sep.comma')) }), nearby ? [nearby.id] : []);
    focusSelected();
  }

  function copySelected() {
    if (!primary) return;
    const r = duplicateControl(form.controls, primary);
    if (r) commit(r.controls, t('fd.did.copy', { id: primary }), [r.id]);
    focusSelected();
  }

  function moveSelected(dir) {
    if (!primary) return;
    const next = keyMove(form.controls, primary, dir);
    if (!next) return say(t('fd.status.cannot'), true);
    commit(next, t('fd.did.move', { id: primary }), sel);
    say(t('fd.status.moved', { id: primary }));
    focusSelected();
  }

  // ---- the palette -------------------------------------------------------------------------------------------------------
  function drawPalette() {
    const p = palette();
    const used = usedBinds(form.controls);
    const item = (it, text) => {
      const placed = isPlaced(it, used);
      return h('li', {}, h('button', {
        type: 'button', class: placed ? 'fd-pal-item placed' : 'fd-pal-item', 'data-kind': it.kind, 'data-name': it.name || it.kind, disabled: readOnly ? true : null,
        'aria-label': t('fd.pal.add', { what: text }), onpointerdown: (e) => startDrag(e, it, text),
        onclick: () => { if (!dragged) addFromPalette(it); },
      }, text, placed ? h('span', { class: 'tag' }, t('fd.pal.placed')) : null));
    };
    const plain = (kind) => ({ kind });
    const greyed = (kind) => h('li', {}, h('button', { type: 'button', class: 'fd-pal-item greyed', 'data-kind': kind, disabled: true, 'aria-disabled': 'true' }, kindWord(kind), h('span', { class: 'tag' }, t(`fd.hint.${GREYED_KINDS[kind].toLowerCase()}`))));
    const groupTable = p.groups[0];
    mount(paletteBox,
      h('h2', {}, t('fd.palette')),
      readOnly ? h('p', { class: 'crumbs' }, t('fd.phone_note')) : null,
      h('h3', {}, t('fd.pal.fields', { file: String(form.file) })),
      h('ul', { class: 'fd-pal', id: 'fd-pal-fields' }, p.fields.map((it) => item(it, it.name))),
      p.groups.length ? h('h3', {}, t('fd.pal.groups')) : null,
      p.groups.length ? h('ul', { class: 'fd-pal', id: 'fd-pal-groups' }, p.groups.map((it) => item(it, it.name))) : null,
      p.refs.length ? h('h3', {}, t('fd.pal.refs')) : null,
      p.refs.length ? h('ul', { class: 'fd-pal', id: 'fd-pal-refs' }, p.refs.map((it) => item(it, it.name))) : null,
      h('h3', {}, t('fd.pal.containers')),
      h('ul', { class: 'fd-pal', id: 'fd-pal-containers' }, ['section', 'tabs', 'tab', 'columns'].map((k) => item(plain(k), kindWord(k)))),
      h('h3', {}, t('fd.pal.other')),
      h('ul', { class: 'fd-pal', id: 'fd-pal-other' },
        groupTable ? item({ ...groupTable, label: kindWord('table') }, kindWord('table')) : null,
        ['button', 'text', 'computed'].map((k) => item(plain(k), kindWord(k))),
        ['lookup', 'list_lookup'].map(greyed)),
      fragmentNames().length ? h('h3', {}, t('fd.pal.fragments')) : null,
      fragmentNames().length ? h('ul', { class: 'fd-pal', id: 'fd-pal-fragments' }, fragmentNames().map((n) => item({ kind: 'fragment', use: n, name: n }, n))) : null);
  }

  // ---- the canvas --------------------------------------------------------------------------------------------------------
  function describe(c) {
    if (c.kind === 'fragment') {
      const f = fragmentOf(c.use);
      return t('fd.node.fragment', { name: c.use, n: f ? fragmentIds(f).length : 0 });
    }
    const b = c.bind;
    const bound = b ? (b.field || b.ref || b.group || b.children || b.param || b.same_key || '') : '';
    return [c.label, bound ? `(${bound})` : '', c.kind === 'button' ? `[${c.action || ''}]` : ''].filter(Boolean).join(' ');
  }

  function drawCanvas() {
    // a check that comes back redraws the outline: the control that has the focus keeps it
    const had = document.activeElement && tree.contains(document.activeElement) ? document.activeElement.getAttribute('data-control') : null;
    const placed = placeDiagnostics(diags, form.controls);
    const rows = outline(form.controls);
    const focusId = primary && rows.some((r) => r.control.id === primary) ? primary : (rows[0] && rows[0].control.id);
    const node = (c, level) => {
      const mine = placed.byControl.get(c.id) || [];
      const selected = sel.includes(c.id);
      const isContainer = CONTAINER_KINDS.includes(c.kind);
      return h('li', {
        role: 'treeitem', 'aria-level': level, 'aria-selected': selected ? 'true' : 'false', tabindex: c.id === focusId ? '0' : '-1',
        class: ['fd-node', selected ? 'fd-sel' : '', mine.length ? 'fd-bad' : ''].filter(Boolean).join(' '), 'data-control': c.id, 'data-kind': c.kind, 'data-parent': '',
        'aria-expanded': isContainer ? 'true' : null,
      },
      h('div', { class: 'fd-head', onpointerdown: (e) => startDrag(e, c, null), onclick: (e) => choose(c.id, e.shiftKey) },
        h('span', { class: 'fd-grip', 'aria-hidden': 'true' }, '::'),
        h('span', { class: 'fd-kind' }, kindWord(c.kind)),
        h('span', { class: 'fd-id' }, c.id),
        h('span', { class: 'fd-what' }, describe(c)),
        mine.length ? h('span', { class: 'tag warn fd-badge', 'aria-label': t('fd.diag.count', { n: mine.length }) }, String(mine.length)) : null),
      mine.map((d) => h('p', { class: 'fd-diag error', 'data-code': d.code }, d.message)),
      isContainer ? h('ul', { role: 'group', class: 'fd-kids' }, (c.controls || []).length ? c.controls.map((k) => node(k, level + 1)) : h('li', { class: 'fd-empty', role: 'none' }, t('fd.empty'))) : null);
    };
    mount(tree, form.controls.length ? form.controls.map((c) => node(c, 1)) : h('li', { class: 'fd-empty', role: 'none' }, t('fd.empty')));
    for (const li of tree.querySelectorAll('li[data-control]')) {
      const p = li.parentElement && li.parentElement.closest('li[data-control]');
      li.setAttribute('data-parent', p ? p.getAttribute('data-control') : '');
    }
    if (had) {
      const again = tree.querySelector(`li[data-control="${CSS.escape(had)}"]`);
      if (again) again.focus();
    }
  }

  function choose(id, extend) {
    if (extend && primary) {
      sel = runBetween(form.controls, primary, id);
      primary = id;
    } else {
      sel = [id];
      primary = id;
    }
    drawCanvas();
    drawProps();
    drawToolbar();
    focusSelected();
  }

  function focusSelected() {
    const el = (primary && tree.querySelector(`li[data-control="${CSS.escape(primary)}"]`)) || tree.querySelector('li[data-control]');
    if (el) el.focus();
  }

  // ---- dragging ----------------------------------------------------------------------------------------------------------
  let dragged = false;
  let drag = null;

  /** The controls as drawn: what dropAt needs to say where a drop lands. */
  function itemsDrawn() {
    return [...tree.querySelectorAll('li[data-control]')].map((li) => {
      const r = li.getBoundingClientRect();
      return { id: li.getAttribute('data-control'), kind: li.getAttribute('data-kind'), parentId: li.getAttribute('data-parent') || null, rect: { x: r.left, y: r.top, w: r.width, h: r.height } };
    });
  }

  function clearDropMarks() {
    for (const el of tree.querySelectorAll('.fd-drop-before, .fd-drop-after, .fd-drop-inside')) el.classList.remove('fd-drop-before', 'fd-drop-after', 'fd-drop-inside');
    tree.classList.remove('fd-drop-end');
  }

  /** What is being dragged is a palette item (`item.kind` with no `id`) or a control of the form (it has an id). */
  function startDrag(e, thing, label) {
    if (readOnly || e.button !== 0 || e.target.closest('button.greyed')) return;
    const isControl = Boolean(thing.id);
    drag = { thing, isControl, label, x: e.clientX, y: e.clientY, live: false, drop: null, pointer: e.pointerId };
    dragged = false;
    document.addEventListener('pointermove', onMove);
    document.addEventListener('pointerup', onUp);
    document.addEventListener('keydown', onDragKey);
  }

  function onMove(e) {
    if (!drag) return;
    if (!drag.live) {
      if (Math.abs(e.clientX - drag.x) + Math.abs(e.clientY - drag.y) < 5) return;
      drag.live = true;
      dragged = true;
      drag.ghost = h('div', { class: 'fd-ghost', 'aria-hidden': 'true' }, drag.isControl ? `${kindWord(drag.thing.kind)} ${drag.thing.id}` : drag.label);
      document.body.append(drag.ghost);
      tree.classList.add('fd-dragging');
    }
    drag.ghost.style.translate = [`${e.clientX + 12}px`, `${e.clientY + 12}px`].join(' ');
    clearDropMarks();
    const drop = dropAt(form.controls, itemsDrawn(), e.clientX, e.clientY, drag.thing.kind, drag.isControl ? drag.thing.id : null);
    drag.drop = drop;
    if (!drop) return;
    if (drop.where === 'end' || !drop.target) tree.classList.add('fd-drop-end');
    else tree.querySelector(`li[data-control="${CSS.escape(drop.target)}"]`)?.classList.add(`fd-drop-${drop.where}`);
  }

  function endDrag() {
    document.removeEventListener('pointermove', onMove);
    document.removeEventListener('pointerup', onUp);
    document.removeEventListener('keydown', onDragKey);
    if (drag && drag.ghost) drag.ghost.remove();
    clearDropMarks();
    tree.classList.remove('fd-dragging');
    drag = null;
    // a click that ends a drag must not also be a click (the palette adds on a click)
    setTimeout(() => { dragged = false; }, 0);
  }

  function onDragKey(e) {
    if (e.key === 'Escape') { e.preventDefault(); endDrag(); }
  }

  function onUp() {
    const d = drag;
    endDrag();
    if (!d || !d.live) return;
    if (!d.drop) return say(t('fd.status.cannot'), true);
    if (d.isControl) {
      const next = moveTo(form.controls, d.thing.id, d.drop.parentId, d.drop.index);
      if (commit(next, t('fd.did.move', { id: d.thing.id }), [d.thing.id])) say(t('fd.status.moved', { id: d.thing.id }));
    } else {
      const node = newControl(d.thing, allIds(form.controls), form.allow);
      const next = insertAt(form.controls, d.drop.parentId, d.drop.index, node);
      if (commit(next, t('fd.did.add', { what: `${kindWord(d.thing.kind)} ${node.id}` }), [node.id])) say(t('fd.status.added', { id: node.id }));
    }
    focusSelected();
  }

  // ---- the properties ----------------------------------------------------------------------------------------------------
  /** One labelled control of the panel. */
  const row = (id, label, el, hint) => h('div', { class: 'field' }, h('label', { for: id }, label), el, hint ? h('small', {}, hint) : null);
  let propError = null;

  function edit(id, patch, label) {
    commit(updateControl(form.controls, id, patch), label || t('fd.did.edit', { id }), sel);
  }

  /** Draws the panel again and puts the focus back on the box that had it (a change redraws the panel). */
  function drawProps() {
    const was = document.activeElement && propsBox.contains(document.activeElement) ? document.activeElement.id : '';
    drawPropsNow();
    if (was) {
      const el = propsBox.querySelector(`#${CSS.escape(was)}`);
      if (el) el.focus();
    }
  }

  function drawPropsNow() {
    const at = primary ? locate(form.controls, primary) : null;
    if (!at) return drawFormProps();
    const c = at.node;
    const dis = readOnly ? true : null;
    const idEl = h('input', { type: 'text', id: 'fd-p-id', value: c.id, autocomplete: 'off', spellcheck: 'false', disabled: dis, 'aria-invalid': 'false' });
    const idErr = h('p', { class: 'error', id: 'fd-p-id-error', role: 'alert' });
    const applyId = () => {
      const v = idEl.value.trim();
      if (v === c.id) { mount(idErr); return; }
      const bad = idProblem(v, form.controls, c.id);
      idEl.setAttribute('aria-invalid', bad ? 'true' : 'false');
      if (bad) { mount(idErr, t(bad)); return; }
      mount(idErr);
      const next = updateControl(form.controls, c.id, { id: v });
      sel = sel.map((x) => (x === c.id ? v : x));
      primary = v;
      commit(next, t('fd.did.rename', { id: c.id, to: v }), sel);
    };
    idEl.addEventListener('change', applyId);
    idEl.addEventListener('input', () => {
      const bad = idProblem(idEl.value.trim(), form.controls, c.id);
      idEl.setAttribute('aria-invalid', bad ? 'true' : 'false');
      mount(idErr, bad ? t(bad) : null);
    });
    idEl.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); applyId(); } });
    const text = (name, label, key) => {
      const el = h('input', { type: 'text', id: `fd-p-${name}`, value: c[key] || '', autocomplete: 'off', disabled: dis });
      el.addEventListener('change', () => edit(c.id, { [key]: el.value }));
      return row(`fd-p-${name}`, label, el);
    };
    const p = palette();
    const binds = c.kind === 'table' ? p.groups : [...p.fields, ...p.refs];
    const bindEl = binds.length && (c.kind === 'field' || c.kind === 'table') ? (() => {
      const cur = c.bind ? (c.bind.field || c.bind.ref || c.bind.group || '') : '';
      const sel2 = h('select', { id: 'fd-p-bind', disabled: dis }, binds.map((b) => h('option', { value: JSON.stringify(b.bind), selected: JSON.stringify(b.bind) === JSON.stringify(c.bind) ? true : null }, b.name)));
      if (!binds.some((b) => b.name.toLowerCase() === cur.toLowerCase())) sel2.prepend(h('option', { value: JSON.stringify(c.bind || {}), selected: true }, cur));
      sel2.addEventListener('change', () => { const b = binds.find((x) => JSON.stringify(x.bind) === sel2.value); if (b) edit(c.id, { bind: clone(b.bind), props: b.props ? { ...(c.props || {}), ...b.props } : c.props }); });
      return row('fd-p-bind', t('fd.p.bind'), sel2);
    })() : null;
    const a = c.anchor || {};
    const setAnchor = (patch) => edit(c.id, { anchor: normalizeAnchor({ ...a, ...patch }) });
    const num = (id, label, key) => {
      const el = h('select', { id, disabled: dis }, h('option', { value: '' }, t('fd.p.default')), [1, 2, 3, 4].map((n) => h('option', { value: String(n), selected: a[key] === n ? true : null }, t('fd.p.cols', { n }))));
      el.addEventListener('change', () => setAnchor({ [key]: el.value === '' ? undefined : Number(el.value) }));
      return row(id, label, el);
    };
    const phone = h('select', { id: 'fd-p-phone', disabled: dis }, ['full', 'hide'].map((v) => h('option', { value: v, selected: (a.phone || 'full') === v ? true : null }, t(`fd.p.phone.${v}`))));
    phone.addEventListener('change', () => setAnchor({ phone: phone.value }));
    const grow = h('input', { type: 'checkbox', id: 'fd-p-grow', checked: a.grow === true, disabled: dis });
    grow.addEventListener('change', () => setAnchor({ grow: grow.checked }));
    const action = c.kind === 'button' ? (() => {
      const opts = allowedActions(form.allow);
      const el = h('select', { id: 'fd-p-action', disabled: dis }, (opts.includes(c.action) ? opts : [c.action, ...opts]).filter(Boolean).map((v) => h('option', { value: v, selected: c.action === v ? true : null }, t(`frm.btn.${v}`))));
      el.addEventListener('change', () => edit(c.id, { action: el.value }));
      return row('fd-p-action', t('fd.p.action'), el, opts.length < ACTIONS.length ? t('fd.p.action_note') : null);
    })() : null;
    const count = c.kind === 'columns' ? (() => {
      const el = h('select', { id: 'fd-p-count', disabled: dis }, [2, 3, 4].map((n) => h('option', { value: String(n), selected: (c.count || 2) === n ? true : null }, String(n))));
      el.addEventListener('change', () => edit(c.id, { count: Number(el.value) }));
      return row('fd-p-count', t('fd.p.count'), el);
    })() : null;
    const ro = c.kind === 'field' ? (() => {
      const el = h('input', { type: 'checkbox', id: 'fd-p-readonly', checked: Boolean(c.props && c.props.readonly), disabled: dis });
      el.addEventListener('change', () => {
        const props = { ...(c.props || {}) };
        if (el.checked) props.readonly = true; else delete props.readonly;
        edit(c.id, { props: Object.keys(props).length ? props : undefined });
      });
      return h('div', { class: 'field fd-check' }, el, h('label', { for: 'fd-p-readonly' }, t('fd.p.readonly')));
    })() : null;
    const frag = c.kind === 'fragment' ? (() => {
      const f = fragmentOf(c.use);
      return h('div', { class: 'field' }, h('p', {}, t('fd.p.use', { name: c.use })), f ? h('p', { class: 'crumbs' }, t('fd.p.brings', { ids: fragmentIds(f).join(t('sep.comma')) })) : null);
    })() : null;
    const rich = ['field', 'table', 'section', 'tab', 'tabs', 'button', 'text', 'computed', 'columns'].includes(c.kind);
    mount(propsBox,
      h('h2', {}, t('fd.p.heading', { id: c.id })),
      readOnly ? h('p', { class: 'crumbs' }, t('fd.read_only')) : null,
      row('fd-p-id', t('fd.p.id'), idEl), idErr,
      frag,
      rich ? text('label', t('fd.p.label'), 'label') : null,
      rich ? text('help', t('fd.p.help'), 'help') : null,
      bindEl, ro, action, count,
      c.kind !== 'fragment' ? h('fieldset', { class: 'fd-anchor' }, h('legend', {}, t('fd.p.anchor')),
        row('fd-p-phone', t('fd.p.phone'), phone), num('fd-p-tablet', t('fd.p.tablet'), 'tablet'), num('fd-p-desktop', t('fd.p.desktop'), 'desktop'),
        h('div', { class: 'field fd-check' }, grow, h('label', { for: 'fd-p-grow' }, t('fd.p.grow')))) : null,
      h('details', { class: 'fd-events' }, h('summary', {}, t('fd.p.events')), h('p', { class: 'crumbs', id: 'fd-events-hint' }, t('fd.hint.events'))),
      h('p', {}, button(t('fd.form_props'), () => { sel = []; primary = null; drawCanvas(); drawProps(); drawToolbar(); }, { id: 'fd-form-props-open', class: 'small' })));
  }

  function drawFormProps() {
    const dis = readOnly ? true : null;
    const title = h('input', { type: 'text', id: 'fd-f-title', value: form.title || '', autocomplete: 'off', disabled: dis });
    title.addEventListener('change', () => {
      const next = { ...form };
      if (title.value) next.title = title.value; else delete next.title;
      frame(next);
      history.push(JSON.stringify(form), t('fd.did.form'));
      afterChange();
    });
    const allow = new Set(form.allow || ['read']);
    const boxes = ['read', 'create', 'update', 'delete'].map((w) => {
      const el = h('input', { type: 'checkbox', id: `fd-f-allow-${w}`, checked: allow.has(w), disabled: w === 'read' || readOnly ? true : null });
      el.addEventListener('change', () => {
        const now = new Set(form.allow || ['read']);
        now.add('read');
        if (el.checked) now.add(w); else now.delete(w);
        const next = { ...form, allow: ['read', 'create', 'update', 'delete'].filter((x) => now.has(x)) };
        if (next.allow.length === 1) delete next.allow;
        frame(next);
        history.push(JSON.stringify(form), t('fd.did.form'));
        afterChange();
      });
      return h('div', { class: 'field fd-check' }, el, h('label', { for: `fd-f-allow-${w}` }, t(`fd.allow.${w}`)));
    });
    mount(propsBox,
      h('h2', {}, t('fd.p.form')),
      converted === 'sections' ? h('p', { class: 'crumbs', id: 'fd-converted' }, t('fd.convert.note')) : null,
      converted === 'new' ? h('p', { class: 'crumbs', id: 'fd-converted' }, t('fd.convert.new', { file: String(form.file) })) : null,
      row('fd-f-title', t('fd.p.title'), title),
      h('fieldset', {}, h('legend', {}, t('fd.p.allow')), boxes, h('p', { class: 'crumbs' }, t('fd.p.allow_note'))),
      h('p', { class: 'crumbs' }, t('fd.sel.none')));
  }

  // ---- the toolbar -------------------------------------------------------------------------------------------------------
  // the toolbar's buttons are made once and only switched on and off, so the focus stays where it is
  const tb = {};
  const mk = (key, label, fn, props) => { tb[key] = button(label, fn, props); return tb[key]; };
  function drawToolbar() {
    if (!tb.undo) {
      mount(toolbar,
        mk('undo', t('fd.undo'), undo, { id: 'fd-undo' }),
        mk('redo', t('fd.redo'), redo, { id: 'fd-redo' }),
        mk('copy', t('fd.duplicate'), copySelected, { id: 'fd-copy' }),
        mk('remove', t('fd.remove'), removeSelected, { id: 'fd-remove', class: 'danger' }),
        mk('fragment', t('fd.make_fragment'), openFragmentDialog, { id: 'fd-make-fragment' }),
        mk('save', t('fd.save'), save, { id: 'fd-save', class: 'primary' }),
        h('span', { class: 'fd-group', role: 'group', 'aria-label': t('fd.width_aria') }, WIDTHS.map((w) => mk(`w-${w}`, t(`fd.width.${w}`), () => { width = w; drawPreview(); drawToolbar(); }, { class: 'small', 'data-width': w }))),
        h('span', { class: 'fd-group', role: 'group', 'aria-label': t('fd.scheme_aria') }, SCHEMES.map((s) => mk(`s-${s}`, t(`fd.scheme.${s}`), () => { scheme = s; drawPreview(); drawToolbar(); }, { class: 'small', 'data-scheme': s }))));
    }
    const off = (v) => Boolean(v || readOnly);
    tb.undo.disabled = off(!history.canUndo);
    tb.redo.disabled = off(!history.canRedo);
    if (history.canUndo) tb.undo.setAttribute('title', t('fd.undo_what', { what: history.undoLabel })); else tb.undo.removeAttribute('title');
    if (history.canRedo) tb.redo.setAttribute('title', t('fd.redo_what', { what: history.redoLabel })); else tb.redo.removeAttribute('title');
    tb.copy.disabled = off(!primary);
    tb.remove.disabled = off(!sel.length);
    tb.fragment.disabled = off(!sel.length);
    tb.save.disabled = off(saving);
    for (const w of WIDTHS) tb[`w-${w}`].setAttribute('aria-pressed', width === w ? 'true' : 'false');
    for (const s of SCHEMES) tb[`s-${s}`].setAttribute('aria-pressed', scheme === s ? 'true' : 'false');
  }

  // ---- a fragment from a selection ---------------------------------------------------------------------------------------
  const fragmentDialog = h('div', { id: 'fd-fragment-dialog', class: 'card', hidden: true, role: 'group', 'aria-labelledby': 'fd-fragment-title' });

  function openFragmentDialog() {
    const name = h('input', { type: 'text', id: 'fd-fragment-name', autocomplete: 'off', spellcheck: 'false', 'aria-describedby': 'fd-fragment-error' });
    const err = h('p', { class: 'error', id: 'fd-fragment-error', role: 'alert' });
    const make = () => {
      const n = name.value.trim();
      if (fragmentNames().includes(n)) return mount(err, t('fd.frag.exists'));
      const r = makeFragment(form.controls, sel, n, null);
      if (r.problem) return mount(err, t(r.problem));
      work.set(fragmentPath(n), formText(r.fragment));
      commit(r.controls, t('fd.did.fragment', { name: n }), [r.placementId]);
      fragmentDialog.hidden = true;
      say(t('fd.frag.made', { name: n }));
      focusSelected();
    };
    mount(fragmentDialog,
      h('h2', { id: 'fd-fragment-title' }, t('fd.make_fragment')),
      h('p', { class: 'crumbs' }, t('fd.frag.selected', { ids: sel.join(t('sep.comma')) })),
      row('fd-fragment-name', t('fd.frag.name'), name), err,
      h('div', { class: 'toolbar' }, button(t('fd.frag.make'), make, { id: 'fd-fragment-make', class: 'primary' }), button(t('confirm.cancel'), () => { fragmentDialog.hidden = true; focusSelected(); }, { id: 'fd-fragment-cancel' })));
    name.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); make(); } if (e.key === 'Escape') { fragmentDialog.hidden = true; focusSelected(); } });
    fragmentDialog.hidden = false;
    name.focus();
  }

  // ---- the server: check, diff, save -------------------------------------------------------------------------------------
  function workFiles() {
    const files = new Map(work);
    files.set(formPath(formName), formText(form));
    return files;
  }

  function scheduleCheck() {
    clearTimeout(checkTimer);
    checkTimer = setTimeout(runChecks, 400);
  }

  async function runChecks() {
    const seq = ++checkSeq;
    const files = workFiles();
    const bundle = bundleOf(live, files);
    const [chk, df] = await Promise.all([
      call('POST', dbPath(db, '/check'), { kind: 'project', programs: bundle.programs, files: bundle.files, resolve: true }),
      call('POST', dbPath(db, '/project/diff'), { files: Object.fromEntries(changedPaths(live, files).filter((p) => p.startsWith('forms/') || p.startsWith('fragments/')).map((p) => [p, files.get(p)])) }),
    ]);
    if (seq !== checkSeq) return;
    if (chk.ok) {
      diags = chk.data.diagnostics || [];
      const mine = (chk.data.forms || []).find((f) => f.name === formName);
      if (mine) resolved = mine;
      else if (chk.data.ok) resolved = null;
    } else say(problemText(chk), true);
    serverDiff = df.ok ? df.data.files : null;
    drawCanvas();
    drawDiags();
    drawDiff();
    drawPreview();
    status.setAttribute('data-checked', String(seq));
    if (chk.ok) say(diags.some((d) => d.severity === 'error') ? t('fd.status.problems', { n: diags.filter((d) => d.severity === 'error').length }) : t('fd.status.clean'), diags.some((d) => d.severity === 'error'));
  }

  async function save() {
    if (saving) return;
    saving = true;
    drawToolbar();
    const bundle = bundleOf(live, workFiles());
    const r = await call('POST', dbPath(db, '/deployments'), { programs: bundle.programs, files: bundle.files });
    saving = false;
    if (r.ok) {
      diags = r.data.diagnostics || [];
      savedState = history.current;
      say(t('fd.status.saved', { version: r.data.version }));
      status.setAttribute('data-saved', String(r.data.version));
    } else {
      diags = (r.data && r.data.diagnostics) || [];
      say(diags.length ? t('fd.status.refused', { n: diags.filter((d) => d.severity === 'error').length }) : problemText(r), true);
    }
    drawCanvas();
    drawDiags();
    drawToolbar();
  }

  // ---- the diff, the problems, the preview ----------------------------------------------------------------------------------
  function drawDiff() {
    const files = workFiles();
    const paths = changedPaths(live, files);
    if (!paths.length) return mount(diffBox, h('h2', {}, t('fd.diff')), h('p', { id: 'fd-diff-none' }, t('fd.diff.none')));
    const list = (label, ids) => (ids && ids.length ? h('p', {}, t(label, { ids: ids.join(t('sep.comma')) })) : null);
    mount(diffBox,
      h('h2', {}, t('fd.diff')),
      resolved ? h('details', { class: 'fd-json', id: 'fd-resolved' }, h('summary', {}, t('fd.diff.resolved')), h('pre', { class: 'fd-lines' }, JSON.stringify(resolved.controls || [], null, 2))) : null,
      h('ul', { class: 'fd-diff-files', id: 'fd-diff-files' }, paths.map((p) => {
        const e = serverDiff && serverDiff[p];
        const was = liveText(p);
        const c = diffCounts(e);
        return h('li', { 'data-path': p },
          h('strong', {}, p),
          was === undefined ? h('span', { class: 'tag' }, t('fd.diff.new_file')) : null,
          e ? h('span', { class: 'fd-counts' }, t('fd.diff.counts', c)) : null,
          e && !isUnchanged(e) ? [list('fd.diff.added', e.added), list('fd.diff.removed', e.removed), list('fd.diff.changed', e.changed)] : null,
          h('details', { class: 'fd-json' }, h('summary', {}, t('fd.diff.json')), jsonDiff(was === undefined ? '' : was, files.get(p))));
      })));
  }

  function jsonDiff(was, now) {
    const ops = hunks(lineDiff(was === '' ? [] : prettyLines(was), prettyLines(now)), 2);
    return h('pre', { class: 'fd-lines' }, ops.map((o) => (o.op === 'gap'
      ? h('span', { class: 'fd-line gap' }, t('fd.diff.gap', { n: o.skipped }), '\n')
      : h('span', { class: `fd-line ${o.op}`, 'data-op': o.op }, `${o.op === 'add' ? '+ ' : o.op === 'del' ? '- ' : '  '}${o.text}\n`))));
  }

  function drawDiags() {
    const placed = placeDiagnostics(diags, form.controls);
    const line = (d) => h('li', { 'data-code': d.code, 'data-control': d.control || null },
      d.control ? h('a', { href: '#', onclick: (e) => { e.preventDefault(); const id = locate(form.controls, d.control) ? d.control : String(d.control).split('__')[0]; if (locate(form.controls, id)) choose(id, false); } }, d.control) : h('span', {}, d.file),
      ' ', d.message, d.fix ? h('small', {}, ` ${d.fix}`) : null);
    mount(diagBox,
      h('h2', {}, t('fd.diags')),
      diags.length ? h('ul', { id: 'fd-diag-list' }, [...placed.byControl.values()].flat().map(line), placed.others.map(line)) : h('p', { id: 'fd-diag-none' }, t('fd.diag.none')));
  }

  function previewHost(form2, values) {
    return {
      field: (f) => {
        const v = values[f.key];
        const shown = Array.isArray(v) ? v.join(t('sep.comma')) : String(v ?? '');
        return h('div', { class: 'field', 'data-field': f.key },
          h('label', {}, f.label || f.name),
          f.type === 'boolean' ? h('input', { type: 'checkbox', disabled: true, checked: shown === '1' }) : h('input', { type: 'text', value: shown, disabled: true, 'aria-label': f.label || f.name }),
          f.help ? h('small', {}, f.help) : null);
      },
      group: (item) => {
        const lines = groupLines(form2, item.name, values);
        return h('fieldset', { class: 'fld', 'data-group': item.name }, h('legend', {}, item.name),
          h('table', {}, h('thead', {}, h('tr', {}, item.fields.map((m) => h('th', {}, m.label || m.name)))),
            h('tbody', {}, (lines.length ? lines : [{}]).map((ln) => h('tr', {}, item.fields.map((m) => h('td', {}, String(ln[m.key] ?? ''))))))));
      },
      action: () => () => {},
    };
  }

  function drawPreview() {
    if (!resolved) return mount(previewBox, h('h2', {}, t('fd.preview')), h('p', { id: 'fd-preview-none' }, t('fd.preview.none')));
    const values = sampleValues(resolved, sample, (f) => isSensitive(f, fileOf(), catalog));
    const frameEl = h('div', { class: previewClasses(width, scheme), id: 'fd-preview', 'data-width': width, 'data-scheme': scheme, 'aria-label': t('fd.preview') },
      h('div', { class: 'ctl-grid ctl-root' }, resolved.controls ? renderControls(resolved, previewHost(resolved, values)) : null));
    frameEl.addEventListener('click', (e) => {
      const el = e.target.closest && e.target.closest('[data-control]');
      const id = el && el.getAttribute('data-control');
      if (id && locate(form.controls, id)) choose(id, false);
    });
    mount(previewBox, h('h2', {}, t('fd.preview')), diags.some((d) => d.severity === 'error') ? h('p', { class: 'crumbs', id: 'fd-preview-stale' }, t('fd.preview.stale')) : null, frameEl);
  }

  // ---- keys ----------------------------------------------------------------------------------------------------------------
  const root = h('div', { id: 'designer', class: 'fd', 'data-form': formName });
  root.addEventListener('keydown', (e) => {
    if (readOnly) return;
    const editing = Boolean(e.target.closest && e.target.closest('input, select, textarea'));
    const k = keyAction(e, editing);
    if (!k) return;
    if (e.target.closest && e.target.closest('#fd-fragment-dialog')) return;
    // only undo and redo work from anywhere in the designer; the rest belong to the outline, so a button still takes Enter
    if (!['undo', 'redo'].includes(k.act) && !tree.contains(e.target)) return;
    e.preventDefault();
    switch (k.act) {
      case 'undo': return undo();
      case 'redo': return redo();
      case 'duplicate': return copySelected();
      case 'move': return moveSelected(k.dir);
      case 'remove': return removeSelected();
      case 'properties': { const el = propsBox.querySelector('input, select'); if (el) el.focus(); return undefined; }
      case 'walk': {
        const id = walkTo(form.controls, primary, k.dir);
        if (id) { sel = [id]; primary = id; drawCanvas(); drawProps(); drawToolbar(); focusSelected(); }
        return undefined;
      }
      case 'extend': {
        const id = walkTo(form.controls, primary, k.dir < 0 ? 'previous' : 'next');
        if (id) { const anchor = sel[0] || primary; sel = runBetween(form.controls, anchor, id); primary = id; drawCanvas(); drawProps(); drawToolbar(); focusSelected(); }
        return undefined;
      }
      default: return undefined;
    }
  });

  function drawAll() {
    drawPalette();
    drawCanvas();
    drawProps();
    drawToolbar();
    drawDiff();
    drawDiags();
    drawPreview();
    root.setAttribute('data-count', String(outline(form.controls).length));
    root.setAttribute('data-undo', String(history.canUndo));
  }

  mount(main,
    h('nav', { 'aria-label': t('crumbs.label'), class: 'crumbs' }, h('a', { href: '#/' }, t('nav.databases')), ' / ', h('a', { href: `#/db/${enc(db)}` }, db), ' / ', h('a', { href: `#/db/${enc(db)}/project` }, t('prj.link')), ' / ', t('fd.crumb')),
    h('h1', {}, t('fd.title', { name: formName })),
    h('p', {}, t('fd.intro')),
    h('p', { class: 'crumbs' }, t('fd.keys')),
    root);
  mount(root, status, toolbar, fragmentDialog,
    h('div', { class: 'fd-layout' }, paletteBox,
      h('section', { class: 'card fd-canvas', 'aria-labelledby': 'fd-canvas-title' }, h('h2', { id: 'fd-canvas-title' }, t('fd.canvas')), tree), propsBox),
    h('div', { class: 'fd-lower' }, diffBox, diagBox), h('section', { class: 'card' }, previewBox));
  drawAll();
  // a sample record of the file, masked as everywhere (the records route masks; a masked field is never shown either way)
  const rs = await call('GET', dbPath(db, `/files/${enc(String(form.file))}/records?page_size=1`));
  sample = rs.ok && rs.data.items && rs.data.items.length ? rs.data.items[0] : null;
  await runChecks();
  main.focus();
}
