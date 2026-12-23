/**
 * What the Activity tab makes of the feed: the events folded into what
 * happened to one thing on one day — "12 comments on !10415 Add the parser,
 * today" — instead of one row per event, which on a busy project was a wall
 * of identical "Comment | #10415" rows.
 *
 * - Comments fold by the document they are on (the pull request or issue the
 *   gear resolved, `document_id`) and the day they were written.
 * - Checks fold by day: a sync that checked every document is one row,
 *   "220 documents checked", as the prototype's run was.
 * - Automation accounts (`by_bot`) are left out unless asked for, before the
 *   folding, so a row counts what people said.
 */

import type { ActivityDocument, ActivityEvent, ActivityEventKind } from '../api/types';

/** Which events the table shows: one kind, or everything. */
export type KindChoice = ActivityEventKind | 'all';

export const KIND_CHOICES: readonly KindChoice[] = ['comment', 'check', 'all'];

/** How many of a row's events its opened detail lists before "and N more". */
export const RUN_SHOWN = 100;

/** How many names a row writes before "+N". */
export const PEOPLE_SHOWN = 3;

/** The window the summary above the table covers, in days. */
export const SUMMARY_DAYS = 7;

/** The severities a detector writes for a verdict that failed (the gear's `FAILING_SEVERITIES`). */
export function isFailed(e: Pick<ActivityEvent, 'severity'>): boolean {
  return e.severity === 'high' || e.severity === 'gate-failed';
}

export function isKindChoice(value: unknown): value is KindChoice {
  return value === 'comment' || value === 'check' || value === 'all';
}

/** A row of the Activity table: what happened to one thing on one day. */
export interface ActivityThread {
  id: string;
  kind: ActivityEventKind;
  /** The local day of its events, `YYYY-MM-DD`; empty for undated events. */
  day: string;
  /** What its comments are on; for checks, the one document when there is only one. */
  document: ActivityDocument | null;
  /** Newest first, as the feed has them. */
  events: ActivityEvent[];
  /** Who took part, people first, each once, the most recent first. */
  people: string[];
  /** Which of `people` are automation accounts. */
  bots: string[];
  /** Its newest event's time. */
  latest: string | null;
  /** How many of its checks failed ([`isFailed`]). */
  failed: number;
}

/** A row's time for sorting: an undated row counts as the oldest. */
export function recordedAt(e: { recorded?: string | null }): number {
  const t = Date.parse(e.recorded ?? '');
  return Number.isNaN(t) ? -Infinity : t;
}

