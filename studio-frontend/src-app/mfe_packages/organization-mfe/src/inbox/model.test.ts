// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { badgeVariant, inboxSources, pullOf, reviewOf, rowKind, snoozeUntil } from './model';
import type { InboxItem } from './types';

const item = (source: string, record: Record<string, unknown>): InboxItem => ({
  key: 'k',
  source,
  workspace_id: 'w1',
  workspace_name: 'Main',
  title: 't',
  url: null,
  due_at: null,
  overdue: false,
  record,
});

describe('inbox model', () => {
  it('tells a review row from a pull request row by its record, whatever its source is called', () => {
    expect(reviewOf(item('reviews', { id: 'r1', title: 'Spec', requested_by: 'u1' }))?.id).toBe('r1');
    expect(reviewOf(item('pulls', { id: 'p1', number: 4, waiting: 'review' }))).toBeNull();
    expect(pullOf(item('pulls', { id: 'p1', number: 4, waiting: 'review' }))?.id).toBe('p1');
    expect(pullOf(item('reviews', { id: 'r1', requested_by: 'u1' }))).toBeNull();
    expect(rowKind(item('reviews', { id: 'r1', requested_by_name: 'Ann' }))).toBe('review');
    expect(rowKind(item('failed-runs', { id: 'run1' }))).toBe('other');
  });

  it("draws a kit's own row by its title, whatever its record holds", () => {
    expect(rowKind(item('kit:x/y', { id: 'r1', requested_by: 'u1' }))).toBe('other');
    expect(rowKind(item('kit:x/z', { id: 'p1', number: 4, waiting: 'review' }))).toBe('other');
  });

  it('does not read a pull request without its waiting state as one', () => {
    expect(pullOf(item('pulls', { id: 'p1', number: 4 }))).toBeNull();
  });

  it('counts the sources in their first order, each with how its rows are drawn', () => {
    const items = [
      item('reviews', { requested_by: 'u1' }),
      item('kit:x/y', {}),
      item('reviews', { requested_by: 'u2' }),
    ];
    expect(inboxSources(items)).toEqual([
      { source: 'reviews', kind: 'review', kit: null, count: 2 },
      { source: 'kit:x/y', kind: 'other', kit: null, count: 1 },
    ]);
  });

  it('ends a snooze a day later', () => {
    expect(snoozeUntil(new Date('2026-11-10T08:00:00Z'), 1)).toBe('2026-11-11T08:00:00.000Z');
  });

  it('maps the prototype tones to badge variants', () => {
    expect(badgeVariant('danger')).toBe('danger');
    expect(badgeVariant('warn')).toBe('warning');
    expect(badgeVariant('ok')).toBe('success');
    expect(badgeVariant('info')).toBe('info');
    expect(badgeVariant('neutral')).toBe('secondary');
  });
});
