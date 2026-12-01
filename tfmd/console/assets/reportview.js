// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// A report of the project (report/1) as a page: the values it asks for, then the server's own PDF of the
// run shown in PDF.js (the vendored library, `useWasm: false`, its worker a file of this origin: nothing the
// console's content security policy does not already allow).  What is previewed is the file that prints - no
// second rendering.  Print opens the browser's print box with those pages; Print on a server printer sends
// the same report to a printer the database names (the server runs it again under the caller's grants and
// audits the print); Download saves the PDF.  A developer reaches a report at #/db/D/reports/NAME, a person
// through an app's menu at #/db/D/apps/A/rep/NAME - the same page, the same routes under the same rights.

import { setFlags, useTable } from './actionui.js';
import { BASE, call, listAll, session } from './api.js';
import { announce, button, enc, errorBox, h, input, mount, problemText } from './dom.js';
import { t } from './i18n.js';
import { REPORTVIEW } from './tables.js';
import { controlOf, paramsOf, pdfName, printBody, reportBase, runBody, startValue, stepZoom } from './reportviewlib.js';

/** PDF.js, loaded when a report is first shown (it is large: only this page needs it). */
let pdfjsPromise = null;
function loadPdfjs() {
  if (!pdfjsPromise) {
    pdfjsPromise = import('/vendor/pdf.js').then((lib) => {
      lib.GlobalWorkerOptions.workerSrc = '/vendor/pdf.worker.js';
      return lib;
    });
  }
  return pdfjsPromise;
}

/** The reports of the live deployment (a developer's list). */
export async function reportListPage(main, db) {
  const r = await listAll(`/dbs/${enc(db)}/reports`);
  if (!r.ok) return mount(main, errorBox(problemText(r)));
  mount(main,
    h('nav', { 'aria-label': t('crumbs.label'), class: 'crumbs' }, h('a', { href: '#/' }, t('nav.databases')), ' / ', h('a', { href: `#/db/${enc(db)}` }, db), ' / ', t('rv.crumb')),
    h('h1', {}, t('rv.list.title')),
    r.data.items.length === 0
      ? h('p', { id: 'no-reports' }, t('rv.list.none'))
      : h('ul', { class: 'cards', id: 'report-list' }, r.data.items.map((x) => h('li', {},
        h('a', { href: `#/db/${enc(db)}/reports/${enc(x.name)}`, class: 'card-link', 'data-report': x.name },
          h('strong', {}, x.title || x.name), h('span', { class: 'tag' }, x.name),
          x.params.length ? h('small', {}, t('rv.list.params', { names: x.params.map((p) => p.label || p.name).join(t('sep.comma')) })) : null)))));
  main.focus();
}

