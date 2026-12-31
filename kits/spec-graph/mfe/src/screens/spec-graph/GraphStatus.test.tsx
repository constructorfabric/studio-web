import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

const { service } = vi.hoisted(() => ({ service: {} as Record<string, unknown> }));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
}));

import type { Run } from '../../api/types';
import { GraphStatus, runLine } from './GraphStatus';

/** How often GraphStatus reads a run that goes on (GraphStatus.tsx). */
const POLL_MS = 4000;
const t = ((key: string) => key) as unknown as Parameters<typeof runLine>[1];
const run = (progress: Run['progress']): Run => ({ id: 'r', job: 'review', state: 'running', error: null, result: null, progress });

describe('runLine', () => {
  it('names the stage and its count, or that the cache had it all', () => {
    expect(runLine(run({ stage: 'judging', done: 3, total: 10 }), t)).toBe('stage_judging 3/10');
    expect(runLine(run({ stage: 'embeddings', done: 0, total: 0 }), t)).toBe('stage_embeddings stage_cached');
    expect(runLine(run({ stage: 'embeddings_cache' }), t)).toBe('stage_embeddings_cache');
    expect(runLine(run(null), t)).toBe('state_running');
  });
});

describe('GraphStatus', () => {
  it('says when passages were paired by names alone, and that not every pair was judged', async () => {
    const done = { id: 'r8', job: 'contradictions', state: 'succeeded', error: null, revision: 'abcdef1234567890',
                   result: { confirmed: 2, judged: 9, pairs: 40, embeddings: false }, progress: null };
    Object.assign(service, {
      runs: ({ job }: { job: string }) => ({
        fetch: () => Promise.resolve({ items: job === 'contradictions' ? [done] : [], total: 0 }),
      }),
    });
    render(<GraphStatus projectId="p1" nodes={10} onChanged={() => undefined} t={t} />);
    expect(await screen.findByText(/status_by_names/)).toBeTruthy();
    expect(screen.getByText(/check_judged/)).toBeTruthy();
  });

  it("counts a model's findings as the list has them, whichever judge found them", async () => {
    const said = ((key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key)) as unknown as typeof t;
    const done = { id: 'r8', job: 'realization', state: 'succeeded', error: null, revision: 'abcdef1234567890', result: { confirmed: 2 }, progress: null };
    Object.assign(service, {
      runs: ({ job }: { job: string }) => ({
        fetch: () => Promise.resolve({ items: job === 'realization' ? [done] : [], total: 0 }),
      }),
    });
    render(<GraphStatus projectId="p1" nodes={10} onChanged={() => undefined} byModel={63} t={said} />);
    expect(await screen.findByText('check_findings {"count":63}')).toBeTruthy();
  });

  it('cancels all that is left, the last asked for first', async () => {
    const cancel = vi.fn((..._a: unknown[]) => Promise.resolve({ run: { id: 'r1', state: 'cancelled' } }));
    const running = { id: 'r1', job: 'index', state: 'running', error: null, result: null, progress: { stage: 'facts', done: 3, total: 9 } };
    Object.assign(service, {
      runs: ({ job }: { job: string }) => ({ fetch: () => Promise.resolve({ items: job === 'index' ? [running] : job === 'realization' ? [{ ...running, id: 'r2', job, state: 'queued', progress: null }] : [], total: 0 }) }),
      cancelRun: (_p: string, id: string) => ({ fetch: () => cancel(id) }),
    });
    render(<GraphStatus projectId="p1" nodes={10} onChanged={() => undefined} t={t} />);
    expect(await screen.findByText(/build_facts: stage_facts 3\/9/)).toBeTruthy();
    fireEvent.click(screen.getByText('run_cancel'));
    await waitFor(() => expect(cancel.mock.calls).toEqual([['r2'], ['r1']]));
  });

  it('with the one tick asks the model all it looks for, on the key chosen', async () => {
    const start = vi.fn((..._a: unknown[]) => Promise.resolve({ run: { id: 'r2', state: 'queued' } }));
    const done = { id: 'r9', job: 'realization', state: 'succeeded', error: null, revision: 'abcdef1234567890',
                   result: { confirmed: 12, judged: 164 }, progress: null };
    Object.assign(service, {
      runs: ({ job }: { job: string }) => ({
        fetch: () => Promise.resolve({ items: job === 'realization' ? [done] : [], total: 0 }),
      }),
      startRun: () => ({ fetch: start }),
    });
    render(<GraphStatus projectId="p1" nodes={10} onChanged={() => undefined} modelKey="k1" t={t} />);
    expect(await screen.findByText('check_realized')).toBeTruthy();
    fireEvent.click(screen.getByLabelText('build_model'));
    fireEvent.click(screen.getByText('checks_run'));
    await waitFor(() => expect(start).toHaveBeenCalledTimes(3));
    expect(start.mock.calls.map((c) => c[0])).toEqual([
      { job: 'index', params: { facts: true }, key: 'k1' },
      { job: 'contradictions', params: { cap: 2000 }, key: 'k1' },
      { job: 'realization', params: {}, key: 'k1' },
    ]);
  });

  it('says what a realization run confirmed, on which words, once it ends here', async () => {
    const answers = [
      { requirement: 'cpt-x-fr-stop', title: 'Stop', realized: true, new: true, elements: ['cpt-x-component-a'], quote: 'It stops at once', path: 'docs/DESIGN.md', line: '12' },
      { requirement: 'cpt-x-fr-go', title: 'Go', realized: false, new: false, elements: [], quote: 'It may go later', path: 'docs/DESIGN.md', line: '20' },
    ];
    const at = (state: string, result: unknown) => ({ id: 'r9', job: 'realization', state, error: null, revision: 'abc', result, progress: null });
    let over = false;
    Object.assign(service, {
      runs: ({ job }: { job: string }) => ({
        fetch: () =>
          Promise.resolve({ items: job === 'realization' ? [over ? at('succeeded', { confirmed: 1, answers }) : at('running', null)] : [], total: 0 }),
      }),
      cancelRun: () => ({ fetch: () => ((over = true), Promise.resolve({})) }),
    });
    render(<GraphStatus projectId="p1" nodes={10} onChanged={() => undefined} t={t} />);
    fireEvent.click(await screen.findByText('run_cancel')); // too late: it had ended
    expect(await screen.findByText('Stop')).toBeTruthy();
    expect(screen.getByText(/It stops at once/)).toBeTruthy();
    expect(screen.getByText('realized_settled')).toBeTruthy();
    expect(screen.getByText('realized_stays')).toBeTruthy();
    fireEvent.click(screen.getByText('realized_hide'));
    expect(screen.queryByText('Stop')).toBeNull();
  });

  it('runs the rules alone without the tick, says at once that it runs, and folds beside a graph', async () => {
    let accept: () => void = () => undefined;
    const start = vi.fn((..._a: unknown[]) => new Promise((ok) => (accept = () => ok({}))));
    const failed = { id: 'r3', job: 'contradictions', state: 'failed', error: 'no key', result: null, progress: null };
    Object.assign(service, {
      runs: ({ job }: { job: string }) => ({ fetch: () => Promise.resolve({ items: job === 'contradictions' ? [failed] : [], total: 0 }) }),
      startRun: () => ({ fetch: start }),
    });
    const bar = (compact: boolean) => (
      <GraphStatus projectId="p1" nodes={10} onChanged={() => undefined} keyPicker={<i>key</i>} compact={compact} t={t} />
    );
    const { rerender } = render(bar(false));
    expect(await screen.findByText(/build_contradictions: check_failed/)).toBeTruthy();
    expect(screen.queryByText('key')).toBeNull(); // the rules ask no model
    fireEvent.click(screen.getByLabelText('build_model'));
    expect(screen.getByText('key')).toBeTruthy();
    fireEvent.click(screen.getByLabelText('build_model'));
    fireEvent.click(screen.getByText('checks_run'));
    expect((screen.getByText('checks_running').closest('button') as HTMLButtonElement).disabled).toBe(true);
    accept();
    await screen.findByText('checks_run');
    expect(start.mock.calls.map((c) => (c[0] as { job: string }).job)).toEqual(['index']);
    rerender(bar(true));
    expect(screen.queryByText('checks_run')).toBeNull();
    fireEvent.click(screen.getByText(/checks_show/));
    expect(screen.getByText('checks_run')).toBeTruthy();
  });

  it('a cancel that ends the run says the graph changed', async () => {
    const running = { id: 'r1', job: 'index', state: 'running', error: null, result: null, progress: null };
    let cancelled = false;
    Object.assign(service, {
      runs: ({ job }: { job: string }) => ({
        fetch: () =>
          Promise.resolve({ items: job === 'index' ? [{ ...running, state: cancelled ? 'cancelled' : 'running' }] : [], total: 0 }),
      }),
      cancelRun: () => ({
        fetch: () => {
          cancelled = true;
          return Promise.resolve({});
        },
      }),
    });
    const onChanged = vi.fn();
    render(<GraphStatus projectId="p1" nodes={10} onChanged={onChanged} t={t} />);
    fireEvent.click(await screen.findByText('run_cancel'));
    await waitFor(() => expect(onChanged).toHaveBeenCalledTimes(1));
  });

  it('a failed read keeps the runs it knew, and the build stays unavailable while one goes on', async () => {
    const running = { id: 'r1', job: 'index', state: 'running', error: null, result: null, progress: null };
    let reads = 0;
    Object.assign(service, {
      runs: ({ job }: { job: string }) => ({
        fetch: () => {
          if (job !== 'index') return Promise.resolve({ items: [], total: 0 });
          reads += 1;
          return reads === 1 ? Promise.resolve({ items: [running], total: 1 }) : Promise.reject(new Error('down'));
        },
      }),
      startRun: () => ({ fetch: () => Promise.reject(new Error('busy')) }),
    });
    // The screen reads a run that goes on every POLL_MS; the fake clock jumps that wait.
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      render(<GraphStatus projectId="p1" nodes={10} onChanged={() => undefined} t={t} />);
      expect(await screen.findByText('run_cancel')).toBeTruthy();
      expect(reads).toBe(1);
      // a later read fails: the run is still shown as going
      await act(async () => {
        await vi.advanceTimersByTimeAsync(POLL_MS);
      });
      await waitFor(() => expect(reads).toBeGreaterThan(1));
      expect(screen.getByText('run_cancel')).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });
});

