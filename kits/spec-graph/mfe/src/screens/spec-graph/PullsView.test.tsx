import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { service } = vi.hoisted(() => ({ service: {} as Record<string, unknown> }));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
  // The shared kit-absent state reads its own words, the bridge and the shell's screens.
  useScreenTranslations: () => ({ isLoaded: true }),
  useTranslation: () => ({ language: 'en', t: (key: string) => key }),
  useMfeBridge: () => null,
  useSharedProperty: () => null,
}));

import { PullsView } from './PullsView';

const text = (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key);
// The screen's translator also counts (ScreenText); this view does not use it.
const t = Object.assign(text, { count: (key: string, count: number) => `${key} ${count}` }) as unknown as Parameters<
  typeof PullsView
>[0]['t'];
const pull = { id: 'pr6', repo: 'o/r', number: 6, title: 'docs(oagw): point to the decision', url: null, source_branch: 'demo-broken-link' };
const thread = {
  path: 'gears/system/oagw/docs/DESIGN.md',
  line: 124,
  rule: 'link.resolves',
  gate: 'block' as const,
  fingerprints: ['98a8faeda919d466'],
  body: '**Blocking** · A link points at a file that does not exist',
};
const review = { base: 'b'.repeat(40), head: 'h'.repeat(40), count: 1, blocking: 1, dismissed: 0, threads: [thread], outside_diff: [], fingerprints: ['98a8faeda919d466'] };

