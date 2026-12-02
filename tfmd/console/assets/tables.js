// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// Every page's action table (studio design, principle 4).  An action is declared WITHOUT its words: its
// label, help and (when it can be unavailable) why are catalog messages `action.<page>.<name>.label`,
// `.help` and `.why` (console/i18n/en.json).  `why: true` says the action has one.

import { defineTable } from './actions.js';

/** On every page. */
export const GLOBAL = defineTable('global', [
  { name: 'finder', keys: ['ctrl+shift+p', '/'], menu: 'Go' },
  { name: 'help', keys: ['f1', '?'], menu: 'Help' },
  { name: 'home', menu: 'Go' },
]);

/** An application's menu and a user's home. */
export const APP_HOME = defineTable('apphome', [
  { name: 'refresh', key: 'alt+r', menu: 'View' },
], GLOBAL);

/** A form's list of records. */
export const FORM_LIST = defineTable('formlist', [
  { name: 'new', key: 'n', menu: 'File', when: 'canCreate', why: true },
  { name: 'search', key: 'alt+q', menu: 'Edit' },
  { name: 'refresh', key: 'alt+r', menu: 'View' },
  { name: 'open', menu: 'File', context: true, when: 'onRow', why: true },
  { name: 'next', key: 'alt+j', menu: 'Go', when: 'hasNext', why: true },
  { name: 'columns', key: 'alt+k', menu: 'View' },
  { name: 'views', key: 'alt+v', menu: 'View' },
  { name: 'mode', key: 'alt+m', menu: 'View' },
  { name: 'up', menu: 'Go' },
], GLOBAL);

/** A form on one record. */
export const FORM_EDIT = defineTable('formedit', [
  { name: 'save', key: 'ctrl+s', menu: 'File', when: 'canSave', why: true },
  { name: 'cancel', key: 'escape', menu: 'File' },
  { name: 'delete', menu: 'File', context: true, when: 'canDelete', why: true },
  { name: 'reload', key: 'alt+r', menu: 'View' },
  { name: 'add.row', key: 'alt+a', menu: 'Edit', when: 'canSave', why: true },
  { name: 'back', menu: 'Go' },
], GLOBAL);

/** The report builder. */
export const REPORT = defineTable('report', [
  { name: 'run', key: 'ctrl+enter', menu: 'File', when: 'ready', why: true },
  { name: 'csv', key: 'alt+c', menu: 'File', when: 'ready', why: true },
  { name: 'print', menu: 'File', when: 'hasAnswer', why: true },
  { name: 'chart', key: 'alt+g', menu: 'View', when: 'hasAnswer', why: true },
  { name: 'add.column', key: 'alt+k', menu: 'Edit', when: 'ready', why: true },
  { name: 'add.condition', key: 'alt+w', menu: 'Edit', when: 'ready', why: true },
  { name: 'next', key: 'alt+j', menu: 'Go', when: 'hasNext', why: true },
  { name: 'back', menu: 'Go' },
], GLOBAL);

/** A saved query of an app: its answer, and "Chart this result". */
export const QUERYVIEW = defineTable('queryview', [
  { name: 'refresh', key: 'alt+r', menu: 'View' },
  { name: 'chart', key: 'alt+g', menu: 'View', when: 'hasAnswer', why: true },
], GLOBAL);

/** A dashboard of the project (dashboard/1): its tiles drawn again, the data behind every chart. */
export const DASHBOARD = defineTable('dashboard', [
  { name: 'refresh', key: 'alt+r', menu: 'View' },
  { name: 'data', key: 'alt+t', menu: 'View', when: 'hasCharts', why: true },
  { name: 'back', menu: 'Go' },
], GLOBAL);

/** A report of the project (report/1) as the server's PDF: preview, print, print on a server printer, download. */
export const REPORTVIEW = defineTable('reportview', [
  { name: 'show', key: 'ctrl+enter', menu: 'File' },
  { name: 'print', key: 'alt+p', menu: 'File', when: 'hasPdf', why: true },
  { name: 'print.server', key: 'alt+s', menu: 'File', when: 'canServerPrint', why: true },
  { name: 'download', key: 'alt+w', menu: 'File', when: 'hasPdf', why: true },
  { name: 'zoom.in', key: 'alt+i', menu: 'View', when: 'hasPdf', why: true },
  { name: 'zoom.out', key: 'alt+o', menu: 'View', when: 'hasPdf', why: true },
  { name: 'back', menu: 'Go' },
], GLOBAL);

