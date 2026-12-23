import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubResizeObserver } from '@constructor-studio/shell-sdk/testing';
import type { ScreenText } from '@constructor-studio/mfe-shared';

// The kit's DataGrid measures its header.
stubResizeObserver();

beforeAll(() => {
  // jsdom has none, and the kit's filter tags build one on a click.
  globalThis.PointerEvent ??= MouseEvent as unknown as typeof PointerEvent;
});

const { service } = vi.hoisted(() => ({ service: {} as Record<string, unknown> }));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
}));

import { ActivityScreen } from './ActivityScreen';

const t = Object.assign(
  (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key),
  { count: (key: string, n: number) => `${key}:${n}` }
) as unknown as ScreenText;

const feed = (items: unknown[] | Error, documents: unknown[] = []) => () => ({
  fetch: () =>
    items instanceof Error ? Promise.reject(items) : Promise.resolve({ items, total: items.length, included: { documents } }),
});

const check = (id: string, subject = `doc-${id}.md`) => ({
  id,
  kind: 'check',
  event: 'Document checked',
  subject,
  by: 'leak',
  recorded: '2026-11-01T10:00:00Z',
  document_id: `d-${id}`,
});
const comment = (id: string, extra: Record<string, unknown> = {}) => ({
  id,
  kind: 'comment',
  event: 'Comment',
  subject: 'README.md',
  by: 'ann',
  recorded: null,
  ...extra,
});
const pr = {
  id: 'pr7',
  kind: 'pull_request',
  number: 7,
  title: 'Add the parser',
  url: 'https://git.example/g/app/pull/7',
  repo: 'g/app',
  state: 'open',
};
const onPr = (id: string, by: string, extra: Record<string, unknown> = {}) =>
  comment(id, { subject: '#7', by, document_id: 'pr7', recorded: '2026-11-01T12:00:00Z', text: `words of ${id}`, ...extra });

/** A feed answered a page at a time: each answer by the cursor it is asked with (`first` for none), and the cursors asked. */
const paged = (answers: Record<string, unknown>) => {
  const asked: (string | null)[] = [];
  const read = ({ cursor }: { cursor?: string | null }) => ({
    fetch: () => {
      asked.push(cursor ?? null);
      return Promise.resolve(answers[cursor ?? 'first']);
    },
  });
  return { read, asked };
};

/** Chooses a kind in the grid's filter. */
async function chooseKind(name: string) {
  fireEvent.click(screen.getByRole('button', { name: /which_events/ }));
  fireEvent.click(await screen.findByRole('radio', { name }));
}