describe('PullsView', () => {
  beforeEach(() => {
    for (const k of Object.keys(service)) delete service[k];
    service.openPullRequests = () => ({ fetch: () => Promise.resolve({ items: [pull], total: 1 }) });
    service.reviews = () => ({ fetch: () => Promise.resolve({ items: [], total: 0 }) });
    service.runs = () => ({ fetch: () => Promise.resolve({ items: [{ id: 'p', job: 'prepare', state: 'succeeded' }], total: 0 }) });
  });

  it('says Git is not installed where its gear does not answer', async () => {
    service.openPullRequests = () => ({
      fetch: () => Promise.reject(Object.assign(new Error('Request failed with status code 404'), { response: { status: 404, data: '' } })),
    });
    render(<PullsView projectId="p1" repository="o/r" defaultBase="main" t={t} />);
    await waitFor(() => expect(document.querySelector('[data-kit-absent="project-git"]')).toBeTruthy());
    expect(screen.queryByText(/404/)).toBeNull();
  });

  it('reviews a pull request against the base and shows its threads', async () => {
    const reviewCall = vi.fn((..._a: unknown[]) => Promise.resolve({ review, run: null }));
    service.review = (projectId: string) => ({ fetch: (body: unknown) => reviewCall(projectId, body) });
    render(<PullsView projectId="p1" repository="o/r" defaultBase="main" t={t} />);
    fireEvent.change(await screen.findByDisplayValue('main'), { target: { value: 'spec-quality-demo' } });
    fireEvent.click(screen.getByText('review'));
    await waitFor(() =>
      expect(reviewCall).toHaveBeenCalledWith('p1', { base: 'spec-quality-demo', head: 'demo-broken-link', model: false })
    );
    expect(await screen.findByText('gears/system/oagw/docs/DESIGN.md:124')).toBeTruthy();
    expect(screen.getByText(/A link points at a file that does not exist/)).toBeTruthy();
    expect(screen.getByText(/threads_one/)).toBeTruthy();
  });

  it('shows both sides of a contradiction, the pull request own line first, without Markdown', async () => {
    const at = (line: number, quote: string) => ({ section: null, line_start: line, line_end: line, quote });
    const finding = {
      id: 'fp9', rule: 'contradiction.value', detector: 'spec_graph', severity: 'medium', gate: 'advise', title: 'Two values for one thing',
      message: 'The `retention` differs', anchor: at(9, 'kept for **30 days**'), related: [{ path: 'docs/faq.md', anchor: at(5, 'kept for 90 days') }],
      evidence: [], source: 'llm:m', suggestion: { path: 'docs/faq.md', line_start: 5, line_end: 5, text: 'kept for 30 days' },
    };
    const said = {
      ...review,
      threads: [{ path: 'docs/faq.md', line: 5, rule: finding.rule, gate: 'advise', fingerprints: ['fp9'], body: '**Advisory** · x\n- `a`' }],
      documents: [{ path: 'docs/PRD.md', detector: 'spec_graph', findings: [finding] }],
    };
    service.review = () => ({ fetch: () => Promise.resolve({ review: said, run: null }) });
    render(<PullsView projectId="p1" repository="o/r" defaultBase="main" t={t} />);
    fireEvent.click(await screen.findByText('review'));
    expect((await screen.findByText('review_here')).parentElement?.textContent).toBe('review_heredocs/faq.md:5 — «kept for 90 days»');
    expect(screen.getByText('review_there').parentElement?.textContent).toBe('review_theredocs/PRD.md:9 — «kept for 30 days»');
    expect(screen.getByText('The retention differs')).toBeTruthy();
    expect(screen.getByText('suggestion_either {"here":"docs/faq.md:5","other":"docs/PRD.md:9"}')).toBeTruthy();
    expect(screen.getAllByText('gate_advise')).toHaveLength(1);
    expect(screen.getAllByText('contradiction.value')).toHaveLength(1);
  });

  it('does not say model reviews are not prepared once a run read the facts', async () => {
    const at = (run: object) => () => ({ fetch: () => Promise.resolve({ items: [{ id: 'i', job: 'index', state: 'succeeded', ...run }], total: 0 }) });
    service.runs = ({ job }: { job: string }) => at({ result: job === 'index' ? { facts: 12 } : null, state: job === 'index' ? 'succeeded' : 'failed' })();
    const { unmount } = render(<PullsView projectId="p1" repository="o/r" defaultBase="main" t={t} />);
    await screen.findByText('review');
    await new Promise((r) => setTimeout(r, 0));
    expect(screen.queryByText('pulls_not_prepared')).toBeNull();
    unmount();
    // an index of the structure alone read none
    service.runs = ({ job }: { job: string }) => at({ result: {}, state: job === 'index' ? 'succeeded' : 'failed' })();
    render(<PullsView projectId="p1" repository="o/r" defaultBase="main" t={t} />);
    expect(await screen.findByText('pulls_not_prepared')).toBeTruthy();
  });

  it('follows a model review run to its end', async () => {
    const states = ['running', 'succeeded'];
    service.review = () => ({
      fetch: () => Promise.resolve({ review: null, run: { id: 'r1', job: 'review', state: 'queued', error: null, result: null } }),
    });
    service.run = () => ({
      fetch: () => {
        const state = states.shift() ?? 'succeeded';
        return Promise.resolve({
          run: {
            id: 'r1',
            job: 'review',
            state,
            error: null,
            result: state === 'succeeded' ? review : null,
          },
        });
      },
    });
    render(<PullsView projectId="p1" repository="o/r" defaultBase="spec-quality-demo" t={t} />);
    fireEvent.click(await screen.findByText('review_model'));
    expect(await screen.findByText('gears/system/oagw/docs/DESIGN.md:124')).toBeTruthy();
  });

  it('lists only the repository the graph reads, so the same branch elsewhere is not reviewed', async () => {
    const other = { ...pull, id: 'pr9', repo: 'acme/other', number: 9, title: 'the same branch in another repository' };
    service.openPullRequests = () => ({ fetch: () => Promise.resolve({ items: [other, pull], total: 2 }) });
    const reviewCall = vi.fn((..._a: unknown[]) => Promise.resolve({ review, run: null }));
    service.review = (projectId: string) => ({ fetch: (body: unknown) => reviewCall(projectId, body) });
    render(<PullsView projectId="p1" repository="O/R" defaultBase="main" t={t} />);
    expect(await screen.findByText('#6')).toBeTruthy();
    expect(screen.queryByText('#9')).toBeNull();
    expect(screen.getByText(/pulls_other_repos/)).toBeTruthy();
    // One pull request listed: one Review button, and it reviews #6's branch.
    expect(screen.getAllByText('review')).toHaveLength(1);
    fireEvent.click(screen.getByText('review'));
    await waitFor(() =>
      expect(reviewCall).toHaveBeenCalledWith('p1', { base: 'main', head: 'demo-broken-link', model: false })
    );
  });

  it('lists none when the repository the graph reads is not known', async () => {
    render(<PullsView projectId="p1" repository={null} defaultBase="main" t={t} />);
    expect(await screen.findByText('pulls_no_repository')).toBeTruthy();
    expect(screen.queryByText('#6')).toBeNull();
  });

  it('says so when the project has no open pull request', async () => {
    service.openPullRequests = () => ({ fetch: () => Promise.resolve({ items: [], total: 0 }) });
    render(<PullsView projectId="p1" repository="o/r" defaultBase="main" t={t} />);
    expect(await screen.findByText(/no_pulls/)).toBeTruthy();
  });

  it('shows the latest review again after a reload, and says when reviews are not prepared', async () => {
    service.runs = () => ({ fetch: () => Promise.resolve({ items: [], total: 0 }) });
    service.reviews = () => ({
      fetch: () =>
        Promise.resolve({
          total: 1,
          items: [{ kind: 'review', base: 'main', head: pull.source_branch, at: '2026-11-26T12:00:00Z', result: review }],
        }),
    });
    render(<PullsView projectId="p1" repository="o/r" defaultBase="main" t={t} />);
    expect(await screen.findByText('pulls_not_prepared')).toBeTruthy();
    fireEvent.click(await screen.findByText(/last_review/));
    expect(await screen.findByText('gears/system/oagw/docs/DESIGN.md:124')).toBeTruthy();
  });

  it('picks up a model review still going and follows it, showing its stage', async () => {
    let reads = 0;
    service.reviews = () => ({
      fetch: () =>
        Promise.resolve({
          total: 1,
          items: [
            {
              kind: 'model',
              base: 'main',
              head: pull.source_branch,
              at: '2026-11-26T12:00:00Z',
              run: { id: 'r7', job: 'review', state: 'running', error: null, result: null, progress: { stage: 'facts', done: 3, total: 9 } },
            },
          ],
        }),
    });
    service.run = () => ({
      fetch: () => {
        reads += 1;
        const slow = (v: unknown) => new Promise((ok) => setTimeout(() => ok(v), reads < 2 ? 300 : 0));
        return slow({
          run:
            reads < 2
              ? { id: 'r7', job: 'review', state: 'running', error: null, result: null, progress: { stage: 'embeddings', done: 64, total: 900 } }
              : { id: 'r7', job: 'review', state: 'succeeded', error: null, result: review },
        });
      },
    });
    render(<PullsView projectId="p1" repository="o/r" defaultBase="main" t={t} />);
    expect(await screen.findByText(/reviewing_model_at/)).toBeTruthy();
    expect(await screen.findByText('gears/system/oagw/docs/DESIGN.md:124')).toBeTruthy();
    expect(reads).toBe(2);
  });

  it('a resumed run that ends is the saved model review after it, not a run still going', async () => {
    service.reviews = () => ({
      fetch: () =>
        Promise.resolve({
          total: 1,
          items: [
            {
              kind: 'model',
              base: 'main',
              head: pull.source_branch,
              at: '2026-11-26T12:00:00Z',
              run: { id: 'r7', job: 'review', state: 'running', error: null, result: null, progress: null },
            },
          ],
        }),
    });
    service.run = () => ({
      fetch: () =>
        Promise.resolve({
          run: { id: 'r7', job: 'review', state: 'succeeded', error: null, result: review },
        }),
    });
    const second = { ...pull, id: 'pr7', number: 7, title: 'another', source_branch: 'other' };
    service.openPullRequests = () => ({ fetch: () => Promise.resolve({ items: [pull, second], total: 2 }) });
    service.review = () => ({ fetch: () => Promise.resolve({ review: { ...review, threads: [] } }) });
    render(<PullsView projectId="p1" repository="o/r" defaultBase="main" t={t} />);
    expect(await screen.findByText('gears/system/oagw/docs/DESIGN.md:124')).toBeTruthy();
    // another pull's review takes the card: the first pull's saved model review shows again
    fireEvent.click(screen.getAllByText('review')[1]);
    const saved = await screen.findByText(/^last_model /);
    expect(saved.textContent).not.toContain('last_running');
    expect(saved.textContent).toContain('threads_one');
  });

  it('resumes a run on the pull of the repository the graph reads, not a same-named branch elsewhere', async () => {
    const other = { ...pull, id: 'pr9', repo: 'x/y', number: 9 };
    service.openPullRequests = () => ({ fetch: () => Promise.resolve({ items: [other, pull], total: 2 }) });
    service.reviews = () => ({
      fetch: () =>
        Promise.resolve({
          total: 1,
          items: [{ kind: 'model', base: 'main', head: pull.source_branch, at: 'z',
                    run: { id: 'r7', job: 'review', state: 'running', error: null, result: null } }],
        }),
    });
    service.run = () => ({
      fetch: () => Promise.resolve({ run: { id: 'r7', job: 'review', state: 'succeeded', error: null, result: { ...review } } }),
    });
    render(<PullsView projectId="p1" repository="o/r" defaultBase="main" t={t} />);
    const card = await screen.findByText(/^review_of /);
    expect(card.textContent).toContain('"number":6');
  });

  it('keeps a review finished here when the saved reviews answer later', async () => {
    let answer: (v: unknown) => void = () => undefined;
    service.reviews = () => ({ fetch: () => new Promise((ok) => (answer = ok)) });
    const second = { ...pull, id: 'pr7', number: 7, title: 'another', source_branch: 'other' };
    service.openPullRequests = () => ({ fetch: () => Promise.resolve({ items: [pull, second], total: 2 }) });
    service.review = () => ({ fetch: () => Promise.resolve({ review }) });
    render(<PullsView projectId="p1" repository="o/r" defaultBase="main" t={t} />);
    fireEvent.click((await screen.findAllByText('review'))[0]);
    expect(await screen.findByText('gears/system/oagw/docs/DESIGN.md:124')).toBeTruthy();
    answer({ items: [], total: 0 });
    await new Promise((ok) => setTimeout(ok, 0));
    // another pull's review takes the card: the first pull's saved review is still offered
    fireEvent.click(screen.getAllByText('review')[1]);
    expect(await screen.findByText(/^last_review /)).toBeTruthy();
  });

  it('follows a saved run again when its review is chosen after a failed read', async () => {
    let reads = 0;
    service.reviews = () => ({
      fetch: () =>
        Promise.resolve({
          total: 1,
          items: [{ kind: 'model', base: 'main', head: pull.source_branch, at: '2026-11-26T12:00:00Z',
                    run: { id: 'r7', job: 'review', state: 'running', error: null, result: null, progress: null } }],
        }),
    });
    service.run = () => ({
      fetch: () => {
        reads += 1;
        return reads === 1
          ? Promise.reject(new Error('read failed'))
          : Promise.resolve({ run: { id: 'r7', job: 'review', state: 'succeeded', error: null, result: { ...review } } });
      },
    });
    render(<PullsView projectId="p1" repository="o/r" defaultBase="main" t={t} />);
    expect(await screen.findByText('read failed')).toBeTruthy();
    fireEvent.click(await screen.findByText(/^last_model /));
    expect(await screen.findByText('gears/system/oagw/docs/DESIGN.md:124')).toBeTruthy();
    expect(reads).toBe(2);
  });
});
