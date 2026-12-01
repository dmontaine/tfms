// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The report builder's tree and sentence, and the sheet view's rows, edits and bulk groups.

import { assert, assertEquals } from './assert.js';
import { buildTree, checkValue, conditionProblems, opsFor, pathChoices, runnable, sentenceTree, toCsv } from '../../assets/reportlib.js';
import { applyChange, bulkRows, changePatch, columnsFor, diffCells, gridRows, groupNames, idsOf, listPatch, rowsSummary, sortChanges, stored } from '../../assets/sheetlib.js';

const CAT = {
  files: [
    { name: 'CUSTOMERS', fields: [{ name: 'NAME', type: 'text', shape: 'single', position: 1 }] },
    { name: 'ORDERS', fields: [
      { name: 'CUSTOMER', type: 'ref', shape: 'single', position: 1, ref: { file: 'CUSTOMERS' } },
      { name: 'STATUS', type: 'text', shape: 'single', position: 2 },
      { name: 'AMOUNT', type: 'number(2)', shape: 'single', position: 3 },
      { name: 'ITEM', type: 'text', shape: 'multi', position: 4, group: 'LINES' },
      { name: 'LQTY', type: 'integer', shape: 'multi', position: 5, group: 'LINES' },
      { name: 'TAGS', type: 'text', shape: 'multi', position: 6 },
    ], groups: [{ name: 'LINES', members: ['ITEM', 'LQTY'] }] },
  ],
};

Deno.test('the report tree matches the documented tree for the documented sentence', () => {
  const st = {
    file: 'ORDERS', join: 'and', limit: '5',
    columns: [{ path: ['CUSTOMER', 'NAME'] }, { path: ['AMOUNT'] }],
    conditions: [{ path: ['STATUS'], type: 'text', op: '=', value: 'OPEN' }, { path: ['AMOUNT'], type: 'number(2)', op: '>', value: '80' }],
    sort: [{ path: ['AMOUNT'], desc: true }],
  };
  const t = buildTree(st);
  assertEquals(t.columns, [{ expr: { path: ['CUSTOMER', 'NAME'] } }, { expr: { path: ['AMOUNT'] } }]);
  assertEquals(t.where, { and: [{ test: { quant: 'any', expr: { path: ['STATUS'] }, op: '=', value: { string: 'OPEN' } } }, { test: { quant: 'any', expr: { path: ['AMOUNT'] }, op: '>', value: { number: '80' } } }] });
  assertEquals(t.sort, [{ expr: { path: ['AMOUNT'] }, desc: true, explode: false }]);
  assertEquals([t.verb, t.limit, t.file], ['list', 5, 'ORDERS']);
  // the sentence is the server's: the page sends this very tree for it
  assertEquals(sentenceTree(st), t);
  assertEquals(sentenceTree({ ...st, file: '' }), null);
});

Deno.test('totals, all the comparisons and typed values reach the tree and the sentence', () => {
  const c = (op, extra) => ({ path: ['AMOUNT'], type: 'number', op, ...extra });
  assertEquals(buildTree({ file: 'F', columns: [{ path: ['AMOUNT'], accum: 'sum', as: 'Sum' }], conditions: [], sort: [], join: 'and' }).columns, [{ expr: { path: ['AMOUNT'] }, as: 'Sum', accum: ['sum'] }]);
  const w = (cond) => buildTree({ file: 'F', columns: [], sort: [], join: 'and', conditions: [cond] }).where.test;
  assertEquals(w(c('between', { value: '1', value2: '9' })).values, [{ number: '1' }, { number: '9' }]);
  assertEquals(w({ path: ['STATUS'], type: 'text', op: 'contains', value: 'ab' }).value, { string: '%ab%' });
  assertEquals(w({ path: ['STATUS'], type: 'text', op: 'in', value: 'a, b' }).values, [{ string: 'a' }, { string: 'b' }]);
  assertEquals(w({ path: ['STATUS'], type: 'text', op: 'is_empty' }).op, 'is_empty');
  assertEquals(w({ path: ['PAID'], type: 'boolean', op: '=', value: 'true' }).value, { bool: true });
  const like = buildTree({ file: 'F', columns: [], sort: [], join: 'and', conditions: [{ path: ['S'], type: 'text', op: 'contains', value: '50%_off' }] }).where;
  assertEquals(like.test.value, { string: '%50\\%\\_off%' });
  assertEquals(buildTree({ file: 'F', columns: [], sort: [], join: 'or', conditions: [c('=', { value: '1' }), c('=', { value: '2' })] }).where.or.length, 2);
  assertEquals(buildTree({ file: 'F', columns: [{ path: ['ID'] }], sort: [], conditions: [] }).columns[0].expr, { id: true });
  assertEquals(buildTree({ file: 'F', columns: [], sort: [], conditions: [{ path: ['B'], type: 'boolean', op: '=', value: 'false' }] }).where.test.value, { bool: false });
});

