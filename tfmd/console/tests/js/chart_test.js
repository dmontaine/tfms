// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The pure half of the charts (chartlib.js): a definition and the rows of an answer become the data table, the line for a screen
// reader and the ECharts option; the refusals have the codes a report's chart and a dashboard's check give; the 5,000-point limit;
// figures and tables; the tile's params; the dashboard file a saved tile makes and the deployment body that carries it.

import { assert, assertEquals } from './assert.js';
import {
  FALLBACK_THEME, MAX_POINTS, TYPES, bundleWith, cellNumber, cellTime, defOf, figureOf, findColumn, kindOf, missingValues, nameFrom, niceMax, prepare,
  queriesOf, startValues, suggest, tableOf, tileClass, tileKind, tileOf, tileParams, toOption, usesOption, validName, withTile,
} from '../../assets/chartlib.js';

const col = (name, type, extra) => ({ name, heading: name, type, many: false, ...(extra || {}) });
const sales = {
  columns: [col('REGION', 'text'), col('AMOUNT', 'number(2)'), col('QTY', 'integer'), col('DAY', 'date'), col('NOTE', 'text', { many: true })],
  rows: [
    ['north', '1200.50', 3, '2026-01-01', ['a', 'b']],
    ['south', '800.00', 5, '2026-01-02', ['c']],
    ['east', '15.25', 1, '2026-01-03', []],
  ],
  row_count: 3,
};

Deno.test('every type is offered and each draws from the same answer', () => {
  assertEquals(TYPES.length, 9);
  for (const chart of TYPES) {
    const p = prepare({ chart, x: chart === 'scatter' ? 'QTY' : 'REGION', y: ['AMOUNT'] }, sales);
    assert(p.ok, `${chart} refused: ${p.text}`);
    assert(p.summary.length > 10 && p.table.rows.length === 3, chart);
    const o = toOption(p, FALLBACK_THEME);
    assert(Array.isArray(o.series) && o.series.length >= 1, chart);
    assertEquals(o.animation, false);
    assertEquals(o.tooltip.renderMode, 'richText');
  }
});

Deno.test('a scatter chart needs a number or a date for x, and says so with chart.not_number', () => {
  const bad = prepare({ chart: 'scatter', x: 'REGION', y: ['AMOUNT'] }, sales);
  assertEquals([bad.ok, bad.code], [false, 'chart.not_number']);
  assert(bad.text.includes('REGION'));
  const ok = prepare({ chart: 'scatter', x: 'QTY', y: ['AMOUNT'] }, sales);
  assertEquals(ok.series[0].data, [[3, 1200.5], [5, 800], [1, 15.25]]);
  const byDate = prepare({ chart: 'scatter', x: 'DAY', y: ['AMOUNT'] }, sales);
  assert(byDate.ok && byDate.timeAxis);
  assertEquals(byDate.series[0].data[0], [Date.UTC(2026, 0, 1), 1200.5]);
});

Deno.test('a decimal is a text at its scale and is drawn as its value; a y that is no number is refused', () => {
  assertEquals(cellNumber('1200.50'), 1200.5);
  assertEquals(cellNumber('-0.05'), -0.05);
  assertEquals(cellNumber(''), null);
  assertEquals(cellNumber(null), null);
  assert(Number.isNaN(cellNumber('twelve')));
  const p = prepare({ chart: 'bar', x: 'REGION', y: ['AMOUNT', 'QTY'] }, sales);
  assertEquals(p.series.map((s) => [s.name, s.data]), [['AMOUNT', [1200.5, 800, 15.25]], ['QTY', [3, 5, 1]]]);
  const text = prepare({ chart: 'bar', x: 'REGION', y: ['REGION'] }, sales);
  assertEquals([text.ok, text.code], [false, 'chart.not_number']);
  const date = prepare({ chart: 'bar', x: 'REGION', y: ['DAY'] }, sales);
  assertEquals(date.code, 'chart.not_number');
  // a cell of a number column that is no number
  const damaged = { ...sales, rows: [['a', 'x1', 1, '2026-01-01', []]] };
  assertEquals(prepare({ chart: 'bar', x: 'REGION', y: ['AMOUNT'] }, damaged).code, 'chart.not_number');
});

Deno.test('a multivalue cell is refused for x, y and series, with chart.many', () => {
  assertEquals(prepare({ chart: 'bar', x: 'NOTE', y: ['AMOUNT'] }, sales).code, 'chart.many');
  assertEquals(prepare({ chart: 'bar', x: 'REGION', y: ['AMOUNT'], series_by: 'NOTE' }, sales).code, 'chart.many');
  // a cell that is a list in a column the server did not mark
  const loose = { columns: [col('A', 'text'), col('B', 'integer')], rows: [['x', [1, 2]]], row_count: 1 };
  assertEquals(prepare({ chart: 'bar', x: 'A', y: ['B'] }, loose).code, 'chart.many');
});

