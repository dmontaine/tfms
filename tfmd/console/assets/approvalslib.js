// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// The pure half of the approvals page (agents design principle 4): what an AI agent's pending
// approvals look like as a list - waiting ones newest first, the history below, the time left, the
// words for a state and a result, the label of a batch button, the answer of a batch.  No DOM here,
// so Deno can test it.  Everything that reaches the page from an approval - the description above
// all, which may hold text an agent planted - is only ever TEXT: nothing here builds markup.

import { has, t } from './i18n.js';

/**
 * What an approval says it will do, as the text the person reads.  The server sends the description as
 * data (`description_code` + `description_params`, cleanroom/shared/i18n-codes.md) beside its English
 * `description`; the catalog words the data, line by line, in the person's language.  An approval made
 * before codes existed, or a code this catalog does not know, shows the server's English text as it is.
 * Values (a record id, a field's before and after) arrive already cut and free of control characters.
 */
export function describeText(a) {
  const code = a.description_code;
  const p = a.description_params;
  if (!code || !p || typeof p !== 'object' || !has(`${code}.head`)) return String(a.description ?? '');
  const part = (name, extra) => t(`${code}.${name}`, { ...p, ...extra });
  const lines = [part('head')];
  if (code === 'approval.put_record') {
    lines.push(part('state'), part('changes_head'));
    for (const c of p.changes || []) lines.push(part(c.before === null || c.before === undefined ? 'change_new' : 'change', c));
    if (p.more > 0) lines.push(part('more'));
    lines.push(part('footer'));
  } else if (code === 'approval.delete_record') {
    lines.push(part('state'), part('fields_head'));
    for (const f of p.fields || []) lines.push(part('field', f));
    if (!(p.fields || []).length) lines.push(part('empty'));
    else if (p.more > 0) lines.push(part('more'));
    lines.push(part('footer'));
  } else if (code === 'approval.deploy_candidate') {
    lines.push(part('version'), part('check'));
    for (const f of p.files || []) lines.push(part(`file_${f.status}`, f));
    if (p.more > 0) lines.push(part('more'));
    lines.push(part('footer'));
  } else if (code === 'approval.call_subroutine') {
    lines.push(part('runs_as'), part('args_head'));
    for (const g of p.args || []) lines.push(part('arg', g));
    if (!(p.args || []).length) lines.push(part('args_none'));
    if ((p.returns || []).length) lines.push(part('returns', { names: p.returns.join(', ') }));
    lines.push(part('footer'));
  }
  return lines.join('\n');
}

/** The states that end an approval. */
export const DONE_STATES = ['done', 'failed', 'rejected', 'expired'];

/** A time (an RFC 3339 text, as the server sends it) as milliseconds; 0 when there is none. */
export function ms(v) {
  if (typeof v === 'number') return v;
  const n = typeof v === 'string' ? Date.parse(v) : NaN;
  return Number.isNaN(n) ? 0 : n;
}

/**
 * The list as the page shows it: `waiting` (pending and not yet out of time) newest first, and
 * `history` (everything else: made, failed, rejected, expired, and the one being made right now)
 * newest first by the time it was decided.  `now` is the server's clock.
 */
export function splitApprovals(list, now) {
  const items = Array.isArray(list) ? list : [];
  const waiting = items.filter((a) => a.state === 'pending' && ms(a.expires_at) > now).sort((x, y) => ms(y.created_at) - ms(x.created_at) || String(x.id).localeCompare(String(y.id)));
  const history = items.filter((a) => !(a.state === 'pending' && ms(a.expires_at) > now)).sort((x, y) => (ms(y.decided_at) || ms(y.expires_at) || ms(y.created_at)) - (ms(x.decided_at) || ms(x.expires_at) || ms(x.created_at)) || String(x.id).localeCompare(String(y.id)));
  return { waiting, history };
}

/** Whole seconds left of an approval by the server's clock (0 when out of time). */
export function secondsLeft(a, now) {
  return Math.max(0, Math.ceil((ms(a.expires_at) - now) / 1000));
}

/** "14 min 3 s left", "42 s left", "out of time". */
export function timeLeftText(seconds) {
  if (seconds <= 0) return t('apv.out_of_time');
  const m = Math.floor(seconds / 60);
  return m > 0 ? t('apv.left_min', { m, s: seconds % 60 }) : t('apv.left_s', { s: seconds });
}

/** The first line of a description, cut to `max` characters, for a list of many. */
export function firstLine(text, max = 100) {
  const line = String(text ?? '').split('\n').find((l) => l.trim() !== '') ?? '';
  return line.length > max ? line.slice(0, max - 1) + '...' : line;
}

/**
 * One approval as the lines of a confirmation: what it is, then its description (the first `max`
 * lines of it, with a note of how many more the page shows), so a batch is never approved by title.
 */
