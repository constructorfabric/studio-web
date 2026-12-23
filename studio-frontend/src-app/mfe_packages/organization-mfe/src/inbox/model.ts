/**
 * What the Inbox rows need beyond the server's answer: which kind a row is,
 * when a snooze ends, and the prototype's tones as ui-kit Badge variants.
 * The list itself — which items, in which order, what the marks hide — is the
 * server's (`user_profile/inbox.rs`), not computed here.
 */

import type { OpenPullRequest } from './api';
import type { InboxItem, ReviewRecord } from './types';

/**
 * How a row is drawn, told by its record, not by its source: the Inbox's
 * sources are the kits' (`kit.json` `inbox[]`, `GET /studio-kits/v1/inbox-sources`),
 * and the core names none of them (ADR-0079). A source of the kind `studio`
 * (its items' `source` is its bare id) whose record is a review request is
 * drawn as one, and one whose record is a pull request waiting on somebody
 * as one; anything else, and every `kit:<slug>/<id>` item, by its title and
 * its kit's name.
 */
export type InboxRowKind = 'review' | 'pull' | 'other';

const isKitRow = (item: InboxItem): boolean => item.source.startsWith('kit:');

/** A review row's record, or null for any other row. */
export function reviewOf(item: InboxItem): ReviewRecord | null {
  if (isKitRow(item)) return null;
  const record = item.record as Partial<ReviewRecord> & { waiting?: unknown };
  if (typeof record.waiting === 'string') return null;
  return 'requested_by' in record || 'requested_by_name' in record ? (record as ReviewRecord) : null;
}

/** A pull request row's record, or null for any other row. */
export function pullOf(item: InboxItem): OpenPullRequest | null {
  if (isKitRow(item)) return null;
  const pull = item.record as Partial<OpenPullRequest>;
  return typeof pull.waiting === 'string' && typeof pull.number === 'number' ? (pull as OpenPullRequest) : null;
}

/** How `item` is drawn. */
export function rowKind(item: InboxItem): InboxRowKind {
  return reviewOf(item) ? 'review' : pullOf(item) ? 'pull' : 'other';
}

/** When a snooze of `days` from `now` ends, as the API takes it (`waiting-on-me.ts`, unchanged). */
export function snoozeUntil(now: Date, days: number): string {
  return new Date(now.getTime() + days * 86_400_000).toISOString();
}

export type BadgeVariant = 'danger' | 'warning' | 'success' | 'info' | 'secondary';

/** A waiting state's tone (`WAITING_TONE`, a `.badge` class in the prototype) as a Badge variant. */
export function badgeVariant(tone: string): BadgeVariant {
  if (tone === 'danger' || tone === 'bad') return 'danger';
  if (tone === 'warn') return 'warning';
  if (tone === 'ok') return 'success';
  if (tone === 'info') return 'info';
  return 'secondary';
}

/** One source of the open items, for the Inbox screen's filter chips. */
export interface InboxSourceCount {
  /** `InboxItem.source`: a `studio` source's id, or `kit:<slug>/<id>`. */
  source: string;
  /** How its first item is drawn: a chip of reviews or pull requests says so in the person's words. */
  kind: InboxRowKind;
  /** The kit it comes from, for its name; absent for the shell's own sources. */
  kit: InboxItem['kit'] | null;
  count: number;
}

/** The sources of `items` in the order they first appear (the server's), each with its count. */
export function inboxSources(items: readonly InboxItem[]): InboxSourceCount[] {
  const out = new Map<string, InboxSourceCount>();
  for (const item of items) {
    const seen = out.get(item.source);
    if (seen) seen.count += 1;
    else out.set(item.source, { source: item.source, kind: rowKind(item), kit: item.kit ?? null, count: 1 });
  }
  return [...out.values()];
}
