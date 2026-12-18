import { describe, expect, it } from 'vitest';
import type { ActivityDocument, ActivityEvent } from '../api/types';
import {
  countOf,
  dayOf,
  isFailed,
  isMergeRequest,
  keptEvents,
  numberOf,
  recordedAt,
  repoName,
  searchText,
  shownKind,
  summaryOf,
  threadsOf,
} from './activity';

// Midday, so the local day is the same whatever the zone the tests run in.
const at = (day: string, hour = 12) => `${day}T${String(hour).padStart(2, '0')}:00:00Z`;

const check = (id: string, recorded: string | null = null, extra: Partial<ActivityEvent> = {}): ActivityEvent => ({
  id,
  kind: 'check',
  event: 'Document checked',
  subject: `doc-${id}.md`,
  by: 'leak',
  recorded,
  severity: null,
  document_id: `d-${id}`,
  by_bot: false,
  ...extra,
});
const comment = (id: string, extra: Partial<ActivityEvent> = {}): ActivityEvent => ({
  id,
  kind: 'comment',
  event: 'Comment',
  subject: '#10',
  by: 'ann',
  recorded: at('2026-11-01'),
  document_id: 'pr10',
  by_bot: false,
  text: `said ${id}`,
  ...extra,
});

const pr10: ActivityDocument = {
  id: 'pr10',
  kind: 'pull_request',
  number: 10,
  title: 'Add the parser',
  url: 'https://git.example/g/app/pull/10',
  repo: 'g/app',
};
const mr11: ActivityDocument = {
  id: 'mr11',
  kind: 'pull_request',
  number: 11,
  title: 'Fix the build',
  url: 'https://git.example/g/app/-/merge_requests/11',
  repo: 'g/app',
};
const docs = new Map([pr10, mr11].map((d) => [d.id, d]));

describe('threadsOf: one row per document per day', () => {
  it('folds a day of comments on one document into one row, people first and each once', () => {
    const rows = threadsOf(
      [
        comment('3', { by: 'ci-bot', by_bot: true, recorded: at('2026-11-01', 14) }),
        comment('2', { by: 'bob', recorded: at('2026-11-01', 13) }),
        comment('1', { recorded: at('2026-11-01', 12) }),
        comment('0', { recorded: at('2026-11-01', 11) }),
      ],
      docs
    );
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({
      kind: 'comment',
      day: '2026-11-01',
      document: pr10,
      people: ['bob', 'ann', 'ci-bot'],
      bots: ['ci-bot'],
      latest: at('2026-11-01', 14),
      failed: 0,
    });
    expect(rows[0].events.map((e) => e.id)).toEqual(['3', '2', '1', '0']);
  });

  it('keeps documents and days apart, the most recently active first', () => {
    const rows = threadsOf(
      [
        comment('a', { recorded: at('2026-11-03') }),
        comment('b', { document_id: 'mr11', recorded: at('2026-11-02') }),
        comment('c', { recorded: at('2026-11-01') }),
      ],
      docs
    );
    expect(rows.map((r) => [r.document?.id, r.day])).toEqual([
      ['pr10', '2026-11-03'],
      ['mr11', '2026-11-02'],
      ['pr10', '2026-11-01'],
    ]);
  });

  it('a comment on nothing known is a row of its own', () => {
    const rows = threadsOf([comment('a', { document_id: null }), comment('b', { document_id: null })], docs);
    expect(rows).toHaveLength(2);
    expect(rows[0].document).toBeNull();
  });

  it('folds a day of checks into one row, counting the failed ones', () => {
    const rows = threadsOf(
      [
        check('a', at('2026-11-01', 10)),
        check('b', at('2026-11-01', 11), { by: 'purpose', severity: 'high' }),
        check('c', at('2026-10-30')),
      ],
      docs
    );
    expect(rows).toHaveLength(2);
    expect(rows[0]).toMatchObject({ kind: 'check', people: ['leak', 'purpose'], failed: 1, document: null });
    expect(rows[0].events).toHaveLength(2);
  });

  it('counts a failed gate as failed, and a clean or some verdict not', () => {
    expect(isFailed({ severity: 'gate-failed' })).toBe(true);
    expect(isFailed({ severity: 'high' })).toBe(true);
    expect(isFailed({ severity: 'some' })).toBe(false);
    expect(isFailed({ severity: null })).toBe(false);
  });

  it('names the document of a day with one check', () => {
    const doc: ActivityDocument = { id: 'd-a', kind: 'document', title: 'prd.md' };
    const rows = threadsOf([check('a', at('2026-11-01'))], new Map([[doc.id, doc]]));
    expect(rows[0].document).toEqual(doc);
  });
});