describe('Project › Activity', () => {
  beforeEach(() => {
    window.history.replaceState(null, '', '/projects/activity');
  });
  afterEach(cleanup);

  it('opens on the comments when there are any, with both counts in the header', async () => {
    service.activity = feed([check('a'), comment('x')]);
    render(<ActivityScreen projectId="p1" t={t} language="en" />);
    await waitFor(() => expect(screen.getByText('comments:1')).toBeTruthy());
    expect(screen.getByText('checks:1')).toBeTruthy();
    expect(document.querySelector('[data-list-grid="activity"]')).toBeTruthy();
    expect(await screen.findByText('README.md')).toBeTruthy();
    await waitFor(() => expect(screen.queryByText('checks_run:1')).toBeNull());
    await waitFor(() => expect(window.location.search).toContain('act.f.kind=comment'));
  });

  it('switches to everything, and keeps the choice in the address', async () => {
    service.activity = feed([check('a'), comment('x')]);
    render(<ActivityScreen projectId="p1" t={t} language="en" />);
    await screen.findByText('README.md');
    await chooseKind('kind_all');
    expect(await screen.findByText('checks:1 ▾')).toBeTruthy();
    await waitFor(() => expect(window.location.search).toContain('act.f.kind=all'));
  });

  it('opens on the kind the address names', async () => {
    window.history.replaceState(null, '', '/projects/activity?act.f.kind=check');
    service.activity = feed([check('a'), comment('x')]);
    render(<ActivityScreen projectId="p1" t={t} language="en" />);
    expect(await screen.findByText('checks:1 ▾')).toBeTruthy();
    await waitFor(() => expect(screen.queryByText('README.md')).toBeNull());
  });

  it('links to review in the current project', async () => {
    const original = window.location.href;
    try {
      window.history.replaceState(null, '', '/?screen=projects;org=o1;workspace=w1;project=p1;section=activity');
      service.activity = feed([onPr('c1', 'reviewer')], [pr]);
      render(<ActivityScreen projectId="p1" t={t} language="en" />);
      const title = await screen.findByText('Add the parser');
      expect(title.closest('a')?.getAttribute('href')).toBe(
        '?screen=projects;org=o1;workspace=w1;project=p1;section=pull-requests&repo=g%2Fapp&number=7'
      );
    } finally {
      window.history.replaceState(null, '', original);
    }
  });

  it('folds a day of checks into one row that opens to its documents in place, under that row', async () => {
    service.activity = feed([check('a'), check('b'), check('c')]);
    render(<ActivityScreen projectId="p1" t={t} language="en" />);
    await screen.findByText('checks_run:3');
    expect(screen.queryByText('doc-b.md')).toBeNull();
    const toggle = document.querySelector('[data-activity-run-toggle]') as HTMLElement;
    fireEvent.click(toggle);
    expect(screen.getByText('doc-b.md')).toBeTruthy();
    const detail = document.querySelector('[data-list-grid="activity"] [data-activity-run]')?.closest('tr');
    expect(detail?.hasAttribute('data-grid-row-detail')).toBe(true);
    expect(detail?.previousElementSibling).toBe(toggle.closest('tr'));
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
  });

  it('folds a document’s comments into one row with its title, link and people, and opens to each comment', async () => {
    service.activity = feed([onPr('c3', 'bob'), onPr('c2', 'ann'), onPr('c1', 'bob')], [pr]);
    render(<ActivityScreen projectId="p1" t={t} language="en" />);
    const title = await screen.findByText('Add the parser');
    expect(title.closest('a')?.getAttribute('href')).toBe('https://git.example/g/app/pull/7');
    expect(screen.getByText('#7')).toBeTruthy();
    expect(screen.getByText('app')).toBeTruthy();
    expect(screen.getByText('comments:3 ▾')).toBeTruthy();
    expect(document.querySelectorAll('[data-activity-row]')).toHaveLength(1);
    const people = document.querySelector('[data-activity-row]')?.closest('tr')?.textContent ?? '';
    expect(people).toContain('bob');
    expect(people).toContain('ann');
    fireEvent.click(document.querySelector('[data-activity-run-toggle]') as HTMLElement);
    expect(screen.getByText('“words of c2”')).toBeTruthy();
  });

  it('names a target the sync did not keep by its number, linked to its page', async () => {
    const kept = { id: 'r1#9', kind: 'issue', number: 9, url: 'https://git.example/g/app/issues/9', repo: 'g/app' };
    service.activity = feed([comment('c1', { subject: '#9', document_id: 'r1#9', text: 'hello' })], [kept]);
    render(<ActivityScreen projectId="p1" t={t} language="en" />);
    const number = await screen.findByText('#9');
    expect(number.closest('a')?.getAttribute('href')).toBe('https://git.example/g/app/issues/9');
    expect(screen.getByText('tag_issue')).toBeTruthy();
  });

  it('hides comments by bots until Show bots is on, and marks them', async () => {
    service.activity = feed([onPr('c2', 'ci-bot', { by_bot: true }), comment('c1', { subject: '#9', document_id: null, by: 'project_1_bot_x', by_bot: true })], [pr]);
    render(<ActivityScreen projectId="p1" t={t} language="en" />);
    expect(await screen.findByText('no_matches')).toBeTruthy();
    expect(screen.queryByText('Add the parser')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: /show_bots/ }));
    expect(await screen.findByText('Add the parser')).toBeTruthy();
    expect(document.querySelectorAll('[data-activity-bot]').length).toBeGreaterThan(0);
  });

  it('sums up the last week: comments, the most discussed documents and people', async () => {
    const recent = new Date(Date.now() - 86_400_000).toISOString();
    service.activity = feed([onPr('c2', 'bob', { recorded: recent }), onPr('c1', 'ann', { recorded: recent })], [pr]);
    render(<ActivityScreen projectId="p1" t={t} language="en" />);
    await screen.findByText('comments:2 ▾');
    const summary = document.querySelector('[data-activity-summary]') as HTMLElement;
    expect(summary.textContent).toContain('comments:2');
    expect(summary.textContent).toContain('Add the parser');
    expect(summary.textContent).toContain('bob');
  });

  it('searches documents, people and words, and says when nothing matched', async () => {
    service.activity = feed([check('a'), check('b', 'special.md'), onPr('c1', 'ann'), comment('x')], [pr]);
    render(<ActivityScreen projectId="p1" t={t} language="en" />);
    await screen.findByText('README.md');
    await chooseKind('kind_all');
    await screen.findByText('checks_run:2');
    fireEvent.change(screen.getByPlaceholderText('search'), { target: { value: 'special' } });
    await waitFor(() => expect(screen.queryByText('README.md')).toBeNull());
    expect(screen.getByText('checks_run:2')).toBeTruthy();
    fireEvent.change(screen.getByPlaceholderText('search'), { target: { value: 'words of c1' } });
    expect(await screen.findByText('Add the parser')).toBeTruthy();
    fireEvent.change(screen.getByPlaceholderText('search'), { target: { value: 'nothing-like-it' } });
    expect(await screen.findByText('no_matches')).toBeTruthy();
    fireEvent.click(screen.getByText('clear_search'));
    // Clear search drops the kind too: everything shows.
    expect(await screen.findByText('README.md')).toBeTruthy();
    expect(screen.getByText('checks_run:2')).toBeTruthy();
  });

  it('holds the first page, says how much of the feed that is, and reads older pages on Show older', async () => {
    const { read, asked } = paged({
      first: { items: [onPr('c2', 'bob')], total: 2, included: { documents: [pr] }, next_cursor: 'k1' },
      k1: { items: [onPr('c1', 'ann')], total: 2, included: { documents: [pr] } },
    });
    service.activity = read;
    render(<ActivityScreen projectId="p1" t={t} language="en" />);
    expect(await screen.findByText('comments:1 ▾')).toBeTruthy();
    expect(screen.getByText('shown_of {"shown":1,"total":2}')).toBeTruthy();
    expect(asked).toEqual([null]);
    fireEvent.click(screen.getByRole('button', { name: 'show_older' }));
    expect(await screen.findByText('comments:2 ▾')).toBeTruthy();
    expect(asked).toEqual([null, 'k1']);
    expect(screen.getByText('comments:2')).toBeTruthy();
    // Everything is here: nothing older to offer.
    expect(screen.queryByRole('button', { name: 'show_older' })).toBeNull();
    expect(document.querySelector('[data-activity-older]')).toBeNull();
  });

  it('reads on by itself while the pages are still inside the summary’s week', async () => {
    const recent = new Date(Date.now() - 86_400_000).toISOString();
    const { read, asked } = paged({
      first: { items: [onPr('c3', 'bob', { recorded: recent })], total: 4, included: { documents: [pr] }, next_cursor: 'k1' },
      k1: { items: [onPr('c2', 'ann', { recorded: recent })], total: 4, included: { documents: [pr] }, next_cursor: 'k2' },
      k2: { items: [onPr('c1', 'ann')], total: 4, included: { documents: [pr] }, next_cursor: 'k3' },
    });
    service.activity = read;
    render(<ActivityScreen projectId="p1" t={t} language="en" />);
    await waitFor(() => expect(document.querySelector('[data-activity-summary]')).toBeTruthy());
    // The third page ends before the week: the reading stops there.
    expect(asked).toEqual([null, 'k1', 'k2']);
    expect((document.querySelector('[data-activity-summary]') as HTMLElement).textContent).toContain('comments:2');
    expect(screen.getByText('shown_of {"shown":3,"total":4}')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'show_older' })).toBeTruthy();
  });

  it('says older pages could not be read, and keeps what it holds', async () => {
    const { read } = paged({
      first: { items: [onPr('c2', 'bob')], total: 2, included: { documents: [pr] }, next_cursor: 'k1' },
    });
    service.activity = (params: { cursor?: string | null }) =>
      params.cursor ? { fetch: () => Promise.reject(new Error('ingest is down')) } : read(params);
    render(<ActivityScreen projectId="p1" t={t} language="en" />);
    await screen.findByText('comments:1 ▾');
    fireEvent.click(screen.getByRole('button', { name: 'show_older' }));
    await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('ingest is down'));
    expect(screen.getByText('comments:1 ▾')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'show_older' })).toBeTruthy();
  });

  it('says nothing is recorded yet, and where records come from', async () => {
    service.activity = feed([]);
    render(<ActivityScreen projectId="p1" t={t} language="en" />);
    expect(await screen.findByText('empty_title')).toBeTruthy();
    expect(screen.getByText('empty_body')).toBeTruthy();
    expect(document.querySelector('[data-activity-empty]')).toBeTruthy();
  });

  it('says the feed could not be read, with the gear’s words, and tries again', async () => {
    service.activity = feed(new Error('ingest is down'));
    render(<ActivityScreen projectId="p1" t={t} language="en" />);
    await waitFor(() => screen.getByRole('alert'));
    expect(screen.getByRole('alert').textContent).toContain('ingest is down');
    expect(screen.queryByText('empty_title')).toBeNull();
    service.activity = feed([comment('x')]);
    fireEvent.click(screen.getByText('retry'));
    expect(await screen.findByText('README.md')).toBeTruthy();
    expect(screen.queryByRole('alert')).toBeNull();
  });
});
