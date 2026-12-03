// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The pure half of the Project page: the rows of the tree that show, what each key does to the row that has the focus, the field a row
// asks "where is it used" of, the way to a node a link names, and which nodes have a page of their own.

import { assertEquals } from './assert.js';
import { buildRows, fieldSpec, keyStep, pageOf, wayTo } from '../../assets/projectlib.js';

const TREE = [
  { kind: 'files', name: 'files', open: '#/db/main/project', children: [
    { kind: 'file', name: 'ORDERS', open: '#/db/main/f/ORDERS', children: [
      { kind: 'field', name: 'STATUS', open: '#/db/main/model' },
      { kind: 'ref', name: 'CUSTOMER', open: '#/db/main/model', target: 'CUSTOMERS' },
    ] },
    { kind: 'file', name: 'CUSTOMERS', open: '#/db/main/f/CUSTOMERS', children: [{ kind: 'field', name: 'NAME', open: '#/db/main/model' }] },
  ] },
  { kind: 'forms', name: 'forms', open: '#/db/main/project', children: [
    { kind: 'form', name: 'orders', open: '#/db/main/apps/shop/f/orders', children: [
      { kind: 'control', name: 'main', open: '#/db/main/apps/shop/f/orders', children: [{ kind: 'control', name: 'status', open: '#/db/main/apps/shop/f/orders' }] },
    ] },
  ] },
  { kind: 'jobs', name: 'jobs', open: '#/db/main/project', children: [] },
];

const keys = (rows) => rows.map((r) => r.key);

Deno.test('only the first level and the children of what is open show', () => {
  assertEquals(keys(buildRows(TREE, new Set())), ['0', '1', '2']);
  assertEquals(keys(buildRows(TREE, new Set(['0']))), ['0', '0.0', '0.1', '1', '2']);
  const rows = buildRows(TREE, new Set(['0', '0.0']));
  assertEquals(keys(rows), ['0', '0.0', '0.0.0', '0.0.1', '0.1', '1', '2']);
  assertEquals(rows.map((r) => r.level), [1, 2, 3, 3, 2, 1, 1]);
  assertEquals(rows[2].parent, '0.0');
  assertEquals(rows.map((r) => r.hasKids), [true, true, false, false, true, true, false]);
  // a field knows the file it is in; a form's control does not
  assertEquals(rows.map((r) => r.file), [null, 'ORDERS', 'ORDERS', 'ORDERS', 'CUSTOMERS', null, null]);
  assertEquals(buildRows(undefined, new Set()), []);
});

Deno.test('the keys: Up and Down move, Right opens then goes in, Left closes then goes up, Enter opens the editor, U asks where used', () => {
  const open = new Set(['0', '0.0']);
  const rows = buildRows(TREE, open);
  const at = (key) => rows.findIndex((r) => r.key === key);
  assertEquals(keyStep(rows, 0, 'ArrowDown', open).index, 1);
  assertEquals(keyStep(rows, 0, 'ArrowUp', open).index, 0, 'the first row stops the arrow');
  assertEquals(keyStep(rows, rows.length - 1, 'ArrowDown', open).index, rows.length - 1);
  assertEquals(keyStep(rows, 3, 'Home', open).index, 0);
  assertEquals(keyStep(rows, 0, 'End', open).index, rows.length - 1);
  // Right on a closed branch opens it; on an open one it goes to its first child; on a leaf it does nothing
  assertEquals(keyStep(rows, at('1'), 'ArrowRight', open).toggle, 'open');
  assertEquals(keyStep(rows, at('0.0'), 'ArrowRight', open).index, at('0.0.0'));
  assertEquals(keyStep(rows, at('0.0.0'), 'ArrowRight', open), { index: at('0.0.0'), toggle: null, activate: false, used: false });
  // Left on an open branch closes it; on a closed one or a leaf it goes up to its parent
  assertEquals(keyStep(rows, at('0.0'), 'ArrowLeft', open).toggle, 'close');
  assertEquals(keyStep(rows, at('0.1'), 'ArrowLeft', open).index, at('0'));
  assertEquals(keyStep(rows, at('0.0.1'), 'ArrowLeft', open).index, at('0.0'));
  assertEquals(keyStep(rows, at('0'), 'ArrowLeft', new Set()).toggle, null);
  assertEquals(keyStep(rows, at('2'), 'Enter', open).activate, true);
  assertEquals(keyStep(rows, at('0.0.0'), 'u', open).used, true);
  assertEquals(keyStep(rows, at('0.0.0'), 'U', open).used, true);
  assertEquals(keyStep(rows, 0, 'x', open), null, 'another key is left alone');
  assertEquals(keyStep(rows, 99, 'Enter', open), null);
});

Deno.test('only a field or a ref of a file asks where it is used, as FILE.FIELD', () => {
  const rows = buildRows(TREE, new Set(['0', '0.0', '0.1', '1', '1.0']));
  const spec = (key) => fieldSpec(rows.find((r) => r.key === key));
  assertEquals(spec('0.0.0'), 'ORDERS.STATUS');
  assertEquals(spec('0.0.1'), 'ORDERS.CUSTOMER');
  assertEquals(spec('0.1.0'), 'CUSTOMERS.NAME');
  assertEquals(spec('0.0'), null);
  assertEquals(spec('1.0'), null);
  assertEquals(fieldSpec(undefined), null);
});

Deno.test('a link names a node: the way to it is the keys that must be open, and its own', () => {
  assertEquals(wayTo(TREE, 'form/orders'), { open: ['1'], key: '1.0' });
  assertEquals(wayTo(TREE, 'control/status'), { open: ['1', '1.0', '1.0.0'], key: '1.0.0.0' });
  assertEquals(wayTo(TREE, 'field/NAME'), { open: ['0', '0.1'], key: '0.1.0' });
  assertEquals(wayTo(TREE, 'jobs'), { open: [], key: '2' });
  assertEquals(wayTo(TREE, 'form/nosuch'), null);
  assertEquals(wayTo(TREE, ''), null);
  assertEquals(wayTo(TREE, undefined), null);
});

Deno.test('a node with a page of its own opens it; one the Project page itself shows does not leave it', () => {
  assertEquals(pageOf({ open: '#/db/main/f/ORDERS' }, 'main'), '#/db/main/f/ORDERS');
  assertEquals(pageOf({ open: '#/db/main/project?node=program/touch' }, 'main'), null);
  assertEquals(pageOf({ open: '#/db/main/project' }, 'main'), null);
  assertEquals(pageOf({}, 'main'), null);
  assertEquals(pageOf({ open: '/api/v1/x' }, 'main'), null);
});