/** One report: its values, its pages, and the ways out (print, print on a server printer, download). */
export async function reportViewPage(main, db, name, app) {
  const base = reportBase(db, name, app);
  const [meta, pr] = await Promise.all([call('GET', base), listAll(`/dbs/${enc(db)}/printers`)]);
  if (!meta.ok) return mount(main, errorBox(problemText(meta)));
  const decls = meta.data.params || [];
  const title = meta.data.title || meta.data.label || name;
  const printers = pr.ok && pr.data.enabled ? pr.data.items : [];
  const values = {};
  for (const d of decls) values[d.name] = startValue(d);
  let pdfBytes = null;
  let pdfDoc = null;
  let zoom = 1;
  let running = 0;
  const back = app ? `#/db/${enc(db)}/apps/${enc(app)}` : `#/db/${enc(db)}/reports`;

  const status = h('div', { id: 'rv-status', role: 'status' });
  const info = h('p', { id: 'rv-info' });
  const pages = h('div', { id: 'rv-pages', class: 'rv-pages' });
  const zoomLabel = h('span', { id: 'rv-zoom' });
  const sent = h('div', { id: 'rv-sent', role: 'status' });

  const controls = decls.map((d) => {
    const c = controlOf(d.type);
    const id = `rv-p-${d.name}`;
    const label = d.label || d.name;
    if (c.tag === 'checkbox') {
      const box = h('input', { type: 'checkbox', checked: values[d.name], onchange: (e) => { values[d.name] = e.target.checked; } });
      box.id = id;
      return h('div', { class: 'field', 'data-param': d.name }, h('label', { for: id }, label), box);
    }
    const box = input({ type: c.tag, inputmode: c.mode === 'text' ? null : c.mode, value: values[d.name], oninput: (e) => { values[d.name] = e.target.value; } });
    box.id = id;
    return h('div', { class: 'field', 'data-param': d.name }, h('label', { for: id }, label), box);
  });

  const printerSel = h('select', { id: 'rv-printer', 'aria-label': t('rv.printer') }, printers.map((p) => h('option', { value: p.name }, p.name)));
  const copies = input({ id: 'rv-copies', type: 'number', min: '1', max: '9999', value: '1', 'aria-label': t('rv.copies') });
  const duplex = h('input', { type: 'checkbox', id: 'rv-duplex' });

  function flags() {
    setFlags({ hasPdf: Boolean(pdfDoc), canServerPrint: Boolean(pdfDoc) && printers.length > 0 });
  }

  /** Draws every page of the PDF as a canvas, sharp enough to print. */
  async function paint() {
    const mine = ++running;
    const sharp = Math.max(window.devicePixelRatio || 1, 2);
    const total = pdfDoc.numPages;
    const canvases = [];
    for (let i = 1; i <= total; i += 1) {
      const page = await pdfDoc.getPage(i);
      if (mine !== running) return;
      const css = page.getViewport({ scale: (zoom * 96) / 72 });
      const view = page.getViewport({ scale: (zoom * 96 * sharp) / 72 });
      const canvas = h('canvas', { class: 'rv-page', role: 'img', 'aria-label': t('rv.page_label', { n: i, total }) });
      canvas.width = Math.floor(view.width);
      canvas.height = Math.floor(view.height);
      canvas.style.width = `${Math.floor(css.width)}px`;
      canvas.style.height = `${Math.floor(css.height)}px`;
      await page.render({ canvasContext: canvas.getContext('2d'), canvas, viewport: view }).promise;
      if (mine !== running) return;
      canvases.push(canvas);
    }
    mount(pages, canvases);
    mount(zoomLabel, t('rv.zoom', { percent: Math.round(zoom * 100) }));
  }

  async function show() {
    const { params, missing } = paramsOf(decls, values);
    if (missing.length) return mount(status, errorBox(t('rv.required', { name: missing[0] })));
    mount(status, t('rv.working'));
    mount(sent);
    let res;
    try {
      res = await fetch(`${BASE}${base}/run`, { method: 'POST', credentials: 'same-origin', headers: { 'Content-Type': 'application/json', 'X-CSRF-Token': session.csrf }, body: JSON.stringify(runBody('pdf', params)) });
    } catch (e) {
      return mount(status, errorBox(t('rv.failed', { why: t('error.request_failed') })));
    }
    if (!res.ok) {
      let data = {};
      try { data = await res.json(); } catch (e) { data = {}; }
      return mount(status, errorBox(t('rv.failed', { why: problemText({ ok: false, status: res.status, data }) })));
    }
    pdfBytes = new Uint8Array(await res.arrayBuffer());
    const records = Number.parseInt(res.headers.get('X-Report-Records') || '0', 10) || 0;
    const notes = res.headers.get('X-Report-Notes');
    try {
      const lib = await loadPdfjs();
      pdfDoc = await lib.getDocument({ data: pdfBytes.slice(), useWasm: false }).promise;
      await paint();
    } catch (e) {
      pdfDoc = null;
      flags();
      return mount(status, errorBox(t('rv.draw_failed', { why: String(e && e.message ? e.message : e) })));
    }
    mount(status);
    mount(info, t('rv.records', { n: records }), t('sep.comma'), t('rv.pages', { n: pdfDoc.numPages }), notes ? ` ${t('rv.notes', { notes })}` : null);
    flags();
    announce(t('rv.pages', { n: pdfDoc.numPages }));
  }

  async function zoomBy(dir) {
    if (!pdfDoc) return;
    zoom = stepZoom(zoom, dir);
    await paint();
  }

  function download() {
    if (!pdfBytes) return;
    const url = URL.createObjectURL(new Blob([pdfBytes], { type: 'application/pdf' }));
    const a = h('a', { href: url, download: pdfName(name) });
    document.body.append(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 5000);
  }

  async function printOnServer() {
    if (!pdfDoc || printers.length === 0) return;
    const { params, missing } = paramsOf(decls, values);
    if (missing.length) return mount(sent, errorBox(t('rv.required', { name: missing[0] })));
    mount(sent, t('rv.printing'));
    const r = await call('POST', `${base}/print`, printBody(printerSel.value, copies.value, duplex.checked, params));
    if (!r.ok) return mount(sent, errorBox(t('rv.print_failed', { why: problemText(r) })));
    mount(sent, h('p', { class: 'ok', id: 'rv-printed' }, t('rv.printed', { printer: r.data.printer, job: r.data.job, state: r.data.detail })));
    announce(t('rv.printed', { printer: r.data.printer, job: r.data.job, state: r.data.detail }));
  }

  const serverBox = printers.length
    ? h('div', { class: 'card', id: 'rv-server' }, h('h2', {}, t('rv.print_box')),
      h('div', { class: 'field' }, h('label', { for: 'rv-printer' }, t('rv.printer')), printerSel),
      h('div', { class: 'field' }, h('label', { for: 'rv-copies' }, t('rv.copies')), copies),
      h('div', { class: 'field' }, h('label', { for: 'rv-duplex' }, t('rv.duplex')), duplex),
      button(t('rv.print_server'), printOnServer, { id: 'rv-print-server' }), sent)
    : h('p', { id: 'rv-no-printers' }, t('rv.no_printers'));

  mount(main,
    h('nav', { 'aria-label': t('crumbs.label'), class: 'crumbs' },
      h('a', { href: '#/' }, t('nav.databases')), ' / ', h('a', { href: `#/db/${enc(db)}` }, db), ' / ', h('a', { href: back }, app || t('rv.crumb')), ' / ', title),
    h('h1', {}, title),
    h('form', { class: 'card', id: 'rv-form', onsubmit: (e) => { e.preventDefault(); show(); } },
      h('h2', {}, t('rv.params')),
      controls.length ? controls : h('p', {}, t('rv.no_params')),
      h('button', { type: 'submit', class: 'primary', id: 'rv-show' }, t('rv.show'))),
    status,
    h('div', { class: 'toolbar rv-tools' },
      button(t('action.reportview.print.label'), () => window.print(), { id: 'rv-print' }),
      button(t('action.reportview.download.label'), download, { id: 'rv-download' }),
      button(t('action.reportview.zoom.out.label'), () => zoomBy(-1), { id: 'rv-zoom-out' }),
      button(t('action.reportview.zoom.in.label'), () => zoomBy(1), { id: 'rv-zoom-in' }),
      zoomLabel),
    info, pages, serverBox);
  useTable(REPORTVIEW, {
    show,
    print: () => window.print(),
    'print.server': () => printerSel.focus(),
    download,
    'zoom.in': () => zoomBy(1),
    'zoom.out': () => zoomBy(-1),
    back: () => { location.hash = back; },
    home: () => { location.hash = '#/'; },
  }, { hasPdf: false, canServerPrint: false });
  main.focus();
}
