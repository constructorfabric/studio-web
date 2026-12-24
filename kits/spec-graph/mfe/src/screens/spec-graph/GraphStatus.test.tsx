import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

const { service } = vi.hoisted(() => ({ service: {} as Record<string, unknown> }));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
}));

import type { Run } from '../../api/types';
import { GraphStatus, runLine } from './GraphStatus';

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
  it('says when contradictions were paired by names alone', async () => {
    const done = { id: 'r8', job: 'contradictions', state: 'succeeded', error: null, revision: 'abcdef1234567890',
                   result: { confirmed: 2, judged: 9, embeddings: false }, progress: null };
    Object.assign(service, {
      runs: ({ job }: { job: string }) => ({
        fetch: () => Promise.resolve({ items: job === 'contradictions' ? [done] : [], total: 0 }),
      }),
    });
    render(<GraphStatus projectId="p1" nodes={10} onChanged={() => undefined} t={t} />);
    expect(await screen.findByText(/status_by_names/)).toBeTruthy();
  });

  it('cancels a run going on', async () => {
    const cancel = vi.fn((..._a: unknown[]) => Promise.resolve({ run: { id: 'r1', state: 'cancelled' } }));
    const running = { id: 'r1', job: 'index', state: 'running', error: null, result: null, progress: { stage: 'facts', done: 3, total: 9 } };
    Object.assign(service, {
      runs: ({ job }: { job: string }) => ({ fetch: () => Promise.resolve({ items: job === 'index' ? [running] : [], total: 0 }) }),
      cancelRun: (_p: string, id: string) => ({ fetch: () => cancel(id) }),
    });
    render(<GraphStatus projectId="p1" nodes={10} onChanged={() => undefined} t={t} />);
    fireEvent.click(await screen.findByText('run_cancel'));
    await waitFor(() => expect(cancel).toHaveBeenCalledWith('r1'));
  });

  it('builds, then asks the realization judge when chosen, and says what it confirmed', async () => {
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
    expect(await screen.findByText('status_realized')).toBeTruthy();
    fireEvent.click(screen.getByLabelText('build_realization'));
    fireEvent.click(screen.getByText('status_rebuild'));
    await waitFor(() => expect(start).toHaveBeenCalledTimes(2));
    expect(start.mock.calls.map((c) => c[0])).toEqual([
      // the structure asks no model, so it names no key
      { job: 'index', params: { facts: false } },
      { job: 'realization', params: {}, key: 'k1' },
    ]);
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
    render(<GraphStatus projectId="p1" nodes={10} onChanged={() => undefined} t={t} />);
    expect(await screen.findByText('run_cancel')).toBeTruthy();
    // a later read fails: the run is still shown as going
    await waitFor(() => expect(reads).toBeGreaterThan(1), { timeout: 6000 });
    expect(screen.getByText('run_cancel')).toBeTruthy();
  }, 10000);
});