/** The local day an instant falls on, `YYYY-MM-DD`; empty when there is none. */
export function dayOf(iso: string | null | undefined): string {
  const at = Date.parse(iso ?? '');
  if (Number.isNaN(at)) return '';
  const d = new Date(at);
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

export function countOf(events: readonly ActivityEvent[], kind: ActivityEventKind): number {
  let n = 0;
  for (const e of events) if (e.kind === kind) n++;
  return n;
}

/** The kind on screen: the one chosen, else Comments when there are any --
 *  what people said is what a visit is for -- else everything. */
export function shownKind(chosen: string | undefined, events: readonly ActivityEvent[]): KindChoice {
  if (isKindChoice(chosen)) return chosen;
  return countOf(events, 'comment') > 0 ? 'comment' : 'all';
}

/** The events a choice keeps: its kind, and bots only when asked for. */
export function keptEvents(events: readonly ActivityEvent[], kind: KindChoice, bots: boolean): ActivityEvent[] {
  return events.filter((e) => (kind === 'all' || e.kind === kind) && (bots || !e.by_bot));
}

/**
 * The feed folded into rows, the most recently active first. A comment with
 * no document is a row of its own; a day's checks are one row.
 */
export function threadsOf(
  events: readonly ActivityEvent[],
  documents: ReadonlyMap<string, ActivityDocument>
): ActivityThread[] {
  const byKey = new Map<string, ActivityThread>();
  for (const e of events) {
    const day = dayOf(e.recorded);
    const key = e.kind === 'check' ? `check|${day}` : `comment|${day}|${e.document_id ?? `event:${e.id}`}`;
    let row = byKey.get(key);
    if (!row) {
      row = {
        id: key,
        kind: e.kind,
        day,
        document: (e.document_id && documents.get(e.document_id)) || null,
        events: [],
        people: [],
        bots: [],
        latest: e.recorded ?? null,
        failed: 0,
      };
      byKey.set(key, row);
    }
    row.events.push(e);
    if (recordedAt(e) > recordedAt({ recorded: row.latest })) row.latest = e.recorded ?? null;
    if (isFailed(e)) row.failed++;
    if (!row.people.includes(e.by)) row.people.push(e.by);
    if (e.by_bot && !row.bots.includes(e.by)) row.bots.push(e.by);
  }
  const rows = [...byKey.values()];
  for (const row of rows) {
    // People before bots: a bot is the last name a reader is after.
    if (row.bots.length) row.people = [...row.people.filter((p) => !row.bots.includes(p)), ...row.bots];
    // A day of checks on one document names it; on many, the screen counts them.
    if (row.kind === 'check') {
      const docs = new Set(row.events.map((e) => e.document_id ?? e.subject));
      row.document = docs.size === 1 ? ((row.events[0].document_id && documents.get(row.events[0].document_id)) || null) : null;
    }
  }
  return rows.sort((a, b) => recordedAt({ recorded: b.latest }) - recordedAt({ recorded: a.latest }));
}

/** A merge request is GitLab's pull request: its number is written `!42`. */
export function isMergeRequest(doc: ActivityDocument | null | undefined): boolean {
  return !!doc && doc.kind === 'pull_request' && /\/merge_requests\//.test(doc.url ?? '');
}

/** `#42`, or `!42` for a merge request; empty for a document without a number. */
export function numberOf(doc: ActivityDocument | null | undefined): string {
  if (!doc || doc.number === null || doc.number === undefined) return '';
  return `${isMergeRequest(doc) ? '!' : '#'}${doc.number}`;
}

/** A repository's name as a reader knows it: the last part of its path. */
export function repoName(repo: string | null | undefined): string {
  if (!repo) return '';
  const parts = repo.split('/').filter(Boolean);
  return parts[parts.length - 1] ?? repo;
}

/** What the search looks in: the document, the people, what they said. */
export function searchText(row: ActivityThread): string[] {
  const doc = row.document;
  return [
    doc?.title ?? '',
    numberOf(doc),
    doc?.repo ?? '',
    ...row.people,
    ...row.events.map((e) => `${e.subject} ${e.text ?? ''} ${e.severity ?? ''}`),
  ];
}

/** One line of the summary: a name and how many. */
export interface Tally<T> {
  item: T;
  count: number;
}

/** The summary above the table: what the last days held, people only. */
export interface ActivitySummary {
  comments: number;
  checks: number;
  failed: number;
  /** The documents most commented on, the busiest first. */
  documents: Tally<ActivityDocument>[];
  /** The people who commented most, the busiest first. */
  people: Tally<string>[];
}

/** Top `n` of a count map, the biggest first, ties by name. */
function top<T>(counts: Map<string, { item: T; count: number }>, n: number): Tally<T>[] {
  return [...counts.entries()]
    .sort(([ka, a], [kb, b]) => b.count - a.count || ka.localeCompare(kb))
    .slice(0, n)
    .map(([, v]) => v);
}

/**
 * The last `days` days of the feed, counted: comments and checks, the
 * busiest documents and people. Bots never count here: the summary is what
 * people did.
 */
export function summaryOf(
  events: readonly ActivityEvent[],
  documents: ReadonlyMap<string, ActivityDocument>,
  now = Date.now(),
  days = SUMMARY_DAYS,
  n = 3
): ActivitySummary {
  const since = now - days * 86_400_000;
  const docs = new Map<string, { item: ActivityDocument; count: number }>();
  const people = new Map<string, { item: string; count: number }>();
  const out: ActivitySummary = { comments: 0, checks: 0, failed: 0, documents: [], people: [] };
  for (const e of events) {
    if (recordedAt(e) < since) continue;
    if (e.kind === 'check') {
      out.checks++;
      if (isFailed(e)) out.failed++;
      continue;
    }
    if (e.by_bot) continue;
    out.comments++;
    const p = people.get(e.by) ?? { item: e.by, count: 0 };
    p.count++;
    people.set(e.by, p);
    const doc = e.document_id ? documents.get(e.document_id) : undefined;
    if (doc) {
      const d = docs.get(doc.id) ?? { item: doc, count: 0 };
      d.count++;
      docs.set(doc.id, d);
    }
  }
  out.documents = top(docs, n);
  out.people = top(people, n);
  return out;
}
