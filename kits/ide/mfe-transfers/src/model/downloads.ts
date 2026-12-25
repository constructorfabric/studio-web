/**
 * What the "Downloads to review" block computes, with no IO: a size in the
 * reader's units, a hash short enough for a line, the oldest request first, and
 * whether a decision may be sent.
 */

import type { DecisionAction, Download } from '../api/TransfersApiService';

/** A size as the reader takes it in: bytes, KiB or MiB, one decimal past bytes. */
export function sizeText(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 1024) return `${Math.max(0, Math.round(bytes || 0))} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
}

/** The hash's first twelve characters, the whole one in the title. */
export function shortHash(sha256: string): string {
  return sha256.length > 12 ? `${sha256.slice(0, 12)}…` : sha256;
}

/** The oldest request first: it has waited longest. */
export function byAge(items: readonly Download[]): Download[] {
  return [...items].sort((a, b) => (a.requested_at ?? '').localeCompare(b.requested_at ?? ''));
}

/** A decline says why; an approval needs nothing. The note as it is sent, or null when it may not be. */
export function decisionNote(action: DecisionAction, note: string): string | null | undefined {
  const trimmed = note.trim();
  if (action === 'decline') return trimmed ? trimmed : null;
  return trimmed || undefined;
}