Deno.test('a value that does not fit its type is refused in plain words and keeps the report from running', () => {
  assert(checkValue('number(2)', 'abc').includes('not a number'));
  assert(checkValue('date', '30/04/2026').includes('not a date'));
  assertEquals(checkValue('integer', '-12'), null);
  assertEquals(checkValue('date', '2026-04-30'), null);
  assert(checkValue('text', '  ').includes('Give a value'));
  const bad = { path: ['AMOUNT'], type: 'number', op: '>', value: 'x' };
  assertEquals(conditionProblems(bad).length, 1);
  assert(!runnable({ file: 'F', conditions: [bad] }));
  assert(runnable({ file: 'F', conditions: [] }));
  assert(!runnable({ file: '', conditions: [] }));
  assertEquals(conditionProblems({ path: ['A'], type: 'number', op: 'between', value: '1', value2: '' }).length, 1);
  assertEquals(sentenceTree({ file: 'F', columns: [], sort: [], conditions: [bad] }).where, null, 'a condition with a problem is left out of what the sentence is asked for');
  assertEquals(buildTree({ file: 'F', columns: [], sort: [], conditions: [bad] }).where.test.value, { number: 'x' }, 'but not out of the tree');
  assertEquals(opsFor('boolean').map((o) => o.id), ['=']);
  assert(opsFor('text').some((o) => o.id === 'contains'));
});

Deno.test('the catalog gives paths through refs, marked when they can hold several values', () => {
  const c = pathChoices(CAT, 'ORDERS').map((x) => x.label + (x.many ? '*' : ''));
  assertEquals(c, ['ID', 'CUSTOMER.NAME', 'CUSTOMER', 'STATUS', 'AMOUNT', 'LINES.ITEM*', 'LINES.LQTY*', 'TAGS*']);
});

Deno.test('CSV quotes what must be quoted and joins several values', () => {
  assertEquals(toCsv([{ name: 'A' }, { name: 'B,c', heading: 'B "x"' }], [['1', 'a,b'], [null, ['x', 'y']]]), 'A,"B ""x"""\r\n1,"a,b"\r\n,x; y\r\n');
});

// ---- the sheet ----------------------------------------------------------------------------------------------

const ORDERS = CAT.files[1];
ORDERS.fields = ORDERS.fields.map((f) => ({ ...f, encrypted: false }));
// a record is {id, etag, fields: {NAME: value}, masked: [names]}: a text, a list of texts, a group as rows
const RECORDS = [
  { id: 'O1', etag: '"e1"', fields: { CUSTOMER: 'C1', STATUS: 'open', AMOUNT: '5.00', LINES: [{ ITEM: 'a', LQTY: '1' }, { ITEM: 'b', LQTY: '2' }], TAGS: ['t1', 't2'] }, masked: [], invalid: {} },
  { id: 'O2', etag: '"e2"', fields: { CUSTOMER: 'C1', STATUS: 'closed', AMOUNT: '6.00', LINES: [], TAGS: [] }, masked: [], invalid: {} },
];