describe('which events show', () => {
  const feed = [check('a'), comment('x'), comment('y', { by: 'ci-bot', by_bot: true })];

  it('opens on Comments when there are any, else on everything', () => {
    expect(shownKind(undefined, feed)).toBe('comment');
    expect(shownKind(undefined, [check('a')])).toBe('all');
    expect(shownKind('check', feed)).toBe('check');
    expect(shownKind('nonsense', feed)).toBe('comment');
  });

  it('counts each kind, and keeps bots only when asked', () => {
    expect(countOf(feed, 'comment')).toBe(2);
    expect(countOf(feed, 'check')).toBe(1);
    expect(keptEvents(feed, 'comment', false).map((e) => e.id)).toEqual(['x']);
    expect(keptEvents(feed, 'comment', true).map((e) => e.id)).toEqual(['x', 'y']);
    expect(keptEvents(feed, 'all', false).map((e) => e.id)).toEqual(['a', 'x']);
  });

  it('searches the document, the people and what they said', () => {
    const [row] = threadsOf([comment('1', { text: 'the lexer leaks' })], docs);
    const text = searchText(row).join(' ');
    expect(text).toContain('Add the parser');
    expect(text).toContain('#10');
    expect(text).toContain('ann');
    expect(text).toContain('the lexer leaks');
  });

  it('dates an undated row as the oldest, and an undated event has no day', () => {
    expect(recordedAt({ recorded: null })).toBe(-Infinity);
    expect(recordedAt({ recorded: '2026-11-01T00:00:00Z' })).toBe(Date.parse('2026-11-01T00:00:00Z'));
    expect(dayOf(null)).toBe('');
  });
});

describe('a document as a reader knows it', () => {
  it('writes a merge request !N and the rest #N', () => {
    expect(isMergeRequest(mr11)).toBe(true);
    expect(numberOf(mr11)).toBe('!11');
    expect(numberOf(pr10)).toBe('#10');
    expect(numberOf({ id: 'd', kind: 'document', title: 'prd.md' })).toBe('');
  });

  it('names a repository by the last part of its path', () => {
    expect(repoName('group/sub/app')).toBe('app');
    expect(repoName(null)).toBe('');
  });
});

describe('summaryOf: the last week, people only', () => {
  const now = Date.parse(at('2026-11-08'));
  it('counts comments and checks, the busiest documents and people, and leaves bots and older events out', () => {
    const s = summaryOf(
      [
        comment('1', { recorded: at('2026-11-07') }),
        comment('2', { recorded: at('2026-11-07'), by: 'bob' }),
        comment('3', { recorded: at('2026-11-06'), by: 'bob', document_id: 'mr11' }),
        comment('4', { recorded: at('2026-11-06'), by: 'ci-bot', by_bot: true, document_id: 'mr11' }),
        comment('5', { recorded: at('2026-11-06'), by: 'ci-bot', by_bot: true, document_id: 'mr11' }),
        comment('old', { recorded: at('2026-10-01'), by: 'carl' }),
        check('a', at('2026-11-07'), { severity: 'high' }),
      ],
      docs,
      now
    );
    expect(s.comments).toBe(3);
    expect(s.checks).toBe(1);
    expect(s.failed).toBe(1);
    expect(s.documents.map((d) => [d.item.id, d.count])).toEqual([
      ['pr10', 2],
      ['mr11', 1],
    ]);
    expect(s.people.map((p) => [p.item, p.count])).toEqual([
      ['bob', 2],
      ['ann', 1],
    ]);
  });
});