/** The sheet view of a file. */
export const SHEET = defineTable('sheet', [
  { name: 'reload', key: 'alt+r', menu: 'View' },
  { name: 'view.nested', menu: 'View' },
  { name: 'view.exploded', menu: 'View' },
  { name: 'view.listed', menu: 'View' },
  { name: 'list.edit', key: 'alt+l', menu: 'Edit', context: true, when: 'onList', why: true },
  { name: 'more', key: 'alt+j', menu: 'Go', when: 'hasMore', why: true },
  { name: 'bulk.run', menu: 'File', when: 'hasPlan', why: true },
  { name: 'bulk.cancel', key: 'escape', menu: 'File', when: 'hasPlan', why: true },
  { name: 'back', menu: 'Go' },
], GLOBAL);

/** The approvals page: what AI agents asked to do, waiting for the person. */
export const APPROVALS = defineTable('approvals', [
  { name: 'refresh', key: 'alt+r', menu: 'View' },
  { name: 'select.all', key: 'alt+a', menu: 'Edit', when: 'hasWaiting', why: true },
  { name: 'select.none', key: 'alt+u', menu: 'Edit', when: 'hasSelection', why: true },
  { name: 'approve.selected', menu: 'File', when: 'hasSelection', why: true },
  { name: 'reject.selected', menu: 'File', when: 'hasSelection', why: true },
], GLOBAL);

/** People: the list of everyone with an account. Administration: only in admin mode. */
export const PEOPLE = defineTable('people', [
  { name: 'refresh', key: 'alt+r', menu: 'View' },
  { name: 'add', key: 'alt+n', menu: 'File' },
  { name: 'open', menu: 'File', context: true, when: 'onRow', why: true },
], GLOBAL);

/** One person's page: their access to each database, the changes an admin makes to them, their tokens. */
export const PERSON = defineTable('person', [
  { name: 'refresh', key: 'alt+r', menu: 'View' },
  { name: 'lock', menu: 'File', when: 'live', why: true },
  { name: 'reset.password', menu: 'File', when: 'live', why: true },
  { name: 'reset.totp', menu: 'File', when: 'hasTotp', why: true },
  { name: 'reset.admin', menu: 'File', when: 'holdsAdmin', why: true },
  { name: 'role', menu: 'File', when: 'live', why: true },
  { name: 'ai', menu: 'File', when: 'live', why: true },
  { name: 'remove', menu: 'File', when: 'live', why: true },
  { name: 'people', menu: 'Go' },
], GLOBAL);

/** My access: what the signed-in person may do and why. Read only. */
export const ACCESS = defineTable('access', [
  { name: 'refresh', key: 'alt+r', menu: 'View' },
], GLOBAL);

/** Activity: sessions, locks, the audit trail and its check. */
export const ACTIVITY = defineTable('activity', [
  { name: 'refresh', key: 'alt+r', menu: 'View' },
  { name: 'audit.show', key: 'ctrl+enter', menu: 'File' },
  { name: 'audit.record', menu: 'File', when: 'hasRecord', why: true },
  { name: 'verify.db', menu: 'File', when: 'hasDb', why: true },
  { name: 'verify.system', menu: 'File' },
], GLOBAL);

/** System: settings, health, version. */
export const SYSTEM = defineTable('system', [
  { name: 'refresh', key: 'alt+r', menu: 'View' },
  { name: 'health', menu: 'File' },
], GLOBAL);

/** The AI helper's panel: ask the data, explain, draft BASIC. */
export const AI = defineTable('ai', [
  { name: 'refresh', key: 'alt+r', menu: 'View' },
], GLOBAL);

/** The AI helper's administration: providers, limits, the standing texts, each database's switch. Admin mode only. */
export const AIADMIN = defineTable('aiadmin', [
  { name: 'refresh', key: 'alt+r', menu: 'View' },
], GLOBAL);

/** Every table, by name, for the test that checks them all. */
export const ALL_TABLES = { global: GLOBAL, apphome: APP_HOME, formlist: FORM_LIST, formedit: FORM_EDIT, report: REPORT, queryview: QUERYVIEW, dashboard: DASHBOARD, reportview: REPORTVIEW, sheet: SHEET, approvals: APPROVALS, people: PEOPLE, person: PERSON, access: ACCESS, activity: ACTIVITY, system: SYSTEM, ai: AI, aiadmin: AIADMIN };