export function confirmLines(a, max = 8) {
  const all = describeText(a).split('\n').filter((l) => l.trim() !== '');
  const shown = all.slice(0, max);
  return [t('apv.confirm_head', { tool: a.tool, db: a.db }), ...shown, ...(all.length > max ? [t('apv.more_lines', { n: all.length - max })] : [])];
}

/** What the agent's client said about itself, as a line (it is the client's own word, never verified). */
export function clientText(a) {
  return a.client ? `${a.client}` : t('apv.client_noname');
}

const STATES = ['pending', 'approved', 'done', 'failed', 'rejected', 'expired'];

/** The words for a state. */
export function stateWords(state) {
  return STATES.includes(state) ? t(`apv.state.${state}`) : String(state);
}

// Which tools have words for what they did (apv.did.<tool>) and for the same refused (apv.not.<tool>).
const TOOLS = ['put_record', 'delete_record', 'deploy_candidate', 'call_subroutine'];
const did = (tool) => (TOOLS.includes(tool) ? t(`apv.did.${tool}`) : t('apv.did.other'));
const notDone = (tool) => (TOOLS.includes(tool) ? t(`apv.not.${tool}`) : t('apv.not.other'));

/**
 * What came of an approval that was decided, in one plain sentence ("Changed.", "Not changed: the
 * record had changed since the agent asked."), or nothing when it has no result.  A refusal says why in
 * words: a record that changed meanwhile (status 412 or 409 on a record write or delete) in the page's
 * own, anything else in the server's own detail.  The text of a result is the server's; it is shown as text.
 */
export function resultText(a) {
  const r = a.result;
  if (!r || typeof r !== 'object') return '';
  const status = r.status;
  const body = r.body && typeof r.body === 'object' ? r.body : null;
  if (a.state === 'done') return a.tool === 'put_record' && status === 201 ? t('apv.did.created') : did(a.tool);
  const not = notDone(a.tool);
  if ((status === 412 || status === 409) && (a.tool === 'put_record' || a.tool === 'delete_record')) return t('apv.not.changed_meanwhile', { not });
  if (body && (body.detail || body.code)) return t('apv.not.why', { not, why: body.detail || body.code });
  return t('apv.not.plain', { not });
}

/**
 * The technical detail behind the "Details" toggle: the exact request that is made when the person
 * approves (method, path, a digest of the body the server holds) and the approval's own id.  Text only.
 */
export function techText(a) {
  const r = a.request && typeof a.request === 'object' ? a.request : {};
  return t('apv.tech', { id: a.id, method: r.method || '?', path: r.path || '?', digest: r.body_digest || t('apv.tech_none'), token: a.token || '?', person: a.person || '?' });
}

/** The label of the batch button: it names the count, so nothing is approved by surprise. */
export function batchLabel(action, count) {
  const verb = action === 'approve' ? 'approve' : 'reject';
  return count === 0 ? t(`apv.batch.${verb}_none`) : t(`apv.batch.${verb}_n`, { n: count });
}

/** The selection after one box is ticked or cleared; ids that are no longer waiting drop out. */
export function nextSelection(selected, waiting, id, on) {
  const alive = new Set(waiting.map((a) => a.id));
  const out = new Set([...selected].filter((x) => alive.has(x)));
  if (on && alive.has(id)) out.add(id);
  else if (!on) out.delete(id);
  return out;
}

/** What a batch came to: how many were made, and for each that was not, the id and why. */
export function summariseBatch(answer) {
  const results = answer && Array.isArray(answer.results) ? answer.results : [];
  const ok = results.filter((r) => r.ok);
  const failed = results.filter((r) => !r.ok).map((r) => ({ id: r.id, why: [r.code, r.detail].filter(Boolean).join(' - ') || t('apv.batch.status', { status: r.status }) }));
  // an approved one whose request was refused (state failed) is "ok" for the batch, but not made
  const notMade = ok.filter((r) => r.approval && r.approval.state === 'failed').map((r) => ({ id: r.id, why: resultText(r.approval) }));
  return { total: results.length, made: ok.length - notMade.length, failed: [...failed, ...notMade] };
}

/** The sentence said aloud and shown after a batch. */
export function batchSentence(action, sum) {
  const base = t(action === 'approve' ? 'apv.batch.done_approved' : 'apv.batch.done_rejected', { made: sum.made, total: sum.total });
  return sum.failed.length ? t('apv.batch.not', { base, n: sum.failed.length, list: sum.failed.map((f) => `${f.id.slice(0, 8)}: ${f.why}`).join('; ') }) : base;
}

/**
 * Whether approving ONE approval of this tool asks again first (studio design principle 2: what cannot
 * be undone, is wide or changes privilege).  An ordinary record write is shown in full and decided
 * with one click, like a save; a delete, a deploy and a subroutine call are asked again, Cancel first.
 */
export function needsConfirmation(tool) {
  return tool !== 'put_record';
}

/** The count in the top bar: nothing when none wait, else the number. */
export function barCount(n) {
  return n > 0 ? String(n) : '';
}