Deno.test('a date x is an axis of time; the rows of one x and one series add up', () => {
  const p = prepare({ chart: 'line', x: 'DAY', y: ['AMOUNT'] }, sales);
  assert(p.timeAxis);
  assertEquals(p.series[0].data.map((d) => d[1]), [1200.5, 800, 15.25]);
  const o = toOption(p, FALLBACK_THEME);
  assertEquals(o.xAxis.type, 'time');
  const two = { columns: [col('G', 'text'), col('S', 'text'), col('V', 'integer')], rows: [['a', 'x', 1], ['a', 'x', 2], ['b', 'x', 5], ['a', 'y', 7]], row_count: 4 };
  const s = prepare({ chart: 'bar', x: 'G', y: ['V'], series_by: 'S' }, two);
  assertEquals(s.cats, ['a', 'b']);
  assertEquals(s.series.map((x) => [x.name, x.data]), [['x', [3, 5]], ['y', [7, null]]]);
});

Deno.test('more than 5,000 points is refused by the answer\'s row count, never thinned', () => {
  assertEquals(MAX_POINTS, 5000);
  const rows = Array.from({ length: 2501 }, (_, i) => [`r${i}`, i]);
  const big = { columns: [col('K', 'text'), col('V', 'integer')], rows, row_count: 2501 };
  assert(prepare({ chart: 'bar', x: 'K', y: ['V'] }, big).ok);
  const refused = prepare({ chart: 'bar', x: 'K', y: ['V', 'V'] }, big);
  assertEquals([refused.ok, refused.code], [false, 'chart.points']);
  assert(refused.text.includes('5002') && refused.text.includes('5000') && refused.text.includes('PER'), refused.text);
  // the whole answer counts although only a page of it is loaded
  const partial = { columns: big.columns, rows: rows.slice(0, 10), row_count: 9000 };
  assertEquals(prepare({ chart: 'bar', x: 'K', y: ['V'] }, partial).code, 'chart.points');
  // exactly the limit is allowed
  const edge = { columns: big.columns, rows: rows.slice(0, 2500), row_count: 2500 };
  assert(prepare({ chart: 'bar', x: 'K', y: ['V', 'V'] }, edge).ok);
});

Deno.test('an unknown column, type or missing y is a refusal in words', () => {
  assertEquals(prepare({ chart: 'bar', x: 'NOPE', y: ['AMOUNT'] }, sales).code, 'chart.unknown_column');
  assertEquals(prepare({ chart: 'cone', x: 'REGION', y: ['AMOUNT'] }, sales).code, 'chart.type');
  assertEquals(prepare({ chart: 'bar', x: 'REGION', y: [] }, sales).code, 'chart.y');
  assertEquals(prepare({ chart: 'bar', y: ['AMOUNT'] }, sales).code, 'chart.x');
  // a column is found by its heading too, in any case
  const headed = { columns: [{ name: 'T1', heading: 'Total', type: 'integer' }, { name: 'K', heading: 'Key', type: 'text' }], rows: [[1, 'a']], row_count: 1 };
  assertEquals(findColumn(headed.columns, 'total'), 0);
  assertEquals(findColumn(headed.columns, 'k'), 1);
  assert(prepare({ chart: 'bar', x: 'key', y: ['TOTAL'] }, headed).ok);
});

Deno.test('every chart has its data table and a summary line', () => {
  const p = prepare({ chart: 'bar', x: 'REGION', y: ['AMOUNT'], title: 'Sales' }, sales);
  assertEquals(p.table.headings, ['REGION', 'AMOUNT']);
  assertEquals(p.table.rows, [['north', '1200.50'], ['south', '800.00'], ['east', '15.25']]);
  assert(p.summary.includes('Bar chart') && p.summary.includes('Sales') && p.summary.includes('3 rows') && p.summary.includes('15.25'), p.summary);
  const empty = prepare({ chart: 'pie', x: 'REGION', y: ['AMOUNT'] }, { columns: sales.columns, rows: [], row_count: 0 });
  assert(empty.ok && empty.summary.includes('No values'), empty.summary);
  assertEquals(empty.table.rows, []);
});