Deno.test('nested: one row per record, a group as a count, a list as a cell', () => {
  const { cols, rows } = gridRows(ORDERS, RECORDS, 'nested');
  assertEquals(cols.map((c) => c.name), ['ID', 'CUSTOMER', 'STATUS', 'AMOUNT', 'LINES (lines)', 'TAGS']);
  assertEquals(rows.map((r) => r.cells), [['O1', 'C1', 'open', '5.00', '2 lines', 't1; t2'], ['O2', 'C1', 'closed', '6.00', '0 lines', '']]);
  assertEquals(rows[0].ro, [true, false, false, false, true, true]);
  assertEquals(groupNames(ORDERS), ['LINES']);
});

Deno.test('exploded: one row per line, the record repeated read only, the line editable', () => {
  const { cols, rows } = gridRows(ORDERS, RECORDS, 'exploded', 'LINES');
  assertEquals(cols.map((c) => c.name), ['ID', 'CUSTOMER', 'STATUS', 'AMOUNT', 'ITEM', 'LQTY', 'TAGS']);
  assertEquals(rows.map((r) => [r.id, r.line, r.cells[4], r.cells[5]]), [['O1', 0, 'a', '1'], ['O1', 1, 'b', '2'], ['O2', 0, '', '']]);
  assertEquals(rows[1].ro, [true, true, true, true, false, false, true]);
});

Deno.test('listed: every multivalued field is a list cell', () => {
  const { cols, rows } = gridRows(ORDERS, RECORDS, 'listed');
  assertEquals(cols.map((c) => [c.name, c.kind]), [['ID', 'id'], ['CUSTOMER', 'single'], ['STATUS', 'single'], ['AMOUNT', 'single'], ['ITEM', 'list'], ['LQTY', 'list'], ['TAGS', 'list']]);
  assertEquals(rows[0].cells.slice(4), ['a; b', '1; 2', 't1; t2']);
});

Deno.test('a change to a read only cell is refused with the way to do it; others become edits', () => {
  const g = gridRows(ORDERS, RECORDS, 'nested');
  const before = g.rows.map((r) => r.cells);
  const now = before.map((r) => [...r]);
  now[0][2] = 'shipped';
  now[0][4] = '9 lines';
  now[1][0] = 'X';
  now[1][5] = 'z';
  const changes = diffCells(before, now);
  assertEquals(changes.length, 4);
  const { ok, refused } = sortChanges(g.rows, g.cols, changes);
  assertEquals(ok.map((c) => [c.id, c.col.name, c.now]), [['O1', 'STATUS', 'shipped']]);
  assertEquals(refused.length, 3);
  assert(refused.some((x) => x.why.includes('table')) && refused.some((x) => x.why.includes('id')) && refused.some((x) => x.why.includes('list')));
  const ex = gridRows(ORDERS, RECORDS, 'exploded', 'LINES');
  const e2 = ex.rows.map((r) => [...r.cells]);
  e2[1][2] = 'forked';
  assert(sortChanges(ex.rows, ex.cols, diffCells(ex.rows.map((r) => r.cells), e2)).refused[0].why.includes('repeat'), 'an edit of a repeat cannot fork a record');
});

