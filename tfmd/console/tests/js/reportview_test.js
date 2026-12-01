// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The report page's pure half: the routes of a report, the values it asks for as the API wants them, zoom, the file name.

import { assert, assertEquals } from './assert.js';
import { ZOOMS, controlOf, paramsOf, pdfName, printBody, reportBase, runBody, startValue, stepZoom } from '../../assets/reportviewlib.js';

Deno.test('a report is reached at the developer routes or at its app\'s routes, names encoded', () => {
  assertEquals(reportBase('shop', 'orders'), '/dbs/shop/reports/orders');
  assertEquals(reportBase('shop', 'orders', 'sales'), '/dbs/shop/apps/sales/reports/orders');
  assertEquals(reportBase('a b', 'x/y', 'c?'), '/dbs/a%20b/apps/c%3F/reports/x%2Fy');
});

Deno.test('the values a report asks for go as typed, an empty one is left to the server\'s default, a required one is missing', () => {
  const decls = [
    { name: 'min', type: 'number', required: false, default: 0 },
    { name: 'from', type: 'date', required: true, default: null },
    { name: 'paid', type: 'boolean', required: false, default: false },
    { name: 'who', type: 'text', required: true, default: 'me' },
  ];
  assertEquals(paramsOf(decls, { min: ' 12.50 ', from: '2026-04-01', paid: true, who: '' }), { params: { min: '12.50', from: '2026-04-01', paid: true }, missing: [] });
  assertEquals(paramsOf(decls, { min: '', from: '', paid: false, who: 'x' }), { params: { paid: false, who: 'x' }, missing: ['from'] });
  assertEquals(startValue(decls[0]), '0');
  assertEquals(startValue(decls[2]), false);
  assertEquals(startValue({ name: 'a', type: 'text', default: null }), '');
});

Deno.test('a parameter gets the control of its type', () => {
  assertEquals(controlOf('boolean'), { tag: 'checkbox' });
  assertEquals(controlOf('date'), { tag: 'date' });
  assertEquals(controlOf('integer'), { tag: 'text', mode: 'numeric' });
  assertEquals(controlOf('number'), { tag: 'text', mode: 'decimal' });
  assertEquals(controlOf('text'), { tag: 'text', mode: 'text' });
});

Deno.test('the bodies of a run and a print', () => {
  assertEquals(runBody('pdf', { a: '1' }), { format: 'pdf', params: { a: '1' } });
  assertEquals(printBody('office', '2', true, {}), { printer: 'office', copies: 2, duplex: true, params: {} });
  assertEquals(printBody('office', 'x', false, {}).copies, 1);
  assertEquals(printBody('office', '99999', false, {}).copies, 9999);
});

Deno.test('zoom steps through the list and stops at its ends', () => {
  assertEquals(stepZoom(1, 1), 1.25);
  assertEquals(stepZoom(1, -1), 0.75);
  assertEquals(stepZoom(ZOOMS[0], -1), ZOOMS[0]);
  assertEquals(stepZoom(ZOOMS[ZOOMS.length - 1], 1), ZOOMS[ZOOMS.length - 1]);
  assert(ZOOMS.includes(stepZoom(1.1, 1)));
});

Deno.test('a download is named after the report', () => {
  assertEquals(pdfName('Orders'), 'orders.pdf');
  assertEquals(pdfName('a b/c'), 'a-b-c.pdf');
  assertEquals(pdfName(''), 'report.pdf');
});