Deno.test('a heat map, a gauge, a funnel and a treemap are drawn from the same answer', () => {
  const grid = { columns: [col('X', 'text'), col('Y', 'text'), col('V', 'integer')], rows: [['a', 'p', 1], ['b', 'p', 2], ['a', 'q', 3]], row_count: 3 };
  const heat = prepare({ chart: 'heatmap', x: 'X', y: ['V'], series_by: 'Y' }, grid);
  assertEquals([heat.xs, heat.ys, heat.cells], [['a', 'b'], ['p', 'q'], [[0, 0, 1], [1, 0, 2], [0, 1, 3]]]);
  const ho = toOption(heat);
  assertEquals(ho.visualMap.max, 3);
  const gauge = toOption(prepare({ chart: 'gauge', x: 'REGION', y: ['AMOUNT'] }, sales));
  assertEquals([gauge.series[0].min, gauge.series[0].max, gauge.series[0].data[0].value], [0, 2000, 1200.5]);
  const funnel = prepare({ chart: 'funnel', x: 'REGION', y: ['AMOUNT'] }, sales);
  assertEquals(funnel.items.map((i) => i.name), ['north', 'south', 'east']);
  const tm = prepare({ chart: 'treemap', x: 'X', y: ['V'], series_by: 'Y' }, grid);
  assertEquals(tm.items.map((n) => [n.name, n.children.length]), [['p', 2], ['q', 1]]);
  assertEquals(niceMax(1200.5), 2000);
  assertEquals(niceMax(7), 10);
});

Deno.test('the chart options follow the choices: stacked, horizontal, labels, a legend for several series, light and dark colours', () => {
  const p = prepare({ chart: 'bar', x: 'REGION', y: ['AMOUNT', 'QTY'], stacked: true, horizontal: true, show_values: true, x_label: 'Region', title: 'T' }, sales);
  const o = toOption(p, { ...FALLBACK_THEME, text: '#fff' });
  assertEquals(o.series[0].stack, 'total');
  assertEquals(o.yAxis.type, 'category');
  assertEquals(o.xAxis.type, 'value');
  assert(o.series[0].label.show && o.legend && o.title.text === 'T');
  assertEquals(o.textStyle.color, '#fff');
  const one = toOption(prepare({ chart: 'line', x: 'REGION', y: ['AMOUNT'] }, sales));
  assert(!one.legend);
  assertEquals(toOption(prepare({ chart: 'area', x: 'REGION', y: ['AMOUNT'] }, sales)).series[0].areaStyle.opacity, 0.35);
});

Deno.test('a figure is a count or a number worked out of a column, and says so when it cannot', () => {
  const f = (aggregate, column = 'AMOUNT', format) => figureOf({ column, aggregate, format }, sales);
  assertEquals(f('sum').value, 2015.75);
  assertEquals(f('min').value, 15.25);
  assertEquals(f('max').value, 1200.5);
  assertEquals(Math.round(f('mean').value * 1000), 671917);
  assertEquals(f('count', 'REGION').value, 3);
  assertEquals(f('count', 'NOTE').code, 'chart.many');
  assertEquals(f('sum', 'REGION').code, 'chart.not_number');
  assertEquals(f('sum', 'NOPE').code, 'chart.unknown_column');
  assertEquals(f('sum', 'AMOUNT', 'money').text, '2,015.75');
  assertEquals(figureOf({ column: 'AMOUNT', aggregate: 'sum' }, { columns: sales.columns, rows: [], row_count: 0 }).text, 'None');
});

Deno.test('a table tile shows the columns it names and the first rows', () => {
  const tb = tableOf({ columns: ['REGION', 'qty'], rows: 2 }, sales);
  assertEquals([tb.headings, tb.rows, tb.shown, tb.total], [['REGION', 'QTY'], [['north', '3'], ['south', '5']], 2, 3]);
  assertEquals(tableOf({}, sales).rows.length, 3);
  assertEquals(tableOf({ columns: ['NOPE'] }, sales).code, 'chart.unknown_column');
});

Deno.test('a tile: its kind, its place on the grid, the params it passes on', () => {
  assertEquals(tileKind({ chart: {} }), 'chart');
  assertEquals(tileKind({ figure: {} }), 'figure');
  assertEquals(tileKind({ table: {} }), 'table');
  assertEquals(tileClass({}), 'tile w2 h1');
  assertEquals(tileClass({ width: 4, height: 3 }), 'tile w4 h3');
  assertEquals(tileClass({ width: 9, height: 0 }), 'tile w4 h1');
  const decls = [{ name: 'year', type: 'integer', required: true, default: 2026 }, { name: 'paid', type: 'boolean' }, { name: 'who', type: 'text' }];
  const values = startValues(decls);
  assertEquals(values, { year: '2026', paid: false, who: '' });
  assertEquals(tileParams({ params: { y: ':year', p: ':paid', w: ':who', fixed: 'north' } }, values, decls), { y: 2026, p: false, fixed: 'north' });
  assertEquals(missingValues(decls, { year: ' ', paid: false, who: '' }), ['year']);
  assertEquals(missingValues(decls, values), []);
  assertEquals(queriesOf({ tiles: [{ query: 'a' }, { query: 'b' }, { query: 'a' }] }), ['a', 'b']);
});