Deno.test('edits become canonical fields: a single, a line of a group, a list', () => {
  const g = gridRows(ORDERS, RECORDS, 'nested');
  const ch = { col: g.cols[2], now: 'shipped', old: 'open', line: null };
  const f = applyChange(RECORDS[0].fields, ch);
  assertEquals(f.STATUS, 'shipped');
  assertEquals(f.CUSTOMER, 'C1');
  assertEquals(RECORDS[0].fields.STATUS, 'open', 'the record itself is not touched');
  assertEquals(stored(ch, RECORDS[0].fields), 'open');
  // what is sent is only what changed: a single's text, or the group's rows with the one cell changed
  assertEquals(changePatch(RECORDS[0].fields, ch), { STATUS: 'shipped' });
  const ex = gridRows(ORDERS, RECORDS, 'exploded', 'LINES');
  const one = { col: ex.cols[5], now: '7', old: '2', line: 1 };
  assertEquals(changePatch(RECORDS[0].fields, one), { LINES: [{ ITEM: 'a', LQTY: '1' }, { ITEM: 'b', LQTY: '7' }] });
  const f2 = applyChange(RECORDS[0].fields, one);
  assertEquals(f2.LINES, [{ ITEM: 'a', LQTY: '1' }, { ITEM: 'b', LQTY: '7' }]);
  assertEquals(f2.TAGS, ['t1', 't2']);
  assertEquals(stored(one, RECORDS[0].fields), '2');
  // a line past the end of the group adds a row
  assertEquals(changePatch(RECORDS[1].fields, { col: ex.cols[4], now: 'z', line: 0 }), { LINES: [{ ITEM: 'z' }] });
  assertEquals(listPatch(RECORDS[0].fields, { name: 'TAGS' }, ['x', 'y', 'z']), { TAGS: ['x', 'y', 'z'] });
  assertEquals(listPatch(RECORDS[0].fields, { name: 'TAGS' }, []), { TAGS: [] });
  assertEquals(listPatch(RECORDS[0].fields, { name: 'ITEM', group: 'LINES' }, ['x']), { LINES: [{ ITEM: 'x', LQTY: '1' }, { ITEM: '', LQTY: '2' }] });
  assertEquals(applyChange({}, { col: { kind: 'single', name: 'X' }, now: 'q' }), { X: 'q' });
});

Deno.test('a paste across many records becomes the rows of ONE plan, and only single fields can be pasted', () => {
  const g = gridRows(ORDERS, RECORDS, 'nested');
  const ch = (id, now, c = 2) => ({ id, col: g.cols[c], now, old: 'x', line: null });
  const { rows } = bulkRows([ch('O1', 'shipped'), ch('O2', 'shipped'), ch('O3', 'late')]);
  assertEquals(rows, [{ id: 'O1', fields: { STATUS: 'shipped' } }, { id: 'O2', fields: { STATUS: 'shipped' } }, { id: 'O3', fields: { STATUS: 'late' } }]);
  assertEquals(rowsSummary(rows), [{ field: 'STATUS', value: 'shipped', count: 2 }, { field: 'STATUS', value: 'late', count: 1 }]);
  // two cells of one record are one row with two fields
  assertEquals(bulkRows([ch('O1', 'a'), ch('O1', '9', 3), ch('O2', 'c')]).rows, [{ id: 'O1', fields: { STATUS: 'a', [g.cols[3].name]: '9' } }, { id: 'O2', fields: { STATUS: 'c' } }]);
  // the version the sheet loaded travels as each row's if_match; an unknown version is refused, never guessed
  const tags = new Map([['O1', '"e1"'], ['O2', '"e2"']]);
  assertEquals(bulkRows([ch('O1', 'a'), ch('O2', 'b')], tags).rows, [{ id: 'O1', fields: { STATUS: 'a' }, if_match: '"e1"' }, { id: 'O2', fields: { STATUS: 'b' }, if_match: '"e2"' }]);
  assert(bulkRows([ch('O9', 'a')], tags).error.includes('O9'));
  assertEquals(idsOf([ch('O1', 'a'), ch('O1', 'b'), ch('O2', 'c')]), ['O1', 'O2']);
  assert(bulkRows([{ id: 'O1', col: { kind: 'list', name: 'TAGS' }, now: 'q' }]).error.includes('TAGS'));
  // as many different values as you like: still one plan; more than 1000 records is refused in words
  const many = Array.from({ length: 1000 }, (_, i) => ch('R' + i, 'v' + i));
  assertEquals(bulkRows(many).rows.length, 1000);
  assert(bulkRows([...many, ch('R1000', 'z')]).error.includes('1000'));
  assertEquals(columnsFor(ORDERS, 'nested')[0].ro, true);
});