Deno.test('"chart this result" starts with a sensible chart and keeps the definition as small as the choices', () => {
  const s = suggest(sales);
  assertEquals([s.chart, s.x, s.y], ['bar', 'REGION', ['AMOUNT', 'QTY']]);
  const dated = suggest({ columns: [col('DAY', 'date'), col('V', 'integer')], rows: [], row_count: 0 });
  assertEquals([dated.chart, dated.x, dated.y], ['line', 'DAY', ['V']]);
  assertEquals(defOf(s), { chart: 'bar', x: 'REGION', y: ['AMOUNT', 'QTY'] });
  assertEquals(defOf({ ...s, chart: 'pie', stacked: true, horizontal: true, title: 'T', show_values: true }), { chart: 'pie', x: 'REGION', y: ['AMOUNT', 'QTY'], title: 'T', show_values: true });
  assert(usesOption('bar', 'horizontal') && !usesOption('line', 'horizontal') && usesOption('area', 'stacked') && !usesOption('gauge', 'series_by'));
  assertEquals(kindOf('number(2)'), 'number');
  assertEquals(kindOf('datetime'), 'date');
  assertEquals(kindOf('time'), 'time');
  assertEquals(cellTime('2026-01-02'), Date.UTC(2026, 0, 2));
  assert(Number.isNaN(cellTime('nope')));
});

Deno.test('a saved tile makes a dashboard file, adds to one, replaces its namesake and stops at 24', () => {
  const tile = tileOf('Sales', 'sales_q', { year: '2026' }, { chart: 'bar', x: 'REGION', y: ['AMOUNT'] }, 3);
  assertEquals(tile, { title: 'Sales', query: 'sales_q', params: { year: '2026' }, chart: { chart: 'bar', x: 'REGION', y: ['AMOUNT'] }, width: 3 });
  const fresh = withTile(null, 'sales', tile);
  assert(fresh.ok);
  assertEquals(JSON.parse(fresh.text), { webmv: 1, title: 'sales', tiles: [tile] });
  const more = withTile(fresh.text, 'x', tileOf('Other', 'q2', {}, { chart: 'pie', x: 'A', y: ['B'] }));
  assertEquals(JSON.parse(more.text).tiles.map((x) => x.title), ['Sales', 'Other']);
  assertEquals(JSON.parse(more.text).title, 'sales', 'the dashboard keeps its own title');
  const again = withTile(more.text, 'x', { ...tile, width: 1 });
  assertEquals(JSON.parse(again.text).tiles.map((x) => x.width), [1, 2]);
  assertEquals(withTile('{not json', 'x', tile).why, 'damaged');
  assertEquals(withTile('[1]', 'x', tile).why, 'damaged');
  let text = fresh.text;
  for (let i = 0; i < 23; i += 1) text = withTile(text, 'x', tileOf(`T${i}`, 'q', {}, { chart: 'bar', x: 'A', y: ['B'] })).text;
  assertEquals(JSON.parse(text).tiles.length, 24);
  assertEquals(withTile(text, 'x', tileOf('one more', 'q', {}, { chart: 'bar', x: 'A', y: ['B'] })).why, 'many');
  assert(validName('sales_2026') && !validName('Sales') && !validName('') && !validName('a-b'));
  assertEquals(nameFrom('Sales by Region!'), 'sales_by_region');
});

Deno.test('the candidate carries the live version as it is and the new files on top', () => {
  const live = {
    programs: [{ name: 'hello', source: 'x' }],
    files: [{ kind: 'query', name: 'q', path: 'queries/q.query.json', text: 'Q' }, { kind: 'dashboard', name: 'd', path: 'dashboards/d.dashboard.json', text: 'old' }],
  };
  const b = bundleWith(live, { 'dashboards/d.dashboard.json': 'new', 'queries/n.query.json': 'N' });
  assertEquals(b.body, { programs: { hello: 'x' }, files: { 'queries/q.query.json': 'Q', 'dashboards/d.dashboard.json': 'new', 'queries/n.query.json': 'N' } });
  assertEquals(bundleWith(null, { 'a/b': 'c' }).body, { programs: {}, files: { 'a/b': 'c' } });
  assertEquals(bundleWith({ files: [{ kind: 'formulas', name: 'f', path: 'formulas/f.bas', text: 'x' }] }, {}).why, 'formulas');
});
